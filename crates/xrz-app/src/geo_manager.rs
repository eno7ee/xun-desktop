use std::time::SystemTime;

#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc::{Receiver, Sender, channel};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Arc, Mutex, OnceLock};
#[cfg(not(target_arch = "wasm32"))]
use std::thread;

use nsh_core::prelude::*;
#[cfg(not(target_arch = "wasm32"))]
use serde::{Deserialize, Serialize};
#[cfg(not(target_arch = "wasm32"))]
use xrz_model::geo::{GeoFile, GeoSource};
#[cfg(not(target_arch = "wasm32"))]
use xrz_model::settings::Settings;

use crate::data::DataStore;
use crate::ui::Toasts;
#[cfg(not(target_arch = "wasm32"))]
use crate::update::{Client, Progress};

#[cfg(not(target_arch = "wasm32"))]
const DEFAULT_GEO_DIR: &str = "geo";
#[cfg(not(target_arch = "wasm32"))]
const META_FILE: &str = "geo-meta.json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GeoPhase {
    Idle,
    Downloading {
        label: &'static str,
        received: u64,
        total: Option<u64>,
    },
    Done {
        saved_at: Option<SystemTime>,
    },
    Partial {
        promoted: String,
        label: &'static str,
        message: String,
    },
    Failed {
        label: &'static str,
        message: String,
    },
}

#[cfg(not(target_arch = "wasm32"))]
pub type Downloader = Arc<
    dyn Fn(
            Option<&str>,
            &str,
            &str,
            &str,
            &PathBuf,
            &mut dyn FnMut(Progress) -> bool,
        ) -> Result<(), String>
        + Send
        + Sync,
>;

#[cfg(not(target_arch = "wasm32"))]
fn downloader_slot() -> &'static Mutex<Downloader> {
    static SLOT: OnceLock<Mutex<Downloader>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(default_downloader()))
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn set_downloader(downloader: Downloader) {
    *downloader_slot().lock().expect("downloader slot") = downloader;
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn clear_downloader() {
    *downloader_slot().lock().expect("downloader slot") = default_downloader();
}

#[cfg(not(target_arch = "wasm32"))]
fn current_downloader() -> Downloader {
    downloader_slot().lock().expect("downloader slot").clone()
}

#[cfg(not(target_arch = "wasm32"))]
struct GeoDownload {
    data: DataStore,
    dir: PathBuf,
    events: Receiver<GeoPhase>,
    cancel: Arc<AtomicBool>,
}

#[derive(Clone)]
pub struct GeoManager {
    phase: Signal<GeoPhase>,
    #[cfg(not(target_arch = "wasm32"))]
    download: Stored<Option<GeoDownload>>,
    #[cfg(not(target_arch = "wasm32"))]
    endpoint: Stored<Option<String>>,
}

#[cfg(not(target_arch = "wasm32"))]
static ASSET_REVISION: std::sync::RwLock<u64> = std::sync::RwLock::new(0);

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn asset_revision() -> Option<u64> {
    ASSET_REVISION.try_read().ok().map(|revision| *revision)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn observe_geo_route(session: &crate::session::KernelSession, geo: &GeoManager) {
    let geo = geo.clone();
    crate::updater::observe_m2_route(session, move |endpoint| geo.set_proxy_endpoint(endpoint));
}

impl Default for GeoManager {
    fn default() -> Self {
        Self::new()
    }
}

impl GeoManager {
    pub fn new() -> Self {
        Self {
            phase: signal(GeoPhase::Idle),
            #[cfg(not(target_arch = "wasm32"))]
            download: stored(None),
            #[cfg(not(target_arch = "wasm32"))]
            endpoint: stored(None),
        }
    }

    pub fn phase(&self) -> GeoPhase {
        let phase = self.phase.get();
        #[cfg(not(target_arch = "wasm32"))]
        if phase != GeoPhase::Idle && !self.target_current() {
            return GeoPhase::Idle;
        }
        phase
    }

    pub(crate) fn downloading(&self) -> bool {
        self.phase
            .with(|phase| matches!(phase, GeoPhase::Downloading { .. }))
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn target_current(&self) -> bool {
        self.download.with(|slot| {
            slot.as_ref()
                .is_some_and(|job| job.data.geo_asset_dir().as_ref() == Some(&job.dir))
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_proxy_endpoint(&self, endpoint: Option<String>) {
        self.endpoint.replace(endpoint);
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn request(&self, data: &DataStore, toasts: &Toasts) {
        if self.downloading() {
            return;
        }
        let settings = data.settings();
        let dir = match self.asset_dir(&settings, data) {
            Ok(dir) => dir,
            Err(message) => {
                self.phase.set(GeoPhase::Idle);
                toasts.failure("未能保存 geo 资产目录，下载未开始", message);
                return;
            }
        };
        let source = settings.geo_source;
        let source_label = source.label();
        let endpoint = self.endpoint.get();
        let downloader = current_downloader();
        let (sender, events) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.download.replace(Some(GeoDownload {
            data: data.clone(),
            dir: dir.clone(),
            events,
            cancel: cancel.clone(),
        }));
        self.phase.set(GeoPhase::Downloading {
            label: GeoFile::GeoSite.file_name(),
            received: 0,
            total: None,
        });
        let spawned = thread::Builder::new()
            .name("xrz-geo".into())
            .spawn(move || {
                for file in [GeoFile::GeoSite, GeoFile::GeoIp] {
                    if cancel.load(Ordering::Relaxed) {
                        clear_staged(&dir);
                        let _ = sender.send(GeoPhase::Idle);
                        return;
                    }
                    let label = file.file_name();
                    if let Err(message) = stage_one(
                        &source,
                        file,
                        &dir,
                        endpoint.as_deref(),
                        &downloader,
                        &cancel,
                        &sender,
                    ) {
                        clear_staged(&dir);
                        if cancel.load(Ordering::Relaxed) {
                            let _ = sender.send(GeoPhase::Idle);
                        } else {
                            let _ = sender.send(GeoPhase::Failed { label, message });
                        }
                        return;
                    }
                }
                let mut revision = ASSET_REVISION
                    .write()
                    .unwrap_or_else(|error| error.into_inner());
                let phase = if cancel.load(Ordering::Relaxed) {
                    clear_staged(&dir);
                    GeoPhase::Idle
                } else if let Err(error) = std::fs::remove_file(dir.join(META_FILE))
                    && error.kind() != std::io::ErrorKind::NotFound
                {
                    GeoPhase::Failed {
                        label: "来源与时间",
                        message: "无法清除旧来源和时间，资产未换入".to_owned(),
                    }
                } else {
                    promote_pair(&dir, &source, &mut revision)
                };
                drop(revision);
                let _ = sender.send(phase);
            });
        if let Err(error) = spawned {
            self.phase.set(GeoPhase::Failed {
                label: GeoFile::GeoSite.file_name(),
                message: crate::io_copy::thread_spawn("geo 下载", &error),
            });
            toasts.failure("geo 资产下载未开始", crate::io_copy::reason(&error));
        } else {
            toasts.info(format!("开始下载 geo 资产（来源 {source_label}）"));
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub fn request(&self, _data: &DataStore, _toasts: &Toasts) {}

    #[cfg(not(target_arch = "wasm32"))]
    pub fn cancel(&self) {
        self.download.with(|slot| {
            if let Some(job) = slot {
                job.cancel.store(true, Ordering::Relaxed);
            }
        });
    }

    #[cfg(target_arch = "wasm32")]
    pub fn cancel(&self) {}

    #[cfg(not(target_arch = "wasm32"))]
    pub fn pump(&self, toasts: &Toasts) {
        use std::sync::mpsc::TryRecvError;
        while self.downloading() {
            let event = match self
                .download
                .with(|slot| slot.as_ref().map(|job| job.events.try_recv()))
            {
                Some(Ok(event)) => event,
                Some(Err(TryRecvError::Empty)) => return,
                _ => GeoPhase::Failed {
                    label: "后台任务",
                    message: "下载中断，未收到结果".into(),
                },
            };
            if matches!(event, GeoPhase::Downloading { .. }) {
                self.phase.set(event);
                continue;
            }
            let current = self.target_current();
            let scope = if current {
                "geo 资产"
            } else {
                "原目录的 geo 资产"
            };
            match &event {
                GeoPhase::Done { saved_at: Some(_) } if current => {
                    toasts.success("geo 资产已更新，下次连接生效");
                }
                GeoPhase::Done { saved_at: None } => {
                    toasts.failure(
                        format!("{scope}已更新，但来源和时间未保存"),
                        "请检查资产目录的写入权限和可用空间",
                    );
                }
                GeoPhase::Idle => {
                    toasts.info("已取消下载");
                }
                GeoPhase::Partial {
                    promoted,
                    label,
                    message,
                } => {
                    toasts.failure(
                        format!("{scope}只更新了一部分（{label} 未换）"),
                        format!("{promoted} 已更新；{message}"),
                    );
                }
                GeoPhase::Failed { label, message } => {
                    toasts.failure(format!("{scope}下载失败（{label}）"), message);
                }
                _ => {}
            }
            self.phase.set(if current { event } else { GeoPhase::Idle });
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub fn pump(&self, _toasts: &Toasts) {}

    #[cfg(not(target_arch = "wasm32"))]
    fn asset_dir(&self, settings: &Settings, data: &DataStore) -> Result<PathBuf, String> {
        match settings.geo_asset_dir.as_deref() {
            Some(dir) if !dir.as_os_str().is_empty() => return Ok(dir.to_path_buf()),
            _ => {}
        }
        let dir = data.dir().join(DEFAULT_GEO_DIR);
        data.set_geo_asset_dir(Some(dir.clone()))?;
        Ok(dir)
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn stage_one(
    source: &GeoSource,
    file: GeoFile,
    dir: &PathBuf,
    endpoint: Option<&str>,
    downloader: &Downloader,
    cancel: &AtomicBool,
    sender: &Sender<GeoPhase>,
) -> Result<(), String> {
    let label = file.file_name();
    let Some((asset_url, checksum_url)) = source.urls(label) else {
        return Err("下载源不可用：检查自定义 URL（需 https 前缀）".to_owned());
    };
    let mut last_reported = 0u64;
    let mut last_total: Option<u64> = None;
    let progress = &mut |progress: Progress| {
        let total_changed = progress.total != last_total && progress.total.is_some();
        if total_changed
            || progress.received.saturating_sub(last_reported) >= crate::updater::PROGRESS_STEP
        {
            last_reported = progress.received;
            last_total = progress.total;
            let _ = sender.send(GeoPhase::Downloading {
                label,
                received: progress.received,
                total: progress.total,
            });
        }
        !cancel.load(Ordering::Relaxed)
    };
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        downloader(endpoint, &asset_url, &checksum_url, label, dir, progress)
    }));
    match result {
        Ok(Ok(())) => Ok(()),
        Ok(Err(message)) => Err(message),
        Err(_) => Err("下载线程异常退出".to_owned()),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn clear_staged(dir: &std::path::Path) {
    for file in [GeoFile::GeoSite, GeoFile::GeoIp] {
        let _ = std::fs::remove_file(dir.join(format!("{}.part", file.file_name())));
    }
}

#[cfg(not(target_arch = "wasm32"))]
type RawDownloader = dyn Fn(
        Option<&str>,
        &str,
        &str,
        &str,
        &PathBuf,
        &mut dyn FnMut(Progress) -> bool,
    ) -> Result<(), String>
    + Send
    + Sync;

#[cfg(not(target_arch = "wasm32"))]
fn default_downloader() -> Arc<RawDownloader> {
    Arc::new(
        move |endpoint: Option<&str>,
              asset_url: &str,
              checksum_url: &str,
              asset: &str,
              dest: &PathBuf,
              progress: &mut dyn FnMut(Progress) -> bool| {
            Client::new(None, endpoint)
                .download_from_staged(asset_url, checksum_url, asset, dest, progress)
                .map(|_| ())
                .map_err(|error| download_error_message(&error))
        },
    )
}

#[cfg(not(target_arch = "wasm32"))]
fn download_error_message(error: &crate::update::UpdateError) -> String {
    use crate::update::UpdateError;
    match error {
        UpdateError::Network { .. } => "无法连接 geo 下载源，请检查网络或代理后重试".to_owned(),
        UpdateError::Http { status, .. } => {
            format!("geo 下载源暂时不可用（状态码 {status}），请稍后重试")
        }
        UpdateError::Unauthorized { status, .. } => {
            format!("geo 下载源拒绝访问（状态码 {status}），请检查下载源地址后重试")
        }
        UpdateError::NotFound { .. } => {
            "geo 下载源缺少所需文件（状态码 404），请检查下载源地址".to_owned()
        }
        UpdateError::MissingUrl { .. } => "geo 下载源缺少所需文件，请检查下载源地址".to_owned(),
        UpdateError::NoRelease { .. } | UpdateError::BadRelease { .. } => {
            "geo 下载源返回了无法识别的响应，请检查下载源地址".to_owned()
        }
        _ => error.to_string(),
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeoMeta {
    pub source: String,
    pub updated_at: SystemTime,
}

#[cfg(not(target_arch = "wasm32"))]
fn promote_pair(dir: &std::path::Path, source: &GeoSource, revision: &mut u64) -> GeoPhase {
    let site = GeoFile::GeoSite.file_name();
    let ip = GeoFile::GeoIp.file_name();
    if let Err(error) = Client::promote_staged(&dir.join(format!("{site}.part"))) {
        return GeoPhase::Failed {
            label: site,
            message: error.to_string(),
        };
    }
    *revision += 1;
    if let Err(error) = Client::promote_staged(&dir.join(format!("{ip}.part"))) {
        return GeoPhase::Partial {
            promoted: site.to_owned(),
            label: ip,
            message: error.to_string(),
        };
    }
    *revision += 1;
    GeoPhase::Done {
        saved_at: write_meta(dir, source).ok(),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn write_meta(dir: &std::path::Path, source: &GeoSource) -> std::io::Result<SystemTime> {
    let meta = GeoMeta {
        source: source.label().to_owned(),
        updated_at: SystemTime::now(),
    };
    xrz_model::write_private(&dir.join(META_FILE), &serde_json::to_vec(&meta)?)?;
    Ok(meta.updated_at)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn read_meta(dir: &std::path::Path) -> Option<GeoMeta> {
    let text = std::fs::read_to_string(dir.join(META_FILE)).ok()?;
    serde_json::from_str(&text).ok()
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::update::UpdateError;

    #[test]
    fn geo_pair_is_updated_even_when_metadata_cannot_be_saved() {
        let dir = std::env::temp_dir().join(format!("xrz-geo-meta-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::create_dir(dir.join(META_FILE)).unwrap();
        for name in ["geosite.dat", "geoip.dat"] {
            std::fs::write(dir.join(name), b"old").unwrap();
            std::fs::write(dir.join(format!("{name}.part")), b"new").unwrap();
        }
        let mut revision = 0;
        assert_eq!(
            promote_pair(&dir, &GeoSource::Loyalsoldier, &mut revision),
            GeoPhase::Done { saved_at: None }
        );
        assert_eq!(revision, 2);
        assert_eq!(read_meta(&dir), None);
        for name in ["geosite.dat", "geoip.dat"] {
            assert_eq!(std::fs::read(dir.join(name)).unwrap(), b"new");
            assert!(!dir.join(format!("{name}.part")).exists());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn download_error_message_uses_geo_hints_and_reuses_generic_display() {
        let url = "https://secret.example.invalid/geo?token=abc";
        let network = UpdateError::Network {
            url: url.to_owned(),
            detail: "dns failure for secret.internal".to_owned(),
        };
        let text = download_error_message(&network);
        assert!(text.contains("geo") && text.contains("网络"), "{text}");
        for forbidden in [
            "内核",
            "发布源",
            "令牌",
            "https://",
            "secret",
            "dns failure",
        ] {
            assert!(
                !text.contains(forbidden),
                "错误提示不得包含 {forbidden}：{text}"
            );
        }

        let forbidden_403 = UpdateError::Unauthorized {
            status: 403,
            url: url.to_owned(),
        };
        let text = download_error_message(&forbidden_403);
        assert!(text.contains("geo") && text.contains("403"), "{text}");
        for forbidden in ["内核", "发布源", "令牌", "https://", "secret", "token="] {
            assert!(
                !text.contains(forbidden),
                "错误提示不得包含 {forbidden}：{text}"
            );
        }

        let missing = UpdateError::NotFound {
            url: url.to_owned(),
        };
        let text = download_error_message(&missing);
        assert!(
            text.contains("geo") && text.contains("404") && text.contains("缺少"),
            "{text}"
        );
        assert!(
            !text.contains("https://") && !text.contains("secret"),
            "{text}"
        );

        let checksum = UpdateError::ChecksumMismatch {
            asset: "geoip.dat".to_owned(),
            expected: "secret-expected".to_owned(),
            actual: "secret-actual".to_owned(),
        };
        let text = download_error_message(&checksum);
        assert_eq!(text, checksum.to_string());
        assert!(
            text.contains("校验和") && !text.contains("secret"),
            "{text}"
        );
    }
}

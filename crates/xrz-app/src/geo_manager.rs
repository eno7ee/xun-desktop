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
use xrz_model::geo::GeoFile;
#[cfg(not(target_arch = "wasm32"))]
use xrz_model::geo::GeoSource;
#[cfg(not(target_arch = "wasm32"))]
use xrz_model::settings::Settings;

use crate::data::DataStore;
use crate::ui::Toasts;
#[cfg(not(target_arch = "wasm32"))]
use crate::update::{Client, GeoStage, Progress};

#[cfg(not(target_arch = "wasm32"))]
const DEFAULT_GEO_DIR: &str = "geo";
#[cfg(not(target_arch = "wasm32"))]
const META_FILE: &str = "geo-meta.json";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum GeoRequest {
    Both,
    One(GeoFile),
    Bundled,
}

#[cfg(not(target_arch = "wasm32"))]
impl GeoRequest {
    fn files(self) -> &'static [GeoFile] {
        match self {
            Self::Both => &[GeoFile::GeoSite, GeoFile::GeoIp],
            Self::One(GeoFile::GeoSite) | Self::Bundled => &[GeoFile::GeoSite],
            Self::One(GeoFile::GeoIp) => &[GeoFile::GeoIp],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GeoPhase {
    Idle,
    Current(&'static str),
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
fn downloader_slot() -> &'static Mutex<Option<Downloader>> {
    static SLOT: OnceLock<Mutex<Option<Downloader>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn set_downloader(downloader: Downloader) {
    *downloader_slot().lock().expect("downloader slot") = Some(downloader);
}

#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub fn clear_downloader() {
    *downloader_slot().lock().expect("downloader slot") = None;
}

#[cfg(not(target_arch = "wasm32"))]
struct GeoDownload {
    data: DataStore,
    dir: PathBuf,
    source: Option<GeoSource>,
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
    pub(crate) fn revision(&self) -> Memo<Option<u64>> {
        let manager = self.clone();
        computed(move || {
            manager.phase();
            #[cfg(not(target_arch = "wasm32"))]
            {
                asset_revision()
            }
            #[cfg(target_arch = "wasm32")]
            {
                Some(0)
            }
        })
    }

    pub(crate) fn index(
        data: DataStore,
        revision: Memo<Option<u64>>,
    ) -> Memo<std::rc::Rc<xrz_model::GeoAssets>> {
        let target = computed(move || (data.geo_asset_dir(), revision.get()));
        computed(move || {
            std::rc::Rc::new(
                target
                    .get()
                    .0
                    .map(|dir| xrz_model::GeoAssets::load(&dir))
                    .unwrap_or_else(xrz_model::GeoAssets::absent),
            )
        })
    }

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
        if phase != GeoPhase::Idle && self.previous_target().is_some() {
            return GeoPhase::Idle;
        }
        phase
    }

    pub(crate) fn downloading(&self) -> bool {
        self.phase
            .with(|phase| matches!(phase, GeoPhase::Downloading { .. }))
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn cancelling(&self) -> bool {
        self.downloading()
            && self.download.with(|slot| {
                slot.as_ref()
                    .is_some_and(|job| job.cancel.load(Ordering::Relaxed))
            })
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn cancelling(&self) -> bool {
        false
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn previous_target(&self) -> Option<&'static str> {
        self.download.with(|slot| {
            let job = slot.as_ref()?;
            if job.data.geo_asset_dir().as_ref() != Some(&job.dir) {
                Some("原目录的 geo 资产")
            } else if job
                .source
                .as_ref()
                .is_some_and(|source| !job.data.uses_geo_source(source))
            {
                Some("上一个来源的 geo 资产")
            } else {
                None
            }
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_proxy_endpoint(&self, endpoint: Option<String>) {
        self.endpoint.replace(endpoint);
    }

    pub fn request(&self, data: &DataStore, toasts: &Toasts) {
        self.request_assets(data, toasts, GeoRequest::Both);
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn request_assets(&self, data: &DataStore, toasts: &Toasts, request: GeoRequest) {
        if self.downloading() {
            return;
        }
        let settings = data.settings();
        if request == GeoRequest::Bundled
            && settings
                .geo_asset_dir
                .as_ref()
                .is_some_and(|dir| *dir != data.dir().join(DEFAULT_GEO_DIR))
        {
            toasts.info("请先清除自定义目录，再使用内置域名库");
            return;
        }
        let dir = match self.asset_dir(&settings, data) {
            Ok(dir) => dir,
            Err(message) => {
                self.phase.set(GeoPhase::Idle);
                toasts.failure("未能保存 geo 资产目录，下载未开始", message);
                return;
            }
        };
        let source_label = if request == GeoRequest::Bundled {
            "内置"
        } else {
            settings.geo_source.label()
        };
        let first = request.files()[0].file_name();
        let settings_path = xrz_model::Store::new(data.dir()).settings_path();
        let endpoint = self.endpoint.get();
        let downloader = downloader_slot().lock().expect("downloader slot").clone();
        let (sender, events) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.download.replace(Some(GeoDownload {
            data: data.clone(),
            dir: dir.clone(),
            source: (request != GeoRequest::Bundled).then(|| settings.geo_source.clone()),
            events,
            cancel: cancel.clone(),
        }));
        self.phase.set(GeoPhase::Downloading {
            label: first,
            received: 0,
            total: None,
        });
        let spawned = thread::Builder::new()
            .name("xrz-geo".into())
            .spawn(move || {
                let mut staged = Vec::new();
                let mut check_supplement = false;
                let client = GeoClient {
                    http: Client::new(None, endpoint.as_deref()),
                    endpoint,
                    downloader,
                    dir: &dir,
                    cancel: &cancel,
                    sender: &sender,
                };
                let supplement = if request != GeoRequest::Bundled
                    && !matches!(settings.geo_source, GeoSource::Custom { .. })
                {
                    xrz_model::GeoAssets::site_section(crate::data::STARTER, "midjourney")
                } else {
                    None
                };
                for &file in request.files() {
                    if cancel.load(Ordering::Relaxed) {
                        clear_staged(&dir, &staged);
                        let _ = sender.send(GeoPhase::Idle);
                        return;
                    }
                    let label = file.file_name();
                    let _ = sender.send(GeoPhase::Downloading {
                        label,
                        received: 0,
                        total: None,
                    });
                    let result = if request == GeoRequest::Bundled {
                        crate::data::stage_bundled_site(&dir).map(|changed| {
                            if changed {
                                GeoStage::Downloaded
                            } else {
                                GeoStage::Current
                            }
                        })
                    } else {
                        client.stage(
                            &settings.geo_source,
                            file,
                            supplement.filter(|_| file == GeoFile::GeoSite),
                        )
                    };
                    match result {
                        Ok(GeoStage::Downloaded) => staged.push(file),
                        Ok(GeoStage::CheckSupplement) => check_supplement = true,
                        Ok(GeoStage::Current) => continue,
                        Err(message) => {
                            staged.push(file);
                            clear_staged(&dir, &staged);
                            if cancel.load(Ordering::Relaxed) {
                                let _ = sender.send(GeoPhase::Idle);
                            } else {
                                let _ = sender.send(GeoPhase::Failed { label, message });
                            }
                            return;
                        }
                    }
                }
                let latest = std::fs::read(settings_path)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice::<Settings>(&bytes).ok())
                    .filter(|saved| saved.geo_asset_dir.as_ref() == Some(&dir));
                let settings = latest.as_ref().unwrap_or(&settings);
                for &file in request.files() {
                    let label = file.file_name();
                    let suffix = supplement.filter(|_| file == GeoFile::GeoSite);
                    let changed = staged.contains(&file);
                    if !changed && !(check_supplement && file == GeoFile::GeoSite) {
                        continue;
                    }
                    match prepare(&dir, file, changed, settings, suffix) {
                        Ok(true) if !changed => staged.insert(0, file),
                        Ok(_) => (),
                        Err(message) => {
                            clear_staged(&dir, &staged);
                            let _ = sender.send(if cancel.load(Ordering::Relaxed) {
                                GeoPhase::Idle
                            } else {
                                GeoPhase::Failed { label, message }
                            });
                            return;
                        }
                    }
                }
                if staged.is_empty() {
                    let message = match request {
                        GeoRequest::Both => "两份规则库均为最新版本",
                        GeoRequest::One(GeoFile::GeoSite) => "域名库已是最新版本",
                        GeoRequest::One(GeoFile::GeoIp) => "IP 库已是最新版本",
                        GeoRequest::Bundled => "已在使用内置域名库",
                    };
                    let _ = sender.send(if cancel.load(Ordering::Relaxed) {
                        GeoPhase::Idle
                    } else {
                        GeoPhase::Current(message)
                    });
                    return;
                }
                let mut revision = ASSET_REVISION
                    .write()
                    .unwrap_or_else(|error| error.into_inner());
                let previous = read_history(&dir);
                let phase = if cancel.load(Ordering::Relaxed) {
                    clear_staged(&dir, &staged);
                    GeoPhase::Idle
                } else if let Err(error) = std::fs::remove_file(dir.join(META_FILE))
                    && error.kind() != std::io::ErrorKind::NotFound
                {
                    GeoPhase::Failed {
                        label: "来源与时间",
                        message: "无法清除旧来源和时间，资产未换入".to_owned(),
                    }
                } else {
                    promote(&dir, &staged, source_label, previous, &mut revision)
                };
                drop(revision);
                let _ = sender.send(phase);
            });
        if let Err(error) = spawned {
            self.phase.set(GeoPhase::Failed {
                label: first,
                message: crate::io_copy::thread_spawn("geo 下载", &error),
            });
            toasts.failure("geo 资产下载未开始", crate::io_copy::reason(&error));
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn request_assets(&self, _data: &DataStore, _toasts: &Toasts, _request: GeoRequest) {
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn cancel(&self) {
        if self.downloading() {
            self.download.with(|slot| {
                if let Some(job) = slot
                    && !job.cancel.load(Ordering::Relaxed)
                {
                    self.phase
                        .update(|_| job.cancel.store(true, Ordering::Relaxed));
                }
            })
        }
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
            let previous = self.previous_target();
            let current = previous.is_none();
            let scope = previous.unwrap_or("geo 资产");
            match &event {
                GeoPhase::Current(message) if current => toasts.info(*message),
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
fn prepare(
    dir: &std::path::Path,
    file: GeoFile,
    changed: bool,
    settings: &Settings,
    supplement: Option<&[u8]>,
) -> Result<bool, String> {
    let label = file.file_name();
    let part = dir.join(format!("{label}.part"));
    let path = if changed {
        part.clone()
    } else {
        dir.join(label)
    };
    let mut bytes = std::fs::read(path).map_err(|_| format!("{label} 读取失败，已保留原文件"))?;
    let append = xrz_model::GeoAssets::check_update(
        file,
        &bytes,
        settings,
        supplement.map(|_| "midjourney"),
    )?;
    if append && let Some(section) = supplement {
        bytes.extend_from_slice(section);
        xrz_model::write_private(&part, &bytes)
            .map_err(|_| "补充域名分类失败，已保留原文件".to_owned())?;
    }
    Ok(append)
}

#[cfg(not(target_arch = "wasm32"))]
struct GeoClient<'a> {
    http: Client,
    endpoint: Option<String>,
    downloader: Option<Downloader>,
    dir: &'a PathBuf,
    cancel: &'a AtomicBool,
    sender: &'a Sender<GeoPhase>,
}

#[cfg(not(target_arch = "wasm32"))]
impl GeoClient<'_> {
    fn stage(
        &self,
        source: &GeoSource,
        file: GeoFile,
        suffix: Option<&[u8]>,
    ) -> Result<GeoStage, String> {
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
                let _ = self.sender.send(GeoPhase::Downloading {
                    label,
                    received: progress.received,
                    total: progress.total,
                });
            }
            !self.cancel.load(Ordering::Relaxed)
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if let Some(download) = &self.downloader {
                download(
                    self.endpoint.as_deref(),
                    &asset_url,
                    &checksum_url,
                    label,
                    self.dir,
                    progress,
                )
                .map(|()| GeoStage::Downloaded)
            } else {
                self.http
                    .stage_geo_if_changed(
                        &asset_url,
                        &checksum_url,
                        label,
                        self.dir,
                        suffix,
                        progress,
                    )
                    .map_err(|error| download_error_message(&error))
            }
        }));
        match result {
            Ok(result) => result,
            Err(_) => Err("下载线程异常退出".to_owned()),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn clear_staged(dir: &std::path::Path, files: &[GeoFile]) {
    for file in files {
        let _ = std::fs::remove_file(dir.join(format!("{}.part", file.file_name())));
    }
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
type History = std::collections::BTreeMap<String, GeoMeta>;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn read_history(dir: &std::path::Path) -> History {
    let Ok(bytes) = std::fs::read(dir.join(META_FILE)) else {
        return History::new();
    };
    if let Ok(meta) = serde_json::from_slice::<GeoMeta>(&bytes) {
        return GeoRequest::Both
            .files()
            .iter()
            .map(|file| (file.file_name().to_owned(), meta.clone()))
            .collect();
    }
    serde_json::from_slice(&bytes).unwrap_or_default()
}

#[cfg(not(target_arch = "wasm32"))]
fn promote(
    dir: &std::path::Path,
    staged: &[GeoFile],
    source: &str,
    mut history: History,
    revision: &mut u64,
) -> GeoPhase {
    let updated_at = SystemTime::now();
    for (index, file) in staged.iter().enumerate() {
        let label = file.file_name();
        if let Err(error) = Client::promote_staged(&dir.join(format!("{label}.part"))) {
            let message = error.to_string();
            return if index == 0 {
                GeoPhase::Failed { label, message }
            } else {
                GeoPhase::Partial {
                    promoted: staged[0].file_name().to_owned(),
                    label,
                    message,
                }
            };
        }
        *revision += 1;
        history.insert(
            label.into(),
            GeoMeta {
                source: source.into(),
                updated_at,
            },
        );
    }
    let saved = serde_json::to_vec(&history)
        .is_ok_and(|bytes| xrz_model::write_private(&dir.join(META_FILE), &bytes).is_ok());
    GeoPhase::Done {
        saved_at: saved.then_some(updated_at),
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn read_meta(dir: &std::path::Path) -> Option<GeoMeta> {
    let history = read_history(dir);
    let site = history.get("geosite.dat")?;
    (site == history.get("geoip.dat")?).then(|| site.clone())
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::update::UpdateError;

    #[test]
    fn current_receipt_belongs_to_the_exact_custom_source() {
        let runtime = nsh_core::element::reactive::Runtime::default();
        let _entered = runtime.enter();
        let dir = std::env::temp_dir().join(xrz_model::Node::new_id());
        Owner::detached().run(|| {
            let data = DataStore::open_in(&dir);
            let source = GeoSource::Custom {
                url: "https://a.example.test/".into(),
            };
            data.set_geo_source(source.clone()).unwrap();
            data.set_geo_asset_dir(Some(dir.clone())).unwrap();
            let manager = GeoManager::new();
            manager.download.replace(Some(GeoDownload {
                data: data.clone(),
                dir: dir.clone(),
                source: Some(source),
                events: channel().1,
                cancel: Arc::new(AtomicBool::new(false)),
            }));
            let receipt = GeoPhase::Current("域名库已是最新版本");
            manager.phase.set(receipt.clone());
            assert_eq!(manager.phase(), receipt);
            data.set_geo_source(GeoSource::Custom {
                url: "https://b.example.test/".into(),
            })
            .unwrap();
            assert_eq!(manager.phase(), GeoPhase::Idle);
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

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
            promote(
                &dir,
                GeoRequest::Both.files(),
                GeoSource::Loyalsoldier.label(),
                History::new(),
                &mut revision
            ),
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

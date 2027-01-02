use std::fmt;
use std::fs::{self, File};
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256 as Hasher};
use xrz_core::update::{
    Decision, DecisionError, KERNEL_REPO, KernelVersionError, LatestRelease, Os, Platform, Sha256,
    Version, check_kernel_version, parse_checksum,
};

pub(crate) const APP_REPO: &str = "eno7ee/xun-desktop";
use xrz_model::settings::UpdateChannel;

const WINDOWS_PREVIEW: &str = "windows-v0.2.0-preview.1";
pub(crate) const WINDOWS_X64: Platform = Platform {
    os: Os::Windows,
    arch: xrz_core::update::Arch::X86_64,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AppRelease {
    pub(crate) version: Version,
    pub(crate) legacy_windows: bool,
    pub(crate) platform: Platform,
}

impl AppRelease {
    pub(crate) fn tag(&self) -> String {
        if self.legacy_windows {
            WINDOWS_PREVIEW.into()
        } else {
            format!("v{}", self.version)
        }
    }

    pub(crate) fn is_unsigned_preview(&self) -> bool {
        self.platform == WINDOWS_X64
            && self
                .version
                .pre
                .as_deref()
                .is_some_and(|pre| pre.starts_with("preview."))
    }

    fn candidate(
        release: &Release,
        prerelease: bool,
        platform: Platform,
        channel: UpdateChannel,
    ) -> Option<Self> {
        let tag = &release.latest.tag;
        let legacy_windows = tag == WINDOWS_PREVIEW;
        let raw = if legacy_windows {
            if platform != WINDOWS_X64 {
                return None;
            }
            tag.strip_prefix("windows-")?
        } else {
            tag
        };
        let version = xrz_core::update::parse_tag(raw).ok()?;
        if raw != format!("v{version}") || prerelease != version.is_prerelease() {
            return None;
        }
        if let Some(suffix) = &version.pre {
            let (name, number) = suffix.split_once('.')?;
            if channel != UpdateChannel::Preview
                || !matches!(name, "preview" | "rc")
                || number.is_empty()
                || number.starts_with('0')
                || !number.bytes().all(|b| b.is_ascii_digit())
            {
                return None;
            }
        }
        let mut package = version.clone();
        if legacy_windows {
            package.pre = None;
        }
        app_asset_present(&package, &release.latest.assets, platform).then_some(Self {
            version,
            legacy_windows,
            platform,
        })
    }
}

pub(crate) const DEFAULT_API_BASE: &str = "https://api.github.com";

const APP_ASSET_PREFIX: &str = "xun-desktop";

const LINUX_PACKAGE_EXTENSIONS: [&str; 4] = ["deb", "rpm", "AppImage", "tar.gz"];

const CHUNK: usize = 64 * 1024;

const MAX_ASSET_BYTES: u64 = 512 * 1024 * 1024;
const MAX_TEXT_BYTES: u64 = 2 * 1024 * 1024;
pub(crate) const APP_CHECK_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone)]
pub(crate) struct AppCheck {
    deadline: Instant,
    cancelled: Arc<AtomicBool>,
}

impl PartialEq for AppCheck {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.cancelled, &other.cancelled)
    }
}

impl Eq for AppCheck {}

impl AppCheck {
    pub(crate) fn new(timeout: Duration) -> Self {
        Self {
            deadline: Instant::now() + timeout,
            cancelled: Arc::default(),
        }
    }

    pub(crate) fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub(crate) fn remaining(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }

    fn budget(&self) -> Result<Duration, UpdateError> {
        let remaining = self.remaining();
        if remaining.is_zero() || self.cancelled.load(Ordering::Relaxed) {
            return Err(UpdateError::Cancelled);
        }
        Ok(remaining)
    }
}

#[derive(Clone)]
pub struct Client {
    agent: ureq::Agent,
    api_base: String,
    repo: String,
    token: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum GeoStage {
    Current,
    CheckSupplement,
    Downloaded,
}

impl Client {
    pub fn new(token: Option<String>, proxy_endpoint: Option<&str>) -> Self {
        Self::with_endpoint(KERNEL_REPO, DEFAULT_API_BASE, token, proxy_endpoint)
    }

    pub fn with_endpoint(
        repo: impl Into<String>,
        api_base: impl Into<String>,
        token: Option<String>,
        proxy_endpoint: Option<&str>,
    ) -> Self {
        let config = ureq::Agent::config_builder()
            .user_agent(concat!("xun-desktop/", env!("CARGO_PKG_VERSION")))
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_per_read(Some(Duration::from_secs(30)))
            .proxy(
                proxy_endpoint
                    .and_then(|endpoint| ureq::Proxy::new(&format!("http://{endpoint}")).ok()),
            )
            .build();
        Self {
            agent: ureq::Agent::new_with_config(config),
            api_base: api_base.into().trim_end_matches('/').to_owned(),
            repo: repo.into(),
            token: token.filter(|token| !token.trim().is_empty()),
        }
    }

    pub fn check(&self) -> Result<Release, UpdateError> {
        self.check_for(Platform::host())
    }

    pub fn check_app(&self, platform: Platform) -> Result<Version, UpdateError> {
        self.check_app_channel(platform, UpdateChannel::Stable)
            .map(|app| app.version)
    }

    pub(crate) fn check_app_channel(
        &self,
        platform: Platform,
        channel: UpdateChannel,
    ) -> Result<AppRelease, UpdateError> {
        self.check_app_with_budget(platform, channel, &AppCheck::new(APP_CHECK_TIMEOUT))
    }

    pub(crate) fn check_app_with_budget(
        &self,
        platform: Platform,
        channel: UpdateChannel,
        check: &AppCheck,
    ) -> Result<AppRelease, UpdateError> {
        self.check_pages(
            Some(check),
            |prerelease, release| {
                let app = AppRelease::candidate(&release, prerelease, platform, channel)?;
                Some(((app.version.clone(), !app.legacy_windows), app))
            },
            "发行列表过长，无法确认最新应用版本",
        )
    }

    fn check_for(&self, platform: Option<Platform>) -> Result<Release, UpdateError> {
        self.check_pages(
            None,
            |prerelease, release| {
                let version = xrz_core::update::parse_tag(&release.latest.tag).ok()?;
                if prerelease || version.is_prerelease() {
                    return None;
                }
                let complete = platform.is_some_and(|p| release.decide(None, p).is_ok());
                Some(((complete, version), release))
            },
            "发行列表过长，无法确认最新内核",
        )
    }

    fn check_pages<K: Ord, T>(
        &self,
        check: Option<&AppCheck>,
        rank: impl Fn(bool, Release) -> Option<(K, T)>,
        overflow: &'static str,
    ) -> Result<T, UpdateError> {
        const PAGE_SIZE: usize = 30;
        let mut best = None;
        for page in 1..=20 {
            let url = format!(
                "{}/repos/{}/releases?per_page={PAGE_SIZE}&page={page}",
                self.api_base, self.repo
            );
            let mut response =
                match self.call_with_budget(&url, Some("application/vnd.github+json"), check) {
                    Ok(response) => response,
                    Err(UpdateError::NotFound { .. }) if self.repo != APP_REPO => {
                        return Err(UpdateError::NoRelease {
                            repo: self.repo.clone(),
                        });
                    }
                    Err(error) => return Err(error),
                };
            let body = read_limited(response.body_mut(), &url, MAX_TEXT_BYTES, check)?;
            let releases: Vec<ReleaseJson> =
                serde_json::from_slice(&body).map_err(|error| UpdateError::BadRelease {
                    detail: error.to_string(),
                })?;
            let last = releases.len() < PAGE_SIZE;
            for json in releases {
                if json.draft {
                    continue;
                }
                let Some((rank, release)) = rank(json.prerelease, Release::from(json)) else {
                    continue;
                };
                if best.as_ref().is_none_or(|(current, _)| rank > *current) {
                    best = Some((rank, release));
                }
            }
            if let Some(check) = check {
                check.budget()?;
            }
            if last {
                return best
                    .map(|(_, release)| release)
                    .ok_or_else(|| UpdateError::NoRelease {
                        repo: self.repo.clone(),
                    });
            }
        }
        Err(UpdateError::BadRelease {
            detail: overflow.into(),
        })
    }
    pub fn download_verified(
        &self,
        release: &Release,
        asset: &str,
        checksum: &str,
        dest_dir: &Path,
        progress: impl FnMut(Progress) -> bool,
    ) -> Result<PathBuf, UpdateError> {
        let checksum_url = release
            .url(checksum)
            .ok_or_else(|| UpdateError::MissingUrl {
                name: checksum.to_owned(),
            })?;
        let asset_url = release.url(asset).ok_or_else(|| UpdateError::MissingUrl {
            name: asset.to_owned(),
        })?;
        let part = self.stream_to_part(
            asset_url,
            asset,
            self.fetch_checksum(checksum_url, asset, MAX_TEXT_BYTES)?,
            dest_dir,
            progress,
            MAX_ASSET_BYTES,
        )?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Err(source) = fs::set_permissions(&part, fs::Permissions::from_mode(0o700)) {
                let _ = fs::remove_file(&part);
                return Err(UpdateError::Io { path: part, source });
            }
        }
        match Self::promote_staged(&part) {
            Ok(final_path) => Ok(final_path),
            Err(error) => {
                let _ = fs::remove_file(&part);
                Err(error)
            }
        }
    }

    pub(crate) fn stage_geo_if_changed(
        &self,
        asset_url: &str,
        checksum_url: &str,
        asset: &str,
        dest_dir: &Path,
        local_suffix: Option<&[u8]>,
        progress: impl FnMut(Progress) -> bool,
    ) -> Result<GeoStage, UpdateError> {
        let expected = self.fetch_checksum(checksum_url, asset, MAX_TEXT_BYTES)?;
        let path = dest_dir.join(asset);
        if let Ok(meta) = path.symlink_metadata()
            && meta.is_file()
            && meta.len() <= MAX_ASSET_BYTES
            && let Ok(mut file) = File::open(path)
        {
            let mut hash = Hasher::new();
            let suffix = local_suffix.unwrap_or_default();
            let prefix_len = meta.len().saturating_sub(suffix.len() as u64);
            if std::io::copy(&mut (&mut file).take(prefix_len), &mut hash).is_ok() {
                let mut tail = Vec::new();
                if file
                    .take(suffix.len() as u64 + 1)
                    .read_to_end(&mut tail)
                    .is_ok()
                {
                    if !suffix.is_empty()
                        && tail == suffix
                        && Sha256::from_bytes(hash.clone().finalize().into()) == expected
                    {
                        return Ok(GeoStage::Current);
                    }
                    hash.update(tail);
                    if Sha256::from_bytes(hash.finalize().into()) == expected {
                        return Ok(if suffix.is_empty() {
                            GeoStage::Current
                        } else {
                            GeoStage::CheckSupplement
                        });
                    }
                }
            }
        }
        self.stream_to_part(
            asset_url,
            asset,
            expected,
            dest_dir,
            progress,
            MAX_ASSET_BYTES,
        )?;
        Ok(GeoStage::Downloaded)
    }

    pub fn promote_staged(part_path: &Path) -> Result<PathBuf, UpdateError> {
        let name = part_path
            .file_stem()
            .ok_or_else(|| UpdateError::Io {
                path: part_path.to_path_buf(),
                source: std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "staged 文件没有文件名",
                ),
            })?
            .to_owned();
        let final_path = part_path.with_file_name(name);
        fs::rename(part_path, &final_path).map_err(|source| UpdateError::Io {
            path: final_path.clone(),
            source,
        })?;
        Ok(final_path)
    }

    fn stream_to_part(
        &self,
        asset_url: &str,
        asset: &str,
        expected: Sha256,
        dest_dir: &Path,
        mut progress: impl FnMut(Progress) -> bool,
        limit: u64,
    ) -> Result<PathBuf, UpdateError> {
        fs::create_dir_all(dest_dir).map_err(|source| UpdateError::Io {
            path: dest_dir.to_path_buf(),
            source,
        })?;
        let path = dest_dir.join(format!("{asset}.part"));
        if let Err(source) = fs::remove_file(&path)
            && source.kind() != std::io::ErrorKind::NotFound
        {
            return Err(UpdateError::Io { path, source });
        }

        let mut response = self.call(asset_url, Some("application/octet-stream"))?;
        let total = response.body_mut().content_length();
        if !progress(Progress { received: 0, total }) {
            return Err(UpdateError::Cancelled);
        }
        let mut reader = response.body_mut().as_reader();
        let mut file =
            BufWriter::new(File::create_new(&path).map_err(|source| UpdateError::Io {
                path: path.clone(),
                source,
            })?);
        let mut part = PartFile::new(path);

        let mut hasher = Hasher::new();
        let mut received = 0u64;
        let mut buffer = vec![0u8; CHUNK];
        loop {
            let read = reader
                .read(&mut buffer)
                .map_err(|error| UpdateError::Transfer {
                    url: asset_url.to_owned(),
                    detail: error.to_string(),
                })?;
            if read == 0 {
                break;
            }
            if received + read as u64 > limit {
                return Err(UpdateError::TooLarge {
                    url: asset_url.to_owned(),
                    limit,
                });
            }
            file.write_all(&buffer[..read])
                .map_err(|source| UpdateError::Io {
                    path: part.path().to_path_buf(),
                    source,
                })?;
            hasher.update(&buffer[..read]);
            received += read as u64;
            if !progress(Progress { received, total }) {
                return Err(UpdateError::Cancelled);
            }
        }
        file.flush().map_err(|source| UpdateError::Io {
            path: part.path().to_path_buf(),
            source,
        })?;

        let actual = Sha256::from_bytes(hasher.finalize().into());
        if actual != expected {
            return Err(UpdateError::ChecksumMismatch {
                asset: asset.to_owned(),
                expected: expected.to_hex(),
                actual: actual.to_hex(),
            });
        }
        file.get_ref()
            .sync_all()
            .map_err(|source| UpdateError::Io {
                path: part.path().to_path_buf(),
                source,
            })?;
        drop(file);
        part.disarm();
        Ok(part.path().to_path_buf())
    }

    fn fetch_checksum(
        &self,
        url: &str,
        asset: &str,
        text_limit: u64,
    ) -> Result<Sha256, UpdateError> {
        let mut response = self.call(url, Some("text/plain"))?;
        let bytes = read_limited(response.body_mut(), url, text_limit, None)?;
        let text = std::str::from_utf8(&bytes).map_err(|_| UpdateError::ChecksumEncoding)?;
        parse_checksum(text, asset).map_err(UpdateError::Checksum)
    }

    fn call(
        &self,
        url: &str,
        accept: Option<&str>,
    ) -> Result<ureq::http::Response<ureq::Body>, UpdateError> {
        self.call_with_budget(url, accept, None)
    }

    fn call_with_budget(
        &self,
        url: &str,
        accept: Option<&str>,
        check: Option<&AppCheck>,
    ) -> Result<ureq::http::Response<ureq::Body>, UpdateError> {
        let mut request = self.agent.get(url);
        if let Some(check) = check {
            request = request
                .config()
                .timeout_global(Some(check.budget()?))
                .build();
        }
        if let Some(accept) = accept {
            request = request.header("Accept", accept);
        }
        if let Some(token) = &self.token
            && (token_scope(url) || url_host(url) == url_host(&self.api_base))
        {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        request.call().map_err(|error| match error {
            ureq::Error::StatusCode(404) => UpdateError::NotFound {
                url: url.to_owned(),
            },
            ureq::Error::StatusCode(status @ (401 | 403)) => UpdateError::Unauthorized {
                status,
                url: url.to_owned(),
            },
            ureq::Error::StatusCode(status) => UpdateError::Http {
                status,
                url: url.to_owned(),
            },
            other => UpdateError::Network {
                url: url.to_owned(),
                detail: other.to_string(),
            },
        })
    }
}

const TOKEN_TRUST_HOSTS: [&str; 3] = [
    "api.github.com",
    "github.com",
    "objects.githubusercontent.com",
];

fn token_scope(url: &str) -> bool {
    url_host(url).is_some_and(|host| TOKEN_TRUST_HOSTS.contains(&host))
}

fn url_host(url: &str) -> Option<&str> {
    let (_, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    if host.is_empty() { None } else { Some(host) }
}

fn read_limited(
    body: &mut ureq::Body,
    url: &str,
    limit: u64,
    check: Option<&AppCheck>,
) -> Result<Vec<u8>, UpdateError> {
    let mut bytes = Vec::new();
    let mut reader = body.as_reader().take(limit.saturating_add(1));
    let mut chunk = [0; 8192];
    loop {
        if let Some(check) = check {
            check.budget()?;
        }
        let count = reader
            .read(&mut chunk)
            .map_err(|error| UpdateError::Transfer {
                url: url.to_owned(),
                detail: error.to_string(),
            })?;
        if count == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..count]);
    }
    if bytes.len() as u64 > limit {
        return Err(UpdateError::TooLarge {
            url: url.to_owned(),
            limit,
        });
    }
    Ok(bytes)
}

fn app_asset_present(version: &Version, assets: &[String], platform: Platform) -> bool {
    let stem = format!(
        "{APP_ASSET_PREFIX}-{version}-{}-{}",
        platform.os.token(),
        platform.arch.token()
    );
    match platform.os {
        Os::Windows | Os::Macos => assets.iter().any(|asset| asset == &format!("{stem}.zip")),
        Os::Linux => LINUX_PACKAGE_EXTENSIONS.iter().any(|extension| {
            assets
                .iter()
                .any(|asset| asset == &format!("{stem}.{extension}"))
        }),
    }
}

#[derive(Debug, Clone)]
pub struct Release {
    pub latest: LatestRelease,
    urls: Vec<(String, String)>,
}

impl From<ReleaseJson> for Release {
    fn from(json: ReleaseJson) -> Self {
        let urls: Vec<(String, String)> = json
            .assets
            .into_iter()
            .filter(|asset| {
                asset.state.as_deref() == Some("uploaded")
                    && asset.size.is_some_and(|size| size > 0)
            })
            .map(|asset| (asset.name, asset.browser_download_url))
            .collect();
        let latest = LatestRelease {
            tag: json.tag_name,
            assets: urls.iter().map(|(name, _)| name.clone()).collect(),
        };
        Self { latest, urls }
    }
}

impl Release {
    #[cfg(test)]
    pub(crate) fn kernel_fixture(version: &Version) -> Self {
        let asset = Platform::host().unwrap().asset_name(version);
        Self {
            latest: LatestRelease {
                tag: format!("v{version}"),
                assets: vec![xrz_core::update::checksum_name(&asset), asset],
            },
            urls: Vec::new(),
        }
    }

    pub fn decide(
        &self,
        current: Option<&Version>,
        platform: Platform,
    ) -> Result<Decision, DecisionError> {
        self.latest.decide(current, platform)
    }

    pub fn url(&self, asset: &str) -> Option<&str> {
        self.urls
            .iter()
            .find(|(name, _)| name == asset)
            .map(|(_, url)| url.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub received: u64,
    pub total: Option<u64>,
}

struct PartFile {
    path: PathBuf,
    armed: bool,
}

impl PartFile {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for PartFile {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

const VERSION_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

pub fn installed_version(kernel_path: &Path) -> Result<Version, VersionProbeError> {
    installed_version_with_timeout(kernel_path, VERSION_PROBE_TIMEOUT)
}

pub(crate) fn describe_version_error(error: &KernelVersionError) -> String {
    match error {
        KernelVersionError::TooOld { found, minimum } => {
            format!("内核版本 {found} 低于最低支持版本 {minimum}，请更新内核")
        }
    }
}

pub(crate) fn ensure_kernel_version(version: &Version) -> Result<(), String> {
    check_kernel_version(version).map_err(|error| describe_version_error(&error))
}

pub(crate) fn ensure_downloaded_version(
    actual: &Version,
    expected: &Version,
) -> Result<(), String> {
    if actual != expected {
        return Err(format!(
            "下载的内核版本 {actual} 与发布版本 {expected} 不一致，文件未安装"
        ));
    }
    ensure_kernel_version(actual)
}

pub(crate) fn check_config_compatibility(kernel: &Path, config: &Path) -> Result<(), String> {
    if !config.is_file() {
        return Ok(());
    }
    let outcome = xrz_core::validate_config(kernel, config);
    if outcome.ok {
        Ok(())
    } else {
        Err(format!("当前配置与该内核不兼容：{}", outcome.conclusion()))
    }
}

pub(crate) fn check_spawn_compatibility(kernel: &Path, config: &Path) -> Result<(), String> {
    let version = spawn_kernel_version(kernel)
        .map_err(|error| format!("无法确认内核版本，不能启动：{error}"))?;
    ensure_kernel_version(&version)?;
    check_config_compatibility(kernel, config)
        .map_err(|reason| format!("内核 {version} 兼容性检查失败：{reason}"))
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn spawn_kernel_version(kernel: &Path) -> Result<Version, VersionProbeError> {
    use std::collections::HashMap;
    use std::os::unix::fs::MetadataExt;
    use std::sync::{Mutex, OnceLock};

    #[derive(Clone, PartialEq, Eq, Hash)]
    struct Identity {
        device: u64,
        inode: u64,
        size: u64,
        modified: (i64, i64),
        changed: (i64, i64),
    }

    fn identity(path: &Path) -> Option<Identity> {
        let metadata = fs::metadata(path).ok()?;
        if !metadata.is_file() {
            return None;
        }
        Some(Identity {
            device: metadata.dev(),
            inode: metadata.ino(),
            size: metadata.len(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        })
    }

    static CACHE: OnceLock<Mutex<HashMap<Identity, Version>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let before = identity(kernel);
    if let Some(key) = &before {
        let entry = cache.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(version) = entry.get(key) {
            return Ok(version.clone());
        }
    }
    let version = installed_version(kernel)?;
    if let Some(key) = before
        && identity(kernel).as_ref() == Some(&key)
    {
        let mut entries = cache.lock().unwrap_or_else(|error| error.into_inner());
        if entries.len() >= 64 {
            entries.clear();
        }
        entries.insert(key, version.clone());
    }
    Ok(version)
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn spawn_kernel_version(kernel: &Path) -> Result<Version, VersionProbeError> {
    installed_version(kernel)
}

fn installed_version_with_timeout(
    kernel_path: &Path,
    timeout: Duration,
) -> Result<Version, VersionProbeError> {
    #[cfg(unix)]
    fn prepare(pipe: &impl std::os::fd::AsRawFd) -> std::io::Result<()> {
        unsafe extern "C" {
            fn fcntl(fd: i32, cmd: i32, ...) -> i32;
        }
        #[cfg(any(target_os = "linux", target_os = "android"))]
        const NONBLOCK: i32 = 0x800;
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        const NONBLOCK: i32 = 0x4;
        let fd = pipe.as_raw_fd();
        let flags = unsafe { fcntl(fd, 3) };
        if flags < 0 || unsafe { fcntl(fd, 4, flags | NONBLOCK) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    #[cfg(windows)]
    fn prepare(_pipe: &impl std::os::windows::io::AsRawHandle) -> std::io::Result<()> {
        Ok(())
    }

    #[cfg(unix)]
    fn available(pipe: &mut impl Read, buffer: &mut [u8]) -> std::io::Result<usize> {
        match pipe.read(buffer) {
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => Ok(0),
            result => result,
        }
    }

    #[cfg(windows)]
    fn available(
        pipe: &mut (impl Read + std::os::windows::io::AsRawHandle),
        buffer: &mut [u8],
    ) -> std::io::Result<usize> {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn PeekNamedPipe(
                handle: std::os::windows::io::RawHandle,
                buffer: *mut std::ffi::c_void,
                size: u32,
                read: *mut u32,
                available: *mut u32,
                left: *mut u32,
            ) -> i32;
        }
        let mut count = 0;
        let ok = unsafe {
            PeekNamedPipe(
                pipe.as_raw_handle(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &mut count,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            let error = std::io::Error::last_os_error();
            return if error.raw_os_error() == Some(109) {
                Ok(0)
            } else {
                Err(error)
            };
        }
        if count == 0 {
            return Ok(0);
        }
        let len = buffer.len().min(count as usize);
        pipe.read(&mut buffer[..len])
    }

    let mut command = Command::new(kernel_path);
    command.arg("--version").stdin(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(VersionProbeError::Spawn)?;
    let deadline = std::time::Instant::now() + timeout;
    let mut stdout_pipe = child.stdout.take().expect("piped stdout");
    let mut stderr_pipe = child.stderr.take().expect("piped stderr");
    if let Err(error) = prepare(&stdout_pipe).and_then(|()| prepare(&stderr_pipe)) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(VersionProbeError::Spawn(error));
    }
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut buffer = [0; 8192];
    let mut status = None;
    let mut interval = Duration::from_millis(2);
    let status = loop {
        if status.is_none() {
            match child.try_wait() {
                Ok(value) => status = value,
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(VersionProbeError::Spawn(error));
                }
            }
        }
        let reads = available(&mut stdout_pipe, &mut buffer)
            .inspect(|&count| {
                stdout.extend_from_slice(
                    &buffer[..count.min(65536usize.saturating_sub(stdout.len()))],
                );
            })
            .and_then(|out| {
                available(&mut stderr_pipe, &mut buffer).map(|count| {
                    stderr.extend_from_slice(
                        &buffer[..count.min(65536usize.saturating_sub(stderr.len()))],
                    );
                    (out, count)
                })
            });
        let (out, err) = match reads {
            Ok(reads) => reads,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(VersionProbeError::Spawn(error));
            }
        };
        if let Some(status) = status
            && out == 0
            && err == 0
        {
            break status;
        }
        if std::time::Instant::now() >= deadline {
            if status.is_none() {
                let _ = child.kill();
                let _ = child.wait();
            }
            return Err(VersionProbeError::Timeout { timeout });
        }
        if out == 0 && err == 0 {
            std::thread::sleep(
                interval.min(deadline.saturating_duration_since(std::time::Instant::now())),
            );
            interval = (interval * 2).min(Duration::from_millis(20));
        }
    };
    let stdout = String::from_utf8_lossy(&stdout);
    if !status.success() {
        return Err(VersionProbeError::Exited {
            code: status.code(),
            detail: String::from_utf8_lossy(&stderr).trim().to_owned(),
        });
    }
    Version::from_cli_output(&stdout).map_err(|source| VersionProbeError::Unparsable {
        output: stdout.trim().to_owned(),
        source,
    })
}

#[derive(Debug)]
pub enum VersionProbeError {
    Spawn(std::io::Error),
    Exited {
        code: Option<i32>,
        detail: String,
    },
    Unparsable {
        output: String,
        source: xrz_core::update::VersionError,
    },
    Timeout {
        timeout: Duration,
    },
}

impl fmt::Display for VersionProbeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Spawn(error) => match error.kind() {
                std::io::ErrorKind::NotFound => write!(f, "内核文件不存在或已损坏"),
                std::io::ErrorKind::PermissionDenied => write!(f, "没有权限执行内核文件"),
                _ => match error.raw_os_error() {
                    Some(code) => write!(f, "无法启动内核文件（系统错误码 {code}）"),
                    None => write!(f, "无法启动内核文件"),
                },
            },
            Self::Exited { code, .. } => match code {
                Some(code) => write!(
                    f,
                    "内核无法应答版本查询（退出码 {code}），可能不是有效的内核文件"
                ),
                None => write!(f, "内核无法应答版本查询，可能不是有效的内核文件"),
            },
            Self::Unparsable { .. } => {
                write!(f, "内核版本输出无法识别，可能不是有效的内核文件")
            }
            Self::Timeout { timeout } => write!(
                f,
                "内核在 {} 秒内未应答版本查询，已终止探测",
                timeout.as_secs_f64()
            ),
        }
    }
}

impl std::error::Error for VersionProbeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Spawn(error) => Some(error),
            Self::Unparsable { source, .. } => Some(source),
            Self::Exited { .. } | Self::Timeout { .. } => None,
        }
    }
}

#[derive(serde::Deserialize)]
struct ReleaseJson {
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    tag_name: String,
    #[serde(default)]
    assets: Vec<AssetJson>,
}

#[derive(serde::Deserialize)]
struct AssetJson {
    name: String,
    browser_download_url: String,
    state: Option<String>,
    size: Option<i64>,
}

#[derive(Debug)]
pub enum UpdateError {
    NoRelease {
        repo: String,
    },
    NotFound {
        url: String,
    },
    Unauthorized {
        status: u16,
        url: String,
    },
    Http {
        status: u16,
        url: String,
    },
    Network {
        url: String,
        detail: String,
    },
    BadRelease {
        detail: String,
    },
    MissingUrl {
        name: String,
    },
    Checksum(xrz_core::update::ChecksumError),
    ChecksumEncoding,
    ChecksumMismatch {
        asset: String,
        expected: String,
        actual: String,
    },
    Transfer {
        url: String,
        detail: String,
    },
    TooLarge {
        url: String,
        limit: u64,
    },
    Cancelled,
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
}

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoRelease { .. } => {
                write!(f, "XUN 发布源没有可用的稳定版本")
            }
            Self::NotFound { .. } => write!(f, "发布里找不到要下载的文件"),
            Self::Unauthorized { .. } => write!(f, "内核发布源拒绝了访问令牌，请清除或更换令牌"),
            Self::Http { status, .. } => write!(f, "内核发布源暂时不可用（状态码 {status}）"),
            Self::Network { .. } => write!(f, "无法连接内核发布源，请检查网络"),
            Self::BadRelease { .. } => write!(f, "内核发布信息无法解析"),
            Self::MissingUrl { .. } => write!(f, "发布里缺少要下载的文件"),
            Self::Checksum(_) | Self::ChecksumEncoding => write!(f, "校验文件格式无法识别"),
            Self::ChecksumMismatch { .. } => write!(f, "下载文件与校验和不一致，已丢弃"),
            Self::Transfer { .. } => write!(f, "下载中断"),
            Self::TooLarge { limit, .. } => write!(f, "下载内容超过 {limit} 字节上限"),
            Self::Cancelled => write!(f, "下载已取消"),
            Self::Io { source, .. } => match source.kind() {
                std::io::ErrorKind::PermissionDenied => write!(f, "没有权限读写下载目录"),
                std::io::ErrorKind::StorageFull => write!(f, "磁盘空间不足"),
                _ => write!(f, "读写下载文件失败"),
            },
        }
    }
}

impl std::error::Error for UpdateError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Checksum(source) => Some(source),
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::{Arc, Mutex};
    use std::thread;

    use xrz_core::update::{Arch, Os};

    const LINUX: Platform = Platform {
        os: Os::Linux,
        arch: Arch::X86_64,
    };
    const ASSET: &str = "xun-0.9.0-linux-x86_64";
    const CHECKSUM: &str = "xun-0.9.0-linux-x86_64.sha256";

    struct Reply {
        status: &'static str,
        content_type: &'static str,
        declared_length: Option<usize>,
        body: Vec<u8>,
    }

    impl Reply {
        fn ok(content_type: &'static str, body: Vec<u8>) -> Self {
            Self {
                status: "200 OK",
                content_type,
                declared_length: None,
                body,
            }
        }

        fn status(status: &'static str) -> Self {
            Self {
                status,
                content_type: "text/plain",
                declared_length: Some(0),
                body: Vec::new(),
            }
        }
    }

    type Factory = Box<dyn FnOnce(&str) -> Reply + Send>;

    fn json(body: impl FnOnce(&str) -> String + Send + 'static) -> Factory {
        Box::new(move |base| Reply::ok("application/json", body(base).into_bytes()))
    }

    fn bytes(content_type: &'static str, body: Vec<u8>) -> Factory {
        Box::new(move |_| Reply::ok(content_type, body))
    }

    fn status(status: &'static str) -> Factory {
        Box::new(move |_| Reply::status(status))
    }

    fn truncated(body: Vec<u8>, declared_length: usize) -> Factory {
        Box::new(move |_| Reply {
            status: "200 OK",
            content_type: "application/octet-stream",
            declared_length: Some(declared_length),
            body,
        })
    }

    #[derive(Debug)]
    struct RecordedRequest {
        path: String,
        headers: Vec<(String, String)>,
    }

    impl RecordedRequest {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(header, _)| header == name)
                .map(|(_, value)| value.as_str())
        }
    }

    fn serve(replies: Vec<Factory>) -> (String, Arc<Mutex<Vec<RecordedRequest>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
        let base = format!("http://{}", listener.local_addr().expect("addr"));
        let log = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&log);
        let thread_base = base.clone();
        thread::spawn(move || {
            for reply in replies {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let request = read_request(&mut stream);
                recorded.lock().expect("request log").push(request);
                let reply = reply(&thread_base);
                let length = reply.declared_length.unwrap_or(reply.body.len());
                let head = format!(
                    "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n",
                    reply.status, reply.content_type
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&reply.body);
                let _ = stream.flush();
            }
        });
        (base, log)
    }

    fn read_request(stream: &mut TcpStream) -> RecordedRequest {
        let mut buffer = Vec::new();
        let mut chunk = [0u8; 1024];
        while !buffer.windows(4).any(|window| window == b"\r\n\r\n") {
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(read) => buffer.extend_from_slice(&chunk[..read]),
            }
        }
        let text = String::from_utf8_lossy(&buffer);
        let mut lines = text.split("\r\n");
        let path = lines
            .next()
            .and_then(|line| line.split(' ').nth(1))
            .unwrap_or_default()
            .to_owned();
        let headers = lines
            .take_while(|line| !line.is_empty())
            .filter_map(|line| line.split_once(':'))
            .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned()))
            .collect();
        RecordedRequest { path, headers }
    }

    fn release_json(base: &str) -> String {
        format!(
            r#"[{{"tag_name":"v0.9.0","assets":[
                {{"name":"{ASSET}","browser_download_url":"{base}/asset","state":"uploaded","size":1}},
                {{"name":"{CHECKSUM}","browser_download_url":"{base}/checksum","state":"uploaded","size":1}}
            ]}}]"#
        )
    }

    fn release_at(base: &str) -> Release {
        Release {
            latest: LatestRelease {
                tag: "v0.9.0".to_owned(),
                assets: vec![ASSET.to_owned(), CHECKSUM.to_owned()],
            },
            urls: vec![
                (ASSET.to_owned(), format!("{base}/asset")),
                (CHECKSUM.to_owned(), format!("{base}/checksum")),
            ],
        }
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        let mut hasher = Hasher::new();
        hasher.update(bytes);
        hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    fn checksum_text(payload: &[u8]) -> Vec<u8> {
        format!("{}  {ASSET}\n", sha256_hex(payload)).into_bytes()
    }

    fn client(base: &str, token: Option<&str>) -> Client {
        Client::with_endpoint("owner/repo", base, token.map(str::to_owned), None)
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "xrz-app-update-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    #[test]
    fn check_walks_past_legacy_tags_and_ignores_drafts_and_incomplete_assets() {
        let (base, requests) = serve(vec![
            json(|_| {
                serde_json::to_string(&vec![serde_json::json!({"tag_name":"kernel-v3.0.0"}); 30])
                    .unwrap()
            }),
            json(|base| {
                let mut list: Vec<serde_json::Value> =
                    serde_json::from_str(&release_json(base)).unwrap();
                let row = &list[0];
                let newer = |version: &str| {
                    serde_json::from_str::<serde_json::Value>(
                        &row.to_string().replace("0.9.0", version),
                    )
                    .unwrap()
                };
                let mut draft = newer("9.0.0");
                draft["draft"] = true.into();
                let mut pre = newer("8.0.0");
                pre["prerelease"] = true.into();
                let mut partial = newer("7.0.0");
                partial["assets"].as_array_mut().unwrap().pop();
                let mut uploading = newer("6.0.0");
                uploading["assets"][0]["state"] = "starter".into();
                let mut empty_checksum = newer("5.0.0");
                empty_checksum["assets"][1]["size"] = 0.into();
                let other = newer("0.8.0");
                list.extend([draft, pre, partial, uploading, empty_checksum, other]);
                serde_json::to_string(&list).unwrap()
            }),
        ]);
        let selected = client(&base, None).check_for(Some(LINUX)).unwrap();
        assert_eq!(selected.latest.tag, "v0.9.0");
        assert!(requests.lock().unwrap()[1].path.ends_with("&page=2"));
        let (base, _) = serve(vec![json(|_| {
            r#"[{"tag_name":"kernel-v2.0.0"},{"tag_name":"v1.0.0-rc1"}]"#.into()
        })]);
        assert!(matches!(
            client(&base, None).check(),
            Err(UpdateError::NoRelease { .. })
        ));
    }

    #[test]
    fn incomplete_kernel_assets_have_no_download_urls() {
        let mut rows: serde_json::Value =
            serde_json::from_str(&release_json("https://example.invalid")).unwrap();
        rows[0]["assets"][0]["size"] = 0.into();
        rows[0]["assets"][1]["state"] = "starter".into();
        let json: ReleaseJson = serde_json::from_value(rows[0].take()).unwrap();
        let release = Release::from(json);
        assert!(release.latest.assets.is_empty());
        assert_eq!(release.url(ASSET), None);
        assert_eq!(release.url(CHECKSUM), None);
        assert!(matches!(
            release.decide(None, LINUX),
            Err(DecisionError::MissingAsset { .. })
        ));
    }

    fn app_release_row(version: &str, assets: &[&str]) -> serde_json::Value {
        serde_json::json!({
            "tag_name": format!("v{version}"),
            "assets": assets
                .iter()
                .map(|name| serde_json::json!({
                    "name": name,
                    "state": "uploaded",
                    "size": 1,
                    "browser_download_url": format!("https://example.invalid/{name}")
                }))
                .collect::<Vec<_>>()
        })
    }

    fn app_releases(rows: Vec<serde_json::Value>) -> Factory {
        json(move |_| serde_json::to_string(&rows).unwrap())
    }

    #[test]
    fn app_check_requires_uploaded_packages_with_positive_sizes() {
        let package = |version: &str| {
            app_release_row(
                version,
                &[&format!("xun-desktop-{version}-linux-x86_64.deb")],
            )
        };
        let mut uploading = package("5.0.0");
        uploading["assets"][0]["state"] = "starter".into();
        let mut empty = package("4.0.0");
        empty["assets"][0]["size"] = 0.into();
        let mut negative = package("3.0.0");
        negative["assets"][0]["size"] = (-1).into();
        let mut missing_state = package("2.0.0");
        missing_state["assets"][0]
            .as_object_mut()
            .unwrap()
            .remove("state");
        let mut missing_size = package("1.0.0");
        missing_size["assets"][0]
            .as_object_mut()
            .unwrap()
            .remove("size");
        let (base, _) = serve(vec![app_releases(vec![
            uploading,
            empty,
            negative,
            missing_state,
            missing_size,
            package("0.9.0"),
        ])]);
        assert_eq!(
            client(&base, None).check_app(LINUX).unwrap(),
            version("0.9.0")
        );
    }

    #[test]
    fn app_asset_matching_requires_current_platform_official_package() {
        let macos = Platform {
            os: Os::Macos,
            arch: Arch::Aarch64,
        };
        let windows = Platform {
            os: Os::Windows,
            arch: Arch::X86_64,
        };
        let latest = version("0.2.0");
        assert!(app_asset_present(
            &latest,
            &["xun-desktop-0.2.0-windows-x86_64.zip".into()],
            windows
        ));
        assert!(app_asset_present(
            &latest,
            &["xun-desktop-0.2.0-macos-aarch64.zip".into()],
            macos
        ));
        for extension in LINUX_PACKAGE_EXTENSIONS {
            let asset = format!("xun-desktop-0.2.0-linux-x86_64.{extension}");
            assert!(app_asset_present(&latest, &[asset], LINUX), "{extension}");
        }
        assert!(!app_asset_present(
            &latest,
            &["xun-desktop-0.2.0-windows-x86_64.exe".into()],
            windows
        ));
        assert!(!app_asset_present(
            &latest,
            &["xun-0.2.0-windows-x86_64.exe".into()],
            windows
        ));
        assert!(!app_asset_present(
            &latest,
            &["xun-desktop-0.1.0-windows-x86_64.zip".into()],
            windows
        ));
        assert!(!app_asset_present(
            &latest,
            &["xun-desktop-0.2.0-macos-x86_64.zip".into()],
            macos
        ));
        assert!(!app_asset_present(
            &latest,
            &["xun-desktop-0.2.0-linux-aarch64.deb".into()],
            LINUX
        ));
        assert!(!app_asset_present(
            &latest,
            &["xun-desktop-0.2.0-linux-x86_64.deb".into()],
            Platform {
                os: Os::Linux,
                arch: Arch::Aarch64,
            }
        ));
    }

    #[test]
    fn app_channel_validates_windows_legacy_tag_platform_and_numeric_order() {
        let windows = Platform {
            os: Os::Windows,
            arch: Arch::X86_64,
        };
        let preview = UpdateChannel::Preview;
        let mut legacy = app_release_row("0.2.0", &["xun-desktop-0.2.0-windows-x86_64.zip"]);
        legacy["tag_name"] = WINDOWS_PREVIEW.into();
        legacy["prerelease"] = true.into();
        let pre = |name: &str| {
            let mut row =
                app_release_row(name, &[&format!("xun-desktop-{name}-windows-x86_64.zip")]);
            row["prerelease"] = true.into();
            row
        };
        let legacy_only = || app_releases(vec![legacy.clone()]);
        let (base, _) = serve(vec![
            legacy_only(),
            legacy_only(),
            legacy_only(),
            app_releases(vec![
                pre("0.2.0-preview.10"),
                pre("0.2.0-preview.2"),
                pre("5.0.0-dev.1"),
                pre("6.0.0-preview.01"),
                pre("7.0.0-rc.2/path"),
            ]),
            app_releases(vec![
                pre("0.2.0-rc.2"),
                app_release_row("0.2.0", &["xun-desktop-0.2.0-windows-x86_64.zip"]),
            ]),
        ]);
        let c = client(&base, None);
        let found = c.check_app_channel(windows, preview).unwrap();
        assert_eq!(found.version, version("0.2.0-preview.1"));
        assert_eq!(found.tag(), WINDOWS_PREVIEW);
        assert!(found.is_unsigned_preview());
        assert!(matches!(
            c.check_app(windows),
            Err(UpdateError::NoRelease { .. })
        ));
        assert!(matches!(
            c.check_app_channel(LINUX, preview),
            Err(UpdateError::NoRelease { .. })
        ));
        let modern = c.check_app_channel(windows, preview).unwrap();
        assert_eq!(modern.tag(), "v0.2.0-preview.10");
        assert!(modern.is_unsigned_preview());
        let stable = c.check_app_channel(windows, preview).unwrap();
        assert_eq!(stable.tag(), "v0.2.0");
        assert!(!stable.is_unsigned_preview());
    }

    #[test]
    fn rc_and_other_platform_previews_have_unverified_signatures() {
        for (platform, version, package) in [
            (WINDOWS_X64, "0.3.0-rc.2", "windows-x86_64.zip"),
            (LINUX, "0.3.0-preview.3", "linux-x86_64.deb"),
            (
                Platform::new(Os::Macos, Arch::Aarch64),
                "0.3.0-preview.3",
                "macos-aarch64.zip",
            ),
            (
                Platform::new(Os::Windows, Arch::Aarch64),
                "0.3.0-preview.3",
                "windows-aarch64.zip",
            ),
        ] {
            let row = app_release_row(version, &[&format!("xun-desktop-{version}-{package}")]);
            let json: ReleaseJson = serde_json::from_value(row).unwrap();
            let app =
                AppRelease::candidate(&Release::from(json), true, platform, UpdateChannel::Preview)
                    .unwrap();
            assert!(!app.is_unsigned_preview(), "{package} {version}");
        }
    }

    #[test]
    fn app_check_selects_highest_stable_release_with_current_platform_package() {
        let windows = Platform {
            os: Os::Windows,
            arch: Arch::X86_64,
        };
        let rows = vec![
            {
                let mut row = app_release_row("9.0.0", &["xun-desktop-9.0.0-windows-x86_64.zip"]);
                row["draft"] = true.into();
                row
            },
            {
                let mut row = app_release_row("8.0.0", &["xun-desktop-8.0.0-windows-x86_64.zip"]);
                row["prerelease"] = true.into();
                row
            },
            app_release_row("7.0.0-rc.1", &["xun-desktop-7.0.0-rc.1-windows-x86_64.zip"]),
            app_release_row(
                "6.0.0",
                &[
                    "xun-6.0.0-windows-x86_64.exe",
                    "xun-6.0.0-windows-x86_64.sha256",
                ],
            ),
            app_release_row("5.0.0", &["xun-desktop-5.0.0-macos-x86_64.zip"]),
            app_release_row("0.2.0", &["xun-desktop-0.2.0-windows-x86_64.zip"]),
            app_release_row("0.1.0", &["xun-desktop-0.1.0-windows-x86_64.zip"]),
        ];
        let (base, requests) = serve(vec![app_releases(rows)]);
        let selected = client(&base, None).check_app(windows).expect("check app");
        assert_eq!(selected, version("0.2.0"));
        let recorded = requests.lock().expect("log");
        assert_eq!(
            recorded[0].path,
            "/repos/owner/repo/releases?per_page=30&page=1"
        );
        assert_eq!(recorded[0].header("authorization"), None);
    }

    #[test]
    fn app_check_rejects_incomplete_ranking_after_twenty_full_pages() {
        let (base, requests) = serve(
            (0..20)
                .map(|_| {
                    app_releases(vec![
                        app_release_row(
                            "1.2.3",
                            &["xun-desktop-1.2.3-linux-x86_64.deb"]
                        );
                        30
                    ])
                })
                .collect(),
        );
        assert!(
            matches!(client(&base, None).check_app(LINUX), Err(UpdateError::BadRelease {detail}) if detail.contains("发行列表过长"))
        );
        assert_eq!(requests.lock().unwrap().len(), 20);
    }

    #[test]
    fn app_check_cancels_before_request_and_between_pages() {
        let check = AppCheck::new(Duration::from_secs(5));
        let cancel = check.clone();
        let (base, requests) = serve(vec![json(move |_| {
            cancel.cancel();
            serde_json::to_string(&vec![app_release_row("1.2.3", &[]); 30]).unwrap()
        })]);
        let client = client(&base, None);
        for _ in 0..2 {
            assert!(matches!(
                client.check_app_with_budget(LINUX, UpdateChannel::Stable, &check),
                Err(UpdateError::Cancelled)
            ));
        }
        assert_eq!(requests.lock().unwrap().len(), 1);
    }

    #[test]
    fn app_check_deadline_bounds_slow_release_response() {
        let (base, _) = serve(vec![json(|_| {
            thread::sleep(Duration::from_secs(2));
            "[]".into()
        })]);
        let check = AppCheck::new(Duration::from_millis(200));
        let start = Instant::now();
        let result =
            client(&base, None).check_app_with_budget(LINUX, UpdateChannel::Stable, &check);
        assert!(matches!(
            result,
            Err(UpdateError::Network { .. } | UpdateError::Cancelled)
        ));
        assert!(start.elapsed() < Duration::from_millis(1500));
    }

    #[test]
    fn app_check_walks_pages_and_reports_no_match_as_no_release() {
        let (base, requests) = serve(vec![
            app_releases(
                (0..30)
                    .map(|index| {
                        let version = format!("2.{index}.0");
                        let asset = format!("xun-desktop-{version}-macos-x86_64.zip");
                        app_release_row(&version, &[asset.as_str()])
                    })
                    .collect(),
            ),
            app_releases(vec![app_release_row(
                "0.3.0",
                &["xun-desktop-0.3.0-linux-x86_64.deb"],
            )]),
        ]);
        assert_eq!(
            client(&base, None).check_app(LINUX).expect("check app"),
            version("0.3.0")
        );
        assert!(requests.lock().expect("log")[1].path.ends_with("&page=2"));

        let (base, _) = serve(vec![app_releases(vec![app_release_row(
            "9.0.0",
            &[
                "xun-9.0.0-linux-x86_64",
                "xun-desktop-9.0.0-macos-x86_64.zip",
            ],
        )])]);
        assert!(matches!(
            client(&base, None).check_app(LINUX),
            Err(UpdateError::NoRelease { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn first_install_can_probe_verified_download_before_placement() {
        use std::os::unix::fs::PermissionsExt;
        let kernel = b"#!/bin/sh\nprintf 'xun 0.9.0\\n'\n";
        let (base, _) = serve(vec![
            bytes("text/plain", checksum_text(kernel)),
            bytes("application/octet-stream", kernel.to_vec()),
        ]);
        let dir = temp_dir("first-install");
        let path = client(&base, None)
            .download_verified(&release_at(&base), ASSET, CHECKSUM, &dir, |_| true)
            .unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            installed_version(&path).unwrap(),
            Version::parse("0.9.0").unwrap()
        );
        let target = crate::install::place(&path, &dir).unwrap();
        assert_eq!(
            installed_version(&target).unwrap(),
            Version::parse("0.9.0").unwrap()
        );
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn check_reads_the_latest_release_and_sends_the_token() {
        let (base, requests) = serve(vec![json(release_json)]);
        let release = client(&base, Some("t0k3n")).check().expect("check");
        assert_eq!(release.latest.tag, "v0.9.0");
        assert_eq!(
            release.latest.assets,
            vec![ASSET.to_owned(), CHECKSUM.to_owned()]
        );
        assert_eq!(release.url(ASSET), Some(format!("{base}/asset").as_str()));
        assert!(matches!(
            release.decide(None, LINUX).unwrap(),
            Decision::Available { .. }
        ));

        let recorded = requests.lock().expect("log");
        assert_eq!(recorded.len(), 1);
        assert_eq!(
            recorded[0].path,
            "/repos/owner/repo/releases?per_page=30&page=1"
        );
        assert_eq!(recorded[0].header("authorization"), Some("Bearer t0k3n"));
    }

    #[test]
    fn check_without_a_token_sends_no_authorization() {
        let (base, requests) = serve(vec![json(release_json)]);
        client(&base, None).check().expect("check");
        let recorded = requests.lock().expect("log");
        assert_eq!(recorded[0].header("authorization"), None);
    }

    #[test]
    fn token_scope_covers_only_github_controlled_hosts() {
        for url in [
            "https://api.github.com/repos/owner/repo/releases/latest",
            "https://github.com/owner/repo/releases/download/v1/kernel",
            "https://objects.githubusercontent.com/signed-asset-path",
        ] {
            assert!(token_scope(url), "{url} 应在 GitHub 信任域内");
        }
        for url in [
            "https://evil.example.com/kernel",
            "https://github.com.evil.com/asset",
            "https://github.com:8443/asset",
            "http://localhost:3999/asset",
            "not-a-url",
        ] {
            assert!(!token_scope(url), "{url} 不应在信任域内");
        }
    }

    #[test]
    fn download_requests_outside_the_api_host_carry_no_token() {
        let (asset_base, asset_requests) = serve(vec![
            bytes("text/plain", checksum_text(b"the asset bytes")),
            bytes("application/octet-stream", b"the asset bytes".to_vec()),
        ]);
        let (api_base, api_requests) = serve(vec![json(move |_| release_json(&asset_base))]);

        let client = client(&api_base, Some("t0k3n"));
        let release = client.check().expect("check");
        let dir = temp_dir("token-scope");
        client
            .download_verified(&release, ASSET, CHECKSUM, &dir, |_| true)
            .expect("download");

        let api = api_requests.lock().expect("log");
        assert_eq!(api.len(), 1);
        assert_eq!(
            api[0].header("authorization"),
            Some("Bearer t0k3n"),
            "API 请求仍携带 token"
        );
        drop(api);
        let downloads = asset_requests.lock().expect("log");
        assert_eq!(downloads.len(), 2, "校验文件与资产各一次");
        assert!(
            downloads
                .iter()
                .all(|request| request.header("authorization").is_none()),
            "token 不随下载请求离开 API 端点"
        );
        drop(downloads);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_reports_missing_release_and_rejected_token() {
        let (base, _) = serve(vec![status("404 Not Found")]);
        let error = client(&base, None).check().unwrap_err();
        assert!(matches!(error, UpdateError::NoRelease { .. }), "{error}");

        let (base, _) = serve(vec![status("401 Unauthorized")]);
        let error = client(&base, Some("bad")).check().unwrap_err();
        assert!(
            matches!(error, UpdateError::Unauthorized { status: 401, .. }),
            "{error}"
        );
        assert!(error.to_string().contains("访问令牌"), "{error}");
    }

    #[test]
    fn check_rejects_a_json_shape_it_does_not_know() {
        let (base, _) = serve(vec![bytes("application/json", b"{}".to_vec())]);
        let error = client(&base, None).check().unwrap_err();
        assert!(matches!(error, UpdateError::BadRelease { .. }), "{error}");
    }

    #[test]
    fn geo_compares_the_upstream_hash_only_with_an_exact_local_supplement() {
        let dir = temp_dir("geo-supplement");
        let payload = b"upstream";
        let suffix = b"local";
        let sum = format!("{}  geosite.dat\n", sha256_hex(payload));
        let (base, requests) = serve(vec![
            bytes("text/plain", sum.as_bytes().to_vec()),
            bytes("text/plain", sum.as_bytes().to_vec()),
            bytes("text/plain", sum.as_bytes().to_vec()),
            bytes("application/octet-stream", payload.to_vec()),
            bytes("text/plain", sum.into_bytes()),
            bytes("application/octet-stream", payload.to_vec()),
        ]);
        let client = client(&base, None);
        let check = |suffix| {
            client
                .stage_geo_if_changed(
                    &format!("{base}/asset"),
                    &format!("{base}/checksum"),
                    "geosite.dat",
                    &dir,
                    suffix,
                    |_| true,
                )
                .unwrap()
        };
        fs::write(dir.join("geosite.dat"), b"upstreamlocal").unwrap();
        assert_eq!(check(Some(suffix)), GeoStage::Current);
        assert_eq!(requests.lock().unwrap().len(), 1);
        fs::write(dir.join("geosite.dat"), payload).unwrap();
        assert_eq!(check(Some(suffix)), GeoStage::CheckSupplement);
        assert_eq!(requests.lock().unwrap().len(), 2);
        fs::write(dir.join("geosite.dat"), b"upstreamlocal").unwrap();
        assert_eq!(check(None), GeoStage::Downloaded);
        fs::write(dir.join("geosite.dat"), b"upstreamother").unwrap();
        assert_eq!(check(Some(suffix)), GeoStage::Downloaded);
        assert_eq!(requests.lock().unwrap().len(), 6);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn geo_skips_verified_local_bytes_and_fetches_only_changed_files() {
        let dir = temp_dir("geo-unchanged");
        let path = dir.join("geosite.dat");
        let payload = b"new geo database";
        let sum = format!("{}  geosite.dat\n", sha256_hex(payload));
        let (base, requests) = serve(vec![
            bytes("text/plain", sum.as_bytes().to_vec()),
            bytes("text/plain", sum.into_bytes()),
            bytes("application/octet-stream", payload.to_vec()),
        ]);
        let client = client(&base, None);
        let check = || {
            client
                .stage_geo_if_changed(
                    &format!("{base}/asset"),
                    &format!("{base}/checksum"),
                    "geosite.dat",
                    &dir,
                    None,
                    |_| true,
                )
                .unwrap()
        };
        fs::write(&path, payload).unwrap();
        let modified = path.metadata().unwrap().modified().unwrap();
        assert_eq!(check(), GeoStage::Current);
        assert_eq!(requests.lock().unwrap().len(), 1);
        assert_eq!(path.metadata().unwrap().modified().unwrap(), modified);
        assert!(!dir.join("geosite.dat.part").exists());
        fs::write(&path, b"old geo database").unwrap();
        assert_eq!(check(), GeoStage::Downloaded);
        assert_eq!(fs::read(&path).unwrap(), b"old geo database");
        assert_eq!(fs::read(dir.join("geosite.dat.part")).unwrap(), payload);
        assert_eq!(
            requests
                .lock()
                .unwrap()
                .iter()
                .map(|r| r.path.as_str())
                .collect::<Vec<_>>(),
            ["/checksum", "/checksum", "/asset"]
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn download_verified_writes_the_asset_and_reports_progress() {
        let payload: Vec<u8> = (0..200 * 1024).map(|index| (index % 251) as u8).collect();
        let (base, requests) = serve(vec![
            bytes("text/plain", checksum_text(&payload)),
            bytes("application/octet-stream", payload.clone()),
        ]);

        let dir = temp_dir("download-ok");
        let mut events = Vec::new();
        let path = client(&base, None)
            .download_verified(&release_at(&base), ASSET, CHECKSUM, &dir, |progress| {
                events.push(progress);
                true
            })
            .expect("download");
        assert_eq!(path, dir.join(ASSET));
        assert_eq!(fs::read(&path).expect("read back"), payload);
        assert!(
            !dir.join(format!("{ASSET}.part")).exists(),
            "不该留下 .part"
        );

        let total = Some(payload.len() as u64);
        assert_eq!(
            events.first().copied(),
            Some(Progress { received: 0, total })
        );
        assert_eq!(
            events.last().copied(),
            Some(Progress {
                received: payload.len() as u64,
                total
            })
        );
        assert!(
            events
                .windows(2)
                .all(|pair| pair[0].received <= pair[1].received),
            "进度只增不减: {events:?}"
        );
        assert!(events.len() > 2, "200 KiB 应分块回调: {} 次", events.len());

        let recorded = requests.lock().expect("log");
        assert_eq!(recorded.len(), 2);
        assert_eq!(recorded[0].path, "/checksum");
        assert_eq!(recorded[1].path, "/asset");
        drop(recorded);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn download_rejects_a_checksum_mismatch_and_leaves_no_file() {
        let (base, _) = serve(vec![
            bytes("text/plain", checksum_text(b"the published bytes")),
            bytes("application/octet-stream", b"some other bytes".to_vec()),
        ]);
        let dir = temp_dir("download-mismatch");
        let error = client(&base, None)
            .download_verified(&release_at(&base), ASSET, CHECKSUM, &dir, |_| true)
            .unwrap_err();
        assert!(
            matches!(error, UpdateError::ChecksumMismatch { .. }),
            "{error}"
        );
        assert!(!dir.join(ASSET).exists(), "校验失败不应留下文件");
        assert!(
            !dir.join(format!("{ASSET}.part")).exists(),
            "临时文件应清掉"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_checksum_encoding_is_not_a_transfer_failure() {
        let (base, requests) = serve(vec![bytes("text/plain", vec![0xff])]);
        let dir = temp_dir("checksum-encoding");
        let error = client(&base, None)
            .download_verified(&release_at(&base), ASSET, CHECKSUM, &dir, |_| false)
            .unwrap_err();
        assert!(matches!(error, UpdateError::ChecksumEncoding));
        assert_eq!(requests.lock().unwrap().len(), 1);
        assert!(!dir.join(ASSET).exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn cancellation_before_first_byte_precedes_a_truncated_body() {
        for cancel in [true, false] {
            let (base, _) = serve(vec![
                bytes("text/plain", checksum_text(b"payload")),
                truncated(vec![], 7),
            ]);
            let dir = temp_dir("cancel-before-first-byte");
            let part = dir.join(format!("{ASSET}.part"));
            fs::write(&part, b"stale").unwrap();
            let mut calls = 0;
            let error = client(&base, None)
                .download_verified(&release_at(&base), ASSET, CHECKSUM, &dir, |progress| {
                    calls += 1;
                    assert_eq!(progress.received, 0);
                    !cancel
                })
                .unwrap_err();
            assert_eq!(calls, 1);
            if cancel {
                assert!(matches!(error, UpdateError::Cancelled), "{error}");
            } else {
                assert!(matches!(error, UpdateError::Transfer { .. }), "{error}");
            }
            assert!(!part.exists());
            assert!(!dir.join(ASSET).exists());
            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn download_stops_when_the_progress_callback_aborts() {
        let payload: Vec<u8> = (0..200 * 1024).map(|index| (index % 251) as u8).collect();
        let (base, _) = serve(vec![
            bytes("text/plain", checksum_text(&payload)),
            bytes("application/octet-stream", payload.clone()),
        ]);

        let dir = temp_dir("download-cancel");
        let error = client(&base, None)
            .download_verified(&release_at(&base), ASSET, CHECKSUM, &dir, |progress| {
                progress.received == 0
            })
            .unwrap_err();
        assert!(matches!(error, UpdateError::Cancelled), "{error}");
        assert!(!dir.join(ASSET).exists(), "取消不应留下成品文件");
        assert!(
            !dir.join(format!("{ASSET}.part")).exists(),
            "取消应清掉临时文件"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn streamed_download_over_the_cap_errors_and_cleans_the_part() {
        let payload: Vec<u8> = (0..128 * 1024).map(|index| (index % 251) as u8).collect();
        let (base, _) = serve(vec![bytes("application/octet-stream", payload)]);
        let dir = temp_dir("download-cap");
        let error = client(&base, None)
            .stream_to_part(
                &format!("{base}/asset"),
                ASSET,
                Sha256::from_bytes([0u8; 32]),
                &dir,
                |_| true,
                64 * 1024,
            )
            .unwrap_err();
        assert!(
            matches!(error, UpdateError::TooLarge { limit, .. } if limit == 64 * 1024),
            "{error}"
        );
        assert!(
            !dir.join(format!("{ASSET}.part")).exists(),
            "超限应清掉临时文件"
        );
        assert!(!dir.join(ASSET).exists(), "超限不应留下成品文件");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn oversized_checksum_body_is_an_error() {
        let (base, _) = serve(vec![bytes("text/plain", vec![b'0'; 8 * 1024])]);
        let error = client(&base, None)
            .fetch_checksum(&format!("{base}/checksum"), ASSET, 1024)
            .unwrap_err();
        assert!(
            matches!(error, UpdateError::TooLarge { limit, .. } if limit == 1024),
            "{error}"
        );
    }

    #[test]
    fn download_fails_on_a_truncated_body_and_leaves_no_file() {
        let payload = vec![7u8; 64 * 1024];
        let (base, _) = serve(vec![
            bytes("text/plain", checksum_text(&payload)),
            truncated(payload[..1000].to_vec(), payload.len()),
        ]);
        let dir = temp_dir("download-truncated");
        let error = client(&base, None)
            .download_verified(&release_at(&base), ASSET, CHECKSUM, &dir, |_| true)
            .unwrap_err();
        assert!(matches!(error, UpdateError::Transfer { .. }), "{error}");
        assert!(!dir.join(ASSET).exists(), "截断的下载不应留下文件");
        assert!(
            !dir.join(format!("{ASSET}.part")).exists(),
            "临时文件应清掉"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn download_cleans_the_part_when_rename_fails() {
        let payload: Vec<u8> = (0..64 * 1024).map(|index| (index % 251) as u8).collect();
        let (base, _) = serve(vec![
            bytes("text/plain", checksum_text(&payload)),
            bytes("application/octet-stream", payload.clone()),
        ]);
        let dir = temp_dir("download-rename-fail");
        fs::create_dir_all(dir.join(ASSET)).expect("预置同名目录");

        let error = client(&base, None)
            .download_verified(&release_at(&base), ASSET, CHECKSUM, &dir, |_| true)
            .unwrap_err();
        assert!(matches!(error, UpdateError::Io { .. }), "{error}");
        assert!(
            !dir.join(format!("{ASSET}.part")).exists(),
            "rename 失败应清掉已验证的 .part（单份事务不留残件）"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn download_without_a_published_url_is_an_error() {
        let release = Release {
            latest: LatestRelease {
                tag: "v0.9.0".to_owned(),
                assets: Vec::new(),
            },
            urls: Vec::new(),
        };
        let dir = temp_dir("download-no-url");
        let error = client("http://127.0.0.1:1", None)
            .download_verified(&release, ASSET, CHECKSUM, &dir, |_| true)
            .unwrap_err();
        assert!(matches!(error, UpdateError::MissingUrl { .. }), "{error}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn version_probe_reports_a_binary_that_cannot_start() {
        let error = installed_version(Path::new("/definitely/not/a/kernel")).unwrap_err();
        assert!(matches!(error, VersionProbeError::Spawn(_)), "{error:?}");
        let text = error.to_string();
        assert!(
            !text.contains("/definitely/not/a/kernel"),
            "错误文案不带绝对路径：{text}"
        );
    }

    #[test]
    fn version_probe_copy_is_chinese_without_raw_output() {
        let spawn = VersionProbeError::Spawn(std::io::Error::from(std::io::ErrorKind::NotFound));
        assert_eq!(spawn.to_string(), "内核文件不存在或已损坏");

        let denied =
            VersionProbeError::Spawn(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        assert_eq!(denied.to_string(), "没有权限执行内核文件");

        let exited = VersionProbeError::Exited {
            code: Some(1),
            detail: "Error: unknown flag --version".to_owned(),
        };
        let text = exited.to_string();
        assert!(text.contains("退出码 1"), "{text}");
        assert!(
            !text.contains("unknown flag"),
            "错误文案不带英文原文：{text}"
        );

        let signalled = VersionProbeError::Exited {
            code: None,
            detail: "kill: 9".to_owned(),
        };
        assert!(!signalled.to_string().contains("kill"), "{signalled}");

        let unparsable = VersionProbeError::Unparsable {
            output: "Fatal: not a kernel".to_owned(),
            source: xrz_core::update::VersionError::Shape {
                input: "Fatal: not a kernel".to_owned(),
            },
        };
        let text = unparsable.to_string();
        assert!(!text.contains("Fatal"), "错误文案不带原始输出：{text}");

        let timeout = VersionProbeError::Timeout {
            timeout: Duration::from_secs(5),
        };
        assert!(timeout.to_string().contains("5 秒"), "{timeout}");
    }

    #[cfg(unix)]
    #[test]
    fn version_probe_reads_the_cli_version_line() {
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_dir("version");
        let fake = dir.join("xun");
        fs::write(&fake, b"#!/bin/sh\necho 'xun 1.2.3-rc.1'\n").expect("写假内核");
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).expect("chmod");

        let mut version = None;
        for _ in 0..50 {
            match installed_version(&fake) {
                Ok(parsed) => {
                    version = Some(parsed);
                    break;
                }
                Err(VersionProbeError::Spawn(ref error)) if error.raw_os_error() == Some(26) => {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                Err(error) => panic!("probe: {error:?}"),
            }
        }
        assert_eq!(
            version.expect("重试后应能探测版本").to_string(),
            "1.2.3-rc.1"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn version_probe_times_out_a_hanging_binary() {
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_dir("version-timeout");
        let fake = dir.join("xun");
        fs::write(&fake, b"#!/bin/sh\nexec sleep 30\n").expect("写假内核");
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).expect("chmod");

        let started = std::time::Instant::now();
        let error = installed_version_with_timeout(&fake, Duration::from_millis(300)).unwrap_err();
        assert!(
            matches!(error, VersionProbeError::Timeout { .. }),
            "{error:?}"
        );
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "探测应在期限附近返回，而不是等满假内核的 sleep"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn version_probe_does_not_wait_for_inherited_pipes() {
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_dir("version-inherited-pipes");
        let fake = dir.join("xun");
        fs::write(&fake, b"#!/bin/sh\nsleep 1 &\necho 'xun 1.2.3'\n").unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
        let started = std::time::Instant::now();
        let result = installed_version_with_timeout(&fake, Duration::from_millis(500));
        let elapsed = started.elapsed();
        std::thread::sleep(Duration::from_millis(1100));
        assert_eq!(result.unwrap().to_string(), "1.2.3");
        assert!(elapsed < Duration::from_millis(500), "{elapsed:?}");
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn version_probe_drains_large_stdout_and_stderr() {
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_dir("version-large-output");
        let fake = dir.join("xun");
        fs::write(&fake, b"#!/bin/sh\necho 'xun 1.2.3'\ni=0\nwhile [ $i -lt 5000 ]; do\n  printf 'xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\\n'\n  printf 'yyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyy\\n' >&2\n  i=$((i + 1))\ndone\n").unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
        let result = installed_version_with_timeout(&fake, Duration::from_secs(5));
        assert_eq!(result.unwrap().to_string(), "1.2.3");
        fs::remove_dir_all(dir).unwrap();
    }

    fn version(text: &str) -> Version {
        Version::parse(text).expect("version")
    }

    #[test]
    fn downloaded_version_must_match_the_release_and_minimum() {
        assert_eq!(
            ensure_downloaded_version(&version("0.4.0"), &version("0.4.0")),
            Ok(())
        );
        assert_eq!(
            ensure_downloaded_version(&version("0.5.0"), &version("0.5.0")),
            Ok(())
        );
        let mismatch = ensure_downloaded_version(&version("0.4.1"), &version("0.5.0"))
            .expect_err("版本不一致应拒绝");
        assert!(
            mismatch.contains("不一致") && mismatch.contains("0.4.1"),
            "{mismatch}"
        );
        let old = ensure_downloaded_version(&version("0.3.9"), &version("0.3.9"))
            .expect_err("低于最低版本应拒绝");
        assert!(
            old.contains("最低支持版本") && old.contains("0.4.0"),
            "{old}"
        );
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn spawn_version_cache_invalidates_on_replacement_and_validates_every_config() {
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_dir("spawn-cache");
        let kernel = dir.join("kernel");
        let replacement = dir.join("replacement");
        let config = dir.join("config");
        let versions = dir.join("versions");
        let validations = dir.join("validations");
        fs::write(&config, b"{}").unwrap();
        let script = format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo x >> '{}'; echo 'xun 0.4.0'; else echo x >> '{}'; printf '{{\"valid\":true}}'; fi\n",
            versions.display(),
            validations.display()
        );
        fs::write(&kernel, &script).unwrap();
        fs::set_permissions(&kernel, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(check_spawn_compatibility(&kernel, &config).is_ok());
        assert!(check_spawn_compatibility(&kernel, &config).is_ok());
        assert_eq!(fs::read_to_string(&versions).unwrap().lines().count(), 1);
        assert_eq!(fs::read_to_string(&validations).unwrap().lines().count(), 2);
        fs::write(&replacement, script.replace("0.4.0", "0.3.9")).unwrap();
        fs::set_permissions(&replacement, fs::Permissions::from_mode(0o755)).unwrap();
        fs::rename(&replacement, &kernel).unwrap();
        assert!(check_spawn_compatibility(&kernel, &config).is_err());
        assert_eq!(fs::read_to_string(&versions).unwrap().lines().count(), 2);
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn spawn_compatibility_rejects_old_versions_and_invalid_configs() {
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_dir("compat");
        let config = dir.join("config.json");
        fs::write(&config, b"{}").expect("write config");
        let good = dir.join("good");
        fs::write(
            &good,
            b"#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'xun 0.4.0'; exit 0; fi\nprintf '{\"valid\":true}'\n",
        )
        .expect("write good");
        fs::set_permissions(&good, fs::Permissions::from_mode(0o755)).expect("chmod");
        assert_eq!(check_spawn_compatibility(&good, &config), Ok(()));

        let old = dir.join("old");
        fs::write(
            &old,
            b"#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'xun 0.3.9'; exit 0; fi\nprintf '{\"valid\":true}'\n",
        )
        .expect("write old");
        fs::set_permissions(&old, fs::Permissions::from_mode(0o755)).expect("chmod");
        let reason = check_spawn_compatibility(&old, &config).expect_err("旧版本应拒绝");
        assert!(
            reason.contains("0.3.9") && reason.contains("最低支持版本"),
            "{reason}"
        );

        let incompatible = dir.join("incompatible");
        fs::write(
            &incompatible,
            b"#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'xun 0.4.0'; exit 0; fi\nprintf '{\"valid\":false,\"issues\":[{\"message\":\"unknown field dns\"}]}'\n",
        )
        .expect("write incompatible");
        fs::set_permissions(&incompatible, fs::Permissions::from_mode(0o755)).expect("chmod");
        let reason =
            check_spawn_compatibility(&incompatible, &config).expect_err("不兼容配置应拒绝");
        assert!(
            reason.contains("不兼容") && reason.contains("unknown field dns"),
            "{reason}"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}

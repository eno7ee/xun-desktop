use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use nsh_core::prelude::*;
use xrz_core::KernelLocateError;
use xrz_core::locator::locate_kernel;
use xrz_core::update::{Decision, DecisionError, Platform, Version};

use crate::data::DataStore;
use crate::events::{EventKind, Events};
use crate::exit::ExitGate;
use crate::install::{
    self, FileFingerprint, InstallOutcome, InstallPlan, InstallStage, RollbackPlan,
    file_fingerprint,
};
use crate::session::KernelSession;
use crate::ui::Toasts;
use crate::ui::download_bytes as bytes;
use crate::update::{
    Client, Progress, Release, UpdateError, ensure_downloaded_version, ensure_kernel_version,
    installed_version,
};

const UPDATE_DIR: &str = "update";
pub(crate) const PROGRESS_STEP: u64 = 512 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstalledKernel {
    Unknown,
    Missing,
    Found { path: PathBuf, version: Version },
    Unusable { path: PathBuf, reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupKernel {
    pub target: PathBuf,
    pub version: Version,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct BackupSnapshot {
    kernel: BackupKernel,
    fingerprint: FileFingerprint,
}

impl BackupSnapshot {
    fn matches_file(&self) -> bool {
        let path = install::backup_path(&self.kernel.target);
        file_fingerprint(&path).as_ref() == Some(&self.fingerprint)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileInstallSnapshot {
    pub installed: InstalledKernel,
    pub target: PathBuf,
    pub target_fingerprint: Option<FileFingerprint>,
    pub source_fingerprint: Option<FileFingerprint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operation {
    Update,
    Rollback,
}

#[derive(PartialEq)]
struct DownloadDir(PathBuf);

impl DownloadDir {
    fn create(root: &std::path::Path) -> Result<Self, UpdateError> {
        fs::create_dir_all(root).map_err(|source| UpdateError::Io {
            path: root.to_owned(),
            source,
        })?;
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        loop {
            let nonce = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = root.join(format!("kernel-{}-{nonce}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(source) => return Err(UpdateError::Io { path, source }),
            }
        }
    }

    fn claim(self, path: PathBuf) -> Option<OnlineDownload> {
        if path.parent() != Some(self.0.as_path()) || path.is_symlink() {
            return None;
        }
        Some(OnlineDownload {
            fingerprint: file_fingerprint(&path)?,
            path,
            _directory: self,
        })
    }
}

impl Drop for DownloadDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}

#[derive(PartialEq)]
struct OnlineDownload {
    path: PathBuf,
    fingerprint: FileFingerprint,
    _directory: DownloadDir,
}

impl OnlineDownload {
    fn unchanged(&self) -> bool {
        !self.path.is_symlink() && file_fingerprint(&self.path).as_ref() == Some(&self.fingerprint)
    }

    fn place(
        self,
        gate: &ExitGate,
        data_dir: &std::path::Path,
        version: Version,
    ) -> Result<(Version, PathBuf), String> {
        if !self.unchanged() {
            return Err("下载文件已变化，已取消安装，请重新下载".into());
        }
        let _guard = gate.begin_install()?;
        ensure_place_available(locate_kernel(data_dir))?;
        let target = install::place_target(data_dir);
        let stage = install::StagedKernel::copy(&self.path, &target, true)
            .map_err(|error| error.to_string())?;
        if !self.unchanged() {
            return Err("下载文件已变化，已取消安装，请重新下载".into());
        }
        ensure_place_available(locate_kernel(data_dir))?;
        if !gate.allow_work() {
            return Err("应用正在退出，已取消内核安置".into());
        }
        stage.publish_new().map_err(|error| error.to_string())?;
        Ok((version, target))
    }
}

impl Drop for OnlineDownload {
    fn drop(&mut self) {
        if self.unchanged() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[derive(PartialEq)]
struct OnlineInstall {
    _download: OnlineDownload,
    latest: Version,
    previous: Option<BackupSnapshot>,
}

#[derive(PartialEq)]
enum HostTransaction {
    Idle,
    Update(Box<OnlineInstall>),
    Rollback(Version),
    Deferred(Operation),
    Probing,
}

impl HostTransaction {
    fn restoring(&self) -> bool {
        matches!(self, Self::Deferred(_) | Self::Probing)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Retry {
    Check,
    Online,
    File,
    Rollback,
}

fn ensure_consent(running: bool, generation: u64, confirmed: Option<u64>) -> Result<(), String> {
    if running && confirmed != Some(generation) {
        return Err("内核已启动，未中断当前连接。请重试并确认中断。".into());
    }
    Ok(())
}

fn preflight_update(
    installed: &InstalledKernel,
    assemble: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    if matches!(installed, InstalledKernel::Missing) {
        return Ok(());
    }
    assemble().map_err(|reason| format!("无法准备内核自检：{reason}。请检查节点和配置后重试。"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdatePhase {
    Idle,
    Checking,
    Available {
        current: Option<Version>,
        latest: Version,
    },
    UpToDate {
        latest: Version,
    },
    Downloading {
        received: u64,
        total: Option<u64>,
    },
    Installing,
    Updated {
        version: Version,
    },
    NeedsAttention {
        reason: String,
    },
    RolledBack {
        version: Version,
    },
    Failed {
        reason: String,
    },
}

#[derive(Debug, Clone)]
struct Installable {
    latest: Version,
    asset: String,
    checksum: String,
}

struct CheckedRelease {
    release: Release,
    installed: InstalledKernel,
    backup: Option<BackupSnapshot>,
}

impl CheckedRelease {
    fn probe(release: Release, data_dir: &std::path::Path) -> Self {
        let (installed, backup) = probe_installed_state(data_dir);
        Self {
            release,
            installed,
            backup,
        }
    }
}

enum UpdaterEvent {
    Probed {
        installed: InstalledKernel,
        backup: Option<BackupSnapshot>,
    },
    ReadyToPlace(Sender<bool>),
    Checked(Result<Box<CheckedRelease>, String>),
    AlreadyCurrent(Version),
    WriteBlocked(String),
    Progress(Progress),
    Downloaded {
        download: OnlineDownload,
        replacement: Replacement,
        latest: Version,
        confirmed: Option<u64>,
    },
    Placed {
        version: Version,
    },
    Cancelled,
    DownloadFailed(UpdateError),
    Failed(String),
}

impl InstalledKernel {
    fn current_version(&self) -> Result<Option<&Version>, String> {
        match self {
            Self::Unknown => Err("正在读取内核版本，请稍后重试".into()),
            Self::Found { version, .. } => Ok(Some(version)),
            Self::Missing | Self::Unusable { .. } => Ok(None),
        }
    }
}

#[derive(Clone)]
pub struct Updater {
    installed: Signal<InstalledKernel>,
    transaction: Signal<HostTransaction>,
    write_blocker: Signal<Option<String>>,
    backup: Signal<Option<BackupSnapshot>>,
    phase: Signal<UpdatePhase>,
    retry: Signal<Option<Retry>>,
    release: Stored<Option<Release>>,
    installable: Stored<Option<Installable>>,
    events: Stored<Receiver<UpdaterEvent>>,
    sender: Sender<UpdaterEvent>,
    cancel: Arc<AtomicBool>,
    exit_gate: ExitGate,
    proxy_endpoint: Stored<Option<String>>,
}

fn ensure_place_available(locate: Result<PathBuf, KernelLocateError>) -> Result<(), String> {
    match locate {
        Err(KernelLocateError::NotFound { .. }) => Ok(()),
        Ok(_) => Err("内核状态已变化，已取消安装；请重新检查后再试".to_owned()),
        Err(error @ KernelLocateError::OverrideMissing { .. }) => {
            Err(crate::kernel_error::describe(&error))
        }
    }
}

fn ensure_replace_target(
    locate: Result<PathBuf, KernelLocateError>,
    target: &std::path::Path,
) -> Result<(), String> {
    match locate {
        Ok(path) if path == target => Ok(()),
        Ok(_) => Err("内核路径已变化，安装已取消；请重新检查更新".to_owned()),
        Err(KernelLocateError::NotFound { .. }) => {
            Err("内核文件已不存在，安装已取消；请重新检查更新".to_owned())
        }
        Err(error @ KernelLocateError::OverrideMissing { .. }) => {
            Err(crate::kernel_error::describe(&error))
        }
    }
}

fn install_selected_file(
    gate: &ExitGate,
    source: &std::path::Path,
    expected: &FileInstallSnapshot,
    inspect: impl Fn() -> Result<FileInstallSnapshot, String>,
    probe: impl FnOnce(&std::path::Path) -> Result<Version, String>,
) -> Result<(Version, PathBuf), String> {
    let _guard = gate.begin_install()?;
    let missing = matches!(expected.installed, InstalledKernel::Missing);
    let changed = || "内核或所选文件已变化，已取消安装，请重新选择文件".to_owned();
    let check = || {
        if &inspect()? != expected || missing != expected.target_fingerprint.is_none() {
            return Err(changed());
        }
        if !gate.allow_work() {
            return Err("应用正在退出，已取消内核安装".to_owned());
        }
        Ok(())
    };
    check()?;
    let stage = install::StagedKernel::copy(source, &expected.target, missing)
        .map_err(|error| error.to_string())?;
    check()?;
    let version = probe(stage.path())?;
    ensure_kernel_version(&version)?;
    check()?;
    if missing {
        stage.publish_new()
    } else {
        stage.publish()
    }
    .map_err(|error| error.to_string())?;
    Ok((version, expected.target.clone()))
}

fn backup_source_path(installed: &InstalledKernel) -> Option<&std::path::Path> {
    match installed {
        InstalledKernel::Found { path, .. } | InstalledKernel::Unusable { path, .. } => {
            Some(path.as_path())
        }
        _ => None,
    }
}

fn backup_candidate(path: &std::path::Path) -> Result<Version, String> {
    let version = installed_version(path).map_err(|error| error.to_string())?;
    ensure_kernel_version(&version)?;
    Ok(version)
}

struct Replacement {
    installed: InstalledKernel,
    fingerprint: FileFingerprint,
}

impl Replacement {
    fn probe(source: &std::path::Path) -> Result<Self, String> {
        let changed = || "探测期间内核文件已变化，请重新检查".to_owned();
        let fingerprint = file_fingerprint(source).ok_or_else(changed)?;
        let result = backup_candidate(source);
        if file_fingerprint(source).as_ref() != Some(&fingerprint) {
            return Err(changed());
        }
        let path = source.to_owned();
        let installed = match result {
            Ok(version) => InstalledKernel::Found { path, version },
            Err(reason) => InstalledKernel::Unusable { path, reason },
        };
        Ok(Self {
            installed,
            fingerprint,
        })
    }

    fn ensure_unchanged(&self, target: &std::path::Path) -> Result<(), String> {
        if backup_source_path(&self.installed) != Some(target)
            || file_fingerprint(target).as_ref() != Some(&self.fingerprint)
        {
            return Err("内核文件已变化，已取消替换，请重新检查更新".into());
        }
        Ok(())
    }
}

fn online_backup_guard(
    source: &std::path::Path,
    latest: &Version,
    sender: &Sender<UpdaterEvent>,
) -> Option<Replacement> {
    let replacement = match Replacement::probe(source) {
        Ok(replacement) => replacement,
        Err(reason) => {
            sender.send(UpdaterEvent::Failed(reason)).ok();
            return None;
        }
    };
    let (backup, outcome) = match &replacement.installed {
        InstalledKernel::Found { version, .. } if version >= latest => (
            probe_backup(source),
            UpdaterEvent::AlreadyCurrent(version.clone()),
        ),
        InstalledKernel::Unusable { reason, .. } => {
            let Some(backup) = probe_backup(source) else {
                return Some(replacement);
            };
            (
                Some(backup),
                UpdaterEvent::Failed(format!(
                    "当前内核已无法作为可用备份（{reason}）；已取消更新并保留原有备份，请先回退到旧内核或修复当前内核后重试"
                )),
            )
        }
        _ => return Some(replacement),
    };
    sender
        .send(UpdaterEvent::Probed {
            installed: replacement.installed,
            backup,
        })
        .ok();
    sender.send(outcome).ok();
    None
}

fn destination_error(
    installed: &InstalledKernel,
    data_dir: &std::path::Path,
) -> Option<install::InstallError> {
    let target = backup_source_path(installed)
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(|| install::place_target(data_dir));
    install::ensure_writable_target(&target).err()
}

fn check_destination(
    installed: &InstalledKernel,
    data_dir: &std::path::Path,
    sender: &Sender<UpdaterEvent>,
) -> bool {
    if let Some(error) = destination_error(installed, data_dir) {
        if !matches!(error, install::InstallError::Io { .. }) {
            sender
                .send(UpdaterEvent::WriteBlocked(error.to_string()))
                .ok();
        }
        sender.send(UpdaterEvent::Failed(error.to_string())).ok();
        return false;
    }
    true
}

fn existing_backup_blocker(
    installed: &InstalledKernel,
    backup: Option<&BackupKernel>,
) -> Option<String> {
    let InstalledKernel::Unusable { path, .. } = installed else {
        return None;
    };
    let backup = backup.filter(|backup| backup.target.as_path() == path.as_path())?;
    Some(format!(
        "当前内核不可用，已有可用旧内核备份 {}；请先回退到旧内核再更新",
        backup.version
    ))
}

fn install_replacement(
    installed: &InstalledKernel,
    backup: Option<BackupKernel>,
) -> Result<(PathBuf, Option<BackupKernel>), String> {
    match installed {
        InstalledKernel::Found { path, version } => Ok((
            path.clone(),
            Some(BackupKernel {
                target: path.clone(),
                version: version.clone(),
            }),
        )),
        InstalledKernel::Unusable { path, reason } => {
            if !path.is_file() {
                return Err(reason.clone());
            }
            if let Some(reason) = existing_backup_blocker(installed, backup.as_ref()) {
                return Err(reason);
            }
            Ok((path.clone(), None))
        }
        _ => Err("没有找到内核二进制，无法替换".to_owned()),
    }
}

fn probe_backup(target: &std::path::Path) -> Option<BackupSnapshot> {
    let backup = install::backup_path(target);
    let fingerprint = file_fingerprint(&backup)?;
    let version = installed_version(&backup).ok()?;
    ensure_kernel_version(&version).ok()?;
    let snapshot = BackupSnapshot {
        kernel: BackupKernel {
            target: target.to_path_buf(),
            version,
        },
        fingerprint,
    };
    snapshot.matches_file().then_some(snapshot)
}

fn classify_locate_error(error: &KernelLocateError) -> InstalledKernel {
    match error {
        KernelLocateError::OverrideMissing { path } => InstalledKernel::Unusable {
            path: path.clone(),
            reason: crate::kernel_error::describe(error),
        },
        KernelLocateError::NotFound { .. } => InstalledKernel::Missing,
    }
}

fn probe_installed_state(data_dir: &std::path::Path) -> (InstalledKernel, Option<BackupSnapshot>) {
    probe_located_kernel(locate_kernel(data_dir))
}

fn probe_located_kernel(
    located: Result<PathBuf, KernelLocateError>,
) -> (InstalledKernel, Option<BackupSnapshot>) {
    let target = match located {
        Ok(path) => path,
        Err(error) => return (classify_locate_error(&error), None),
    };
    let backup = probe_backup(&target);
    let installed = match Replacement::probe(&target) {
        Ok(replacement) => replacement.installed,
        Err(reason) => InstalledKernel::Unusable {
            path: target,
            reason,
        },
    };
    (installed, backup)
}

fn inspect_file_install(
    data_dir: &std::path::Path,
    installed: &InstalledKernel,
    source: &std::path::Path,
) -> Result<FileInstallSnapshot, String> {
    let source_fingerprint = file_fingerprint(source)
        .ok_or_else(|| "无法读取所选文件，请重新选择内核文件".to_owned())?;
    let snapshot = |target: PathBuf| FileInstallSnapshot {
        installed: installed.clone(),
        target_fingerprint: file_fingerprint(&target),
        source_fingerprint: Some(source_fingerprint),
        target,
    };
    match locate_kernel(data_dir) {
        Ok(target) => match installed {
            InstalledKernel::Found { path, .. } | InstalledKernel::Unusable { path, .. }
                if path == &target =>
            {
                Ok(snapshot(target))
            }
            InstalledKernel::Unknown => Err("正在读取内核版本，请稍后重试".to_owned()),
            _ => Err("内核状态已变化，请重新选择文件".to_owned()),
        },
        Err(error @ KernelLocateError::OverrideMissing { .. }) => {
            Err(crate::kernel_error::describe(&error))
        }
        Err(KernelLocateError::NotFound { .. }) => match installed {
            InstalledKernel::Missing => Ok(snapshot(install::place_target(data_dir))),
            InstalledKernel::Unknown => Err("正在读取内核版本，请稍后重试".to_owned()),
            _ => Err("内核状态已变化，请重新选择文件".to_owned()),
        },
    }
}

impl Updater {
    pub fn new(data: &DataStore, exit_gate: ExitGate) -> Self {
        let data_dir = data.dir();
        let located = if use_context::<crate::IsolatedData>().is_some() {
            xrz_core::locator::locate_from(None, None, Some(&data_dir), &data_dir)
        } else {
            locate_kernel(&data_dir)
        };
        let installed_state = match &located {
            Ok(_) => InstalledKernel::Unknown,
            Err(error) => classify_locate_error(error),
        };
        let updater = Self::with_initial(exit_gate, installed_state);
        updater.probe_installed(data_dir, updater.installed.get_untracked(), located);
        updater
    }

    pub(crate) fn with_initial(exit_gate: ExitGate, installed_state: InstalledKernel) -> Self {
        let (sender, events) = channel();
        Self {
            installed: signal(installed_state),
            transaction: signal(HostTransaction::Idle),
            write_blocker: signal(None),
            backup: signal(None),
            phase: signal(UpdatePhase::Idle),
            retry: signal(Some(Retry::Check)),
            release: stored(None),
            installable: stored(None),
            events: stored(events),
            sender,
            cancel: Arc::new(AtomicBool::new(false)),
            exit_gate,
            proxy_endpoint: stored(None),
        }
    }

    pub fn set_proxy_endpoint(&self, endpoint: Option<String>) {
        self.proxy_endpoint.replace(endpoint);
    }

    pub fn installed(&self) -> InstalledKernel {
        self.installed.get()
    }

    pub(crate) fn write_blocker(&self) -> Option<String> {
        self.write_blocker.get()
    }

    pub fn can_check(&self) -> bool {
        self.exit_gate.allow_work()
            && !self.busy()
            && !self.transaction.with(HostTransaction::restoring)
            && !matches!(self.installed(), InstalledKernel::Unknown)
            && self.write_blocker().is_none()
    }

    pub(crate) fn start_blocker(&self) -> Option<&'static str> {
        if matches!(self.phase(), UpdatePhase::Installing) {
            Some("正在安装内核")
        } else if self.transaction.with(HostTransaction::restoring) {
            Some("内核文件状态尚未确认")
        } else if matches!(self.installed(), InstalledKernel::Missing) {
            Some("请先安装内核")
        } else if matches!(self.installed(), InstalledKernel::Unusable { .. }) {
            Some("内核不可用，请检查版本或重新安装")
        } else {
            None
        }
    }

    pub fn backup(&self) -> Option<BackupKernel> {
        self.backup.get().map(|snapshot| snapshot.kernel)
    }

    pub fn has_installable(&self) -> bool {
        self.installable.get().is_some()
    }

    pub(crate) fn retry(&self) -> Option<Retry> {
        if matches!(self.phase(), UpdatePhase::Failed { .. }) {
            self.retry.get()
        } else {
            None
        }
    }

    fn prepare(&self, action: Retry) {
        if action != Retry::Online {
            self.clear_check_results();
        }
        self.retry.set(Some(action));
    }

    pub(crate) fn file_install_snapshot(
        &self,
        data: &DataStore,
        source: &std::path::Path,
    ) -> Result<FileInstallSnapshot, String> {
        inspect_file_install(&data.dir(), &self.installed.get(), source)
    }

    pub(crate) fn file_install_failed(&self, reason: String) {
        if !self.busy() && self.exit_gate.allow_work() {
            self.prepare(Retry::File);
            self.phase.set(UpdatePhase::Failed { reason });
        }
    }

    pub fn phase(&self) -> UpdatePhase {
        self.phase.get()
    }

    pub fn cancel_download(&self) {
        if matches!(self.phase(), UpdatePhase::Downloading { .. })
            && !self.cancel.load(Ordering::Relaxed)
        {
            self.phase
                .update(|_| self.cancel.store(true, Ordering::Relaxed));
        }
    }

    pub(crate) fn cancelling(&self) -> bool {
        matches!(self.phase(), UpdatePhase::Downloading { .. })
            && self.cancel.load(Ordering::Relaxed)
    }

    pub fn busy(&self) -> bool {
        matches!(
            self.phase.get(),
            UpdatePhase::Checking | UpdatePhase::Downloading { .. } | UpdatePhase::Installing
        )
    }

    pub fn pump(&self, data: &DataStore, session: &KernelSession, toasts: &Toasts) {
        loop {
            let event = self.events.with(|rx| rx.try_recv().ok());
            let Some(event) = event else { break };
            self.apply(event, data, session, toasts);
        }
    }

    pub fn check(&self, data: &DataStore) {
        if !self.can_check() {
            return;
        }
        self.prepare(Retry::Check);
        if let InstalledKernel::Unusable { path, reason } = self.installed.get()
            && !path.is_file()
        {
            self.phase.set(UpdatePhase::Failed { reason });
            return;
        }
        self.phase.set(UpdatePhase::Checking);
        let sender = self.sender.clone();
        let fail_sender = sender.clone();
        let token = token_of(data);
        let endpoint = self.proxy_endpoint.get();
        let data_dir = data.dir();
        thread::Builder::new()
            .name("kernel-update-check".into())
            .spawn(move || {
                let client = Client::new(token, endpoint.as_deref());
                let outcome = client
                    .check()
                    .map(|release| Box::new(CheckedRelease::probe(release, &data_dir)))
                    .map_err(|error| describe_error(&error));
                sender.send(UpdaterEvent::Checked(outcome)).ok();
            })
            .inspect_err(|error| {
                fail_sender
                    .send(UpdaterEvent::Failed(crate::io_copy::thread_spawn(
                        "更新检查",
                        error,
                    )))
                    .ok();
            })
            .ok();
    }

    pub fn update(&self, data: &DataStore) {
        self.update_with_consent(data, None);
    }

    pub(crate) fn update_with_consent(&self, data: &DataStore, confirmed: Option<u64>) {
        if !self.can_check() {
            return;
        }
        if !update_allowed(&self.phase.get(), self.retry.get()) {
            return;
        }
        let (Some(release), Some(installable)) = (self.release.get(), self.installable.get())
        else {
            return;
        };
        self.prepare(Retry::Online);
        let installed = self.installed.get();
        if let InstalledKernel::Found { version, .. } = &installed
            && version >= &installable.latest
        {
            self.up_to_date(version.clone());
            return;
        }
        if let InstalledKernel::Unusable { path, reason } = &installed
            && !path.is_file()
        {
            self.phase.set(UpdatePhase::Failed {
                reason: reason.clone(),
            });
            return;
        }
        if let Some(reason) = existing_backup_blocker(&installed, self.backup().as_ref()) {
            self.phase.set(UpdatePhase::Failed { reason });
            return;
        }
        if let Err(reason) = preflight_update(&installed, || data.assemble_current().map(drop)) {
            self.phase.set(UpdatePhase::Failed { reason });
            return;
        }
        let data_dir = data.dir();
        let gate = self.exit_gate.clone();
        let dest = data_dir.join(UPDATE_DIR);
        let token = token_of(data);
        let endpoint = self.proxy_endpoint.get();
        let sender = self.sender.clone();
        let fail_sender = sender.clone();
        self.cancel.store(false, Ordering::Relaxed);
        let cancel_flag = Arc::clone(&self.cancel);
        self.phase.set(UpdatePhase::Downloading {
            received: 0,
            total: None,
        });
        thread::Builder::new()
            .name("kernel-update-download".into())
            .spawn(move || {
                if !check_destination(&installed, &data_dir, &sender) {
                    return;
                }
                let client = Client::new(token, endpoint.as_deref());
                let progress_sender = sender.clone();
                let mut reported: Option<u64> = None;
                let cancelled = cancel_flag.clone();
                let directory = match DownloadDir::create(&dest) {
                    Ok(directory) => directory,
                    Err(error) => {
                        sender.send(UpdaterEvent::DownloadFailed(error)).ok();
                        return;
                    }
                };
                let result = client.download_verified(
                    &release,
                    &installable.asset,
                    &installable.checksum,
                    &directory.0,
                    move |progress| {
                        if cancel_flag.load(Ordering::Relaxed) {
                            return false;
                        }
                        let due = match reported {
                            None => true,
                            Some(previous) => {
                                progress.received.saturating_sub(previous) >= PROGRESS_STEP
                            }
                        };
                        if due {
                            reported = Some(progress.received);
                            progress_sender.send(UpdaterEvent::Progress(progress)).ok();
                        }
                        true
                    },
                );
                match result {
                    Ok(path) => {
                        let Some(download) = directory.claim(path) else {
                            sender
                                .send(UpdaterEvent::Failed("无法确认下载文件，请重新下载".into()))
                                .ok();
                            return;
                        };
                        let observed = match installed_version(&download.path) {
                            Ok(version) => version,
                            Err(error) => {
                                sender
                                    .send(UpdaterEvent::Failed(format!(
                                        "无法确认下载内核的版本：{error}"
                                    )))
                                    .ok();
                                return;
                            }
                        };
                        if let Err(reason) =
                            ensure_downloaded_version(&observed, &installable.latest)
                        {
                            sender.send(UpdaterEvent::Failed(reason)).ok();
                            return;
                        }
                        if cancelled.load(Ordering::Relaxed) {
                            sender.send(UpdaterEvent::Cancelled).ok();
                            return;
                        }
                        if !check_destination(&installed, &data_dir, &sender) {
                            return;
                        }
                        if let Some(source) = backup_source_path(&installed) {
                            if let Err(reason) =
                                ensure_replace_target(locate_kernel(&data_dir), source)
                            {
                                sender.send(UpdaterEvent::Failed(reason)).ok();
                                return;
                            }
                            let Some(replacement) =
                                online_backup_guard(source, &installable.latest, &sender)
                            else {
                                return;
                            };
                            sender
                                .send(UpdaterEvent::Downloaded {
                                    download,
                                    replacement,
                                    latest: installable.latest,
                                    confirmed,
                                })
                                .ok();
                            return;
                        }
                        let (commit, decision) = channel();
                        if sender.send(UpdaterEvent::ReadyToPlace(commit)).is_err()
                            || decision.recv() != Ok(true)
                        {
                            sender.send(UpdaterEvent::Cancelled).ok();
                            return;
                        }
                        let placed = download.place(&gate, &data_dir, observed);
                        match placed {
                            Ok((version, target)) => {
                                let backup = probe_backup(&target);
                                sender
                                    .send(UpdaterEvent::Probed {
                                        installed: InstalledKernel::Found {
                                            path: target,
                                            version: version.clone(),
                                        },
                                        backup,
                                    })
                                    .ok();
                                sender.send(UpdaterEvent::Placed { version }).ok();
                            }
                            Err(reason) => {
                                sender.send(UpdaterEvent::Failed(reason)).ok();
                            }
                        }
                    }
                    Err(UpdateError::Cancelled) => {
                        sender.send(UpdaterEvent::Cancelled).ok();
                    }
                    Err(error) => {
                        sender.send(UpdaterEvent::DownloadFailed(error)).ok();
                    }
                }
            })
            .inspect_err(|error| {
                fail_sender
                    .send(UpdaterEvent::Failed(crate::io_copy::thread_spawn(
                        "内核下载",
                        error,
                    )))
                    .ok();
            })
            .ok();
    }

    pub(crate) fn install_from_file(
        &self,
        data: &DataStore,
        staged: PathBuf,
        expected: FileInstallSnapshot,
    ) {
        if !self.can_check() {
            return;
        }
        self.prepare(Retry::File);
        let data_dir = data.dir();
        let sender = self.sender.clone();
        let fail_sender = sender.clone();
        let gate = self.exit_gate.clone();
        let installed = self.installed.get();
        self.phase.set(UpdatePhase::Installing);
        thread::Builder::new()
            .name("kernel-install-file".into())
            .spawn(move || {
                if !check_destination(&installed, &data_dir, &sender) {
                    return;
                }
                let outcome = install_selected_file(
                    &gate,
                    &staged,
                    &expected,
                    || inspect_file_install(&data_dir, &installed, &staged),
                    |path| installed_version(path).map_err(|error| error.to_string()),
                );
                match outcome {
                    Ok((version, target)) => {
                        let backup = probe_backup(&target);
                        sender
                            .send(UpdaterEvent::Probed {
                                installed: InstalledKernel::Found {
                                    path: target,
                                    version: version.clone(),
                                },
                                backup,
                            })
                            .ok();
                        sender.send(UpdaterEvent::Placed { version }).ok();
                    }
                    Err(reason) => {
                        sender.send(UpdaterEvent::Failed(reason)).ok();
                    }
                }
            })
            .inspect_err(|error| {
                fail_sender
                    .send(UpdaterEvent::Failed(crate::io_copy::thread_spawn(
                        "内核安装",
                        error,
                    )))
                    .ok();
            })
            .ok();
    }

    pub fn rollback(&self, data: &DataStore, session: &KernelSession) {
        self.rollback_with_consent(data, session, None);
    }

    pub(crate) fn rollback_with_consent(
        &self,
        data: &DataStore,
        session: &KernelSession,
        confirmed: Option<u64>,
    ) {
        if !self.exit_gate.allow_work() || self.busy() || self.write_blocker().is_some() {
            return;
        }
        let Some(snapshot) = self.backup.get() else {
            return;
        };
        self.prepare(Retry::Rollback);
        if let Err(reason) = ensure_consent(
            session.phase() == crate::session::Phase::Running,
            session.start_generation(),
            confirmed,
        ) {
            self.phase.set(UpdatePhase::Failed { reason });
            return;
        }
        if !session.can_install() {
            self.phase.set(UpdatePhase::Failed {
                reason: "内核状态正在变化，请稍后重试回退".to_owned(),
            });
            return;
        }
        let backup_valid = || {
            if snapshot.matches_file() {
                return true;
            }
            self.backup.set(None);
            self.phase.set(UpdatePhase::Failed {
                reason:
                    "旧内核备份已消失或变化，未停止当前内核。请重新打开应用检查备份或从文件安装。"
                        .into(),
            });
            false
        };
        if !backup_valid() {
            return;
        }
        let (assembled, config_path) = match data.assemble_for_launch() {
            Ok(value) => value,
            Err(reason) => {
                self.phase.set(UpdatePhase::Failed { reason });
                return;
            }
        };
        if !backup_valid() {
            return;
        }
        let backup = snapshot.kernel;
        self.transaction
            .set(HostTransaction::Rollback(backup.version));
        self.phase.set(UpdatePhase::Installing);
        let target = backup.target;
        let socks_port = assembled.socks_port;
        session.stage_launch(data, &assembled, &target);
        let spec = xrz_core::SpawnSpec {
            kernel_path: target.clone(),
            config_path,
            api_addr: assembled.api_addr.clone(),
            bearer: Some(assembled.token.clone()),
            log_level: assembled.log_level.as_cli_str().to_owned(),
            pidfile: Some(data.dir().join(xrz_core::PIDFILE_NAME)),
        };
        session.rollback_kernel(RollbackPlan {
            target,
            spec,
            socks_port,
        });
    }

    fn drain_install_outcomes(
        &self,
        session: &KernelSession,
        data: &DataStore,
        toasts: &Toasts,
        events: &Events,
    ) {
        while let Some(outcome) = session.install_outcome() {
            session.clear_install_outcome();
            self.settle_install(outcome, data, toasts, events);
        }
    }

    pub fn settle_install(
        &self,
        outcome: InstallOutcome,
        data: &DataStore,
        toasts: &Toasts,
        events: &Events,
    ) {
        let Some((operation, deferred)) = self.transaction.with_untracked(|state| match state {
            HostTransaction::Update(_) => Some((Operation::Update, false)),
            HostTransaction::Rollback(_) => Some((Operation::Rollback, false)),
            HostTransaction::Deferred(operation)
                if matches!(
                    outcome,
                    InstallOutcome::RestoreFailed(_) | InstallOutcome::RolledBack(_)
                ) =>
            {
                Some((*operation, true))
            }
            _ => None,
        }) else {
            return;
        };
        let unresolved = matches!(outcome, InstallOutcome::Unresolved(_));
        let reprobe = deferred || matches!(outcome, InstallOutcome::RestoreFailed(_));
        if unresolved || reprobe {
            self.transaction.set(if unresolved {
                HostTransaction::Deferred(operation)
            } else {
                HostTransaction::Probing
            });
            if operation == Operation::Update {
                self.clear_check_results();
                self.retry.set(None);
            }
            self.backup.set(None);
            self.installed.set(InstalledKernel::Unusable {
                path: backup_source_path(&self.installed.get_untracked())
                    .map(std::path::Path::to_path_buf)
                    .unwrap_or_else(|| install::place_target(&data.dir())),
                reason: "内核文件状态尚未确认".into(),
            });
            if reprobe {
                let dir = data.dir();
                let located = locate_kernel(&dir);
                self.probe_installed(dir, InstalledKernel::Unknown, located);
            }
        } else if !matches!(
            outcome,
            InstallOutcome::Installed | InstallOutcome::InstalledWithWarning(_)
        ) {
            self.transaction.set(HostTransaction::Idle);
        }
        match (operation, outcome) {
            (_, InstallOutcome::Installed) => {
                let Some(version) = self.record_installed() else {
                    return;
                };
                let (phase, message) = match operation {
                    Operation::Update => (
                        UpdatePhase::Updated {
                            version: version.clone(),
                        },
                        format!("内核已更新到 {version}"),
                    ),
                    Operation::Rollback => (
                        UpdatePhase::RolledBack {
                            version: version.clone(),
                        },
                        format!("内核已回退到 {version}"),
                    ),
                };
                self.phase.set(phase);
                events.record(EventKind::Success, message.clone());
                toasts.success(message);
            }
            (Operation::Update, InstallOutcome::InstalledWithWarning(reason)) => {
                self.record_installed();
                self.phase.set(UpdatePhase::NeedsAttention {
                    reason: reason.clone(),
                });
                events.record(EventKind::Failure, "内核已更新，但收尾停止未确认");
                toasts.failure("内核已更新，但自检进程未能停止", reason);
            }
            (Operation::Rollback, InstallOutcome::InstalledWithWarning(reason)) => {
                self.record_installed();
                self.phase.set(UpdatePhase::NeedsAttention {
                    reason: reason.clone(),
                });
                events.record(EventKind::Failure, "内核已回退，但收尾停止未确认");
                toasts.failure("内核已回退，但自检进程未能停止", reason);
            }
            (Operation::Update, InstallOutcome::RolledBack(reason)) => {
                self.backup.set(None);
                self.phase.set(UpdatePhase::Failed {
                    reason: reason.clone(),
                });
                events.record(EventKind::Failure, "内核更新失败，已回滚");
                toasts.failure("内核更新失败（已回滚到旧版本）", reason);
            }
            (Operation::Rollback, InstallOutcome::RolledBack(reason)) => {
                self.backup.set(None);
                self.phase.set(UpdatePhase::Failed {
                    reason: reason.clone(),
                });
                events.record(EventKind::Failure, "内核回退失败，已恢复原版本");
                toasts.failure("内核回退失败（已恢复原版本）", reason);
            }
            (Operation::Update, InstallOutcome::Unresolved(reason)) => {
                self.phase.set(UpdatePhase::Failed {
                    reason: reason.clone(),
                });
                events.record(EventKind::Failure, "内核更新未完成，文件未回滚");
                toasts.failure("内核更新未完成（文件未回滚）", reason);
            }
            (Operation::Rollback, InstallOutcome::Unresolved(reason)) => {
                self.phase.set(UpdatePhase::Failed {
                    reason: reason.clone(),
                });
                events.record(EventKind::Failure, "内核回退未完成，文件未回滚");
                toasts.failure("内核回退未完成（文件未回滚）", reason);
            }
            (
                Operation::Update,
                InstallOutcome::Failed(reason) | InstallOutcome::RestoreFailed(reason),
            ) => {
                self.phase.set(UpdatePhase::Failed {
                    reason: reason.clone(),
                });
                events.record(EventKind::Failure, "内核更新失败");
                toasts.failure("内核更新失败", reason);
            }
            (
                Operation::Rollback,
                InstallOutcome::Failed(reason) | InstallOutcome::RestoreFailed(reason),
            ) => {
                self.phase.set(UpdatePhase::Failed {
                    reason: reason.clone(),
                });
                events.record(EventKind::Failure, "内核回退失败");
                toasts.failure("内核回退失败", reason);
            }
        }
    }

    fn record_installed(&self) -> Option<Version> {
        let (version, backup) = self.transaction.with_untracked(|state| match state {
            HostTransaction::Update(update) => {
                Some((update.latest.clone(), update.previous.clone()))
            }
            HostTransaction::Rollback(version) => Some((version.clone(), None)),
            _ => None,
        })?;
        self.transaction.set(HostTransaction::Idle);
        if let InstalledKernel::Found { path, .. } | InstalledKernel::Unusable { path, .. } =
            self.installed.get_untracked()
        {
            self.installed.set(InstalledKernel::Found {
                path,
                version: version.clone(),
            });
        }
        self.backup.set(backup);
        self.clear_check_results();
        Some(version)
    }

    fn clear_check_results(&self) {
        self.release.replace(None);
        self.installable.replace(None);
    }

    fn probe_installed(
        &self,
        data_dir: PathBuf,
        initial: InstalledKernel,
        located: Result<PathBuf, KernelLocateError>,
    ) {
        if matches!(initial, InstalledKernel::Unusable { .. }) {
            return;
        }
        let sender = self.sender.clone();
        let fail_sender = sender.clone();
        let fallback = located.clone();
        thread::Builder::new()
            .name("kernel-version".into())
            .spawn(move || {
                let probing = matches!(initial, InstalledKernel::Unknown);
                let (installed, backup) = if probing {
                    probe_located_kernel(located)
                } else {
                    (initial, None)
                };
                if let Some(error) = destination_error(&installed, &data_dir) {
                    let reason = match error {
                        install::InstallError::Io { .. } => {
                            format!(
                                "无法确认内核目录可写：{error}。请检查目录后重启应用以重新检测。"
                            )
                        }
                        _ => error.to_string(),
                    };
                    sender.send(UpdaterEvent::WriteBlocked(reason)).ok();
                }
                if probing {
                    sender.send(UpdaterEvent::Probed { installed, backup }).ok();
                }
            })
            .inspect_err(|error| {
                let state = match fallback {
                    Err(error) => classify_locate_error(&error),
                    Ok(path) => InstalledKernel::Unusable {
                        path,
                        reason: format!(
                            "无法完成已安装内核的版本检查：{}",
                            crate::io_copy::reason(error)
                        ),
                    },
                };
                fail_sender
                    .send(UpdaterEvent::Probed {
                        installed: state,
                        backup: None,
                    })
                    .ok();
            })
            .ok();
    }

    fn apply(
        &self,
        event: UpdaterEvent,
        data: &DataStore,
        session: &KernelSession,
        toasts: &Toasts,
    ) {
        match event {
            UpdaterEvent::Probed { installed, backup } => {
                if self
                    .transaction
                    .with_untracked(|state| matches!(state, HostTransaction::Deferred(_)))
                {
                    return;
                }
                self.installed.set(installed);
                self.backup.set(backup);
                if self
                    .transaction
                    .with_untracked(|state| matches!(state, HostTransaction::Probing))
                {
                    self.transaction.set(HostTransaction::Idle);
                }
            }
            UpdaterEvent::Checked(outcome) => {
                self.apply_checked(outcome, toasts);
            }
            UpdaterEvent::AlreadyCurrent(version) => self.up_to_date(version),
            UpdaterEvent::WriteBlocked(reason) => {
                self.write_blocker.set(Some(reason));
            }
            UpdaterEvent::ReadyToPlace(commit) => {
                let allowed = matches!(self.phase(), UpdatePhase::Downloading { .. })
                    && !self.cancel.load(Ordering::Relaxed)
                    && self.exit_gate.allow_work();
                if allowed {
                    self.phase.set(UpdatePhase::Installing);
                }
                if commit.send(allowed).is_err() {
                    self.phase.set(UpdatePhase::Failed {
                        reason: "内核安置任务已结束，请重试".into(),
                    });
                }
            }
            UpdaterEvent::Progress(progress) => self.phase.set(UpdatePhase::Downloading {
                received: progress.received,
                total: progress.total,
            }),
            UpdaterEvent::Downloaded {
                download,
                replacement,
                latest,
                confirmed,
            } => {
                if !download.unchanged() {
                    self.phase.set(UpdatePhase::Failed {
                        reason: "下载文件已变化，已取消安装，请重新下载".into(),
                    });
                    return;
                }
                if self.cancel.load(Ordering::Relaxed) {
                    self.apply(UpdaterEvent::Cancelled, data, session, toasts);
                    return;
                }
                if let Err(reason) =
                    self.begin_install(data, session, download, replacement, latest, confirmed)
                {
                    self.phase.set(UpdatePhase::Failed { reason });
                }
            }
            UpdaterEvent::Placed { version } => {
                self.clear_check_results();
                self.phase.set(UpdatePhase::Updated {
                    version: version.clone(),
                });
                toasts.success(format!("已安装 XUN v{version}"));
            }
            UpdaterEvent::Cancelled => {
                self.clear_check_results();
                self.phase.set(UpdatePhase::Idle);
                toasts.info("已取消下载");
            }
            UpdaterEvent::DownloadFailed(error) => {
                if matches!(self.phase(), UpdatePhase::Downloading { .. })
                    && self.cancel.load(Ordering::Relaxed)
                    && matches!(
                        error,
                        UpdateError::Network { .. } | UpdateError::Transfer { .. }
                    )
                {
                    self.apply(UpdaterEvent::Cancelled, data, session, toasts);
                } else {
                    self.phase.set(UpdatePhase::Failed {
                        reason: describe_error(&error),
                    });
                }
            }
            UpdaterEvent::Failed(reason) => self.phase.set(UpdatePhase::Failed { reason }),
        }
    }

    fn up_to_date(&self, latest: Version) {
        self.clear_check_results();
        self.phase.set(UpdatePhase::UpToDate { latest });
    }

    fn apply_checked(&self, outcome: Result<Box<CheckedRelease>, String>, toasts: &Toasts) {
        let outcome = outcome.and_then(|checked| {
            let CheckedRelease {
                release,
                installed,
                backup,
            } = *checked;
            self.installed.set(installed.clone());
            self.backup.set(backup);
            if let InstalledKernel::Unusable { path, reason } = &installed
                && !path.is_file()
            {
                return Err(reason.clone());
            }
            let current = installed.current_version()?;
            let platform =
                Platform::host().ok_or_else(|| "当前平台没有对应的内核资产".to_owned())?;
            let decision = release
                .decide(current, platform)
                .map_err(|error| describe_decision_error(&error))?;
            Ok((decision, release, current.cloned()))
        });
        match outcome {
            Ok((Decision::UpToDate { latest }, _, current)) => {
                self.up_to_date(current.unwrap_or(latest));
                toasts.info("内核已是最新版本");
            }
            Ok((
                Decision::Available {
                    latest,
                    asset,
                    checksum,
                },
                release,
                current,
            )) => {
                self.release.replace(Some(release));
                self.installable.replace(Some(Installable {
                    latest: latest.clone(),
                    asset,
                    checksum,
                }));
                self.phase.set(UpdatePhase::Available {
                    current,
                    latest: latest.clone(),
                });
                toasts.info(available_receipt(&latest));
            }
            Err(reason) => {
                self.prepare(Retry::Check);
                self.phase.set(UpdatePhase::Failed {
                    reason: reason.clone(),
                });
                toasts.failure("检查内核更新失败", reason);
            }
        }
    }

    fn begin_install(
        &self,
        data: &DataStore,
        session: &KernelSession,
        download: OnlineDownload,
        replacement: Replacement,
        latest: Version,
        confirmed: Option<u64>,
    ) -> Result<(), String> {
        if !session.can_install() {
            return Err("内核状态正在变化，请稍后重试安装".into());
        }
        ensure_consent(
            session.phase() == crate::session::Phase::Running,
            session.start_generation(),
            confirmed,
        )?;
        let installed = self.installed();
        if let Some(reason) = self.write_blocker() {
            return Err(reason);
        }
        if installed
            .current_version()?
            .is_some_and(|current| current >= &latest)
            || replacement
                .installed
                .current_version()?
                .is_some_and(|current| current >= &latest)
        {
            self.clear_check_results();
            self.retry.set(Some(Retry::Check));
            return Err("当前内核已是同版或更新版本，已取消替换".into());
        }
        let (target, previous) = self.confirm_replacement(&data.dir(), &replacement)?;
        let (assembled, config_path) = data.assemble_for_launch()?;
        replacement.ensure_unchanged(&target)?;
        let staged = download.path.clone();
        self.transaction
            .set(HostTransaction::Update(Box::new(OnlineInstall {
                _download: download,
                latest,
                previous,
            })));
        self.phase.set(UpdatePhase::Installing);
        session.stage_launch(data, &assembled, &target);
        session.install_kernel(InstallPlan {
            staged,
            target: target.clone(),
            spec: xrz_core::SpawnSpec {
                kernel_path: target,
                config_path,
                api_addr: assembled.api_addr,
                bearer: Some(assembled.token),
                log_level: assembled.log_level.as_cli_str().to_owned(),
                pidfile: Some(data.dir().join(xrz_core::PIDFILE_NAME)),
            },
            socks_port: assembled.socks_port,
        });
        Ok(())
    }

    fn confirm_replacement(
        &self,
        data_dir: &std::path::Path,
        replacement: &Replacement,
    ) -> Result<(PathBuf, Option<BackupSnapshot>), String> {
        let cached = self.installed();
        let target =
            backup_source_path(&cached).ok_or_else(|| "没有找到内核二进制，无法替换".to_owned())?;
        ensure_replace_target(locate_kernel(data_dir), target)?;
        replacement.ensure_unchanged(target)?;
        if self
            .backup
            .get_untracked()
            .is_some_and(|snapshot| !snapshot.matches_file())
        {
            self.backup.set(None);
        }
        self.installed.set(replacement.installed.clone());
        let (target, previous) = install_replacement(&replacement.installed, self.backup())?;
        Ok((
            target,
            previous.map(|kernel| BackupSnapshot {
                kernel,
                fingerprint: replacement.fingerprint.clone(),
            }),
        ))
    }
}

fn update_allowed(phase: &UpdatePhase, retry: Option<Retry>) -> bool {
    matches!(phase, UpdatePhase::Available { .. })
        || (matches!(phase, UpdatePhase::Failed { .. }) && retry == Some(Retry::Online))
}

pub(crate) fn observe_m2_route(session: &KernelSession, set: impl Fn(Option<String>) + 'static) {
    let session = session.clone();
    effect(move || {
        let endpoint = (session.phase() == crate::session::Phase::Running)
            .then(|| session.http_port())
            .flatten()
            .map(|port| format!("127.0.0.1:{port}"));
        set(endpoint);
    });
}

pub fn observe_update_route(session: &KernelSession, updater: &Updater) {
    let updater = updater.clone();
    observe_m2_route(session, move |endpoint| {
        updater.set_proxy_endpoint(endpoint)
    });
}

pub fn observe_install_outcome(
    session: &KernelSession,
    updater: &Updater,
    data: &DataStore,
    toasts: &Toasts,
    events: &Events,
) {
    let (session, updater, data, toasts, events) = (
        session.clone(),
        updater.clone(),
        data.clone(),
        toasts.clone(),
        *events,
    );
    effect(move || updater.drain_install_outcomes(&session, &data, &toasts, &events));
}

pub fn status_text(
    installed: &InstalledKernel,
    phase: &UpdatePhase,
    stage: Option<InstallStage>,
) -> String {
    match phase {
        UpdatePhase::Idle => describe_installed(installed),
        UpdatePhase::Checking => "正在检查更新…".to_owned(),
        UpdatePhase::Available { current, latest } => match current {
            Some(current) => format!("可更新：{current} → {latest}"),
            None => format!("可安装 {latest}"),
        },
        UpdatePhase::UpToDate { latest } => format!("{latest} · 已是最新"),
        UpdatePhase::Downloading { received, total } => match total {
            Some(total) if *total > 0 => format!(
                "正在下载 {:.0}%（{} / {}）",
                (*received).min(*total) as f64 * 100.0 / *total as f64,
                bytes(*received),
                bytes(*total)
            ),
            _ => format!("正在下载（已收 {}）", bytes(*received)),
        },
        UpdatePhase::Installing => stage.map_or_else(
            || "正在安装内核…".to_owned(),
            |stage| stage.label().to_owned(),
        ),
        UpdatePhase::Updated { version } => format!("已更新到 {version}"),
        UpdatePhase::RolledBack { version } => format!("已回退到 {version}"),
        UpdatePhase::NeedsAttention { reason } => reason.clone(),
        UpdatePhase::Failed { reason } => format!("更新失败：{reason}"),
    }
}

pub fn describe_installed(installed: &InstalledKernel) -> String {
    match installed {
        InstalledKernel::Unknown => "正在读取内核版本…".to_owned(),
        InstalledKernel::Missing => "未安装内核".to_owned(),
        InstalledKernel::Found { version, .. } => version.to_string(),
        InstalledKernel::Unusable { reason, .. } => format!("内核不可用：{reason}"),
    }
}

fn available_receipt(latest: &Version) -> String {
    format!("发现新内核版本 v{latest}，可在「设置 → 内核」更新")
}

fn describe_error(error: &UpdateError) -> String {
    match error {
        UpdateError::NoRelease { .. } => "XUN 发布源没有适用于当前平台的稳定版本".to_owned(),
        UpdateError::Unauthorized { .. } => {
            "内核发布源拒绝了访问令牌，请在「设置 → 内核」清除或更换令牌".to_owned()
        }
        UpdateError::Network { .. } => "无法连接内核发布源，请检查网络后重试".to_owned(),
        UpdateError::Http { status, .. } => {
            format!("内核发布源暂时不可用（状态码 {status}），请稍后重试")
        }
        UpdateError::BadRelease { .. } => "内核发布信息无法解析，请稍后重新检查更新".to_owned(),
        UpdateError::MissingUrl { .. } => {
            "发布里缺少当前平台的内核文件，请稍后重新检查更新".to_owned()
        }
        UpdateError::Checksum(_)
        | UpdateError::ChecksumEncoding
        | UpdateError::ChecksumMismatch { .. } => {
            "下载校验失败，文件已丢弃；请重新检查更新".to_owned()
        }
        UpdateError::Transfer { .. } => "下载中断，请重试".to_owned(),
        UpdateError::TooLarge { .. } => "下载内容异常，超过大小上限".to_owned(),
        UpdateError::Cancelled => "下载已取消".to_owned(),
        UpdateError::NotFound { .. } => "发布里找不到这个文件，请稍后重新检查更新".to_owned(),
        UpdateError::Io { source, .. } => format!(
            "读写下载文件失败（{}），请检查磁盘空间与目录权限后重试",
            xrz_core::io_reason(source)
        ),
    }
}

pub(crate) fn describe_decision_error(error: &DecisionError) -> String {
    match error {
        DecisionError::Tag(_) => "内核发布版本号无法识别，请稍后重新检查更新".to_owned(),
        DecisionError::MissingAsset { .. } => {
            "发布里缺少当前平台的内核文件，请稍后重新检查更新".to_owned()
        }
        DecisionError::MissingChecksum { .. } => {
            "发布里缺少内核文件的校验值，请稍后重新检查更新".to_owned()
        }
    }
}

fn token_of(data: &DataStore) -> Option<String> {
    data.settings()
        .kernel_token
        .filter(|token| !token.is_empty())
        .map(|token| token.as_str().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> Version {
        Version::parse(text).expect("version")
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "xrz-updater-{tag}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .expect("clock")
                    .as_nanos()
            ));
            fs::create_dir_all(&path).expect("mkdir");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn download(dir: &TempDir) -> OnlineDownload {
        let directory = DownloadDir::create(&dir.0.join(UPDATE_DIR)).unwrap();
        let path = directory.0.join("download");
        fs::write(&path, b"download").unwrap();
        directory.claim(path).unwrap()
    }

    fn replacement_fixture(dir: &TempDir) -> Replacement {
        let path = dir.0.join("cached");
        fs::write(&path, b"cached").unwrap();
        Replacement {
            fingerprint: file_fingerprint(&path).unwrap(),
            installed: InstalledKernel::Found {
                path,
                version: version("1.2.2"),
            },
        }
    }

    fn hand_off(updater: &Updater, dir: &TempDir, previous: Option<BackupSnapshot>) -> PathBuf {
        let download = download(dir);
        let path = download.path.clone();
        updater
            .transaction
            .set(HostTransaction::Update(Box::new(OnlineInstall {
                _download: download,
                latest: version("1.2.3"),
                previous,
            })));
        updater.phase.set(UpdatePhase::Installing);
        path
    }

    #[component]
    fn UpdateEligibility() -> impl IntoElement {
        let dir = TempDir::new("eligibility");
        let data = DataStore::open_in(&dir.0);
        let session = KernelSession::start();
        let updater = Updater::new(&data, session.exit_gate());
        let toasts = Toasts::new();
        let found = |v| InstalledKernel::Found {
            path: dir.0.join("xun"),
            version: version(v),
        };
        updater.installed.set(InstalledKernel::Unknown);
        assert!(!updater.busy());
        assert!(!updater.can_check());
        updater.check(&data);
        assert_eq!(updater.phase(), UpdatePhase::Idle);
        updater.installed.set(InstalledKernel::Missing);
        assert!(updater.can_check());
        updater.exit_gate.begin();
        assert!(!updater.can_check());
        updater.exit_gate.cancel();
        let release = Release::kernel_fixture(&version("1.2.3"));
        let checked = |v| {
            Ok(Box::new(CheckedRelease {
                release: release.clone(),
                installed: found(v),
                backup: None,
            }))
        };
        for current in ["1.2.3", "1.2.4"] {
            updater.phase.set(UpdatePhase::Checking);
            assert!(!updater.can_check());
            updater.installed.set(found("1.2.2"));
            updater.apply_checked(checked(current), &toasts);
            assert_eq!(updater.installed(), found(current));
            assert_eq!(
                updater.phase(),
                UpdatePhase::UpToDate {
                    latest: version(current)
                }
            );
            assert!(!updater.has_installable());

            updater.apply_checked(checked("1.2.2"), &toasts);
            assert!(updater.has_installable());
            updater.installed.set(found(current));
            updater.update(&data);
            assert!(matches!(updater.phase(), UpdatePhase::UpToDate { .. }));
            assert!(!updater.has_installable());
            let reason = updater
                .begin_install(
                    &data,
                    &session,
                    download(&dir),
                    replacement_fixture(&dir),
                    version("1.2.3"),
                    None,
                )
                .unwrap_err();
            assert!(reason.contains("已取消替换"), "{reason}");
            assert!(session.install_stage().is_none());
            assert!(!dir.0.join("config.json").exists());
        }
        text("版本资格已核对")
    }

    #[test]
    fn unknown_blocks_checks_and_stale_releases_never_start_replacement() -> Result<(), String> {
        use nsh_engine::{EngineConfig, Root};
        use nsh_testing::Headless;

        let mut app = Headless::start(EngineConfig::new(Root::of::<UpdateEligibility>()))
            .map_err(|error| error.to_string())?;
        app.wait_for("版本资格已核对")
    }

    #[component]
    fn FailedHostHandoff() -> impl IntoElement {
        use crate::install::InstallEvent;
        use crate::session::{KernelEvent, Phase};

        let dir = TempDir::new("host-handoff");
        let data = DataStore::open_in(&dir.0);
        let link = xrz_share::parse(
            "vless://b831381d-6324-4d53-ad4f-8cda48b30811@127.0.0.1:443?type=tcp&security=none#A",
        )
        .unwrap();
        data.add_node_selecting_first(link.into()).unwrap();
        let assembled = data.assemble_current().unwrap();
        let session = KernelSession::start();
        session.stage_launch(&data, &assembled, &dir.0.join("running"));
        session.apply(KernelEvent::StateChanged(Phase::Starting));
        session.apply(KernelEvent::StateChanged(Phase::Running));
        let generation = session.start_generation();
        let updater = Updater::new(&data, session.exit_gate());
        let toasts = Toasts::new();
        let events = Events::new();
        for changed in [false, true] {
            let path = hand_off(&updater, &dir, None);
            if changed {
                fs::write(&path, b"unrelated file").unwrap();
            }
            session.stage_launch(&data, &assembled, &dir.0.join("candidate"));
            assert!(!session.can_install());
            session.apply(KernelEvent::Install(InstallEvent::Done(
                InstallOutcome::Failed("目录不可写".into()),
            )));
            updater.settle_install(session.install_outcome().unwrap(), &data, &toasts, &events);
            session.clear_install_outcome();
            assert_eq!(session.phase(), Phase::Running);
            assert_eq!(session.start_generation(), generation);
            assert!(session.can_install());
            assert_eq!(
                session.running_launch().unwrap().kernel,
                dir.0.join("running")
            );
            assert!(matches!(updater.phase(), UpdatePhase::Failed { .. }));
            assert!(
                updater
                    .transaction
                    .with_untracked(|state| matches!(state, HostTransaction::Idle))
            );
            assert_eq!(path.exists(), changed);
        }
        text("宿主拒绝已结算")
    }

    #[test]
    fn failed_handoff_cleans_only_the_original_download() -> Result<(), String> {
        use nsh_engine::{EngineConfig, Root};
        use nsh_testing::Headless;

        let mut app = Headless::start(EngineConfig::new(Root::of::<FailedHostHandoff>()))
            .map_err(|error| error.to_string())?;
        app.wait_for("宿主拒绝已结算")
    }

    #[component]
    fn HostReceipts() -> impl IntoElement {
        let dir = TempDir::new("receipts");
        let data = DataStore::open_in(&dir.0);
        let toasts = Toasts::new();
        let events = Events::new();
        let target = dir.0.join("kernel");
        fs::write(&target, b"old").unwrap();
        let previous = InstalledKernel::Found {
            path: target.clone(),
            version: version("1.2.2"),
        };
        let updater = Updater::with_initial(ExitGate::new(), previous.clone());
        let settle = |outcome| updater.settle_install(outcome, &data, &toasts, &events);
        settle(InstallOutcome::Installed);
        settle(InstallOutcome::Unresolved("无事务".into()));
        assert!(events.list().get().is_empty());
        assert_eq!(updater.phase(), UpdatePhase::Idle);
        assert_eq!(updater.installed(), previous);

        updater.prepare(Retry::Online);
        let path = hand_off(&updater, &dir, None);
        let unrelated = dir.0.join(UPDATE_DIR).join("user-file");
        fs::write(&unrelated, b"user").unwrap();
        settle(InstallOutcome::RolledBack("自检失败".into()));
        assert_eq!(updater.installed(), previous);
        assert_eq!(updater.retry(), Some(Retry::Online));
        assert!(!path.exists());

        let backup = BackupSnapshot {
            kernel: BackupKernel {
                target: target.clone(),
                version: version("1.2.2"),
            },
            fingerprint: file_fingerprint(&target).unwrap(),
        };
        let path = hand_off(&updater, &dir, Some(backup.clone()));
        settle(InstallOutcome::Installed);
        assert_eq!(
            updater.phase(),
            UpdatePhase::Updated {
                version: version("1.2.3")
            }
        );
        assert_eq!(updater.backup.get(), Some(backup));
        assert!(!path.exists());
        settle(InstallOutcome::Failed("重复回执".into()));
        assert_eq!(events.list().get().len(), 2);

        updater
            .transaction
            .set(HostTransaction::Rollback(version("1.2.2")));
        settle(InstallOutcome::Installed);
        assert_eq!(
            updater.phase(),
            UpdatePhase::RolledBack {
                version: version("1.2.2")
            }
        );
        assert_eq!(updater.installed(), previous);
        assert!(updater.backup().is_none());

        let path = hand_off(&updater, &dir, None);
        fs::write(&path, b"changed by user").unwrap();
        settle(InstallOutcome::InstalledWithWarning("停止未确认".into()));
        assert!(matches!(
            updater.phase(),
            UpdatePhase::NeedsAttention { .. }
        ));
        assert_eq!(
            updater.installed().current_version().unwrap(),
            Some(&version("1.2.3"))
        );
        assert_eq!(fs::read(path).unwrap(), b"changed by user");
        assert_eq!(fs::read(unrelated).unwrap(), b"user");
        text("宿主回执已核对")
    }

    #[test]
    fn host_receipts_require_a_transaction_and_clean_only_its_download() -> Result<(), String> {
        use nsh_engine::{EngineConfig, Root};
        use nsh_testing::Headless;

        let mut app = Headless::start(EngineConfig::new(Root::of::<HostReceipts>()))
            .map_err(|error| error.to_string())?;
        app.wait_for("宿主回执已核对")
    }

    #[component]
    fn MissingBackupDuringRollback() -> impl IntoElement {
        use crate::session::{KernelEvent, Phase};

        let dir = TempDir::new("missing-backup");
        let data = DataStore::open_in(&dir.0);
        let session = KernelSession::start();
        let updater = Updater::new(&data, session.exit_gate());
        let target = dir.0.join("xun");
        let path = install::backup_path(&target);
        fs::write(&path, b"backup").unwrap();
        updater.backup.set(Some(BackupSnapshot {
            kernel: BackupKernel {
                target,
                version: version("0.5.0"),
            },
            fingerprint: file_fingerprint(&path).unwrap(),
        }));
        session.apply(KernelEvent::StateChanged(Phase::Starting));
        session.apply(KernelEvent::StateChanged(Phase::Running));
        let generation = session.start_generation();
        fs::remove_file(&path).unwrap();
        updater.rollback_with_consent(&data, &session, Some(generation));
        assert!(updater.backup().is_none());
        assert_eq!(updater.retry(), Some(Retry::Rollback));
        assert_eq!(session.phase(), Phase::Running);
        assert_eq!(session.start_generation(), generation);
        assert!(session.install_stage().is_none());
        assert!(!dir.0.join("config.json").exists());
        text("已拒绝失效备份")
    }

    #[test]
    fn missing_backup_does_not_stop_a_running_instance() -> Result<(), String> {
        use nsh_engine::{EngineConfig, Root};
        use nsh_testing::Headless;

        let mut app = Headless::start(EngineConfig::new(Root::of::<MissingBackupDuringRollback>()))
            .map_err(|error| error.to_string())?;
        app.wait_for("已拒绝失效备份")
    }

    #[component]
    fn PlacementDecision() -> impl IntoElement {
        let dir = TempDir::new("placement-decision");
        let data = DataStore::open_in(&dir.0);
        let session = KernelSession::start();
        let toasts = Toasts::new();
        for (cancel, exit) in [(true, false), (false, true), (false, false)] {
            let gate = ExitGate::new();
            let updater = Updater::new(&data, gate.clone());
            updater.phase.set(UpdatePhase::Downloading {
                received: 1,
                total: Some(1),
            });
            let (commit, decision) = channel();
            if cancel {
                updater.cancel_download();
                assert!(updater.cancelling());
                updater.cancel_download();
                assert!(updater.busy());
                assert!(updater.cancelling());
            }
            if exit {
                gate.begin();
            }
            updater.apply(UpdaterEvent::ReadyToPlace(commit), &data, &session, &toasts);
            let allowed = !cancel && !exit;
            assert_eq!(decision.try_recv(), Ok(allowed));
            assert_eq!(updater.phase() == UpdatePhase::Installing, allowed);
            if allowed {
                updater.cancel_download();
                assert!(!updater.cancel.load(Ordering::Relaxed));
            }
        }
        assert!(!install::place_target(&dir.0).exists());
        text("完成安置决策")
    }

    #[test]
    fn first_placement_serializes_cancellation_exit_and_commit() -> Result<(), String> {
        use nsh_engine::{EngineConfig, Root};
        use nsh_testing::Headless;

        let mut app = Headless::start(EngineConfig::new(Root::of::<PlacementDecision>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("完成安置决策", std::time::Duration::from_secs(5))
    }

    #[component]
    fn DownloadCancellation() -> impl IntoElement {
        let dir = TempDir::new("download-cancellation");
        let data = DataStore::open_in(&dir.0);
        let session = KernelSession::start();
        let toasts = Toasts::new();
        let updater = Updater::with_initial(session.exit_gate(), InstalledKernel::Missing);
        let transfer = || UpdateError::Transfer {
            url: String::new(),
            detail: "断开".into(),
        };
        let network = || UpdateError::Network {
            url: String::new(),
            detail: "请求失败".into(),
        };
        let downloading = UpdatePhase::Downloading {
            received: 0,
            total: None,
        };
        for queued in [false, true] {
            for error in [network(), transfer()] {
                updater.phase.set(downloading.clone());
                updater.cancel.store(false, Ordering::Relaxed);
                updater.prepare(Retry::Online);
                if matches!(error, UpdateError::Transfer { .. }) {
                    updater
                        .sender
                        .send(UpdaterEvent::Progress(Progress {
                            received: 0,
                            total: Some(7),
                        }))
                        .unwrap();
                }
                if !queued {
                    updater.cancel_download();
                }
                updater
                    .sender
                    .send(UpdaterEvent::DownloadFailed(error))
                    .unwrap();
                if queued {
                    updater.cancel_download();
                }
                updater.pump(&data, &session, &toasts);
                assert_eq!(updater.phase(), UpdatePhase::Idle);
                assert!(!updater.cancelling());
                assert_eq!(updater.retry(), None);
            }
        }
        for changed in [false, true] {
            let download = download(&dir);
            let path = download.path.clone();
            updater.phase.set(downloading.clone());
            updater.cancel_download();
            if changed {
                fs::write(&path, b"replaced file").unwrap();
            }
            updater.apply(
                UpdaterEvent::Downloaded {
                    download,
                    replacement: replacement_fixture(&dir),
                    latest: version("1.2.3"),
                    confirmed: None,
                },
                &data,
                &session,
                &toasts,
            );
            assert_eq!(path.exists(), changed);
            if changed {
                assert!(matches!(updater.phase(), UpdatePhase::Failed { .. }));
            } else {
                assert_eq!(updater.phase(), UpdatePhase::Idle);
            }
        }
        for (phase, cancelled, error) in [
            (downloading.clone(), false, transfer()),
            (downloading.clone(), true, UpdateError::ChecksumEncoding),
            (UpdatePhase::Installing, true, network()),
            (
                downloading,
                true,
                UpdateError::TooLarge {
                    url: String::new(),
                    limit: 1,
                },
            ),
        ] {
            updater.phase.set(phase);
            updater.cancel.store(cancelled, Ordering::Relaxed);
            let reason = describe_error(&error);
            updater.apply(
                UpdaterEvent::DownloadFailed(error),
                &data,
                &session,
                &toasts,
            );
            assert_eq!(updater.phase(), UpdatePhase::Failed { reason });
            assert_eq!(updater.retry(), Some(Retry::Online));
        }
        text("取消与失败已结算")
    }

    #[test]
    fn cancellation_wins_over_queued_network_errors_only_during_download() -> Result<(), String> {
        use nsh_engine::{EngineConfig, Root};
        use nsh_testing::Headless;

        let mut app = Headless::start(EngineConfig::new(Root::of::<DownloadCancellation>()))
            .map_err(|error| error.to_string())?;
        app.wait_for("取消与失败已结算")
    }

    #[component]
    fn StartedDuringDownload() -> impl IntoElement {
        use crate::session::{KernelEvent, Phase};

        let dir = TempDir::new("start-during-download");
        let data = DataStore::open_in(&dir.0);
        let session = KernelSession::start();
        let updater = Updater::new(&data, session.exit_gate());
        let toasts = Toasts::new();
        let download = download(&dir);
        let staged = download.path.clone();
        updater.prepare(Retry::Online);
        updater.phase.set(UpdatePhase::Downloading {
            received: 0,
            total: None,
        });
        session.apply(KernelEvent::StateChanged(Phase::Starting));
        session.apply(KernelEvent::StateChanged(Phase::Running));
        updater.apply(
            UpdaterEvent::Downloaded {
                download,
                replacement: replacement_fixture(&dir),
                latest: version("2.0.0"),
                confirmed: None,
            },
            &data,
            &session,
            &toasts,
        );
        assert_eq!(session.phase(), Phase::Running);
        assert!(session.install_stage().is_none());
        assert_eq!(updater.retry(), Some(Retry::Online));
        assert!(!staged.exists());
        assert!(!dir.0.join("config.json").exists());
        text(status_text(&updater.installed(), &updater.phase(), None))
    }

    #[test]
    fn downloaded_event_does_not_interrupt_a_newly_started_session() -> Result<(), String> {
        use nsh_engine::{EngineConfig, Root};
        use nsh_testing::Headless;

        let mut app = Headless::start(EngineConfig::new(Root::of::<StartedDuringDownload>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("text:/未中断当前连接/", std::time::Duration::from_secs(5))
    }

    #[test]
    fn failed_online_placement_preserves_changed_and_neighboring_files() {
        let dir = TempDir::new("online-placement");
        let target = install::place_target(&dir.0);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, b"existing").unwrap();
        for changed in [false, true] {
            let download = download(&dir);
            let path = download.path.clone();
            let neighbor = path.with_file_name("other");
            fs::write(&neighbor, b"unrelated").unwrap();
            if changed {
                fs::write(&path, b"user file").unwrap();
            }
            assert!(
                download
                    .place(&ExitGate::new(), &dir.0, version("1.2.3"))
                    .is_err()
            );
            assert_eq!(path.exists(), changed);
            assert_eq!(fs::read(neighbor).unwrap(), b"unrelated");
            assert_eq!(fs::read(&target).unwrap(), b"existing");
        }
    }

    fn file_snapshot(source: &std::path::Path, target: &std::path::Path) -> FileInstallSnapshot {
        FileInstallSnapshot {
            installed: if target.exists() {
                InstalledKernel::Found {
                    path: target.to_owned(),
                    version: version("0.7.0"),
                }
            } else {
                InstalledKernel::Missing
            },
            target: target.to_owned(),
            target_fingerprint: file_fingerprint(target),
            source_fingerprint: file_fingerprint(source),
        }
    }

    fn install_fixture(
        gate: &ExitGate,
        source: &std::path::Path,
        target: &std::path::Path,
    ) -> Result<(Version, PathBuf), String> {
        let inspect = || Ok(file_snapshot(source, target));
        install_selected_file(gate, source, &inspect()?, inspect, |path| {
            installed_version(path).map_err(|error| error.to_string())
        })
    }

    #[test]
    #[ignore = "需要已核对版本的固定内核，由 kernel-smoke 执行"]
    fn pinned_kernel_file_install() {
        let dir = TempDir::new("pinned-file-install");
        let source = PathBuf::from(std::env::var_os("XUN_INSPECTION_CONTRACT_KERNEL").unwrap());
        let target = install::place_target(&dir.0);
        let expected = version(include_str!("../../../KERNEL_VERSION").trim());
        for _ in 0..2 {
            let (actual, path) = install_fixture(&ExitGate::new(), &source, &target).unwrap();
            assert_eq!(path, target);
            assert_eq!(actual, expected);
            assert_eq!(installed_version(&path).unwrap(), expected);
            assert!(!install::stage_path(&target).exists());
        }
    }

    #[test]
    fn file_install_rechecks_files_and_exit_after_probing_the_staged_copy() {
        for existing in [false, true] {
            for change in ["source", "target", "stage", "exit", "none"] {
                let dir = TempDir::new("install-during-probe");
                let source = dir.0.join("selected");
                let target = install::place_target(&dir.0);
                let backup = install::backup_path(&target);
                let stage = install::stage_path(&target);
                fs::create_dir_all(target.parent().unwrap()).unwrap();
                fs::write(&source, b"new").unwrap();
                fs::write(&backup, b"backup").unwrap();
                if existing {
                    fs::write(&target, b"old").unwrap();
                }
                let gate = ExitGate::new();
                let inspect = || Ok(file_snapshot(&source, &target));
                let result =
                    install_selected_file(&gate, &source, &inspect().unwrap(), inspect, |path| {
                        assert!(gate.installing());
                        assert_eq!(path, stage);
                        assert_eq!(fs::read(path).unwrap(), b"new");
                        match change {
                            "source" => fs::write(&source, b"different").unwrap(),
                            "target" => fs::write(&target, b"external").unwrap(),
                            "stage" => fs::write(path, b"changed").unwrap(),
                            "exit" => gate.begin(),
                            _ => {}
                        }
                        Ok(version("1.2.3"))
                    });
                assert!(!gate.installing());
                assert_eq!(result.is_ok(), change == "none", "{change}: {result:?}");
                match change {
                    "none" => assert_eq!(fs::read(&target).unwrap(), b"new"),
                    "target" => assert_eq!(fs::read(&target).unwrap(), b"external"),
                    _ if existing => assert_eq!(fs::read(&target).unwrap(), b"old"),
                    _ => assert!(!target.exists()),
                }
                assert!(source.is_file());
                if change == "stage" {
                    assert_eq!(fs::read(stage).unwrap(), b"changed");
                } else {
                    assert!(!stage.exists());
                }
                assert_eq!(fs::read(backup).unwrap(), b"backup");
            }
        }
    }

    #[test]
    fn normal_exit_waits_for_install_cleanup_without_blocking_the_event_loop() {
        use crate::exit::{ExitFlow, KernelStep};
        use crate::session::{KernelEvent, StopOutcome};
        use std::rc::Rc;

        let dir = TempDir::new("install-exit");
        let runtime = nsh_core::element::reactive::Runtime::default();
        let _entered = runtime.enter();
        Owner::detached().run(|| {
            let data = DataStore::open_in(&dir.0);
            let session = KernelSession::start();
            let proxy = crate::proxy::ProxyService::with_backend(
                &data,
                Arc::new(xrz_sysproxy::platform_backend()),
            );
            let gate = session.exit_gate();
            let guard = gate.begin_install().unwrap();
            let exits = signal(0);
            let flow = ExitFlow::with_executor(Rc::new(move || exits.update(|n| *n += 1)));
            flow.begin(&session, &proxy, &data);
            let request = flow.machine().pending_request().unwrap();
            session.apply(KernelEvent::StopResult {
                request,
                outcome: StopOutcome::Confirmed,
            });
            flow.pump(&session, &proxy, &data);
            assert_eq!(flow.machine().kernel(), &KernelStep::Confirmed);
            assert!(flow.machine().installing());
            assert_eq!(exits.get(), 0);
            drop(guard);
            flow.pump(&session, &proxy, &data);
            assert_eq!(exits.get(), 1);
        });
    }

    #[test]
    fn exit_during_staging_cancels_before_running_the_copy() {
        let dir = TempDir::new("exit-during-staging");
        let source = dir.0.join("selected");
        let target = install::place_target(&dir.0);
        let stage = install::stage_path(&target);
        fs::write(&source, b"selected").unwrap();
        let gate = ExitGate::new();
        let result = install_selected_file(
            &gate,
            &source,
            &file_snapshot(&source, &target),
            || {
                if stage.exists() {
                    assert!(gate.installing());
                    gate.begin();
                }
                Ok(file_snapshot(&source, &target))
            },
            |_| panic!("退出后不应继续探测"),
        );
        assert!(result.unwrap_err().contains("退出"));
        assert!(!gate.installing());
        assert!(!target.exists());
        assert!(!stage.exists());
    }

    #[test]
    fn staging_stops_at_the_exit_gate() {
        let dir = TempDir::new("placement-gate");
        let data_dir = dir.0.join("data");
        let staged = dir.0.join("kernel-download");
        fs::write(&staged, b"not-a-real-kernel").expect("write staged");

        let gate = ExitGate::new();
        gate.begin();
        let result = install_fixture(&gate, &staged, &install::place_target(&data_dir));
        assert!(result.is_err(), "退出中应拒绝安置：{result:?}");
        assert!(!data_dir.exists(), "退出中不得创建落盘目录");
        assert!(staged.is_file(), "暂存文件不应被消耗");
    }

    #[test]
    fn staging_proceeds_past_an_open_gate() {
        let dir = TempDir::new("placement-open");
        let data_dir = dir.0.join("data");
        let staged = dir.0.join("kernel-download");
        fs::write(&staged, b"not-a-real-kernel").expect("write staged");

        let gate = ExitGate::new();
        gate.begin();
        let target = install::place_target(&data_dir);
        let refused = install_fixture(&gate, &staged, &target).unwrap_err();
        let result = install_fixture(&ExitGate::new(), &staged, &target);
        assert!(
            matches!(result, Err(ref reason) if *reason != refused),
            "放行后应走到探测版本而不是退出拒绝：{result:?}"
        );
    }

    #[test]
    fn replacement_stops_at_the_exit_gate() {
        let dir = TempDir::new("replace-gate");
        let located = dir.0.join("bin").join("xun");
        fs::create_dir_all(located.parent().expect("parent")).expect("mkdir");
        fs::write(&located, b"old").expect("write located");
        let staged = dir.0.join("download.bin");
        fs::write(&staged, b"new").expect("write staged");

        let gate = ExitGate::new();
        gate.begin();
        let result = install_fixture(&gate, &staged, &located);
        assert!(result.is_err(), "退出中应拒绝置换：{result:?}");
        assert_eq!(fs::read(&located).expect("read"), b"old", "目标不应被改动");
    }

    #[cfg(unix)]
    #[test]
    fn replacement_targets_the_located_kernel_not_the_data_dir() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new("replace-located");
        let data_dir = dir.0.join("data");
        let located = dir.0.join("packaged").join("bin").join("xun");
        fs::create_dir_all(located.parent().expect("parent")).expect("mkdir located");
        fs::write(&located, b"#!/bin/sh\necho 'xun 0.1.0'\n").expect("write located");
        fs::set_permissions(&located, fs::Permissions::from_mode(0o755)).expect("chmod located");

        let staged = dir.0.join("download").join("xun");
        fs::create_dir_all(staged.parent().expect("parent")).expect("mkdir staged");
        fs::write(&staged, b"#!/bin/sh\necho 'xun 1.2.3'\n").expect("write staged");
        fs::set_permissions(&staged, fs::Permissions::from_mode(0o755)).expect("chmod staged");

        let (version, target) =
            install_fixture(&ExitGate::new(), &staged, &located).expect("replace");
        assert_eq!(version.to_string(), "1.2.3");
        assert_eq!(target, located, "就位路径就是被定位的现行内核");
        assert_eq!(
            fs::read(&target).expect("read target"),
            b"#!/bin/sh\necho 'xun 1.2.3'\n",
            "现行位置应换成新文件"
        );
        assert!(
            !install::backup_path(&target).exists(),
            "从文件安装不应创建或修改 .bak"
        );
        assert!(
            !data_dir.join("bin").exists(),
            "置换目标在定位位置时，数据目录不应被创建"
        );
    }

    #[test]
    fn idle_text_reports_the_installed_binary() {
        let found = InstalledKernel::Found {
            path: PathBuf::from("/bin/xun"),
            version: version("0.1.0"),
        };
        assert_eq!(status_text(&found, &UpdatePhase::Idle, None), "0.1.0");
        assert_eq!(
            status_text(&InstalledKernel::Missing, &UpdatePhase::Idle, None),
            "未安装内核"
        );
        assert_eq!(
            status_text(&InstalledKernel::Unknown, &UpdatePhase::Idle, None),
            "正在读取内核版本…"
        );
        let unusable = InstalledKernel::Unusable {
            path: PathBuf::from("/bin/xun"),
            reason: "内核 --version 退出码 1".to_owned(),
        };
        assert!(
            status_text(&unusable, &UpdatePhase::Idle, None).starts_with("内核不可用："),
            "不可用的二进制要给出原因"
        );
    }

    #[test]
    fn available_text_shows_the_transition_or_a_first_install() {
        let installed = InstalledKernel::Found {
            path: PathBuf::from("/bin/xun"),
            version: version("0.1.0"),
        };
        let available = UpdatePhase::Available {
            current: Some(version("0.1.0")),
            latest: version("0.2.0"),
        };
        assert_eq!(
            status_text(&installed, &available, None),
            "可更新：0.1.0 → 0.2.0"
        );

        let first = UpdatePhase::Available {
            current: None,
            latest: version("0.2.0"),
        };
        assert_eq!(status_text(&installed, &first, None), "可安装 0.2.0");
    }

    #[test]
    fn downloading_text_reports_percent_and_bytes() {
        let installed = InstalledKernel::Unknown;
        let known = UpdatePhase::Downloading {
            received: 1024 * 1024,
            total: Some(4 * 1024 * 1024),
        };
        let text = status_text(&installed, &known, None);
        assert!(text.contains("25%"), "{text}");
        assert!(text.contains("1.0 MB"), "{text}");
        assert!(text.contains("4.0 MB"), "{text}");

        let unknown = UpdatePhase::Downloading {
            received: 2048,
            total: None,
        };
        assert_eq!(
            status_text(&installed, &unknown, None),
            "正在下载（已收 2 KB）"
        );

        let over = UpdatePhase::Downloading {
            received: 10,
            total: Some(4),
        };
        assert!(status_text(&installed, &over, None).contains("100%"));
    }

    #[test]
    fn installing_text_prefers_the_host_stage() {
        let phase = UpdatePhase::Installing;
        assert_eq!(
            status_text(&InstalledKernel::Unknown, &phase, None),
            "正在安装内核…"
        );
        assert_eq!(
            status_text(
                &InstalledKernel::Unknown,
                &phase,
                Some(InstallStage::Restoring)
            ),
            "正在回滚旧内核"
        );
    }

    #[test]
    fn terminal_texts_are_explicit() {
        let updated = UpdatePhase::Updated {
            version: version("0.2.0"),
        };
        assert_eq!(
            status_text(&InstalledKernel::Unknown, &updated, None),
            "已更新到 0.2.0"
        );
        let up_to_date = UpdatePhase::UpToDate {
            latest: version("0.1.0"),
        };
        assert_eq!(
            status_text(&InstalledKernel::Unknown, &up_to_date, None),
            "0.1.0 · 已是最新"
        );
        let warning = UpdatePhase::NeedsAttention {
            reason: "内核已回退，但自检进程未能确认停止".into(),
        };
        assert_eq!(
            status_text(&InstalledKernel::Unknown, &warning, None),
            "内核已回退，但自检进程未能确认停止"
        );
        let failed = UpdatePhase::Failed {
            reason: "连不上 GitHub".to_owned(),
        };
        assert_eq!(
            status_text(&InstalledKernel::Unknown, &failed, None),
            "更新失败：连不上 GitHub"
        );
    }

    #[test]
    fn missing_kernel_instead_of_update_means_install() {
        let idle = UpdatePhase::Idle;
        let missing = InstalledKernel::Missing;
        assert_eq!(status_text(&missing, &idle, None), "未安装内核");
        let updated = UpdatePhase::Updated {
            version: version("0.2.0"),
        };
        assert_eq!(status_text(&missing, &updated, None), "已更新到 0.2.0");
    }

    #[test]
    fn network_errors_become_actionable_chinese() {
        let no_release = UpdateError::NoRelease {
            repo: "owner/repo".to_owned(),
        };
        let text = describe_error(&no_release);
        assert!(
            text.contains("稳定版本") && !text.contains("令牌"),
            "{text}"
        );
        assert!(!text.contains("owner/repo"), "错误文案不带仓库标识：{text}");

        let unauthorized = UpdateError::Unauthorized {
            status: 401,
            url: "https://api.github.com/x".to_owned(),
        };
        let text = describe_error(&unauthorized);
        assert!(!text.contains("https://"), "错误文案不带 URL：{text}");
        assert!(
            text.contains("设置 → 内核") && text.contains("清除"),
            "{text}"
        );

        let http = UpdateError::Http {
            status: 500,
            url: "https://api.github.com/x".to_owned(),
        };
        let text = describe_error(&http);
        assert!(text.contains("500"), "{text}");
        assert!(!text.contains("HTTP"), "错误文案不带技术原文：{text}");

        let io = UpdateError::Io {
            path: PathBuf::from("/home/user/secret/download.bin"),
            source: std::io::Error::from(std::io::ErrorKind::PermissionDenied),
        };
        let text = describe_error(&io);
        assert_eq!(
            text,
            "读写下载文件失败（没有权限访问文件或目录），请检查磁盘空间与目录权限后重试"
        );
        assert!(!text.contains("/home/user"), "错误文案不带绝对路径：{text}");
    }

    #[test]
    fn decision_errors_speak_chinese_without_asset_names() {
        use xrz_core::TagError;
        let missing_asset = DecisionError::MissingAsset {
            latest: version("0.2.0"),
            expected: "xun-0.2.0-linux-x86_64".to_owned(),
            available: vec!["xun-0.2.0-windows-x86_64.exe".to_owned()],
        };
        let text = describe_decision_error(&missing_asset);
        assert!(text.contains("当前平台"), "{text}");
        assert!(!text.contains("xun-0.2.0"), "错误文案不带资产名：{text}");

        let missing_checksum = DecisionError::MissingChecksum {
            asset: "xun-0.2.0-linux-x86_64".to_owned(),
            expected: "xun-0.2.0-linux-x86_64.sha256".to_owned(),
            available: Vec::new(),
        };
        let text = describe_decision_error(&missing_checksum);
        assert!(text.contains("校验值"), "{text}");
        assert!(!text.contains(".sha256"), "错误文案不带文件名词：{text}");

        let tag = DecisionError::Tag(TagError::Prefix {
            tag: "nightly".to_owned(),
        });
        let text = describe_decision_error(&tag);
        assert!(text.contains("版本号"), "{text}");
        assert!(!text.contains("nightly"), "{text}");
    }

    #[test]
    fn byte_formatting_stays_readable() {
        assert_eq!(bytes(512), "512 B");
        assert_eq!(bytes(2048), "2 KB");
        assert_eq!(bytes(3 * 1024 * 1024 + 512 * 1024), "3.5 MB");
    }
    #[cfg(unix)]
    fn kernel_script(path: &std::path::Path, version: &str) {
        use std::os::unix::fs::PermissionsExt;

        fs::write(path, format!("#!/bin/sh\necho 'xun {version}'\n")).expect("write kernel");
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod kernel");
    }

    #[cfg(unix)]
    #[test]
    fn checked_release_probes_the_file_after_external_replacement() {
        let dir = TempDir::new("checked-release");
        let target = install::place_target(&dir.0);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        kernel_script(&target, "1.2.2");
        assert_eq!(locate_kernel(&dir.0).unwrap(), target);
        let release = Release::kernel_fixture(&version("1.2.3"));
        for current in ["1.2.2", "1.2.3", "1.2.4"] {
            kernel_script(&target, current);
            let checked = CheckedRelease::probe(release.clone(), &dir.0);
            assert_eq!(
                checked.installed,
                InstalledKernel::Found {
                    path: target.clone(),
                    version: version(current),
                }
            );
        }
    }

    #[cfg(unix)]
    #[component]
    fn RestoreCache() -> impl IntoElement {
        let dir = TempDir::new("restore-cache");
        let data = DataStore::open_in(&dir.0);
        let session = KernelSession::start();
        let toasts = Toasts::new();
        let events = Events::new();
        let target = install::place_target(&dir.0);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, b"broken").unwrap();
        assert_eq!(locate_kernel(&dir.0).unwrap(), target);
        let previous = InstalledKernel::Found {
            path: target.clone(),
            version: version("1.2.2"),
        };
        let updater = Updater::with_initial(session.exit_gate(), previous.clone());
        let settle = |outcome| updater.settle_install(outcome, &data, &toasts, &events);
        let apply_probe = || {
            let event = updater
                .events
                .with(|rx| rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap());
            assert!(matches!(event, UpdaterEvent::Probed { .. }));
            updater.apply(event, &data, &session, &toasts);
        };
        updater.apply_checked(
            Ok(Box::new(CheckedRelease {
                release: Release::kernel_fixture(&version("1.2.3")),
                installed: previous.clone(),
                backup: Some(BackupSnapshot {
                    kernel: BackupKernel {
                        target: target.clone(),
                        version: version("1.2.1"),
                    },
                    fingerprint: file_fingerprint(&target).unwrap(),
                }),
            })),
            &toasts,
        );
        updater.prepare(Retry::Online);
        let staged = hand_off(&updater, &dir, None);
        settle(InstallOutcome::Failed("还原备份失败".into()));
        assert!(!staged.exists());
        assert_eq!(updater.installed(), previous);
        assert!(updater.backup().is_some());
        assert!(updater.start_blocker().is_none());

        let staged = hand_off(&updater, &dir, None);
        settle(InstallOutcome::RestoreFailed("文件状态未确认".into()));
        assert_ne!(updater.installed(), previous);
        assert!(updater.backup().is_none());
        assert!(updater.start_blocker().is_some());
        assert!(!updater.can_check());
        assert!(!staged.exists());
        apply_probe();
        assert!(matches!(
            updater.installed(),
            InstalledKernel::Unusable { .. }
        ));
        assert!(updater.start_blocker().is_some());
        assert!(updater.can_check());
        assert_eq!(updater.retry(), None);
        assert!(!updater.has_installable());

        kernel_script(&target, "1.2.4");
        updater.apply_checked(
            Ok(Box::new(CheckedRelease {
                release: Release::kernel_fixture(&version("1.2.3")),
                installed: previous.clone(),
                backup: None,
            })),
            &toasts,
        );
        updater.prepare(Retry::Online);
        hand_off(&updater, &dir, None);
        settle(InstallOutcome::RestoreFailed("还原失败".into()));
        apply_probe();
        assert_eq!(
            updater.installed().current_version().unwrap(),
            Some(&version("1.2.4"))
        );
        assert!(!updater.has_installable());
        assert_eq!(updater.retry(), None);
        updater.update(&data);
        assert!(matches!(updater.phase(), UpdatePhase::Failed { .. }));

        updater.prepare(Retry::Online);
        let path = hand_off(&updater, &dir, None);
        for outcome in [
            InstallOutcome::Unresolved("等待停止".into()),
            InstallOutcome::RolledBack("延后还原".into()),
        ] {
            session.apply(crate::session::KernelEvent::Install(
                crate::install::InstallEvent::Done(outcome),
            ));
        }
        updater.drain_install_outcomes(&session, &data, &toasts, &events);
        assert!(session.install_outcome().is_none());
        assert!(!path.exists());
        assert!(updater.start_blocker().is_some());
        assert!(!updater.can_check());
        assert_eq!(updater.retry(), None);
        assert_eq!(
            updater.phase(),
            UpdatePhase::Failed {
                reason: "延后还原".into()
            }
        );
        apply_probe();
        assert!(updater.start_blocker().is_none());
        assert!(updater.can_check());

        updater.prepare(Retry::Rollback);
        updater
            .transaction
            .set(HostTransaction::Rollback(version("1.2.1")));
        updater.phase.set(UpdatePhase::Installing);
        updater.installed.set(previous);
        settle(InstallOutcome::Unresolved("等待停止".into()));
        assert!(updater.start_blocker().is_some());
        assert!(!updater.can_check());
        settle(InstallOutcome::RestoreFailed("还原失败".into()));
        assert!(updater.start_blocker().is_some());
        apply_probe();
        assert_eq!(
            updater.installed(),
            InstalledKernel::Found {
                path: target,
                version: version("1.2.4")
            }
        );
        assert!(updater.start_blocker().is_none());
        assert_eq!(updater.retry(), Some(Retry::Rollback));
        assert!(updater.backup().is_none());
        text("还原结果已复核")
    }

    #[cfg(unix)]
    #[test]
    fn restore_failure_blocks_start_until_a_successful_probe() -> Result<(), String> {
        use nsh_engine::{EngineConfig, Root};
        use nsh_testing::Headless;

        let mut app = Headless::start(EngineConfig::new(Root::of::<RestoreCache>()))
            .map_err(|error| error.to_string())?;
        app.wait_for("还原结果已复核")
    }

    #[cfg(unix)]
    #[component]
    fn ReplacementReceipts() -> impl IntoElement {
        let dir = TempDir::new("replacement-receipts");
        let data = DataStore::open_in(&dir.0);
        let session = KernelSession::start();
        let toasts = Toasts::new();
        let events = Events::new();
        let target = install::place_target(&dir.0);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        let found = |v| InstalledKernel::Found {
            path: target.clone(),
            version: version(v),
        };
        let updater = Updater::with_initial(session.exit_gate(), found("1.2.1"));
        let probe = || {
            let path = target.clone();
            thread::spawn(move || {
                let (sender, _) = channel();
                online_backup_guard(&path, &version("1.2.3"), &sender).unwrap()
            })
            .join()
            .unwrap()
        };
        kernel_script(&target, "1.2.2");
        for outcome in [
            InstallOutcome::Failed("交接失败".into()),
            InstallOutcome::RolledBack("已还原".into()),
            InstallOutcome::Installed,
        ] {
            updater.installed.set(found("1.2.1"));
            let (_, backup) = updater.confirm_replacement(&dir.0, &probe()).unwrap();
            let backup = backup.unwrap();
            assert_eq!(backup.kernel.version, version("1.2.2"));
            assert_eq!(
                Some(&backup.fingerprint),
                file_fingerprint(&target).as_ref()
            );
            hand_off(&updater, &dir, Some(backup));
            let success = outcome == InstallOutcome::Installed;
            updater.settle_install(outcome, &data, &toasts, &events);
            if success {
                assert_eq!(updater.backup().unwrap().version, version("1.2.2"));
            } else {
                assert_eq!(updater.installed(), found("1.2.2"));
            }
        }
        updater.installed.set(found("1.2.1"));
        let replacement = probe();
        fs::write(&target, b"broken").unwrap();
        updater.apply(
            UpdaterEvent::Downloaded {
                download: download(&dir),
                replacement,
                latest: version("1.2.3"),
                confirmed: None,
            },
            &data,
            &session,
            &toasts,
        );
        assert!(
            matches!(updater.phase(), UpdatePhase::Failed { reason } if reason.contains("内核文件已变化"))
        );
        assert!(session.install_stage().is_none());
        assert!(!dir.0.join("config.json").exists());
        let (_, backup) = updater.confirm_replacement(&dir.0, &probe()).unwrap();
        assert!(backup.is_none());
        hand_off(&updater, &dir, backup);
        updater.settle_install(
            InstallOutcome::RolledBack("已还原".into()),
            &data,
            &toasts,
            &events,
        );
        assert!(matches!(
            updater.installed(),
            InstalledKernel::Unusable { .. }
        ));
        assert!(updater.backup().is_none());
        text("替换目标已复核")
    }

    #[cfg(unix)]
    #[test]
    fn replacement_uses_reprobed_version_and_rejects_later_changes() -> Result<(), String> {
        use nsh_engine::{EngineConfig, Root};
        use nsh_testing::Headless;

        let mut app = Headless::start(EngineConfig::new(Root::of::<ReplacementReceipts>()))
            .map_err(|error| error.to_string())?;
        app.wait_for("替换目标已复核")
    }

    #[cfg(unix)]
    #[test]
    fn replacement_reprobes_current_version_even_without_backup() {
        let dir = TempDir::new("current-reprobe");
        let target = dir.0.join("xun");
        let (sender, events) = channel();
        let latest = version("1.2.3");
        kernel_script(&target, "1.2.2");
        let replacement = online_backup_guard(&target, &latest, &sender).unwrap();
        assert_eq!(
            replacement.installed.current_version().unwrap(),
            Some(&version("1.2.2"))
        );
        assert_eq!(Some(replacement.fingerprint), file_fingerprint(&target));
        for current in ["1.2.3", "1.2.4"] {
            kernel_script(&target, current);
            assert!(online_backup_guard(&target, &latest, &sender).is_none());
            assert!(matches!(
                events.try_recv(),
                Ok(UpdaterEvent::Probed { installed: InstalledKernel::Found { version: v, .. }, backup: None })
                    if v == version(current)
            ));
            assert!(matches!(
                events.try_recv(),
                Ok(UpdaterEvent::AlreadyCurrent(v)) if v == version(current)
            ));
        }
    }

    #[cfg(unix)]
    #[test]
    fn backup_candidate_rejects_a_replaced_bad_target_and_leaves_backup_untouched() {
        let dir = TempDir::new("backup-candidate");
        let target = dir.0.join("xun");
        let backup = install::backup_path(&target);
        kernel_script(&target, "0.6.0");
        kernel_script(&backup, "0.5.0");
        assert!(backup_candidate(&target).is_ok());
        let backup_bytes = fs::read(&backup).expect("read backup");

        fs::write(&target, b"#!/bin/sh\nexit 1\n").expect("replace target");

        assert!(backup_candidate(&target).is_err());
        let (sender, events) = channel();
        assert!(online_backup_guard(&target, &version("0.7.0"), &sender).is_none());
        let Ok(UpdaterEvent::Probed {
            installed: InstalledKernel::Unusable { reason, .. },
            backup: Some(preserved),
        }) = events.try_recv()
        else {
            panic!("存在可用备份且目标失效时应阻止替换");
        };
        assert!(matches!(events.try_recv(), Ok(UpdaterEvent::Failed(_))));
        assert!(reason.contains("版本"), "{reason}");
        assert_eq!(preserved.kernel.version, version("0.5.0"));
        assert_eq!(fs::read(&backup).expect("read backup"), backup_bytes);
    }

    #[cfg(unix)]
    #[test]
    fn online_backup_guard_allows_replacement_when_no_usable_backup_exists() {
        let dir = TempDir::new("backup-guard-invalid-backup");
        let target = dir.0.join("xun");
        kernel_script(&target, "0.6.0");
        let backup = install::backup_path(&target);
        kernel_script(&backup, "0.5.0");
        let (sender, _) = channel();
        let latest = version("0.7.0");
        assert!(online_backup_guard(&target, &latest, &sender).is_some());

        fs::write(&target, b"#!/bin/sh\nexit 1\n").expect("replace target");
        fs::write(&backup, b"broken").expect("replace backup");
        let replacement = online_backup_guard(&target, &latest, &sender).unwrap();
        assert!(matches!(
            replacement.installed,
            InstalledKernel::Unusable { .. }
        ));
        assert_eq!(
            install_replacement(&replacement.installed, None).unwrap(),
            (target, None)
        );
    }

    #[test]
    fn file_fingerprint_changes_when_the_same_path_is_replaced() {
        let dir = TempDir::new("fingerprint-change");
        let target = dir.0.join("xun");
        fs::write(&target, b"first").expect("write first");
        let first = file_fingerprint(&target).expect("fingerprint");
        fs::write(&target, b"second-version").expect("write second");
        let second = file_fingerprint(&target).expect("fingerprint");
        assert_ne!(first, second);
        assert!(file_fingerprint(&dir.0.join("missing")).is_none());
    }

    #[test]
    fn updater_uses_the_mounted_data_store_directory() -> Result<(), String> {
        use nsh_engine::{EngineConfig, Root};
        use nsh_testing::Headless;

        let mut app = Headless::start(EngineConfig::new(Root::of::<MountedDataStore>())).unwrap();
        app.wait_for("挂载目录已核对")
    }

    #[component]
    fn MountedDataStore() -> impl IntoElement {
        let dir = TempDir::new("mounted-data-store");
        let isolated = dir.0.join("mounted");
        fs::create_dir_all(isolated.join("bin")).unwrap();
        let expected = isolated.join("bin/xun");
        fs::write(&expected, b"placeholder").unwrap();
        provide_context(crate::IsolatedData(isolated.clone()));
        let services = crate::mount_services();
        assert_eq!(services.data.dir(), isolated);
        let updater = services.updater.clone();
        assert_eq!(updater.installed(), InstalledKernel::Unknown);
        set_interval(crate::session::PUMP_INTERVAL, move || services.pump(None));
        cleanup(move || drop(dir));
        text(move || match updater.installed() {
            InstalledKernel::Unknown => "等待探测",
            InstalledKernel::Unusable { path, .. } | InstalledKernel::Found { path, .. }
                if path == expected =>
            {
                "挂载目录已核对"
            }
            _ => "探测目录不一致",
        })
    }

    #[test]
    fn unusable_replacement_blocks_when_a_usable_backup_exists() {
        let dir = TempDir::new("unusable-backup-plan");
        let target = dir.0.join("xun");
        fs::write(&target, b"broken").expect("write target");
        let backup = BackupKernel {
            target: target.clone(),
            version: version("0.5.0"),
        };
        let result = install_replacement(
            &InstalledKernel::Unusable {
                path: target,
                reason: "内核 --version 退出码 1".to_owned(),
            },
            Some(backup),
        );
        let Err(reason) = result else {
            panic!("存在可用备份时应阻止破坏性更新");
        };
        assert!(reason.contains("0.5.0"), "{reason}");
        assert!(reason.contains("回退"), "{reason}");
    }
}

#[cfg(test)]
mod check_receipt_tests {
    use super::*;
    use crate::ui::Toasts;
    use nsh_base::button;
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;
    use std::time::Duration;

    #[component]
    fn CheckReceiptFixture() -> impl IntoElement {
        let updater = Updater::with_initial(ExitGate::new(), InstalledKernel::Unknown);
        let toasts = Toasts::new();
        let (up_to_date, failed) = (updater.clone(), updater.clone());
        let (t_up_to_date, t_failed) = (toasts.clone(), toasts.clone());
        view()
            .flex_col()
            .child(
                button()
                    .on_press(move || {
                        up_to_date.apply_checked(
                            Ok(Box::new(CheckedRelease {
                                release: Release::kernel_fixture(&version("1.2.3")),
                                installed: InstalledKernel::Found {
                                    path: "xun".into(),
                                    version: version("1.2.3"),
                                },
                                backup: None,
                            })),
                            &t_up_to_date,
                        )
                    })
                    .child(text("模拟已是最新")),
            )
            .child(
                button()
                    .on_press(move || {
                        failed.installable.replace(Some(Installable {
                            latest: version("2.0.0"),
                            asset: "old".into(),
                            checksum: "old.sum".into(),
                        }));
                        failed.apply_checked(
                            Err("连不上 GitHub，检查网络后重试".to_owned()),
                            &t_failed,
                        );
                        assert!(!failed.has_installable());
                        assert_eq!(failed.retry(), Some(Retry::Check));
                    })
                    .child(text("模拟检查失败")),
            )
            .child(toasts.record_entry())
            .child(toasts.mount())
    }

    #[test]
    fn check_receipts_render_with_pinned_wording() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<CheckReceiptFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("模拟已是最新", Duration::from_secs(10))?;
        app.press("role:button[模拟已是最新]")?;
        app.wait_for_within("内核已是最新版本", Duration::from_secs(10))?;
        app.press("role:button[模拟检查失败]")?;
        app.wait_for_within("检查内核更新失败", Duration::from_secs(10))?;
        Ok(())
    }

    fn version(text: &str) -> Version {
        Version::parse(text).expect("version")
    }

    #[test]
    fn failed_update_can_retry_while_a_downloaded_release_is_held() {
        let failed = UpdatePhase::Failed {
            reason: "下载失败".to_owned(),
        };
        assert!(update_allowed(&failed, Some(Retry::Online)));
        assert!(!update_allowed(&failed, None));
        for retry in [Retry::Check, Retry::File, Retry::Rollback] {
            assert!(!update_allowed(&failed, Some(retry)));
        }
        assert!(update_allowed(
            &UpdatePhase::Available {
                current: None,
                latest: version("2.0.0"),
            },
            Some(Retry::Check)
        ));
        assert!(!update_allowed(&UpdatePhase::Idle, Some(Retry::Online)));
        assert!(!update_allowed(
            &UpdatePhase::Installing,
            Some(Retry::Online)
        ));
    }

    #[test]
    fn consent_only_covers_the_running_instance_that_was_confirmed() {
        assert!(ensure_consent(false, 1, None).is_ok());
        assert!(ensure_consent(true, 2, None).is_err());
        assert!(ensure_consent(true, 2, Some(1)).is_err());
        assert!(ensure_consent(true, 2, Some(2)).is_ok());
    }

    #[test]
    fn only_first_install_skips_configuration_preflight() {
        preflight_update(&InstalledKernel::Missing, || panic!("首次安装不依赖节点")).unwrap();
        for installed in [
            InstalledKernel::Found {
                path: "xun".into(),
                version: version("1.0.0"),
            },
            InstalledKernel::Unusable {
                path: "xun".into(),
                reason: "版本过低".into(),
            },
        ] {
            for error in ["还没有可用节点", "本地入站端口不可用"] {
                let reason = preflight_update(&installed, || Err(error.into())).unwrap_err();
                assert!(reason.contains(error), "{reason}");
            }
            preflight_update(&installed, || Ok(())).unwrap();
        }
    }

    #[test]
    fn available_receipt_names_the_version_and_the_next_step() {
        assert_eq!(
            available_receipt(&version("2.0.0")),
            "发现新内核版本 v2.0.0，可在「设置 → 内核」更新"
        );
    }

    #[test]
    fn placement_rechecks_that_no_kernel_appeared() {
        assert!(
            ensure_place_available(Err(KernelLocateError::NotFound {
                searched: vec![PathBuf::from("/tmp/bin/xun")],
            }))
            .is_ok()
        );
        assert!(ensure_place_available(Ok(PathBuf::from("/tmp/bin/xun"))).is_err());
        let reason = ensure_place_available(Err(KernelLocateError::OverrideMissing {
            path: PathBuf::from("/tmp/missing"),
        }))
        .unwrap_err();
        assert!(reason.contains("XC_KERNEL_BIN"), "{reason}");
    }

    #[test]
    fn replacement_requires_the_cached_target_path() {
        let target = PathBuf::from("/tmp/bin/xun");
        assert!(ensure_replace_target(Ok(target.clone()), &target).is_ok());
        assert!(ensure_replace_target(Ok(PathBuf::from("/other/xun")), &target).is_err());
        assert!(
            ensure_replace_target(
                Err(KernelLocateError::NotFound { searched: vec![] }),
                &target
            )
            .is_err()
        );
        let reason = ensure_replace_target(
            Err(KernelLocateError::OverrideMissing {
                path: PathBuf::from("/tmp/missing"),
            }),
            &target,
        )
        .unwrap_err();
        assert!(reason.contains("XC_KERNEL_BIN"), "{reason}");
    }

    #[test]
    fn invalid_override_is_unusable_not_missing() {
        let error = KernelLocateError::OverrideMissing {
            path: PathBuf::from("/tmp/old-kernel"),
        };
        let installed = classify_locate_error(&error);
        match installed {
            InstalledKernel::Unusable { path, reason } => {
                assert_eq!(path, PathBuf::from("/tmp/old-kernel"));
                assert!(reason.contains("XC_KERNEL_BIN"), "{reason}");
            }
            other => panic!("无效环境变量不应识别为 {other:?}"),
        }
        assert_eq!(
            classify_locate_error(&KernelLocateError::NotFound {
                searched: vec![PathBuf::from("/tmp/bin/xun")],
            }),
            InstalledKernel::Missing
        );
    }

    #[test]
    fn unusable_missing_target_blocks_replacement_with_the_reason() {
        let reason = crate::kernel_error::describe(&KernelLocateError::OverrideMissing {
            path: PathBuf::from("/tmp/missing"),
        });
        let result = install_replacement(
            &InstalledKernel::Unusable {
                path: PathBuf::from("/tmp/missing"),
                reason: reason.clone(),
            },
            None,
        );
        assert_eq!(result, Err(reason));
    }

    #[test]
    fn usable_replacement_backs_up_the_current_version() {
        let target = PathBuf::from("/tmp/xun");
        let (planned, previous) = install_replacement(
            &InstalledKernel::Found {
                path: target.clone(),
                version: version("0.5.0"),
            },
            None,
        )
        .expect("plan");
        assert_eq!(planned, target);
        assert_eq!(
            previous,
            Some(BackupKernel {
                target,
                version: version("0.5.0"),
            })
        );
    }
}

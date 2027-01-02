use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use xrz_core::{KernelLocateError, SpawnSpec, locator::locate_kernel};

mod bundled;
#[cfg(target_os = "linux")]
mod linux;

pub const BACKUP_SUFFIX: &str = ".bak";
pub const STAGE_SUFFIX: &str = ".new";
const ROLLBACK_SWAP_SUFFIX: &str = ".rollback-swap";

#[derive(Debug, Clone)]
pub struct InstallPlan {
    pub staged: PathBuf,
    pub target: PathBuf,
    pub spec: SpawnSpec,
    pub socks_port: u16,
}

#[derive(Debug, Clone)]
pub struct RollbackPlan {
    pub target: PathBuf,
    pub spec: SpawnSpec,
    pub socks_port: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryNotice {
    pub result: Result<Repair, ()>,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallStage {
    Stopping,
    BackingUp,
    Swapping,
    Starting,
    Probing,
    Restoring,
}

impl InstallStage {
    pub fn label(self) -> &'static str {
        match self {
            Self::Stopping => "正在停止内核",
            Self::BackingUp => "正在备份旧内核",
            Self::Swapping => "正在替换内核",
            Self::Starting => "正在启动新内核",
            Self::Probing => "正在检查新内核",
            Self::Restoring => "正在回滚旧内核",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallOutcome {
    Installed,
    InstalledWithWarning(String),
    RolledBack(String),
    Failed(String),
    RestoreFailed(String),
    Unresolved(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallEvent {
    Stage(InstallStage),
    Done(InstallOutcome),
}

#[derive(Debug)]
pub enum InstallError {
    Missing {
        path: PathBuf,
    },
    SourceIsStage,
    StageChanged,
    ProtectedBundle,
    #[cfg(target_os = "linux")]
    ReadOnlyKernel,
    Io {
        path: PathBuf,
        source: io::Error,
    },
}

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing { .. } => write!(f, "要安装的内核文件不存在"),
            Self::SourceIsStage => write!(f, "不能把内核暂存文件自身作为安装来源"),
            Self::StageChanged => write!(f, "内核暂存文件已变化，已取消安装，请重新选择文件"),
            #[cfg(target_os = "linux")]
            Self::ReadOnlyKernel => write!(
                f,
                "内核目录不可写。内置内核请随 XUN Desktop 安装包更新；自定义内核请改用可写目录，重启应用后重新检查。"
            ),
            Self::ProtectedBundle => write!(
                f,
                "应用包内的内核不能写入；若 XC_KERNEL_BIN 指向应用包内文件，请撤销该环境变量并重启应用"
            ),
            Self::Io { source, .. } => match source.kind() {
                io::ErrorKind::NotFound => write!(f, "目标目录或文件不存在"),
                io::ErrorKind::PermissionDenied => write!(f, "没有权限写入内核目录"),
                io::ErrorKind::StorageFull => write!(f, "磁盘空间不足，无法写入内核文件"),
                io::ErrorKind::AlreadyExists => write!(f, "目标位置已有同名文件"),
                _ => match source.raw_os_error() {
                    Some(code) => write!(f, "写入内核文件失败（系统错误码 {code}）"),
                    None => write!(f, "写入内核文件失败"),
                },
            },
        }
    }
}

impl std::error::Error for InstallError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Missing { .. }
            | Self::SourceIsStage
            | Self::StageChanged
            | Self::ProtectedBundle => None,
            #[cfg(target_os = "linux")]
            Self::ReadOnlyKernel => None,
            Self::Io { source, .. } => Some(source),
        }
    }
}

pub fn backup_path(target: &Path) -> PathBuf {
    suffixed(target, BACKUP_SUFFIX)
}

pub fn stage_path(target: &Path) -> PathBuf {
    suffixed(target, STAGE_SUFFIX)
}

fn suffixed(target: &Path, suffix: &str) -> PathBuf {
    let mut path = target.as_os_str().to_os_string();
    path.push(suffix);
    PathBuf::from(path)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repair {
    Clean,
    Cleaned,
    Restored,
}

fn is_app_bundle_name(name: &OsStr) -> bool {
    let Some(name) = name.to_str() else {
        return false;
    };
    let Some((stem, extension)) = name.rsplit_once('.') else {
        return false;
    };
    !stem.is_empty() && extension.eq_ignore_ascii_case("app")
}

fn is_bundle_contents_name(name: &OsStr) -> bool {
    name.to_str()
        .is_some_and(|name| name.eq_ignore_ascii_case("Contents"))
}

fn path_inside_app(path: &Path) -> bool {
    let mut parts: Vec<&OsStr> = Vec::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop();
            }
            Component::RootDir | Component::Prefix(_) => parts.clear(),
            Component::Normal(name) => parts.push(name),
        }
    }
    parts
        .windows(2)
        .any(|pair| is_app_bundle_name(pair[0]) && is_bundle_contents_name(pair[1]))
}

fn target_inside_app(target: &Path) -> bool {
    path_inside_app(target)
        || fs::canonicalize(target).is_ok_and(|resolved| path_inside_app(&resolved))
        || target.parent().is_some_and(|parent| {
            fs::canonicalize(parent).is_ok_and(|resolved| path_inside_app(&resolved))
        })
}

pub(crate) fn ensure_writable_target(target: &Path) -> Result<(), InstallError> {
    if cfg!(target_os = "macos") && target_inside_app(target) {
        return Err(InstallError::ProtectedBundle);
    }
    #[cfg(target_os = "linux")]
    linux::ensure_writable(target)?;
    Ok(())
}

pub fn repair(target: &Path) -> Result<Repair, InstallError> {
    ensure_writable_target(target)?;
    let backup = backup_path(target);
    let stage = stage_path(target);
    let intermediate = suffixed(target, ROLLBACK_SWAP_SUFFIX);
    if intermediate.exists() {
        if !intermediate.is_file() || (target.exists() && backup.exists()) {
            return Err(InstallError::Io {
                path: intermediate,
                source: io::Error::from(io::ErrorKind::AlreadyExists),
            });
        }
        if !target.exists() {
            if !backup.is_file() {
                return Err(InstallError::Missing { path: backup });
            }
            fs::rename(&backup, target).map_err(|source| InstallError::Io {
                path: backup.clone(),
                source,
            })?;
        }
        fs::rename(&intermediate, &backup).map_err(|source| InstallError::Io {
            path: intermediate,
            source,
        })?;
        return Ok(Repair::Restored);
    }
    if !target.exists() && backup.is_file() {
        remove_if_exists(&stage)?;
        fs::rename(&backup, target).map_err(|source| InstallError::Io {
            path: backup.clone(),
            source,
        })?;
        return Ok(Repair::Restored);
    }
    let touched = remove_if_exists(&stage)?;
    Ok(if touched {
        Repair::Cleaned
    } else {
        Repair::Clean
    })
}

pub fn recover(data_dir: &Path) -> Option<RecoveryNotice> {
    let mut targets = vec![
        data_dir.join("bin").join("xun"),
        data_dir.join("bin").join("xun.exe"),
    ];
    match locate_kernel(data_dir) {
        Ok(path) | Err(KernelLocateError::OverrideMissing { path }) => targets.push(path),
        Err(KernelLocateError::NotFound { searched }) => targets.extend(searched),
    }
    let mut seen = std::collections::HashSet::new();
    let mut restored = false;
    let mut cleaned = false;
    let mut failure = None;
    for target in targets {
        if !seen.insert(target.clone()) {
            continue;
        }
        if !backup_path(&target).is_file()
            && !stage_path(&target).is_file()
            && !suffixed(&target, ROLLBACK_SWAP_SUFFIX).exists()
        {
            continue;
        }
        match repair(&target) {
            Ok(Repair::Restored) => restored = true,
            Ok(Repair::Cleaned) => cleaned = true,
            Ok(Repair::Clean) => {}
            Err(error) => failure = Some(error.to_string()),
        }
    }
    if let Some(error) = failure {
        return Some(RecoveryNotice {
            result: Err(()),
            message: format!("上次内核更新中断，恢复内核文件失败：{error}"),
        });
    }
    if let Some(notice) = recover_bundled(data_dir) {
        return Some(notice);
    }
    if restored {
        Some(RecoveryNotice {
            result: Ok(Repair::Restored),
            message: "上次内核更新中断，已从备份恢复旧内核".to_owned(),
        })
    } else if cleaned {
        Some(RecoveryNotice {
            result: Ok(Repair::Cleaned),
            message: "已清理上次内核更新残留的临时文件".to_owned(),
        })
    } else {
        None
    }
}

fn recover_bundled(data_dir: &Path) -> Option<RecoveryNotice> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let env_value = std::env::var_os(xrz_core::locator::KERNEL_ENV_VAR);
    let located = locate_kernel(data_dir);
    match bundled::install_if_needed(data_dir, &exe, env_value.as_deref(), &located) {
        Ok(_) => None,
        Err(error) => Some(RecoveryNotice {
            result: Err(()),
            message: format!("应用包内置内核复制失败，请手动安装内核：{error}"),
        }),
    }
}

pub fn swap(staged: &Path, target: &Path) -> Result<(), InstallError> {
    if !staged.is_file() {
        return Err(InstallError::Missing {
            path: staged.to_path_buf(),
        });
    }
    if !target.is_file() {
        return Err(InstallError::Missing {
            path: target.to_path_buf(),
        });
    }
    ensure_writable_target(target)?;

    let stage = stage_path(target);
    copy_executable(staged, &stage)?;

    let backup = backup_path(target);
    remove_if_exists(&backup)?;
    fs::rename(target, &backup).map_err(|source| InstallError::Io {
        path: target.to_path_buf(),
        source,
    })?;
    if let Err(source) = fs::rename(&stage, target) {
        let _ = fs::rename(&backup, target);
        let _ = fs::remove_file(&stage);
        return Err(InstallError::Io {
            path: target.to_path_buf(),
            source,
        });
    }
    Ok(())
}

pub fn replace(staged: &Path, target: &Path) -> Result<(), InstallError> {
    StagedKernel::copy(staged, target, false)?.publish()
}

pub(crate) struct StagedKernel<'a> {
    target: &'a Path,
    path: PathBuf,
    fingerprint: FileFingerprint,
    published: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileFingerprint {
    len: u64,
    modified: Option<std::time::SystemTime>,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    #[cfg(unix)]
    mode: u32,
    #[cfg(windows)]
    created: Option<std::time::SystemTime>,
}

impl FileFingerprint {
    fn from_metadata(metadata: &fs::Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            #[cfg(unix)]
            dev: metadata.dev(),
            #[cfg(unix)]
            ino: metadata.ino(),
            #[cfg(unix)]
            mode: metadata.mode(),
            #[cfg(windows)]
            created: metadata.created().ok(),
        }
    }
}

pub(crate) fn file_fingerprint(path: &Path) -> Option<FileFingerprint> {
    let metadata = fs::metadata(path).ok()?;
    metadata
        .is_file()
        .then(|| FileFingerprint::from_metadata(&metadata))
}

impl<'a> StagedKernel<'a> {
    pub(crate) fn copy(
        source: &Path,
        target: &'a Path,
        create_parent: bool,
    ) -> Result<Self, InstallError> {
        if !source.is_file() {
            return Err(InstallError::Missing {
                path: source.to_owned(),
            });
        }
        ensure_writable_target(target)?;
        if create_parent && let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|source| InstallError::Io {
                path: parent.to_owned(),
                source,
            })?;
        }
        let path = stage_path(target);
        if same_file(source, &path) {
            return Err(InstallError::SourceIsStage);
        }
        let io_error = |source| InstallError::Io {
            path: path.clone(),
            source,
        };
        let mut input = fs::File::open(source).map_err(io_error)?;
        let mut output = fs::File::create_new(&path).map_err(io_error)?;
        let copied = io::copy(&mut input, &mut output).and_then(|_| {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                output.set_permissions(fs::Permissions::from_mode(0o755))?;
            }
            #[cfg(windows)]
            output.set_modified(std::time::SystemTime::now())?;
            output.sync_all()
        });
        let metadata = output.metadata().map_err(io_error)?;
        drop(output);
        let stage = Self {
            target,
            path,
            fingerprint: FileFingerprint::from_metadata(&metadata),
            published: false,
        };
        copied.map_err(|source| InstallError::Io {
            path: stage.path.clone(),
            source,
        })?;
        stage.check_ownership()?;
        Ok(stage)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    fn check_ownership(&self) -> Result<(), InstallError> {
        if !self.path.is_symlink()
            && file_fingerprint(&self.path).as_ref() == Some(&self.fingerprint)
        {
            Ok(())
        } else {
            Err(InstallError::StageChanged)
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn publish_new(self) -> Result<(), InstallError> {
        self.check_ownership()?;
        fs::hard_link(&self.path, self.target).map_err(|source| InstallError::Io {
            path: self.target.to_owned(),
            source,
        })
    }

    pub(crate) fn publish(mut self) -> Result<(), InstallError> {
        self.check_ownership()?;
        fs::rename(self.path(), self.target).map_err(|source| InstallError::Io {
            path: self.target.to_owned(),
            source,
        })?;
        self.published = true;
        Ok(())
    }
}

impl Drop for StagedKernel<'_> {
    fn drop(&mut self) {
        if !self.published && self.check_ownership().is_ok() {
            let _ = remove_if_exists(&self.path);
        }
    }
}

pub fn commit(target: &Path) {
    if ensure_writable_target(target).is_err() {
        return;
    }
    let _ = fs::remove_file(backup_path(target));
}

pub fn rollback(target: &Path) -> Result<(), InstallError> {
    let backup = backup_path(target);
    if !backup.is_file() {
        return Err(InstallError::Missing { path: backup });
    }
    ensure_writable_target(target)?;
    if target.exists() {
        fs::remove_file(target).map_err(|source| InstallError::Io {
            path: target.to_path_buf(),
            source,
        })?;
    }
    fs::rename(&backup, target).map_err(|source| InstallError::Io {
        path: target.to_path_buf(),
        source,
    })
}

pub fn swap_backup(target: &Path) -> Result<(), InstallError> {
    let backup = backup_path(target);
    if !backup.is_file() {
        return Err(InstallError::Missing { path: backup });
    }
    if !target.is_file() {
        return Err(InstallError::Missing {
            path: target.to_path_buf(),
        });
    }
    ensure_writable_target(target)?;
    let intermediate = suffixed(target, ROLLBACK_SWAP_SUFFIX);
    if intermediate.exists() {
        return Err(InstallError::Io {
            path: intermediate,
            source: io::Error::from(io::ErrorKind::AlreadyExists),
        });
    }
    fs::rename(&backup, &intermediate).map_err(|source| InstallError::Io {
        path: backup.clone(),
        source,
    })?;
    fs::rename(target, &backup).map_err(|source| InstallError::Io {
        path: target.to_path_buf(),
        source,
    })?;
    fs::rename(&intermediate, target).map_err(|source| InstallError::Io {
        path: intermediate,
        source,
    })
}

pub fn place_target(dir: &Path) -> PathBuf {
    dir.join("bin").join(kernel_file_name())
}

pub fn place(staged: &Path, dir: &Path) -> Result<PathBuf, InstallError> {
    let target = place_target(dir);
    StagedKernel::copy(staged, &target, true)?.publish()?;
    Ok(target)
}

fn kernel_file_name() -> &'static str {
    if cfg!(windows) { "xun.exe" } else { "xun" }
}

fn same_file(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    match (fs::canonicalize(left), fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

fn copy_executable(from: &Path, to: &Path) -> Result<(), InstallError> {
    if same_file(from, to) {
        return Err(InstallError::SourceIsStage);
    }
    remove_if_exists(to)?;
    fs::copy(from, to).map_err(|source| InstallError::Io {
        path: to.to_path_buf(),
        source,
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(to, fs::Permissions::from_mode(0o755)).map_err(|source| {
            InstallError::Io {
                path: to.to_path_buf(),
                source,
            }
        })?;
    }
    Ok(())
}

fn remove_if_exists(path: &Path) -> Result<bool, InstallError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(source) => Err(InstallError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "xrz-app-install-{}-{}-{}",
            std::process::id(),
            tag,
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, bytes).unwrap();
    }

    pub(super) fn target_and_staged(tag: &str) -> (PathBuf, PathBuf) {
        let dir = temp_dir(tag);
        let target = dir.join("bin").join("xun");
        let staged = dir.join("download").join("xun");
        write(&target, b"old");
        write(&staged, b"new");
        (target, staged)
    }

    #[test]
    fn swap_moves_the_old_binary_aside_and_installs_the_new_one() {
        let (target, staged) = target_and_staged("swap");

        swap(&staged, &target).expect("swap");

        assert_eq!(fs::read(&target).unwrap(), b"new");
        assert_eq!(fs::read(backup_path(&target)).unwrap(), b"old");
        assert!(!stage_path(&target).exists(), "暂存名应已被 rename 消耗");
        assert_eq!(fs::read(&staged).unwrap(), b"new", "下载文件保持原样");
    }

    #[test]
    fn commit_drops_the_backup() {
        let (target, staged) = target_and_staged("commit");
        swap(&staged, &target).expect("swap");

        commit(&target);

        assert_eq!(fs::read(&target).unwrap(), b"new");
        assert!(!backup_path(&target).exists());
    }

    #[test]
    fn rollback_restores_the_previous_binary() {
        let (target, staged) = target_and_staged("rollback");
        swap(&staged, &target).expect("swap");

        rollback(&target).expect("rollback");

        assert_eq!(fs::read(&target).unwrap(), b"old");
        assert!(!backup_path(&target).exists(), "备份已顶回原位");
    }

    #[test]
    fn repair_restores_the_backup_when_the_target_is_gone() {
        let dir = temp_dir("repair-restore");
        let target = dir.join("bin").join("xun");
        let backup = backup_path(&target);
        let stage = stage_path(&target);
        write(&backup, b"old");
        write(&stage, b"half");

        assert_eq!(repair(&target).unwrap(), Repair::Restored);

        assert_eq!(fs::read(&target).unwrap(), b"old");
        assert!(!backup.exists());
        assert!(!stage.exists());
    }

    #[test]
    fn repair_cleans_the_stage_and_keeps_the_rollback_backup() {
        let (target, staged) = target_and_staged("repair-clean");
        swap(&staged, &target).expect("swap");
        write(&stage_path(&target), b"half");

        assert_eq!(repair(&target).unwrap(), Repair::Cleaned);

        assert_eq!(fs::read(&target).unwrap(), b"new");
        assert_eq!(fs::read(backup_path(&target)).unwrap(), b"old");
        assert!(!stage_path(&target).exists());
    }

    #[test]
    fn repair_keeps_a_retained_backup_when_clean() {
        let (target, staged) = target_and_staged("repair-keep-backup");
        swap(&staged, &target).expect("swap");

        assert_eq!(repair(&target).unwrap(), Repair::Clean);
        assert_eq!(fs::read(&target).unwrap(), b"new");
        assert_eq!(fs::read(backup_path(&target)).unwrap(), b"old");
    }

    #[test]
    fn recover_restores_a_missing_target_from_the_backup() {
        let dir = temp_dir("recover-restore");
        let target = dir.join("bin").join(kernel_file_name());
        write(&backup_path(&target), b"old");
        write(&stage_path(&target), b"half");

        let notice = recover(&dir).expect("应报告恢复");
        assert_eq!(notice.result, Ok(Repair::Restored));
        assert_eq!(fs::read(&target).unwrap(), b"old");
        assert!(!backup_path(&target).exists());
        assert!(!stage_path(&target).exists());
    }

    #[test]
    fn recover_reports_stage_cleanup_without_touching_a_retained_backup() {
        let dir = temp_dir("recover-clean");
        let target = dir.join("bin").join(kernel_file_name());
        write(&target, b"current");
        write(&backup_path(&target), b"old");
        write(&stage_path(&target), b"half");

        let notice = recover(&dir).expect("应报告清理");
        assert_eq!(notice.result, Ok(Repair::Cleaned));
        assert_eq!(fs::read(&target).unwrap(), b"current");
        assert_eq!(fs::read(backup_path(&target)).unwrap(), b"old");
        assert!(!stage_path(&target).exists());
    }

    #[test]
    fn swap_backup_restores_old_and_keeps_the_replaced_kernel_as_backup() {
        let (target, staged) = target_and_staged("swap-backup");
        swap(&staged, &target).expect("swap");
        swap_backup(&target).expect("swap back");
        assert_eq!(fs::read(&target).unwrap(), b"old");
        assert_eq!(fs::read(backup_path(&target)).unwrap(), b"new");
        assert!(!stage_path(&target).exists());
    }

    #[test]
    fn swap_backup_requires_both_current_and_backup_files() {
        let (target, _) = target_and_staged("swap-backup-missing");
        assert!(matches!(
            swap_backup(&target).unwrap_err(),
            InstallError::Missing { .. }
        ));
        assert_eq!(fs::read(&target).unwrap(), b"old");
    }

    #[test]
    fn swap_backup_preserves_an_unrelated_stage() {
        let (target, _) = target_and_staged("swap-backup-stage");
        write(&backup_path(&target), b"previous");
        write(&stage_path(&target), b"staged");

        swap_backup(&target).unwrap();

        assert_eq!(fs::read(&target).unwrap(), b"previous");
        assert_eq!(fs::read(backup_path(&target)).unwrap(), b"old");
        assert_eq!(fs::read(stage_path(&target)).unwrap(), b"staged");
    }

    #[test]
    fn recover_interrupted_backup_swaps_preserves_both_versions_and_stage() {
        for phase in 1..=2 {
            let dir = temp_dir("recover-backup-swap");
            let target = dir.join("bin").join(kernel_file_name());
            let backup = backup_path(&target);
            let intermediate = suffixed(&target, ROLLBACK_SWAP_SUFFIX);
            write(&target, b"current");
            write(&backup, b"previous");
            write(&stage_path(&target), b"staged");
            fs::rename(&backup, &intermediate).unwrap();
            if phase == 2 {
                fs::rename(&target, &backup).unwrap();
            }

            assert_eq!(recover(&dir).unwrap().result, Ok(Repair::Restored));
            assert_eq!(fs::read(&target).unwrap(), b"current");
            assert_eq!(fs::read(&backup).unwrap(), b"previous");
            assert_eq!(fs::read(stage_path(&target)).unwrap(), b"staged");
            assert!(!intermediate.exists());
        }
    }

    #[test]
    fn repair_refuses_ambiguous_backup_swap_without_overwriting_files() {
        let (target, _) = target_and_staged("ambiguous-backup-swap");
        let backup = backup_path(&target);
        let intermediate = suffixed(&target, ROLLBACK_SWAP_SUFFIX);
        write(&backup, b"backup");
        write(&intermediate, b"intermediate");

        assert!(repair(&target).is_err());
        assert!(swap_backup(&target).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"old");
        assert_eq!(fs::read(&backup).unwrap(), b"backup");
        assert_eq!(fs::read(&intermediate).unwrap(), b"intermediate");
    }

    #[test]
    fn repair_is_a_no_op_in_a_clean_directory() {
        let (target, staged) = target_and_staged("repair-noop");
        remove_if_exists(&staged).unwrap();

        assert_eq!(repair(&target).unwrap(), Repair::Clean);
        assert_eq!(fs::read(&target).unwrap(), b"old");
    }

    #[test]
    fn swap_reports_missing_inputs() {
        let (target, staged) = target_and_staged("missing");
        let missing = target.with_file_name("nope");
        assert!(matches!(
            swap(&missing, &target).unwrap_err(),
            InstallError::Missing { path } if path == missing
        ));
        assert!(matches!(
            swap(&staged, &missing).unwrap_err(),
            InstallError::Missing { path } if path == missing
        ));
    }

    #[test]
    fn rollback_without_a_backup_is_an_error() {
        let (target, _) = target_and_staged("rollback-missing");

        assert!(matches!(
            rollback(&target).unwrap_err(),
            InstallError::Missing { .. }
        ));
        assert_eq!(fs::read(&target).unwrap(), b"old", "目标不应被删掉");
    }

    #[cfg(unix)]
    #[test]
    fn installed_binary_keeps_the_execute_bit() {
        use std::os::unix::fs::PermissionsExt;

        let (target, staged) = target_and_staged("exec");
        fs::set_permissions(&staged, fs::Permissions::from_mode(0o644)).unwrap();

        swap(&staged, &target).expect("swap");

        let mode = fs::metadata(&target).unwrap().permissions().mode();
        assert_ne!(mode & 0o111, 0, "缺少执行位：{mode:o}");
    }

    fn staged_file(tag: &str, bytes: &[u8]) -> PathBuf {
        let staged = temp_dir(tag).join("download.bin");
        write(&staged, bytes);
        staged
    }

    #[test]
    fn place_creates_the_bin_dir_and_installs_the_file() {
        let dir = temp_dir("place-fresh");
        let staged = staged_file("place-fresh-src", b"kernel-bytes");

        let target = place(&staged, &dir).expect("place");

        assert_eq!(target, dir.join("bin").join(kernel_file_name()));
        assert_eq!(fs::read(&target).unwrap(), b"kernel-bytes");
        assert!(!stage_path(&target).exists(), "暂存名应已被 rename 消耗");
    }

    #[test]
    fn place_overwrites_an_existing_kernel() {
        let dir = temp_dir("place-overwrite");
        let existing = dir.join("bin");
        fs::create_dir_all(&existing).unwrap();
        fs::write(existing.join(kernel_file_name()), b"stale").unwrap();
        let staged = staged_file("place-overwrite-src", b"fresh");

        let target = place(&staged, &dir).expect("place");

        assert_eq!(fs::read(&target).unwrap(), b"fresh");
    }

    #[test]
    fn place_reports_a_missing_source() {
        let dir = temp_dir("place-missing");
        let missing = dir.join("nope.bin");

        assert!(matches!(
            place(&missing, &dir).unwrap_err(),
            InstallError::Missing { path } if path == missing
        ));
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn staging_preserves_new_target_and_unowned_stage() {
        let (target, source) = target_and_staged("stage-owned");
        let path = stage_path(&target);
        let stage = StagedKernel::copy(&source, &target, false).unwrap();
        assert!(stage.publish_new().is_err());
        assert_eq!(fs::read(&target).unwrap(), b"old");
        assert!(!path.exists());
        let stage = StagedKernel::copy(&source, &target, false).unwrap();
        fs::remove_file(&path).unwrap();
        write(&path, b"external");
        assert!(matches!(stage.publish(), Err(InstallError::StageChanged)));
        assert!(StagedKernel::copy(&source, &target, false).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"external");
        assert_eq!(fs::read(&target).unwrap(), b"old");
        fs::remove_dir_all(target.parent().unwrap().parent().unwrap()).unwrap();
    }

    #[test]
    fn stage_source_is_not_removed() {
        let dir = temp_dir("replace-stage-source");
        let target = place_target(&dir);
        let backup = backup_path(&target);
        let stage = stage_path(&target);
        write(&target, b"old");
        write(&backup, b"usable-backup");
        write(&stage, b"selected-stage");

        let error = replace(&stage, &target).unwrap_err();

        assert!(matches!(error, InstallError::SourceIsStage));
        assert_eq!(fs::read(&stage).unwrap(), b"selected-stage");
        assert_eq!(fs::read(&target).unwrap(), b"old");
        assert_eq!(fs::read(&backup).unwrap(), b"usable-backup");

        let error = place(&stage, &dir).unwrap_err();
        assert!(matches!(error, InstallError::SourceIsStage));
        assert_eq!(fs::read(&stage).unwrap(), b"selected-stage");
    }

    #[test]
    fn missing_source_copy_hides_the_path() {
        let error = InstallError::Missing {
            path: PathBuf::from("/home/user/secret/xun"),
        };
        let text = error.to_string();
        assert_eq!(text, "要安装的内核文件不存在");
        assert!(!text.contains("/home/user"), "错误文案不带绝对路径：{text}");
    }

    #[test]
    fn io_copy_categorizes_the_cause_without_raw_system_text() {
        let cases = [
            (io::ErrorKind::NotFound, "目标目录或文件不存在"),
            (io::ErrorKind::PermissionDenied, "没有权限写入内核目录"),
            (io::ErrorKind::StorageFull, "磁盘空间不足，无法写入内核文件"),
            (io::ErrorKind::AlreadyExists, "目标位置已有同名文件"),
        ];
        for (kind, expected) in cases {
            let error = InstallError::Io {
                path: PathBuf::from("/home/user/secret/xun"),
                source: io::Error::from(kind),
            };
            let text = error.to_string();
            assert_eq!(text, expected, "{kind:?}");
        }
        let error = InstallError::Io {
            path: PathBuf::from("/home/user/secret/xun"),
            source: io::Error::from_raw_os_error(9999),
        };
        let text = error.to_string();
        assert_eq!(text, "写入内核文件失败（系统错误码 9999）");
        assert!(!text.contains("/home/user"), "错误文案不带绝对路径：{text}");
    }

    #[cfg(unix)]
    #[test]
    fn placed_binary_keeps_the_execute_bit() {
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_dir("place-exec");
        let staged = staged_file("place-exec-src", b"#!/bin/sh\n");
        fs::set_permissions(&staged, fs::Permissions::from_mode(0o644)).unwrap();

        let target = place(&staged, &dir).expect("place");

        let mode = fs::metadata(&target).unwrap().permissions().mode();
        assert_ne!(mode & 0o111, 0, "缺少执行位：{mode:o}");
    }

    #[test]
    fn replace_overwrites_the_target_and_keeps_the_backup() {
        let dir = temp_dir("replace-atomic");
        let target = dir.join("bin").join("xun");
        let backup = backup_path(&target);
        write(&target, b"old");
        write(&backup, b"usable-backup");
        let staged = staged_file("replace-atomic-src", b"new");

        replace(&staged, &target).expect("replace");

        assert_eq!(fs::read(&target).unwrap(), b"new");
        assert_eq!(fs::read(&backup).unwrap(), b"usable-backup");
        assert!(!stage_path(&target).exists());
    }

    #[test]
    fn replace_reports_a_missing_source_without_touching_the_target() {
        let dir = temp_dir("replace-missing");
        let target = dir.join("bin").join("xun");
        write(&target, b"old");
        let missing = dir.join("nope.bin");

        assert!(matches!(
            replace(&missing, &target).unwrap_err(),
            InstallError::Missing { path } if path == missing
        ));
        assert_eq!(fs::read(&target).unwrap(), b"old");
        assert!(!stage_path(&target).exists());
    }

    #[test]
    fn app_bundle_detection_is_limited_to_contents() {
        assert!(path_inside_app(Path::new(
            "/Applications/XUN Desktop.app/Contents/Helpers/xun"
        )));
        assert!(path_inside_app(Path::new(
            "/Applications/XUN Desktop.APP/Contents/MacOS/XUNDesktop"
        )));
        assert!(path_inside_app(Path::new(
            "/Applications/XUN Desktop.app/contents/Helpers/xun"
        )));
        assert!(!path_inside_app(Path::new(
            "/Applications/XUN Desktop.app/bin/xun"
        )));
        assert!(!path_inside_app(Path::new("/tmp/foo.app")));
        assert!(!path_inside_app(Path::new(
            "/Applications/XUN Desktop.app/Contents/../bin/xun"
        )));
        assert!(!path_inside_app(Path::new(
            "/Applications/XUN.apple/Contents/Helpers/xun"
        )));
        assert!(!path_inside_app(Path::new(
            "/Applications/xun.app.bak/Contents/Helpers/xun"
        )));
        assert!(!path_inside_app(Path::new("bin/xun")));
    }

    #[cfg(unix)]
    #[test]
    fn canonical_app_bundle_paths_are_protected_without_affecting_other_dirs() {
        use std::os::unix::fs::symlink;

        let dir = temp_dir("canonical-app");
        let app = dir.join("Real.app");
        let helper_dir = app.join("Contents").join("Helpers");
        let kernel = helper_dir.join("xun");
        write(&kernel, b"bundle-kernel");
        let alias = dir.join("alias");
        symlink(&helper_dir, &alias).unwrap();
        let outside_target = dir.join("plain").join("bin").join("xun");
        write(&outside_target, b"outside");

        assert!(target_inside_app(&kernel));
        assert!(target_inside_app(&alias.join("xun")));
        assert!(!target_inside_app(&outside_target));
        assert!(!target_inside_app(
            &dir.join("not-an-app.apple").join("xun")
        ));
    }

    #[test]
    fn app_bundle_write_guard_applies_only_on_macos() {
        let dir = temp_dir("bundle-write-guard");
        let target = dir.join("XUN Desktop.app/Contents/Helpers/xun");
        if cfg!(target_os = "macos") {
            assert!(matches!(
                ensure_writable_target(&target),
                Err(InstallError::ProtectedBundle)
            ));
        } else {
            assert!(ensure_writable_target(&target).is_ok());
        }
        fs::remove_dir(dir).unwrap();
        let text = InstallError::ProtectedBundle.to_string();
        assert!(text.contains("XC_KERNEL_BIN"), "{text}");
        assert!(text.contains("撤销"), "{text}");
        assert!(text.contains("重启"), "{text}");
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn non_macos_writes_under_app_named_dirs_still_work() {
        let dir = temp_dir("non-macos-app-dir");
        let target = dir.join("config.app").join("Contents").join("xun");
        write(&target, b"old");
        let staged = dir.join("staged");
        write(&staged, b"new");

        replace(&staged, &target).expect("非 macOS 不应启用应用包写入保护");

        assert_eq!(fs::read(&target).unwrap(), b"new");
    }
}

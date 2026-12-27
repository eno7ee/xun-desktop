use super::InstallError;
use std::ffi::{CString, c_char, c_int};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

const PACKAGE_BIN: &str = "usr/lib/xun-desktop/bin";

fn packaged(path: &Path, appdir: Option<&Path>) -> bool {
    path.starts_with(Path::new("/").join(PACKAGE_BIN))
        || appdir
            .filter(|root| root.is_absolute())
            .is_some_and(|root| path.starts_with(root.join(PACKAGE_BIN)))
}

fn directory_writable(dir: &Path) -> io::Result<bool> {
    unsafe extern "C" {
        fn access(path: *const c_char, mode: c_int) -> c_int;
    }
    const WRITE_AND_SEARCH: c_int = 2 | 1;
    let mut dir = dir;
    loop {
        if dir.as_os_str().is_empty() {
            dir = Path::new(".");
        }
        match fs::metadata(dir) {
            Ok(meta) => {
                if !meta.is_dir() || meta.permissions().readonly() {
                    return Ok(false);
                }
                let path = CString::new(dir.as_os_str().as_bytes())?;
                if unsafe { access(path.as_ptr(), WRITE_AND_SEARCH) } == 0 {
                    return Ok(true);
                }
                return Err(io::Error::last_os_error());
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                dir = dir.parent().ok_or(error)?;
            }
            Err(error) => return Err(error),
        }
    }
}

pub(super) fn ensure_writable(target: &Path) -> Result<(), InstallError> {
    let appdir = std::env::var_os("APPDIR");
    let protected = |path: &Path| packaged(path, appdir.as_deref().map(Path::new));
    let parent = target.parent().unwrap_or(Path::new("."));
    if protected(target)
        || fs::canonicalize(parent).is_ok_and(|path| protected(&path))
        || fs::canonicalize(target).is_ok_and(|path| protected(&path))
    {
        return Err(InstallError::ReadOnlyKernel);
    }
    match directory_writable(parent) {
        Ok(true) => Ok(()),
        Ok(false) => Err(InstallError::ReadOnlyKernel),
        Err(source) => match source.kind() {
            io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
                Err(InstallError::ReadOnlyKernel)
            }
            _ => Err(InstallError::Io {
                path: parent.to_owned(),
                source,
            }),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn package_paths_are_anchored_to_root_or_appimage_mount() {
        let mount = Path::new("/tmp/image");
        let kernel = mount.join(PACKAGE_BIN).join("xun");
        assert!(packaged(Path::new("/usr/lib/xun-desktop/bin/xun"), None));
        assert!(packaged(&kernel, Some(mount)));
        assert!(!packaged(&kernel, None));
        assert!(!packaged(Path::new("/usr/lib/xun-desktop/bin2/xun"), None));
        assert!(!packaged(Path::new("/opt/custom/xun"), Some(mount)));
    }

    #[test]
    fn read_only_parent_blocks_writes_without_touching_kernel_or_backup() {
        let (target, staged) = super::super::tests::target_and_staged("readonly");
        let dir = target.parent().unwrap();
        let backup = super::super::backup_path(&target);
        fs::write(&backup, b"backup").unwrap();
        let original = fs::read(&target).unwrap();
        fs::set_permissions(dir, fs::Permissions::from_mode(0o555)).unwrap();
        assert!(ensure_writable(&dir.join("missing/bin/xun")).is_err());
        assert!(super::super::swap(&staged, &target).is_err());
        assert!(super::super::replace(&staged, &target).is_err());
        assert!(super::super::swap_backup(&target).is_err());
        super::super::commit(&target);
        assert_eq!(fs::read(&target).unwrap(), original);
        assert_eq!(fs::read(&backup).unwrap(), b"backup");
        fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(ensure_writable(&target).is_ok());
        fs::remove_dir_all(dir.parent().unwrap()).unwrap();
    }
}

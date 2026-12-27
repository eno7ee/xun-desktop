use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use xrz_core::KernelLocateError;
use xrz_model::store::PreparedWrite;

use super::{InstallError, ensure_writable_target, is_app_bundle_name, is_bundle_contents_name};

pub(super) fn install_if_needed(
    data_dir: &Path,
    exe: &Path,
    env_value: Option<&OsStr>,
    located: &Result<PathBuf, KernelLocateError>,
) -> Result<Option<PathBuf>, InstallError> {
    let Some(source_path) = candidate(exe, env_value, located) else {
        return Ok(None);
    };
    let Some(app_dir) = app_dir_for_exe(exe) else {
        return Ok(None);
    };
    let target = data_dir.join("bin").join("xun");
    if target.starts_with(app_dir) {
        return Err(InstallError::ProtectedBundle);
    }
    ensure_writable_target(&target)?;
    let Some(bytes) = read_source(&source_path)? else {
        return Ok(None);
    };
    let prepared = PreparedWrite::new(&target, &bytes).map_err(|source| InstallError::Io {
        path: target.clone(),
        source,
    })?;
    set_executable(prepared.path())?;
    let linked = fs::hard_link(prepared.path(), &target);
    drop(prepared);
    linked.map_err(|source| InstallError::Io {
        path: target.clone(),
        source,
    })?;
    Ok(Some(target))
}

fn set_executable(path: &Path) -> Result<(), InstallError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))
            .map_err(|source| io_error(path, source))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

fn candidate(
    exe: &Path,
    env_value: Option<&OsStr>,
    located: &Result<PathBuf, KernelLocateError>,
) -> Option<PathBuf> {
    if override_present(env_value) {
        return None;
    }
    if !matches!(located, Err(KernelLocateError::NotFound { .. })) {
        return None;
    }
    source_for_exe(exe)
}

fn override_present(value: Option<&OsStr>) -> bool {
    value.is_some_and(|value| !value.to_string_lossy().trim().is_empty())
}

fn source_for_exe(exe: &Path) -> Option<PathBuf> {
    let app_dir = app_dir_for_exe(exe)?;
    Some(app_dir.join("Contents").join("Helpers").join("xun"))
}

fn app_dir_for_exe(exe: &Path) -> Option<&Path> {
    if exe
        .components()
        .any(|component| matches!(component, Component::CurDir | Component::ParentDir))
    {
        return None;
    }
    if exe.file_name()? != OsStr::new("XUNDesktop") {
        return None;
    }
    let macos_dir = exe.parent()?;
    if macos_dir.file_name()? != OsStr::new("MacOS") {
        return None;
    }
    let contents_dir = macos_dir.parent()?;
    if !is_bundle_contents_name(contents_dir.file_name()?) {
        return None;
    }
    let app_dir = contents_dir.parent()?;
    if !is_app_bundle_name(app_dir.file_name()?) {
        return None;
    }
    Some(app_dir)
}

fn read_source(source: &Path) -> Result<Option<Vec<u8>>, InstallError> {
    let Some(helpers) = source.parent() else {
        return Ok(None);
    };
    match fs::symlink_metadata(helpers) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            return Err(io_error(
                helpers,
                io::Error::from(io::ErrorKind::InvalidInput),
            ));
        }
        Ok(metadata) if !metadata.file_type().is_dir() => return Ok(None),
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error(helpers, error)),
    }
    let metadata = match fs::symlink_metadata(source) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error(source, error)),
    };
    if !metadata.file_type().is_file() {
        return Ok(None);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 == 0 {
            return Ok(None);
        }
    }
    if metadata.len() == 0 {
        return Err(io_error(
            source,
            io::Error::from(io::ErrorKind::InvalidData),
        ));
    }
    let bytes = fs::read(source).map_err(|error| io_error(source, error))?;
    if bytes.is_empty() {
        return Err(io_error(
            source,
            io::Error::from(io::ErrorKind::InvalidData),
        ));
    }
    Ok(Some(bytes))
}

fn io_error(path: &Path, source: io::Error) -> InstallError {
    InstallError::Io {
        path: path.to_path_buf(),
        source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "xrz-app-bundled-{}-{}-{}",
            std::process::id(),
            tag,
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_file(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, bytes).unwrap();
    }

    fn make_executable(path: &Path) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        #[cfg(not(unix))]
        {
            let _ = path;
        }
    }

    struct Fixture {
        app: PathBuf,
        exe: PathBuf,
        source: PathBuf,
        data: PathBuf,
    }

    fn fixture(tag: &str, bytes: &[u8]) -> Fixture {
        let root = temp_dir(tag);
        let app = root.join("XUN Desktop.app");
        let exe = app.join("Contents").join("MacOS").join("XUNDesktop");
        let source = app.join("Contents").join("Helpers").join("xun");
        write_file(&exe, b"app");
        make_executable(&exe);
        write_file(&source, bytes);
        make_executable(&source);
        let data = root.join("data");
        fs::create_dir_all(&data).unwrap();
        Fixture {
            app,
            exe,
            source,
            data,
        }
    }

    fn not_found() -> Result<PathBuf, KernelLocateError> {
        Err(KernelLocateError::NotFound {
            searched: Vec::new(),
        })
    }

    fn temp_files(dir: &Path) -> usize {
        fs::read_dir(dir)
            .map(|entries| {
                entries
                    .filter_map(|entry| entry.ok())
                    .filter(|entry| entry.path().extension() == Some(OsStr::new("tmp")))
                    .count()
            })
            .unwrap_or(0)
    }

    #[test]
    fn layout_accepts_only_formal_apps_and_rejects_outside_paths() {
        assert_eq!(
            source_for_exe(Path::new(
                "/Applications/XUN Desktop.app/Contents/MacOS/XUNDesktop"
            )),
            Some(PathBuf::from(
                "/Applications/XUN Desktop.app/Contents/Helpers/xun"
            ))
        );
        assert!(
            source_for_exe(Path::new(
                "/Applications/XUN Desktop.APP/contents/MacOS/XUNDesktop"
            ))
            .is_some()
        );
        for path in [
            "/Applications/XUN Desktop.app/Contents/MacOS/XUNDesktop2",
            "/Applications/XUN Desktop.app/Contents/MacOS/Other",
            "/Applications/XUN Desktop.app/Contents/MacOS/sub/XUNDesktop",
            "/Applications/XUN Desktop.app/bin/XUNDesktop",
            "/Applications/XUN Desktop/Contents/MacOS/XUNDesktop",
            "/Applications/.app/Contents/MacOS/XUNDesktop",
            "/Applications/XUN Desktop.app/Contents/MacOS/../MacOS/XUNDesktop",
            "/Applications/XUNDesktop",
        ] {
            assert!(source_for_exe(Path::new(path)).is_none(), "{path}");
        }
        let data = temp_dir("outside");
        let exe = data.join("XUNDesktop");
        write_file(&exe, b"app");
        assert!(
            install_if_needed(&data, &exe, None, &not_found())
                .unwrap()
                .is_none()
        );
        assert!(!data.join("bin").exists());
    }

    #[test]
    fn override_and_locator_gate_the_copy() {
        let exe = Path::new("/Applications/XUN Desktop.app/Contents/MacOS/XUNDesktop");
        let missing = not_found();
        let found = Ok(PathBuf::from("/tmp/xun"));
        let override_missing = Err(KernelLocateError::OverrideMissing {
            path: PathBuf::from("/nonexistent/xun"),
        });
        assert!(candidate(exe, None, &missing).is_some());
        assert!(candidate(exe, Some(OsStr::new("   ")), &missing).is_some());
        assert!(candidate(exe, Some(OsStr::new("/nonexistent/xun")), &missing).is_none());
        assert!(candidate(exe, Some(OsStr::new("/tmp/xun")), &found).is_none());
        assert!(candidate(exe, None, &override_missing).is_none());

        let fixture = fixture("override", b"kernel");
        let result = install_if_needed(
            &fixture.data,
            &fixture.exe,
            Some(OsStr::new("/nonexistent/xun")),
            &not_found(),
        )
        .unwrap();
        assert!(result.is_none());
        assert!(!fixture.data.join("bin").exists());
        let result =
            install_if_needed(&fixture.data, &fixture.exe, None, &override_missing).unwrap();
        assert!(result.is_none());
        assert!(!fixture.data.join("bin").exists());
    }

    #[test]
    fn copies_bundled_kernel_independently_with_private_executable_mode() {
        let fixture = fixture("copy", b"kernel-bytes");
        let target = fixture.data.join("bin").join("xun");

        let installed = install_if_needed(&fixture.data, &fixture.exe, None, &not_found()).unwrap();
        assert_eq!(installed, Some(target.clone()));
        assert_eq!(fs::read(&target).unwrap(), b"kernel-bytes");
        assert_eq!(fs::read(&fixture.source).unwrap(), b"kernel-bytes");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&target).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
        assert_eq!(temp_files(&fixture.data.join("bin")), 0);

        fs::write(&target, b"changed").unwrap();
        assert_eq!(fs::read(&fixture.source).unwrap(), b"kernel-bytes");
    }

    #[test]
    fn existing_target_and_rollback_materials_are_never_overwritten() {
        let fixture = fixture("existing", b"bundled");
        let bin = fixture.data.join("bin");
        write_file(&bin.join("xun"), b"existing");
        write_file(&bin.join("xun.bak"), b"backup");
        write_file(&bin.join("xun.new"), b"stage");
        write_file(&bin.join("xun.rollback-swap"), b"swap");
        write_file(&bin.join("user-note.txt"), b"user");

        let error = install_if_needed(&fixture.data, &fixture.exe, None, &not_found()).unwrap_err();
        assert!(
            matches!(&error, InstallError::Io { source, .. } if source.kind() == io::ErrorKind::AlreadyExists),
            "{error}"
        );
        assert_eq!(fs::read(bin.join("xun")).unwrap(), b"existing");
        assert_eq!(fs::read(bin.join("xun.bak")).unwrap(), b"backup");
        assert_eq!(fs::read(bin.join("xun.new")).unwrap(), b"stage");
        assert_eq!(fs::read(bin.join("xun.rollback-swap")).unwrap(), b"swap");
        assert_eq!(fs::read(bin.join("user-note.txt")).unwrap(), b"user");
        assert_eq!(temp_files(&bin), 0);
        assert_eq!(fs::read(&fixture.source).unwrap(), b"bundled");
    }

    #[cfg(unix)]
    #[test]
    fn broken_target_symlink_is_not_replaced() {
        use std::os::unix::fs::symlink;

        let fixture = fixture("broken-link", b"bundled");
        let bin = fixture.data.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let target = bin.join("xun");
        symlink("missing-kernel", &target).unwrap();

        let error = install_if_needed(&fixture.data, &fixture.exe, None, &not_found()).unwrap_err();
        assert!(
            matches!(&error, InstallError::Io { source, .. } if source.kind() == io::ErrorKind::AlreadyExists),
            "{error}"
        );
        assert_eq!(
            fs::read_link(&target).unwrap(),
            PathBuf::from("missing-kernel")
        );
        assert_eq!(temp_files(&bin), 0);
    }

    #[test]
    fn zero_byte_helper_is_rejected() {
        let fixture = fixture("zero", b"");
        let error = install_if_needed(&fixture.data, &fixture.exe, None, &not_found()).unwrap_err();
        assert!(
            matches!(&error, InstallError::Io { source, .. } if source.kind() == io::ErrorKind::InvalidData),
            "{error}"
        );
        assert!(!fixture.data.join("bin").join("xun").exists());
    }

    #[test]
    fn writes_into_the_app_bundle_are_rejected() {
        let fixture = fixture("inside-app", b"bundled");
        let data_inside = fixture.app.join("Data");

        let error = install_if_needed(&data_inside, &fixture.exe, None, &not_found()).unwrap_err();

        assert!(matches!(error, InstallError::ProtectedBundle), "{error}");
        assert!(!data_inside.exists());
        assert_eq!(fs::read(&fixture.source).unwrap(), b"bundled");
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_helpers_directory_is_rejected() {
        use std::os::unix::fs::symlink;

        let root = temp_dir("helpers-link");
        let app = root.join("Link.app");
        let exe = app.join("Contents").join("MacOS").join("XUNDesktop");
        write_file(&exe, b"app");
        let real_helpers = root.join("real-helpers");
        let helper = real_helpers.join("xun");
        write_file(&helper, b"kernel");
        make_executable(&helper);
        symlink(&real_helpers, app.join("Contents").join("Helpers")).unwrap();
        let data = root.join("data");
        fs::create_dir_all(&data).unwrap();

        let error = install_if_needed(&data, &exe, None, &not_found()).unwrap_err();
        assert!(matches!(error, InstallError::Io { .. }), "{error}");
        assert!(!data.join("bin").join("xun").exists());
    }

    #[cfg(unix)]
    #[test]
    fn non_executable_helper_is_skipped() {
        use std::os::unix::fs::PermissionsExt;

        let fixture = fixture("non-exec", b"bundled");
        fs::set_permissions(&fixture.source, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(
            install_if_needed(&fixture.data, &fixture.exe, None, &not_found())
                .unwrap()
                .is_none()
        );
        assert!(!fixture.data.join("bin").join("xun").exists());
    }

    #[test]
    fn missing_helper_is_skipped() {
        let fixture = fixture("missing-helper", b"bundled");
        fs::remove_file(&fixture.source).unwrap();
        assert!(
            install_if_needed(&fixture.data, &fixture.exe, None, &not_found())
                .unwrap()
                .is_none()
        );
        assert!(!fixture.data.join("bin").join("xun").exists());
    }
}

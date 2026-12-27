use std::fmt;
use std::path::{Path, PathBuf};

pub const KERNEL_ENV_VAR: &str = "XC_KERNEL_BIN";

pub(crate) const KERNEL_FILE_NAMES: [&str; 2] = ["xun", "xun.exe"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KernelLocateError {
    OverrideMissing { path: PathBuf },
    NotFound { searched: Vec<PathBuf> },
}

impl fmt::Display for KernelLocateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OverrideMissing { path } => write!(
                f,
                "{KERNEL_ENV_VAR} points to a missing file: {}",
                path.display()
            ),
            Self::NotFound { searched } => {
                writeln!(f, "xun kernel binary not found; searched:")?;
                for p in searched {
                    writeln!(f, "  - {}", p.display())?;
                }
                write!(
                    f,
                    "install it with `scripts/build-kernel.sh` or set {KERNEL_ENV_VAR}"
                )
            }
        }
    }
}

impl std::error::Error for KernelLocateError {}

fn first_existing(dir: &Path, names: &[&str]) -> Option<PathBuf> {
    names
        .iter()
        .map(|name| dir.join(name))
        .find(|p| p.is_file())
}

pub fn locate_from(
    env_value: Option<&str>,
    exe_dir: Option<&Path>,
    data_dir: Option<&Path>,
    cwd: &Path,
) -> Result<PathBuf, KernelLocateError> {
    let mut searched = Vec::new();

    if let Some(value) = env_value.map(str::trim).filter(|v| !v.is_empty()) {
        let path = PathBuf::from(value);
        return if path.is_file() {
            Ok(path)
        } else {
            Err(KernelLocateError::OverrideMissing { path })
        };
    }

    let candidate_dirs = [
        exe_dir.map(|dir| dir.join("bin")),
        data_dir.map(|dir| dir.join("bin")),
        Some(cwd.join("bin")),
    ];
    for dir in candidate_dirs.into_iter().flatten() {
        if let Some(path) = first_existing(&dir, &KERNEL_FILE_NAMES) {
            return Ok(path);
        }
        searched.extend(KERNEL_FILE_NAMES.iter().map(|name| dir.join(name)));
    }
    Err(KernelLocateError::NotFound { searched })
}

pub fn locate_kernel(data_dir: &Path) -> Result<PathBuf, KernelLocateError> {
    let env_value = std::env::var_os(KERNEL_ENV_VAR).map(|v| v.to_string_lossy().into_owned());
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    locate_from(
        env_value.as_deref(),
        exe_dir.as_deref(),
        Some(data_dir),
        &cwd,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "xrz-core-locator-{}-{}-{}",
            std::process::id(),
            tag,
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(path: &Path) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, b"").unwrap();
    }

    #[test]
    fn override_env_takes_priority() {
        let dir = temp_dir("override-hit");
        let bin = dir.join("custom-kernel");
        touch(&bin);
        let cwd = temp_dir("override-cwd");

        let found = locate_from(Some(bin.to_str().unwrap()), None, None, &cwd).unwrap();
        assert_eq!(found, bin);
    }

    #[test]
    fn missing_override_fails_loudly_without_fallback() {
        let exe_dir = temp_dir("missing-override-exe");
        touch(&exe_dir.join("bin").join("xun"));
        let data_dir = temp_dir("missing-override-data");
        touch(&data_dir.join("bin").join("xun"));
        let cwd = temp_dir("missing-override-cwd");
        touch(&cwd.join("bin").join("xun"));

        let err = locate_from(
            Some("/nonexistent/xun"),
            Some(&exe_dir),
            Some(&data_dir),
            &cwd,
        )
        .unwrap_err();
        assert_eq!(
            err,
            KernelLocateError::OverrideMissing {
                path: PathBuf::from("/nonexistent/xun")
            }
        );
    }

    #[test]
    fn blank_override_is_ignored() {
        let cwd = temp_dir("blank-override");
        touch(&cwd.join("bin").join("xun"));
        locate_from(Some("   "), None, None, &cwd).unwrap();
    }

    #[test]
    fn exe_sibling_rule() {
        let exe_dir = temp_dir("exe-sibling");
        touch(&exe_dir.join("bin").join("xun"));
        let cwd = temp_dir("exe-sibling-cwd");

        let found = locate_from(None, Some(&exe_dir), None, &cwd).unwrap();
        assert_eq!(found, exe_dir.join("bin").join("xun"));
    }

    #[test]
    fn exe_dir_beats_data_dir_and_cwd() {
        let exe_dir = temp_dir("exe-dir-wins");
        touch(&exe_dir.join("bin").join("xun"));
        let data_dir = temp_dir("exe-dir-wins-data");
        touch(&data_dir.join("bin").join("xun"));
        let cwd = temp_dir("exe-dir-wins-cwd");
        touch(&cwd.join("bin").join("xun"));

        let found = locate_from(None, Some(&exe_dir), Some(&data_dir), &cwd).unwrap();
        assert!(found.starts_with(&exe_dir));
    }

    #[test]
    fn data_dir_fallback_rule() {
        let exe_dir = temp_dir("data-fallback-exe");
        let data_dir = temp_dir("data-fallback");
        touch(&data_dir.join("bin").join("xun"));
        let cwd = temp_dir("data-fallback-cwd");
        touch(&cwd.join("bin").join("xun"));

        let found = locate_from(None, Some(&exe_dir), Some(&data_dir), &cwd).unwrap();
        assert_eq!(found, data_dir.join("bin").join("xun"));
    }

    #[test]
    fn data_dir_beats_cwd() {
        let data_dir = temp_dir("data-beats-cwd");
        touch(&data_dir.join("bin").join("xun"));
        let cwd = temp_dir("data-beats-cwd-cwd");
        touch(&cwd.join("bin").join("xun"));

        let found = locate_from(None, None, Some(&data_dir), &cwd).unwrap();
        assert!(found.starts_with(&data_dir));
    }

    #[test]
    fn cwd_fallback_rule() {
        let exe_dir = temp_dir("cwd-fallback-exe");
        let data_dir = temp_dir("cwd-fallback-data");
        let cwd = temp_dir("cwd-fallback");
        touch(&cwd.join("bin").join("xun"));

        let found = locate_from(None, Some(&exe_dir), Some(&data_dir), &cwd).unwrap();
        assert_eq!(found, cwd.join("bin").join("xun"));
    }

    #[test]
    fn windows_style_name_matches_on_any_platform() {
        let cwd = temp_dir("exe-suffix");
        touch(&cwd.join("bin").join("xun.exe"));

        let found = locate_from(None, None, None, &cwd).unwrap();
        assert_eq!(found, cwd.join("bin").join("xun.exe"));
    }

    #[test]
    fn directory_is_not_matched() {
        let cwd = temp_dir("dir-not-file");
        std::fs::create_dir_all(cwd.join("bin").join("xun")).unwrap();

        let err = locate_from(None, None, None, &cwd).unwrap_err();
        assert!(matches!(err, KernelLocateError::NotFound { .. }));
    }

    #[test]
    fn not_found_error_lists_searched_paths() {
        let exe_dir = temp_dir("not-found-exe");
        let data_dir = temp_dir("not-found-data");
        let cwd = temp_dir("not-found-cwd");

        let err = locate_from(None, Some(&exe_dir), Some(&data_dir), &cwd).unwrap_err();
        let KernelLocateError::NotFound { searched } = err else {
            panic!("expected NotFound");
        };
        assert_eq!(searched.len(), 6);
        assert!(searched.contains(&data_dir.join("bin").join("xun")));
        let rendered = KernelLocateError::NotFound { searched }.to_string();
        assert!(rendered.contains("scripts/build-kernel.sh"));
        assert!(rendered.contains(KERNEL_ENV_VAR));
    }
}

use xrz_core::{KERNEL_ENV_VAR, KernelLocateError};

pub fn describe(error: &KernelLocateError) -> String {
    match error {
        KernelLocateError::OverrideMissing { .. } => format!(
            "环境变量 {KERNEL_ENV_VAR} 指向的文件不存在。请改为 XUN 文件路径，或移除该变量后重试。"
        ),
        KernelLocateError::NotFound { .. } => {
            "未找到 XUN 内核。请在「设置 → 内核」下载，或从本地文件安装。".to_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn override_missing_names_variable_without_absolute_paths() {
        let text = describe(&KernelLocateError::OverrideMissing {
            path: PathBuf::from("/tmp/old-kernel"),
        });
        assert!(text.contains(KERNEL_ENV_VAR), "{text}");
        assert!(
            !text.contains("/tmp/old-kernel"),
            "错误文案不带绝对路径：{text}"
        );
    }

    #[test]
    fn not_found_keeps_next_step_without_searched_paths() {
        let text = describe(&KernelLocateError::NotFound {
            searched: vec![PathBuf::from("/a/bin/xun"), PathBuf::from("/b/bin/xun.exe")],
        });
        assert!(
            text.contains("设置 → 内核") && text.contains("安装"),
            "{text}"
        );
        assert!(!text.contains("/a/bin/xun"), "错误文案不带绝对路径：{text}");
        assert!(
            !text.contains("/b/bin/xun.exe"),
            "错误文案不带绝对路径：{text}"
        );
    }
}

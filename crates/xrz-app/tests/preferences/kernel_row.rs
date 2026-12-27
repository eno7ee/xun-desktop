use crate::common;

use crate::common::EnvGuard;
use std::path::Path;
use std::time::Duration;

use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;

#[cfg(target_os = "linux")]
#[test]
fn read_only_kernel_shows_package_guidance_and_disables_replacement() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    let guard = EnvGuard::acquire();
    let dir = common::temp_data_dir("readonly-kernel");
    guard.set_data_dir(&dir);
    let bin = dir.join("readonly");
    fs::create_dir_all(&bin).unwrap();
    let target = bin.join("xun");
    fs::write(&target, b"#!/bin/sh\necho 'xun 1.2.3'\n").unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o555)).unwrap();
    guard.set_kernel(&target);
    let mut app = Headless::start(EngineConfig::new(Root::of::<
        xrz_app::settings_window::SectionKernelHost,
    >()))
    .unwrap();
    app.wait_for_within("text:/随 XUN Desktop 安装包更新/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:1.2.3", Duration::from_secs(10))
        .unwrap();
    assert!(!app.screen().enabled("role:button[从文件安装…]").unwrap());
    assert!(!app.screen().enabled("role:button[检查更新]").unwrap());
    assert!(!dir.join("update").exists());
    drop(app);
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    fs::remove_dir_all(dir).unwrap();
}

fn expected_version(kernel: &Path) -> xrz_core::update::Version {
    let output = std::process::Command::new(kernel)
        .arg("--version")
        .output()
        .expect("运行内核 --version");
    assert!(output.status.success(), "内核 --version 应成功退出");
    xrz_core::update::Version::from_cli_output(&String::from_utf8_lossy(&output.stdout))
        .expect("内核 --version 输出应可解析")
}

#[test]
fn kernel_meta_shows_installed_version() {
    let guard = EnvGuard::acquire();
    let Some(kernel) = common::kernel_bin() else {
        eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN），跳过内核 meta 测试");
        return;
    };
    guard.set_kernel(&kernel);
    let dir = common::temp_data_dir("kernel-row");
    guard.set_data_dir(&dir);

    let version = expected_version(&kernel);
    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    app.press("更多操作").unwrap();
    app.settle();
    app.press("高级视图").unwrap();
    app.wait_for_within(&format!("text:XUN v{version}"), Duration::from_secs(10))
        .unwrap();
    common::wait_for_saved_view(&mut app, &dir, xrz_model::ConsoleView::Advanced);

    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

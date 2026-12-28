#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(all(target_os = "linux", feature = "platform-linux"))]
use nsh_platform_linux as platform;
#[cfg(target_os = "macos")]
use nsh_platform_macos as platform;
#[cfg(target_os = "windows")]
use nsh_platform_windows as platform;

#[cfg(any(
    all(target_os = "linux", feature = "platform-linux"),
    target_os = "macos",
    target_os = "windows"
))]
fn main() -> impl std::process::Termination {
    env_logger::init();
    let manifest: serde_json::Value =
        serde_json::from_str(include_str!("../../../nsh.json")).expect("应用清单");
    let window = nsh_core::desktop::MainWindowOptions::from_json(&manifest["window"])
        .expect("主窗口启动配置");
    let root = platform::Root::of::<xrz_app::App>().main_window(window);
    platform::run_app(
        platform::AppSource::Rust(root),
        platform::AppOptions {
            title: "XUN Desktop".to_owned(),
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            app_id: "io.github.eno7ee.xun-desktop".to_owned(),
            size: xrz_app::DESKTOP_WINDOW_SIZE,
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            schemes: vec!["xun-desktop".to_owned()],
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            single_instance: true,
            login_item: true,
            ..Default::default()
        },
    )
}

#[cfg(not(any(
    all(target_os = "linux", feature = "platform-linux"),
    target_os = "macos",
    target_os = "windows"
)))]
compile_error!(
    "no platform backend for this target: on Linux hosts build with --features platform-linux (GTK); macOS/Windows build with default features"
);

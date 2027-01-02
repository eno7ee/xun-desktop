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
    let app_id = manifest["id"].as_str().expect("应用标识").to_owned();
    #[cfg(any(feature = "embedded-ui", target_os = "linux", target_os = "windows"))]
    let schemes: Vec<String> =
        serde_json::from_value(manifest["schemes"].clone()).expect("应用协议");
    #[cfg(feature = "embedded-ui")]
    let source = {
        platform::set_ui_sets(vec![
            nsh_base::registry_of([nsh_base::parts::core as nsh_base::parts::Part]),
            xrz_app::__nsh_native_module(),
            nsh_ui::__nsh_native_module(),
        ]);
        let bundle = platform::Bundle::source(include_str!(env!("XRZ_UI_SOURCE")).to_owned())
            .with_capabilities_json(Some(include_str!(env!("XRZ_UI_POLICY"))))
            .expect("应用能力清单")
            .with_app_id(Some(&app_id))
            .with_main_window(Some(&manifest["window"].to_string()))
            .with_url_schemes(schemes.iter().cloned());
        platform::AppSource::Bundle(bundle)
    };
    #[cfg(not(feature = "embedded-ui"))]
    let source = {
        let window = nsh_core::desktop::MainWindowOptions::from_json(&manifest["window"])
            .expect("主窗口启动配置");
        platform::AppSource::Rust(platform::Root::of::<xrz_app::App>().main_window(window))
    };
    platform::run_app(
        source,
        platform::AppOptions {
            title: manifest["name"].as_str().expect("应用名称").to_owned(),
            app_id,
            limits: platform::Limits::standalone(),
            #[cfg(target_os = "windows")]
            icon: std::env::current_exe().ok().and_then(|exe| {
                let icon = exe.parent()?.join("nsh/icon.ico");
                icon.is_file().then_some(icon)
            }),
            size: xrz_app::DESKTOP_WINDOW_SIZE,
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            schemes,
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            single_instance: manifest["singleInstance"].as_bool().expect("单实例配置"),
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

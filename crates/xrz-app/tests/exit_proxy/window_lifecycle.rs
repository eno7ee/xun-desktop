use crate::common;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use nsh_core::platform::Os;
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;

const SWITCH: &str = "label:关闭主窗口：隐藏到托盘";
const EXIT_UI: &str = "text:/正在退出|退出未完成|清理完成，正在退出/";

fn start_with_os(os: Os) -> Headless {
    let mut config = EngineConfig::new(Root::of::<xrz_app::App>());
    config.environment.os = os;
    let mut app = Headless::start(config).expect("headless 启动");
    app.wait_for_within("id:console-menu", Duration::from_secs(10))
        .expect("主窗就绪");
    app
}

fn open_settings(app: &mut Headless) {
    app.wait_for_within("id:console-menu", Duration::from_secs(10))
        .expect("主窗就绪");
    app.press("id:console-menu").expect("打开菜单");
    app.wait_for_within("role:menuitem[设置…]", Duration::from_secs(10))
        .expect("设置菜单项");
    app.press("role:menuitem[设置…]").expect("打开设置");
    app.wait_for_gone("role:menuitem[设置…]", Duration::from_secs(10))
        .expect("菜单收起");
    app.wait_for_within("id:settings-nav-item-general", Duration::from_secs(10))
        .expect("设置窗口");
}

fn start_with_settings(
    tag: &str,
    os: Os,
    hide_available: bool,
) -> (common::DataDirGuard, Headless) {
    let guard = common::DataDirGuard::acquire(tag);
    let mut app = start_with_os(os);
    open_settings(&mut app);
    app.wait_for_within(SWITCH, Duration::from_secs(10))
        .expect("隐藏开关");
    common::wait_enabled(
        &mut app,
        SWITCH,
        hide_available,
        "关闭隐藏开关的平台状态不符",
    );
    (guard, app)
}

fn open_network_settings(app: &mut Headless) {
    app.press("id:settings-nav-item-network")
        .expect("切到网络设置");
    app.wait_for_within("id:sysproxy-bypass", Duration::from_secs(10))
        .expect("绕过列表");
}

fn write_bypass_draft(app: &mut Headless, value: &str) {
    open_network_settings(app);
    app.clear("id:sysproxy-bypass").expect("清空绕过列表");
    app.type_text("id:sysproxy-bypass", value)
        .expect("输入绕过草稿");
    let _ = app.settle();
    assert_eq!(
        app.screen().input_text("id:sysproxy-bypass").unwrap(),
        Some(value)
    );
}

fn assert_bypass_draft(app: &mut Headless, value: &str, msg: &str) {
    open_settings(app);
    open_network_settings(app);
    assert_eq!(
        app.screen().input_text("id:sysproxy-bypass").unwrap(),
        Some(value),
        "{msg}"
    );
}

fn main_state(app: &mut Headless) -> nsh_core::desktop::WindowState {
    app.window_state("main")
        .expect("读取主窗状态")
        .expect("主窗应打开")
}

fn wait_settings_gone(app: &mut Headless) {
    app.wait_for_gone("id:settings-nav-item-general", Duration::from_secs(5))
        .expect("设置窗口已关闭");
}

fn close_settings(app: &mut Headless) {
    app.press_window_close("settings").expect("关闭设置窗口");
    wait_settings_gone(app);
}

#[test]
fn close_hides_main_window_after_tray_binding_and_preserves_draft() {
    let (_guard, mut app) = start_with_settings("window-lifecycle-hide", Os::Windows, true);
    write_bypass_draft(&mut app, "localhost;10.*");
    app.press_window_close("main").expect("关闭主窗");
    let state = main_state(&mut app);
    assert!(!state.visible, "关闭主窗应隐藏");
    assert!(!state.minimized, "隐藏不得最小化");
    assert!(!app.quit(), "隐藏不得触发退出");
    assert!(
        !app.screen().matches(EXIT_UI).unwrap(),
        "隐藏不得打开退出流程"
    );
    wait_settings_gone(&mut app);
    app.reopen().expect("重新打开应用");
    let _ = app.wait(Duration::from_millis(50));
    assert!(main_state(&mut app).visible, "重新打开应恢复主窗");
    assert_bypass_draft(&mut app, "localhost;10.*", "隐藏与关闭设置后草稿应保留");
}

#[test]
fn macos_close_hides_after_tray_binding_and_reopen_restores() {
    let (_guard, mut app) = start_with_settings("window-lifecycle-macos", Os::MacOs, true);
    close_settings(&mut app);
    app.press_window_close("main").expect("关闭主窗");
    let state = main_state(&mut app);
    assert!(!state.visible && !state.minimized, "macOS 应隐藏主窗");
    assert!(!app.quit(), "macOS 隐藏不得退出");
    app.reopen().expect("重新打开应用");
    let _ = app.wait(Duration::from_millis(50));
    assert!(main_state(&mut app).visible, "macOS 重新打开应恢复主窗");
}

#[test]
fn settings_close_only_closes_itself_and_keeps_draft() {
    let (_guard, mut app) =
        start_with_settings("window-lifecycle-settings-close", Os::Windows, true);
    write_bypass_draft(&mut app, "localhost;10.*");
    close_settings(&mut app);
    let state = main_state(&mut app);
    assert!(state.visible, "关闭设置不得隐藏主窗");
    assert!(!app.quit(), "关闭设置不得退出");
    assert!(!app.screen().matches(EXIT_UI).unwrap());
    assert_bypass_draft(&mut app, "localhost;10.*", "关闭设置窗口应保留草稿");
}

#[test]
fn close_exits_when_hide_preference_is_off() {
    let (_guard, mut app) = start_with_settings("window-lifecycle-pref-off", Os::Windows, true);
    let dir = PathBuf::from(std::env::var_os("XUN_DESKTOP_DATA_DIR").expect("数据目录已隔离"));
    let store = xrz_model::Store::new(&dir);
    app.press("label:关闭主窗口：退出应用")
        .expect("关闭隐藏偏好");
    assert_eq!(
        app.screen()
            .accessibility_state("label:关闭主窗口：退出应用")
            .unwrap()
            .checked,
        Some(nsh_core::Checked::True)
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while store.load_settings().close_to_tray {
        assert!(Instant::now() < deadline, "关闭行为未保存");
        app.wait(Duration::from_millis(20)).unwrap();
    }
    let saved = store.load_settings();
    assert!(!saved.close_to_tray && !saved.start_minimized);
    assert_eq!(
        app.screen()
            .accessibility_state(SWITCH)
            .expect("读取开关状态")
            .checked,
        Some(nsh_core::Checked::False)
    );
    close_settings(&mut app);
    app.press_window_close("main").expect("关闭主窗");
    app.wait_for_within(EXIT_UI, Duration::from_secs(10))
        .expect("关闭偏好关闭时应进入退出流程");
    assert!(main_state(&mut app).visible, "退出流程不得隐藏主窗");
}

#[test]
fn platform_quit_request_restores_hidden_main_window_and_exits() {
    let (_guard, mut app) = start_with_settings("window-lifecycle-quit", Os::Windows, true);
    close_settings(&mut app);
    app.press_window_close("main").expect("隐藏主窗");
    assert!(!main_state(&mut app).visible, "主窗应先隐藏");
    assert!(!app.quit());
    app.quit_request().expect("平台退出请求");
    app.wait_for_within(EXIT_UI, Duration::from_secs(10))
        .expect("平台退出应进入清理流程");
    assert!(main_state(&mut app).visible, "平台退出应恢复并前置主窗");
}

#[test]
fn repeated_close_during_discard_confirmation_does_not_hide() {
    let (_guard, mut app) = start_with_settings("window-lifecycle-discard", Os::Windows, true);
    write_bypass_draft(&mut app, "localhost;10.*");
    app.answer_dialogs_myself();
    app.quit_request().expect("平台退出请求");
    assert!(app.pending_dialog().is_some(), "应等待放弃草稿确认");
    app.press_window_close("main").expect("重复关闭主窗");
    let state = main_state(&mut app);
    assert!(state.visible, "草稿确认中重复关闭不得隐藏主窗");
    assert!(!state.minimized);
    assert!(app.pending_dialog().is_some(), "确认框应继续保留");
    app.answer_dialog(nsh_testing::DialogAnswer::Press("返回编辑".into()))
        .expect("取消退出");
    assert!(app.pending_dialog().is_none());
    assert!(main_state(&mut app).visible);
    assert!(!app.quit());
    app.press_window_close("main").expect("取消后关闭主窗");
    let state = main_state(&mut app);
    assert!(!state.visible && !state.minimized, "取消退出后关闭应隐藏");
    assert!(!app.quit());
}

#[test]
fn linux_close_exits_even_with_tray_support() {
    let (_guard, mut app) = start_with_settings("window-lifecycle-linux", Os::Linux, false);
    app.wait_for_within("text:/关闭主窗口将退出/", Duration::from_secs(10))
        .expect("应说明关闭将退出");
    close_settings(&mut app);
    app.press_window_close("main").expect("关闭主窗");
    app.wait_for_within(EXIT_UI, Duration::from_secs(10))
        .expect("Linux 关闭主窗应进入退出流程");
    assert!(main_state(&mut app).visible, "进入退出流程不得隐藏主窗");
}

#[test]
fn windows_more_menu_exit_quits_instead_of_hiding() {
    let (_guard, mut app) = start_with_settings("window-lifecycle-menu-exit", Os::Windows, true);
    close_settings(&mut app);
    app.press("id:console-menu").expect("打开更多操作");
    app.wait_for_within("role:menuitem[退出应用]", Duration::from_secs(10))
        .expect("更多操作末尾应提供退出应用");
    let left = |id| app.screen().layout(id).unwrap().unwrap().bounds.left().0;
    assert!((left("text:退出应用") - left("text:设置…")).abs() <= 1.);
    app.press("role:menuitem[退出应用]").expect("点击退出应用");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !app.quit() {
        assert!(
            Instant::now() < deadline,
            "启用关闭隐藏时退出应用入口仍应退出"
        );
        app.wait(Duration::from_millis(50)).expect("推进退出流程");
    }
    assert!(main_state(&mut app).visible, "退出入口不得隐藏主窗");
}

#[test]
fn bypass_editor_accepts_multiline_batch_and_default_keeps_ipv6_loopback() {
    let (_guard, mut app) =
        start_with_settings("window-lifecycle-bypass-multiline", Os::Linux, false);
    open_network_settings(&mut app);
    let default = xrz_model::default_bypass();
    assert!(
        default
            .iter()
            .any(|entry| entry == "::1" || entry == "[::1]"),
        "默认绕过应包含 IPv6 回环：{default:?}"
    );
    assert_eq!(
        app.screen()
            .input_text("id:sysproxy-bypass")
            .expect("查绕过列表输入框")
            .map(str::to_owned),
        Some(default.join(";"))
    );

    app.clear("id:sysproxy-bypass").unwrap();
    app.type_text("id:sysproxy-bypass", "localhost\n10.*\n::1\nlocalhost")
        .unwrap();
    let _ = app.settle();
    assert_eq!(
        app.screen()
            .input_text("id:sysproxy-bypass")
            .expect("查绕过列表输入框")
            .map(str::to_owned),
        Some("localhost\n10.*\n::1\nlocalhost".to_owned())
    );

    app.press("应用绕过列表").unwrap();
    let dir = PathBuf::from(std::env::var_os("XUN_DESKTOP_DATA_DIR").expect("数据目录已隔离"));
    let store = xrz_model::Store::new(&dir);
    let expected = vec!["localhost".to_owned(), "10.*".to_owned(), "::1".to_owned()];
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let bypass = store.load_settings().sysproxy.bypass;
        if bypass == expected {
            break;
        }
        assert!(Instant::now() < deadline, "多行绕过未保存：{bypass:?}");
        app.wait(Duration::from_millis(50)).unwrap();
    }
    let _ = app.settle();
    assert_eq!(
        app.screen()
            .input_text("id:sysproxy-bypass")
            .expect("查绕过列表输入框")
            .map(str::to_owned),
        Some(expected.join(";"))
    );
}

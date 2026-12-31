mod common;

use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

#[test]
fn workspace_start_resize_and_close_keep_live_prop_owners() {
    let disposed = Arc::new(AtomicBool::new(false));
    let caught = disposed.clone();
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if info
            .payload_as_str()
            .is_some_and(|text| text.contains("owner was disposed"))
        {
            caught.store(true, Ordering::SeqCst);
        }
        previous(info);
    }));
    let (dir, _) = common::preset_data_dir("workspace-owner", &["测试节点"]);
    let _backend = common::stub_refused_probe();
    let mut config = EngineConfig::new(Root::of::<xrz_app::App>());
    config.environment.os = nsh_core::platform::Os::Windows;
    config.environment.network.kind = nsh_core::platform::NetworkKind::Wifi;
    let mut app = Headless::start(config).unwrap();
    let timeout = Duration::from_secs(10);
    app.wait_for_within("已停止", timeout).unwrap();
    assert_eq!(app.screen().count("id:probe-multi").unwrap(), 0);
    app.press("运行检测").unwrap();
    app.wait_for_within("text:TCP 端口被拒绝", timeout).unwrap();
    app.set_environment("断开网络", |env| {
        env.network.kind = nsh_core::platform::NetworkKind::None
    })
    .unwrap();
    app.wait_for_gone("id:console-probe-receipt", timeout)
        .unwrap();
    app.press("更多操作").unwrap();
    app.press("高级视图").unwrap();
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(1120.0),
        nsh_core::Points(760.0),
    ))
    .unwrap();
    app.wait_for_within("id:console-panel", timeout).unwrap();
    if xrz_sysproxy::platform_capability() != xrz_sysproxy::ProxyCapability::Available {
        assert_eq!(app.screen().count("role:switch[系统代理]").unwrap(), 0);
        let port = xrz_model::Store::new(&dir).load_settings().socks_port;
        let address = format!("127.0.0.1:{port}");
        app.press("id:local-port-options").unwrap();
        app.wait_for(&format!("text:{address}")).unwrap();
        app.press(&format!("role:button[复制 SOCKS5 地址 {address}，未监听]"))
            .unwrap();
        assert_eq!(app.screen().clipboard(), Some(address.as_str()));
        app.press("id:open-local-ports").unwrap();
        app.wait_for_within("id:socks-port", timeout).unwrap();
    }
    common::wait_for_saved_view(&mut app, &dir, xrz_model::ConsoleView::Advanced);
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
    assert!(
        !disposed.load(Ordering::SeqCst),
        "NSH 捕获了已释放的属性访问"
    );
}

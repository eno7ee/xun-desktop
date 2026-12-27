#![cfg(windows)]

use std::sync::Mutex;

use xrz_sysproxy::{ProxyConfig, ProxySnapshot, SysProxy, platform_backend};

static REG_LOCK: Mutex<()> = Mutex::new(());

fn locked() -> std::sync::MutexGuard<'static, ()> {
    REG_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[test]
fn apply_and_restore_round_trip_on_hkcu() {
    let _guard = locked();
    let backend = platform_backend();
    if !backend
        .conflicts()
        .expect("读取 PAC/自动发现状态")
        .is_empty()
    {
        eprintln!("SKIP: 当前用户启用了 PAC 或自动发现，跳过会写入真实注册表的往返测试");
        return;
    }

    let before = backend.snapshot().expect("读取应用前快照");
    let cfg = ProxyConfig::single("127.0.0.1:18443");
    backend.apply(&cfg).expect("应用代理配置");

    let applied = backend.snapshot();
    backend.restore(&before).expect("还原快照");
    let applied = applied.expect("读取应用后快照");
    let ProxySnapshot::Windows {
        enabled,
        server_raw,
        bypass_raw,
    } = &applied
    else {
        panic!("Windows 后端的快照必须是 Windows 变体");
    };
    assert!(*enabled, "apply 后系统代理应已启用");
    assert_eq!(server_raw.as_deref(), Some("http=127.0.0.1:18443"));
    assert_eq!(
        bypass_raw.as_deref(),
        Some("localhost;127.*;<local>;[::1]"),
        "apply 应写入绕过列表"
    );

    let after = backend.snapshot().expect("读取还原后快照");
    assert_eq!(after, before, "restore 后应回到应用前状态");
}

#[test]
fn clear_disables_without_touching_server_value() {
    let _guard = locked();
    let backend = platform_backend();
    if !backend
        .conflicts()
        .expect("读取 PAC/自动发现状态")
        .is_empty()
    {
        eprintln!("SKIP: 当前用户启用了 PAC 或自动发现，跳过会写入真实注册表的往返测试");
        return;
    }

    let before = backend.snapshot().expect("读取应用前快照");
    backend
        .apply(&ProxyConfig::single("127.0.0.1:18444"))
        .expect("应用代理配置");
    let cleared = backend.clear();
    let after = backend.snapshot();
    backend.restore(&before).expect("还原快照");
    cleared.expect("关闭系统代理");
    let after = after.expect("读取关闭后快照");
    let ProxySnapshot::Windows {
        enabled,
        server_raw,
        ..
    } = &after
    else {
        panic!("Windows 后端的快照必须是 Windows 变体");
    };
    assert!(!*enabled, "clear 后开关应为关");
    assert_eq!(
        server_raw.as_deref(),
        Some("http=127.0.0.1:18444"),
        "clear 只关开关，不动服务器值"
    );

    assert_eq!(backend.snapshot().expect("读取还原后快照"), before);
}

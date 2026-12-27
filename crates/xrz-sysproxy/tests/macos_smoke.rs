#![cfg(target_os = "macos")]

use xrz_sysproxy::{ProxySnapshot, SysProxy, platform_backend};

#[test]
fn snapshot_reads_real_services_without_error() {
    let backend = platform_backend();
    let snapshot = backend.snapshot().expect("读取系统代理快照（只读）");
    let ProxySnapshot::MacOs { state_raw, .. } = &snapshot else {
        panic!("macOS 后端的快照必须是 MacOs 变体");
    };
    assert!(!state_raw.is_empty());
}

#[test]
fn snapshot_round_trips_through_restore_off_current_state() {
    let backend = platform_backend();
    let snapshot = backend.snapshot().expect("读取系统代理快照");
    let ProxySnapshot::MacOs { state_raw, .. } = &snapshot else {
        panic!("macOS 后端的快照必须是 MacOs 变体");
    };
    let raw = state_raw.as_str();
    let rows = xrz_sysproxy::test_support::deserialize_state(raw);
    let again = xrz_sysproxy::test_support::serialize_state(&rows);
    assert_eq!(again, raw, "序列化协议应往返恒等");
}

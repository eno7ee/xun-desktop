use crate::common;

use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(20);

struct TestEnv {
    dir: PathBuf,
    kernel: PathBuf,
    _env: common::EnvGuard,
}

impl Drop for TestEnv {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn quote(path: &Path) -> String {
    format!("'{}'", path.to_str().unwrap().replace('\'', "'\\''"))
}

fn setup(tag: &str) -> (TestEnv, u16) {
    let env = common::EnvGuard::acquire();
    let kernel = common::kernel_bin()
        .expect("需要 bin/xun 或 XC_KERNEL_BIN 指向真实内核")
        .canonicalize()
        .unwrap();
    let (dir, port) = common::preset_data_dir(tag, &["原节点", "新节点"]);
    let store = xrz_model::Store::new(&dir);
    let mut nodes = store.load_nodes();
    nodes[1].port = 2;
    store.save_nodes(&nodes).unwrap();
    let wrapper = dir.join("kernel-wrapper");
    let script = format!(
        "#!/bin/sh\ndir={}\nfor arg in \"$@\"; do\n  if [ \"$arg\" = validate ] && [ -f \"$dir/fail-validate\" ]; then\n    rm \"$dir/fail-validate\"\n    touch \"$dir/validate-rejected\"\n    echo injected-validation-failure >&2\n    exit 1\n  fi\n  if [ \"$arg\" = run ]; then\n    if [ -f \"$dir/fail-run\" ]; then\n      rm \"$dir/fail-run\"\n      touch \"$dir/run-rejected\"\n      echo injected-launch-failure >&2\n      exit 1\n    fi\n    echo $$ >> \"$dir/pids\"\n  fi\ndone\nexec {} \"$@\"\n",
        quote(&dir),
        quote(&kernel)
    );
    std::fs::write(&wrapper, script).unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o700)).unwrap();
    unsafe { std::env::set_var("XC_KERNEL_BIN", wrapper) };
    (
        TestEnv {
            dir,
            kernel,
            _env: env,
        },
        port,
    )
}

fn handshake(port: u16) -> bool {
    xrz_core::probe_socks5_inbound(&format!("127.0.0.1:{port}"), Duration::from_millis(100))
        .handshake_ok()
}

fn start() -> Headless {
    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    app.wait_for_within("已停止", TIMEOUT).unwrap();
    app.wait_for_within("role:switch[本地内核]", TIMEOUT)
        .unwrap();
    app.press("role:switch[本地内核]").unwrap();
    app.wait_for_within("运行中", TIMEOUT).unwrap();
    app
}

fn switch(app: &mut Headless) {
    app.press("id:console-node-switch").unwrap();
    app.wait_for_within("id:quick-switch", TIMEOUT).unwrap();
    app.wait_for_within("text:新节点", TIMEOUT).unwrap();
    app.press("text:新节点").unwrap();
}

fn stop(app: &mut Headless) {
    app.press("role:switch[本地内核]").unwrap();
    app.wait_for_within("已停止", TIMEOUT).unwrap();
}

#[test]
#[ignore = "需要真实 XUN 内核与 NSH headless"]
fn validation_failure_keeps_original_process() {
    let (env, port) = setup("switch-validate");
    let _probe = common::stub_refused_probe();
    let mut app = start();
    assert!(handshake(port));
    let pids = std::fs::read_to_string(env.dir.join("pids")).unwrap();
    let config = std::fs::read(env.dir.join("config.json")).unwrap();
    let selected = xrz_model::Store::new(&env.dir).load_settings().current_node;
    std::fs::write(env.dir.join("fail-validate"), "").unwrap();
    switch(&mut app);
    app.wait_for_within("切换未开始", TIMEOUT).unwrap();
    assert!(env.dir.join("validate-rejected").exists());
    assert_eq!(std::fs::read_to_string(env.dir.join("pids")).unwrap(), pids);
    let pid = pids.lines().next().unwrap();
    assert_eq!(
        std::fs::read_link(format!("/proc/{pid}/exe")).unwrap(),
        env.kernel
    );
    assert_eq!(std::fs::read(env.dir.join("config.json")).unwrap(), config);
    assert_eq!(
        xrz_model::Store::new(&env.dir).load_settings().current_node,
        selected
    );
    app.wait_for_within("运行中", TIMEOUT).unwrap();
    assert!(handshake(port));
    stop(&mut app);
}

#[test]
#[ignore = "需要真实 XUN 内核与 NSH headless"]
fn launch_failure_restores_original_snapshot() {
    let (env, port) = setup("switch-launch");
    let _probe = common::stub_refused_probe();
    let mut app = start();
    assert!(handshake(port));
    let original_pid = std::fs::read_to_string(env.dir.join("pids")).unwrap();
    let config = std::fs::read(env.dir.join("config.json")).unwrap();
    let selected = xrz_model::Store::new(&env.dir).load_settings().current_node;
    std::fs::write(env.dir.join("fail-run"), "").unwrap();
    switch(&mut app);
    app.wait_for_within("切换失败，原内核已恢复运行", TIMEOUT)
        .unwrap();
    assert!(env.dir.join("run-rejected").exists());
    let pids = std::fs::read_to_string(env.dir.join("pids")).unwrap();
    let pids: Vec<_> = pids.lines().collect();
    assert_eq!(pids.len(), 2);
    assert_ne!(pids[1], original_pid.trim());
    assert_eq!(std::fs::read(env.dir.join("config.json")).unwrap(), config);
    assert_eq!(
        xrz_model::Store::new(&env.dir).load_settings().current_node,
        selected
    );
    app.wait_for_within("运行中", TIMEOUT).unwrap();
    assert!(handshake(port));
    stop(&mut app);
}

#[test]
#[ignore = "需要真实 XUN 内核与 NSH headless"]
fn retry_choice_after_notification_expires_does_not_restart_kernel() {
    let (env, port) = setup("switch-retry-save");
    let _probe = common::stub_refused_probe();
    let store = xrz_model::Store::new(&env.dir);
    let nodes = store.load_nodes();
    let mut app = start();
    let settings = env.dir.join("settings.json");
    let original = env.dir.join("original.json");
    std::fs::rename(&settings, &original).unwrap();
    std::fs::create_dir(&settings).unwrap();
    switch(&mut app);
    let failure = "text:节点已切换，但未保存选择";
    app.wait_for_within(failure, TIMEOUT).unwrap();
    assert!(
        app.screen()
            .matches("id:notification-toast >> text:重试保存")
            .unwrap()
    );
    assert!(app.screen().matches("role:button[错误记录…]").unwrap());
    app.wait_for_gone(failure, TIMEOUT).unwrap();
    let pids = std::fs::read_to_string(env.dir.join("pids")).unwrap();
    assert_eq!(pids.lines().count(), 2);
    assert!(handshake(port));
    std::fs::remove_dir(&settings).unwrap();
    std::fs::rename(original, settings).unwrap();
    assert_eq!(
        store.load_settings().current_node.as_ref(),
        Some(&nodes[0].id)
    );
    app.press("id:node-retry-choice").unwrap();
    app.wait_for_gone("id:node-retry-choice", TIMEOUT).unwrap();
    assert_eq!(
        store.load_settings().current_node.as_ref(),
        Some(&nodes[1].id)
    );
    assert_eq!(std::fs::read_to_string(env.dir.join("pids")).unwrap(), pids);
    assert!(handshake(port));
    stop(&mut app);
}

#[test]
#[ignore = "需要真实 XUN 内核与 NSH headless"]
fn switching_node_preserves_fixed_outbound_sniffing_and_rules() {
    let (env, port) = setup("switch-fixed-sniff");
    let _probe = common::stub_refused_probe();
    let store = xrz_model::Store::new(&env.dir);
    let nodes = store.load_nodes();
    assert_eq!(nodes.len(), 2);
    let original = nodes[0].clone();
    let switched = nodes[1].clone();
    let mut settings = store.load_settings();
    assert_eq!(settings.current_node.as_deref(), Some(original.id.as_str()));
    settings.routing.sniffing = true;
    let rule_id = settings
        .routing
        .add_rule_with_conditions(
            xrz_model::RuleConditions {
                protocol: Some(xrz_model::RuleProtocol::Http),
                ..xrz_model::RuleConditions::default()
            },
            xrz_model::RuleAction::Proxy,
        )
        .expect("HTTP 协议规则");
    settings
        .routing
        .rules
        .iter_mut()
        .find(|rule| rule.id == rule_id)
        .expect("规则应存在")
        .fixed_node_id = Some(original.id.clone());
    store
        .save_settings(&settings)
        .expect("保存预设嗅探与固定规则");

    let mut app = start();
    assert!(handshake(port));
    let before_bytes = std::fs::read(env.dir.join("config.json")).expect("读取原配置");
    let before: serde_json::Value = serde_json::from_slice(&before_bytes).expect("解析原配置");
    assert_eq!(before["routing"]["rules"].as_array().map(Vec::len), Some(2));
    assert!(
        before["routing"]["rules"]
            .as_array()
            .expect("规则列表")
            .iter()
            .any(|rule| {
                rule["protocol"] == serde_json::json!(["http"])
                    && rule["outboundTag"] == serde_json::json!("fixed-1")
            })
    );
    for inbound in before["inbounds"].as_array().expect("入站") {
        assert_eq!(inbound["sniffing"]["enabled"], serde_json::json!(true));
        assert_eq!(inbound["sniffing"]["routeOnly"], serde_json::json!(true));
        assert_eq!(
            inbound["sniffing"]["destOverride"],
            serde_json::json!(["http", "tls"])
        );
    }
    let find_outbound = |config: &serde_json::Value, tag: &str| {
        config["outbounds"]
            .as_array()
            .expect("出站列表")
            .iter()
            .find(|outbound| outbound["tag"] == serde_json::json!(tag))
            .unwrap_or_else(|| panic!("缺少出站 {tag}"))
            .clone()
    };
    let fixed_before = find_outbound(&before, "fixed-1");
    let proxy_before = find_outbound(&before, "proxy");
    assert_eq!(
        fixed_before["settings"]["vnext"][0]["address"],
        serde_json::json!(original.address)
    );
    assert_eq!(
        fixed_before["settings"]["vnext"][0]["port"],
        serde_json::json!(original.port)
    );
    assert_eq!(
        proxy_before["settings"]["vnext"][0]["port"],
        serde_json::json!(original.port)
    );

    switch(&mut app);
    app.wait_for_within("text:已切换到 新节点", TIMEOUT)
        .expect("切换应成功");
    assert!(handshake(port));
    let after_bytes = std::fs::read(env.dir.join("config.json")).expect("读取切换后配置");
    let after: serde_json::Value = serde_json::from_slice(&after_bytes).expect("解析切换后配置");
    let fixed_after = find_outbound(&after, "fixed-1");
    let proxy_after = find_outbound(&after, "proxy");
    assert_eq!(fixed_after, fixed_before, "固定出站不得随当前节点切换");
    assert_eq!(
        fixed_after["settings"]["vnext"][0]["address"],
        serde_json::json!(original.address)
    );
    assert_eq!(
        fixed_after["settings"]["vnext"][0]["port"],
        serde_json::json!(original.port)
    );
    assert_ne!(proxy_after, proxy_before, "proxy 出站应跟随新节点变化");
    assert_eq!(
        proxy_after["settings"]["vnext"][0]["port"],
        serde_json::json!(switched.port)
    );
    assert_eq!(after["routing"]["rules"], before["routing"]["rules"]);
    assert_eq!(after["inbounds"], before["inbounds"]);
    assert_eq!(
        xrz_model::Store::new(&env.dir).load_settings().current_node,
        Some(switched.id.clone())
    );
    stop(&mut app);
}

#[test]
#[ignore = "Linux 遗留进程与 NSH headless"]
fn slow_reclaim_keeps_window_available_and_gates_start() {
    let (env, _) = setup("recover");
    let executable = env.dir.join("xun");
    std::os::unix::fs::symlink("/bin/sleep", &executable).unwrap();
    let mut child = std::process::Command::new("sh")
        .args(["-c", "trap '' TERM; exec \"$1\" 10", "sh"])
        .arg(executable)
        .spawn()
        .unwrap();
    let started = std::time::Instant::now();
    while std::fs::read_to_string(format!("/proc/{}/comm", child.id()))
        .unwrap_or_default()
        .trim()
        != "xun"
    {
        assert!(started.elapsed() < Duration::from_secs(2));
        std::thread::sleep(Duration::from_millis(5));
    }
    std::fs::write(
        env.dir.join(xrz_core::PIDFILE_NAME),
        xrz_core::orphan::pidfile_record(child.id()),
    )
    .unwrap();
    let start = std::time::Instant::now();
    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    app.wait_for_within("正在恢复上次会话…", TIMEOUT).unwrap();
    eprintln!("UX recovery_mount_us={}", start.elapsed().as_micros());
    assert!(child.try_wait().unwrap().is_none());
    assert!(
        app.press("role:switch[本地内核]")
            .unwrap_err()
            .contains("disabled")
    );
    let store = xrz_model::Store::new(&env.dir);
    let original = store.load_settings().current_node;
    app.press("id:console-node-switch").unwrap();
    app.wait_for_within("正在恢复上次会话，请稍后切换", TIMEOUT)
        .unwrap();
    assert!(!app.screen().matches("text:/Enter 切换/").unwrap());
    assert!(app.press("text:新节点").is_err());
    assert_eq!(store.load_settings().current_node, original);
    app.wait_for_within("已停止", TIMEOUT).unwrap();
    app.wait_for_within("text:/Enter 切换/", TIMEOUT).unwrap();
    app.press("text:新节点").unwrap();
    app.wait_for_gone("id:quick-switch", TIMEOUT).unwrap();
    assert_eq!(
        store.load_settings().current_node,
        Some(store.load_nodes()[1].id.clone())
    );
    assert!(child.try_wait().unwrap().is_some());
    assert!(!env.dir.join(xrz_core::PIDFILE_NAME).exists());
    assert!(!env.dir.join("pids").exists());
}

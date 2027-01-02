#![allow(dead_code)]

pub mod exit_fake;
pub mod fake_kernel;
pub mod host;

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use nsh_engine::{Clock, EngineConfig, Root};
use nsh_testing::Headless;
use xrz_model::{ConsoleView, Node, Settings, Store};
use xrz_share::parse;

pub const TEST_REALITY_PUBLIC_KEY: &str = "ADGUQsFFkQEMLnEeykWWFJ_Iwyk4zb3LSwCVrBIt1Hg";

#[track_caller]
pub fn assert_dialog_actions(app: &Headless, card: &str, labels: &[&str]) {
    let nodes = app.screen().layout_nodes();
    let visible = |selector: &str| {
        let id = app.screen().id(selector).unwrap();
        let node = nodes.iter().find(|n| n.id == id).unwrap();
        assert!(!node.hidden && node.bounds.size.height.0 > 0., "{selector}");
        let mut parent = node.parent;
        while let Some(p) = nodes.iter().find(|n| n.id == parent) {
            if p.clips || p.scroll.is_some() {
                assert!(
                    node.bounds.is_contained_within(&p.bounds),
                    "{selector}: {:?} 超出 {:?}",
                    node.bounds,
                    p.bounds
                );
            }
            parent = p.parent;
        }
        node.bounds
    };
    let frame = visible(card);
    let right = frame.right().0 - 21.;
    let bottom = frame.bottom().0 - 21.;
    let buttons = labels
        .iter()
        .map(|label| {
            let button = visible(&format!("{card} >> role:button[{label}]"));
            assert!(
                button.left().0 >= frame.left().0 + 20. && button.right().0 <= right + 1.,
                "{label} {button:?} {frame:?}"
            );
            button
        })
        .collect::<Vec<_>>();
    for pair in buttons.windows(2) {
        let [a, b] = pair else { unreachable!() };
        if (a.top().0 - b.top().0).abs() <= 1. {
            assert!((b.left().0 - a.right().0 - 8.).abs() <= 1., "{a:?} {b:?}");
        } else {
            assert!(b.top().0 >= a.bottom().0 + 7., "{a:?} {b:?}");
            assert!((a.right().0 - right).abs() <= 1.);
        }
    }
    let last = buttons.last().unwrap();
    assert!((last.right().0 - right).abs() <= 1., "{last:?} {frame:?}");
    assert!((last.bottom().0 - bottom).abs() <= 1., "{last:?} {frame:?}");
    if buttons.len() == 1 {
        assert!(last.size.width.0 < (frame.size.width.0 - 42.) / 2.);
    }
}

#[track_caller]
pub fn assert_button_names(app: &Headless, expected: &[&str]) {
    let tree = app.screen().accessibility(None).unwrap().unwrap();
    let mut pending = vec![&tree];
    let mut names = Vec::new();
    while let Some(node) = pending.pop() {
        if node.role == Some(nsh_core::AccessibilityRole::Button) {
            names.push(node.name.trim());
        }
        pending.extend(&node.children);
    }
    assert!(!names.contains(&""), "存在无可访问名称的按钮：{names:?}");
    for name in expected {
        assert!(names.contains(name), "缺少按钮「{name}」：{names:?}");
    }
}

pub fn desktop_config(root: Root) -> EngineConfig {
    let mut config = EngineConfig::new(root);
    config.environment.os = nsh_core::platform::Os::Linux;
    config
}

#[track_caller]
pub fn desktop_app() -> Headless {
    Headless::start(desktop_config(Root::of::<xrz_app::App>())).unwrap()
}

pub fn manual_ui(root: Root) -> Headless {
    Headless::start(EngineConfig {
        clock: Clock::manual(std::time::SystemTime::now()),
        ..EngineConfig::new(root)
    })
    .unwrap()
}

pub struct BackendGuard;

impl Drop for BackendGuard {
    fn drop(&mut self) {
        xrz_app::probes::clear_backend();
    }
}

pub fn stub_refused_probe() -> BackendGuard {
    use xrz_core::connectivity::{LayerEvent, PingOutcome, ProbeReport, TcpOutcome};

    xrz_app::probes::set_backend(std::sync::Arc::new(|_, _, _, _, events| {
        let _ = events.send(LayerEvent::Done(ProbeReport {
            icmp: PingOutcome::NoResponse,
            tcp: TcpOutcome::Refused,
            tunnel: None,
            tunnel_probes_exit: false,
        }));
    }));
    BackendGuard
}

pub fn kernel_bin() -> Option<PathBuf> {
    if let Ok(raw) = std::env::var("XC_KERNEL_BIN") {
        let path = PathBuf::from(raw);
        if path.is_file() {
            return Some(path);
        }
        eprintln!("XC_KERNEL_BIN={path:?} 不是文件，忽略并回退 bin/ 探测");
    }
    pinned_kernel_bin()
}

pub fn pinned_kernel_bin() -> Option<PathBuf> {
    let name = if cfg!(windows) { "xun.exe" } else { "xun" };
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../bin")
        .join(name);
    path.is_file().then_some(path)
}

pub fn wait_enabled(app: &mut Headless, selector: &str, expected: bool, msg: &str) {
    let what = format!("{msg}：{selector} enabled={expected}");
    app.wait_until(&what, Duration::from_secs(10), |screen| {
        screen.enabled(selector) == Ok(expected)
    })
    .unwrap();
}

pub(crate) fn wait_for_saved_view(app: &mut Headless, dir: &Path, expected: ConsoleView) {
    let path = Store::new(dir).settings_path();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let saved = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Settings>(&bytes).ok())
            .map(|settings| settings.console_view);
        if saved == Some(expected) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "设置文件未写入最终视图：期望 {expected:?}，实际 {saved:?}"
        );
        app.wait(Duration::from_millis(10))
            .expect("推进 UI 等待保存");
    }
}

pub fn free_ports(n: usize) -> Vec<u16> {
    let listeners: Vec<_> = (0..n)
        .map(|_| TcpListener::bind("127.0.0.1:0").expect("bind 127.0.0.1:0"))
        .collect();
    listeners
        .iter()
        .map(|listener| listener.local_addr().expect("local_addr").port())
        .collect()
}

pub fn temp_data_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "xrz-app-data-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("mkdir");
    dir
}

fn unreachable_reality_link(name: &str, port: u16) -> String {
    format!(
        "vless://b831381d-6324-4d53-ad4f-8cda48b30811@127.0.0.1:1\
         ?type=tcp&security=reality&pbk={TEST_REALITY_PUBLIC_KEY}\
         &sid=6ba85179&sni=www.microsoft.com&fp=chrome#{name}"
    )
    .replace(":1?", &format!(":{port}?"))
}

pub fn unreachable_reality_node(name: &str, tag: &str) -> Node {
    let link = unreachable_reality_link(name, 1);
    let mut node = Node::from(parse(&link).expect("parse"));
    node.id = format!("node-{tag}");
    node
}

pub struct DataDirGuard {
    _env: EnvGuard,
    dir: PathBuf,
}

impl DataDirGuard {
    pub fn acquire(tag: &str) -> Self {
        let env = EnvGuard::acquire();
        let dir = temp_data_dir(tag);
        env.set_data_dir(&dir);
        Self { _env: env, dir }
    }

    pub fn path(&self) -> &Path {
        &self.dir
    }

    pub fn set_kernel(&self, path: &Path) {
        self._env.set_kernel(path);
    }
}

impl Drop for DataDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub struct EnvGuard {
    _lock: std::sync::MutexGuard<'static, ()>,
    data_dir: Option<std::ffi::OsString>,
    kernel: Option<std::ffi::OsString>,
}

impl EnvGuard {
    pub fn acquire() -> Self {
        let lock = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let data_dir = std::env::var_os("XUN_DESKTOP_DATA_DIR");
        let kernel = std::env::var_os("XC_KERNEL_BIN");
        Self {
            _lock: lock,
            data_dir,
            kernel,
        }
    }

    pub fn set_data_dir(&self, dir: &Path) {
        unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", dir) };
    }

    pub fn set_kernel(&self, path: &Path) {
        unsafe { std::env::set_var("XC_KERNEL_BIN", path) };
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        unsafe {
            match &self.data_dir {
                Some(value) => std::env::set_var("XUN_DESKTOP_DATA_DIR", value),
                None => std::env::remove_var("XUN_DESKTOP_DATA_DIR"),
            }
            match &self.kernel {
                Some(value) => std::env::set_var("XC_KERNEL_BIN", value),
                None => std::env::remove_var("XC_KERNEL_BIN"),
            }
        }
    }
}

pub fn preset_data_dir(tag: &str, node_names: &[&str]) -> (PathBuf, u16) {
    let dir = temp_data_dir(tag);
    let store = Store::new(&dir);
    let socks_port = preset_nodes(&store, node_names);
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir) };
    (dir, socks_port)
}

pub fn preset_nodes(store: &Store, node_names: &[&str]) -> u16 {
    let ports = free_ports(3);
    let socks_port = ports[0];
    let http_port = ports[1];

    let nodes: Vec<Node> = node_names
        .iter()
        .enumerate()
        .map(|(i, name)| unreachable_reality_node(name, &i.to_string()))
        .collect();
    store.save_nodes(&nodes).expect("save nodes");

    let settings = Settings {
        socks_port,
        http_port,
        api_port: ports[2],
        current_node: nodes.first().map(|n| n.id.clone()),
        ..Settings::default()
    };
    store.save_settings(&settings).expect("save settings");

    socks_port
}

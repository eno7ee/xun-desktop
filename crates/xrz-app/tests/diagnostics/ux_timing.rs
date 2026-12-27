use crate::common;

use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;
use std::time::{Duration, Instant};

fn observe_text(app: &mut Headless, target: String) -> impl FnOnce(Instant, &str) + use<> {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    app.observe(move |_, batch| {
        if batch
            .items
            .iter()
            .any(|item| matches!(item,nsh_core::MountItem::Text{text,..} if text.text==target))
        {
            let _ = tx.try_send(Instant::now());
        }
    });
    move |start, label| {
        if let Ok(at) = rx.try_recv() {
            eprintln!(
                "UX {label}_batch_us={}",
                at.saturating_duration_since(start).as_micros()
            );
        } else {
            eprintln!("UX {label}_batch=未观测");
        }
    }
}

struct TestEnv {
    dir: std::path::PathBuf,
    _env: common::EnvGuard,
}

impl Drop for TestEnv {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
#[ignore = "可选的真实内核与 NSH headless 计时"]
fn native_kernel_headless_timing() {
    let env = common::EnvGuard::acquire();
    let kernel = common::kernel_bin().expect("需要 bin/xun 或 XC_KERNEL_BIN 指向真实内核");
    let count: usize = std::env::var("XRZ_UX_NODES")
        .unwrap_or_else(|_| "3".into())
        .parse()
        .expect("XRZ_UX_NODES 必须是整数");
    assert!((2..=10_000).contains(&count), "节点数须为 2 到 10000");
    unsafe { std::env::set_var("XC_KERNEL_BIN", kernel) };
    let names: Vec<_> = (0..count).map(|i| format!("地区{i:04}")).collect();
    let refs: Vec<_> = names.iter().map(String::as_str).collect();
    let (dir, port) = common::preset_data_dir("ux-timing", &refs);
    let _guard = TestEnv { dir, _env: env };
    let store = xrz_model::Store::new(&_guard.dir);
    let mut nodes = store.load_nodes();
    for (index, node) in nodes.iter_mut().enumerate() {
        node.port = (index + 1) as u16;
    }
    store.save_nodes(&nodes).unwrap();
    let timeout = Duration::from_secs(20);
    let mount = Instant::now();
    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    app.wait_for_within("已停止", timeout).unwrap();
    app.wait_for_within("role:switch[本地内核]", timeout)
        .unwrap();
    eprintln!("UX mount_us={}", mount.elapsed().as_micros());

    let ready = observe_text(&mut app, "运行中".into());
    let start = Instant::now();
    app.press("role:switch[本地内核]").unwrap();
    app.wait_for_within("运行中", timeout).unwrap();
    eprintln!("UX start_us={}", start.elapsed().as_micros());
    ready(start, "start");
    let addr = format!("127.0.0.1:{port}");
    assert!(
        xrz_core::probe_socks5_inbound(&addr, Duration::from_millis(40)).handshake_ok(),
        "切换前 SOCKS5 入站未就绪"
    );

    for name in names.iter().skip(1).take(2) {
        let row = observe_text(&mut app, name.clone());
        let open = Instant::now();
        app.press("id:console-node-switch").unwrap();
        app.wait_for_within("id:quick-switch", timeout).unwrap();
        app.wait_for_within(&format!("text:{name}"), timeout)
            .unwrap();
        eprintln!("UX open_us={}", open.elapsed().as_micros());

        row(open, "open");
        let confirmed = observe_text(&mut app, format!("已切换到 {name}"));
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel(0);
        let (start_tx, start_rx) = std::sync::mpsc::sync_channel::<Instant>(0);
        let addr = addr.clone();
        let detector = std::thread::spawn(move || {
            ready_tx.send(()).unwrap();
            let Ok(start) = start_rx.recv_timeout(Duration::from_secs(2)) else {
                return None;
            };
            let mut down = None;
            while start.elapsed() < Duration::from_secs(5) {
                let ok =
                    xrz_core::probe_socks5_inbound(&addr, Duration::from_millis(40)).handshake_ok();
                if !ok && down.is_none() {
                    down = Some(start.elapsed());
                }
                if ok && let Some(first) = down {
                    return Some((first, start.elapsed()));
                }
                std::thread::sleep(Duration::from_millis(4));
            }
            down.map(|first| (first, Duration::MAX))
        });
        ready_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let switch = Instant::now();
        start_tx.send(switch).unwrap();
        let press = app.press(&format!("text:{name}"));
        let shown = if press.is_ok() {
            app.wait_for_within(&format!("text:已切换到 {name}"), timeout)
        } else {
            press
        };
        let elapsed = switch.elapsed();
        let outage = detector.join().unwrap();
        shown.unwrap();
        confirmed(switch, "switch");
        eprintln!("UX switch_us={}", elapsed.as_micros());
        match outage {
            Some((first, end)) if end != Duration::MAX => eprintln!(
                "UX outage_us={} returned_us={}",
                (end - first).as_micros(),
                end.as_micros()
            ),
            Some(_) => eprintln!("UX outage=未恢复（观察窗口内）"),
            None => eprintln!("UX outage=未观测"),
        }
    }
    let stopped = observe_text(&mut app, "已停止".into());
    let stop = Instant::now();
    app.press("role:switch[本地内核]").unwrap();
    app.wait_for_within("已停止", timeout).unwrap();
    eprintln!("UX stop_us={}", stop.elapsed().as_micros());
    stopped(stop, "stop");
    if count >= 100 {
        app.press("id:console-node-switch").unwrap();
        app.wait_for_within("id:quick-switch", timeout).unwrap();
        let name = names.last().unwrap();
        let filtered = observe_text(&mut app, name.clone());
        let search = Instant::now();
        app.type_text("id:quick-switch", &name["地区".len()..])
            .unwrap();
        app.wait_for_within(&format!("text:{name}"), timeout)
            .unwrap();
        filtered(search, "search");
        eprintln!("UX search_us={}", search.elapsed().as_micros());
    }
    drop(app);
}

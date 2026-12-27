use super::ENV_LOCK;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use xrz_app::exit::{KernelStep, ProxyStep};
use xrz_sysproxy::{ProxyConfig, ProxySnapshot, SysProxy, SysProxyError};

use super::preset_data_dir;

pub const ENV_PROXY: &str = "XUN_DESKTOP_EXIT_PROXY";
pub const ENV_RESTORE: &str = "XUN_DESKTOP_EXIT_RESTORE";
pub const ENV_GATE: &str = "XUN_DESKTOP_EXIT_GATE";
pub const ENV_MARKER_FAIL: &str = "XUN_DESKTOP_EXIT_MARKER_FAIL";
pub const ENV_BUSY: &str = "XUN_DESKTOP_EXIT_BUSY";
pub const ENV_PENDING: &str = "XUN_DESKTOP_EXIT_PENDING";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ProxyMode {
    None,
    Snapshot,
    NoSnapshot,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RestoreMode {
    Ok,
    FailOnce,
    IgnoreOnce,
    AlwaysFail,
    Gated,
    Panic,
}

pub struct Scenario {
    pub proxy: ProxyMode,
    pub restore: RestoreMode,
    pub marker_fail: bool,
    pub busy: bool,
    pub pending: bool,
}

pub fn scenario() -> Scenario {
    let proxy = match std::env::var(ENV_PROXY).unwrap_or_default().as_str() {
        "snapshot" => ProxyMode::Snapshot,
        "no-snapshot" => ProxyMode::NoSnapshot,
        _ => ProxyMode::None,
    };
    let restore = match std::env::var(ENV_RESTORE).unwrap_or_default().as_str() {
        "fail-once" => RestoreMode::FailOnce,
        "ignore-once" => RestoreMode::IgnoreOnce,
        "always-fail" => RestoreMode::AlwaysFail,
        "gated" => RestoreMode::Gated,
        "panic" => RestoreMode::Panic,
        _ => RestoreMode::Ok,
    };
    let marker_fail = std::env::var_os(ENV_MARKER_FAIL).is_some();
    let busy = std::env::var_os(ENV_BUSY).is_some();
    let pending = std::env::var_os(ENV_PENDING).is_some();
    Scenario {
        proxy,
        restore,
        marker_fail,
        busy,
        pending,
    }
}

pub fn block_marker_write(data_dir: &std::path::Path) {
    let settings = data_dir.join("settings.json");
    std::fs::rename(&settings, data_dir.join("original.json")).expect("暂存测试设置");
    std::fs::create_dir(settings).expect("阻止替换设置");
}

pub fn sample_snapshot() -> ProxySnapshot {
    ProxySnapshot::MacOs {
        enabled: true,
        state_raw: "Wi-Fi\thttp\t1\t192.168.1.1\t3128\n".to_string(),
    }
}

pub fn applied_snapshot() -> ProxySnapshot {
    ProxySnapshot::MacOs {
        enabled: true,
        state_raw: "Wi-Fi\thttp\t1\t127.0.0.1\t10809\n".to_string(),
    }
}

pub struct FakeBackend {
    restored: AtomicBool,
    restore_calls: AtomicUsize,
    clear_calls: AtomicUsize,
    mode: RestoreMode,
}

impl FakeBackend {
    pub fn new(mode: RestoreMode) -> Self {
        Self {
            restored: AtomicBool::new(false),
            restore_calls: AtomicUsize::new(0),
            clear_calls: AtomicUsize::new(0),
            mode,
        }
    }

    pub fn restore_calls(&self) -> usize {
        self.restore_calls.load(Ordering::SeqCst)
    }

    pub fn clear_calls(&self) -> usize {
        self.clear_calls.load(Ordering::SeqCst)
    }
}

impl SysProxy for FakeBackend {
    fn snapshot(&self) -> Result<ProxySnapshot, SysProxyError> {
        Ok(if self.restored.load(Ordering::SeqCst) {
            sample_snapshot()
        } else {
            applied_snapshot()
        })
    }

    fn apply(&self, _config: &ProxyConfig) -> Result<(), SysProxyError> {
        Ok(())
    }

    fn clear(&self) -> Result<(), SysProxyError> {
        self.clear_calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn restore(&self, snapshot: &ProxySnapshot) -> Result<(), SysProxyError> {
        assert_eq!(snapshot, &sample_snapshot());
        let call = self.restore_calls.fetch_add(1, Ordering::SeqCst) + 1;
        match self.mode {
            RestoreMode::IgnoreOnce if call == 1 => return Ok(()),
            RestoreMode::FailOnce if call == 1 => {
                return Err(SysProxyError::Backend("注入 restore 失败".into()));
            }
            RestoreMode::AlwaysFail => {
                return Err(SysProxyError::Backend("注入 restore 失败".into()));
            }
            RestoreMode::Gated => {
                let gate = PathBuf::from(std::env::var(ENV_GATE).unwrap_or_default());
                let deadline = Instant::now() + Duration::from_secs(10);
                while !gate.exists() && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
            RestoreMode::Panic => {
                panic!("注入后台恢复线程 panic");
            }
            RestoreMode::Ok | RestoreMode::FailOnce | RestoreMode::IgnoreOnce => {}
        }
        self.restored.store(true, Ordering::SeqCst);
        Ok(())
    }
}

pub fn kernel_label(step: &KernelStep) -> &'static str {
    match step {
        KernelStep::Idle => "idle",
        KernelStep::Running { .. } => "running",
        KernelStep::Confirmed => "confirmed",
        KernelStep::Failed { .. } => "failed",
        KernelStep::Unknown { .. } => "unknown",
    }
}

pub fn proxy_label(step: &ProxyStep) -> &'static str {
    match step {
        ProxyStep::Idle => "idle",
        ProxyStep::Waiting { .. } => "waiting",
        ProxyStep::Running { .. } => "running",
        ProxyStep::NotNeeded => "not-needed",
        ProxyStep::Restored => "restored",
        ProxyStep::RestoredMarkerFailed(_) | ProxyStep::MarkerOnly(_) => "marker-failed",
        ProxyStep::Superseded { .. } => "superseded",
        ProxyStep::NoSnapshot => "no-snapshot",
        ProxyStep::Failed(_) | ProxyStep::Unknown { .. } => "failed",
    }
}

pub struct EnvGuard {
    _lock: std::sync::MutexGuard<'static, ()>,
    previous: Vec<(&'static str, Option<OsString>)>,
}

impl EnvGuard {
    pub fn acquire(tag: &str, proxy: &str, restore: &str, gate: Option<String>) -> (Self, PathBuf) {
        Self::acquire_with(tag, proxy, restore, gate, false, false, false)
    }

    pub fn acquire_with(
        tag: &str,
        proxy: &str,
        restore: &str,
        gate: Option<String>,
        marker_fail: bool,
        busy: bool,
        pending: bool,
    ) -> (Self, PathBuf) {
        let lock = ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (data_dir, _socks_port) = preset_data_dir(tag, &["香港 01"]);
        let keys = [
            "XUN_DESKTOP_DATA_DIR",
            ENV_PROXY,
            ENV_RESTORE,
            ENV_GATE,
            ENV_MARKER_FAIL,
            ENV_BUSY,
            ENV_PENDING,
        ];
        let previous = keys
            .iter()
            .map(|key| (*key, std::env::var_os(key)))
            .collect();
        unsafe {
            std::env::set_var("XUN_DESKTOP_DATA_DIR", &data_dir);
            std::env::set_var(ENV_PROXY, proxy);
            std::env::set_var(ENV_RESTORE, restore);
            match &gate {
                Some(path) => std::env::set_var(ENV_GATE, path),
                None => std::env::remove_var(ENV_GATE),
            }
            if marker_fail {
                std::env::set_var(ENV_MARKER_FAIL, "1");
            } else {
                std::env::remove_var(ENV_MARKER_FAIL);
            }
            if busy {
                std::env::set_var(ENV_BUSY, "1");
            } else {
                std::env::remove_var(ENV_BUSY);
            }
            if pending {
                std::env::set_var(ENV_PENDING, "1");
            } else {
                std::env::remove_var(ENV_PENDING);
            }
        }
        let guard = Self {
            _lock: lock,
            previous,
        };
        (guard, data_dir)
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        unsafe {
            for (key, value) in &self.previous {
                match value {
                    Some(value) => std::env::set_var(key, value),
                    None => std::env::remove_var(key),
                }
            }
        }
    }
}

pub fn gate_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "xrz-exit-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ))
}

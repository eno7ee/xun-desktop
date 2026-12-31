use std::fmt;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, ChildStderr, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use crate::control_plane::{ControlPlane, Readiness, SysStats};
use crate::logs::LogRing;

#[derive(Clone)]
pub struct SpawnSpec {
    pub kernel_path: PathBuf,
    pub config_path: PathBuf,
    pub api_addr: String,
    pub bearer: Option<String>,
    pub log_level: String,
    pub pidfile: Option<PathBuf>,
}

pub const PIDFILE_NAME: &str = "kernel.pid";

impl fmt::Debug for SpawnSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SpawnSpec")
            .field("kernel_path", &self.kernel_path)
            .field("config_path", &self.config_path)
            .field("api_addr", &self.api_addr)
            .field("bearer", &self.bearer.as_ref().map(|_| "***"))
            .field("log_level", &self.log_level)
            .finish()
    }
}

fn spawn_args(spec: &SpawnSpec) -> Vec<std::ffi::OsString> {
    vec![
        "-c".into(),
        spec.config_path.clone().into_os_string(),
        "--log-level".into(),
        spec.log_level.clone().into(),
        "run".into(),
    ]
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExitKind {
    Clean,
    Forced,
    Error(i32),
    Signaled(i32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitInfo {
    pub kind: ExitKind,
}

impl fmt::Display for ExitInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            ExitKind::Clean => write!(f, "内核已停止（正常退出）"),
            ExitKind::Forced => write!(f, "内核已强制停止（排水超时）"),
            ExitKind::Error(code) => {
                write!(f, "内核异常退出（代码 {code}，常见为配置错误或端口被占用）")
            }
            ExitKind::Signaled(signal) => write!(f, "内核被信号终止（信号 {signal}）"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KernelState {
    Starting,
    Running,
    Draining,
    Exited(ExitInfo),
}

#[derive(Debug)]
pub enum SpawnError {
    Launch(std::io::Error),
}

impl fmt::Display for SpawnError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Launch(e) => match e.kind() {
                std::io::ErrorKind::NotFound => write!(f, "内核文件不存在，请重新安装内核"),
                std::io::ErrorKind::PermissionDenied => write!(f, "没有权限执行内核文件"),
                _ => match e.raw_os_error() {
                    Some(code) => write!(f, "内核无法启动（系统错误码 {code}）"),
                    None => write!(f, "内核无法启动"),
                },
            },
        }
    }
}

impl std::error::Error for SpawnError {}

#[derive(Debug)]
pub enum WaitReadyError {
    ExitedEarly {
        exit: ExitInfo,
        log_tail: Vec<String>,
    },
    Timeout {
        log_tail: Vec<String>,
    },
    Cancelled,
    Internal(String),
}

impl fmt::Display for WaitReadyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ExitedEarly { exit, .. } => write!(f, "{exit}"),
            Self::Timeout { .. } => write!(f, "等待内核就绪超时，请检查配置与端口占用"),
            Self::Cancelled => write!(f, "启动已取消"),
            Self::Internal(_) => write!(f, "等待内核就绪时发生内部错误"),
        }
    }
}

impl std::error::Error for WaitReadyError {}

#[derive(Debug)]
pub enum StopError {
    Unconfirmed { reason: String },
}

impl fmt::Display for StopError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self::Unconfirmed { reason } = self;
        write!(
            f,
            "停止未能确认退出（{reason}）；内核可能仍在运行，可重试停止"
        )
    }
}

impl std::error::Error for StopError {}

const READY_POLL_INTERVAL: Duration = Duration::from_millis(50);
const STOP_POLL_INTERVAL: Duration = Duration::from_millis(50);
const STOP_GRACE_MARGIN: Duration = Duration::from_secs(2);
const EXIT_LOG_DRAIN: Duration = Duration::from_millis(500);
const LOG_TAIL_LINES: usize = 30;
const MAX_LOG_LINE_BYTES: usize = 8 * 1024;
const TRUNCATED_LINE_MARKER: &str = "…（本行过长，已截断）";
const FINAL_REAP_TIMEOUT: Duration = Duration::from_secs(5);

pub struct KernelProcess {
    child: Child,
    api: ControlPlane,
    logs: Arc<LogRing>,
    readers_done: Mutex<mpsc::Receiver<()>>,
    pidfile: Option<PathBuf>,
    pidfile_record: Option<String>,
    #[cfg(target_os = "windows")]
    _job: crate::job_windows::JobHandle,
}

impl KernelProcess {
    pub fn spawn(spec: SpawnSpec) -> Result<Self, SpawnError> {
        let mut command = Command::new(&spec.kernel_path);
        command
            .args(spawn_args(&spec))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(target_os = "linux")]
        {
            use std::os::unix::process::CommandExt;
            let parent_pid = std::process::id();
            unsafe {
                command.pre_exec(move || {
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                    if libc::getppid() as u32 != parent_pid {
                        return Err(std::io::Error::from_raw_os_error(libc::ESRCH));
                    }
                    Ok(())
                });
            }
        }

        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = command.spawn().map_err(SpawnError::Launch)?;
        let stdout = child.stdout.take().expect("stdout piped");
        let stderr = child.stderr.take().expect("stderr piped");

        let logs = Arc::new(LogRing::default());
        let (reader, readers_done) = mpsc::channel();
        spawn_pipe_reader::<ChildStdout>(stdout, Arc::clone(&logs), "", reader.clone());
        spawn_pipe_reader::<ChildStderr>(
            stderr,
            Arc::clone(&logs),
            crate::logs::STDERR_PREFIX,
            reader,
        );

        let record = {
            #[cfg(unix)]
            {
                crate::orphan::pidfile_record(child.id())
            }
            #[cfg(not(unix))]
            {
                child.id().to_string()
            }
        };
        let mut pidfile_record = None;
        if let Some(pidfile) = &spec.pidfile {
            match std::fs::write(pidfile, &record) {
                Ok(()) => pidfile_record = Some(record),
                Err(error) => logs.push(format!(
                    "{}记录内核 pid 失败（{error}）：孤儿检测本次不可用",
                    crate::logs::STDERR_PREFIX
                )),
            }
        }

        let api = ControlPlane::new(spec.api_addr, spec.bearer);
        #[cfg(target_os = "windows")]
        let _job = {
            use std::os::windows::io::AsRawHandle;
            match unsafe { crate::job_windows::JobHandle::assign_child(child.as_raw_handle()) } {
                Ok(job) => job,
                Err(error) => {
                    logs.push(format!(
                        "{}加入 Job Object 失败（{error}）：孤儿防护降级",
                        crate::logs::STDERR_PREFIX
                    ));
                    crate::job_windows::JobHandle::detached()
                }
            }
        };
        Ok(Self {
            child,
            api,
            logs,
            readers_done: Mutex::new(readers_done),
            pidfile: spec.pidfile,
            pidfile_record,
            #[cfg(target_os = "windows")]
            _job,
        })
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn logs(&self) -> Arc<LogRing> {
        Arc::clone(&self.logs)
    }

    pub fn sysstats(&self) -> Result<SysStats, crate::control_plane::ControlPlaneError> {
        self.api.sysstats()
    }

    pub fn exited(&mut self) -> Option<ExitInfo> {
        self.reap_if_exited().ok().flatten()
    }

    pub fn state(&mut self) -> KernelState {
        if let Some(exit) = self.exited() {
            return KernelState::Exited(exit);
        }
        match self.api.ready() {
            Readiness::Ready => KernelState::Running,
            Readiness::NotReady => KernelState::Draining,
            Readiness::Unreachable => KernelState::Starting,
        }
    }

    pub fn wait_ready(&mut self, timeout: Duration) -> Result<(), WaitReadyError> {
        self.wait_ready_until(timeout, None)
    }

    pub fn wait_ready_cancellable(
        &mut self,
        timeout: Duration,
        cancel: &AtomicBool,
    ) -> Result<(), WaitReadyError> {
        self.wait_ready_until(timeout, Some(cancel))
    }

    fn wait_ready_until(
        &mut self,
        timeout: Duration,
        cancel: Option<&AtomicBool>,
    ) -> Result<(), WaitReadyError> {
        let deadline = Instant::now() + timeout;
        let mut interval = Duration::from_millis(2);
        loop {
            match self.reap_if_exited() {
                Ok(Some(exit)) => {
                    let readers = self
                        .readers_done
                        .get_mut()
                        .unwrap_or_else(|e| e.into_inner());
                    let _ = readers.recv_timeout(EXIT_LOG_DRAIN);
                    return Err(WaitReadyError::ExitedEarly {
                        exit,
                        log_tail: self.log_tail(LOG_TAIL_LINES),
                    });
                }
                Ok(None) => {}
                Err(reason) => return Err(WaitReadyError::Internal(reason)),
            }
            if cancel.is_some_and(|flag| flag.load(Ordering::SeqCst)) {
                return Err(WaitReadyError::Cancelled);
            }
            if self.api.ready() == Readiness::Ready {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(WaitReadyError::Timeout {
                    log_tail: self.log_tail(LOG_TAIL_LINES),
                });
            }
            std::thread::sleep(interval.min(deadline.saturating_duration_since(Instant::now())));
            interval = (interval * 2).min(READY_POLL_INTERVAL);
        }
    }

    pub fn stop(&mut self, grace: Duration) -> Result<ExitInfo, StopError> {
        match self.reap_if_exited() {
            Ok(Some(exit)) => {
                self.clear_pidfile();
                return Ok(exit);
            }
            Ok(None) => {}
            Err(reason) => return Err(StopError::Unconfirmed { reason }),
        }

        #[cfg(unix)]
        {
            let pid = self.child.id() as i32;
            unsafe {
                libc::kill(pid, libc::SIGTERM);
            }
        }
        #[cfg(not(unix))]
        {
            self.child.kill().map_err(|_| StopError::Unconfirmed {
                reason: "无法结束内核进程".to_owned(),
            })?;
        }

        let deadline = Instant::now() + grace + STOP_GRACE_MARGIN;
        if let Some(exit) = self.poll_exit_until(deadline)? {
            return Ok(exit);
        }

        self.child.kill().map_err(|_| StopError::Unconfirmed {
            reason: "无法强制结束内核进程".to_owned(),
        })?;
        let reap_deadline = Instant::now() + FINAL_REAP_TIMEOUT;
        if let Some(exit) = self.poll_exit_until(reap_deadline)? {
            return Ok(exit);
        }
        Err(StopError::Unconfirmed {
            reason: "SIGKILL 已发送但进程迟迟未退出（可能处于不可中断状态）".into(),
        })
    }

    fn poll_exit_until(&mut self, deadline: Instant) -> Result<Option<ExitInfo>, StopError> {
        let mut interval = Duration::from_millis(2);
        loop {
            match self.reap_if_exited() {
                Ok(Some(exit)) => {
                    self.clear_pidfile();
                    return Ok(Some(exit));
                }
                Ok(None) => {}
                Err(reason) => return Err(StopError::Unconfirmed { reason }),
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
            std::thread::sleep(interval.min(deadline.saturating_duration_since(Instant::now())));
            interval = (interval * 2).min(STOP_POLL_INTERVAL);
        }
    }

    fn reap_if_exited(&mut self) -> Result<Option<ExitInfo>, String> {
        match self.child.try_wait() {
            Ok(Some(status)) => {
                self.clear_pidfile();
                Ok(Some(exit_info(status)))
            }
            Ok(None) => Ok(None),
            Err(_) => Err("无法读取内核进程状态".to_owned()),
        }
    }

    fn clear_pidfile(&self) {
        let (Some(pidfile), Some(record)) = (&self.pidfile, &self.pidfile_record) else {
            return;
        };
        let owned = std::fs::read_to_string(pidfile)
            .map(|current| current.trim() == record.trim())
            .unwrap_or(false);
        if owned {
            let _ = std::fs::remove_file(pidfile);
        }
    }

    fn log_tail(&self, n: usize) -> Vec<String> {
        self.logs.snapshot_tail(n).lines
    }
}

fn reap_on_drop(child: &mut Child, kill: impl FnOnce(&mut Child) -> std::io::Result<()>) -> bool {
    let mut exited = false;
    let mut running = false;
    match child.try_wait() {
        Ok(Some(_)) => exited = true,
        Ok(None) => running = true,
        Err(_) => {}
    }
    if running && kill(child).is_ok() {
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            match child.try_wait() {
                Ok(Some(_)) => {
                    exited = true;
                    break;
                }
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                _ => break,
            }
        }
    }
    exited
}

impl Drop for KernelProcess {
    fn drop(&mut self) {
        if reap_on_drop(&mut self.child, |child| child.kill()) {
            self.clear_pidfile();
        }
    }
}

impl fmt::Debug for KernelProcess {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KernelProcess")
            .field("pid", &self.child.id())
            .finish_non_exhaustive()
    }
}

fn exit_info(status: std::process::ExitStatus) -> ExitInfo {
    let code = status.code();
    #[cfg(unix)]
    if code.is_none() {
        use std::os::unix::process::ExitStatusExt;
        let signal = status.signal().unwrap_or(0);
        return ExitInfo {
            kind: ExitKind::Signaled(signal),
        };
    }
    let code = code.unwrap_or(-1);
    let kind = match code {
        0 => ExitKind::Clean,
        2 => ExitKind::Forced,
        other => ExitKind::Error(other),
    };
    ExitInfo { kind }
}

fn spawn_pipe_reader<R: std::io::Read + Send + 'static>(
    pipe: R,
    logs: Arc<LogRing>,
    prefix: &'static str,
    reader_lifetime: mpsc::Sender<()>,
) {
    std::thread::spawn(move || {
        let _reader_lifetime = reader_lifetime;
        let mut reader = BufReader::new(pipe);
        let mut raw: Vec<u8> = Vec::with_capacity(256);
        loop {
            match read_log_line(&mut reader, &mut raw) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            let line = String::from_utf8_lossy(&raw);
            let line = line.trim_end_matches(['\r', '\n']);
            logs.push(format!("{prefix}{}", strip_ansi(line)));
        }
    });
}

fn read_log_line<R: BufRead>(reader: &mut R, out: &mut Vec<u8>) -> std::io::Result<usize> {
    out.clear();
    let limit = MAX_LOG_LINE_BYTES as u64 + 1;
    let mut bounded = std::io::Read::take(&mut *reader, limit);
    let total = bounded.read_until(b'\n', out)?;
    if total as u64 != limit || out.ends_with(b"\n") {
        return Ok(total);
    }
    out.truncate(MAX_LOG_LINE_BYTES);
    out.extend_from_slice(TRUNCATED_LINE_MARKER.as_bytes());
    Ok(total.saturating_add(reader.skip_until(b'\n')?))
}

fn strip_ansi(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != 0x1B {
            out.push(bytes[i]);
            i += 1;
            continue;
        }
        match bytes.get(i + 1) {
            Some(b'[') => {
                i += 2;
                while i < bytes.len() && !(0x40..=0x7E).contains(&bytes[i]) {
                    i += 1;
                }
                i = (i + 1).min(bytes.len());
            }
            Some(b']') => {
                i += 2;
                while i < bytes.len() {
                    if bytes[i] == 0x07 {
                        i += 1;
                        break;
                    }
                    if bytes[i] == 0x1B && bytes.get(i + 1) == Some(&b'\\') {
                        i += 2;
                        break;
                    }
                    i += 1;
                }
            }
            Some(_) => i += 2,
            None => i += 1,
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawn_spec_debug_masks_bearer() {
        let spec = SpawnSpec {
            kernel_path: PathBuf::from("/tmp/kernel"),
            config_path: PathBuf::from("/tmp/config.json"),
            api_addr: "127.0.0.1:19527".to_owned(),
            bearer: Some("secret-token".to_owned()),
            log_level: "info".to_owned(),
            pidfile: None,
        };
        let text = format!("{spec:?}");
        assert!(!text.contains("secret-token"), "{text}");
        assert!(text.contains(r#"Some("***")"#), "{text}");
    }

    #[test]
    fn strip_ansi_removes_kernel_log_coloring() {
        let raw = "\u{1b}[2m2026-11-14T11:49:13.791Z\u{1b}[0m \u{1b}[32m INFO\u{1b}[0m \
                   \u{1b}[2mxray_proxy::server\u{1b}[0m: Inbound listening";
        assert_eq!(
            strip_ansi(raw),
            "2026-11-14T11:49:13.791Z  INFO xray_proxy::server: Inbound listening"
        );
    }

    #[test]
    fn strip_ansi_keeps_plain_text_including_utf8() {
        assert_eq!(strip_ansi("普通中文日志行"), "普通中文日志行");
        assert_eq!(strip_ansi("Proxy server started"), "Proxy server started");
    }

    #[test]
    fn strip_ansi_handles_osc_and_lone_escape() {
        assert_eq!(strip_ansi("\u{1b}]0;title\u{7}body"), "body");
        assert_eq!(strip_ansi("\u{1b}]0;title\u{1b}\\body"), "body");
        assert_eq!(strip_ansi("trailing\u{1b}"), "trailing");
        assert_eq!(strip_ansi("\u{1b}Gbody"), "body");
    }

    #[test]
    fn read_log_line_keeps_a_short_line_whole() {
        let mut reader = std::io::Cursor::new(b"INFO started\r\nnext\n" as &[u8]);
        let mut out = Vec::new();
        assert_eq!(read_log_line(&mut reader, &mut out).expect("read"), 14);
        assert_eq!(out, b"INFO started\r\n");
        out.clear();
        assert_eq!(read_log_line(&mut reader, &mut out).expect("read"), 5);
        assert_eq!(out, b"next\n");
        out.clear();
        assert_eq!(read_log_line(&mut reader, &mut out).expect("eof"), 0);
    }

    #[test]
    fn read_log_line_truncates_and_drains_an_overlong_line() {
        let mut long = "x".repeat(MAX_LOG_LINE_BYTES + 100);
        long.push_str("\nnext\n");
        let mut reader = std::io::Cursor::new(long.into_bytes());
        let mut out = Vec::new();
        read_log_line(&mut reader, &mut out).expect("read");
        assert!(out.starts_with(&vec![b'x'; MAX_LOG_LINE_BYTES]));
        assert!(out.ends_with(TRUNCATED_LINE_MARKER.as_bytes()));
        assert!(!out.contains(&b'\n'), "截断行不带换行，下一行单独读取");
        out.clear();
        read_log_line(&mut reader, &mut out).expect("read");
        assert_eq!(out, b"next\n", "整行必须读完并丢弃，余下从下一行继续");
    }

    #[test]
    fn read_log_line_discards_the_tail_without_collecting_it() {
        struct Stream(std::io::Cursor<Vec<u8>>);
        impl std::io::Read for Stream {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                std::io::Read::read(&mut self.0, buf)
            }
        }
        impl BufRead for Stream {
            fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
                let bytes = self.0.fill_buf()?;
                Ok(&bytes[..bytes.len().min(127)])
            }
            fn consume(&mut self, n: usize) {
                self.0.consume(n);
            }
            fn read_until(&mut self, _: u8, _: &mut Vec<u8>) -> std::io::Result<usize> {
                panic!("禁止把未限长的余行读进临时 Vec")
            }
        }
        let mut bytes = vec![b'a'; MAX_LOG_LINE_BYTES];
        bytes.push(b'\n');
        bytes.extend(std::iter::repeat_n(b'b', 256 * 1024));
        bytes.extend_from_slice(b"\nok\n");
        let mut reader = Stream(std::io::Cursor::new(bytes));
        let mut out = Vec::new();
        assert_eq!(
            read_log_line(&mut reader, &mut out).unwrap(),
            MAX_LOG_LINE_BYTES + 1
        );
        assert!(out.ends_with(b"a\n"));
        assert_eq!(
            read_log_line(&mut reader, &mut out).unwrap(),
            256 * 1024 + 1
        );
        assert!(out.ends_with(TRUNCATED_LINE_MARKER.as_bytes()));
        assert_eq!(read_log_line(&mut reader, &mut out).unwrap(), 3);
        assert_eq!(out, b"ok\n");
    }

    #[test]
    fn read_log_line_bounds_a_line_without_a_newline_at_eof() {
        let mut reader = std::io::Cursor::new(vec![b'y'; MAX_LOG_LINE_BYTES + 7]);
        let mut out = Vec::new();
        read_log_line(&mut reader, &mut out).expect("read");
        assert!(out.ends_with(TRUNCATED_LINE_MARKER.as_bytes()));
        assert!(out.len() <= MAX_LOG_LINE_BYTES + TRUNCATED_LINE_MARKER.len());
        out.clear();
        assert_eq!(read_log_line(&mut reader, &mut out).expect("eof"), 0);
        assert!(out.is_empty());
    }

    fn spec(log_level: &str) -> SpawnSpec {
        SpawnSpec {
            kernel_path: PathBuf::from("xun"),
            config_path: PathBuf::from("cfg.json"),
            api_addr: "127.0.0.1:1".to_owned(),
            bearer: None,
            log_level: log_level.to_owned(),
            pidfile: None,
        }
    }

    #[test]
    fn cli_puts_global_flags_before_the_subcommand() {
        let args: Vec<String> = spawn_args(&spec("debug"))
            .into_iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args, ["-c", "cfg.json", "--log-level", "debug", "run"]);
    }

    #[cfg(unix)]
    fn script_process(tag: &str, body: &str) -> (KernelProcess, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!(
            "xrz-core-process-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let kernel = dir.join("xun");
        std::fs::write(&kernel, format!("#!/bin/sh\n{body}\n")).expect("write script");
        std::fs::set_permissions(&kernel, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let pidfile = dir.join(PIDFILE_NAME);
        let spawn = SpawnSpec {
            kernel_path: kernel,
            config_path: dir.join("config.json"),
            api_addr: "127.0.0.1:1".to_owned(),
            bearer: None,
            log_level: "info".to_owned(),
            pidfile: Some(pidfile.clone()),
        };
        (KernelProcess::spawn(spawn).expect("spawn"), pidfile)
    }

    #[cfg(unix)]
    #[test]
    fn natural_exit_clears_the_pidfile_and_reaps_the_child() {
        let (mut process, pidfile) = script_process("exit", "exit 0");
        assert!(pidfile.is_file());
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut exit = None;
        while Instant::now() < deadline {
            if let Some(info) = process.exited() {
                exit = Some(info);
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(exit.is_some(), "脚本应已退出");
        assert!(!pidfile.exists(), "自然退出后 pidfile 必须清理");
        let _ = std::fs::remove_dir_all(pidfile.parent().expect("parent"));
    }

    #[cfg(unix)]
    #[test]
    fn dropping_a_live_process_kills_and_reaps_it() {
        let (process, pidfile) = script_process("drop", "exec sleep 30");
        let pid = process.pid();
        assert!(pidfile.is_file());
        drop(process);
        assert_ne!(
            unsafe { libc::kill(pid as i32, 0) },
            0,
            "丢弃句柄后内核进程不应残留"
        );
        assert!(!pidfile.exists(), "丢弃句柄后 pidfile 应清理");
        let _ = std::fs::remove_dir_all(pidfile.parent().expect("parent"));
    }

    #[cfg(unix)]
    #[test]
    fn stale_handle_never_removes_a_replacement_pidfile() {
        let (process, pidfile) = script_process("drop-replaced", "exec sleep 30");
        std::fs::write(&pidfile, "999999 12345\n").expect("write replacement");
        drop(process);
        assert_eq!(
            std::fs::read_to_string(&pidfile)
                .expect("replacement pidfile")
                .trim(),
            "999999 12345",
            "旧句柄 drop 不得删除替代进程的记录"
        );
        let _ = std::fs::remove_dir_all(pidfile.parent().expect("parent"));
    }

    #[cfg(unix)]
    #[test]
    fn failed_drop_kill_returns_without_waiting_or_clearing_the_pidfile() {
        let (mut process, pidfile) = script_process("drop-kill-fail", "exec sleep 30");
        let pid = process.pid();
        let started = Instant::now();
        let exited = reap_on_drop(&mut process.child, |_| {
            Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
        });
        assert!(!exited, "kill 失败不能宣称进程已退出");
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "kill 失败不应等待退出轮询"
        );
        assert!(pidfile.is_file(), "未确认退出时不得清除 pidfile");
        unsafe {
            libc::kill(pid as i32, libc::SIGKILL);
        }
        let _ = process.child.wait();
        let _ = std::fs::remove_dir_all(pidfile.parent().expect("parent"));
    }

    #[cfg(unix)]
    #[test]
    fn stop_clears_only_its_own_pidfile_record() {
        let (mut process, pidfile) = script_process("stop-replaced", "exec sleep 30");
        std::fs::write(&pidfile, "999999 12345\n").expect("write replacement");
        process.stop(Duration::from_secs(1)).expect("stop");
        assert_eq!(
            std::fs::read_to_string(&pidfile)
                .expect("replacement pidfile")
                .trim(),
            "999999 12345",
            "已结束的旧进程不得删除替代进程的记录"
        );
        let _ = std::fs::remove_dir_all(pidfile.parent().expect("parent"));
    }
}

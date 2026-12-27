use std::io::Read;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const POLL_INTERVAL: Duration = Duration::from_millis(20);

pub(crate) struct Captured {
    pub(crate) status: Option<ExitStatus>,
    pub(crate) timed_out: bool,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
    pub(crate) wait_error: Option<String>,
}

impl Captured {
    pub(crate) fn success(&self) -> bool {
        !self.timed_out && self.wait_error.is_none() && self.status.is_some_and(|s| s.success())
    }

    pub(crate) fn exit_code(&self) -> Option<i32> {
        self.status.and_then(|status| status.code())
    }

    pub(crate) fn merged(&self) -> String {
        let mut text = self.stdout.clone();
        if !self.stderr.trim().is_empty() {
            if !text.trim().is_empty() {
                text.push('\n');
            }
            text.push_str(&self.stderr);
        }
        text
    }
}

pub(crate) fn run(command: Command, timeout: Duration) -> std::io::Result<Captured> {
    run_cancellable(command, timeout, None)
}

pub(crate) fn run_cancellable(
    mut command: Command,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> std::io::Result<Captured> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Ok(Captured {
            status: None,
            timed_out: true,
            stdout: String::new(),
            stderr: String::new(),
            wait_error: None,
        });
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn()?;

    let stdout_reader = child.stdout.take().map(spawn_reader);
    let stderr_reader = child.stderr.take().map(spawn_reader);

    let deadline = Instant::now() + timeout;
    let mut timed_out = false;
    let mut wait_error = None;
    let mut interval = Duration::from_millis(2);
    let status: Option<ExitStatus> = loop {
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            timed_out = true;
            let _ = child.kill();
            break child.wait().ok();
        }
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {}
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                wait_error = Some(format!(
                    "等待内核退出失败：{}",
                    crate::text::io_reason(&error)
                ));
                break None;
            }
        }
        if Instant::now() >= deadline {
            timed_out = true;
            let _ = child.kill();
            break child.wait().ok();
        }
        std::thread::sleep(interval.min(deadline.saturating_duration_since(Instant::now())));
        interval = (interval * 2).min(POLL_INTERVAL);
    };

    Ok(Captured {
        status,
        timed_out,
        stdout: drain_reader(stdout_reader),
        stderr: drain_reader(stderr_reader),
        wait_error,
    })
}

fn spawn_reader(mut pipe: impl Read + Send + 'static) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = pipe.read_to_end(&mut buffer);
        String::from_utf8_lossy(&buffer).into_owned()
    })
}

fn drain_reader(reader: Option<std::thread::JoinHandle<String>>) -> String {
    reader
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn cancellation_reaps_a_running_command_before_the_deadline() {
        let marker = std::env::temp_dir().join(format!("xun-cancel-{}", std::process::id()));
        std::fs::create_dir(&marker).unwrap();
        let pid_file = marker.join("pid");
        let mut command = Command::new("sh");
        command
            .args(["-c", r#"echo $$ > "$1"; exec sleep 30"#, "probe"])
            .arg(&pid_file);
        let cancel = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let task =
                scope.spawn(|| run_cancellable(command, Duration::from_secs(15), Some(&cancel)));
            let deadline = Instant::now() + Duration::from_secs(5);
            let pid = loop {
                if let Some(pid) = std::fs::read_to_string(&pid_file)
                    .ok()
                    .and_then(|s| s.trim().parse::<i32>().ok())
                {
                    break pid;
                }
                assert!(Instant::now() < deadline, "探测替身未启动");
                std::thread::sleep(POLL_INTERVAL);
            };
            cancel.store(true, Ordering::Release);
            let result = task.join().unwrap().unwrap();
            assert!(result.timed_out && !result.success());
            assert!(Instant::now() < deadline);
            assert_eq!(
                unsafe { libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG) },
                -1
            );
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::ECHILD)
            );
        });
        std::fs::remove_dir_all(marker).unwrap();
    }
}

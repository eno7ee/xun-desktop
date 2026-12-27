use std::path::Path;

pub use crate::kernel_process::PIDFILE_NAME;

pub fn pidfile_record(pid: u32) -> String {
    match live_start_time(pid) {
        Some(start) => format!("{pid} {start}"),
        None => pid.to_string(),
    }
}

enum Identity {
    Kernel,
    Other,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReclaimNotice {
    pub reclaimed: bool,
    pub message: String,
}

pub fn reclaim_stale_kernel(data_dir: &Path) -> Option<ReclaimNotice> {
    let path = data_dir.join(PIDFILE_NAME);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => {
            return Some(ReclaimNotice {
                reclaimed: false,
                message: format!(
                    "无法读取上次会话的进程记录：{}。请核对内核进程后手动启动",
                    crate::io_reason(&error)
                ),
            });
        }
    };
    let Some((pid, recorded_start)) = parse_pidfile(&text) else {
        let _ = std::fs::remove_file(&path);
        return None;
    };
    if pid == std::process::id() || !is_alive(pid) {
        let _ = std::fs::remove_file(&path);
        return None;
    }
    match identity(pid, recorded_start) {
        Identity::Kernel => {
            if terminate(pid, recorded_start) {
                let _ = std::fs::remove_file(&path);
                Some(ReclaimNotice {
                    reclaimed: true,
                    message: format!(
                        "已回收上次会话遗留的内核进程（pid {pid}）：它占用的端口已释放"
                    ),
                })
            } else {
                Some(ReclaimNotice {
                    reclaimed: false,
                    message: format!(
                        "检测到上次会话遗留的内核进程（pid {pid}），但自动结束失败；请手动结束该进程后重试"
                    ),
                })
            }
        }
        Identity::Other => {
            let _ = std::fs::remove_file(&path);
            None
        }
        Identity::Unknown => {
            let _ = std::fs::remove_file(&path);
            Some(ReclaimNotice {
                reclaimed: false,
                message: format!(
                    "检测到上次会话可能遗留的内核进程（pid {pid}），但无法确认身份，未自动处理；如连接失败请手动结束该进程"
                ),
            })
        }
    }
}

fn parse_pidfile(text: &str) -> Option<(u32, Option<u64>)> {
    let mut parts = text.split_whitespace();
    let pid = parts.next()?.parse::<u32>().ok()?;
    if pid <= 1 || pid > i32::MAX as u32 {
        return None;
    }
    let start = parts.next().and_then(|field| field.parse().ok());
    Some((pid, start))
}

#[cfg(target_os = "linux")]
fn is_alive(pid: u32) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => {
            let Some((_, rest)) = stat.rsplit_once(')') else {
                return false;
            };
            let Some(state) = rest.split_whitespace().next() else {
                return false;
            };
            !matches!(state, "Z" | "X" | "x")
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => unsafe { libc::kill(pid as i32, 0) == 0 },
    }
}

#[cfg(not(target_os = "linux"))]
fn is_alive(pid: u32) -> bool {
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

fn is_kernel_name(command: &str) -> bool {
    Path::new(command)
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| crate::locator::KERNEL_FILE_NAMES.contains(&name))
}

fn identity(pid: u32, recorded_start: Option<u64>) -> Identity {
    let Some(name) = process_name(pid) else {
        return Identity::Unknown;
    };
    if !is_kernel_name(&name) {
        return Identity::Other;
    }
    match recorded_start {
        None => Identity::Kernel,
        Some(recorded) => match live_start_time(pid) {
            Some(live) if live == recorded => Identity::Kernel,
            Some(_) => Identity::Other,
            None => Identity::Unknown,
        },
    }
}

#[cfg(target_os = "linux")]
fn live_start_time(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let after_comm = stat.rsplit_once(')')?.1;
    after_comm.split_whitespace().nth(19)?.parse().ok()
}

#[cfg(not(target_os = "linux"))]
fn live_start_time(_pid: u32) -> Option<u64> {
    None
}

#[cfg(target_os = "linux")]
fn process_name(pid: u32) -> Option<String> {
    let mut name = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    if name.ends_with('\n') {
        name.pop();
    }
    Some(name)
}

#[cfg(target_os = "macos")]
fn process_name(pid: u32) -> Option<String> {
    let output = std::process::Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "comm="])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

fn terminate(pid: u32, recorded_start: Option<u64>) -> bool {
    if !is_alive(pid) {
        return true;
    }
    unsafe {
        libc::kill(pid as i32, libc::SIGTERM);
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while is_alive(pid) && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    if is_alive(pid) {
        match identity(pid, recorded_start) {
            Identity::Kernel => {
                unsafe {
                    libc::kill(pid as i32, libc::SIGKILL);
                }
                let kill_deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
                while is_alive(pid) && std::time::Instant::now() < kill_deadline {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
            Identity::Other => return true,
            Identity::Unknown => return false,
        }
    }
    !is_alive(pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "xrz-core-orphan-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    #[test]
    fn no_pidfile_is_noop() {
        let dir = temp_dir("absent");
        assert_eq!(reclaim_stale_kernel(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unreadable_pidfile_blocks_auto_connect_without_removing_the_record() {
        let dir = temp_dir("unreadable");
        let record = dir.join(PIDFILE_NAME);
        std::fs::create_dir(&record).unwrap();
        let notice = reclaim_stale_kernel(&dir).unwrap();
        assert!(!notice.reclaimed);
        assert!(notice.message.contains("无法读取"));
        assert!(record.is_dir());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unparsable_pidfile_is_cleared_silently() {
        let dir = temp_dir("garbage");
        std::fs::write(dir.join(PIDFILE_NAME), "not-a-pid").expect("write");
        assert_eq!(reclaim_stale_kernel(&dir), None);
        assert!(!dir.join(PIDFILE_NAME).exists(), "陈旧记录应被清掉");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dead_pid_is_cleared_without_reclaim() {
        let dir = temp_dir("dead");
        std::fs::write(dir.join(PIDFILE_NAME), "999999999").expect("write");
        assert_eq!(reclaim_stale_kernel(&dir), None);
        assert!(!dir.join(PIDFILE_NAME).exists(), "死 pid 的记录应被清掉");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_kernel_executable_names_match() {
        assert!(!is_kernel_name(
            "/Users/runner/work/xun-desktop/xun-desktop/target/debug/deps/xrz_core-123"
        ));
        assert!(!is_kernel_name(
            "/Applications/XUN Desktop.app/Contents/MacOS/XUNDesktop"
        ));
        assert!(!is_kernel_name("xun-helper"));
        assert!(is_kernel_name("/Applications/XUN Desktop/bin/xun"));
        assert!(is_kernel_name("xun"));
        for invalid in ["0", "1", "4294967295"] {
            assert_eq!(parse_pidfile(invalid), None);
        }
    }

    #[test]
    fn current_process_is_never_reclaimed() {
        let dir = temp_dir("foreign");
        let own = std::process::id();
        std::fs::write(dir.join(PIDFILE_NAME), own.to_string()).expect("write");
        assert_eq!(reclaim_stale_kernel(&dir), None);
        assert!(is_alive(own), "不得误杀无关进程");
        assert!(!dir.join(PIDFILE_NAME).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reused_pid_of_a_foreign_process_is_never_killed() {
        let dir = temp_dir("foreign-child");
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("30")
            .spawn()
            .unwrap();
        std::fs::write(dir.join(PIDFILE_NAME), child.id().to_string()).unwrap();
        let result = reclaim_stale_kernel(&dir);
        let status = child.try_wait().unwrap();
        let _ = child.kill();
        child.wait().unwrap();
        assert_eq!(result, None);
        assert!(status.is_none());
        assert!(!dir.join(PIDFILE_NAME).exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn pidfile_record_and_parse_stay_in_sync() {
        let own = std::process::id();
        let recorded = pidfile_record(own);
        let (pid, start) = parse_pidfile(&recorded).expect("自己的 pid 必须可解析");
        assert_eq!(pid, own);
        match live_start_time(own) {
            Some(live) => {
                assert_eq!(start, Some(live), "记录的启动时间应与 /proc 一致");
                assert!(recorded.contains(' '), "带启动时间的记录是两字段格式");
            }
            None => assert_eq!(start, None),
        }
        assert_eq!(parse_pidfile("1234"), Some((1234, None)));
        assert_eq!(parse_pidfile(" 1234 \n"), Some((1234, None)));
        assert_eq!(parse_pidfile("not-a-pid"), None);
        assert_eq!(parse_pidfile("99999999999999999999"), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn live_start_time_is_stable_for_a_live_process() {
        let own = std::process::id();
        let first = live_start_time(own).expect("本进程的 /proc/stat 必然可读");
        let second = live_start_time(own).expect("第二次读取");
        assert_eq!(first, second);
        assert!(first > 0, "启动时间是开机起的滴答数，恒为正");
    }

    #[cfg(target_os = "linux")]
    fn spawn_fake_kernel(tag: &str) -> (std::process::Child, std::path::PathBuf, u32) {
        let dir = temp_dir(tag);
        let link = dir.join("xun");
        std::os::unix::fs::symlink("/bin/sleep", &link).expect("symlink /bin/sleep");
        let child = std::process::Command::new(&link)
            .arg("30")
            .spawn()
            .expect("spawn 假内核");
        let pid = child.id();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while std::time::Instant::now() < deadline {
            if process_name(pid).is_some_and(|name| is_kernel_name(&name)) {
                return (child, dir, pid);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let mut child = child;
        let _ = child.kill();
        child.wait().expect("wait 假内核（超时清理）");
        panic!("假内核未按预期完成 exec（comm 未出现 xun）");
    }

    #[cfg(target_os = "linux")]
    fn pidfile_dir(tag: &str, content: &str) -> std::path::PathBuf {
        let dir = temp_dir(tag);
        std::fs::write(dir.join(PIDFILE_NAME), content).expect("write pidfile");
        dir
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn matching_start_time_confirms_and_terminates() {
        let (mut child, kernel_dir, pid) = spawn_fake_kernel("match");
        let dir = pidfile_dir("match", &pidfile_record(pid));
        let notice = reclaim_stale_kernel(&dir).expect("匹配身份应给出回收结论");
        assert!(notice.reclaimed, "{notice:?}");
        assert!(notice.message.contains(&pid.to_string()), "{notice:?}");
        let _ = child.wait();
        assert!(!is_alive(pid), "假内核应被终止");
        assert!(!dir.join(PIDFILE_NAME).exists(), "回收后记录应清除");
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&kernel_dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn mismatched_start_time_spares_the_reused_pid() {
        let (mut child, kernel_dir, pid) = spawn_fake_kernel("mismatch");
        let live = live_start_time(pid).expect("假内核的 starttime 可读");
        let dir = pidfile_dir("mismatch", &format!("{pid} {}", live + 12345));
        assert_eq!(
            reclaim_stale_kernel(&dir),
            None,
            "启动时间对不上就是陈旧记录，不打扰用户"
        );
        assert!(is_alive(pid), "不得误杀启动时间不匹配的进程");
        assert!(!dir.join(PIDFILE_NAME).exists(), "陈旧记录应被清掉");
        child.kill().expect("测试收尾杀掉假内核");
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&kernel_dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn legacy_pidfile_without_start_time_falls_back_to_name_heuristic() {
        let (mut child, kernel_dir, pid) = spawn_fake_kernel("legacy");
        let dir = pidfile_dir("legacy", &pid.to_string());
        let notice = reclaim_stale_kernel(&dir).expect("名字启发式命中应给出回收结论");
        assert!(notice.reclaimed, "{notice:?}");
        let _ = child.wait();
        assert!(!is_alive(pid), "假内核应被终止");
        assert!(!dir.join(PIDFILE_NAME).exists());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&kernel_dir);
    }
}

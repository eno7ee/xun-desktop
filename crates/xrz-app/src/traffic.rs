use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use nsh_core::time::Instant;

use serde_json::{Value, json};
use xrz_model::store::PreparedWrite;

pub(crate) const DAILY_FILE: &str = "daily-traffic.json";
pub(crate) const CHECK_PERIOD: Duration = Duration::from_secs(30);
const FLUSH_INTERVAL: Duration = Duration::from_secs(15);
static NEXT_TASK: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct FlushToken {
    task: u64,
    epoch: u64,
    up: u64,
    down: u64,
    incomplete: bool,
}

pub(crate) struct PendingFlush {
    token: FlushToken,
    path: PathBuf,
    bytes: Vec<u8>,
}

impl PendingFlush {
    pub(crate) fn token(&self) -> FlushToken {
        self.token
    }

    pub(crate) fn stage(self) -> io::Result<PreparedWrite> {
        PreparedWrite::new(&self.path, &self.bytes)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct DayReading {
    pub up: u64,
    pub down: u64,
    pub incomplete: bool,
}

pub(crate) struct DailyTraffic {
    path: Option<PathBuf>,
    date: String,
    up: u64,
    down: u64,
    epoch: u64,
    dirty: bool,
    incomplete: bool,
    last_attempt: Instant,
    in_flight: Option<FlushToken>,
}

impl DailyTraffic {
    pub(crate) fn load(dir: Option<&Path>) -> Self {
        let date = today();
        let path = dir.map(|dir| dir.join(DAILY_FILE));
        let mut ledger = Self {
            path,
            date: date.clone(),
            up: 0,
            down: 0,
            epoch: 0,
            dirty: false,
            incomplete: false,
            last_attempt: Instant::now(),
            in_flight: None,
        };
        let Some(path) = ledger.path.as_deref() else {
            return ledger;
        };
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) => {
                ledger.incomplete = error.kind() != std::io::ErrorKind::NotFound;
                return ledger;
            }
        };
        let value = serde_json::from_str::<Value>(&text).unwrap_or_default();
        match value["date"].as_str() {
            Some(date) if date == ledger.date => {
                ledger.incomplete = value["incomplete"].as_bool().unwrap_or(false)
                    || !value["up_bytes"].is_u64()
                    || !value["down_bytes"].is_u64();
                ledger.up = value["up_bytes"].as_u64().unwrap_or(0);
                ledger.down = value["down_bytes"].as_u64().unwrap_or(0);
            }
            Some(date) if date.parse::<jiff::civil::Date>().is_ok() => {}
            _ => ledger.incomplete = true,
        }
        ledger
    }

    pub(crate) fn reading(&self) -> DayReading {
        DayReading {
            up: self.up,
            down: self.down,
            incomplete: self.incomplete,
        }
    }

    #[cfg(test)]
    fn totals(&self) -> (u64, u64) {
        (self.up, self.down)
    }

    #[cfg(test)]
    pub(crate) fn due_flush(&mut self) -> PendingFlush {
        self.last_attempt = Instant::now() - FLUSH_INTERVAL;
        self.begin_flush_if_due().expect("周期保存应开始")
    }

    #[cfg(test)]
    pub(crate) fn add(&mut self, up: u64, down: u64) {
        self.add_sample(&today(), up, down);
    }

    pub(crate) fn add_sample(&mut self, day: &str, up: u64, down: u64) {
        self.check_day();
        if day != self.date || (up == 0 && down == 0) {
            return;
        }
        self.up = self.up.saturating_add(up);
        self.down = self.down.saturating_add(down);
        self.dirty = true;
    }

    pub(crate) fn begin_flush_if_due(&mut self) -> Option<PendingFlush> {
        if !self.dirty || self.in_flight.is_some() || self.last_attempt.elapsed() < FLUSH_INTERVAL {
            return None;
        }
        let Some(path) = self.path.clone() else {
            self.dirty = false;
            self.last_attempt = Instant::now();
            return None;
        };
        let bytes = self.snapshot()?;
        let token = FlushToken {
            task: NEXT_TASK.fetch_add(1, Ordering::Relaxed),
            epoch: self.epoch,
            up: self.up,
            down: self.down,
            incomplete: self.incomplete,
        };
        self.in_flight = Some(token);
        self.last_attempt = Instant::now();
        Some(PendingFlush { token, path, bytes })
    }

    pub(crate) fn finish_background(
        &mut self,
        token: FlushToken,
        staged: io::Result<PreparedWrite>,
    ) {
        if self.in_flight != Some(token) {
            return;
        }
        self.in_flight = None;
        if token.epoch != self.epoch {
            return;
        }
        let committed = staged.and_then(PreparedWrite::commit);
        self.last_attempt = Instant::now();
        if committed.is_ok()
            && self.up == token.up
            && self.down == token.down
            && self.incomplete == token.incomplete
        {
            self.dirty = false;
        }
    }

    pub(crate) fn flush(&mut self) {
        self.check_day();
        self.epoch += 1;
        if !self.dirty {
            return;
        }
        self.last_attempt = Instant::now();
        let Some(path) = self.path.as_deref() else {
            self.dirty = false;
            return;
        };
        let Some(bytes) = self.snapshot() else {
            return;
        };
        if xrz_model::write_private(path, &bytes).is_ok() {
            self.dirty = false;
        }
    }

    fn snapshot(&self) -> Option<Vec<u8>> {
        let wire = json!({
            "date": &self.date,
            "incomplete": self.incomplete,
            "up_bytes": self.up,
            "down_bytes": self.down,
        });
        serde_json::to_vec(&wire).ok()
    }

    pub(crate) fn check_day(&mut self) -> bool {
        let date = today();
        if date == self.date {
            return false;
        }
        self.date = date;
        self.incomplete = false;
        self.up = 0;
        self.down = 0;
        self.dirty = true;
        self.epoch += 1;
        true
    }
}

pub(crate) fn today() -> String {
    crate::clock::now()
        .to_zoned(crate::clock::system_zone().clone())
        .date()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "xrz-daily-{tag}-{}-{}",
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
    fn background_write_keeps_accumulating_during_a_slow_save() {
        let dir = temp_dir("slow");
        let mut ledger = DailyTraffic::load(Some(&dir));
        ledger.add(100, 200);
        ledger.flush();
        ledger.add(10, 20);
        let pending = ledger.due_flush();
        let token = pending.token();
        ledger.add(5, 7);
        assert_eq!(ledger.totals(), (115, 227));
        ledger.last_attempt = Instant::now() - FLUSH_INTERVAL;
        assert!(
            ledger.begin_flush_if_due().is_none(),
            "同一账本只允许一个周期写入在途"
        );
        let staged = pending.stage().expect("stage");
        ledger.finish_background(token, Ok(staged));
        assert_eq!(DailyTraffic::load(Some(&dir)).totals(), (110, 220));
        assert_eq!(ledger.totals(), (115, 227));
        assert!(ledger.dirty, "保存期间新增的流量保留到下一次保存");
        assert!(ledger.begin_flush_if_due().is_none());
        ledger.last_attempt = Instant::now() - FLUSH_INTERVAL;
        let next = ledger.begin_flush_if_due().expect("下一次保存");
        let token = next.token();
        let staged = next.stage().expect("stage");
        ledger.finish_background(token, Ok(staged));
        assert!(!ledger.dirty);
        assert_eq!(DailyTraffic::load(Some(&dir)).totals(), (115, 227));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn background_write_commits_without_new_samples() {
        let dir = temp_dir("idle-commit");
        let mut ledger = DailyTraffic::load(Some(&dir));
        ledger.add(9, 11);
        let pending = ledger.due_flush();
        let token = pending.token();
        let staged = pending.stage().expect("stage");
        ledger.finish_background(token, Ok(staged));
        assert!(!ledger.dirty);
        assert!(ledger.in_flight.is_none());
        assert_eq!(DailyTraffic::load(Some(&dir)).totals(), (9, 11));
        assert!(ledger.begin_flush_if_due().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_background_write_keeps_dirty_for_the_next_cycle() {
        let dir = temp_dir("failed");
        let mut ledger = DailyTraffic::load(Some(&dir));
        ledger.add(10, 20);
        let pending = ledger.due_flush();
        let token = pending.token();
        ledger.add(3, 4);
        ledger.finish_background(token, Err(io::Error::other("boom")));
        assert!(ledger.dirty);
        assert!(ledger.in_flight.is_none());
        assert_eq!(ledger.totals(), (13, 24));
        assert_eq!(DailyTraffic::load(Some(&dir)).totals(), (0, 0));
        assert!(ledger.begin_flush_if_due().is_none(), "失败后不立即重试");
        ledger.last_attempt = Instant::now() - FLUSH_INTERVAL;
        let retry = ledger.begin_flush_if_due().expect("按节奏重试");
        let token = retry.token();
        let staged = retry.stage().expect("stage");
        ledger.finish_background(token, Ok(staged));
        assert!(!ledger.dirty);
        assert_eq!(DailyTraffic::load(Some(&dir)).totals(), (13, 24));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn terminal_flush_blocks_a_late_background_snapshot() {
        let dir = temp_dir("terminal");
        let mut ledger = DailyTraffic::load(Some(&dir));
        ledger.add(100, 200);
        ledger.flush();
        ledger.add(10, 20);
        let pending = ledger.due_flush();
        let token = pending.token();
        ledger.add(5, 5);
        ledger.flush();
        assert_eq!(DailyTraffic::load(Some(&dir)).totals(), (115, 225));
        let staged = pending.stage().expect("stage");
        ledger.finish_background(token, Ok(staged));
        assert_eq!(
            DailyTraffic::load(Some(&dir)).totals(),
            (115, 225),
            "迟到的旧快照不得覆盖最终快照"
        );
        assert!(!ledger.dirty);
        assert!(ledger.in_flight.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn day_rollover_blocks_a_late_background_snapshot() {
        let dir = temp_dir("rollover-background");
        let mut ledger = DailyTraffic::load(Some(&dir));
        ledger.add(40, 50);
        ledger.flush();
        ledger.add(1, 2);
        let pending = ledger.due_flush();
        let token = pending.token();
        ledger.date = "1999-01-02".to_owned();
        ledger.add(7, 8);
        assert_eq!(ledger.totals(), (7, 8));
        let staged = pending.stage().expect("stage");
        ledger.finish_background(token, Ok(staged));
        assert_eq!(
            DailyTraffic::load(Some(&dir)).totals(),
            (40, 50),
            "跨日后的迟到旧快照应丢弃"
        );
        assert!(ledger.dirty);
        assert!(ledger.in_flight.is_none());
        ledger.flush();
        assert_eq!(DailyTraffic::load(Some(&dir)).totals(), (7, 8));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn accumulates_and_survives_a_reload() {
        let dir = temp_dir("reload");
        let mut ledger = DailyTraffic::load(Some(&dir));
        ledger.add(1024, 2048);
        ledger.add(512, 0);
        ledger.flush();

        let mut reloaded = DailyTraffic::load(Some(&dir));
        assert_eq!(reloaded.totals(), (1536, 2048));
        reloaded.add(1, 1);
        reloaded.flush();

        let again = DailyTraffic::load(Some(&dir));
        assert_eq!(again.totals(), (1537, 2049));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn another_days_file_starts_from_zero() {
        let dir = temp_dir("rollover");
        std::fs::write(
            dir.join(DAILY_FILE),
            br#"{"date":"1999-01-01","up_bytes":999,"down_bytes":888}"#,
        )
        .expect("write");
        let mut ledger = DailyTraffic::load(Some(&dir));
        assert_eq!(ledger.totals(), (0, 0));
        ledger.add(7, 9);
        ledger.flush();
        let reloaded = DailyTraffic::load(Some(&dir));
        assert_eq!(reloaded.totals(), (7, 9));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_history_stays_incomplete_until_the_next_day() {
        let dir = temp_dir("corrupt");
        std::fs::write(dir.join(DAILY_FILE), b"not json").expect("write");
        let mut ledger = DailyTraffic::load(Some(&dir));
        assert_eq!(ledger.totals(), (0, 0));
        ledger.add(3, 4);
        ledger.flush();
        let mut reloaded = DailyTraffic::load(Some(&dir));
        assert_eq!(reloaded.totals(), (3, 4));
        assert!(reloaded.incomplete);
        reloaded.date = "1999-01-01".to_owned();
        reloaded.check_day();
        assert!(!reloaded.incomplete);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_directory_still_counts_in_memory() {
        let mut ledger = DailyTraffic::load(None);
        ledger.add(10, 20);
        ledger.flush();
        assert_eq!(ledger.totals(), (10, 20));
    }

    #[test]
    fn a_stale_day_rolls_over_to_zero_and_marks_the_file() {
        let dir = temp_dir("stale-day");
        let mut ledger = DailyTraffic::load(Some(&dir));
        ledger.add(5, 7);
        ledger.flush();
        ledger.date = "1999-01-01".to_owned();
        assert!(ledger.check_day(), "跨日应报告读数变化");
        assert_eq!(ledger.totals(), (0, 0));
        assert!(!ledger.check_day(), "同一天再次检查不报告变化");
        ledger.flush();
        assert_eq!(DailyTraffic::load(Some(&dir)).totals(), (0, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

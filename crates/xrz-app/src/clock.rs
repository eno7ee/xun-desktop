use jiff::Timestamp;
use std::time::Duration;

pub fn now() -> Timestamp {
    let millis = nsh_core::time::unix_ms();
    Timestamp::from_millisecond(millis as i64).unwrap_or(Timestamp::UNIX_EPOCH)
}

pub fn system_zone() -> &'static jiff::tz::TimeZone {
    static ZONE: std::sync::OnceLock<jiff::tz::TimeZone> = std::sync::OnceLock::new();
    ZONE.get_or_init(jiff::tz::TimeZone::system)
}

pub(crate) fn relative_time(age: Duration) -> String {
    match age.as_secs() {
        0..60 => "刚刚".to_owned(),
        seconds @ 60..3600 => format!("{} 分钟前", seconds / 60),
        seconds @ 3600..86400 => format!("{} 小时前", seconds / 3600),
        seconds => format!("{} 天前", seconds / 86400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_time_changes_units_without_assessing_freshness() {
        for (seconds, expected) in [
            (59, "刚刚"),
            (60, "1 分钟前"),
            (300, "5 分钟前"),
            (3599, "59 分钟前"),
            (3600, "1 小时前"),
            (86399, "23 小时前"),
            (86400, "1 天前"),
        ] {
            assert_eq!(relative_time(Duration::from_secs(seconds)), expected);
        }
    }

    #[test]
    fn now_is_a_real_wall_clock_reading() {
        let at = now();
        assert!(at.as_second() > 1_600_000_000, "{at} 应晚于 2020 年");
        assert!(at.as_second() < 4_000_000_000, "{at} 应早于 2096 年");
    }
}

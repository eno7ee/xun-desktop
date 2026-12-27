use jiff::Timestamp;

pub fn now() -> Timestamp {
    let millis = nsh_core::time::unix_ms();
    Timestamp::from_millisecond(millis as i64).unwrap_or(Timestamp::UNIX_EPOCH)
}

pub fn system_zone() -> &'static jiff::tz::TimeZone {
    static ZONE: std::sync::OnceLock<jiff::tz::TimeZone> = std::sync::OnceLock::new();
    ZONE.get_or_init(jiff::tz::TimeZone::system)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn now_is_a_real_wall_clock_reading() {
        let at = now();
        assert!(at.as_second() > 1_600_000_000, "{at} 应晚于 2020 年");
        assert!(at.as_second() < 4_000_000_000, "{at} 应早于 2096 年");
    }
}

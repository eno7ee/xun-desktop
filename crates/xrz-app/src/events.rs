use jiff::Timestamp;

use crate::clock;
use nsh_core::prelude::*;

pub const MAX_EVENTS: usize = 50;

pub const EVENT_TEXT_CHARS: usize = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    Info,
    Success,
    Failure,
}

impl EventKind {
    pub fn word(self) -> &'static str {
        match self {
            Self::Info => "信息",
            Self::Success => "成功",
            Self::Failure => "异常",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionEvent {
    pub id: u64,
    pub at: String,
    pub kind: EventKind,
    pub text: String,
}

#[derive(Clone, Copy)]
pub struct Events {
    entries: Signal<Vec<SessionEvent>>,
    next_id: Stored<Option<u64>>,
}

impl Events {
    pub fn new() -> Self {
        Self {
            entries: signal(Vec::new()),
            next_id: stored(Some(0)),
        }
    }

    pub fn record(&self, kind: EventKind, text: impl AsRef<str>) {
        let text = summarize(text.as_ref());
        if text.is_empty() {
            return;
        }
        let allocated = self.next_id.with(|next| match *next {
            Some(id) => {
                *next = id.checked_add(1);
                Some(id)
            }
            None => None,
        });
        let Some(id) = allocated else {
            return;
        };
        let event = SessionEvent {
            id,
            at: hms_in(clock::now(), clock::system_zone()),
            kind,
            text,
        };
        self.entries.update(|entries| append(entries, event));
    }

    pub fn list(&self) -> Signal<Vec<SessionEvent>> {
        self.entries
    }
}

impl Default for Events {
    fn default() -> Self {
        Self::new()
    }
}

fn append(entries: &mut Vec<SessionEvent>, event: SessionEvent) {
    if entries.len() >= MAX_EVENTS {
        entries.remove(0);
    }
    entries.push(event);
}

fn summarize(text: &str) -> String {
    let mut summary = String::new();
    let mut length = 0;
    let mut pending_space = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            pending_space = length > 0;
            continue;
        }
        if pending_space && length < EVENT_TEXT_CHARS {
            summary.push(' ');
            length += 1;
        }
        if length == EVENT_TEXT_CHARS {
            summary.push('…');
            break;
        }
        summary.push(ch);
        length += 1;
        pending_space = false;
    }
    summary
}

fn hms_in(at: Timestamp, zone: &jiff::tz::TimeZone) -> String {
    let local = at.to_zoned(zone.clone());
    format!(
        "{:02}:{:02}:{:02}",
        local.hour(),
        local.minute(),
        local.second()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(id: u64) -> SessionEvent {
        SessionEvent {
            id,
            at: "00:00:00".to_owned(),
            kind: EventKind::Info,
            text: id.to_string(),
        }
    }

    #[test]
    fn capacity_drops_oldest_and_keeps_the_newest() {
        let mut entries = Vec::new();
        for id in 0..MAX_EVENTS as u64 + 5 {
            append(&mut entries, event(id));
        }
        assert_eq!(entries.len(), MAX_EVENTS);
        assert_eq!(entries.first().map(|e| e.id), Some(5));
        assert_eq!(entries.last().map(|e| e.id), Some(54));
    }

    #[test]
    fn summary_collapses_whitespace_and_keeps_unicode_intact() {
        assert_eq!(summarize("已连接\n·  香港 01"), "已连接 · 香港 01");
        let long = "错".repeat(EVENT_TEXT_CHARS + 3);
        let cut = summarize(&long);
        assert_eq!(cut.chars().count(), EVENT_TEXT_CHARS + 1);
        assert!(cut.ends_with('…'));
        assert_eq!(summarize("   "), "");
        let exact = "错".repeat(EVENT_TEXT_CHARS);
        assert_eq!(summarize(&format!("{exact}\u{3000}")), exact);
        let near = "错".repeat(EVENT_TEXT_CHARS - 1);
        assert_eq!(summarize(&format!("{near}\n 😀")), format!("{near} …"));
    }

    #[test]
    fn time_is_formatted_in_the_given_zone() {
        let at = "2026-11-18T16:38:01Z".parse::<Timestamp>().unwrap();
        assert_eq!(hms_in(at, &jiff::tz::TimeZone::UTC), "16:38:01");
    }
}

use std::collections::VecDeque;
use std::sync::Mutex;

pub const STDERR_PREFIX: &str = "[stderr] ";

pub const DEFAULT_CAPACITY: usize = 5000;

#[derive(Debug)]
pub struct LogRing {
    inner: Mutex<Inner>,
}

#[derive(Debug)]
struct Inner {
    lines: VecDeque<String>,
    capacity: usize,
    dropped: u64,
}

#[derive(Debug, Clone)]
pub struct LogSnapshot {
    pub lines: Vec<String>,
    pub capacity: usize,
    pub dropped: u64,
}

impl LogSnapshot {
    pub fn tail(&self, n: usize) -> &[String] {
        let start = self.lines.len().saturating_sub(n);
        &self.lines[start..]
    }
}

#[derive(Debug, Clone)]
pub struct LogBatch {
    pub lines: Vec<String>,
    pub next_cursor: u64,
    pub dropped_total: u64,
}

impl LogRing {
    pub fn new(capacity: usize) -> Self {
        assert!(capacity > 0, "LogRing capacity must be positive");
        Self {
            inner: Mutex::new(Inner {
                lines: VecDeque::with_capacity(capacity),
                capacity,
                dropped: 0,
            }),
        }
    }

    pub fn push(&self, line: impl Into<String>) {
        let mut inner = self.inner.lock().expect("LogRing mutex poisoned");
        if inner.lines.len() == inner.capacity {
            inner.lines.pop_front();
            inner.dropped += 1;
        }
        inner.lines.push_back(line.into());
    }

    pub fn snapshot(&self) -> LogSnapshot {
        let inner = self.inner.lock().expect("LogRing mutex poisoned");
        LogSnapshot {
            lines: inner.lines.iter().cloned().collect(),
            capacity: inner.capacity,
            dropped: inner.dropped,
        }
    }

    pub fn total_pushed(&self) -> u64 {
        let inner = self.inner.lock().expect("LogRing mutex poisoned");
        inner.dropped + inner.lines.len() as u64
    }

    pub fn snapshot_tail(&self, limit: usize) -> LogBatch {
        let inner = self.inner.lock().expect("LogRing mutex poisoned");
        let len = inner.lines.len();
        LogBatch {
            lines: inner
                .lines
                .range(len.saturating_sub(limit)..)
                .cloned()
                .collect(),
            next_cursor: inner.dropped + len as u64,
            dropped_total: inner.dropped,
        }
    }

    pub fn snapshot_since(&self, cursor: u64) -> LogBatch {
        let inner = self.inner.lock().expect("LogRing mutex poisoned");
        let total = inner.dropped + inner.lines.len() as u64;
        let oldest = inner.dropped;
        let start = cursor.max(oldest).saturating_sub(oldest) as usize;
        let start = start.min(inner.lines.len());
        let lines: Vec<String> = inner.lines.iter().skip(start).cloned().collect();
        LogBatch {
            lines,
            next_cursor: total,
            dropped_total: inner.dropped,
        }
    }
}

impl Default for LogRing {
    fn default() -> Self {
        Self::new(DEFAULT_CAPACITY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;
    use std::vec;

    #[test]
    fn rotates_and_counts_dropped() {
        let ring = LogRing::new(3);
        for i in 0..5 {
            ring.push(format!("line-{i}"));
        }
        let snap = ring.snapshot();
        assert_eq!(snap.lines, vec!["line-2", "line-3", "line-4"]);
        assert_eq!(snap.dropped, 2);
        assert_eq!(snap.capacity, 3);
    }

    #[test]
    fn snapshot_is_independent_copy() {
        let ring = LogRing::new(4);
        ring.push("a");
        let snap = ring.snapshot();
        ring.push("b");
        assert_eq!(snap.lines.len(), 1);
        assert_eq!(ring.snapshot().lines.len(), 2);
    }

    #[test]
    fn tail_returns_at_most_n_lines() {
        let ring = LogRing::new(10);
        for i in 0..6 {
            ring.push(format!("l{i}"));
        }
        let snap = ring.snapshot();
        assert_eq!(snap.tail(2), ["l4", "l5"]);
        assert_eq!(snap.tail(100).len(), 6);
        assert_eq!(snap.tail(0).len(), 0);
    }

    #[test]
    fn bounded_tail_and_cursor_describe_the_same_ring_position() {
        let ring = LogRing::new(3);
        for line in ["a", "b", "c", "d"] {
            ring.push(line);
        }
        assert!(ring.snapshot_tail(0).lines.is_empty());
        assert_eq!(ring.snapshot_tail(usize::MAX).lines, ["b", "c", "d"]);
        let tail = ring.snapshot_tail(2);
        ring.push("e");
        assert_eq!(tail.lines, ["c", "d"]);
        assert_eq!(tail.dropped_total, 1);
        assert_eq!(ring.snapshot_since(tail.next_cursor).lines, ["e"]);
    }

    #[test]
    fn snapshot_since_returns_only_new_lines() {
        let ring = LogRing::new(100);
        ring.push("a");
        ring.push("b");
        let batch = ring.snapshot_since(0);
        assert_eq!(batch.lines, ["a", "b"]);
        assert_eq!(batch.next_cursor, 2);

        ring.push("c");
        let batch = ring.snapshot_since(batch.next_cursor);
        assert_eq!(batch.lines, ["c"]);
        assert_eq!(batch.next_cursor, 3);

        let batch = ring.snapshot_since(batch.next_cursor);
        assert!(batch.lines.is_empty());
        assert_eq!(batch.dropped_total, 0);
    }

    #[test]
    fn snapshot_since_survives_cursor_in_dropped_region() {
        let ring = LogRing::new(3);
        for i in 0..5 {
            ring.push(format!("l{i}"));
        }
        let batch = ring.snapshot_since(0);
        assert_eq!(batch.lines, ["l2", "l3", "l4"]);
        assert_eq!(batch.dropped_total, 2);
        assert_eq!(batch.next_cursor, 5);
    }

    #[test]
    fn concurrent_pushes_never_exceed_capacity() {
        let ring = Arc::new(LogRing::new(16));
        let mut handles = vec::Vec::new();
        for t in 0..8 {
            let ring = Arc::clone(&ring);
            handles.push(thread::spawn(move || {
                for i in 0..100 {
                    ring.push(format!("t{t}-{i}"));
                }
            }));
        }
        for h in handles {
            h.join().expect("writer thread panicked");
        }
        let snap = ring.snapshot();
        assert_eq!(snap.lines.len(), 16);
        assert_eq!(snap.dropped, 800 - 16);
        let ring = Arc::try_unwrap(ring).expect("all writers joined");
        let _ = ring;
    }
}

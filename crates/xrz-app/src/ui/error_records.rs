const MAX_ENTRIES: usize = 100;
const MAX_TEXT_BYTES: usize = 1024 * 1024;

pub(super) type RecordId = u64;

pub(super) struct ErrorRecord {
    pub(super) id: RecordId,
    pub(super) title: String,
    pub(super) detail: String,
    pub(super) count: u64,
    pub(super) viewed: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum RecordOutcome {
    Added(RecordId),
    Merged(RecordId),
    NotSaved,
}

pub(super) struct RecordStore {
    entries: Vec<ErrorRecord>,
    text_bytes: usize,
    next_id: Option<RecordId>,
    overflow: bool,
}

impl RecordStore {
    pub(super) fn new() -> Self {
        Self {
            entries: Vec::new(),
            text_bytes: 0,
            next_id: Some(0),
            overflow: false,
        }
    }

    pub(super) fn record(&mut self, title: String, detail: String) -> RecordOutcome {
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|entry| entry.title == title && entry.detail == detail)
        {
            entry.count = entry.count.saturating_add(1);
            entry.viewed = false;
            return RecordOutcome::Merged(entry.id);
        }

        let Some(bytes) = title.len().checked_add(detail.len()) else {
            self.overflow = true;
            return RecordOutcome::NotSaved;
        };
        let Some(id) = self.next_id else {
            self.overflow = true;
            return RecordOutcome::NotSaved;
        };
        if bytes > MAX_TEXT_BYTES {
            self.overflow = true;
            return RecordOutcome::NotSaved;
        }

        let mut remaining_count = self.entries.len();
        let mut remaining_bytes = self.text_bytes;
        let mut reclaim_count = 0;
        for entry in self.entries.iter().filter(|entry| entry.viewed) {
            if remaining_count < MAX_ENTRIES && remaining_bytes <= MAX_TEXT_BYTES - bytes {
                break;
            }
            remaining_count -= 1;
            remaining_bytes -= entry.title.len() + entry.detail.len();
            reclaim_count += 1;
        }
        if remaining_count >= MAX_ENTRIES || remaining_bytes > MAX_TEXT_BYTES - bytes {
            self.overflow = true;
            return RecordOutcome::NotSaved;
        }

        self.entries.retain(|entry| {
            if entry.viewed && reclaim_count > 0 {
                reclaim_count -= 1;
                false
            } else {
                true
            }
        });
        self.text_bytes = remaining_bytes + bytes;
        self.next_id = id.checked_add(1);
        self.entries.push(ErrorRecord {
            id,
            title: title.as_str().to_owned(),
            detail: detail.as_str().to_owned(),
            count: 1,
            viewed: false,
        });
        RecordOutcome::Added(id)
    }

    pub(super) fn entries(&self) -> &[ErrorRecord] {
        &self.entries
    }

    fn matches_snapshot(&self, id: RecordId, count: u64) -> bool {
        count != u64::MAX && self.entries.iter().any(|e| e.id == id && e.count == count)
    }

    pub(super) fn mark_viewed_if_current(&mut self, id: RecordId, count: u64) -> bool {
        self.matches_snapshot(id, count) && self.mark_viewed(id)
    }

    pub(super) fn remove_if_current(&mut self, id: RecordId, count: u64) -> bool {
        self.matches_snapshot(id, count) && self.remove(id)
    }

    fn mark_viewed(&mut self, id: RecordId) -> bool {
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) {
            entry.viewed = true;
            true
        } else {
            false
        }
    }

    fn remove(&mut self, id: RecordId) -> bool {
        if let Some(index) = self.entries.iter().position(|entry| entry.id == id) {
            let entry = self.entries.remove(index);
            self.text_bytes -= entry.title.len() + entry.detail.len();
            true
        } else {
            false
        }
    }

    pub(super) fn clear_viewed(&mut self) -> usize {
        let before = self.entries.len();
        self.entries.retain(|entry| {
            if entry.viewed {
                self.text_bytes -= entry.title.len() + entry.detail.len();
                false
            } else {
                true
            }
        });
        before - self.entries.len()
    }

    pub(super) fn overflow(&self) -> bool {
        self.overflow
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(store: &mut RecordStore, title: &str, detail: &str) -> RecordId {
        match store.record(title.into(), detail.into()) {
            RecordOutcome::Added(id) => id,
            _ => panic!("expected a new record"),
        }
    }

    #[test]
    fn count_limit_preserves_unviewed_and_overflow_is_sticky() {
        let mut store = RecordStore::new();
        for i in 0..MAX_ENTRIES {
            add(&mut store, &i.to_string(), "detail");
        }
        assert_eq!(store.entries().len(), MAX_ENTRIES);
        assert_eq!(
            store.record("extra".into(), "detail".into()),
            RecordOutcome::NotSaved
        );
        assert!(store.overflow());
        assert_eq!(store.entries().len(), MAX_ENTRIES);
        assert!(store.entries().iter().all(|entry| !entry.viewed));
        let id = store.entries()[0].id;
        assert!(store.remove(id));
        add(&mut store, "extra", "detail");
        assert!(store.overflow());
    }

    #[test]
    fn byte_limit_counts_utf8_title_and_detail_without_truncation() {
        let mut store = RecordStore::new();
        let detail = "a".repeat(MAX_TEXT_BYTES - "错".len());
        let id = add(&mut store, "错", &detail);
        assert_eq!(store.entries()[0].detail, detail);
        assert_eq!(store.text_bytes, MAX_TEXT_BYTES);
        assert_eq!(store.record("a".into(), "".into()), RecordOutcome::NotSaved);
        assert!(store.mark_viewed(id));
        add(&mut store, "a", "");
        assert_eq!(store.text_bytes, 1);
        assert_eq!(store.entries().len(), 1);
    }

    #[test]
    fn stored_text_does_not_keep_excess_input_capacity() {
        let mut store = RecordStore::new();
        let title = String::with_capacity(MAX_TEXT_BYTES * 2);
        let detail = String::with_capacity(MAX_TEXT_BYTES * 2);
        assert!(matches!(
            store.record(title, detail),
            RecordOutcome::Added(_)
        ));
        let entry = &store.entries()[0];
        assert_eq!(entry.title, "");
        assert_eq!(entry.title.capacity(), 0);
        assert_eq!(entry.detail, "");
        assert_eq!(entry.detail.capacity(), 0);
        assert_eq!(store.text_bytes, 0);

        let mut detail = String::with_capacity(MAX_TEXT_BYTES * 2);
        detail.push_str("详情");
        assert!(matches!(
            store.record("标题".into(), detail),
            RecordOutcome::Added(_)
        ));
        let entry = &store.entries()[1];
        assert_eq!(entry.detail, "详情");
        assert_eq!(entry.detail.capacity(), entry.detail.len());
        assert_eq!(store.text_bytes, entry.title.len() + entry.detail.len());
    }

    #[test]
    fn oversized_record_does_not_evict_viewed_records() {
        let mut store = RecordStore::new();
        let id = add(&mut store, "old", "detail");
        assert!(store.mark_viewed(id));
        assert_eq!(
            store.record("".into(), "界".repeat(MAX_TEXT_BYTES / 3 + 1)),
            RecordOutcome::NotSaved
        );
        assert!(store.overflow());
        assert_eq!(store.entries().len(), 1);
        assert_eq!(store.entries()[0].id, id);
    }

    #[test]
    fn duplicates_require_full_match_and_become_unviewed() {
        let mut store = RecordStore::new();
        let id = add(&mut store, "title", "detail");
        assert!(store.mark_viewed(id));
        assert_eq!(
            store.record("title".into(), "detail".into()),
            RecordOutcome::Merged(id)
        );
        assert_eq!(store.entries()[0].count, 2);
        assert!(!store.entries()[0].viewed);
        add(&mut store, "title", "different");
        add(&mut store, "different", "detail");
        assert_eq!(store.entries().len(), 3);
        store.entries[0].count = u64::MAX;
        assert_eq!(
            store.record("title".into(), "detail".into()),
            RecordOutcome::Merged(id)
        );
        assert_eq!(store.entries()[0].count, u64::MAX);
    }

    #[test]
    fn recurrence_during_remove_confirmation_keeps_new_occurrence() {
        let mut store = RecordStore::new();
        let id = add(&mut store, "title", "detail");
        let confirmed_count = store.entries()[0].count;
        assert_eq!(
            store.record("title".into(), "detail".into()),
            RecordOutcome::Merged(id)
        );
        assert!(!store.remove_if_current(id, confirmed_count));
        assert_eq!(store.entries()[0].count, 2);
        assert!(!store.entries()[0].viewed);
        assert!(store.remove_if_current(id, 2));
    }

    #[test]
    fn explicit_view_confirmation_allows_capacity_reclamation_but_recurrence_protects_record() {
        let mut store = RecordStore::new();
        let id = add(&mut store, "title", "detail");
        assert!(store.mark_viewed_if_current(id, 1));
        assert_eq!(
            store.record("title".into(), "detail".into()),
            RecordOutcome::Merged(id)
        );
        assert!(!store.mark_viewed_if_current(id, 1));
        for i in 1..MAX_ENTRIES {
            add(&mut store, &i.to_string(), "detail");
        }
        assert_eq!(
            store.record("extra".into(), "detail".into()),
            RecordOutcome::NotSaved
        );
        assert!(store.mark_viewed_if_current(id, 2));
        add(&mut store, "extra", "detail");
        assert!(store.entries().iter().all(|entry| entry.id != id));
    }

    #[test]
    fn stale_or_saturated_snapshots_cannot_confirm_or_remove() {
        let mut store = RecordStore::new();
        let id = add(&mut store, "title", "detail");
        assert_eq!(
            store.record("title".into(), "detail".into()),
            RecordOutcome::Merged(id)
        );
        assert!(!store.mark_viewed_if_current(id, 1));
        assert!(!store.remove_if_current(id, 1));
        assert!(store.mark_viewed_if_current(id, 2));
        assert!(store.entries()[0].viewed);
        store.entries[0].count = u64::MAX;
        store.record("title".into(), "detail".into());
        assert!(!store.entries()[0].viewed);
        assert!(!store.mark_viewed_if_current(id, u64::MAX));
        assert!(!store.remove_if_current(id, u64::MAX));
        assert_eq!(store.entries().len(), 1);
    }

    #[test]
    fn reclaims_oldest_viewed_only_when_it_can_fit() {
        let mut store = RecordStore::new();
        let first = add(&mut store, "first", "");
        let unviewed = add(&mut store, "unviewed", &"x".repeat(MAX_TEXT_BYTES - 20));
        let last = add(&mut store, "last", "");
        assert!(store.mark_viewed(first));
        assert!(store.mark_viewed(last));
        assert_eq!(
            store.record("too large".into(), "x".repeat(20)),
            RecordOutcome::NotSaved
        );
        assert_eq!(store.entries().len(), 3);
        let new = add(&mut store, "new", &"x".repeat(4));
        assert_eq!(
            store
                .entries()
                .iter()
                .map(|entry| entry.id)
                .collect::<Vec<_>>(),
            vec![unviewed, last, new]
        );
    }

    #[test]
    fn explicit_cleanup_updates_accounting_and_handles_missing_ids() {
        let mut store = RecordStore::new();
        let first = add(&mut store, "first", "detail");
        let second = add(&mut store, "second", "detail");
        assert!(!store.mark_viewed(999));
        assert!(!store.remove(999));
        assert!(store.mark_viewed(first));
        assert_eq!(store.clear_viewed(), 1);
        assert_eq!(store.clear_viewed(), 0);
        assert_eq!(store.text_bytes, "second".len() + "detail".len());
        assert!(store.remove(second));
        assert_eq!(store.text_bytes, 0);
        assert!(store.entries().is_empty());
    }

    #[test]
    fn id_exhaustion_does_not_reuse_ids_or_evict_records() {
        let mut store = RecordStore::new();
        store.next_id = Some(u64::MAX);
        let id = add(&mut store, "last", "detail");
        assert_eq!(id, u64::MAX);
        assert!(store.mark_viewed(id));
        assert_eq!(
            store.record("new".into(), "detail".into()),
            RecordOutcome::NotSaved
        );
        assert_eq!(store.entries().len(), 1);
        assert!(store.overflow());
        assert_eq!(
            store.record("last".into(), "detail".into()),
            RecordOutcome::Merged(id)
        );
    }
}

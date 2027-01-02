use super::{
    DataStore, DnsDialog, RoutingDraft, RoutingPrefs, change_summary, dns_settings::HostDialog,
    editor::RuleDialog, rule_io::TransferState,
};
use nsh_core::prelude::*;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Pending {
    Rule,
    Server,
    Host,
    Import,
}

#[derive(Clone, Copy)]
pub(super) struct Forms {
    pub(super) rule: RuleDialog,
    pub(super) server: DnsDialog,
    pub(super) host: HostDialog,
    pub(super) transfer: TransferState,
    pub(super) details: Signal<bool>,
    pub(super) preview: Signal<bool>,
    pub(super) paused: Signal<Option<Pending>>,
}

impl Forms {
    pub(super) fn new(rules: Signal<RoutingPrefs>) -> Self {
        Self {
            rule: RuleDialog::new(rules),
            server: DnsDialog {
                open: signal(false),
                editing: signal(None),
                address: signal(String::new()),
                domains: signal(String::new()),
                skip_fallback: signal(false),
                submitted: signal(false),
                initial: stored(Default::default()),
            },
            host: HostDialog::new(),
            transfer: TransferState::new(rules),
            details: signal(false),
            preview: signal(false),
            paused: signal(None),
        }
    }

    pub(super) fn busy(self) -> bool {
        self.paused.get_untracked().is_some()
            || self.dialogs().iter().any(|open| open.get_untracked())
    }

    fn dialogs(self) -> [Signal<bool>; 7] {
        [
            self.rule.open,
            self.server.open,
            self.host.open,
            self.transfer.import_open,
            self.transfer.export_open,
            self.details,
            self.preview,
        ]
    }

    fn edited(self) -> Option<Pending> {
        if self.rule.open.get() && self.rule.changed() {
            Some(Pending::Rule)
        } else if self.server.open.get() && self.server.input() != self.server.initial.get() {
            Some(Pending::Server)
        } else if self.host.open.get() && self.host.changed() {
            Some(Pending::Host)
        } else if self.transfer.import_open.get() && self.transfer.has_input() {
            Some(Pending::Import)
        } else {
            None
        }
    }

    pub(super) fn has_input(self) -> bool {
        self.paused.get().is_some() || self.edited().is_some()
    }

    pub(super) fn suspend(self) {
        self.transfer.invalidate_import();
        if let Some(kind) = untracked(|| self.edited()) {
            self.paused.set(Some(kind));
        }
        for open in self.dialogs() {
            open.set(false);
        }
    }

    fn resume(self, kind: Pending) {
        if self.paused.get_untracked() != Some(kind) {
            return;
        }
        self.paused.set(None);
        match kind {
            Pending::Rule => self.rule.open,
            Pending::Server => self.server.open,
            Pending::Host => self.host.open,
            Pending::Import => self.transfer.import_open,
        }
        .set(true);
    }
}

pub(super) fn resume_panel(draft: RoutingDraft, kind: Pending) -> AnyElement {
    let data = use_context::<DataStore>().expect("DataStore");
    let label = match kind {
        Pending::Rule => "分流规则",
        Pending::Server => "DNS 服务器",
        Pending::Host => "Hosts 映射",
        Pending::Import => "规则导入",
    };
    view()
        .test_id("routing-pending-form")
        .items_start()
        .gap_3()
        .child(crate::ui::meta_text(format!(
            "{label}有未提交的输入。继续编辑后可加入草稿或取消。"
        )))
        .child(dynamic(move || {
            let saved = data.settings();
            if !draft.config_changed(&saved) {
                return view().hidden().into_element();
            }
            let summary = change_summary(&saved, &draft.rules.get(), &draft.dns.get());
            crate::ui::meta_text(format!("草稿未保存 · {summary}")).into_element()
        }))
        .child(crate::ui::default_button(
            "继续编辑",
            || true,
            move || draft.forms.get().resume(kind),
        ))
        .into_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings_window::routing::{DnsServer, dns_settings, open_dns_editor};
    use nsh_core::element::reactive::Runtime;

    #[test]
    fn suspending_an_existing_server_preserves_only_actual_edits() {
        let runtime = Runtime::default();
        let _entered = runtime.enter();
        let forms = Forms::new(signal(RoutingPrefs::default()));
        let state = stored(forms);
        let server = open_dns_editor(state);
        let host = dns_settings::open_host_editor(state);
        let entry = DnsServer {
            address: "udp://192.0.2.1:53".into(),
            domains: vec!["example.test".into()],
            skip_fallback: true,
        };
        server(Some((2, entry.clone())));
        assert!(!forms.has_input());
        forms.suspend();
        assert!(!forms.busy());

        server(Some((2, entry)));
        forms.server.skip_fallback.set(false);
        assert!(forms.has_input());
        host(None);
        assert!(!forms.host.open.get());
        forms.suspend();
        forms.suspend();
        assert!(forms.has_input());
        assert!(!forms.dialogs().iter().any(|open| open.get()));
        server(None);
        assert!(!forms.server.open.get());
        forms.resume(Pending::Server);
        assert!(forms.server.open.get());
        assert_eq!(forms.server.editing.get(), Some(2));
        assert!(!forms.server.skip_fallback.get());
        forms.server.skip_fallback.set(true);
        assert!(!forms.has_input());
        forms.suspend();
        assert!(!forms.busy());
    }
}

use crate::session::PortIssue;
use nsh_core::prelude::*;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum SettingsSection {
    #[default]
    General,
    Network,
    Kernel,
    Routing,
    Diagnostics,
    About,
}

impl SettingsSection {
    pub fn label(self) -> &'static str {
        match self {
            Self::General => "常规",
            Self::Network => "网络",
            Self::Kernel => "内核",
            Self::Routing => "分流",
            Self::Diagnostics => "诊断",
            Self::About => "关于",
        }
    }
}

#[derive(Clone, Copy)]
pub struct Nav {
    sharing: Signal<bool>,
    quick_switch: Signal<bool>,
    settings_open: Signal<bool>,
    port_issue: Signal<Option<PortIssue>>,
    rule_node: Signal<Option<String>>,
    pending_section: Signal<Option<SettingsSection>>,
    logs_requested: Signal<bool>,
    last_section: Signal<SettingsSection>,
}

impl Default for Nav {
    fn default() -> Self {
        Self::new()
    }
}

impl Nav {
    pub fn new() -> Self {
        Self {
            sharing: signal(false),
            quick_switch: signal(false),
            settings_open: signal(false),
            port_issue: signal(None),
            rule_node: signal(None),
            pending_section: signal(None),
            logs_requested: signal(false),
            last_section: signal(SettingsSection::General),
        }
    }

    pub(crate) fn sharing(self) -> bool {
        self.sharing.get()
    }

    pub(crate) fn set_sharing(self, enabled: bool) {
        if !enabled || !self.settings_open.get_untracked() {
            self.quick_switch.set(false);
            if enabled {
                self.rule_node.set(None);
            }
            self.sharing.set(enabled);
        }
    }

    pub fn request_quick_switch(&self) {
        if !self.sharing() {
            self.quick_switch.set(true);
        }
    }

    pub fn take_quick_switch(&self) -> bool {
        if self.quick_switch.get() {
            self.quick_switch.set(false);
            true
        } else {
            false
        }
    }

    pub(crate) fn settings_open(&self) -> Signal<bool> {
        self.settings_open
    }

    pub(crate) fn sync_settings_open(&self, open: bool) {
        if !open {
            self.port_issue.set(None);
            self.rule_node.set(None);
        }
        self.settings_open
            .set(open && !self.sharing.get_untracked());
    }

    pub fn open_settings(&self) {
        self.sync_settings_open(true);
    }

    pub fn open_settings_at(&self, section: SettingsSection) {
        if self.sharing() {
            return;
        }
        if section != SettingsSection::Routing {
            self.rule_node.set(None);
        }
        self.logs_requested.set(false);
        self.pending_section.set(Some(section));
        self.sync_settings_open(true);
    }

    pub(crate) fn open_logs(self) {
        if !self.sharing() {
            self.logs_requested.set(true);
            self.rule_node.set(None);
            self.pending_section.set(Some(SettingsSection::Diagnostics));
            self.sync_settings_open(true);
        }
    }

    pub(crate) fn logs_requested(self) -> bool {
        self.logs_requested.get_untracked()
    }

    pub(crate) fn repair_port(self, issue: PortIssue) {
        if !self.sharing() {
            self.rule_node.set(None);
            self.port_issue.set(Some(issue));
            self.open_settings_at(SettingsSection::Network);
        }
    }

    pub(crate) fn take_port_issue(self) -> Option<PortIssue> {
        let issue = self.port_issue.get()?;
        self.port_issue.set(None);
        Some(issue)
    }

    pub(crate) fn rule_for_node(self, node_id: String) {
        if !self.sharing() {
            self.port_issue.set(None);
            self.rule_node.set(Some(node_id));
            self.open_settings_at(SettingsSection::Routing);
        }
    }

    pub(crate) fn take_rule_node(self) -> Option<String> {
        let node = self.rule_node.get()?;
        self.rule_node.set(None);
        Some(node)
    }

    pub fn close_settings(&self) {
        self.sync_settings_open(false);
    }

    pub fn take_pending_section(&self) -> Option<SettingsSection> {
        let pending = self.pending_section.get();
        if pending.is_some() {
            self.pending_section.set(None);
        }
        pending
    }

    pub fn last_settings_section(&self) -> SettingsSection {
        self.last_section.get()
    }

    pub fn visit_settings_section(&self, section: SettingsSection) {
        self.last_section.set(section);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_base::button;
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;
    use std::time::Duration;

    type TestResult = Result<(), String>;

    fn nav_app() -> Result<Headless, String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<NavFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("开关：关", Duration::from_secs(10))?;
        Ok(app)
    }

    fn action(label: &'static str, on_press: impl Fn() + 'static) -> impl IntoElement {
        button().on_press(on_press).child(text(label))
    }

    #[component]
    fn NavFixture() -> impl IntoElement {
        let nav = Nav::new();
        let taken = signal(String::from("落点：无"));
        view()
            .flex_col()
            .gap_1()
            .child(action("开设置", move || nav.open_settings()))
            .child(action("落点网络", move || {
                nav.open_settings_at(SettingsSection::Network)
            }))
            .child(action("落点诊断", move || {
                nav.open_settings_at(SettingsSection::Diagnostics)
            }))
            .child(action("关设置", move || nav.close_settings()))
            .child(action("外关窗口", move || {
                nav.sync_settings_open(false)
            }))
            .child(action("外开窗口", move || nav.sync_settings_open(true)))
            .child(action("停到关于", move || {
                nav.visit_settings_section(SettingsSection::About)
            }))
            .child(action("取落点", move || {
                if let Some(target) = nav.take_pending_section() {
                    nav.visit_settings_section(target);
                    taken.set(format!("落点：{target:?}"));
                } else {
                    taken.set(String::from("落点：无"));
                }
            }))
            .child(text(move || {
                format!(
                    "开关：{}",
                    if nav.settings_open().get() {
                        "开"
                    } else {
                        "关"
                    }
                )
            }))
            .child(text(move || {
                format!("停留：{:?}", nav.last_settings_section())
            }))
            .child(text(move || taken.get()))
    }

    #[test]
    fn opens_and_closes_settings_round_trip() -> TestResult {
        let mut app = nav_app()?;
        app.wait_for_within("开关：关", Duration::from_secs(10))?;
        app.wait_for_within("停留：General", Duration::from_secs(10))?;
        app.press("role:button[开设置]")?;
        app.wait_for_within("开关：开", Duration::from_secs(10))?;
        app.press("role:button[关设置]")?;
        app.wait_for_within("开关：关", Duration::from_secs(10))?;
        Ok(())
    }

    #[test]
    fn user_close_writes_back_and_reopen_works() -> TestResult {
        let mut app = nav_app()?;
        app.press("role:button[开设置]")?;
        app.wait_for_within("开关：开", Duration::from_secs(10))?;
        app.press("role:button[外关窗口]")?;
        app.wait_for_within("开关：关", Duration::from_secs(10))?;
        app.press("role:button[开设置]")?;
        app.wait_for_within("开关：开", Duration::from_secs(10))?;
        Ok(())
    }

    #[test]
    fn sync_open_true_opens_from_closed() -> TestResult {
        let mut app = nav_app()?;
        app.wait_for_within("开关：关", Duration::from_secs(10))?;
        app.press("role:button[外开窗口]")?;
        app.wait_for_within("开关：开", Duration::from_secs(10))?;
        Ok(())
    }

    #[test]
    fn pending_section_is_consumed_once() -> TestResult {
        let mut app = nav_app()?;
        app.press("role:button[落点诊断]")?;
        app.wait_for_within("开关：开", Duration::from_secs(10))?;
        app.press("role:button[取落点]")?;
        app.wait_for_within("落点：Diagnostics", Duration::from_secs(10))?;
        app.wait_for_within("停留：Diagnostics", Duration::from_secs(10))?;
        app.press("role:button[取落点]")?;
        app.wait_for_within("落点：无", Duration::from_secs(10))?;
        Ok(())
    }

    #[test]
    fn relanding_while_open_overwrites_pending() -> TestResult {
        let mut app = nav_app()?;
        app.press("role:button[落点网络]")?;
        app.press("role:button[取落点]")?;
        app.wait_for_within("落点：Network", Duration::from_secs(10))?;
        app.press("role:button[落点诊断]")?;
        app.press("role:button[取落点]")?;
        app.wait_for_within("落点：Diagnostics", Duration::from_secs(10))?;
        Ok(())
    }

    #[test]
    fn visited_section_becomes_the_return_point() -> TestResult {
        let mut app = nav_app()?;
        app.press("role:button[停到关于]")?;
        app.wait_for_within("停留：About", Duration::from_secs(10))?;
        app.press("role:button[落点网络]")?;
        app.press("role:button[取落点]")?;
        app.wait_for_within("停留：Network", Duration::from_secs(10))?;
        Ok(())
    }
}

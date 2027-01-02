mod advanced;
mod dns_diag;
mod dns_settings;
mod editor;
mod evidence;
mod explain;
mod forms;
mod history;
mod navigator;
mod node_picker;
mod presets;
mod report;
mod rule_io;
mod save;

use editor::{rule_dialog, rule_dialog_state};
use forms::Forms;
use presets::preset_block;
use save::{change_summary, save_actions};

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use nsh_base::{menu_item, theme};
use nsh_core::prelude::*;
use xrz_model::routing::parse_domain_list;
use xrz_model::{
    DnsPrefs, DnsServer, GeoAssets, QueryStrategy, RoutingPrefs, RoutingRule, RuleAction,
};

use crate::data::DataStore;
use crate::nav::Nav;
use crate::session::KernelSession;
use crate::switch::SwitchFlow;
use crate::ui::{
    IconName, Toasts, Typography, compact_button, destructive_color, dropdown_menu, keyboard_focus,
    menu_action, menu_item_surface, micro_label_zh, mono_family, preference_switch,
    preference_switch_dynamic, primary_button_dynamic, radius_tile, row_menu_trigger,
    success_color, warning_color,
};

use super::shared::{SaveError, save_bar_with_summary, setting_card};

type EditDns = Rc<dyn Fn(Option<(usize, DnsServer)>)>;

const TAB_RULES: &str = "规则";
const TAB_EXPLAIN: &str = "分流试算";
const TAB_DNS: &str = "DNS";

const SNIFFING_SCOPE: &str = "仅在本机 SOCKS TCP 和 HTTP CONNECT 隧道中识别 HTTP/TLS 供分流，不解密载荷，调试日志可能含域名。";
const SNIFFING_DETAILS: &str = "整个规则档共用此设置。UDP 和普通 HTTP 代理请求不走嗅探。内核只读取连接开始时的 HTTP 或 TLS 元数据，不记录载荷，不改写拨号目标（routeOnly: true）。";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum RoutingTab {
    #[default]
    Rules,
    Explain,
    Dns,
    Resolve,
}

use RoutingTab as Tab;

enum RuleSeed {
    New,
    Edit(RoutingRule),
    Copy(RoutingRule),
    PrefillProxy(String),
}

fn outlet_display_name(node: &xrz_model::Node) -> &str {
    node.name.trim()
}

fn format_outlet(index: usize, node: &xrz_model::Node, private: bool, duplicated: bool) -> String {
    if private {
        return format!("节点 {:02}", index + 1);
    }
    let name = outlet_display_name(node);
    if name.is_empty() {
        return format!("节点 {:02}", index + 1);
    }
    if duplicated {
        format!("{name} · 节点 {:02}", index + 1)
    } else {
        name.to_owned()
    }
}

pub(super) fn outlet_label(nodes: &[xrz_model::Node], id: &str, private: bool) -> String {
    let Some((index, node)) = nodes.iter().enumerate().find(|(_, node)| node.id == id) else {
        return "节点已丢失".to_owned();
    };
    let name = outlet_display_name(node);
    let duplicated = !private
        && !name.is_empty()
        && nodes
            .iter()
            .filter(|other| outlet_display_name(other) == name)
            .count()
            > 1;
    format_outlet(index, node, private, duplicated)
}

pub(super) fn outlet_labels(nodes: &[xrz_model::Node], private: bool) -> Vec<String> {
    if private {
        return nodes
            .iter()
            .enumerate()
            .map(|(index, node)| format_outlet(index, node, true, false))
            .collect();
    }
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for node in nodes {
        let name = outlet_display_name(node);
        if !name.is_empty() {
            *counts.entry(name).or_insert(0) += 1;
        }
    }
    nodes
        .iter()
        .enumerate()
        .map(|(index, node)| {
            let name = outlet_display_name(node);
            let duplicated = !name.is_empty() && counts.get(name).copied().unwrap_or(0) > 1;
            format_outlet(index, node, false, duplicated)
        })
        .collect()
}

fn fixed_node_missing(nodes: &[xrz_model::Node], id: &str) -> bool {
    !nodes.iter().any(|node| node.id == id)
}

fn rule_title(rule: &RoutingRule) -> String {
    if !rule.pattern.trim().is_empty() {
        return rule.pattern.clone();
    }
    match (
        advanced::conditions_count(&rule.conditions),
        rule.conditions.protocol,
    ) {
        (1, Some(protocol)) => format!("仅协议 · {}", advanced::protocol_label(protocol)),
        (0, _) => "无匹配内容".to_owned(),
        _ => advanced::conditions_summary(&rule.conditions),
    }
}

#[derive(Clone, Copy)]
pub(super) struct RoutingDraft {
    geo_revision: Memo<Option<u64>>,
    unverified: Signal<bool>,
    rules: Signal<RoutingPrefs>,
    dns: Signal<DnsPrefs>,
    tab: Signal<Tab>,
    save_error: Signal<Option<String>>,
    explain: explain::Panel,
    dns_diag: dns_diag::Panel,
    forms: Stored<Forms>,
}

pub(super) fn routing_matches(draft: &RoutingPrefs, saved: &RoutingPrefs) -> bool {
    if draft.mode == saved.mode {
        return draft == saved;
    }
    let mut normalized = draft.clone();
    normalized.mode = saved.mode;
    normalized == *saved
}

impl RoutingDraft {
    pub(super) fn changed(self, settings: &xrz_model::Settings) -> bool {
        self.config_changed(settings) || self.forms.get().has_input()
    }

    fn config_changed(self, settings: &xrz_model::Settings) -> bool {
        !self
            .rules
            .with(|rules| routing_matches(rules, &settings.routing))
            || self.dns.with(|dns| dns != &settings.dns)
    }

    pub(super) fn new() -> Self {
        let data = use_context::<DataStore>().expect("DataStore context 由 App 提供");
        let saved = untracked(|| data.settings());
        let rules = signal(saved.routing);
        let dns = signal(saved.dns);
        let explain = explain::Panel::new(rules, dns, data.clone());
        let dns_diag = dns_diag::Panel::new(rules, dns, data.clone());
        let manager = use_context::<crate::geo_manager::GeoManager>().expect("GeoManager");
        let geo_revision = manager.revision();
        effect(move || {
            geo_revision.get();
            explain.invalidate();
            dns_diag.invalidate();
        });
        let forms = stored(Forms::new(rules));
        effect(move || {
            let mode = data.settings().routing.mode;
            if rules.get_untracked().mode != mode {
                rules.update(|prefs| prefs.mode = mode);
            }
        });
        Self {
            rules,
            dns,
            geo_revision,
            explain,
            dns_diag,
            forms,
            tab: signal(Tab::Rules),
            unverified: signal(false),
            save_error: signal(None),
        }
    }
}

pub fn routing_section(draft: RoutingDraft) -> impl IntoElement {
    view()
        .flex_1()
        .min_h_0()
        .flex_col()
        .gap_3()
        .child(tabs(draft))
        .child(workspace(draft, None))
        .child(restore(draft))
        .child(crate::ui::hairline())
        .child(save_settings(draft))
}

pub(super) fn tabs(draft: RoutingDraft) -> impl IntoElement {
    let paused = draft.forms.get().paused;
    when(
        move || paused.get().is_none(),
        move || view().w_full().child(tab_row(draft.tab)),
    )
}

#[derive(Clone)]
struct DnsEditors {
    server: EditDns,
    host: dns_settings::EditHost,
}

#[derive(Clone)]
struct RuleControls {
    browser: navigator::BrowserState,
    jump: navigator::Jump,
    geo: Memo<Rc<GeoAssets>>,
    open: Rc<dyn Fn(RuleSeed)>,
    submit: Rc<dyn Fn()>,
}

pub(super) fn register(registry: &mut Registry) {
    registry
        .register::<RoutingPanel>()
        .register::<RoutingDialog>();
}

#[derive(Debug, Clone, Copy, Default, PartialEq, PropEnum)]
pub enum RoutingEditor {
    #[default]
    Rule,
    Server,
    Host,
    Import,
    Export,
}

#[derive(Debug, Clone, PartialEq, Props)]
pub struct RoutingDialogProps {
    pub kind: Prop<RoutingEditor>,
}

#[component]
pub fn RoutingDialog(props: RoutingDialogProps) -> impl IntoElement {
    let draft = use_context::<super::SettingsDrafts>()
        .expect("SettingsDrafts")
        .routing;
    dialog(draft, props.kind.get_untracked())
}

fn dialog(draft: RoutingDraft, kind: RoutingEditor) -> AnyElement {
    let dialogs = draft.forms.get();
    let controls = use_context::<RuleControls>().expect("RuleControls");
    let geo = controls.geo;
    match kind {
        RoutingEditor::Rule => rule_dialog(
            dialogs.rule,
            controls.submit,
            use_context().expect("DataStore"),
            geo,
        )
        .into_element(),
        RoutingEditor::Server => dns_dialog(dialogs.server, draft.dns, geo).into_element(),
        RoutingEditor::Host => {
            dns_settings::host_dialog(dialogs.host, draft.dns, geo).into_element()
        }
        RoutingEditor::Import => {
            rule_io::import_dialog(dialogs.transfer, use_context().expect("Toasts")).into_element()
        }
        RoutingEditor::Export => {
            rule_io::export_dialog(dialogs.transfer, use_context().expect("Toasts")).into_element()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Props)]
pub struct RoutingPanelProps {
    pub render_tab: Prop<Option<Renderer<RoutingTab>>>,
    pub children: Prop<Children>,
}

#[component]
pub fn RoutingPanel(props: RoutingPanelProps) -> impl IntoElement {
    let drafts = use_context::<super::SettingsDrafts>().expect("SettingsDrafts");
    workspace(drafts.routing, Some(props))
}

fn workspace(draft: RoutingDraft, slots: Option<RoutingPanelProps>) -> impl IntoElement {
    let render = slots.as_ref().and_then(|p| p.render_tab.get());
    let data = use_context::<DataStore>().expect("DataStore context 由 App 提供");
    let toasts = use_context::<Toasts>().expect("Toasts context 由 App 提供");
    let nav = use_context::<Nav>().expect("Nav context 由 App 提供");
    let tab = draft.tab;
    let forms = draft.forms;
    forms.get().transfer.watch_import(nav, tab);
    cleanup(move || {
        if let Some(forms) = forms.try_with(|forms| *forms) {
            forms.suspend();
        }
    });
    let jump = navigator::Jump::new(tab);
    let rule = rule_dialog_state(forms, data.clone(), jump);
    provide_context(DnsEditors {
        server: open_dns_editor(forms),
        host: dns_settings::open_host_editor(forms),
    });
    {
        let open_rule = rule.open_rule.clone();
        let prefill_data = data.clone();
        let prefill_toasts = toasts.clone();
        effect(move || {
            let Some(node_id) = nav.take_rule_node() else {
                return;
            };
            if forms.get().busy() {
                prefill_toasts.failure(
                    "未打开新增规则",
                    "请先处理当前分流表单，再从节点菜单添加规则。",
                );
                return;
            }
            if !prefill_data.nodes().iter().any(|node| node.id == node_id) {
                prefill_toasts.failure("未打开新增规则", "指定节点已不存在，草稿未改变");
                return;
            }
            prefill_toasts.close_records();
            tab.set(Tab::Rules);
            open_rule(RuleSeed::PrefillProxy(node_id));
        });
    }
    let geo = crate::geo_manager::GeoManager::index(data.clone(), draft.geo_revision);
    provide_context(RuleControls {
        browser: navigator::BrowserState::new(),
        jump,
        geo,
        open: rule.open_rule,
        submit: rule.submit_rule,
    });
    let panel =
        view()
            .flex_1()
            .min_h_0()
            .flex_col()
            .child(view().flex_1().min_h_0().flex_col().child(dynamic(move || {
                if let Some(kind) = forms.get().paused.get() {
                    return forms::resume_panel(draft, kind);
                }
                if let Some(render) = &render {
                    return render
                        .render("routing", tab.get())
                        .flex_1()
                        .min_h_0()
                        .into_element();
                }
                match tab.get() {
                    Tab::Rules => super::shared::group_surface()
                        .p(px(crate::ui::CONTENT_INSET))
                        .flex_1()
                        .min_h_0()
                        .flex_col()
                        .gap_3()
                        .child(mode_banner(use_context().expect("DataStore")))
                        .child(rule_list(draft))
                        .into_element(),
                    tab => scroll()
                        .flex_1()
                        .min_h_0()
                        .child(
                            super::shared::group_surface()
                                .p(px(crate::ui::CONTENT_INSET))
                                .gap_3()
                                .child(match tab {
                                    Tab::Explain => explain_panel(draft).into_element(),
                                    Tab::Dns => dns_panel(draft).into_element(),
                                    Tab::Resolve => resolve_panel(draft).into_element(),
                                    Tab::Rules => unreachable!(),
                                }),
                        )
                        .into_element(),
                }
            })));
    use RoutingEditor::*;
    match slots {
        Some(props) => panel.child(props.children),
        None => {
            panel.children([Rule, Server, Host, Import, Export].map(|kind| dialog(draft, kind)))
        }
    }
}

pub(super) fn rule_list(draft: RoutingDraft) -> impl IntoElement {
    let controls = use_context::<RuleControls>().expect("RuleControls");
    rules_panel(
        draft.rules,
        use_context().expect("DataStore"),
        controls.geo,
        controls.open,
        use_context().expect("Toasts"),
        use_context().expect("Nav"),
        RulesPanelAux {
            session: use_context().expect("KernelSession"),
            draft,
            jump: controls.jump,
            browser: controls.browser,
        },
    )
}

pub(super) fn explain_panel(draft: RoutingDraft) -> impl IntoElement {
    draft.explain.panel(
        use_context().expect("DataStore"),
        use_context().expect("Nav"),
        use_context().expect("Toasts"),
        use_context::<RuleControls>().expect("RuleControls").jump,
    )
}

pub(super) fn resolve_panel(draft: RoutingDraft) -> impl IntoElement {
    draft.dns_diag.panel(
        use_context().expect("DataStore"),
        use_context().expect("Nav"),
        draft.tab,
    )
}

pub(super) fn restore(draft: RoutingDraft) -> impl IntoElement {
    let paused = draft.forms.get().paused;
    when(
        move || paused.get().is_none(),
        move || {
            history::restore_bar(
                use_context().expect("SwitchFlow"),
                draft,
                use_context().expect("DataStore"),
                use_context().expect("Toasts"),
            )
        },
    )
}

pub(super) fn save_settings(draft: RoutingDraft) -> impl IntoElement {
    let paused = draft.forms.get().paused;
    when(move || paused.get().is_none(), move || save_controls(draft))
}

fn save_controls(draft: RoutingDraft) -> impl IntoElement {
    let data = use_context::<DataStore>().expect("DataStore");
    let session = use_context::<KernelSession>().expect("KernelSession");
    let flow = use_context::<SwitchFlow>().expect("SwitchFlow");
    let toasts = use_context::<Toasts>().expect("Toasts");
    let RoutingDraft {
        rules,
        dns,
        save_error,
        ..
    } = draft;
    let transfer = draft.forms.get().transfer;
    let (enabled, label, save, dirty) = save_actions(&data, &session, &flow, &toasts, draft);
    save_bar_with_summary(
        enabled,
        label,
        save,
        SaveError::AboveActions(save_error),
        dirty,
        ("设置", move |data: &DataStore| {
            transfer.invalidate_import();
            let saved = data.settings();
            rules.set(saved.routing);
            dns.set(saved.dns);
        }),
        {
            let data = data.clone();
            move || change_summary(&data.settings(), &rules.get(), &dns.get())
        },
    )
}

fn open_dns_editor(forms: Stored<Forms>) -> EditDns {
    Rc::new(move |existing| {
        let forms = forms.get();
        if forms.busy() {
            return;
        }
        let server = forms.server;
        match existing {
            Some((index, entry)) => {
                server.editing.set(Some(index));
                server.address.set(entry.address);
                server.domains.set(entry.domains.join(";"));
                server.skip_fallback.set(entry.skip_fallback);
            }
            None => {
                server.editing.set(None);
                server.address.set(String::new());
                server.domains.set(String::new());
                server.skip_fallback.set(false);
            }
        }
        server.initial.replace(untracked(|| server.input()));
        server.submitted.set(false);
        server.open.set(true);
    })
}

pub(super) fn mode_banner(data: DataStore) -> impl IntoElement {
    let banner_data = data.clone();
    when(
        move || data.settings().routing.mode != xrz_model::RoutingMode::Rules,
        move || {
            let data = banner_data.clone();
            view()
                .w_full()
                .px_3()
                .py_2()
                .rounded(move || px(radius_tile()))
                .border(crate::ui::stroke_width)
                .border_color(move || theme().border)
                .bg(move || theme().muted.opacity(0.35))
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text(move || {
                        format!("{} · 切回规则档生效", data.settings().routing.mode.label())
                    })
                    .text_xs()
                    .text_color(move || theme().foreground),
                )
        },
    )
}

fn tab_row(tab: Signal<Tab>) -> impl IntoElement {
    const TABS: [(Tab, &str); 4] = [
        (Tab::Rules, TAB_RULES),
        (Tab::Explain, TAB_EXPLAIN),
        (Tab::Dns, TAB_DNS),
        (Tab::Resolve, "解析测试"),
    ];
    crate::ui::section_tabs("分流分区", tab, TABS, 12.0)
}

struct RulesPanelAux {
    session: KernelSession,
    draft: RoutingDraft,
    jump: navigator::Jump,
    browser: navigator::BrowserState,
}

fn rules_panel(
    rules: Signal<RoutingPrefs>,
    data: DataStore,
    geo: Memo<Rc<GeoAssets>>,
    open_rule: Rc<dyn Fn(RuleSeed)>,
    toasts: Toasts,
    nav: Nav,
    aux: RulesPanelAux,
) -> impl IntoElement {
    let RulesPanelAux {
        session,
        draft,
        jump,
        browser,
    } = aux;
    let transfer = draft.forms.get().transfer;
    let status_data = data.clone();
    let status_session = session.clone();
    let status = computed(move || {
        let saved = status_data.settings();
        if draft.config_changed(&saved) {
            return ("草稿未保存", false);
        }
        let Some(config) = evidence::running_config(&status_session) else {
            return if draft.unverified.get() {
                ("已保存 · 尚未校验", true)
            } else {
                ("已保存 · 无运行快照", false)
            };
        };
        #[cfg(not(target_arch = "wasm32"))]
        if !config["routing"]["geoAssetDir"].is_null() {
            let revision = draft.geo_revision.get();
            if revision.is_none()
                || status_session
                    .running_launch()
                    .and_then(|launch| launch.geo_revision)
                    != revision
            {
                return ("已保存 · Geo 待重新加载", true);
            }
        }
        match xrz_model::assemble::traffic_matches_launch(
            status_data.current_node().as_ref(),
            &saved,
            &status_data.nodes(),
            &config,
        ) {
            Ok(true) if saved.routing.mode == xrz_model::RoutingMode::Rules => {
                ("已生效 · 启动配置一致", false)
            }
            Ok(true) => ("已保存 · 待切回规则档", false),
            Ok(false) => ("已保存 · 与启动配置不同", true),
            Err(_) => ("已保存 · 无法核对启动配置", true),
        }
    });
    let add = {
        let open_rule = open_rule.clone();
        move || open_rule(RuleSeed::New)
    };
    let presets_open = signal(false);
    let no_rules = computed(move || rules.with(|prefs| prefs.rules.is_empty()));
    effect(move || {
        if no_rules.get() {
            presets_open.set(true);
        }
    });
    let compare = signal(false);
    let list_ref = element_ref();
    let browser = navigator::Browser::new(draft, data.clone(), nav, jump, list_ref, geo, browser);
    let count = computed(move || rules.with(|prefs| prefs.rules.len()));
    let markers = {
        let marker_data = data.clone();
        computed(move || {
            let draft = rules.get();
            let saved = marker_data.settings().routing;
            rule_markers(&draft.rules, &saved.rules)
        })
    };

    let list = {
        let row_data = data.clone();
        list(
            move || browser.visible.with(Vec::len),
            move |at| {
                rule_row(
                    at,
                    rules,
                    markers,
                    open_rule.clone(),
                    row_data.clone(),
                    nav,
                    browser,
                )
            },
        )
        .keys(move || {
            rules.with(|prefs| {
                browser
                    .visible
                    .get()
                    .into_iter()
                    .filter_map(|index| prefs.rules.get(index))
                    .map(|rule| rule.id.clone())
                    .collect::<Vec<_>>()
            })
        })
        .test_id("routing-rule-list")
        .on_layout(move |bounds: &Bounds<Points>| {
            let narrow = bounds.size.width.0 < 500.0;
            if browser.narrow.get_untracked() != narrow {
                browser.narrow.set(narrow);
            }
        })
        .element_ref(&list_ref)
        .estimated_item_size(px(48.0))
        .separator(crate::ui::hairline)
        .empty(when(
            move || browser.filtered(),
            || view().py_3().child(micro_label_zh("无匹配规则")),
        ))
        .footer(
            view()
                .test_id("routing-presets")
                .gap_3()
                .py_2()
                .child(when(
                    move || !no_rules.get() || browser.filtered(),
                    crate::ui::hairline,
                ))
                .child(presets::preset_header(presets_open, geo, toasts.clone()))
                .child(when(presets_open, {
                    let toasts = toasts.clone();
                    move || preset_block(browser, geo, toasts.clone(), nav)
                })),
        )
        .flex_1()
        .min_h_0()
    };

    view()
        .flex_1()
        .min_h_0()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(
                    view()
                        .flex_1()
                        .min_w(px(148.0))
                        .gap_1()
                        .child(
                            view()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(
                                    text("匹配规则")
                                        .ui_heading()
                                        .text_color(|| theme().foreground),
                                )
                                .child(
                                    text(move || {
                                        rules.with(|prefs| {
                                            if prefs.rules.is_empty() {
                                                return "尚无规则".to_owned();
                                            }
                                            let enabled = prefs
                                                .rules
                                                .iter()
                                                .filter(|rule| rule.enabled)
                                                .count();
                                            format!("已启用 {enabled}/{}", prefs.rules.len())
                                        })
                                    })
                                    .ui_hint()
                                    .tabular_nums()
                                    .text_color(|| theme().muted_foreground),
                                )
                                .child(when(
                                    move || count.get() > 5,
                                    move || {
                                        compact_button(
                                            "跳到预设",
                                            || true,
                                            move || {
                                                presets_open.set(true);
                                                list_ref.scroll_to_end(false);
                                            },
                                        )
                                    },
                                ))
                                .child(when(move || count.get() > 1, || micro_label_zh("首条命中")))
                                .child(crate::ui::detail_button(
                                    compare,
                                    "查看运行对照",
                                    "收起运行对照",
                                )),
                        )
                        .child(when(
                            move || compare.get() || status.get().1,
                            move || {
                                text(move || status.get().0)
                                    .test_id("routing-draft-status")
                                    .ui_hint()
                                    .text_color(|| theme().muted_foreground)
                            },
                        ))
                        .child(when(
                            {
                                let session = session.clone();
                                move || {
                                    compare.get()
                                        && evidence::running_rules_fact(&session).is_some()
                                }
                            },
                            move || {
                                let session = session.clone();
                                text(move || {
                                    evidence::running_rules_fact(&session).unwrap_or_default()
                                })
                                .ui_hint()
                                .test_id("routing-running-fact")
                                .text_color(|| theme().muted_foreground)
                            },
                        )),
                )
                .child(
                    view()
                        .test_id("routing-header-actions")
                        .flex_row()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .child(browser.toggle())
                        .child(transfer.actions(draft.forms))
                        .child(crate::ui::add_button("添加规则", add)),
                ),
        )
        .child(advanced::strategy_controls(rules))
        .child(browser.controls())
        .child(crate::ui::hairline())
        .child(list)
        .child(browser.preview_dialog(geo, toasts))
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct RowMarkers {
    is_new: bool,
    modified: bool,
    moved: bool,
    pending: bool,
}

fn rule_markers(draft: &[RoutingRule], saved: &[RoutingRule]) -> Vec<RowMarkers> {
    if draft.is_empty() {
        return Vec::new();
    }
    let draft_ids: HashSet<&str> = draft.iter().map(|rule| rule.id.as_str()).collect();
    let saved_ids: HashSet<&str> = saved.iter().map(|rule| rule.id.as_str()).collect();
    let saved_by_id: HashMap<&str, &RoutingRule> =
        saved.iter().map(|rule| (rule.id.as_str(), rule)).collect();
    let mut saved_rank: HashMap<&str, usize> = HashMap::with_capacity(saved.len());
    for rule in saved
        .iter()
        .filter(|rule| draft_ids.contains(rule.id.as_str()))
    {
        let rank = saved_rank.len();
        saved_rank.insert(rule.id.as_str(), rank);
    }
    let mut draft_rank: HashMap<&str, usize> = HashMap::with_capacity(draft.len());
    for rule in draft
        .iter()
        .filter(|rule| saved_ids.contains(rule.id.as_str()))
    {
        let rank = draft_rank.len();
        draft_rank.insert(rule.id.as_str(), rank);
    }
    draft
        .iter()
        .map(|rule| {
            let id = rule.id.as_str();
            let saved_rule = saved_by_id.get(id).copied();
            let is_new = saved_rule.is_none();
            let modified = saved_rule.is_some_and(|saved_rule| saved_rule != rule);
            let moved = saved_rule.is_some() && saved_rank.get(id) != draft_rank.get(id);
            RowMarkers {
                is_new,
                modified,
                moved,
                pending: is_new || modified || moved,
            }
        })
        .collect()
}

fn rule_row(
    at: Position,
    rules: Signal<RoutingPrefs>,
    markers: Memo<Vec<RowMarkers>>,
    open_rule: Rc<dyn Fn(RuleSeed)>,
    data: DataStore,
    nav: Nav,
    browser: navigator::Browser,
) -> impl IntoElement {
    let index = move || {
        browser
            .visible
            .with(|rows| rows.get(at.index()).copied().unwrap_or(usize::MAX))
    };
    let rule = computed(move || rules.with(|prefs| prefs.rules.get(index()).cloned()));
    let warning = computed(move || browser.row_warning(index()));
    let outlet = computed(move || {
        let current = rule.get()?;
        if current.action != RuleAction::Proxy {
            return None;
        }
        let nodes = data.nodes();
        let private = nav.sharing();
        match current.fixed_node_id.as_deref() {
            None => Some(("出口：跟随当前节点".to_owned(), false)),
            Some(id) => {
                let missing = fixed_node_missing(&nodes, id);
                let label = outlet_label(&nodes, id, private);
                Some((format!("固定出口：{label}"), missing))
            }
        }
    });

    let move_up = move || {
        if let Some(rule) = rule.get() {
            rules.update(|prefs| {
                prefs.move_rule(&rule.id, -1);
            });
        }
    };
    let move_down = move || {
        if let Some(rule) = rule.get() {
            rules.update(|prefs| {
                prefs.move_rule(&rule.id, 1);
            });
        }
    };

    view()
        .test_id("routing-rule-row")
        .bg(move || crate::ui::surface::selection_fill(browser.selected(rule)))
        .transition_colors()
        .duration(crate::ui::motion::feedback)
        .flex_row()
        .items_center()
        .gap_2()
        .py_2()
        .child(
            text(move || {
                index()
                    .checked_add(1)
                    .map(|n| format!("#{n}"))
                    .unwrap_or_default()
            })
            .text_xs()
            .tabular_nums()
            .min_w(px(28.0))
            .text_color(|| theme().muted_foreground),
        )
        .child(
            preference_switch_dynamic(
                move || {
                    rule.with(|rule| {
                        rule.as_ref()
                            .map(|rule| format!("启用规则 {}", rule_title(rule)))
                    })
                    .unwrap_or_else(|| "启用规则".to_owned())
                },
                move || rule.with(|rule| rule.as_ref().is_some_and(|rule| rule.enabled)),
                || true,
                move |enabled| {
                    if let Some(rule) = rule.get() {
                        rules.update(|prefs| {
                            prefs.set_rule_enabled(&rule.id, enabled);
                        });
                    }
                },
            )
            .element_ref(&browser.switch_ref(rule)),
        )
        .child(when(
            move || !browser.narrow.get(),
            move || {
                view().flex_row().items_center().gap_1().w(px(40.0)).child(
                    text(move || {
                        rule.with(|rule| {
                            rule.as_ref()
                                .map(|rule| {
                                    if rule.pattern.is_empty() {
                                        "条件"
                                    } else {
                                        rule.kind.label()
                                    }
                                })
                                .unwrap_or_default()
                        })
                    })
                    .text_xs()
                    .text_color(move || theme().muted_foreground),
                )
            },
        ))
        .child(
            view()
                .flex_1()
                .min_w_0()
                .gap_2()
                .style_with(move |s| {
                    if browser.narrow.get() {
                        s.flex_col()
                    } else {
                        s.flex_row().items_center()
                    }
                })
                .child(
                    view()
                        .flex_col()
                        .gap_1()
                        .style_with(move |s| if browser.narrow.get() { s } else { s.flex_1() })
                        .min_w_0()
                        .child(
                            text(move || {
                                rule.with(|rule| rule.as_ref().map(rule_title).unwrap_or_default())
                            })
                            .font_family(mono_family)
                            .text_sm()
                            .truncate()
                            .text_color(move || {
                                if rule.with(|r| r.as_ref().is_some_and(|r| r.enabled)) {
                                    theme().foreground
                                } else {
                                    theme().muted_foreground
                                }
                            }),
                        )
                        .child(when(
                            move || {
                                rule.with(|rule| {
                                    rule.as_ref().is_some_and(|rule| {
                                        !rule.pattern.is_empty() && !rule.conditions.is_empty()
                                    })
                                })
                            },
                            move || {
                                text(move || {
                                    rule.with(|rule| {
                                        rule.as_ref()
                                            .map(|rule| {
                                                advanced::conditions_summary(&rule.conditions)
                                            })
                                            .unwrap_or_default()
                                    })
                                })
                                .test_id("routing-rule-conditions")
                                .text_xs()
                                .truncate()
                                .text_color(move || theme().muted_foreground)
                            },
                        ))
                        .child(when(
                            move || !warning.with(String::is_empty),
                            move || {
                                text(move || warning.get())
                                    .test_id("routing-row-warning")
                                    .ui_hint()
                                    .text_color(warning_color)
                            },
                        ))
                        .child(when(
                            move || {
                                markers.with(|m| m.get(index()).is_some_and(|item| item.pending))
                            },
                            move || pending_markers(markers, index),
                        )),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(route_arrow())
                        .child(
                            view()
                                .test_id("routing-outlet-column")
                                .w(px(144.0))
                                .gap_1()
                                .items_start()
                                .child(action_badge(rule))
                                .child(when(
                                    move || outlet.get().is_some(),
                                    move || {
                                        text(move || {
                                            outlet.get().map(|(label, _)| label).unwrap_or_default()
                                        })
                                        .test_id("routing-rule-outlet")
                                        .text_xs()
                                        .w_full()
                                        .truncate()
                                        .text_color(
                                            move || {
                                                if outlet.get().is_some_and(|(_, missing)| missing)
                                                {
                                                    warning_color()
                                                } else {
                                                    theme().muted_foreground
                                                }
                                            },
                                        )
                                    },
                                )),
                        ),
                ),
        )
        .child(when(
            move || !browser.filtered(),
            move || {
                reorder_controls(
                    index,
                    move || rules.with(|prefs| prefs.rules.len()),
                    ("上移规则", "下移规则"),
                    move_up,
                    move_down,
                )
            },
        ))
        .child(rule_menu(rule, rules, open_rule, browser))
}

fn route_arrow() -> impl IntoElement {
    crate::ui::icon_dynamic(IconName::ArrowRight, 16.0, || theme().muted_foreground)
}

fn result_panel(content: AnyElement, submitted: Stored<bool>) -> AnyElement {
    let anchor = element_ref();
    let focus = submitted.replace(false);
    after_answer(move || {
        if focus {
            anchor.focus();
        }
        anchor.reveal(
            nsh_core::RevealOptions::default()
                .vertical(nsh_core::ScrollAlignment::Start)
                .animated(!reduce_motion()),
        );
    });
    view()
        .element_ref(&anchor)
        .test_id("routing-result")
        .focusable(focus)
        .focus_visible(keyboard_focus)
        .child(content)
        .into_element()
}

fn pending_markers(
    markers: Memo<Vec<RowMarkers>>,
    index: impl Fn() -> usize + Copy + 'static,
) -> impl IntoElement {
    view()
        .test_id("routing-rule-pending")
        .flex_shrink_0()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_1()
        .child(when(
            move || markers.with(|all| all.get(index()).is_some_and(|item| item.is_new)),
            || micro_label_zh("新增"),
        ))
        .child(when(
            move || markers.with(|all| all.get(index()).is_some_and(|item| item.modified)),
            || micro_label_zh("已修改"),
        ))
        .child(when(
            move || markers.with(|all| all.get(index()).is_some_and(|item| item.moved)),
            || micro_label_zh("已移动"),
        ))
        .child(when(
            move || markers.with(|all| all.get(index()).is_some_and(|item| item.pending)),
            || micro_label_zh("尚未生效"),
        ))
}

fn action_badge(rule: Memo<Option<RoutingRule>>) -> impl IntoElement {
    let action = move || rule.with(|rule| rule.as_ref().map(|rule| rule.action));
    crate::ui::semantic_chip(
        move || {
            action()
                .map(RuleAction::label)
                .unwrap_or_default()
                .to_owned()
        },
        move || match action() {
            _ if !rule.with(|r| r.as_ref().is_some_and(|r| r.enabled)) => theme().muted_foreground,
            Some(RuleAction::Direct) => success_color(),
            Some(RuleAction::Block) => destructive_color(),
            Some(RuleAction::Proxy) | None => theme().foreground,
        },
    )
}

fn remove_item(label: &'static str) -> nsh_base::MenuItemElement {
    menu_item_surface(menu_item())
        .flex_row()
        .items_center()
        .gap_2()
        .child(crate::ui::icon_dynamic(
            IconName::Trash,
            16.0,
            destructive_color,
        ))
        .child(text(label).text_sm().text_color(destructive_color))
}

fn rule_menu(
    rule: Memo<Option<RoutingRule>>,
    rules: Signal<RoutingPrefs>,
    open_rule: Rc<dyn Fn(RuleSeed)>,
    browser: navigator::Browser,
) -> impl IntoElement {
    let edit = {
        let open_rule = open_rule.clone();
        menu_action(IconName::Edit, "编辑规则…").on_select(move || {
            if let Some(rule) = rule.get() {
                open_rule(RuleSeed::Edit(rule));
            }
        })
    };
    let copy = {
        let open_rule = open_rule.clone();
        menu_action(IconName::Copy, "复制为新规则…").on_select(move || {
            if let Some(rule) = rule.get() {
                open_rule(RuleSeed::Copy(rule));
            }
        })
    };
    let remove = remove_item("删除规则").on_select(move || {
        if let Some(rule) = rule.get() {
            rules.update(|prefs| {
                prefs.remove_rule(&rule.id);
            });
        }
    });

    let m = dropdown_menu(Align::Start, None);
    m.trigger(row_menu_trigger())
        .child(edit)
        .child(
            menu_action(IconName::Routing, "试算此规则…").on_select(move || {
                if let Some(rule) = rule.get() {
                    browser.trial(&rule);
                }
            }),
        )
        .child(copy)
        .child(crate::ui::menu_separator())
        .child(remove)
}

#[derive(Clone, Copy)]
struct DnsView {
    details: Signal<bool>,
    running: Memo<Option<serde_json::Value>>,
}

pub(super) fn prepare_dns() {
    let session = use_context::<KernelSession>().expect("KernelSession");
    provide_context(DnsView {
        details: signal(false),
        running: computed(move || evidence::running_config(&session)),
    });
}

fn dns_panel(draft: RoutingDraft) -> impl IntoElement {
    prepare_dns();
    view()
        .gap_3()
        .child(dns_servers(draft))
        .child(dns_presets(draft))
        .child(crate::ui::hairline())
        .child(dns_policy(draft))
        .child(dns_hosts(draft))
        .child(crate::ui::hairline())
        .child(dns_advanced(draft))
}

pub(super) fn dns_servers(draft: RoutingDraft) -> impl IntoElement {
    let open_edit = use_context::<DnsEditors>().expect("DnsEditors").server;
    let DnsView { details, running } = use_context().expect("DnsView");
    let dns = draft.dns;
    let add = {
        let open_edit = open_edit.clone();
        move || open_edit(None)
    };
    let empty = move || dns.with(DnsPrefs::is_empty);
    let draft_fact = move || {
        text(move || dns.with(evidence::draft_dns_fact))
            .ui_hint()
            .test_id("dns-draft-fact")
            .text_color(|| theme().muted_foreground)
    };
    let differs = computed(move || {
        running.with(|config| {
            config.as_ref().is_some_and(|config| {
                dns.with(|prefs| {
                    if prefs.is_empty() {
                        !config["dns"].is_null()
                    } else {
                        config["dns"] != xrz_model::assemble::assemble_dns(prefs)
                    }
                })
            })
        })
    });

    view()
        .gap_3()
        .child(super::shared::setting_row(
            "DNS 服务器",
            crate::ui::add_button("添加服务器", add),
            "",
        ))
        .child(when(empty, move || {
            dynamic(move || {
                if details.get() {
                    draft_fact().into_element()
                } else {
                    text("使用系统解析")
                        .ui_hint()
                        .text_color(|| theme().muted_foreground)
                        .into_element()
                }
            })
        }))
        .child(when(differs, || {
            text("草稿与运行中的 DNS 配置不同")
                .ui_hint()
                .text_color(warning_color)
        }))
        .child(dns_list(draft, open_edit))
}

pub(super) fn dns_presets(draft: RoutingDraft) -> impl IntoElement {
    dns_settings::preset_row(draft.dns, use_context().expect("Toasts"))
}

pub(super) fn dns_policy(draft: RoutingDraft) -> impl IntoElement {
    let dns = draft.dns;
    let servers = move || dns.with(|p| !p.servers.is_empty());
    let empty = move || dns.with(DnsPrefs::is_empty);
    when(
        move || !empty(),
        move || {
            view()
                .gap_3()
                .child(when(servers, move || {
                    let strategy = crate::ui::radio_chips(
                        "查询策略",
                        [
                            (QueryStrategy::UseIp, QueryStrategy::UseIp.label()),
                            (QueryStrategy::UseIpv4, QueryStrategy::UseIpv4.label()),
                            (QueryStrategy::UseIpv6, QueryStrategy::UseIpv6.label()),
                        ],
                        move || dns.with(|prefs| prefs.query_strategy),
                        move || dns.with(|p| !p.servers.is_empty()),
                        move |strategy| {
                            dns.update(|prefs| prefs.query_strategy = strategy);
                        },
                    )
                    .gap_2();
                    super::shared::setting_row("查询策略", strategy, "")
                }))
                .child(dns_settings::cache_row(dns))
                .child(crate::ui::hairline())
        },
    )
}

pub(super) fn dns_hosts(draft: RoutingDraft) -> impl IntoElement {
    let open_host = use_context::<DnsEditors>().expect("DnsEditors").host;
    dns_settings::hosts_section(draft.dns, open_host)
}

pub(super) fn dns_advanced(draft: RoutingDraft) -> impl IntoElement {
    let DnsView { details, running } = use_context().expect("DnsView");
    let dns = draft.dns;
    let servers = move || dns.with(|p| !p.servers.is_empty());
    let empty = move || dns.with(DnsPrefs::is_empty);
    let draft_fact = move || {
        text(move || dns.with(evidence::draft_dns_fact))
            .ui_hint()
            .test_id("dns-draft-fact")
            .text_color(|| theme().muted_foreground)
    };
    view()
        .gap_3()
        .child(when(
            move || {
                draft.rules.with(|rules| {
                    rules.mode == xrz_model::RoutingMode::Rules
                        && rules.domain_strategy != xrz_model::DomainStrategy::AsIs
                        && rules
                            .active_rules()
                            .any(|rule| !rule.resolved_conditions().ips.is_empty())
                })
            },
            || {
                text("IP 规则可能先在本机解析域名，再走代理")
                    .ui_hint()
                    .text_color(crate::ui::warning_color)
            },
        ))
        .child(view().items_start().child(
            crate::ui::disclosure_button("高级设置与运行对照", details).test_id("dns-advanced"),
        ))
        .child(when(details, move || {
            view()
                .gap_2()
                .child(when(empty, move || dns_settings::cache_row(dns)))
                .child(when(servers, move || {
                    text(move || dns.with(|prefs| prefs.query_strategy.hint()))
                        .ui_hint()
                        .text_color(|| theme().muted_foreground)
                }))
                .child(super::shared::fact_line(
                    IconName::Routing,
                    "路由匹配",
                    "内核 DNS · 随内核重启生效",
                ))
                .child(super::shared::fact_line(
                    IconName::Plug,
                    "直连拨号",
                    "系统 DNS · 不改变系统设置",
                ))
                .child(when(move || !empty(), draft_fact))
                .child(when(
                    move || running.with(Option::is_some),
                    move || {
                        text(move || {
                            running.with(|value| {
                                value
                                    .as_ref()
                                    .map(evidence::dns_fact_from_config)
                                    .unwrap_or_default()
                            })
                        })
                        .ui_hint()
                        .test_id("dns-kernel-fact")
                        .text_color(|| theme().muted_foreground)
                    },
                ))
        }))
        .into_element()
}

fn dns_list(draft: RoutingDraft, open_edit: EditDns) -> impl IntoElement {
    let dns = draft.dns;
    dynamic(move || {
        let prefs = dns.get();
        if prefs.servers.is_empty() {
            return view().hidden().into_element();
        }
        let mut rows: Vec<AnyElement> = Vec::new();
        for index in 0..prefs.servers.len() {
            rows.push(dns_row(index, draft, open_edit.clone()).into_element());
        }
        view().flex_col().child(setting_card(rows)).into_element()
    })
}

fn dns_row(index: usize, draft: RoutingDraft, open_edit: EditDns) -> impl IntoElement {
    let dns = draft.dns;
    let server = computed(move || dns.with(|prefs| prefs.servers.get(index).cloned()));

    view()
        .flex_row()
        .items_center()
        .gap_2()
        .child(micro_label_zh(format!("#{}", index + 1)))
        .child(
            text(move || {
                server.with(|current| {
                    current
                        .as_ref()
                        .map(|s| evidence::endpoint_summary(&s.address))
                        .unwrap_or_default()
                })
            })
            .test_id("dns-transport")
            .ui_hint()
            .w(px(108.0))
            .text_color(|| theme().muted_foreground),
        )
        .child(
            view()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(
                    text(move || {
                        server.with(|server| {
                            server
                                .as_ref()
                                .map(|server| server.address.clone())
                                .unwrap_or_default()
                        })
                    })
                    .font_family(mono_family)
                    .text_sm()
                    .truncate()
                    .text_color(move || theme().foreground),
                )
                .child(
                    text(move || {
                        server.with(|server| match server {
                            Some(server) => {
                                let domains = if server.domains.is_empty() {
                                    "全部域名".to_owned()
                                } else {
                                    server.domains.join(" · ")
                                };
                                match dns_settings::DNS_PRESETS
                                    .iter()
                                    .find(|(_, address)| *address == server.address)
                                {
                                    Some((name, _)) => format!("{name} · {domains}"),
                                    None => domains,
                                }
                            }
                            None => String::new(),
                        })
                    })
                    .text_xs()
                    .truncate()
                    .text_color(move || theme().muted_foreground),
                ),
        )
        .child(when(
            move || {
                server.with(|server| server.as_ref().is_some_and(|server| server.skip_fallback))
            },
            || crate::ui::semantic_chip(move || "不回落".to_owned(), warning_color),
        ))
        .child(reorder_controls(
            move || index,
            move || dns.with(|prefs| prefs.servers.len()),
            ("上移 DNS 服务器", "下移 DNS 服务器"),
            move || {
                dns.update(|prefs| {
                    prefs.move_server(index, -1);
                })
            },
            move || {
                dns.update(|prefs| {
                    prefs.move_server(index, 1);
                })
            },
        ))
        .child(dns_menu(index, server, draft, open_edit))
}

fn dns_menu(
    index: usize,
    server: Memo<Option<DnsServer>>,
    draft: RoutingDraft,
    open_edit: EditDns,
) -> impl IntoElement {
    let dns = draft.dns;
    let edit = {
        let open_edit = open_edit.clone();
        menu_action(IconName::Edit, "编辑服务器…")
            .on_select(move || open_edit(server.get().map(|server| (index, server))))
    };
    let remove = remove_item("删除服务器").on_select(move || {
        dns.update(|prefs| {
            prefs.remove_server(index);
        });
    });

    let m = dropdown_menu(Align::Start, None);
    m.trigger(row_menu_trigger())
        .child(edit)
        .child(
            menu_action(IconName::Globe, "测试此服务器…").on_select(move || {
                if server.get().is_some() {
                    draft.dns_diag.select_server(index);
                    draft.tab.set(Tab::Resolve);
                }
            }),
        )
        .child(crate::ui::menu_separator())
        .child(remove)
}

fn reorder_controls(
    index: impl Fn() -> usize + Copy + 'static,
    len: impl Fn() -> usize + Copy + 'static,
    labels: (&'static str, &'static str),
    up: impl Fn() + Clone + 'static,
    down: impl Fn() + Clone + 'static,
) -> impl IntoElement {
    when(
        move || len() > 1,
        move || {
            view()
                .flex_row()
                .child(
                    crate::ui::reorder_button(IconName::ChevronUp, labels.0, up.clone())
                        .disabled(move || index() == 0),
                )
                .child(
                    crate::ui::reorder_button(IconName::ChevronDown, labels.1, down.clone())
                        .disabled(move || index().saturating_add(1) >= len()),
                )
        },
    )
}

#[derive(Clone, Copy)]
struct DnsDialog {
    open: Signal<bool>,
    editing: Signal<Option<usize>>,
    address: Signal<String>,
    domains: Signal<String>,
    skip_fallback: Signal<bool>,
    submitted: Signal<bool>,
    initial: Stored<(String, String, bool)>,
}

impl DnsDialog {
    fn input(self) -> (String, String, bool) {
        (
            self.address.get(),
            self.domains.get(),
            self.skip_fallback.get(),
        )
    }
}

fn category_search(
    geo: Memo<Rc<GeoAssets>>,
    input: Signal<String>,
    rule_error: Option<Signal<Option<String>>>,
    multiple: bool,
) -> impl IntoElement {
    when(
        move || geo.get().readable(xrz_model::GeoFile::GeoSite),
        move || {
            let open = signal(false);
            view()
                .items_start()
                .gap_1()
                .child(crate::ui::disclosure_button("选择域名分类", open))
                .child(when(open, move || {
                    crate::ui::category_picker(
                        move |query| geo.get().search_sites(query),
                        move |name| {
                            let value = format!("geosite:{name}");
                            let current = input.get_untracked();
                            if !multiple || current.trim().is_empty() {
                                input.set(value);
                            } else if !parse_domain_list(&current)
                                .iter()
                                .any(|v| v.eq_ignore_ascii_case(&value))
                            {
                                input.set(format!(
                                    "{};{value}",
                                    current.trim_end_matches([';', '；', ' '])
                                ));
                            }
                            if let Some(error) = rule_error {
                                error.set(None);
                            }
                        },
                    )
                }))
        },
    )
}

fn reveal_feedback(anchor: ElementRef) {
    anchor.reveal(
        nsh_core::RevealOptions::default()
            .vertical(nsh_core::ScrollAlignment::Nearest)
            .animated(false),
    );
}

fn dns_form_feedback(
    dns: Signal<DnsPrefs>,
    open: Signal<bool>,
    submitted: Signal<bool>,
    edit: impl Fn(&mut DnsPrefs) -> Result<(), String> + Copy + 'static,
) -> (impl IntoElement, impl Fn() + 'static) {
    let anchor = element_ref();
    let error = computed(move || {
        if open.get() && submitted.get() {
            edit(&mut dns.get()).err()
        } else {
            None
        }
    });
    let feedback = view().element_ref(&anchor).child(when(
        move || error.with(Option::is_some),
        move || {
            text(move || error.get().unwrap_or_default())
                .text_xs()
                .text_color(crate::ui::destructive_color())
        },
    ));
    let submit = move || {
        let mut next = dns.get();
        if edit(&mut next).is_ok() {
            open.set(false);
            dns.set(next);
        } else {
            submitted.set(true);
            reveal_feedback(anchor);
        }
    };
    (feedback, submit)
}

fn dns_dialog(
    dialog: DnsDialog,
    dns: Signal<DnsPrefs>,
    geo: Memo<Rc<GeoAssets>>,
) -> impl IntoElement {
    let DnsDialog {
        open,
        editing,
        address,
        domains,
        skip_fallback,
        submitted,
        ..
    } = dialog;
    let title = move || {
        if editing.get().is_some() {
            "编辑 DNS 服务器"
        } else {
            "添加 DNS 服务器"
        }
    };
    let close = move || open.set(false);
    super::shared::form_dialog(open, title, 500.0, move || {
        let (feedback, confirm) = dns_form_feedback(dns, open, submitted, move |draft| {
            let targets = parse_domain_list(&domains.get());
            match editing.get() {
                Some(index) => {
                    draft.replace_server(index, address.get(), targets, skip_fallback.get())
                }
                None => draft.add_server(address.get(), targets, skip_fallback.get()),
            }
        });
        let fallback = element_ref();
        let body = view()
            .w_full()
            .flex_col()
            .gap_3()
            .child(
                text("服务器地址 · udp://、tcp:// 或 https://（DoH）")
                    .text_xs()
                    .text_color(move || theme().muted_foreground),
            )
            .child(
                crate::ui::tech_input(address, "DNS 服务器地址", move |text: &str| {
                    address.set(text.to_owned());
                })
                .test_id("dns-address")
                .placeholder("https://dns.example/dns-query"),
            )
            .child(micro_label_zh(
                "IPv6 地址加方括号，如 tcp://[2001:db8::1]:53。",
            ))
            .child(micro_label_zh("优先使用这台服务器的域名（可选，分号分隔）"))
            .child(
                crate::ui::tech_input(
                    domains,
                    "优先使用这台服务器的域名",
                    move |text: &str| {
                        domains.set(text.to_owned());
                    },
                )
                .test_id("dns-domains")
                .placeholder("domain:example.com;full:api.example.org"),
            )
            .child(category_search(geo, domains, None, true))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(preference_switch(
                        "允许回落",
                        move || !skip_fallback.get(),
                        || true,
                        move |enabled| {
                            skip_fallback.set(!enabled);
                            if !enabled {
                                reveal_feedback(fallback);
                            }
                        },
                    ))
                    .child(
                        text("允许回落")
                            .text_sm()
                            .text_color(move || theme().foreground),
                    ),
            )
            .child(view().element_ref(&fallback).child(when(
                move || skip_fallback.get(),
                || {
                    micro_label_zh(
                        "域名未匹配时跳过此服务器。若无匹配也无回落，仍会使用列表中的第一台。",
                    )
                },
            )))
            .child(feedback);
        let actions = super::shared::dialog_footer(
            close,
            primary_button_dynamic(
                move || {
                    if editing.get().is_some() {
                        "更新草稿"
                    } else {
                        "加入草稿"
                    }
                },
                || true,
                confirm,
            )
            .into_element(),
        );
        (body.into_element(), actions)
    })
}

#[cfg(test)]
mod dns_fact_tests {
    use super::evidence::{dns_fact_from_config, draft_dns_fact};
    use xrz_model::DnsPrefs;

    #[test]
    fn draft_and_kernel_dns_facts_are_distinct() {
        let empty = DnsPrefs::default();
        assert_eq!(draft_dns_fact(&empty), "当前草稿 DNS：使用系统解析");
        assert_eq!(
            dns_fact_from_config(&serde_json::json!({})),
            "当前内核 DNS 配置：使用系统解析"
        );
        let mut configured = DnsPrefs::default();
        configured
            .add_server("udp://1.1.1.1:53", Vec::new(), false)
            .expect("add");
        let draft = draft_dns_fact(&configured);
        assert!(draft.contains("1 台"), "{draft}");
        assert!(draft.contains(configured.query_strategy.label()), "{draft}");
        let config = serde_json::json!({
            "dns": {
                "servers": [{"address": "tcp://[2001:db8::1]:53"}],
                "queryStrategy": "UseIPv6"
            }
        });
        let running = dns_fact_from_config(&config);
        assert!(running.contains("1 台"), "{running}");
        assert!(running.contains("仅 IPv6"), "{running}");
    }
}

#[cfg(test)]
mod outlet_label_tests {
    use super::{outlet_label, outlet_labels};
    use xrz_model::Node;

    const LINK: &str = "vless://b831381d-6324-4d53-ad4f-8cda48b30811@127.0.0.1:1?type=tcp&security=reality&pbk=ADGUQsFFkQEMLnEeykWWFJ_Iwyk4zb3LSwCVrBIt1Hg&sid=6ba85179&sni=www.microsoft.com&fp=chrome#东京";

    fn node(id: &str, name: &str) -> Node {
        let mut node = Node::from(xrz_share::parse(LINK).expect("parse"));
        node.id = id.to_owned();
        node.name = name.to_owned();
        node
    }

    #[test]
    fn outlet_label_hides_names_and_addresses_in_privacy_mode() {
        let address_named = node("node-a", "127.0.0.1:1");
        let nodes = vec![address_named];
        let public = outlet_label(&nodes, "node-a", false);
        assert_eq!(public, "127.0.0.1:1");
        let private = outlet_label(&nodes, "node-a", true);
        assert_eq!(private, "节点 01");
        assert!(!private.contains("127.0.0.1"));
        assert!(!private.contains("node-a"));
    }

    #[test]
    fn outlet_label_distinguishes_duplicate_names_and_reports_missing() {
        let nodes = vec![
            node("node-a", "东京"),
            node("node-b", "东京"),
            node("node-c", "香港"),
        ];
        assert_eq!(outlet_label(&nodes, "node-a", false), "东京 · 节点 01");
        assert_eq!(outlet_label(&nodes, "node-b", false), "东京 · 节点 02");
        assert_eq!(outlet_label(&nodes, "node-c", false), "香港");
        assert_eq!(outlet_label(&nodes, "node-b", true), "节点 02");
        assert_eq!(outlet_label(&nodes, "missing", false), "节点已丢失");
        assert_eq!(outlet_label(&nodes, "missing", true), "节点已丢失");
        assert_eq!(
            outlet_labels(&nodes, false),
            vec!["东京 · 节点 01", "东京 · 节点 02", "香港"]
        );
        assert_eq!(
            outlet_labels(&nodes, true),
            vec!["节点 01", "节点 02", "节点 03"]
        );
    }

    #[test]
    fn outlet_labels_show_only_index_for_unnamed_nodes() {
        let nodes = vec![
            node("node-u1", ""),
            node("node-u2", "  "),
            node("node-a", "东京"),
        ];
        assert_eq!(outlet_label(&nodes, "node-u1", false), "节点 01");
        assert_eq!(outlet_label(&nodes, "node-u2", false), "节点 02");
        assert_eq!(outlet_label(&nodes, "node-a", false), "东京");
        assert_eq!(
            outlet_labels(&nodes, false),
            vec!["节点 01", "节点 02", "东京"]
        );
        assert_eq!(
            outlet_labels(&nodes, true),
            vec!["节点 01", "节点 02", "节点 03"]
        );
        assert!(!outlet_labels(&nodes, false).join(" ").contains("127.0.0.1"));
    }
}

use super::super::shared::{close_footer, dialog_footer, form_dialog};
use super::{
    DataStore, GeoAssets, Nav, RoutingPrefs, RoutingRule, Tab, Toasts, advanced, compact_button,
    destructive_color, outlet_label, presets::preset_missing, rule_title, warning_color,
};
use nsh_core::prelude::*;
use std::collections::HashSet;
use std::rc::Rc;
use xrz_model::{RulePreset, RuleQualityIssue, RuleQualitySeverity};

#[derive(Clone, Copy)]
pub(super) struct Jump {
    tab: Signal<Tab>,
    request: Signal<Option<String>>,
}

impl Jump {
    pub(super) fn new(tab: Signal<Tab>) -> Self {
        Self {
            tab,
            request: signal(None),
        }
    }

    pub(super) fn locate(self, id: String) {
        self.request.set(Some(id));
        self.tab.set(Tab::Rules);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Filter {
    All,
    Enabled,
    Disabled,
    Issues,
    Fixed,
}

#[derive(Clone, Copy)]
pub(super) struct BrowserState {
    search: Signal<bool>,
    query: Signal<String>,
    filter: Signal<Filter>,
}

impl BrowserState {
    pub(super) fn new() -> Self {
        Self {
            search: signal(false),
            query: signal(String::new()),
            filter: signal(Filter::All),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Browser {
    explain: super::explain::Panel,
    pub(super) rules: Signal<RoutingPrefs>,
    pub(super) narrow: Signal<bool>,
    geo: Memo<Rc<GeoAssets>>,
    jump: Jump,
    selected: Signal<Option<String>>,
    pending_focus: Signal<Option<String>>,
    search: Signal<bool>,
    filter: Signal<Filter>,
    query: Signal<String>,
    issues: Memo<Rc<Vec<RuleQualityIssue>>>,
    pub(super) visible: Memo<Vec<usize>>,
    forms: Stored<super::Forms>,
    details: Signal<bool>,
    preview_open: Signal<bool>,
    preset: Signal<Option<&'static str>>,
}

impl Browser {
    pub(super) fn row_warning(self, index: usize) -> String {
        use xrz_model::RuleQualityCode;
        self.rules.with(|prefs| {
            let Some(rule) = prefs.rules.get(index) else {
                return String::new();
            };
            let mut warnings = Vec::new();
            for issue in self
                .issues
                .get()
                .iter()
                .filter(|issue| issue.index == index)
            {
                let label = match issue.code {
                    RuleQualityCode::Duplicate => {
                        if let Some(i) = issue.shadowed_by {
                            let previous = &prefs.rules[i];
                            let conflict = previous.action != rule.action
                                || previous.fixed_node_id != rule.fixed_node_id;
                            warnings.push(format!(
                                "{} #{} 遮蔽",
                                if conflict {
                                    "出口冲突 · 被"
                                } else {
                                    "被"
                                },
                                i + 1
                            ));
                        }
                        continue;
                    }
                    RuleQualityCode::UnknownInbound => "未知入站",
                    RuleQualityCode::DomainStrategy => "检查解析策略",
                    RuleQualityCode::EmptyMatcher | RuleQualityCode::InvalidPattern => "条件无效",
                };
                if !warnings.iter().any(|s| s == label) {
                    warnings.push(label.to_owned());
                }
            }
            let conditions = rule.resolved_conditions();
            let geo = self.geo.get();
            for pattern in conditions.domains.iter().chain(&conditions.ips) {
                if let Some((file, tag)) = super::presets::geo_tag(pattern) {
                    match geo.contains(file, tag) {
                        Some(true) => continue,
                        Some(false) => warnings.push(format!("缺少 {pattern}")),
                        None => {
                            warnings.push(format!("{} · {}", file.file_name(), geo.status(file)))
                        }
                    }
                    break;
                }
            }
            warnings.join(" · ")
        })
    }

    pub(super) fn trial(self, rule: &RoutingRule) {
        self.explain.prefill(rule);
        self.jump.tab.set(Tab::Explain);
    }

    pub(super) fn new(
        draft: super::RoutingDraft,
        data: DataStore,
        nav: Nav,
        jump: Jump,
        list: ElementRef,
        geo: Memo<Rc<GeoAssets>>,
        state: BrowserState,
    ) -> Self {
        let rules = draft.rules;
        let BrowserState {
            search,
            query,
            filter,
        } = state;
        let issues = computed(move || rules.with(|prefs| Rc::new(prefs.quality_issues())));
        let visible = computed(move || {
            let needle = query.get().trim().to_lowercase();
            let mode = filter.get();
            let problems = (mode == Filter::Issues).then(|| {
                issues
                    .get()
                    .iter()
                    .map(|issue| issue.index)
                    .collect::<HashSet<_>>()
            });
            let nodes = data.nodes();
            let private = nav.sharing();
            rules.with(|prefs| {
                prefs
                    .rules
                    .iter()
                    .enumerate()
                    .filter_map(|(index, rule)| {
                        let include = match mode {
                            Filter::All => true,
                            Filter::Enabled => rule.enabled,
                            Filter::Disabled => !rule.enabled,
                            Filter::Issues => problems.as_ref()?.contains(&index),
                            Filter::Fixed => rule.fixed_node_id.is_some(),
                        };
                        if !include {
                            return None;
                        }
                        if needle.is_empty() {
                            return Some(index);
                        }
                        let outlet = rule
                            .fixed_node_id
                            .as_deref()
                            .map(|id| outlet_label(&nodes, id, private))
                            .unwrap_or_default();
                        let line = format!(
                            "#{} {} {} {} {} {}",
                            index + 1,
                            rule.kind.label(),
                            rule_title(rule),
                            advanced::conditions_summary(&rule.conditions),
                            rule.action.label(),
                            outlet
                        );
                        line.to_lowercase().contains(&needle).then_some(index)
                    })
                    .collect()
            })
        });
        let forms = draft.forms.get();
        let browser = Self {
            narrow: signal(false),
            geo,
            explain: draft.explain,
            rules,
            jump,
            query,
            filter,
            issues,
            visible,
            selected: signal(None),
            pending_focus: signal(None),
            search,
            forms: draft.forms,
            details: forms.details,
            preview_open: forms.preview,
            preset: signal(None),
        };
        cleanup(move || {
            browser.details.try_set(false);
            browser.preview_open.try_set(false);
        });
        effect(move || {
            let Some(id) = jump.request.get() else {
                return;
            };
            jump.request.set(None);
            browser.reset();
            if let Some(index) = rules
                .get_untracked()
                .rules
                .iter()
                .position(|rule| rule.id == id)
                .and_then(|i| u32::try_from(i).ok())
            {
                browser.selected.set(Some(id.clone()));
                browser.pending_focus.set(Some(id));
                after_answer(move || list.scroll_to_index(index, percentage(0.0), px(0.0), false));
            }
        });
        browser
    }

    pub(super) fn selected(self, rule: Memo<Option<RoutingRule>>) -> bool {
        self.selected.with(|id| {
            id.as_ref()
                .is_some_and(|id| rule.with(|r| r.as_ref().is_some_and(|r| &r.id == id)))
        })
    }

    pub(super) fn switch_ref(self, rule: Memo<Option<RoutingRule>>) -> ElementRef {
        let target = element_ref();
        effect(move || {
            if let Some(id) = self.pending_focus.get()
                && rule.with(|current| current.as_ref().is_some_and(|r| r.id == id))
            {
                self.pending_focus.set(None);
                after_answer(move || {
                    if rule.with_untracked(|current| current.as_ref().is_some_and(|r| r.id == id)) {
                        target.focus();
                    }
                });
            }
        });
        target
    }

    pub(super) fn filtered(self) -> bool {
        self.filter.get() != Filter::All || !self.query.with(|s| s.trim().is_empty())
    }

    fn reset(self) {
        self.query.set(String::new());
        self.filter.set(Filter::All);
        self.search.set(false);
        self.selected.set(None);
        self.pending_focus.set(None);
    }

    pub(super) fn toggle(self) -> impl IntoElement {
        compact_button(
            move || {
                if self.search.get() {
                    "退出筛选"
                } else {
                    "筛选"
                }
            },
            || true,
            move || {
                if self.search.get() {
                    self.reset();
                } else {
                    self.search.set(true);
                }
            },
        )
    }

    pub(super) fn controls(self) -> impl IntoElement {
        view()
            .gap_1()
            .child(when(
                move || self.search.get(),
                move || {
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            crate::ui::tech_input(self.query, "筛选规则", move |value| {
                                self.query.set(value.to_owned())
                            })
                            .placeholder("目标、动作或节点")
                            .test_id("routing-search")
                            .flex_1()
                            .min_w(px(130.0)),
                        )
                        .child(crate::ui::radio_chips(
                            "筛选规则",
                            [
                                (Filter::All, "全部"),
                                (Filter::Enabled, "启用"),
                                (Filter::Disabled, "停用"),
                                (Filter::Fixed, "固定出口"),
                                (Filter::Issues, "问题"),
                            ],
                            move || self.filter.get(),
                            || true,
                            move |mode| self.filter.set(mode),
                        ))
                },
            ))
            .child(when(
                move || !self.issues.with(|v| v.is_empty()),
                move || {
                    view()
                        .test_id("routing-quality-issues")
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            text(move || {
                                let issues = self.issues.get();
                                let errors = issues
                                    .iter()
                                    .filter(|issue| issue.severity == RuleQualitySeverity::Error)
                                    .count();
                                format!("错误 {errors} · 警告 {}", issues.len() - errors)
                            })
                            .text_xs()
                            .text_color(warning_color),
                        )
                        .child(compact_button(
                            "定位首项",
                            || true,
                            move || {
                                if let Some(issue) = self.issues.get().first() {
                                    self.jump.locate(issue.rule_id.clone());
                                }
                            },
                        ))
                        .child(compact_button(
                            "查看问题",
                            || true,
                            move || {
                                if !self.forms.get().busy() {
                                    self.details.set(true);
                                }
                            },
                        ))
                },
            ))
            .child(form_dialog(
                self.details,
                || "规则问题",
                540.0,
                move || {
                    let rows = self
                        .issues
                        .get()
                        .iter()
                        .map(|issue| {
                            let id = issue.rule_id.clone();
                            let tint = match issue.severity {
                                RuleQualitySeverity::Error => destructive_color(),
                                RuleQualitySeverity::Warning => warning_color(),
                            };
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(compact_button(
                                    format!("定位 #{}", issue.index + 1),
                                    || true,
                                    move || {
                                        self.details.set(false);
                                        self.jump.locate(id.clone());
                                    },
                                ))
                                .child(
                                    text(issue.message.clone())
                                        .flex_1()
                                        .text_sm()
                                        .text_color(tint),
                                )
                                .into_element()
                        })
                        .collect::<Vec<_>>();
                    (
                        view().gap_2().children(rows).into_element(),
                        close_footer(move || self.details.set(false)),
                    )
                },
            ))
    }

    pub(super) fn preview(self, preset: &'static RulePreset, toasts: &Toasts) {
        if self.forms.get().busy() {
            return;
        }
        let mut draft = self.rules.get();
        let result = draft.insert_preset(preset);
        if result.added.is_empty() && result.conflicts.is_empty() {
            toasts.info(format!("{} 已在列表中", preset.name));
            return;
        }
        self.preset.set(Some(preset.id));
        self.preview_open.set(true);
    }

    pub(super) fn preview_dialog(
        self,
        geo: Memo<Rc<GeoAssets>>,
        toasts: Toasts,
    ) -> impl IntoElement {
        form_dialog(
            self.preview_open,
            || "预设预览",
            520.0,
            move || {
                let preset = xrz_model::RULE_PRESETS
                    .iter()
                    .chain([&xrz_model::routing::CN_DOMAINS])
                    .find(|p| Some(p.id) == self.preset.get())
                    .expect("已选择预设");
                let original = self.rules.get();
                let mut draft = original.clone();
                let result = draft.insert_preset(preset);
                let added = result.added.len();
                let skipped = result.skipped;
                let first = draft.rules[result.added.clone()]
                    .first()
                    .map(|rule| rule.id.clone());
                let mut body = view().gap_2().child(
                    text(format!(
                        "{} · 新增 {added} · 跳过重复 {skipped}",
                        preset.name
                    ))
                    .text_sm(),
                );
                body = body
                    .child(
                        text(format!("默认出口：{}", original.default_outbound.label())).text_xs(),
                    )
                    .child(
                        text(move || super::presets::preset_evidence(preset, &geo.get())).text_xs(),
                    );
                if original.domain_strategy == xrz_model::DomainStrategy::AsIs
                    && preset
                        .rules
                        .iter()
                        .any(|r| r.kind == xrz_model::RuleKind::Ip)
                {
                    body = body.child(
                        text("当前仅匹配 IP 字面量")
                            .text_xs()
                            .text_color(warning_color),
                    );
                }
                if preset.rules.iter().all(|r| {
                    matches!(
                        (r.action, original.default_outbound),
                        (
                            xrz_model::RuleAction::Proxy,
                            xrz_model::DefaultOutbound::Proxy
                        ) | (
                            xrz_model::RuleAction::Direct,
                            xrz_model::DefaultOutbound::Direct
                        )
                    )
                }) {
                    body = body.child(text("动作与默认出口相同").text_xs());
                }
                if preset
                    .rules
                    .iter()
                    .any(|r| r.action == xrz_model::RuleAction::Block)
                {
                    body = body.child(
                        text("拦截匹配连接，部分应用可能受影响")
                            .text_xs()
                            .text_color(warning_color),
                    );
                }
                for index in result.added {
                    let rule = &draft.rules[index];
                    body = body.child(
                        text(format!(
                            "#{}  {} → {}",
                            index + 1,
                            rule_title(rule),
                            rule.action.label()
                        ))
                        .text_sm(),
                    );
                }
                for index in result.conflicts {
                    let rule = &original.rules[index];
                    let state = if !rule.enabled {
                        "已停用"
                    } else if rule.fixed_node_id.is_some() {
                        "固定出口"
                    } else {
                        rule.action.label()
                    };
                    body = body.child(
                        text(format!(
                            "冲突 · 保留原 #{}  {} → {state}",
                            index + 1,
                            rule_title(rule)
                        ))
                        .text_xs()
                        .text_color(warning_color),
                    );
                }
                let previous = original.quality_issues();
                for issue in draft.quality_issues() {
                    if !previous
                        .iter()
                        .any(|old| old.rule_id == issue.rule_id && old.message == issue.message)
                    {
                        body = body.child(
                            text(format!("#{} · {}", issue.index + 1, issue.message))
                                .text_xs()
                                .text_color(warning_color),
                        );
                    }
                }
                let toasts = toasts.clone();
                let actions = dialog_footer(
                    move || self.preview_open.set(false),
                    crate::ui::primary_button(
                        "加入草稿",
                        move || added > 0 && preset_missing(preset, &geo.get()).is_empty(),
                        move || {
                            self.preview_open.set(false);
                            if self.rules.get() != original
                                || !preset_missing(preset, &geo.get()).is_empty()
                            {
                                toasts.info("规则或分类已变化，请重新预览");
                                return;
                            }
                            if let Some(id) = &first {
                                self.rules.set(draft.clone());
                                self.jump.locate(id.clone());
                                toasts.info(format!("已添加 {} {added} 条规则", preset.name));
                            }
                        },
                    )
                    .into_element(),
                );
                (body.into_element(), actions)
            },
        )
    }
}

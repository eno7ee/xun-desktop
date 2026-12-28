use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use nsh_base::{SelectItem, theme};
use nsh_core::prelude::*;
use xrz_core::{EXPLAIN_TIMEOUT, ExplainOutcome, ExplainReport};
#[cfg(not(target_arch = "wasm32"))]
use xrz_core::{
    ExplainRequest, Network, TempConfig, explain::explain_route_cancellable, locate_kernel,
};
use xrz_model::routing::{DnsPlanReason, DnsResolutionPlan};
use xrz_model::{DnsPrefs, QueryStrategy, RoutingPrefs};

use crate::data::DataStore;
use crate::nav::Nav;
use crate::session::KernelSession;
use crate::settings_window::shared::{setting_card, setting_row};
use crate::ui::{
    IconName, Typography, default_button, destructive_button, destructive_color, disclosure_button,
    icon_dynamic, keyboard_focus, micro_label_zh, mono_family, primary_button_dynamic, radius_tile,
    warning_color,
};

use super::evidence::{self, DiagnosticError, DnsEvidence};

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
#[derive(Clone, PartialEq)]
enum State {
    Idle,
    Running,
    Done(Rc<Outcome>),
    Failed(Failure),
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
#[derive(Clone, PartialEq)]
struct Outcome {
    selected: Option<usize>,
    server_count: usize,
    cache_disabled: bool,
    target: String,
    strategy: QueryStrategy,
    scope: String,
    config_fact: String,
    hosts_match: Option<bool>,
    has_hosts: bool,
    outcome: ExplainOutcome,
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
#[derive(Clone, PartialEq)]
enum Failure {
    EmptyTarget,
    InvalidTarget,
    SystemResolution,
    ServerUnavailable(usize),
    Cancelled,
    Timeout(String),
    Message(String),
}

const DIAG_BUDGET_SECS: u64 = EXPLAIN_TIMEOUT.as_secs() + 5;

#[cfg(not(target_arch = "wasm32"))]
const DIAG_DEADLINE: std::time::Duration = std::time::Duration::from_secs(DIAG_BUDGET_SECS);

#[derive(Clone, Copy)]
pub(super) struct Panel {
    dns: Signal<DnsPrefs>,
    target: Signal<String>,
    selected: Signal<Option<usize>>,
    state: Signal<State>,
    cancel_flag: Stored<Arc<AtomicBool>>,
    outcomes: Signal<Vec<Rc<Outcome>>>,
    running: Signal<Option<serde_json::Value>>,
    #[cfg(not(target_arch = "wasm32"))]
    owner: nsh_core::element::reactive::Owner,
}

impl Panel {
    pub(super) fn new(
        _rules: Signal<RoutingPrefs>,
        dns: Signal<DnsPrefs>,
        data: DataStore,
    ) -> Self {
        let session = use_context::<KernelSession>();
        let running = signal(session.as_ref().and_then(evidence::running_config));
        let panel = Self {
            dns,
            target: signal(String::new()),
            selected: signal(None),
            state: signal(State::Idle),
            cancel_flag: stored(Arc::default()),
            outcomes: signal(Vec::new()),
            running,
            #[cfg(not(target_arch = "wasm32"))]
            owner: nsh_core::element::reactive::Owner::current(),
        };
        let data_inputs = data.clone();
        let session_inputs = session.clone();
        let previous_servers = stored(dns.get_untracked().servers);
        let inputs = computed(move || {
            let geo = data_inputs.settings().geo_asset_dir.clone();
            let running = session_inputs.as_ref().and_then(evidence::running_config);
            (dns.get(), geo, running)
        });
        effect(move || {
            let (prefs, _, running) = inputs.get();
            if let Some(index) = panel.selected.get_untracked() {
                let next = previous_servers.with(|servers| {
                    servers.get(index).and_then(|server| {
                        prefs
                            .servers
                            .iter()
                            .position(|s| s.address == server.address)
                    })
                });
                panel.selected.set(next);
            }
            previous_servers.replace(prefs.servers);
            panel.running.set(running);
            panel.invalidate();
        });
        panel
    }

    pub(super) fn select_server(self, index: usize) {
        self.selected.set(Some(index));
    }

    pub(super) fn panel(
        self,
        data: DataStore,
        nav: Nav,
        tab: Signal<super::Tab>,
    ) -> impl IntoElement {
        let configured = computed(move || {
            self.dns
                .with(|dns| !dns.servers.is_empty() || !dns.hosts.is_empty())
        });
        let run: Rc<dyn Fn()> = Rc::new({
            let data = data.clone();
            move || self.run(&data)
        });
        let submit_run = Rc::clone(&run);
        let retry = Rc::clone(&run);
        let cancel: Rc<dyn Fn()> = Rc::new(move || self.cancel());
        let running = move || matches!(self.state.get(), State::Running);
        let run_label = move || {
            if !configured.get() {
                "配置 DNS"
            } else if running() {
                "诊断中…"
            } else {
                "开始测试"
            }
        };
        let submitted = stored(false);
        let target_input = crate::ui::tech_input(self.target, "目标域名", move |text: &str| {
            self.target.set(text.to_owned());
            self.invalidate();
        })
        .submit_behavior(SubmitBehavior::Submit)
        .on_submit(move |_: &str| {
            if configured.get() {
                submitted.replace(true);
                submit_run()
            }
        })
        .on_blur(move || {
            submitted.replace(false);
        })
        .test_id("dns-diag-target")
        .placeholder("example.com");
        let plan_target = self.target;
        let plan_dns = self.dns;

        let dns_for_items = self.dns;
        let dns_for_value = self.dns;
        let dns_for_trigger = self.dns;
        let selected_for_value = self.selected;
        let selected_for_trigger = self.selected;
        let scope_select = nsh_base::select()
            .w_full()
            .items(move || {
                let prefs = dns_for_items.get();
                let mut items = vec![SelectItem::new(
                    "all",
                    evidence::diagnostic_scope_label(&prefs, None),
                )];
                for (index, server) in prefs.servers.iter().enumerate() {
                    items.push(SelectItem::new(
                        index.to_string(),
                        format!("#{} {}", index + 1, server.address),
                    ));
                }
                items
            })
            .value(move || {
                let prefs = dns_for_value.get();
                let value = selected_for_value
                    .get()
                    .filter(|&index| index < prefs.servers.len())
                    .map(|index| index.to_string())
                    .unwrap_or_else(|| "all".to_owned());
                nsh_base::SelectValue::from(value)
            })
            .on_change(move |choice: &Option<SharedString>| {
                let next = choice.as_ref().and_then(|value| {
                    if value.as_ref() == "all" {
                        None
                    } else {
                        value.parse::<usize>().ok()
                    }
                });
                self.selected.set(next);
            })
            .accessibility_label("下次测试范围")
            .cover(false)
            .offset(px(4.0))
            .trigger(
                view()
                    .test_id("dns-diag-server")
                    .w_full()
                    .h_8()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .rounded(move || px(radius_tile()))
                    .focus_visible(keyboard_focus)
                    .hover(|s| s.bg(move || theme().accent))
                    .child(
                        text(move || {
                            let prefs = dns_for_trigger.get();
                            match selected_for_trigger
                                .get()
                                .filter(|&index| index < prefs.servers.len())
                            {
                                Some(index) => {
                                    format!("#{} {}", index + 1, prefs.servers[index].address)
                                }
                                None => evidence::diagnostic_scope_label(&prefs, None),
                            }
                        })
                        .ui_data()
                        .truncate()
                        .min_w_0()
                        .flex_1()
                        .text_color(move || theme().foreground),
                    )
                    .child(icon_dynamic(IconName::ChevronDown, 14.0, || {
                        theme().muted_foreground
                    })),
            );

        let running_config = self.running;
        let show_config = signal(false);
        let show_plan = signal(false);
        let has_servers = move || plan_dns.with(|dns| !dns.servers.is_empty());
        let outcomes = self.outcomes;

        view()
            .flex_col()
            .gap_3()
            .child(setting_card(vec![
                setting_row("目标域名", target_input, "").into_element(),
                view()
                    .style_with(move |s| if has_servers() { s } else { s.hidden() })
                    .child(setting_row("下次测试范围", scope_select, ""))
                    .into_element(),
                when(
                    move || self.selected.get().is_some() || !has_servers(),
                    move || {
                        text(move || plan_dns.with(|dns| scope_preview(dns, self.selected.get())))
                            .test_id("dns-diag-scope-preview")
                            .text_xs()
                            .text_color(move || theme().muted_foreground)
                    },
                )
                .into_element(),
                view()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap_3()
                    .child(when(
                        move || plan_dns.with(|dns| !dns.servers.is_empty()),
                        || {
                            text("真实 DNS 查询 · 回车也会执行")
                                .text_xs()
                                .text_color(warning_color)
                        },
                    ))
                    .child(when(running, || {
                        micro_label_zh(format!("最多 {DIAG_BUDGET_SECS} 秒"))
                    }))
                    .child(when(running, move || {
                        let cancel = Rc::clone(&cancel);
                        destructive_button("取消诊断", || true, move || cancel())
                    }))
                    .child(primary_button_dynamic(run_label, move || !running(), {
                        let run = Rc::clone(&run);
                        move || {
                            if configured.get() {
                                run()
                            } else {
                                tab.set(super::Tab::Dns)
                            }
                        }
                    }))
                    .into_element(),
            ]))
            .child(dynamic(move || match self.state.get() {
                State::Idle | State::Running => view().hidden().into_element(),
                State::Failed(failure) => {
                    failure_card(failure, nav, Rc::clone(&retry)).into_element()
                }
                State::Done(outcome) => {
                    super::result_panel(done_card(outcome, nav, Rc::clone(&retry)), submitted)
                }
            }))
            .child(dynamic(move || {
                let list = outcomes.get();
                let latest_scope = match self.state.get() {
                    State::Done(outcome) if list.len() > 1 => Some(outcome.scope.clone()),
                    State::Failed(_) if !list.is_empty() => None,
                    _ => return view().hidden().into_element(),
                };
                view()
                    .test_id("dns-diag-compare")
                    .child(comparison_card(list, latest_scope))
                    .into_element()
            }))
            .child(when(
                move || has_servers() && valid_target(plan_target.get().trim()),
                move || {
                    view()
                        .items_start()
                        .child(crate::ui::disclosure_button("预计解析顺序", show_plan))
                },
            ))
            .child(dynamic(move || {
                let target = plan_target.get().trim().to_owned();
                if !show_plan.get() || !has_servers() || !valid_target(&target) {
                    return view().hidden().into_element();
                }
                let prefs = plan_dns.get();
                let plan = prefs.plan_for(&target);
                dns_plan_card(plan, target, &prefs).into_element()
            }))
            .child(view().items_start().child(disclosure_button(
                move || {
                    if show_config.get() {
                        "收起配置对照"
                    } else {
                        "查看配置对照"
                    }
                },
                show_config,
            )))
            .child(when(
                move || show_config.get(),
                move || {
                    view()
                        .test_id("dns-diag-running-fact")
                        .flex_col()
                        .gap_1()
                        .child(
                            text("诊断不使用节点或用户分流规则，运行快照仅供对照。")
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            text(move || {
                                plan_dns.with(|dns| {
                                    if dns.servers.is_empty() {
                                        evidence::draft_dns_fact(dns)
                                    } else {
                                        format!(
                                            "当前草稿 DNS：{} 台 · {}",
                                            dns.servers.len(),
                                            evidence::diagnostic_config_fact(dns, None)
                                        )
                                    }
                                })
                            })
                            .text_xs()
                            .text_color(move || theme().foreground),
                        )
                        .child(
                            text(move || {
                                running_config.with(|config| match config {
                                    Some(config) => format!(
                                        "启动快照：{}\n{}",
                                        evidence::dns_fact_from_config(config),
                                        evidence::route_fact_from_config(config)
                                    ),
                                    None => "无运行快照可对照".to_owned(),
                                })
                            })
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                        )
                },
            ))
            .into_element()
    }

    pub(super) fn invalidate(self) {
        if !matches!(self.state.get_untracked(), State::Idle) {
            self.cancel_flag.get().store(true, Ordering::Relaxed);
            self.state.set(State::Idle);
        }
        if !self.outcomes.get_untracked().is_empty() {
            self.outcomes.set(Vec::new());
        }
        if let Some(index) = self.selected.get_untracked() {
            let servers = self.dns.get_untracked().servers.len();
            if index >= servers {
                self.selected.set(None);
            }
        }
    }

    fn cancel(self) {
        if matches!(self.state.get(), State::Running) {
            self.cancel_flag.get().store(true, Ordering::Relaxed);
            self.state.set(State::Failed(Failure::Cancelled));
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn fail(self, scope: &str, failure: Failure) {
        self.outcomes
            .update(|list| list.retain(|item| item.scope != scope));
        self.state.set(State::Failed(failure));
    }

    fn run(self, data: &DataStore) {
        if matches!(self.state.get(), State::Running) {
            return;
        }
        let target = self.target.get().trim().to_owned();
        if target.is_empty() {
            self.state.set(State::Failed(Failure::EmptyTarget));
            return;
        }
        if !valid_target(&target) {
            self.state.set(State::Failed(Failure::InvalidTarget));
            return;
        }

        #[cfg(target_arch = "wasm32")]
        {
            let _ = data;
            self.state.set(State::Failed(Failure::Message(
                "当前平台不支持内核解析诊断：请在桌面版使用。".to_owned(),
            )));
        }

        #[cfg(not(target_arch = "wasm32"))]
        {
            let dns = self.dns.get();
            let selected = self.selected.get();
            let scope = evidence::diagnostic_scope_label(&dns, selected);
            if let Some(index) = selected
                && index >= dns.servers.len()
            {
                self.fail(&scope, Failure::ServerUnavailable(index));
                return;
            }
            let geo_asset_dir = data.settings().geo_asset_dir.clone();
            let config = match evidence::diagnostic_config(&dns, selected, geo_asset_dir.as_deref())
            {
                Ok(config) => config,
                Err(error) => {
                    self.fail(&scope, diagnostic_failure(error));
                    return;
                }
            };
            let strategy = dns.query_strategy;
            let config_fact = evidence::diagnostic_config_fact(&dns, selected);
            let hosts_match = evidence::hosts_match(&dns, &target);
            let has_hosts = !dns.hosts.is_empty();

            let cancel = Arc::new(AtomicBool::new(false));
            self.cancel_flag.replace(Arc::clone(&cancel));
            let worker_cancel = Arc::clone(&cancel);
            self.state.set(State::Running);

            let data_dir = data.dir();
            let to = format!("{target}:53");

            let (sender, receiver) = std::sync::mpsc::channel();
            let spawned = std::thread::Builder::new()
                .name("xrz-dns-diag".into())
                .spawn(move || {
                    let result = run_diagnostic(&config, &data_dir, &to, &worker_cancel);
                    let _ = sender.send(result);
                });
            if let Err(error) = spawned {
                self.fail(
                    &scope,
                    Failure::Message(crate::io_copy::thread_spawn("DNS 诊断", &error)),
                );
                return;
            }

            let state = self.state;
            let outcomes = self.outcomes;
            let owner = self.owner;
            owner.run(move || {
                spawn(async move {
                    let deadline = std::time::Instant::now() + DIAG_DEADLINE;
                    loop {
                        if cancel.load(Ordering::Relaxed) {
                            return;
                        }
                        match receiver.try_recv() {
                            Ok(result) => {
                                match result {
                                    Ok(outcome)
                                        if outcome.ok
                                            && !outcome.timed_out
                                            && outcome.report.is_some() =>
                                    {
                                        let done = Rc::new(Outcome {
                                            selected,
                                            server_count: dns.servers.len(),
                                            cache_disabled: dns.disable_cache,
                                            target,
                                            strategy,
                                            scope: scope.clone(),
                                            config_fact,
                                            hosts_match,
                                            has_hosts,
                                            outcome,
                                        });
                                        let mut list = outcomes.get_untracked();
                                        if let Some(slot) =
                                            list.iter_mut().find(|item| item.scope == scope)
                                        {
                                            *slot = Rc::clone(&done);
                                        } else {
                                            list.push(Rc::clone(&done));
                                        }
                                        outcomes.set(list);
                                        state.set(State::Done(done));
                                    }
                                    Ok(outcome) => {
                                        self.fail(&scope, outcome_failure(&outcome));
                                    }
                                    Err(message) => {
                                        self.fail(&scope, Failure::Message(message));
                                    }
                                }
                                return;
                            }
                            Err(std::sync::mpsc::TryRecvError::Empty) => {
                                if std::time::Instant::now() >= deadline {
                                    cancel.store(true, Ordering::Relaxed);
                                    self.fail(&scope, Failure::Timeout(format!(
                                    "诊断超时：本次诊断超过 {DIAG_BUDGET_SECS} 秒预算仍未返回结果。"
                                )));
                                    return;
                                }
                                timer(std::time::Duration::from_millis(50)).await;
                            }
                            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                                self.fail(
                                    &scope,
                                    Failure::Message("诊断线程异常退出。".to_owned()),
                                );
                                return;
                            }
                        }
                    }
                });
            });
        }
    }
}

fn valid_target(target: &str) -> bool {
    !target.is_empty()
        && !target
            .chars()
            .any(|ch| ch.is_whitespace() || matches!(ch, '/' | ':' | '?' | '#'))
}

#[cfg(not(target_arch = "wasm32"))]
fn diagnostic_failure(error: DiagnosticError) -> Failure {
    match error {
        DiagnosticError::SystemResolution => Failure::SystemResolution,
        DiagnosticError::ServerUnavailable(index) => Failure::ServerUnavailable(index),
    }
}

fn outcome_failure(outcome: &ExplainOutcome) -> Failure {
    if outcome.timed_out {
        return Failure::Timeout(outcome.failure_note());
    }
    let note = outcome.failure_note();
    if note.trim().is_empty() {
        Failure::Message("诊断失败：内核未返回可解析的报告。".to_owned())
    } else {
        Failure::Message(note)
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn run_diagnostic(
    config: &serde_json::Value,
    data_dir: &std::path::Path,
    to: &str,
    cancel: &AtomicBool,
) -> Result<ExplainOutcome, String> {
    let json =
        serde_json::to_string_pretty(config).map_err(|_| "诊断配置生成失败，请重试".to_owned())?;
    let temp = TempConfig::write(json.as_bytes())
        .map_err(|error| format!("无法写入临时配置文件：{}", xrz_core::io_reason(&error)))?;
    let kernel = locate_kernel(data_dir).map_err(|error| crate::kernel_error::describe(&error))?;
    Ok(explain_route_cancellable(
        &kernel,
        temp.path(),
        ExplainRequest {
            to,
            network: Network::Udp,
            resolve: true,
        },
        EXPLAIN_TIMEOUT,
        None,
        Some(cancel),
    ))
}

fn scope_preview(dns: &DnsPrefs, selected: Option<usize>) -> String {
    if dns.servers.is_empty() {
        return if dns.hosts.is_empty() {
            "使用系统解析，测试不代查系统解析器。"
        } else {
            "仅 Hosts 映射可返回地址，无上游服务器。"
        }
        .to_owned();
    }
    let scope = evidence::diagnostic_scope_label(dns, selected);
    if selected.is_some() {
        format!("下次诊断：{scope}，不回落到其他服务器。")
    } else {
        format!("下次诊断：{scope}")
    }
}

fn plan_reason(reason: DnsPlanReason, server_count: usize) -> &'static str {
    match reason {
        DnsPlanReason::DomainMatch => "域名匹配",
        DnsPlanReason::Fallback => "回落",
        DnsPlanReason::SoleServer if server_count == 1 => "唯一服务器",
        DnsPlanReason::SoleServer => "未匹配且全部跳过回落，首台兜底",
    }
}

fn dns_plan_card(plan: DnsResolutionPlan, target: String, dns: &DnsPrefs) -> impl IntoElement {
    let mut rows: Vec<AnyElement> = vec![
        view()
            .flex_col()
            .gap_1()
            .child(micro_label_zh(format!("完整草稿预计解析顺序 · {target}")))
            .child(
                text("本地预览 · 不查询 · 与所选范围无关")
                    .text_xs()
                    .text_color(move || theme().muted_foreground),
            )
            .into_element(),
    ];
    if !dns.hosts.is_empty() {
        rows.push(
            text("Hosts 优先，命中不代表访问了上游服务器。")
                .text_sm()
                .text_color(move || theme().foreground)
                .into_element(),
        );
    }
    for (position, server) in plan.servers.into_iter().enumerate() {
        let reason = plan_reason(server.reason, dns.servers.len());
        let endpoint = server
            .endpoint
            .as_ref()
            .map(|endpoint| endpoint.summary())
            .unwrap_or_else(|| "地址待校验".to_owned());
        let fallback_note = if server.skip_fallback && server.reason == DnsPlanReason::DomainMatch {
            " · 不参与回落"
        } else {
            ""
        };
        rows.push(
            view()
                .test_id("dns-plan-row")
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .min_w(px(44.0))
                        .child(
                            text(format!("{:02}", position + 1))
                                .ui_data()
                                .text_color(|| theme().muted_foreground),
                        )
                        .child(icon_dynamic(IconName::ChevronRight, 12.0, || {
                            theme().muted_foreground
                        })),
                )
                .child(
                    text(format!("#{} {}", server.index + 1, server.address))
                        .text_sm()
                        .font_family(mono_family)
                        .text_color(move || theme().foreground),
                )
                .child(
                    text(format!("{endpoint} · {reason}{fallback_note}"))
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                )
                .into_element(),
        );
    }
    if plan.unknown_filters {
        rows.push(
            text("本地无法判断 geosite/regexp 是否匹配，实际顺序可能不同。")
                .text_xs()
                .text_color(warning_color)
                .into_element(),
        );
    }
    setting_card(rows)
}

fn failure_actions(nav: Nav, retry: Rc<dyn Fn()>) -> AnyElement {
    view()
        .flex_row()
        .flex_wrap()
        .gap_2()
        .child(default_button("重试", || true, move || retry()))
        .child(default_button("查看日志", || true, move || nav.open_logs()))
        .into_element()
}

fn failure_hint() -> AnyElement {
    text("重试使用当前选择的范围，可能发起真实 DNS 查询。")
        .text_xs()
        .text_color(move || theme().muted_foreground)
        .into_element()
}

fn failure_card(failure: Failure, nav: Nav, retry: Rc<dyn Fn()>) -> impl IntoElement {
    match failure {
        Failure::EmptyTarget => setting_card(vec![
            text("请输入域名后再诊断，例如 example.com。")
                .text_sm()
                .text_color(move || theme().muted_foreground)
                .into_element(),
            failure_hint(),
            failure_actions(nav, retry),
        ])
        .into_element(),
        Failure::InvalidTarget => setting_card(vec![
            text("请输入域名（不带协议、端口或路径），例如 example.com。")
                .text_sm()
                .text_color(destructive_color())
                .into_element(),
            failure_hint(),
            failure_actions(nav, retry),
        ])
        .into_element(),
        Failure::SystemResolution => {
            let message = DiagnosticError::SystemResolution.message();
            setting_card(vec![
                text(message)
                    .text_sm()
                    .text_color(warning_color)
                    .into_element(),
                failure_hint(),
                failure_actions(nav, retry),
            ])
            .into_element()
        }
        Failure::ServerUnavailable(index) => {
            let message = DiagnosticError::ServerUnavailable(index).message();
            setting_card(vec![
                text(message)
                    .text_sm()
                    .text_color(warning_color)
                    .into_element(),
                failure_hint(),
                failure_actions(nav, retry),
            ])
            .into_element()
        }
        Failure::Cancelled => setting_card(vec![
            text("已取消本次诊断：本次结果已丢弃，草稿与运行中内核未改变。已发出的 DNS 查询无法撤回。")
                .text_sm()
                .text_color(warning_color)
                .into_element(),
            failure_hint(),
            failure_actions(nav, retry),
        ])
        .into_element(),
        Failure::Timeout(message) => setting_card(vec![
            text(message)
                .text_sm()
                .text_color(destructive_color())
                .into_element(),
            failure_hint(),
            failure_actions(nav, retry),
        ])
        .into_element(),
        Failure::Message(message) => setting_card(vec![
            text(message)
                .text_sm()
                .text_color(destructive_color())
                .into_element(),
            failure_hint(),
            failure_actions(nav, retry),
        ])
        .into_element(),
    }
}

fn done_card(outcome: Rc<Outcome>, nav: Nav, retry: Rc<dyn Fn()>) -> AnyElement {
    match outcome.outcome.report.clone() {
        Some(report) => dns_result_card(&report, &outcome).into_element(),
        None => failure_card(outcome_failure(&outcome.outcome), nav, retry).into_element(),
    }
}

fn dns_result_card(report: &ExplainReport, outcome: &Outcome) -> impl IntoElement {
    let dns = &report.premises.dns;
    let evidence =
        DnsEvidence::from_parts(&dns.mode, dns.resolved.as_deref(), dns.error.as_deref());
    let show_details = signal(false);
    let strategy_line = evidence.strategy_text(outcome.strategy);
    let strategy_mismatch = evidence.error.is_none()
        && evidence
            .addresses
            .as_ref()
            .is_some_and(|list| !outcome.strategy.unexpected_families(list).is_empty());
    let availability = evidence.availability_text();
    let availability_warn = evidence.error.is_some();
    let availability_ok = evidence
        .addresses
        .as_ref()
        .is_some_and(|list| !list.is_empty())
        && evidence.error.is_none()
        && !strategy_mismatch;
    let scope_line = format!("配置范围：{}", outcome.scope);
    let mut rows: Vec<AnyElement> = vec![
        view()
            .flex_row()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(micro_label_zh(format!("上次诊断：{}", outcome.target)))
            .child(micro_label_zh(scope_line))
            .into_element(),
        view()
            .flex_row()
            .items_center()
            .flex_wrap()
            .gap_3()
            .child(
                text(evidence.addresses_text())
                    .ui_heading()
                    .text_color(move || {
                        if availability_warn {
                            destructive_color()
                        } else {
                            theme().foreground
                        }
                    }),
            )
            .child(micro_label_zh(evidence.queried_text()))
            .into_element(),
    ];
    if outcome.has_hosts {
        let hosts_match = outcome.hosts_match;
        let (hosts_line, hosts_warn) = match hosts_match {
            Some(true) => (
                "Hosts 匹配：是（命中不代表访问了上游 DNS 服务器）".to_owned(),
                true,
            ),
            Some(false) => ("Hosts 匹配：否".to_owned(), false),
            None => (
                "Hosts 匹配：含 geosite 等本地无法判定的 Hosts 规则".to_owned(),
                true,
            ),
        };
        rows.push(
            text(hosts_line)
                .text_xs()
                .text_color(move || {
                    if hosts_warn {
                        warning_color()
                    } else {
                        theme().muted_foreground
                    }
                })
                .into_element(),
        );
    }
    rows.push(
        text(availability)
            .text_sm()
            .text_color(move || {
                if availability_warn {
                    destructive_color()
                } else if strategy_mismatch {
                    warning_color()
                } else if availability_ok {
                    crate::ui::success_color()
                } else {
                    warning_color()
                }
            })
            .into_element(),
    );
    let mut details = vec![
        format!("UDP:53 · {}", outcome.config_fact),
        evidence.allowed_text(),
    ];
    if strategy_mismatch {
        rows.push(
            text(strategy_line)
                .text_sm()
                .text_color(warning_color)
                .into_element(),
        );
    } else {
        details.push(strategy_line);
    }
    let addresses = evidence.addresses();
    if !addresses.is_empty() {
        details.push(format!("地址：{}", addresses.join(", ")));
    }
    details.extend(report.notes.iter().cloned());
    rows.push(micro_label_zh("独立内核报告，不代表实际流量分流。").into_element());
    let mut actions =
        view()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(disclosure_button(
                move || {
                    if show_details.get() {
                        "收起报告详情"
                    } else {
                        "查看报告详情"
                    }
                },
                show_details,
            ));
    let details_row = when(
        move || show_details.get(),
        move || {
            view()
                .test_id("dns-diag-report-details")
                .flex_col()
                .gap_1()
                .children(details.iter().map(|line| {
                    text(line.clone())
                        .text_xs()
                        .font_family(mono_family)
                        .text_color(move || theme().muted_foreground)
                }))
        },
    )
    .into_element();
    if let Some(toasts) = use_context::<crate::ui::Toasts>() {
        let mut snapshot = super::report::snapshot(report, None);
        snapshot["dns"]["hosts_match"] = serde_json::json!(outcome.hosts_match);
        snapshot["dns"]["query_strategy"] = serde_json::json!(outcome.strategy);
        snapshot["dns"]["scope"] = serde_json::json!({
            "kind": if outcome.selected.is_some() { "single" } else if outcome.server_count == 0 { "hosts_only" } else { "all" },
            "draft_server":outcome.selected.map(|index| index + 1),
            "draft_server_count":outcome.server_count,
            "hosts_configured":outcome.has_hosts,
            "cache_disabled":outcome.cache_disabled,
        });
        actions = actions.child(super::report::actions(snapshot, toasts));
    }
    view()
        .test_id("dns-diag-evidence")
        .flex_col()
        .gap_2()
        .children(rows)
        .child(actions)
        .child(details_row)
        .rounded(move || px(radius_tile()))
        .into_element()
}

#[derive(Clone, Copy)]
enum Tone {
    Good,
    Warn,
    Bad,
}

fn comparison_summary(outcome: &Outcome) -> (String, Tone) {
    let Some(report) = outcome.outcome.report.as_ref() else {
        return (outcome.outcome.failure_note(), Tone::Bad);
    };
    let dns = &report.premises.dns;
    let evidence =
        DnsEvidence::from_parts(&dns.mode, dns.resolved.as_deref(), dns.error.as_deref());
    let mismatch = evidence.addresses.as_ref().is_some_and(|list| {
        !list.is_empty() && !outcome.strategy.unexpected_families(list).is_empty()
    });
    let tone = if evidence.error.is_some() || mismatch {
        Tone::Bad
    } else if evidence
        .addresses
        .as_ref()
        .is_some_and(|list| !list.is_empty())
    {
        Tone::Good
    } else {
        Tone::Warn
    };
    let hosts_note = if outcome.hosts_match == Some(true) {
        "；Hosts 命中不代表访问上游"
    } else {
        ""
    };
    (
        format!(
            "{}；{}{hosts_note}",
            evidence.addresses_text(),
            evidence.availability_text()
        ),
        tone,
    )
}

fn comparison_card(outcomes: Vec<Rc<Outcome>>, latest_scope: Option<String>) -> impl IntoElement {
    let mut rows: Vec<AnyElement> =
        vec![
        micro_label_zh("诊断对照").into_element(),
        text("同一输入下各范围最近成功取得的报告。历史报告不是本次结果，取得报告不代表上游连通性。")
            .text_xs()
            .text_color(move || theme().muted_foreground)
            .into_element(),
    ];
    for item in outcomes {
        let current = latest_scope.as_ref() == Some(&item.scope);
        let title = if current {
            format!("{}（本次报告）", item.scope)
        } else {
            format!("{}（历史报告）", item.scope)
        };
        let detail = format!("目标 {}:53 · UDP · {}", item.target, item.config_fact);
        let (summary, tone) = comparison_summary(&item);
        rows.push(
            view()
                .flex_col()
                .gap_1()
                .px_2()
                .py_2()
                .rounded(move || px(radius_tile()))
                .bg(move || crate::ui::surface::selection_fill(current))
                .child(text(title).text_sm().text_color(move || theme().foreground))
                .child(
                    text(detail)
                        .text_xs()
                        .font_family(mono_family)
                        .text_color(move || theme().muted_foreground),
                )
                .child(text(summary).text_xs().text_color(move || match tone {
                    Tone::Bad => destructive_color(),
                    Tone::Warn => warning_color(),
                    Tone::Good => crate::ui::success_color(),
                }))
                .into_element(),
        );
    }
    setting_card(rows)
}

#[cfg(test)]
mod tests {
    #[cfg(not(target_arch = "wasm32"))]
    use super::DIAG_DEADLINE;
    use super::{
        DIAG_BUDGET_SECS, Failure, outcome_failure, plan_reason, scope_preview, valid_target,
    };
    use xrz_core::EXPLAIN_TIMEOUT;
    use xrz_core::ExplainOutcome;
    use xrz_model::{DnsPrefs, DnsServer};

    #[test]
    fn skipped_servers_use_first_as_last_resort_only_when_nothing_matches() {
        let mut dns = DnsPrefs::default();
        for address in ["192.0.2.1", "192.0.2.2"] {
            dns.servers.push(DnsServer {
                address: address.to_owned(),
                domains: vec!["full:other.test".to_owned()],
                skip_fallback: true,
            });
        }
        let plan = dns.plan_for("example.com");
        assert_eq!(plan.servers.len(), 1);
        assert_eq!(plan.servers[0].index, 0);
        assert_eq!(
            plan_reason(plan.servers[0].reason, dns.servers.len()),
            "未匹配且全部跳过回落，首台兜底"
        );
        assert_eq!(
            scope_preview(&dns, Some(1)),
            "下次诊断：仅 #2 192.0.2.2，不回落到其他服务器。"
        );
        let matched = dns.plan_for("other.test");
        assert_eq!(
            plan_reason(matched.servers[0].reason, dns.servers.len()),
            "域名匹配"
        );
        dns.servers.pop();
        let single = dns.plan_for("example.com");
        assert_eq!(
            plan_reason(single.servers[0].reason, dns.servers.len()),
            "唯一服务器"
        );
    }

    #[test]
    fn scope_without_servers_distinguishes_hosts_from_system_resolution() {
        let mut dns = DnsPrefs {
            disable_cache: true,
            ..Default::default()
        };
        assert_eq!(
            scope_preview(&dns, None),
            "使用系统解析，测试不代查系统解析器。"
        );
        dns.add_host("local.test", vec!["192.0.2.1".to_owned()])
            .expect("host");
        assert_eq!(
            scope_preview(&dns, None),
            "仅 Hosts 映射可返回地址，无上游服务器。"
        );
        assert_eq!(
            super::evidence::diagnostic_scope_label(&dns, None),
            "全部 Hosts（1 条）"
        );
    }

    #[test]
    fn dns_diagnostic_target_accepts_domain_only() {
        assert!(valid_target("example.com"));
        assert!(valid_target("sub.example.com"));
        assert!(!valid_target(""));
        assert!(!valid_target("example.com:53"));
        assert!(!valid_target("https://example.com"));
        assert!(!valid_target("example .com"));
    }

    #[test]
    fn dns_diagnostic_budget_matches_deadline_and_core_timeout() {
        assert_eq!(DIAG_BUDGET_SECS, EXPLAIN_TIMEOUT.as_secs() + 5);
        #[cfg(not(target_arch = "wasm32"))]
        assert_eq!(DIAG_DEADLINE.as_secs(), DIAG_BUDGET_SECS);
    }

    #[test]
    fn timed_out_outcome_is_not_a_generic_message() {
        let outcome = ExplainOutcome {
            ok: false,
            exit_code: None,
            timed_out: true,
            report: None,
            json: String::new(),
            output: "slow".to_owned(),
        };
        assert!(matches!(outcome_failure(&outcome), Failure::Timeout(_)));
        let failed = ExplainOutcome {
            ok: false,
            exit_code: Some(1),
            timed_out: false,
            report: None,
            json: String::new(),
            output: "boom".to_owned(),
        };
        assert!(matches!(outcome_failure(&failed), Failure::Message(_)));
    }
}

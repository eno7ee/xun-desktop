use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use nsh_base::{radio_group, theme};
use nsh_core::prelude::*;
#[cfg(not(target_arch = "wasm32"))]
use xrz_core::explain::{ReplayInputs, replay_with_inputs};
#[cfg(not(target_arch = "wasm32"))]
use xrz_core::{EXPLAIN_TIMEOUT, ExplainRequest, TempConfig, locate_kernel};
use xrz_core::{ExplainCertainty, ExplainOutcome, ExplainReport, ExplainRule, Network};
use xrz_model::{
    DnsPrefs, DomainStrategy, HTTP_INBOUND_TAG, Node, RoutingMode, RoutingPrefs, RoutingRule,
    RuleNetwork, RuleProtocol, SOCKS_INBOUND_TAG,
};

use crate::data::DataStore;
use crate::nav::Nav;
use crate::session::KernelSession;
use crate::settings_window::shared::{setting_card, setting_row, setting_row_dynamic_hint};
use crate::ui::{
    Toasts, Typography, default_button, destructive_button, destructive_color, micro_label_zh,
    mono_family, preference_switch, primary_button_dynamic, radio_chip, radius_tile, success_color,
    warning_color,
};

use super::evidence::{self, DnsEvidence, SniffEvidence};
use super::navigator::Jump;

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
struct DraftSnapshot {
    current: Option<String>,
    mode: RoutingMode,
    route: String,
    dns: String,
    rules: RoutingPrefs,
    nodes: Rc<Vec<Node>>,
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
#[derive(Clone, PartialEq)]
struct Outcome {
    result: ExplainOutcome,
    draft: Rc<DraftSnapshot>,
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
#[derive(Clone, PartialEq)]
enum Failure {
    EmptyTarget,
    InvalidTarget,
    NoNode,
    Cancelled,
    Timeout(String),
    Message(String),
}

#[cfg(not(target_arch = "wasm32"))]
const EXPLAIN_DEADLINE: std::time::Duration =
    std::time::Duration::from_secs(EXPLAIN_TIMEOUT.as_secs() + 5);

#[cfg(not(target_arch = "wasm32"))]
pub(super) struct ExplainJob<'a> {
    node: &'a Node,
    nodes: &'a [Node],
    settings: &'a xrz_model::Settings,
    data_dir: &'a std::path::Path,
    to: &'a str,
    network: Network,
    resolve: bool,
    inputs: ReplayInputs<'a>,
    cancel: &'a AtomicBool,
}

#[derive(Clone, Copy)]
pub(super) struct Panel {
    rules: Signal<RoutingPrefs>,
    dns: Signal<DnsPrefs>,
    target: Signal<String>,
    network: Signal<Network>,
    sniff_protocol: Signal<Option<RuleProtocol>>,
    inbound: Signal<&'static str>,
    source: Signal<String>,
    sniff_domain: Signal<String>,
    advanced: Signal<bool>,
    trial_rule: Signal<Option<String>>,
    resolve: Signal<bool>,
    simulate: Signal<bool>,
    state: Signal<State>,
    cancel_flag: Stored<Arc<AtomicBool>>,
    running: Signal<Option<serde_json::Value>>,
    #[cfg(not(target_arch = "wasm32"))]
    owner: nsh_core::element::reactive::Owner,
}

impl Panel {
    pub(super) fn new(rules: Signal<RoutingPrefs>, dns: Signal<DnsPrefs>, data: DataStore) -> Self {
        let session = use_context::<KernelSession>();
        let nav = use_context::<Nav>();
        let running = signal(session.as_ref().and_then(evidence::running_config));
        let panel = Self {
            rules,
            dns,
            target: signal(String::new()),
            network: signal(Network::Tcp),
            sniff_protocol: signal(None),
            inbound: signal(SOCKS_INBOUND_TAG),
            source: signal(String::new()),
            sniff_domain: signal(String::new()),
            advanced: signal(false),
            trial_rule: signal(None),
            resolve: signal(false),
            simulate: signal(false),
            state: signal(State::Idle),
            cancel_flag: stored(Arc::default()),
            running,
            #[cfg(not(target_arch = "wasm32"))]
            owner: nsh_core::element::reactive::Owner::current(),
        };
        let data_inputs = data.clone();
        let session_inputs = session.clone();
        let nav_inputs = nav;
        let inputs = computed(move || {
            let running = session_inputs.as_ref().and_then(evidence::running_config);
            let private = nav_inputs.is_some_and(|nav| nav.sharing());
            (
                data_inputs.current_node(),
                data_inputs.nodes(),
                data_inputs.kernel_config(),
                rules.get(),
                dns.get(),
                running,
                private,
            )
        });
        effect(move || {
            let (_, _, _, _, _, running, _) = inputs.get();
            panel.running.set(running);
            panel.invalidate();
        });
        panel
    }

    fn effective_rules(self) -> RoutingPrefs {
        let mut rules = self.rules.get();
        if self.simulate.get() {
            rules.mode = RoutingMode::Rules;
        }
        rules
    }

    pub(super) fn prefill(self, rule: &RoutingRule) {
        self.invalidate();
        let c = rule.resolved_conditions();
        self.resolve.set(false);
        self.simulate
            .set(self.rules.with(|p| p.mode != RoutingMode::Rules));
        self.trial_rule.set(Some(rule.id.clone()));
        self.sniff_domain.set(String::new());
        self.sniff_protocol.set(c.protocol);
        self.network.set(if c.network == RuleNetwork::Udp {
            Network::Udp
        } else {
            Network::Tcp
        });
        self.inbound.set(if c.inbound_tags == [HTTP_INBOUND_TAG] {
            HTTP_INBOUND_TAG
        } else {
            SOCKS_INBOUND_TAG
        });
        self.source
            .set(single_port(&c.source_ports).unwrap_or_default());
        self.advanced
            .set(!c.source_ports.is_empty() || !c.inbound_tags.is_empty());
        let host = match (c.domains.as_slice(), c.ips.as_slice()) {
            ([domain], _) => domain.strip_prefix("full:").map(str::to_owned),
            ([], [ip]) => ip.parse::<std::net::IpAddr>().ok().map(|addr| {
                if addr.is_ipv6() {
                    format!("[{addr}]")
                } else {
                    addr.to_string()
                }
            }),
            _ => None,
        };
        let port = single_port(&c.ports);
        self.target.set(match (host, port) {
            (Some(host), port) => format!("{host}:{}", port.unwrap_or_default()),
            _ => String::new(),
        });
    }

    fn extra_inputs(self) -> impl IntoElement {
        let inbound = radio_group().flex_row().gap_2().children(
            [(SOCKS_INBOUND_TAG, "SOCKS"), (HTTP_INBOUND_TAG, "HTTP")].map(|(tag, label)| {
                radio_chip(
                    label,
                    "试算入站",
                    || true,
                    move || self.inbound.get() == tag,
                    move || {
                        self.inbound.set(tag);
                        self.invalidate();
                    },
                )
            }),
        );
        let source = crate::ui::tech_input(self.source, "来源端口", move |v: &str| {
            self.source.set(v.to_owned());
            self.invalidate();
        })
        .test_id("explain-source")
        .placeholder("未指定");
        view()
            .gap_2()
            .child(setting_row("入站", inbound, ""))
            .child(setting_row("来源端口", source, "本机回环 · 1–65535"))
            .child(when(
                move || protocol_available(&self.effective_rules(), self.network.get()),
                move || {
                    let domain = crate::ui::tech_input(
                        self.sniff_domain,
                        "嗅探域名假设",
                        move |v: &str| {
                            self.sniff_domain.set(v.to_owned());
                            self.invalidate();
                        },
                    )
                    .test_id("explain-sniff-domain")
                    .placeholder("未指定");
                    setting_row("嗅探域名", domain, "仅假设路由目标")
                },
            ))
    }

    pub(super) fn panel(
        self,
        data: DataStore,
        nav: Nav,
        toasts: Toasts,
        jump: Jump,
    ) -> impl IntoElement {
        let run: Rc<dyn Fn()> = Rc::new({
            let data = data.clone();
            move || self.run(&data)
        });
        let submit_run = Rc::clone(&run);
        let retry = Rc::clone(&run);
        let cancel: Rc<dyn Fn()> = Rc::new(move || self.cancel());
        let running = move || matches!(self.state.get(), State::Running);
        let run_label = move || {
            if running() {
                "试算中…"
            } else {
                "开始试算"
            }
        };

        let network_chips = radio_group()
            .flex_row()
            .gap_2()
            .child(radio_chip(
                "TCP",
                "模拟网络",
                || true,
                move || self.network.get() == Network::Tcp,
                move || {
                    self.network.set(Network::Tcp);
                    self.invalidate();
                },
            ))
            .child(radio_chip(
                "UDP",
                "模拟网络",
                || true,
                move || self.network.get() == Network::Udp,
                move || {
                    self.network.set(Network::Udp);
                    self.invalidate();
                },
            ));

        let submitted = stored(false);
        let target_input = crate::ui::tech_input(self.target, "试算目标", move |text: &str| {
            self.target.set(text.to_owned());
            self.invalidate();
        })
        .submit_behavior(SubmitBehavior::Submit)
        .on_submit(move |_: &String| {
            submitted.replace(true);
            submit_run();
        })
        .on_blur(move || {
            submitted.replace(false);
        })
        .test_id("explain-target")
        .placeholder("example.com:443");

        let show_sniff_protocol =
            move || protocol_available(&self.effective_rules(), self.network.get());
        let sniff_protocol_row = when(show_sniff_protocol, move || {
            setting_row(
                "嗅探协议（假设）",
                radio_group()
                    .flex_row()
                    .gap_2()
                    .child(radio_chip(
                        "不假设",
                        "嗅探协议",
                        || true,
                        move || self.sniff_protocol.get().is_none(),
                        move || {
                            self.sniff_protocol.set(None);
                            self.invalidate();
                        },
                    ))
                    .child(radio_chip(
                        "HTTP",
                        "嗅探协议",
                        || true,
                        move || self.sniff_protocol.get() == Some(RuleProtocol::Http),
                        move || {
                            self.sniff_protocol.set(Some(RuleProtocol::Http));
                            self.invalidate();
                        },
                    ))
                    .child(radio_chip(
                        "TLS",
                        "嗅探协议",
                        || true,
                        move || self.sniff_protocol.get() == Some(RuleProtocol::Tls),
                        move || {
                            self.sniff_protocol.set(Some(RuleProtocol::Tls));
                            self.invalidate();
                        },
                    )),
                "协议假设 · 不是实测 · 不记录载荷、不改写拨号目标",
            )
            .into_element()
        })
        .into_element();

        view()
            .flex_col()
            .gap_3()
            .child(setting_card(vec![
                when(
                    move || self.rules.with(|r| r.mode != RoutingMode::Rules),
                    move || {
                        view()
                            .flex_row()
                            .flex_wrap()
                            .gap_2()
                            .items_center()
                            .child(
                                text(move || {
                                    self.rules.with(|r| {
                                        format!(
                                            "当前{} → {}",
                                            r.mode.label(),
                                            r.default_outbound_for_mode().label()
                                        )
                                    })
                                })
                                .text_xs(),
                            )
                            .child(radio_group().flex_row().gap_1().children(
                                [(false, "当前档"), (true, "规则档试算")].map(|(mode, label)| {
                                    radio_chip(
                                        label,
                                        "试算档位",
                                        || true,
                                        move || self.simulate.get() == mode,
                                        move || {
                                            self.simulate.set(mode);
                                            self.invalidate();
                                        },
                                    )
                                }),
                            ))
                    },
                )
                .into_element(),
                dynamic(move || {
                    let selected = self.trial_rule.get();
                    let prefs = self.rules.get();
                    let Some((i, rule)) = prefs
                        .rules
                        .iter()
                        .enumerate()
                        .find(|(_, r)| Some(&r.id) == selected.as_ref())
                    else {
                        return view().hidden();
                    };
                    let hint = if !rule.enabled {
                        " · 已停用"
                    } else if self.target.get().is_empty() {
                        " · 待填目标"
                    } else {
                        ""
                    };
                    view()
                        .flex_row()
                        .gap_2()
                        .items_center()
                        .child(
                            text(format!(
                                "#{} · {}{hint}",
                                i + 1,
                                super::advanced::conditions_summary(&rule.resolved_conditions())
                            ))
                            .ui_hint()
                            .flex_1()
                            .min_w_0()
                            .text_color(|| theme().foreground),
                        )
                        .child(super::compact_button(
                            "清除引用",
                            || true,
                            move || self.trial_rule.set(None),
                        ))
                })
                .into_element(),
                setting_row("目标", target_input, "").into_element(),
                setting_row("网络", network_chips, "").into_element(),
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .child(crate::ui::disclosure_button(
                        move || {
                            if self.advanced.get() {
                                "收起条件"
                            } else {
                                "更多条件"
                            }
                        },
                        self.advanced,
                    ))
                    .child(when(
                        move || {
                            !self.advanced.get()
                                && (self.inbound.get() != SOCKS_INBOUND_TAG
                                    || !self.source.get().trim().is_empty()
                                    || !self.sniff_domain.get().trim().is_empty())
                        },
                        move || {
                            text(move || {
                                let inbound = if self.inbound.get() == HTTP_INBOUND_TAG {
                                    "HTTP"
                                } else {
                                    "SOCKS"
                                };
                                let source = self.source.get();
                                let port = if source.trim().is_empty() {
                                    "未知"
                                } else {
                                    source.trim()
                                };
                                let sniff = if protocol_available(
                                    &self.effective_rules(),
                                    self.network.get(),
                                ) && !self.sniff_domain.get().trim().is_empty()
                                {
                                    " · 已假设嗅探域名"
                                } else {
                                    ""
                                };
                                format!("{inbound} · 来源端口 {port}{sniff}")
                            })
                            .ui_hint()
                            .text_color(|| theme().muted_foreground)
                        },
                    ))
                    .into_element(),
                when(move || self.advanced.get(), move || self.extra_inputs()).into_element(),
                sniff_protocol_row,
                setting_row(
                    "DNS 解析",
                    view()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .child(preference_switch(
                            "执行 DNS 解析",
                            move || self.resolve.get(),
                            || true,
                            move |next| {
                                self.resolve.set(next);
                                self.invalidate();
                            },
                        ))
                        .child(when(
                            move || self.resolve.get(),
                            || {
                                text("真实查询 · 可能联网")
                                    .ui_hint()
                                    .text_color(warning_color)
                            },
                        )),
                    "",
                )
                .into_element(),
                view()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .gap_3()
                    .child(when(running, || micro_label_zh("最多 15 秒")))
                    .child(when(running, move || {
                        let cancel = Rc::clone(&cancel);
                        destructive_button("取消试算", || true, move || cancel())
                    }))
                    .child(primary_button_dynamic(run_label, move || !running(), {
                        let run = Rc::clone(&run);
                        move || run()
                    }))
                    .into_element(),
            ]))
            .child(dynamic(move || match self.state.get() {
                State::Idle | State::Running => view().hidden().into_element(),
                State::Failed(failure) => {
                    explain_failure(failure, nav, Rc::clone(&retry)).into_element()
                }
                State::Done(outcome) => super::result_panel(
                    explain_result(
                        Rc::clone(&outcome),
                        self.running.get(),
                        nav,
                        toasts.clone(),
                        Rc::clone(&retry),
                        jump,
                    )
                    .into_element(),
                    submitted,
                ),
            }))
            .into_element()
    }

    pub(super) fn invalidate(self) {
        if !matches!(self.state.get_untracked(), State::Idle) {
            self.cancel_flag.get().store(true, Ordering::Relaxed);
            self.state.set(State::Idle);
        }
    }

    fn cancel(self) {
        if let Some(next) = cancel_state(&self.state.get()) {
            self.cancel_flag.get().store(true, Ordering::Relaxed);
            self.state.set(next);
        }
    }

    fn run(self, data: &DataStore) {
        if matches!(self.state.get(), State::Running) {
            return;
        }
        let to = self.target.get().trim().to_owned();
        if to.is_empty() {
            self.state.set(State::Failed(Failure::EmptyTarget));
            return;
        }
        if !valid_explain_target(&to) {
            self.state.set(State::Failed(Failure::InvalidTarget));
            return;
        }

        #[cfg(target_arch = "wasm32")]
        {
            let _ = (data, self.rules, self.dns);
            self.state.set(State::Failed(Failure::Message(
                "当前平台不支持内核解释器：请在桌面版使用。".to_owned(),
            )));
        }

        #[cfg(not(target_arch = "wasm32"))]
        {
            let net = self.network.get();
            let inbound = self.inbound.get();
            if inbound == HTTP_INBOUND_TAG && net == Network::Udp {
                self.state.set(State::Failed(Failure::Message(
                    "HTTP 入站仅支持 TCP。请改用 SOCKS 入站或 TCP。".into(),
                )));
                return;
            }
            let source = self.source.get();
            let source_port = if source.trim().is_empty() {
                None
            } else if let Some(port) = valid_port(source.trim()) {
                Some(port)
            } else {
                self.advanced.set(true);
                self.state.set(State::Failed(Failure::Message(
                    "来源端口应为 1–65535 的整数。".into(),
                )));
                return;
            };
            let rules = self.effective_rules();
            let sniff = protocol_available(&rules, net);
            let domain = self.sniff_domain.get().trim().to_owned();
            let sniff_domain = (sniff && !domain.is_empty()).then_some(domain);
            if sniff_domain
                .as_deref()
                .is_some_and(|d| !valid_explain_domain(d))
            {
                self.advanced.set(true);
                self.state.set(State::Failed(Failure::Message(
                    "嗅探域名只填写主机名，不含端口或路径。".into(),
                )));
                return;
            }
            let with_dns = self.resolve.get();
            let cancel = Arc::new(AtomicBool::new(false));
            self.cancel_flag.replace(Arc::clone(&cancel));
            let worker_cancel = Arc::clone(&cancel);
            self.state.set(State::Running);

            let protocol = if sniff {
                self.sniff_protocol.get()
            } else {
                None
            };
            let nodes = data.nodes();
            let mut settings = data.settings();
            let draft = Rc::new(DraftSnapshot {
                current: settings.current_node.clone(),
                mode: rules.mode,
                route: evidence::draft_route_fact(&rules),
                dns: evidence::draft_dns_fact(&self.dns.get()),
                rules: rules.clone(),
                nodes: Rc::clone(&nodes),
            });
            let node = settings
                .current_node
                .as_deref()
                .and_then(|id| nodes.iter().find(|node| node.id == id).cloned());
            let Some(node) = node else {
                self.state.set(State::Failed(Failure::NoNode));
                return;
            };
            settings.routing = rules;
            settings.dns = self.dns.get();
            let data_dir = data.dir();
            let nodes_for_thread = (*nodes).clone();

            let (sender, receiver) = std::sync::mpsc::channel();
            let spawned = std::thread::Builder::new()
                .name("xrz-explain".into())
                .spawn(move || {
                    let result = explain_assembled(ExplainJob {
                        node: &node,
                        nodes: &nodes_for_thread,
                        settings: &settings,
                        data_dir: &data_dir,
                        to: &to,
                        network: net,
                        resolve: with_dns,
                        inputs: ReplayInputs {
                            protocol: protocol.map(RuleProtocol::as_config_str),
                            inbound: Some(inbound),
                            source_port,
                            sniff_domain: sniff_domain.as_deref(),
                        },
                        cancel: &worker_cancel,
                    });
                    let _ = sender.send(result);
                });
            if let Err(error) = spawned {
                self.state.set(State::Failed(Failure::Message(
                    crate::io_copy::thread_spawn("解释", &error),
                )));
                return;
            }

            let state = self.state;
            let owner = self.owner;
            owner.run(move || {
                spawn(async move {
                    let deadline = std::time::Instant::now() + EXPLAIN_DEADLINE;
                    loop {
                        if cancel.load(Ordering::Relaxed) {
                            return;
                        }
                        match receiver.try_recv() {
                            Ok(result) => {
                                state.set(match result {
                                    Ok(outcome) if outcome.ok && outcome.report.is_some() => {
                                        State::Done(Rc::new(Outcome {
                                            result: outcome,
                                            draft: Rc::clone(&draft),
                                        }))
                                    }
                                    Ok(outcome) => State::Failed(outcome_failure(&outcome)),
                                    Err(message) => State::Failed(Failure::Message(message)),
                                });
                                return;
                            }
                            Err(std::sync::mpsc::TryRecvError::Empty) => {
                                if std::time::Instant::now() >= deadline {
                                    cancel.store(true, Ordering::Relaxed);
                                    state.set(State::Failed(Failure::Timeout(format!(
                                        "解释超时：内核未在 {} 秒内返回结论。",
                                        EXPLAIN_TIMEOUT.as_secs()
                                    ))));
                                    return;
                                }
                                timer(std::time::Duration::from_millis(50)).await;
                            }
                            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                                state.set(State::Failed(Failure::Message(
                                    "解释线程异常退出。".to_owned(),
                                )));
                                return;
                            }
                        }
                    }
                });
            });
        }
    }
}

fn cancel_state(current: &State) -> Option<State> {
    matches!(current, State::Running).then_some(State::Failed(Failure::Cancelled))
}

fn outcome_failure(outcome: &ExplainOutcome) -> Failure {
    if outcome.timed_out {
        return Failure::Timeout(outcome.failure_note());
    }
    let note = outcome.failure_note();
    if note.trim().is_empty() {
        Failure::Message("解释失败：内核未返回可解析的报告。".to_owned())
    } else {
        Failure::Message(note)
    }
}

fn valid_port(port: &str) -> Option<u16> {
    port.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| port.parse::<u16>().ok())
        .flatten()
        .filter(|p| *p != 0)
}

fn single_port(ports: &[String]) -> Option<String> {
    let [port] = ports else { return None };
    valid_port(port).map(|p| p.to_string())
}

fn valid_explain_target(input: &str) -> bool {
    let raw = input.trim();
    if raw.is_empty()
        || raw.chars().any(|ch| ch.is_whitespace() || ch.is_control())
        || raw.contains("://")
        || raw.contains('/')
        || raw.contains('?')
        || raw.contains('#')
        || raw.contains('@')
    {
        return false;
    }
    let port = if let Some(rest) = raw.strip_prefix('[') {
        let Some((host, tail)) = rest.split_once(']') else {
            return false;
        };
        let Some(port) = tail.strip_prefix(':') else {
            return false;
        };
        if host.parse::<std::net::Ipv6Addr>().is_err() {
            return false;
        }
        port
    } else {
        if raw.contains('[') || raw.contains(']') {
            return false;
        }
        let mut parts = raw.split(':');
        let Some(host) = parts.next() else {
            return false;
        };
        let Some(port) = parts.next() else {
            return false;
        };
        if parts.next().is_some() || host.is_empty() {
            return false;
        }
        if host.parse::<std::net::Ipv4Addr>().is_err() && !valid_explain_domain(host) {
            return false;
        }
        port
    };
    valid_port(port).is_some()
}

fn valid_explain_domain(host: &str) -> bool {
    if host.len() > 253 {
        return false;
    }
    let host = host.strip_suffix('.').unwrap_or(host);
    if host.is_empty() {
        return false;
    }
    if host
        .bytes()
        .all(|byte| byte.is_ascii_digit() || byte == b'.')
    {
        return false;
    }
    host.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            && !label.starts_with('-')
            && !label.ends_with('-')
    })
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

fn explain_failure(failure: Failure, nav: Nav, retry: Rc<dyn Fn()>) -> impl IntoElement {
    match failure {
        Failure::EmptyTarget => setting_card(vec![
            text("请输入目标，例如 example.com:443")
                .text_sm()
                .text_color(move || theme().muted_foreground)
                .into_element(),
            failure_actions(nav, retry),
        ])
        .into_element(),
        Failure::InvalidTarget => setting_card(vec![
            text("目标格式无效：请输入 host:port（域名、IPv4 或方括号 IPv6，端口 1–65535），例如 example.com:443 或 [::1]:443。")
                .text_sm()
                .text_color(destructive_color())
                .into_element(),
            failure_actions(nav, retry),
        ])
        .into_element(),
        Failure::NoNode => setting_card(vec![
            text("尚未选择节点。请先在控制台选择节点，草稿会保留。")
                .text_sm()
                .text_color(move || theme().muted_foreground)
                .into_element(),
            view()
                .flex_row()
                .gap_2()
                .flex_wrap()
                .child(default_button(
                    "去控制台选节点",
                    || true,
                    move || nav.close_settings(),
                ))
                .into_element(),
            failure_actions(nav, retry),
        ])
        .into_element(),
        Failure::Cancelled => setting_card(vec![
            text("已取消本次解释 · 已发出的 DNS 查询无法撤回")
                .text_sm()
                .text_color(warning_color)
                .into_element(),
            failure_actions(nav, retry),
        ])
        .into_element(),
        Failure::Timeout(message) | Failure::Message(message) => setting_card(vec![
            text(message)
                .text_sm()
                .text_color(destructive_color())
                .into_element(),
            failure_actions(nav, retry),
        ])
        .into_element(),
    }
}

fn explain_result(
    outcome: Rc<Outcome>,
    running: Option<serde_json::Value>,
    nav: Nav,
    toasts: Toasts,
    retry: Rc<dyn Fn()>,
    jump: Jump,
) -> impl IntoElement {
    let report = match outcome.result.report.clone() {
        Some(report) => report,
        None => {
            return explain_failure(outcome_failure(&outcome.result), nav, retry).into_element();
        }
    };
    let draft = Rc::clone(&outcome.draft);
    let rows: Vec<_> = draft
        .rules
        .indexed_active_rules()
        .map(|(index, _)| index)
        .collect();
    let hit = report
        .matched_rule()
        .and_then(|rule| rows.get(rule.index).copied());
    let details = signal(false);
    let long_trace = report.rules.len() > 5;
    let trace_open = signal(!long_trace);
    let path = explain_trace(&report, Rc::clone(&draft), nav, &rows, trace_open);
    let result = view()
        .test_id("explain-path")
        .flex_col()
        .gap_2()
        .child(crate::ui::hairline())
        .child(explain_conclusion(
            &report,
            outcome.draft.mode,
            Rc::clone(&draft),
            nav,
            hit,
            path,
            details,
        ))
        .child(
            view()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(
                    hit.filter(|_| draft.mode == RoutingMode::Rules)
                        .map(|index| {
                            let id = draft.rules.rules[index].id.clone();
                            super::compact_button(
                                format!("定位规则 #{}", index + 1),
                                || true,
                                move || jump.locate(id.clone()),
                            )
                        }),
                )
                .child(when(
                    move || long_trace,
                    move || disclosure(trace_open, "完整轨迹", "收起轨迹"),
                ))
                .child(disclosure(details, "匹配依据与运行对照", "收起依据与对照"))
                .child(super::report::actions(
                    super::report::snapshot(&report, Some((&draft.rules, &rows))),
                    toasts,
                )),
        )
        .child(when(
            move || details.get(),
            move || {
                view()
                    .gap_3()
                    .child(explain_premises(&report))
                    .child(explain_snapshot(&draft, running.clone()))
            },
        ));
    result.into_element()
}

fn disclosure(open: Signal<bool>, show: &'static str, hide: &'static str) -> impl IntoElement {
    super::compact_button(
        move || if open.get() { hide } else { show },
        || true,
        move || open.update(|v| *v = !*v),
    )
    .expandable(true)
    .expanded(move || open.get())
}

fn explain_conclusion(
    report: &ExplainReport,
    mode: RoutingMode,
    draft: Rc<DraftSnapshot>,
    nav: Nav,
    hit: Option<usize>,
    path: AnyElement,
    details: Signal<bool>,
) -> impl IntoElement {
    let matched = report
        .matched_rule()
        .map(|rule| (rule.index, rule.target.clone()));
    let outbound = report.decision.outbound.clone();
    let outbound_type = report.decision.outbound_type.clone();
    let certainty = report.certainty;
    let echo = format!(
        "上次试算：{}（{}）",
        report.input.to,
        report.input.network.to_uppercase()
    );
    let head = {
        let draft = Rc::clone(&draft);
        let outbound = outbound.clone();
        move || {
            let private = nav.sharing();
            let default_label = outbound_display(&outbound, &draft, private);
            match mode {
                RoutingMode::Global => {
                    format!("全局代理档位：走缺省出站（{default_label}）")
                }
                RoutingMode::Direct if matched.is_some() => {
                    format!("直连档位内置规则 → {default_label}")
                }
                RoutingMode::Direct => format!("走缺省出站（{default_label}）"),
                RoutingMode::Rules => match (&matched, hit) {
                    (Some((_, target)), Some(index)) => format!(
                        "命中规则 #{} → {}",
                        index + 1,
                        outbound_display(target, &draft, private)
                    ),
                    (Some(_), None) => format!("命中规则（序号无法对应）→ {default_label}"),
                    (None, _) => format!("走缺省出站（{default_label}）"),
                },
            }
        }
    };
    let technical_only = matches!(
        outbound.as_str(),
        xrz_model::DIRECT_OUTBOUND_TAG | xrz_model::BLOCK_OUTBOUND_TAG
    );
    let type_line = {
        let draft = Rc::clone(&draft);
        let outbound = outbound.clone();
        move || outbound_detail(&outbound, outbound_type.as_deref(), &draft, nav.sharing())
    };
    let missing_source = mode == RoutingMode::Rules
        && report.input.source.is_none()
        && draft
            .rules
            .active_rules()
            .any(|r| !r.conditions.source_ports.is_empty());
    let inbound = match report.input.inbound.as_str() {
        HTTP_INBOUND_TAG => "HTTP",
        SOCKS_INBOUND_TAG => "SOCKS",
        _ => "其他",
    };
    let mut boundary = format!("{} · {inbound} 入站", mode.label());
    if let Some((_, port)) = report
        .input
        .source
        .as_deref()
        .and_then(|s| s.rsplit_once(':'))
    {
        boundary.push_str(&format!(" · 来源端口{port}"));
    } else if missing_source {
        boundary.push_str(" · 来源端口未知");
    }

    let dns = &report.premises.dns;
    let dns_state =
        DnsEvidence::from_parts(&dns.mode, dns.resolved.as_deref(), dns.error.as_deref());
    let note = format!("DNS {}", dns_state.queried_text());
    let dns_error = dns.error.is_some();
    view().gap_2().children(vec![
        view()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .child(micro_label_zh(&echo))
            .child(certainty_badge(certainty))
            .into_element(),
        text(head)
            .test_id("explain-destination")
            .ui_heading()
            .text_color(move || theme().foreground)
            .into_element(),
        when(
            move || !technical_only || details.get(),
            move || {
                text(type_line.clone())
                    .text_xs()
                    .font_family(mono_family)
                    .text_color(move || theme().muted_foreground)
            },
        )
        .into_element(),
        when(
            move || certainty == ExplainCertainty::Assumption,
            || {
                text("含假设前提，结论仅供参考")
                    .text_xs()
                    .text_color(warning_color)
            },
        )
        .into_element(),
        view()
            .flex_row()
            .items_center()
            .flex_wrap()
            .gap_3()
            .child(micro_label_zh(note))
            .child(
                text("草稿模拟 · 非实际流量")
                    .text_xs()
                    .test_id("explain-evidence")
                    .text_color(move || theme().muted_foreground),
            )
            .into_element(),
        when(
            move || dns_error,
            || {
                text("解析出错，请查看匹配依据。")
                    .ui_hint()
                    .text_color(warning_color)
            },
        )
        .into_element(),
        view()
            .flex_row()
            .items_center()
            .gap_2()
            .child(crate::ui::icon_dynamic(
                crate::ui::IconName::Plug,
                16.0,
                || theme().foreground,
            ))
            .child(text(boundary).ui_label().text_color(|| theme().foreground))
            .into_element(),
        path,
        when(
            move || missing_source,
            || {
                text("有规则限制来源端口，请在更多条件中补充后再试算。")
                    .ui_hint()
                    .text_color(warning_color)
            },
        )
        .into_element(),
    ])
}

fn certainty_badge(certainty: ExplainCertainty) -> impl IntoElement {
    let (label, color) = match certainty {
        ExplainCertainty::Definitive => ("给定条件下确定", success_color()),
        ExplainCertainty::Assumption => ("含假设前提", warning_color()),
    };
    view()
        .test_id("explain-certainty")
        .child(crate::ui::semantic_chip(
            move || label.to_owned(),
            move || color,
        ))
}

fn explain_trace(
    report: &ExplainReport,
    draft: Rc<DraftSnapshot>,
    nav: Nav,
    indices: &[usize],
    open: Signal<bool>,
) -> AnyElement {
    let mut rows: Vec<AnyElement> = Vec::new();
    match draft.mode {
        RoutingMode::Global => {
            let outbound = report.decision.outbound.clone();
            let draft = Rc::clone(&draft);
            rows.push(
                text(move || {
                    format!(
                        "全局代理档位不采用规则表：全部流量走缺省出站（{}）。",
                        outbound_display(&outbound, &draft, nav.sharing())
                    )
                })
                .text_sm()
                .text_color(move || theme().muted_foreground)
                .into_element(),
            );
        }
        RoutingMode::Direct => {
            let outbound = report.decision.outbound.clone();
            let draft = Rc::clone(&draft);
            rows.push(
                text(move || {
                    format!(
                        "直连档位使用内置全端口直连规则，不采用用户规则表：全部流量走缺省出站（{}）。",
                        outbound_display(&outbound, &draft, nav.sharing())
                    )
                })
                .text_sm()
                .text_color(move || theme().muted_foreground)
                .into_element(),
            );
        }
        RoutingMode::Rules if report.rules.is_empty() => {
            let outbound = report.decision.outbound.clone();
            let draft = Rc::clone(&draft);
            rows.push(
                text(move || {
                    format!(
                        "当前草稿没有启用的规则：全部流量走缺省出站（{}）。",
                        outbound_display(&outbound, &draft, nav.sharing())
                    )
                })
                .text_sm()
                .text_color(move || theme().muted_foreground)
                .into_element(),
            );
        }
        RoutingMode::Rules => {
            let rules = report.rules.clone();
            let indices = indices.to_vec();
            rows.push(
                dynamic(move || {
                    let expanded = open.get();
                    let mut trace = view().gap_1().test_id("explain-trace");
                    if !expanded {
                        let visited = rules.iter().filter(|rule| rule.evaluated).count();
                        trace = trace.child(micro_label_zh(format!(
                            "已评估 {visited}/{} 条规则",
                            rules.len()
                        )));
                    }
                    trace.children(rules.iter().filter(|rule| expanded || rule.matched).map(
                        |rule| {
                            rule_trace_row(
                                rule,
                                Rc::clone(&draft),
                                nav,
                                indices.get(rule.index).copied(),
                            )
                        },
                    ))
                })
                .into_element(),
            );
        }
    }
    view()
        .ml_2()
        .border_l_1()
        .border_color(|| theme().border)
        .pl_3()
        .children(rows)
        .into_element()
}

fn rule_trace_row(
    rule: &ExplainRule,
    draft: Rc<DraftSnapshot>,
    nav: Nav,
    index: Option<usize>,
) -> AnyElement {
    let matched = rule.matched;
    let target = rule.target.clone();
    let summary = index
        .and_then(|i| draft.rules.rules.get(i))
        .map(|entry| {
            let mut label = super::rule_title(entry);
            if !entry.pattern.is_empty() && !entry.conditions.is_empty() {
                label.push_str(" · ");
                label.push_str(&super::advanced::conditions_summary(&entry.conditions));
            }
            label
        })
        .unwrap_or_else(|| rule.summary.clone());
    let verdict = if matched {
        ("命中".to_owned(), success_color())
    } else if !rule.evaluated {
        ("未到达".to_owned(), theme().muted_foreground)
    } else if let Some(dim) = rule.first_miss_dimension.as_deref() {
        (
            format!("未命中（{}）", dimension_label(dim)),
            theme().muted_foreground,
        )
    } else {
        ("未命中".to_owned(), theme().muted_foreground)
    };
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .px_2()
        .py_1()
        .rounded(move || px(radius_tile()))
        .bg(move || crate::ui::surface::selection_fill(matched))
        .child(crate::ui::icon_dynamic(
            if matched {
                crate::ui::IconName::Check
            } else if rule.evaluated {
                crate::ui::IconName::Clear
            } else {
                crate::ui::IconName::Ellipsis
            },
            14.0,
            move || {
                if matched {
                    success_color()
                } else {
                    theme().muted_foreground
                }
            },
        ))
        .child(
            text(index.map_or_else(|| "—".into(), |i| format!("#{}", i + 1)))
                .text_xs()
                .font_family(mono_family)
                .text_color(move || theme().muted_foreground)
                .w(px(28.0)),
        )
        .child(
            text(summary)
                .text_sm()
                .font_family(mono_family)
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(move || theme().foreground),
        )
        .child(
            text(move || outbound_display(&target, &draft, nav.sharing()))
                .text_xs()
                .max_w(px(144.0))
                .truncate()
                .px_2()
                .py_1()
                .rounded(move || px(radius_tile()))
                .bg(move || theme().muted)
                .text_color(move || theme().foreground),
        )
        .child(
            text(verdict.0)
                .text_xs()
                .min_w(px(84.0))
                .text_color(verdict.1),
        )
        .into_element()
}

fn dns_result(mode: &str, addresses: Option<&[std::net::IpAddr]>, failed: bool) -> String {
    if failed {
        return "（查询失败，请检查 DNS 设置）".to_owned();
    }
    match addresses {
        Some([]) => "（查询无地址）".to_owned(),
        Some(ips) => ips
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", "),
        None if mode == "no-resolve" => "（未发生查询）".to_owned(),
        None => "（未报告查询结果）".to_owned(),
    }
}

fn explain_premises(report: &ExplainReport) -> impl IntoElement {
    let dns_mode = report.premises.dns.mode.clone();
    let dns = &report.premises.dns;
    let resolved = dns_result(&dns_mode, dns.resolved.as_deref(), dns.error.is_some());
    let evidence =
        DnsEvidence::from_parts(&dns_mode, dns.resolved.as_deref(), dns.error.as_deref());
    let evidence_allowed = evidence.allowed_text();
    let evidence_queried = evidence.queried_text().to_owned();
    let evidence_addresses = evidence.addresses_text();
    let (dns_label, dns_hint) = match dns_mode.as_str() {
        "resolve" => ("允许解析", "允许按草稿 DNS 设置查询，实际结果以报告为准"),
        "no-resolve" => ("未解析", "不解析域名，直接输入的 IP 仍可命中"),
        _ => ("解析模式未知", "请核对内核报告中的 DNS 模式与查询结果"),
    };
    let sniffing = &report.premises.sniffing;
    let sniff_evidence = SniffEvidence::from_parts(
        sniffing.enabled,
        &sniffing.dest_override,
        sniffing.route_only,
        sniffing.assumed_protocol.as_deref(),
        sniffing.assumed_domain.as_deref(),
        sniffing.assumed_no_hit,
    );
    let sniff_value = sniff_evidence.state_text();
    let sniff_assumption = sniff_evidence.assumption_text();
    let sniff_assumed = sniff_evidence.is_assumed();

    let strategy_hint = DomainStrategy::from_config_str(&report.premises.domain_strategy)
        .map(|strategy| strategy.detail().to_owned())
        .unwrap_or_else(|| {
            format!(
                "内核报告了未识别的域名策略：{}",
                report.premises.domain_strategy
            )
        });
    let mut rows = vec![
        setting_row_dynamic_hint(
            "匹配策略",
            text(report.premises.domain_strategy.clone())
                .text_sm()
                .font_family(mono_family)
                .text_color(move || theme().foreground)
                .into_element(),
            text(strategy_hint)
                .ui_hint()
                .text_color(move || theme().muted_foreground)
                .into_element(),
        )
        .into_element(),
        setting_row(
            "DNS 模式",
            view()
                .flex_col()
                .items_start()
                .gap_1()
                .child(
                    text(format!("{}（{}）", dns_label, dns_mode))
                        .text_sm()
                        .font_family(mono_family)
                        .text_color(move || theme().foreground),
                )
                .child(
                    text(resolved)
                        .text_xs()
                        .font_family(mono_family)
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    text(evidence_allowed)
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    text(evidence_queried)
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    text(evidence_addresses)
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                ),
            dns_hint,
        )
        .into_element(),
        setting_row_dynamic_hint(
            "sniffing",
            view()
                .flex_col()
                .items_start()
                .gap_1()
                .child(
                    text(sniff_value)
                        .text_sm()
                        .text_color(move || theme().foreground),
                )
                .child(text(sniff_assumption).text_xs().text_color(move || {
                    if sniff_assumed {
                        warning_color()
                    } else {
                        theme().muted_foreground
                    }
                })),
            text(SniffEvidence::BOUNDARY)
                .ui_hint()
                .text_color(move || theme().muted_foreground)
                .into_element(),
        )
        .into_element(),
    ];
    if !report.notes.is_empty() {
        for note in &report.notes {
            rows.push(
                text(format!("· {note}"))
                    .text_xs()
                    .text_color(move || theme().muted_foreground)
                    .into_element(),
            );
        }
    }
    setting_card(rows)
}

fn explain_snapshot(draft: &DraftSnapshot, running: Option<serde_json::Value>) -> impl IntoElement {
    let column = |title: &'static str, route: String, dns: String| {
        view()
            .flex_1()
            .min_w(px(212.0))
            .flex_col()
            .gap_2()
            .child(text(title).ui_label().text_color(|| theme().foreground))
            .child(text(route).ui_data().text_color(|| theme().foreground))
            .when(!dns.is_empty(), |v| {
                v.child(text(dns).ui_data().text_color(|| theme().foreground))
            })
    };
    let current = match running.as_ref() {
        Some(config) => column(
            "内核启动快照",
            format!(
                "{} · {}",
                evidence::domain_strategy_fact_from_config(config),
                evidence::rules_fact_from_config(config)
            ),
            evidence::dns_fact_from_config(config),
        ),
        None => column("内核启动快照", "无运行事实可对照".into(), String::new()),
    };
    view()
        .test_id("explain-snapshot")
        .flex_row()
        .flex_wrap()
        .gap_4()
        .child(column(
            "本次试算草稿",
            draft.route.clone(),
            draft.dns.clone(),
        ))
        .child(current.test_id("explain-running-snapshot"))
        .into_element()
}

fn outbound_word(tag: &str) -> &'static str {
    match tag {
        "" => "未确定",
        "proxy" => "代理",
        "direct" => "直连",
        "block" => "拦截",
        _ => "自定义出站",
    }
}

fn protocol_available(prefs: &RoutingPrefs, network: Network) -> bool {
    prefs.mode == RoutingMode::Rules && prefs.sniffing && network == Network::Tcp
}

fn fixed_outbound_label(tag: &str, draft: &DraftSnapshot, private: bool) -> Option<String> {
    if let Some(node_id) = evidence::fixed_node_for_tag(&draft.rules, tag) {
        if draft.nodes.iter().any(|node| node.id == node_id) {
            return Some(super::outlet_label(
                draft.nodes.as_slice(),
                &node_id,
                private,
            ));
        }
        return Some(if private {
            "固定出口（节点已隐藏）".to_owned()
        } else {
            format!("固定出口（{tag}）")
        });
    }
    tag.starts_with("fixed-").then(|| {
        if private {
            "固定出口（节点已隐藏）".to_owned()
        } else {
            format!("固定出口（{tag}）")
        }
    })
}

fn outbound_display(tag: &str, draft: &DraftSnapshot, private: bool) -> String {
    fixed_outbound_label(tag, draft, private).unwrap_or_else(|| outbound_word(tag).to_owned())
}

fn outbound_detail(
    tag: &str,
    outbound_type: Option<&str>,
    draft: &DraftSnapshot,
    private: bool,
) -> String {
    if tag == xrz_model::PROXY_OUTBOUND_TAG
        && let Some(id) = &draft.current
    {
        return format!(
            "跟随当前节点 · {}",
            super::outlet_label(&draft.nodes, id, private)
        );
    }
    if let Some(label) = fixed_outbound_label(tag, draft, private) {
        let base = format!("固定出口：{label} · 出站 tag {tag}");
        return match outbound_type {
            Some(kind) => format!("{base} · 类型 {kind}"),
            None => base,
        };
    }
    let tag_text = if tag.is_empty() {
        "（未确定）"
    } else {
        tag
    };
    match outbound_type {
        Some(kind) => format!("出站 tag {tag_text} · 类型 {kind}"),
        None => format!("出站 tag {tag_text}"),
    }
}

pub(super) fn dimension_label(dim: &str) -> &'static str {
    match dim {
        "domain" => "域名",
        "ip" => "IP",
        "port" => "端口",
        "network" => "网络",
        "sourcePort" => "源端口",
        "inboundTag" => "入站",
        "protocol" => "协议",
        _ => "其他维度",
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn explain_assembled(job: ExplainJob<'_>) -> Result<ExplainOutcome, String> {
    let cfg = xrz_model::assemble_with_nodes(Some(job.node), job.settings, job.nodes)
        .map_err(|error| format!("装配失败：{error}"))?;
    let json =
        serde_json::to_string_pretty(&cfg.json).map_err(|_| "配置生成失败，请重试".to_owned())?;
    let temp = TempConfig::write(json.as_bytes())
        .map_err(|error| format!("无法写入临时配置文件：{}", xrz_core::io_reason(&error)))?;
    let kernel =
        locate_kernel(job.data_dir).map_err(|error| crate::kernel_error::describe(&error))?;
    Ok(replay_with_inputs(
        &kernel,
        temp.path(),
        ExplainRequest {
            to: job.to,
            network: job.network,
            resolve: job.resolve,
        },
        EXPLAIN_TIMEOUT,
        job.inputs,
        Some(job.cancel),
    ))
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use xrz_model::{Flow, Network as ModelNetwork, Node, RoutingMode, RoutingPrefs, Security};

    use super::{
        DraftSnapshot, Failure, State, cancel_state, outbound_display, protocol_available,
        valid_explain_target,
    };

    #[test]
    fn dns_permission_is_not_evidence_of_a_lookup() {
        use super::dns_result;
        assert_eq!(dns_result("no-resolve", None, false), "（未发生查询）");
        assert_eq!(dns_result("resolve", None, false), "（未报告查询结果）");
        assert_eq!(dns_result("unknown", None, false), "（未报告查询结果）");
        assert_eq!(dns_result("resolve", Some(&[]), false), "（查询无地址）");
        assert_eq!(
            dns_result("resolve", Some(&["192.0.2.1".parse().unwrap()]), false),
            "192.0.2.1"
        );
        assert!(dns_result("resolve", None, true).contains("查询失败"));
    }

    #[test]
    fn only_a_running_explain_can_be_cancelled() {
        assert!(matches!(
            cancel_state(&State::Running),
            Some(State::Failed(Failure::Cancelled))
        ));
        assert!(cancel_state(&State::Idle).is_none());
        assert!(cancel_state(&State::Failed(Failure::EmptyTarget)).is_none());
    }

    #[test]
    fn explain_target_requires_host_port_without_scheme_or_path() {
        assert!(valid_explain_target("example.com:443"));
        assert!(valid_explain_target("sub.example.com:53"));
        assert!(valid_explain_target("1.1.1.1:53"));
        assert!(valid_explain_target("[::1]:443"));
        assert!(valid_explain_target("[2001:db8::1]:65535"));
        assert!(!valid_explain_target("example.com"));
        assert!(!valid_explain_target("example.com:"));
        assert!(!valid_explain_target(":443"));
        assert!(!valid_explain_target("example.com:0"));
        assert!(!valid_explain_target("example.com:65536"));
        assert!(!valid_explain_target("example.com:https"));
        assert!(!valid_explain_target("https://example.com:443"));
        assert!(!valid_explain_target("example.com:443/path"));
        assert!(!valid_explain_target("example.com:443?q=1"));
        assert!(!valid_explain_target("example.com:443#frag"));
        assert!(!valid_explain_target("user@example.com:443"));
        assert!(!valid_explain_target("::1:443"));
        assert!(!valid_explain_target("[::1]443"));
        assert!(!valid_explain_target("exa mple.com:443"));
        assert!(!valid_explain_target("-bad.example:443"));
        assert!(!valid_explain_target("999.999.999.999:443"));
    }

    #[test]
    fn timed_out_outcome_maps_to_timeout_failure() {
        let outcome = xrz_core::ExplainOutcome {
            ok: false,
            exit_code: None,
            timed_out: true,
            report: None,
            json: String::new(),
            output: "slow".to_owned(),
        };
        assert!(matches!(
            super::outcome_failure(&outcome),
            Failure::Timeout(_)
        ));
    }

    #[test]
    fn protocol_replay_requires_rules_sniffing_and_tcp() {
        let mut prefs = RoutingPrefs {
            sniffing: true,
            ..RoutingPrefs::default()
        };
        assert!(protocol_available(&prefs, super::Network::Tcp));
        assert!(!protocol_available(&prefs, super::Network::Udp));
        prefs.sniffing = false;
        assert!(!protocol_available(&prefs, super::Network::Tcp));
        prefs.sniffing = true;
        prefs.mode = RoutingMode::Global;
        assert!(!protocol_available(&prefs, super::Network::Tcp));
        prefs.mode = RoutingMode::Direct;
        assert!(!protocol_available(&prefs, super::Network::Tcp));
    }

    fn test_node(id: &str, name: &str, address: &str) -> Node {
        Node {
            id: id.to_owned(),
            name: name.to_owned(),
            address: address.to_owned(),
            port: 443,
            uuid: "secret-uuid-value".to_owned(),
            flow: Flow::None,
            network: ModelNetwork::Tcp,
            security: Security::None,
            reality: None,
            tls: None,
            transport: None,
            note: None,
        }
    }

    #[test]
    fn fixed_outbound_uses_bound_node_name_and_respects_privacy() {
        let mut prefs = RoutingPrefs::default();
        prefs.rules[0].fixed_node_id = Some("node-fixed".to_owned());
        let draft = DraftSnapshot {
            current: Some("node-current".into()),
            mode: RoutingMode::Rules,
            route: String::new(),
            dns: String::new(),
            rules: prefs,
            nodes: Rc::new(vec![
                test_node("node-current", "东京", "127.0.0.1"),
                test_node("node-fixed", "柏林", "198.51.100.7"),
            ]),
        };
        let label = outbound_display("fixed-1", &draft, false);
        assert!(label.contains("柏林"), "{label}");
        assert!(!label.contains("198.51.100.7"), "{label}");
        assert!(!label.contains("secret-uuid-value"), "{label}");

        let masked = outbound_display("fixed-1", &draft, true);
        assert!(!masked.contains("柏林"), "{masked}");
        assert!(!masked.contains("198.51.100.7"), "{masked}");
        assert!(!masked.contains("secret-uuid-value"), "{masked}");
        assert!(!masked.is_empty());

        let renamed = DraftSnapshot {
            nodes: Rc::new(vec![test_node("node-fixed", "新名称", "198.51.100.7")]),
            ..draft
        };
        let bound = outbound_display("fixed-1", &renamed, false);
        assert!(bound.contains("新名称"), "{bound}");
    }
}

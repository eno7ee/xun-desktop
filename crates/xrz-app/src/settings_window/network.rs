use nsh_base::theme;
use nsh_core::prelude::*;
use xrz_model::{SysProxyProtocols, default_bypass};

use crate::data::DataStore;
use crate::nav::Nav;
use crate::proxy::ProxyService;
use crate::session::{KernelSession, PortIssue};
use crate::switch::SwitchFlow;
use crate::ui::{
    Toasts, Typography, compact_button, default_button, meta_text, micro_label_zh, toggle_chip,
    warning_color,
};

use super::shared::{SaveError, save_bar, setting_group};

#[derive(Clone, Copy)]
pub(super) struct NetworkDraft {
    socks_text: Signal<String>,
    http_text: Signal<String>,
    bypass_text: Signal<String>,
    port_error: Signal<Option<String>>,
}

impl NetworkDraft {
    pub(super) fn bypass_changed(self, settings: &xrz_model::Settings) -> bool {
        parse_bypass(&self.bypass_text.get()) != settings.sysproxy.bypass
    }

    pub(super) fn ports_changed(self, settings: &xrz_model::Settings) -> bool {
        parse_ports(&self.socks_text.get(), &self.http_text.get()).ok()
            != Some((settings.socks_port, settings.http_port))
    }

    pub(super) fn new() -> Self {
        let data = use_context::<DataStore>().expect("DataStore context 由 App 提供");
        let saved = untracked(|| data.settings());
        Self {
            socks_text: signal(saved.socks_port.to_string()),
            http_text: signal(saved.http_port.to_string()),
            bypass_text: signal(saved.sysproxy.bypass.join(";")),
            port_error: signal(None),
        }
    }
}

pub(super) fn network_section(draft: NetworkDraft) -> impl IntoElement {
    super::shared::section_scroll(vec![
        ports(draft, None).into_element(),
        setting_group(
            "系统代理",
            "",
            vec![
                proxy_status().into_element(),
                proxy_notice().into_element(),
                protocols().into_element(),
                crate::ui::hairline().into_element(),
                bypass(draft).into_element(),
            ],
        )
        .into_element(),
    ])
}

#[derive(Clone, Copy)]
struct PortFields {
    draft: NetworkDraft,
    issue: Memo<Option<PortIssue>>,
    socks: ElementRef,
    http: ElementRef,
    repairing: Signal<bool>,
}

pub(super) fn ports(draft: NetworkDraft, children: Option<Children>) -> impl IntoElement {
    let data = use_context::<DataStore>().expect("DataStore");
    let session = use_context::<KernelSession>().expect("KernelSession");
    let nav = use_context::<Nav>().expect("Nav");
    use_context::<ProxyService>()
        .expect("ProxyService")
        .refresh_capability();
    let fields = PortFields {
        draft,
        issue: computed(move || session.port_issue_for(&data.settings())),
        socks: element_ref(),
        http: element_ref(),
        repairing: signal(false),
    };
    effect(move || {
        if let Some(issue) = nav.take_port_issue() {
            fields.repairing.set(true);
            after_answer(move || match issue {
                PortIssue::Socks(_) => fields.socks.focus(),
                PortIssue::Http(_) => fields.http.focus(),
                PortIssue::Unknown => {}
            });
        }
    });
    provide_context(fields);
    let rows = match children {
        Some(rows) => vec![rows.into_element()],
        None => vec![
            socks_port().into_element(),
            crate::ui::hairline().into_element(),
            http_port().into_element(),
            port_actions().into_element(),
        ],
    };
    setting_group("本地入站端口", "", rows)
}

#[component]
pub fn SocksPort() -> impl IntoElement {
    let PortFields {
        draft,
        issue,
        socks,
        ..
    } = use_context().expect("PortFields");
    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(when(
            move || issue.get() == Some(PortIssue::Unknown),
            || meta_text("上次启动时入站端口绑定失败"),
        ))
        .child(network_row(
            "SOCKS5 端口",
            port_input(
                draft.socks_text,
                draft.port_error,
                "socks-port",
                "SOCKS5 端口",
            )
            .element_ref(&socks),
            "",
            move || match issue.get() {
                Some(PortIssue::Socks(port)) => Some(port),
                _ => None,
            },
        ))
}

#[component]
pub fn HttpPort() -> impl IntoElement {
    let PortFields {
        draft, issue, http, ..
    } = use_context().expect("PortFields");
    network_row(
        "HTTP 端口",
        port_input(draft.http_text, draft.port_error, "http-port", "HTTP 端口").element_ref(&http),
        "HTTP / HTTPS 共用",
        move || match issue.get() {
            Some(PortIssue::Http(port)) => Some(port),
            _ => None,
        },
    )
}

#[component]
pub fn PortActions() -> impl IntoElement {
    let PortFields {
        draft, repairing, ..
    } = use_context().expect("PortFields");
    let data = use_context::<DataStore>().expect("DataStore context 由 App 提供");
    let session = use_context::<KernelSession>().expect("KernelSession context 由 App 提供");
    let flow = use_context::<SwitchFlow>().expect("SwitchFlow context 由 App 提供");
    let proxy = use_context::<ProxyService>().expect("ProxyService context 由 App 提供");
    let nav = use_context::<Nav>().expect("Nav context 由 App 提供");
    let toasts = use_context::<Toasts>().expect("Toasts context 由 App 提供");

    let NetworkDraft {
        socks_text,
        http_text,
        port_error,
        ..
    } = draft;

    let label = super::shared::save_label(
        move || parse_ports(&socks_text.get(), &http_text.get()).is_ok(),
        session.clone(),
        flow.clone(),
    );
    let save = {
        let (data, session, flow, toasts) =
            (data.clone(), session.clone(), flow.clone(), toasts.clone());
        move |receipt| {
            super::shared::save_parsed(
                &data,
                &session,
                &flow,
                &toasts,
                (port_error, receipt),
                move || parse_ports(&socks_text.get(), &http_text.get()),
                |values, (socks_port, http_port)| {
                    let label = match (
                        values.socks_port != socks_port,
                        values.http_port != http_port,
                    ) {
                        (true, false) => "SOCKS5 端口",
                        (false, true) => "HTTP 端口",
                        _ => "端口",
                    };
                    values.socks_port = socks_port;
                    values.http_port = http_port;
                    label
                },
            );
        }
    };
    let ports_dirty = {
        let data = data.clone();
        move || draft.ports_changed(&data.settings())
    };
    let proxy_blocks_ports = computed(move || {
        let changed = [
            (
                data.settings().socks_port,
                parse_port("SOCKS5", &socks_text.get()).ok(),
            ),
            (
                data.settings().http_port,
                parse_port("HTTP", &http_text.get()).ok(),
            ),
        ]
        .into_iter()
        .any(|(saved, edited)| edited.is_some_and(|edited| edited != saved));
        blocks_port_change(
            proxy.active(),
            proxy.state_blocked(),
            proxy.pending().is_some(),
            changed,
        )
    });

    let dirty = computed(ports_dirty);
    let ports_save = save_bar(
        move || !proxy_blocks_ports.get(),
        move || match label() {
            "保存并重启内核" => "保存端口并重启内核",
            _ => "保存端口",
        },
        save,
        SaveError::BelowActions(port_error),
        move || dirty.get(),
        ("端口", move |data: &DataStore| {
            let settings = data.settings();
            socks_text.set(settings.socks_port.to_string());
            http_text.set(settings.http_port.to_string());
        }),
    );

    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(when(
            move || proxy_blocks_ports.get(),
            move || {
                view()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(meta_text("代理状态待处理 · 端口草稿已保留"))
                    .child(default_button(
                        "回控制台检查系统代理",
                        || true,
                        move || nav.close_settings(),
                    ))
                    .into_element()
            },
        ))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_start()
                .gap_2()
                .child(when(
                    move || repairing.get(),
                    move || {
                        default_button(
                            "返回控制台",
                            move || !dirty.get(),
                            move || nav.close_settings(),
                        )
                    },
                ))
                .child(ports_save.flex_1().min_w(px(260.0))),
        )
}

pub(super) fn proxy_status() -> impl IntoElement {
    proxy_status_panel(
        &use_context().expect("ProxyService"),
        &use_context().expect("KernelSession"),
        &use_context().expect("Toasts"),
    )
    .into_element()
}

pub(super) fn proxy_notice() -> impl IntoElement {
    let ready = proxy_editable();
    when(
        move || !ready(),
        || meta_text("代理设置暂不可用 · 等待切换或回控制台核对"),
    )
}

pub(super) fn bypass(draft: NetworkDraft) -> impl IntoElement {
    let data = use_context::<DataStore>().expect("DataStore");
    let session = use_context::<KernelSession>().expect("KernelSession");
    let proxy = use_context::<ProxyService>().expect("ProxyService");
    let toasts = use_context::<Toasts>().expect("Toasts");
    let bypass_text = draft.bypass_text;
    let apply_bypass = {
        let (data, session, proxy, toasts) =
            (data.clone(), session.clone(), proxy.clone(), toasts.clone());
        move || {
            let bypass = parse_bypass(&bypass_text.get());
            bypass_text.set(bypass.join(";"));
            let mut prefs = data.settings().sysproxy;
            prefs.bypass = bypass;
            proxy.update_prefs(&session, &data, &toasts, prefs);
        }
    };
    let reset_bypass = move || {
        bypass_text.set(default_bypass().join(";"));
    };
    let bypass_dirty = {
        let data = data.clone();
        move || draft.bypass_changed(&data.settings())
    };
    network_columns(
        bypass_label(bypass_text),
        bypass_control(bypass_text, bypass_dirty, apply_bypass, reset_bypass),
    )
    .items_start()
}

pub(super) fn protocols() -> impl IntoElement {
    let data = use_context::<DataStore>().expect("DataStore");
    let session = use_context::<KernelSession>().expect("KernelSession");
    let proxy = use_context::<ProxyService>().expect("ProxyService");
    let toasts = use_context::<Toasts>().expect("Toasts");
    let set_protocols = {
        let (data, session, proxy) = (data.clone(), session.clone(), proxy.clone());
        move |next: SysProxyProtocols| {
            let mut prefs = data.settings().sysproxy;
            prefs.protocols = next;
            proxy.update_prefs(&session, &data, &toasts, prefs);
        }
    };
    network_columns(
        view()
            .flex_col()
            .gap_1()
            .child(
                text("接管协议")
                    .ui_label()
                    .text_color(|| theme().foreground),
            )
            .child(
                text({
                    let proxy = proxy.clone();
                    let session = session.clone();
                    let data = data.clone();
                    let editable = proxy_editable();
                    move || {
                        if !editable() {
                            return String::new();
                        }
                        let timing = if proxy.port_hint().is_some() {
                            "仅保存偏好"
                        } else if proxy.active()
                            && session.socks_port().is_some()
                            && session.http_port().is_some()
                        {
                            "更改后立即应用"
                        } else {
                            "下次接管生效"
                        };
                        if data.settings().sysproxy.protocols.is_last_on(true) {
                            format!("{timing} · 至少保留一项")
                        } else {
                            timing.to_owned()
                        }
                    }
                })
                .ui_hint()
                .text_color(|| theme().muted_foreground),
            ),
        protocol_choices(data, set_protocols),
    )
}

fn proxy_status_panel(
    proxy: &ProxyService,
    session: &KernelSession,
    toasts: &Toasts,
) -> impl IntoElement {
    let detail_proxy = proxy.clone();
    let detail_session = session.clone();
    let conflict_proxy = proxy.clone();
    let check_enabled = proxy.clone();
    let check_action = proxy.clone();
    let check_toasts = toasts.clone();
    view()
        .w_full()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(
            text(move || detail_proxy.status_detail(&detail_session))
                .test_id("sysproxy-status-detail")
                .flex_1()
                .min_w(px(180.0))
                .ui_hint()
                .text_color(move || {
                    if conflict_proxy.has_conflicts() {
                        warning_color()
                    } else {
                        theme().muted_foreground
                    }
                }),
        )
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    compact_button(
                        "只读核对",
                        move || check_enabled.can_readonly_check(),
                        move || check_action.readonly_check(&check_toasts),
                    )
                    .test_id("sysproxy-readonly-check"),
                )
                .child(when(
                    {
                        let proxy = proxy.clone();
                        move || proxy.network_changed()
                    },
                    || meta_text("网络已变化"),
                )),
        )
}

fn network_row(
    label: &'static str,
    control: impl IntoElement,
    hint: &'static str,
    failed_port: impl Fn() -> Option<u16> + 'static,
) -> impl IntoElement {
    network_columns(
        view()
            .flex_col()
            .gap_1()
            .child(
                text(label)
                    .ui_label()
                    .text_color(move || theme().foreground),
            )
            .child(dynamic(move || match failed_port() {
                Some(port) => Some(
                    view()
                        .flex_row()
                        .gap_1()
                        .items_center()
                        .child(
                            view()
                                .size(px(6.0))
                                .rounded_full()
                                .flex_shrink_0()
                                .bg(crate::ui::destructive_color),
                        )
                        .child(meta_text(format!("上次启动时，{port} 绑定失败")))
                        .into_element(),
                ),
                None => (!hint.is_empty()).then(|| meta_text(hint).into_element()),
            })),
        control,
    )
}

fn network_columns(label: impl IntoElement, control: impl IntoElement) -> View {
    view()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap_4()
        .child(
            view()
                .w(relative(0.40))
                .min_w(px(136.0))
                .flex_shrink_0()
                .child(label),
        )
        .child(
            view()
                .flex_1()
                .min_w(px(180.0))
                .flex_col()
                .items_end()
                .child(control),
        )
}

fn port_input(
    value: Signal<String>,
    error: Signal<Option<String>>,
    test_id: &'static str,
    label: &'static str,
) -> nsh_ui::InputElement {
    let clear = move || error.set(None);
    crate::ui::tech_input(value, label, move |text: &str| {
        value.set(text.to_owned());
        clear();
    })
    .test_id(test_id)
    .w(px(104.0))
}

fn protocol_choices(
    data: DataStore,
    on_change: impl Fn(SysProxyProtocols) + Clone + 'static,
) -> impl IntoElement {
    type IsOn = fn(&SysProxyProtocols) -> bool;
    type Flip = fn(&mut SysProxyProtocols);
    const PROTOCOLS: [(&str, IsOn, Flip); 3] = [
        (
            "HTTP",
            |protocols| protocols.http,
            |protocols| protocols.http = !protocols.http,
        ),
        (
            "HTTPS",
            |protocols| protocols.https,
            |protocols| protocols.https = !protocols.https,
        ),
        (
            "SOCKS",
            |protocols| protocols.socks,
            |protocols| protocols.socks = !protocols.socks,
        ),
    ];
    view()
        .flex_row()
        .items_center()
        .flex_wrap()
        .w(px(super::shared::CHOICE_WIDTH))
        .max_w(relative(1.0))
        .justify_between()
        .gap_1()
        .children(PROTOCOLS.map(|(label, is_on, toggle)| {
            super::shared::choice_cell(protocol_chip(
                label,
                data.clone(),
                is_on,
                toggle,
                on_change.clone(),
            ))
        }))
}

fn protocol_chip(
    label: &'static str,
    data: DataStore,
    is_on: fn(&SysProxyProtocols) -> bool,
    toggle: fn(&mut SysProxyProtocols),
    on_change: impl Fn(SysProxyProtocols) + 'static,
) -> impl IntoElement {
    let can_edit = proxy_editable();
    let for_disabled = data.clone();
    let for_selected = data.clone();
    let for_press = data.clone();
    toggle_chip(
        label,
        move || {
            let protocols = for_disabled.settings().sysproxy.protocols;
            can_edit() && !protocols.is_last_on(is_on(&protocols))
        },
        move || is_on(&for_selected.settings().sysproxy.protocols),
        move || {
            let mut next = for_press.settings().sysproxy.protocols;
            toggle(&mut next);
            on_change(next);
        },
    )
}

fn proxy_editable() -> impl Fn() -> bool + Clone {
    let proxy = use_context::<ProxyService>().expect("ProxyService");
    let session = use_context::<KernelSession>().expect("KernelSession");
    let flow = use_context::<SwitchFlow>().expect("SwitchFlow");
    move || proxy.can_update_prefs(&session) && flow.pending().is_none()
}

fn bypass_label(value: Signal<String>) -> View {
    let expanded = signal(false);
    let entries = computed(move || value.with(|text| parse_bypass(text)));
    view()
        .flex_col()
        .gap_1()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    text("绕过列表")
                        .ui_label()
                        .text_color(|| theme().foreground),
                )
                .child(
                    crate::ui::compact_button(
                        move || {
                            entries.with(|items| {
                                if expanded.get() {
                                    "收起".to_owned()
                                } else {
                                    format!("{} 项", items.len())
                                }
                            })
                        },
                        move || expanded.get() || entries.with(|items| !items.is_empty()),
                        move || expanded.update(|open| *open = !*open),
                    )
                    .expandable(true)
                    .expanded(move || expanded.get())
                    .test_id("bypass-items")
                    .min_w(|| px(24.0 + 32.0 * font_scale()))
                    .accessibility_label(move || {
                        Some(SharedString::from(if expanded.get() {
                            "收起绕过条目".to_owned()
                        } else {
                            format!("查看绕过条目：{} 项", entries.with(Vec::len))
                        }))
                    }),
                ),
        )
        .child(meta_text("用分号或换行分隔"))
        .child(when(
            move || expanded.get(),
            move || {
                dynamic(move || {
                    let items = entries.get();
                    let count = items.len();
                    view()
                        .flex_col()
                        .gap_1()
                        .children(items.into_iter().take(12).map(move |item| {
                            let label = format!("移除绕过条目 {item}");
                            view()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(
                                    text(item.clone())
                                        .ui_data()
                                        .min_w_0()
                                        .flex_1()
                                        .text_color(|| theme().foreground),
                                )
                                .child(
                                    crate::ui::small_icon_button(label, move || {
                                        let mut next = entries.get_untracked();
                                        next.retain(|entry| entry != &item);
                                        value.set(next.join(";"));
                                    })
                                    .w(px(32.0))
                                    .h(px(32.0))
                                    .child(
                                        crate::ui::icon_dynamic(
                                            crate::ui::IconName::Clear,
                                            14.0,
                                            || theme().muted_foreground,
                                        ),
                                    ),
                                )
                        }))
                        .when(count > 12, |v| {
                            v.child(meta_text(format!("另有 {} 项 · 在文本框编辑", count - 12)))
                        })
                })
            },
        ))
}

fn bypass_control(
    value: Signal<String>,
    dirty: impl Fn() -> bool + 'static,
    apply: impl Fn() + Clone + 'static,
    reset: impl Fn() + 'static,
) -> impl IntoElement {
    let data = use_context::<DataStore>().expect("DataStore");
    let can_edit = proxy_editable();
    let can_submit = can_edit.clone();
    let submit = apply.clone();
    let dirty: std::rc::Rc<dyn Fn() -> bool> = std::rc::Rc::new(dirty);
    let dirty_for_hint = std::rc::Rc::clone(&dirty);
    let dirty_for_button = std::rc::Rc::clone(&dirty);
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(
            view().flex_row().flex_wrap().items_center().gap_2().child(
                crate::ui::text_area(value, "localhost;127.0.0.1", "绕过列表", move |text| {
                    value.set(text)
                })
                .test_id("sysproxy-bypass")
                .flex_1()
                .h(px(80.0))
                .on_submit(move |_: &String| {
                    if can_submit() {
                        submit();
                    }
                })
                .min_w(px(160.0)),
            ),
        )
        .child(when(
            move || value.get().chars().all(|c| c == ';' || c.is_whitespace()),
            || meta_text("留空不绕过任何地址。"),
        ))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .justify_end()
                .gap_2()
                .child(default_button(
                    "应用绕过列表",
                    move || can_edit() && dirty_for_button(),
                    apply,
                ))
                .child(default_button("恢复默认", || true, reset))
                .child(default_button(
                    "放弃绕过更改",
                    move || dirty(),
                    move || value.set(data.settings().sysproxy.bypass.join(";")),
                )),
        )
        .child(when(
            move || dirty_for_hint(),
            || micro_label_zh("尚未应用"),
        ))
}

fn blocks_port_change(active: bool, leftover: bool, pending: bool, changed: bool) -> bool {
    changed && (active || leftover || pending)
}

fn parse_bypass(text: &str) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<String> = Vec::new();
    for entry in text.split([';', '\n', '\r']) {
        let entry = entry.trim();
        if entry.is_empty() || !seen.insert(entry) {
            continue;
        }
        out.push(entry.to_owned());
    }
    out
}

fn parse_ports(socks: &str, http: &str) -> Result<(u16, u16), String> {
    let socks = parse_port("SOCKS5", socks)?;
    let http = parse_port("HTTP", http)?;
    xrz_model::validate_local_ports(socks, http)?;
    Ok((socks, http))
}

fn parse_port(label: &str, text: &str) -> Result<u16, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err(format!("{label} 端口不能为空"));
    }
    text.parse::<u16>()
        .map_err(|_| format!("{label} 端口需为 1–65535 的整数"))
}

#[cfg(test)]
mod tests {
    use super::{blocks_port_change, parse_bypass};

    #[test]
    fn port_change_is_blocked_while_the_system_proxy_owns_or_is_changing_the_ports() {
        assert!(blocks_port_change(true, false, false, true));
        assert!(blocks_port_change(false, true, false, true));
        assert!(blocks_port_change(false, false, true, true));
        assert!(!blocks_port_change(true, true, true, false));
        assert!(!blocks_port_change(false, false, false, true));
    }

    #[test]
    fn bypass_accepts_semicolons_newlines_and_deduplicates() {
        assert_eq!(
            parse_bypass(" localhost ; 10.*\r\n\nlocalhost; ::1\n 10.* "),
            vec!["localhost".to_owned(), "10.*".to_owned(), "::1".to_owned()]
        );
        assert!(parse_bypass(" ; \n\r\n ").is_empty());
    }
}

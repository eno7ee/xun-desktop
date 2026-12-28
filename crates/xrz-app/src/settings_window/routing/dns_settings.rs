use std::rc::Rc;

use nsh_base::theme;
use nsh_core::prelude::*;
use xrz_model::routing::parse_domain_list;
use xrz_model::{DnsHost, DnsPrefs};

use crate::settings_window::shared::{
    dialog_footer, form_dialog, inline_error, setting_card, setting_row, setting_row_dynamic_hint,
};
use crate::ui::{Toasts, Typography, compact_button, mono_family, primary_button_dynamic};

pub(super) const DNS_PRESETS: [(&str, &str); 4] = [
    ("阿里 DNS", "udp://223.5.5.5:53"),
    ("腾讯 DNS", "udp://119.29.29.29:53"),
    ("Cloudflare", "https://cloudflare-dns.com/dns-query"),
    ("Google", "https://dns.google/dns-query"),
];

pub(super) type EditHost = Rc<dyn Fn(Option<(usize, DnsHost)>)>;

pub(super) fn preset_row(dns: Signal<DnsPrefs>, toasts: Toasts) -> impl IntoElement {
    let buttons = DNS_PRESETS
        .iter()
        .map(|&(name, address)| {
            let toasts = toasts.clone();
            compact_button(
                name,
                || true,
                move || {
                    let mut prefs = dns.get();
                    match prefs.add_server(address.to_owned(), Vec::new(), false) {
                        Ok(()) => {
                            dns.set(prefs);
                        }
                        Err(reason) if reason.contains("已存在") => {
                            toasts.info(format!("{name} 预设已在列表中"));
                        }
                        Err(reason) => toasts.failure("无法添加 DNS 预设", reason),
                    }
                },
            )
        })
        .collect::<Vec<_>>();
    setting_row(
        "常用预设",
        view()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_2()
            .children(buttons),
        "",
    )
}

pub(super) fn cache_row(dns: Signal<DnsPrefs>) -> impl IntoElement {
    let empty = move || dns.with(|prefs| prefs.servers.is_empty() && prefs.hosts.is_empty());
    let toggle = crate::ui::segmented_choice(
        "DNS 缓存",
        [(false, "内核默认", "内核默认"), (true, "禁用", "禁用")],
        move || dns.with(|prefs| prefs.disable_cache),
        || true,
        move |disabled| dns.update(|prefs| prefs.disable_cache = disabled),
    );
    setting_row_dynamic_hint(
        "DNS 缓存",
        toggle,
        when(
            move || empty() || dns.with(|p| p.disable_cache),
            move || {
                text(move || {
                    if empty() {
                        "添加服务器或 Hosts 后生效"
                    } else {
                        "不清空当前缓存"
                    }
                })
                .ui_hint()
                .text_color(|| theme().muted_foreground)
            },
        )
        .into_element(),
    )
}

pub(super) fn hosts_section(dns: Signal<DnsPrefs>, open_host: EditHost) -> impl IntoElement {
    let add_host = {
        let open_host = open_host.clone();
        move || open_host(None)
    };
    view()
        .test_id("dns-hosts")
        .flex_col()
        .gap_2()
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    view()
                        .flex_col()
                        .gap_1()
                        .child(
                            text("静态 Hosts")
                                .ui_section()
                                .text_color(|| theme().foreground),
                        )
                        .child(when(
                            move || dns.with(|p| !p.hosts.is_empty()),
                            move || {
                                text(move || {
                                    dns.with(|prefs| {
                                        if prefs.servers.is_empty() {
                                            "仅静态映射 · 无上游"
                                        } else {
                                            "优先匹配 · 未命中再查上游"
                                        }
                                    })
                                })
                                .ui_hint()
                                .text_color(|| theme().muted_foreground)
                            },
                        )),
                )
                .child(crate::ui::add_button("添加映射", add_host)),
        )
        .child(dynamic(move || {
            let prefs = dns.get();
            if prefs.hosts.is_empty() {
                return view().hidden().into_element();
            }
            let rows = (0..prefs.hosts.len())
                .map(|index| host_row(index, dns, open_host.clone()).into_element())
                .collect::<Vec<_>>();
            view().flex_col().child(setting_card(rows)).into_element()
        }))
}

fn host_row(index: usize, dns: Signal<DnsPrefs>, open_host: EditHost) -> impl IntoElement {
    let host = computed(move || dns.with(|prefs| prefs.hosts.get(index).cloned()));
    view()
        .test_id("dns-host-row")
        .flex_row()
        .items_center()
        .gap_2()
        .child(
            text(move || {
                host.with(|host| {
                    host.as_ref()
                        .map(|host| host.domain.clone())
                        .unwrap_or_default()
                })
            })
            .font_family(mono_family)
            .text_sm()
            .truncate()
            .flex_1()
            .min_w_0()
            .text_color(move || theme().foreground),
        )
        .child(
            text(move || {
                host.with(|host| {
                    host.as_ref()
                        .map(|host| host.ips.join(", "))
                        .unwrap_or_default()
                })
            })
            .text_xs()
            .truncate()
            .text_color(move || theme().muted_foreground),
        )
        .child(super::reorder_controls(
            move || index,
            move || dns.with(|prefs| prefs.hosts.len()),
            ("上移 Hosts", "下移 Hosts"),
            move || {
                dns.update(|prefs| {
                    prefs.move_host(index, -1);
                });
            },
            move || {
                dns.update(|prefs| {
                    prefs.move_host(index, 1);
                });
            },
        ))
        .child(host_menu(index, host, dns, open_host))
}

fn host_menu(
    index: usize,
    host: Memo<Option<DnsHost>>,
    dns: Signal<DnsPrefs>,
    open_host: EditHost,
) -> impl IntoElement {
    let edit =
        crate::ui::menu_action(crate::ui::IconName::Edit, "编辑 Hosts…").on_select(move || {
            open_host(host.get().map(|host| (index, host)));
        });
    let remove = super::remove_item("删除 Hosts").on_select(move || {
        dns.update(|prefs| {
            prefs.remove_host(index);
        });
    });
    let m = crate::ui::menu_popup(nsh_base::menu().offset(px(4.0)), None);
    m.trigger(super::row_menu_trigger())
        .child(edit)
        .child(crate::ui::menu_separator())
        .child(remove)
}

#[derive(Clone, Copy)]
pub(super) struct HostDialog {
    open: Signal<bool>,
    editing: Signal<Option<usize>>,
    domain: Signal<String>,
    ips: Signal<String>,
    error: Signal<Option<String>>,
}

pub(super) struct HostDialogState {
    pub(super) dialog: HostDialog,
    pub(super) open_host: EditHost,
    pub(super) submit_host: Rc<dyn Fn()>,
}

pub(super) fn host_dialog_state(dns: Signal<DnsPrefs>) -> HostDialogState {
    let open = signal(false);
    let editing = signal(None::<usize>);
    let domain = signal(String::new());
    let ips = signal(String::new());
    let error = signal(None::<String>);
    let dialog = HostDialog {
        open,
        editing,
        domain,
        ips,
        error,
    };

    let open_host = Rc::new(move |existing: Option<(usize, DnsHost)>| {
        match existing {
            Some((index, host)) => {
                editing.set(Some(index));
                domain.set(host.domain);
                ips.set(host.ips.join(", "));
            }
            None => {
                editing.set(None);
                domain.set(String::new());
                ips.set(String::new());
            }
        }
        error.set(None);
        open.set(true);
    }) as EditHost;

    let submit_host = Rc::new(move || {
        let host_domain = domain.get();
        let host_ips = parse_domain_list(&ips.get());
        let editing_index = editing.get();
        let mut draft = dns.get();
        let result = match editing_index {
            Some(index) => draft.replace_host(index, host_domain, host_ips),
            None => draft.add_host(host_domain, host_ips),
        };
        match result {
            Ok(()) => {
                dns.set(draft);
                error.set(None);
                open.set(false);
            }
            Err(reason) => error.set(Some(reason)),
        }
    }) as Rc<dyn Fn()>;

    HostDialogState {
        dialog,
        open_host,
        submit_host,
    }
}

pub(super) fn host_dialog(
    dialog: HostDialog,
    submit: Rc<dyn Fn()>,
    geo: Memo<Rc<xrz_model::GeoAssets>>,
) -> impl IntoElement {
    let HostDialog {
        open,
        editing,
        domain,
        ips,
        error,
    } = dialog;
    let title = move || {
        if editing.get().is_some() {
            "编辑 Hosts"
        } else {
            "添加 Hosts"
        }
    };
    let close = move || open.set(false);
    let confirm = submit;
    form_dialog(open, title, 500.0, move || {
        let body = view()
            .w_full()
            .flex_col()
            .gap_3()
            .child(
                text("仅本地映射 · 多个 IP 用逗号、分号或换行分隔")
                    .text_xs()
                    .text_color(move || theme().muted_foreground),
            )
            .child(
                crate::ui::tech_input(domain, "Hosts 域名", move |text: &str| {
                    domain.set(text.to_owned());
                    error.set(None);
                })
                .test_id("dns-host-domain")
                .placeholder("example.com / full:example.test / geosite:cn"),
            )
            .child(super::category_search(geo, domain, error, false))
            .child(
                crate::ui::tech_input(ips, "Hosts IP", move |text: &str| {
                    ips.set(text.to_owned());
                    error.set(None);
                })
                .test_id("dns-host-ips")
                .placeholder("192.0.2.9, 2001:db8::9"),
            )
            .child(inline_error(error));
        let actions = dialog_footer(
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
                {
                    let confirm = Rc::clone(&confirm);
                    move || confirm()
                },
            )
            .into_element(),
        );
        (body.into_element(), actions)
    })
}

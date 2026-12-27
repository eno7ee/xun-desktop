use std::rc::Rc;

use nsh_base::theme;
use nsh_core::prelude::*;
use xrz_model::routing::parse_domain_list;
use xrz_model::{DnsHost, DnsPrefs};

use crate::settings_window::shared::{
    dialog_footer, form_dialog, inline_error, setting_card, setting_row, setting_row_dynamic_hint,
};
use crate::ui::{
    Toasts, Typography, compact_button, default_button, destructive_color, mono_family,
    preference_switch, primary_button_dynamic,
};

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
                            toasts.info(format!("已添加 DNS 预设：{address}"));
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
        "DNS 预设",
        view()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_2()
            .children(buttons),
        "添加到草稿末尾，不替换现有服务器，也不会立即发起查询；保存并重启内核后生效。",
    )
}

pub(super) fn cache_row(dns: Signal<DnsPrefs>) -> impl IntoElement {
    let toggle = view()
        .flex_row()
        .items_center()
        .gap_2()
        .child(preference_switch(
            "禁用 DNS 缓存",
            move || dns.with(|prefs| prefs.disable_cache),
            || true,
            move |enabled| {
                dns.update(|prefs| prefs.disable_cache = enabled);
            },
        ))
        .child(
            text(move || {
                if dns.with(|prefs| prefs.disable_cache) {
                    "已禁用"
                } else {
                    "按内核默认"
                }
            })
            .text_xs()
            .text_color(move || theme().muted_foreground),
        );
    setting_row_dynamic_hint(
        "DNS 缓存",
        toggle,
        text(move || {
            if dns.with(|prefs| prefs.servers.is_empty() && prefs.hosts.is_empty()) {
                "禁用缓存不是清空运行中缓存；没有服务器和 Hosts 时不写入 dns 块。".to_owned()
            } else {
                "禁用缓存不是清空运行中缓存，保存并重启内核后生效。".to_owned()
            }
        })
        .ui_hint()
        .text_color(|| theme().muted_foreground)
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
                        .child(crate::ui::meta_text(
                            "仅把列出的域名固定到 IP，其他域名仍按上游 DNS 解析；Hosts 命中不等于访问了上游。",
                        )),
                )
                .child(default_button("添加 Hosts", || true, add_host)),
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
    let edit = super::row_menu_item("编辑 Hosts…", || theme().foreground).on_select(move || {
        open_host(host.get().map(|host| (index, host)));
    });
    let remove = super::row_menu_item("删除 Hosts", destructive_color()).on_select(move || {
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

pub(super) fn host_dialog(dialog: HostDialog, submit: Rc<dyn Fn()>) -> impl IntoElement {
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
                text("静态 Hosts 只把列出的域名固定到指定 IP，值只接受 IP 地址；多个 IP 可用逗号、分号或换行分隔。不会发起查询，也不代表其他域名能解析。")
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
                        "保存"
                    } else {
                        "添加"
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
        (body.into_element(), actions.into_element())
    })
}

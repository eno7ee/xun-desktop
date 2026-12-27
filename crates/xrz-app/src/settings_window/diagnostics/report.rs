use crate::data::DataStore;
use crate::events::{EventKind, Events};
use crate::proxy::ProxyService;
use crate::session::KernelSession;
use crate::ui::{Toasts, copy_with_toast, save_private};
use nsh_base::alert_dialog;
use nsh_core::prelude::*;

#[cfg(not(target_arch = "wasm32"))]
fn kernel_version() -> String {
    use crate::updater::{InstalledKernel, Updater};
    match use_context::<Updater>().map(|u| u.installed()) {
        Some(InstalledKernel::Found { version, .. }) => format!(
            "{}.{}.{}{}",
            version.major,
            version.minor,
            version.patch,
            if version.pre.is_some() {
                "（预发布）"
            } else {
                ""
            }
        ),
        Some(InstalledKernel::Missing) => "未安装".into(),
        Some(InstalledKernel::Unusable { .. }) => "不可用".into(),
        _ => "未知".into(),
    }
}

fn last_probe(data: &DataStore) -> String {
    use crate::probes::{ProbeService, ProbeState, ReadingAge, probe_summary};
    let Some(node) = data.current_node() else {
        return "未选择节点".into();
    };
    let Some(probe) = use_context::<ProbeService>().and_then(|service| service.state_of(&node.id))
    else {
        return "未检测".into();
    };
    let verdict = match probe.state {
        ProbeState::Running(_) => return "检测中".into(),
        ProbeState::Failed(_) => "检测任务失败",
        ProbeState::Done(report) => probe_summary(&report).0,
    };
    let age = ReadingAge::at(probe.at).label();
    if age.is_empty() {
        verdict.into()
    } else {
        format!("{verdict}（{age}）")
    }
}

fn snapshot() -> String {
    let data = use_context::<DataStore>().expect("DataStore");
    let session = use_context::<KernelSession>().expect("KernelSession");
    let proxy = use_context::<ProxyService>().expect("ProxyService");
    let events = use_context::<Events>().expect("Events");
    let settings = data.settings();
    let last = last_probe(&data);
    let proxy_state = if proxy.unreadable() || proxy.missing_snapshot() {
        "状态未知"
    } else if proxy.needs_recovery() || proxy.blocked() || proxy.timed_out() {
        "需核对"
    } else if proxy.pending().is_some() {
        "操作中"
    } else if proxy.takeover_unconfirmed() {
        "需核对"
    } else if proxy.active() {
        "本次已接管"
    } else if proxy.port_hint().is_some() {
        "不可用"
    } else {
        "本次未接管"
    };
    let failures = events.list().with(|items| {
        items
            .iter()
            .filter(|e| e.kind == EventKind::Failure)
            .count()
    });
    #[cfg(not(target_arch = "wasm32"))]
    let version = kernel_version();
    #[cfg(target_arch = "wasm32")]
    let version = "未知";
    format!(
        "XUN Desktop {} · {} {}\n内核 {version} · {}\n系统代理：{proxy_state}\n节点：{} 个 · 已保存分流：{}（启用 {} 条）\nDNS：{} 个自定义服务器 · {}\n所选节点上次检测：{last}\n近期异常事件：{failures} 条 · 日志丢弃：{} 行\n\n不含节点名称、地址、凭据、路径或日志原文。",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        session.phase().label(),
        data.nodes().len(),
        settings.routing.mode.label(),
        settings.routing.rules.iter().filter(|r| r.enabled).count(),
        settings.dns.servers.len(),
        settings.dns.query_strategy.label(),
        session.logs_dropped()
    )
}

pub(super) fn preview() {
    let toasts = use_context::<Toasts>().expect("Toasts");
    let report = snapshot();
    spawn(async move {
        let Ok(answer) = alert_dialog()
            .title("脱敏诊断报告")
            .description(report.clone())
            .cancel("cancel", "取消")
            .action("save", "导出报告…")
            .action("copy", "复制报告")
            .show()
            .await
        else {
            return;
        };
        match answer.action.as_deref() {
            Some("copy") => copy_with_toast(&toasts, report, "已复制脱敏诊断报告"),
            Some("save") => {
                save_private(
                    &toasts,
                    file_dialog()
                        .title("导出脱敏诊断报告")
                        .file_name("xun-desktop-diagnostics.txt")
                        .button_label("导出"),
                    report.into_bytes(),
                    "报告导出失败",
                    |_| "已导出脱敏诊断报告".to_owned(),
                )
                .await;
            }
            _ => {}
        }
    });
}

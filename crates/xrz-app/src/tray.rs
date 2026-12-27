#[cfg(not(target_arch = "wasm32"))]
mod icon;

#[cfg(not(target_arch = "wasm32"))]
use nsh_core::element::desktop::{MenuItem, set_tray, tray};
use xrz_model::Node;

use crate::ConnectionMenu;
use crate::session::Phase;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayItemSpec {
    Action {
        id: String,
        label: String,
        enabled: bool,
    },
    Check {
        id: String,
        label: String,
        checked: bool,
        enabled: bool,
    },
    Info {
        label: String,
    },
    Submenu {
        label: String,
        items: Vec<TrayItemSpec>,
    },
    Separator,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayAction {
    ShowWindow,
    Connect,
    Disconnect,
    KernelSettings,
    ShowLogs,
    CheckKernelUpdate,
    SwitchNode(String),
    ReturnToNode(String),
    SearchNodes,
    EnableSysProxy,
    RestoreSysProxy,
    Quit,
}

pub const ID_SHOW: &str = "show";
pub const ID_CONNECT: &str = "connect";
pub const ID_DISCONNECT: &str = "disconnect";
const ID_KERNEL_SETTINGS: &str = "kernel-settings";
pub const ID_LOGS: &str = "logs";
pub const ID_KERNEL_UPDATE: &str = "kernel-update";
pub const ID_NODES_SEARCH: &str = "nodes-search";
pub const ID_PROXY_ENABLE: &str = "proxy-enable";
pub const ID_PROXY_RESTORE: &str = "proxy-restore";
pub const ID_QUIT: &str = "quit";
const RETURN_PREFIX: &str = "return:";
pub const NODE_PREFIX: &str = "node:";

pub trait KernelUpdateEntry {
    fn busy(&self) -> bool;
    fn start_blocker(&self) -> Option<&'static str> {
        None
    }
    fn check(&self);
}

pub const NODE_MENU_CAP: usize = 20;

pub(crate) fn node_label(nodes: &[Node], node: &Node) -> String {
    let mut namesakes = nodes
        .iter()
        .filter(|other| other.id != node.id && other.name == node.name)
        .peekable();
    if namesakes.peek().is_none() {
        return node.name.clone();
    }
    let label = format!("{} · {}", node.name, node.endpoint());
    if namesakes.any(|other| other.address == node.address && other.port == node.port)
        && let Some(index) = nodes.iter().position(|other| other.id == node.id)
    {
        return format!("{label} #{}", index + 1);
    }
    label
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TrayFlags<'a> {
    pub previous: Option<&'a str>,
    pub start_blocker: Option<&'static str>,
    pub proxy_blocked: bool,
    pub local_ports_only: bool,
    pub recovery: bool,
    pub proxy_unconfirmed: bool,
    pub proxy_pending: bool,
    pub update_check_blocked: bool,
    pub switch_pending: bool,
    pub exiting: bool,
}

pub(crate) fn status_line(phase: &Phase) -> TrayItemSpec {
    TrayItemSpec::Info {
        label: format!("内核：{}", phase.label()),
    }
}

pub fn menu_spec(
    nodes: &[Node],
    current: Option<&str>,
    switching_to: Option<&str>,
    proxy_active: bool,
    phase: &Phase,
    update_busy: bool,
) -> Vec<TrayItemSpec> {
    menu_spec_with(
        nodes,
        current,
        switching_to,
        proxy_active,
        phase,
        update_busy,
        TrayFlags::default(),
    )
}

pub fn menu_spec_with(
    nodes: &[Node],
    current: Option<&str>,
    switching_to: Option<&str>,
    proxy_active: bool,
    phase: &Phase,
    update_busy: bool,
    flags: TrayFlags<'_>,
) -> Vec<TrayItemSpec> {
    let kind = ConnectionMenu::for_phase(phase, ConnectionMenu::Start);
    connection_menu_spec(
        nodes,
        current,
        switching_to,
        proxy_active,
        (phase, kind),
        update_busy,
        flags,
    )
}

pub(super) fn connection_menu_spec(
    nodes: &[Node],
    current: Option<&str>,
    switching_to: Option<&str>,
    proxy_active: bool,
    (phase, kind): (&Phase, ConnectionMenu),
    update_busy: bool,
    flags: TrayFlags<'_>,
) -> Vec<TrayItemSpec> {
    use TrayItemSpec::*;
    let TrayFlags {
        previous,
        start_blocker,
        proxy_blocked,
        local_ports_only,
        recovery,
        proxy_unconfirmed,
        proxy_pending,
        update_check_blocked,
        switch_pending,
        exiting,
    } = flags;
    let switching = switch_pending || switching_to.is_some();
    let connection_enabled =
        !exiting && !switching && !matches!(phase, Phase::Starting | Phase::Stopping);
    let nodes_enabled =
        connection_enabled && !proxy_pending && !matches!(phase, Phase::StopUnconfirmed(_));
    let mut items = vec![
        Action {
            id: ID_SHOW.to_string(),
            label: "显示窗口".to_string(),
            enabled: true,
        },
        Separator,
    ];
    if !matches!(phase, Phase::Starting | Phase::Stopping) {
        items.push(status_line(phase));
    }
    let has_selection = nodes.iter().any(|node| Some(node.id.as_str()) == current);
    let blocked = start_blocker.filter(|_| kind == ConnectionMenu::Start);
    items.push(Action {
        id: match kind.action() {
            TrayAction::Disconnect => ID_DISCONNECT,
            TrayAction::KernelSettings if has_selection => ID_KERNEL_SETTINGS,
            _ => ID_CONNECT,
        }
        .into(),
        label: blocked.unwrap_or(kind.label_for(has_selection)).into(),
        enabled: connection_enabled
            && blocked.is_none()
            && kind.allowed(has_selection, update_busy),
    });
    match current {
        Some(node) => {
            let n = nodes.iter().find(|n| n.id == node);
            items.push(Info {
                label: match n {
                    Some(n) => format!("当前节点：{}", node_label(nodes, n)),
                    None => "当前节点：（已删除）".to_string(),
                },
            });
        }
        None => items.push(Info {
            label: "当前节点：未选择".to_string(),
        }),
    }
    if nodes_enabled
        && *phase == Phase::Running
        && let Some(id) = previous
        && Some(id) != current
        && let Some(node) = nodes.iter().find(|node| node.id == id)
    {
        items.push(Action {
            id: format!("{RETURN_PREFIX}{id}"),
            label: format!("切回 · {}", node_label(nodes, node)),
            enabled: true,
        });
    }
    let mut node_items = node_menu_spec_with(nodes, current, switching_to, nodes_enabled);
    if nodes.len() > NODE_MENU_CAP {
        node_items.push(Separator);
        node_items.push(Action {
            id: ID_NODES_SEARCH.to_string(),
            label: format!("搜索全部 {} 个节点…", nodes.len()),
            enabled: !exiting,
        });
    }
    if !nodes.is_empty() {
        items.push(Submenu {
            label: format!("切换节点（{}）", nodes.len()),
            items: node_items,
        });
    }
    let proxy_can_toggle = !proxy_blocked
        && crate::proxy::toggle_allowed(proxy_active, phase, proxy_pending, switching, exiting);
    if !local_ports_only {
        items.push(Check {
            id: if proxy_active {
                ID_PROXY_RESTORE
            } else {
                ID_PROXY_ENABLE
            }
            .to_owned(),
            label: if proxy_pending {
                "系统代理（操作中）".to_owned()
            } else if proxy_blocked {
                "系统代理（请查看控制台）".to_owned()
            } else if recovery {
                "重试还原系统代理".to_owned()
            } else if proxy_unconfirmed {
                "核对并还原系统代理".to_owned()
            } else if proxy_can_toggle || switching || exiting {
                "系统代理".to_string()
            } else {
                "系统代理（先启动内核）".to_string()
            },
            checked: proxy_active && !proxy_pending && !recovery && !proxy_unconfirmed,
            enabled: proxy_can_toggle,
        });
    }
    items.push(Separator);
    items.push(Action {
        id: ID_LOGS.to_string(),
        label: "查看日志…".to_string(),
        enabled: !exiting,
    });
    items.push(Action {
        id: ID_KERNEL_UPDATE.to_string(),
        label: "检查内核更新".to_string(),
        enabled: !update_busy && !update_check_blocked && !exiting,
    });
    items.push(Separator);
    items.push(Action {
        id: ID_QUIT.to_string(),
        label: "退出".to_string(),
        enabled: !exiting,
    });
    items
}

pub fn node_menu_spec(
    nodes: &[Node],
    current: Option<&str>,
    switching_to: Option<&str>,
) -> Vec<TrayItemSpec> {
    node_menu_spec_with(nodes, current, switching_to, true)
}

pub fn node_menu_spec_with(
    nodes: &[Node],
    current: Option<&str>,
    switching_to: Option<&str>,
    enabled: bool,
) -> Vec<TrayItemSpec> {
    nodes
        .iter()
        .take(NODE_MENU_CAP)
        .map(|n| {
            let mut label = node_label(nodes, n);
            if switching_to == Some(n.id.as_str()) {
                label.push_str("（切换中）");
            }
            TrayItemSpec::Check {
                id: format!("{NODE_PREFIX}{}", n.id),
                label,
                checked: current == Some(n.id.as_str()),
                enabled,
            }
        })
        .collect()
}

pub fn action_of(id: &str) -> Option<TrayAction> {
    match id {
        ID_SHOW => Some(TrayAction::ShowWindow),
        ID_CONNECT => Some(TrayAction::Connect),
        ID_DISCONNECT => Some(TrayAction::Disconnect),
        ID_KERNEL_SETTINGS => Some(TrayAction::KernelSettings),
        ID_LOGS => Some(TrayAction::ShowLogs),
        ID_KERNEL_UPDATE => Some(TrayAction::CheckKernelUpdate),
        ID_NODES_SEARCH => Some(TrayAction::SearchNodes),
        ID_PROXY_ENABLE => Some(TrayAction::EnableSysProxy),
        ID_PROXY_RESTORE => Some(TrayAction::RestoreSysProxy),
        ID_QUIT => Some(TrayAction::Quit),
        other if let Some(id) = other.strip_prefix(RETURN_PREFIX) => {
            Some(TrayAction::ReturnToNode(id.to_string()))
        }
        other => other
            .strip_prefix(NODE_PREFIX)
            .map(|node_id| TrayAction::SwitchNode(node_id.to_string())),
    }
}

#[derive(PartialEq)]
pub enum TrayLook {
    Running {
        detail: String,
    },
    Transition {
        label: &'static str,
    },
    Stopped,
    Failed {
        label: &'static str,
        detail: Option<String>,
    },
}

impl TrayLook {
    pub fn tooltip(&self) -> String {
        match self {
            Self::Running { detail } => format!("XUN Desktop：运行中{detail}"),
            Self::Transition { label } => format!("XUN Desktop：{label}…"),
            Self::Stopped => "XUN Desktop：已停止".to_string(),
            Self::Failed { label, detail } => match detail {
                Some(reason) => format!("XUN Desktop：{label}（{reason}）"),
                None => format!("XUN Desktop：{label}"),
            },
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(PartialEq)]
pub(crate) struct Presentation {
    pub items: Vec<TrayItemSpec>,
    pub look: TrayLook,
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn bind(
    presentation: nsh_core::prelude::Signal<Option<Presentation>>,
    dispatch: impl Fn(TrayAction) + Clone + 'static,
) {
    let background = icon::background();
    nsh_core::prelude::cleanup(|| crate::window_lifecycle::set_tray_bound(false));
    nsh_core::prelude::effect(move || {
        presentation.with(|snapshot| {
            let Some(Presentation { items, look }) = snapshot else {
                return;
            };
            let image = icon::image(look, background());
            let menu = menu_items(items, dispatch.clone());
            let click = dispatch.clone();
            set_tray(
                tray()
                    .icon(image)
                    .tooltip(look.tooltip())
                    .menu(menu)
                    .on_click(move |_| click(TrayAction::ShowWindow)),
            );
            crate::window_lifecycle::set_tray_bound(true);
        });
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn menu_items(
    spec: &[TrayItemSpec],
    dispatch: impl Fn(TrayAction) + Clone + 'static,
) -> Vec<MenuItem> {
    spec.iter().map(|item| menu_item(item, &dispatch)).collect()
}

#[cfg(not(target_arch = "wasm32"))]
fn menu_item<F>(spec: &TrayItemSpec, dispatch: &F) -> MenuItem
where
    F: Fn(TrayAction) + Clone + 'static,
{
    match spec {
        TrayItemSpec::Action { id, label, enabled } => {
            select(MenuItem::new(label).disabled(!enabled), id, dispatch)
        }
        TrayItemSpec::Check {
            id,
            label,
            checked,
            enabled,
        } => select(
            MenuItem::new(label).checked(*checked).disabled(!enabled),
            id,
            dispatch,
        ),
        TrayItemSpec::Info { label } => MenuItem::new(label).disabled(true),
        TrayItemSpec::Submenu { label, items } => {
            MenuItem::submenu(label, items.iter().map(|item| menu_item(item, dispatch)))
        }
        TrayItemSpec::Separator => MenuItem::separator(),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn select<F>(item: MenuItem, id: &str, dispatch: &F) -> MenuItem
where
    F: Fn(TrayAction) + Clone + 'static,
{
    match action_of(id) {
        Some(action) => {
            let dispatch = dispatch.clone();
            item.on_select(move || dispatch(action.clone()))
        }
        None => item.disabled(true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::FailureOrigin;
    #[cfg(not(target_arch = "wasm32"))]
    use nsh_core::prelude::*;

    fn node(id: &str, name: &str) -> Node {
        let link = format!(
            "vless://b831381d-6324-4d53-ad4f-8cda48b30811@10.0.0.1:443\
             ?type=tcp&security=reality&pbk=ADGUQsFFkQEMLnEeykWWFJ_Iwyk4zb3LSwCVrBIt1Hg\
             &sid=6ba85179&sni=www.microsoft.com&fp=chrome#{name}"
        );
        let mut n = Node::from(&xrz_share::parse(&link).expect("parse"));
        n.id = id.to_string();
        n
    }

    #[test]
    fn queued_start_protects_selection_and_install_reuses_its_snapshot() {
        use crate::{
            data::DataStore,
            install::{InstallEvent, InstallOutcome, InstallStage},
            session::{KernelEvent, KernelSession, Phase},
            switch::{self, SwitchFlow},
            ui::Toasts,
        };
        use nsh_core::prelude::Owner;
        let dir = std::env::temp_dir().join(format!("xrz-launch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let runtime = Box::leak(Box::new(nsh_core::element::reactive::Runtime::default()));
        let _entered = runtime.enter();
        Owner::detached().run(|| {
            let data = DataStore::open_in(&dir);
            for id in ["a", "b"] {
                data.add_node_selecting_first(node(id, id)).unwrap();
            }
            let session = KernelSession::start();
            let spec = xrz_core::SpawnSpec {
                kernel_path: dir.join("absent"),
                config_path: dir.join("empty"),
                api_addr: "127.0.0.1:1".into(),
                bearer: None,
                log_level: "info".into(),
                pidfile: None,
            };
            session.start_kernel(spec, 10808, 10809);
            switch::execute_switch(
                &data,
                &session,
                &SwitchFlow::new(),
                &Toasts::new(),
                "b".into(),
            );
            assert_eq!(data.current_node().unwrap().id, "a");
            assert!(data.delete_node("a", session.holds_selection()).is_err());
            let (cfg, _) = data.assemble_for_launch().unwrap();
            session.stage_launch(&data, &cfg, &dir.join("kernel"));
            session.apply(KernelEvent::Install(InstallEvent::Stage(
                InstallStage::Starting,
            )));
            session.apply(KernelEvent::StateChanged(Phase::Starting));
            session.apply(KernelEvent::StartFailed("检测失败".into()));
            session.apply(KernelEvent::Install(InstallEvent::Stage(
                InstallStage::Restoring,
            )));
            session.apply(KernelEvent::StateChanged(Phase::Starting));
            session.apply(KernelEvent::StateChanged(Phase::Running));
            session.apply(KernelEvent::Install(InstallEvent::Done(
                InstallOutcome::RolledBack("检测失败".into()),
            )));
            data.set_current_node(Some("b".into())).unwrap();
            assert_eq!(session.running_node().unwrap().id, "a");
            assert_eq!(session.display_node(&data).unwrap().id, "a");
            assert_eq!(session.socks_port(), Some(cfg.socks_port));
            assert_eq!(session.http_port(), Some(cfg.http_port));
        });
        let _ = std::fs::remove_dir_all(dir);
    }
    #[test]
    fn failed_switch_and_same_node_restart_keep_the_last_successful_return_target() {
        use crate::session::{KernelEvent, KernelSession};
        use crate::switch::SwitchFlow;
        use nsh_core::prelude::Owner;
        let dir = std::env::temp_dir().join(format!("xrz-return-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let runtime = Box::leak(Box::new(nsh_core::element::reactive::Runtime::default()));
        let _entered = runtime.enter();
        Owner::detached().run(|| {
            let data = crate::data::DataStore::open_in(&dir);
            for id in ["a", "b", "c"] {
                data.add_node_selecting_first(node(id, id)).unwrap();
            }
            let session = KernelSession::start();
            let flow = SwitchFlow::new();
            let start = |id: &str| {
                data.set_current_node(Some(id.into())).unwrap();
                let (config, _) = data.assemble_for_launch().unwrap();
                session.stage_launch(&data, &config, &dir.join("kernel"));
                session.apply(KernelEvent::StateChanged(Phase::Starting));
                assert_eq!(flow.return_target(&session), None);
            };
            start("a");
            session.apply(KernelEvent::StateChanged(Phase::Running));
            assert_eq!(flow.return_target(&session), None);
            start("b");
            session.apply(KernelEvent::StateChanged(Phase::Running));
            assert_eq!(flow.return_target(&session).as_deref(), Some("a"));
            start("c");
            session.apply(KernelEvent::StartFailed("未就绪".into()));
            assert_eq!(flow.return_target(&session), None);
            start("b");
            session.apply(KernelEvent::StateChanged(Phase::Running));
            assert_eq!(flow.return_target(&session).as_deref(), Some("a"));
            session.begin_exit();
            assert_eq!(flow.return_target(&session), None);
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn local_only_desktops_do_not_offer_system_proxy() {
        let spec = menu_spec_with(
            &[],
            None,
            None,
            false,
            &Phase::Running,
            false,
            TrayFlags {
                local_ports_only: true,
                ..Default::default()
            },
        );
        assert_eq!(action_enabled(&spec, ID_PROXY_ENABLE), None);
        assert_eq!(action_enabled(&spec, ID_PROXY_RESTORE), None);
        assert_eq!(action_enabled(&spec, ID_SHOW), Some(true));
    }

    #[test]
    fn previous_node_is_available_outside_the_submenu_cap_only_while_ready() {
        let nodes: Vec<_> = (0..=NODE_MENU_CAP)
            .map(|n| node(&n.to_string(), &format!("节点{n}")))
            .collect();
        let previous = &nodes[NODE_MENU_CAP];
        let menu = |nodes: &[Node], phase: Phase, busy| {
            menu_spec_with(
                nodes,
                Some("0"),
                None,
                false,
                &phase,
                false,
                TrayFlags {
                    previous: Some(&previous.id),
                    switch_pending: busy,
                    ..Default::default()
                },
            )
        };
        let id = format!("return:{}", previous.id);
        let spec = menu(&nodes, Phase::Running, false);
        assert_eq!(action_enabled(&spec, &id), Some(true));
        assert_eq!(
            action_of(&id),
            Some(TrayAction::ReturnToNode(previous.id.clone()))
        );
        assert_eq!(
            action_enabled(&menu(&nodes, Phase::Stopped, false), &id),
            None
        );
        assert_eq!(
            action_enabled(&menu(&nodes, Phase::Running, true), &id),
            None
        );
        assert_eq!(
            action_enabled(&menu(&nodes[..NODE_MENU_CAP], Phase::Running, false), &id),
            None
        );
    }

    #[test]
    fn identical_inputs_produce_identical_specs() {
        let nodes = vec![node("a", "香港 01")];
        let first = menu_spec(&nodes, Some("a"), None, true, &Phase::Running, false);
        let second = menu_spec(&nodes, Some("a"), None, true, &Phase::Running, false);
        assert_eq!(
            first, second,
            "同样输入应得到同样的菜单，增量比较才能跳过重建"
        );
    }

    #[test]
    fn node_rename_changes_the_menu() {
        let current = menu_spec(
            &[node("a", "香港 01")],
            Some("a"),
            None,
            true,
            &Phase::Running,
            false,
        );
        let renamed = menu_spec(
            &[node("a", "香港 02")],
            Some("a"),
            None,
            true,
            &Phase::Running,
            false,
        );
        assert_ne!(current, renamed, "改名后菜单内容应变化");
    }

    #[test]
    fn menu_spec_covers_master_actions() {
        let nodes = vec![node("a", "香港 01"), node("b", "东京 02")];
        let spec = menu_spec(&nodes, Some("a"), None, true, &Phase::Running, false);
        let text = format!("{spec:?}");
        assert!(text.contains("checked: true"));
        assert_eq!(action_of("show"), Some(TrayAction::ShowWindow));
        assert_eq!(action_of("connect"), Some(TrayAction::Connect));
        assert_eq!(action_of("disconnect"), Some(TrayAction::Disconnect));
        assert_eq!(action_of("logs"), Some(TrayAction::ShowLogs));
        assert_eq!(
            action_of("kernel-update"),
            Some(TrayAction::CheckKernelUpdate)
        );
        assert_eq!(action_of("proxy-enable"), Some(TrayAction::EnableSysProxy));
        assert_eq!(
            action_of("proxy-restore"),
            Some(TrayAction::RestoreSysProxy)
        );
        assert_eq!(action_of("proxy"), None);
        assert_eq!(action_of("quit"), Some(TrayAction::Quit));
        assert_eq!(
            action_of("node:b"),
            Some(TrayAction::SwitchNode("b".to_string()))
        );
        assert_eq!(action_of("unknown"), None);
    }

    #[test]
    fn connection_item_follows_phase() {
        let nodes = vec![node("a", "香港 01")];
        for phase in [
            Phase::Stopped,
            Phase::Failed(FailureOrigin::Start, Some("x".into())),
        ] {
            let text = format!(
                "{:?}",
                menu_spec(&nodes, Some("a"), None, false, &phase, false)
            );
            assert!(text.contains("enabled: true"), "[{phase:?}] {text}");
        }
        let text = format!(
            "{:?}",
            menu_spec(&nodes, Some("a"), None, false, &Phase::Running, false)
        );
        assert!(text.contains(super::ID_DISCONNECT), "{text}");
        for phase in [Phase::Starting, Phase::Stopping] {
            let text = format!(
                "{:?}",
                menu_spec(&nodes, Some("a"), None, false, &phase, false)
            );
            assert!(text.contains("enabled: false"), "[{phase:?}] {text}");
        }
    }

    #[test]
    fn menu_spec_without_node_shows_placeholder() {
        let spec = menu_spec(&[], None, None, false, &Phase::Stopped, false);
        let text = format!("{spec:?}");
        assert!(!text.contains("node:"));
        assert!(text.contains("checked: false"));
        assert!(spec.iter().any(|item| matches!(item, TrayItemSpec::Action { id, enabled: false, .. } if id == ID_CONNECT)));
    }

    #[test]
    fn kernel_update_item_disabled_while_busy() {
        let nodes = vec![node("a", "香港 01")];
        let idle = menu_spec(&nodes, Some("a"), None, false, &Phase::Stopped, false);
        assert_eq!(kernel_update_enabled(&idle), Some(true));
        let busy = menu_spec(&nodes, Some("a"), None, false, &Phase::Stopped, true);
        assert_eq!(kernel_update_enabled(&busy), Some(false));
    }

    fn kernel_update_enabled(spec: &[TrayItemSpec]) -> Option<bool> {
        spec.iter().find_map(|item| match item {
            TrayItemSpec::Action { id, enabled, .. } if id.as_str() == super::ID_KERNEL_UPDATE => {
                Some(*enabled)
            }
            _ => None,
        })
    }

    fn action_enabled(spec: &[TrayItemSpec], wanted: &str) -> Option<bool> {
        spec.iter().find_map(|item| match item {
            TrayItemSpec::Action { id, enabled, .. } if id == wanted => Some(*enabled),
            TrayItemSpec::Check { id, enabled, .. } if id == wanted => Some(*enabled),
            _ => None,
        })
    }

    fn node_items(spec: &[TrayItemSpec]) -> Vec<&TrayItemSpec> {
        spec.iter()
            .find_map(|item| match item {
                TrayItemSpec::Submenu { items, .. } => Some(items.iter().collect()),
                _ => None,
            })
            .unwrap_or_default()
    }

    #[test]
    fn exiting_disables_every_action_but_showing_the_window() {
        let nodes = vec![node("a", "香港 01"), node("b", "东京 02")];
        let spec = menu_spec_with(
            &nodes,
            Some("a"),
            None,
            true,
            &Phase::Running,
            false,
            TrayFlags {
                exiting: true,
                ..TrayFlags::default()
            },
        );
        assert_eq!(action_enabled(&spec, super::ID_SHOW), Some(true));
        assert_eq!(action_enabled(&spec, super::ID_DISCONNECT), Some(false));
        assert_eq!(action_enabled(&spec, ID_PROXY_RESTORE), Some(false));
        assert_eq!(action_enabled(&spec, super::ID_LOGS), Some(false));
        assert_eq!(action_enabled(&spec, super::ID_KERNEL_UPDATE), Some(false));
        assert_eq!(action_enabled(&spec, super::ID_QUIT), Some(false));
        assert!(
            node_items(&spec)
                .iter()
                .all(|item| matches!(item, TrayItemSpec::Check { enabled: false, .. })),
            "退出中节点项也不可点"
        );
    }

    #[test]
    fn pending_proxy_alone_blocks_node_switch_and_return() {
        let spec = menu_spec_with(
            &[node("a", "A"), node("b", "B")],
            Some("a"),
            None,
            true,
            &Phase::Running,
            false,
            TrayFlags {
                previous: Some("b"),
                proxy_pending: true,
                ..Default::default()
            },
        );
        assert_eq!(action_enabled(&spec, "return:b"), None);
        assert_eq!(node_items(&spec).len(), 2);
        assert!(
            node_items(&spec)
                .iter()
                .all(|item| matches!(item, TrayItemSpec::Check { enabled: false, .. }))
        );
    }

    #[test]
    fn proxy_menu_captures_the_action_before_the_state_changes() {
        let proxy_id = |active| {
            menu_spec(&[], None, None, active, &Phase::Running, false)
                .into_iter()
                .find_map(|item| match item {
                    TrayItemSpec::Check {
                        id, enabled: true, ..
                    } => Some(id),
                    _ => None,
                })
                .expect("系统代理菜单项可用")
        };
        let enable = proxy_id(false);
        let restore = proxy_id(true);
        assert_eq!(action_of(&enable), Some(TrayAction::EnableSysProxy));
        assert_eq!(action_of(&restore), Some(TrayAction::RestoreSysProxy));
    }

    #[test]
    fn pending_proxy_shows_progress_instead_of_a_restore_action() {
        for recovery in [false, true] {
            let spec = menu_spec_with(
                &[],
                None,
                None,
                true,
                &Phase::Running,
                false,
                TrayFlags {
                    proxy_pending: true,
                    proxy_unconfirmed: true,
                    recovery,
                    ..Default::default()
                },
            );
            assert!(spec.iter().any(|item| matches!(
                item,
                TrayItemSpec::Check { id, label, checked: false, enabled: false }
                    if id == ID_PROXY_RESTORE && label == "系统代理（操作中）"
            )));
        }
    }

    #[test]
    fn unconfirmed_proxy_offers_restore_without_a_checkmark() {
        let spec = menu_spec_with(
            &[],
            None,
            None,
            true,
            &Phase::Stopped,
            false,
            TrayFlags {
                proxy_unconfirmed: true,
                ..Default::default()
            },
        );
        assert!(spec.iter().any(|item| matches!(
            item,
            TrayItemSpec::Check { id, label, checked: false, enabled: true }
                if action_of(id) == Some(TrayAction::RestoreSysProxy) && label == "核对并还原系统代理"
        )));
    }

    #[test]
    fn blocked_update_check_does_not_block_connect() {
        let spec = menu_spec_with(
            &[node("a", "A")],
            Some("a"),
            None,
            false,
            &Phase::Stopped,
            false,
            TrayFlags {
                update_check_blocked: true,
                ..Default::default()
            },
        );
        assert_eq!(kernel_update_enabled(&spec), Some(false));
        assert_eq!(action_enabled(&spec, ID_CONNECT), Some(true));
    }

    #[test]
    fn pending_proxy_or_switch_disables_the_competing_actions() {
        let nodes = vec![node("a", "香港 01"), node("b", "东京 02")];
        let spec = menu_spec_with(
            &nodes,
            Some("a"),
            None,
            true,
            &Phase::Running,
            false,
            TrayFlags {
                proxy_pending: true,
                switch_pending: true,
                exiting: false,
                ..TrayFlags::default()
            },
        );
        assert_eq!(action_enabled(&spec, ID_PROXY_RESTORE), Some(false));
        assert_eq!(action_enabled(&spec, super::ID_DISCONNECT), Some(false));
        assert!(
            node_items(&spec)
                .iter()
                .all(|item| matches!(item, TrayItemSpec::Check { enabled: false, .. })),
            "切换在途时节点项应禁用"
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn maintenance_replaces_start_only_for_selected_idle_nodes() {
        let nodes = vec![node("a", "A")];
        for kind in [ConnectionMenu::Install, ConnectionMenu::InspectProblem] {
            let spec = |current: Option<&str>, busy, flags| {
                connection_menu_spec(
                    &nodes,
                    current,
                    None,
                    false,
                    (&Phase::Stopped, kind),
                    busy,
                    flags,
                )
            };
            let idle = spec(Some("a"), false, TrayFlags::default());
            assert!(idle.iter().any(
                |item| matches!(item, TrayItemSpec::Action { id, label, enabled: true }
                if action_of(id) == Some(TrayAction::KernelSettings) && label == kind.label())
            ));
            assert_eq!(action_enabled(&idle, ID_CONNECT), None);
            for blocked in [
                spec(Some("a"), true, TrayFlags::default()),
                spec(
                    Some("a"),
                    false,
                    TrayFlags {
                        exiting: true,
                        ..Default::default()
                    },
                ),
                spec(
                    Some("a"),
                    false,
                    TrayFlags {
                        switch_pending: true,
                        ..Default::default()
                    },
                ),
            ] {
                assert_eq!(action_enabled(&blocked, ID_KERNEL_SETTINGS), Some(false));
            }
            let missing = spec(None, false, TrayFlags::default());
            assert_eq!(action_enabled(&missing, ID_KERNEL_SETTINGS), None);
            assert_eq!(action_enabled(&missing, ID_CONNECT), Some(false));
        }
        let installing = connection_menu_spec(
            &nodes,
            Some("a"),
            None,
            false,
            (&Phase::Stopped, ConnectionMenu::Installing),
            true,
            TrayFlags::default(),
        );
        assert!(installing.iter().any(|item| matches!(item, TrayItemSpec::Action { label, enabled: false, .. } if label == "安装中")));
    }

    #[test]
    fn missing_kernel_and_stopped_recovery_are_independent() {
        let nodes = vec![node("a", "A")];
        let spec = menu_spec_with(
            &nodes,
            Some("a"),
            None,
            true,
            &Phase::Stopped,
            false,
            TrayFlags {
                start_blocker: Some("请先安装内核"),
                recovery: true,
                ..Default::default()
            },
        );
        assert_eq!(action_enabled(&spec, super::ID_CONNECT), Some(false));
        assert_eq!(action_enabled(&spec, ID_PROXY_RESTORE), Some(true));
    }

    #[test]
    fn duplicate_names_use_endpoints_and_library_positions_across_the_menu_cap() {
        use TrayItemSpec::*;
        let mut nodes = vec![node("a", "香港"), node("b", "香港"), node("c", "东京")];
        nodes[1].address = "2001:db8::1".into();
        for i in nodes.len()..NODE_MENU_CAP {
            nodes.push(node(&i.to_string(), &format!("节点{i}")));
        }
        nodes.push(node("previous", "香港"));
        let spec = menu_spec_with(
            &nodes,
            Some("a"),
            None,
            false,
            &Phase::Running,
            false,
            TrayFlags {
                previous: Some("previous"),
                ..Default::default()
            },
        );
        assert!(spec.contains(&Info {
            label: "当前节点：香港 · 10.0.0.1:443 #1".into(),
        }));
        assert!(spec.contains(&Action {
            id: "return:previous".into(),
            label: format!("切回 · 香港 · 10.0.0.1:443 #{}", NODE_MENU_CAP + 1),
            enabled: true,
        }));
        let items = node_items(&spec);
        assert!(matches!(items[0], Check { id, label, checked: true, .. }
            if id == "node:a" && label == "香港 · 10.0.0.1:443 #1"));
        assert!(matches!(items[1], Check { id, label, .. }
            if id == "node:b" && label == "香港 · [2001:db8::1]:443"));
        assert!(matches!(items[2], Check { label, .. } if label == "东京"));
        let switching = node_menu_spec(&nodes, Some("a"), Some("b"));
        assert!(matches!(&switching[1], Check { label, .. }
            if label == "香港 · [2001:db8::1]:443（切换中）"));
    }

    #[test]
    fn unconfirmed_stop_allows_retry_but_not_node_selection() {
        let nodes = [node("a", "香港"), node("b", "东京")];
        let spec = menu_spec(
            &nodes,
            Some("a"),
            None,
            false,
            &Phase::StopUnconfirmed("private error".into()),
            false,
        );
        assert!(spec.contains(&TrayItemSpec::Action {
            id: ID_DISCONNECT.into(),
            label: "重试停止内核".into(),
            enabled: true,
        }));
        assert_eq!(action_enabled(&spec, ID_CONNECT), None);
        assert!(!format!("{spec:?}").contains("private error"));
        let items = node_items(&spec);
        assert_eq!(items.len(), nodes.len());
        assert!(
            items
                .iter()
                .all(|item| matches!(item, TrayItemSpec::Check { enabled: false, .. }))
        );
    }

    #[test]
    fn node_menu_marks_current_and_caps() {
        let nodes: Vec<Node> = (0..25)
            .map(|i| node(&format!("n{i}"), &format!("节点{i}")))
            .collect();
        let spec = node_menu_spec(&nodes, Some("n3"), Some("n7"));
        assert_eq!(spec.len(), super::NODE_MENU_CAP, "节点子菜单按上限截断");
        let text = format!("{spec:?}");
        assert!(text.contains("node:n3"));
        assert!(text.contains("checked: true"));
        assert!(text.contains("节点7（切换中）"));
        assert!(!text.contains("node:n24"));
    }

    #[test]
    fn node_menu_over_cap_offers_a_visible_exit() {
        let nodes: Vec<Node> = (0..25)
            .map(|i| node(&format!("n{i}"), &format!("节点{i}")))
            .collect();
        let spec = menu_spec(&nodes, None, None, false, &Phase::Stopped, false);
        let text = format!("{spec:?}");
        assert!(text.contains("nodes-search"), "截断必须给出口：{text}");
        assert!(matches!(
            action_of("nodes-search"),
            Some(TrayAction::SearchNodes)
        ));
        let few: Vec<Node> = (0..super::NODE_MENU_CAP)
            .map(|i| node(&format!("n{i}"), &format!("节点{i}")))
            .collect();
        let few_spec = menu_spec(&few, None, None, false, &Phase::Stopped, false);
        assert!(!format!("{few_spec:?}").contains("nodes-search"));
    }

    #[test]
    fn every_actionable_item_has_a_dispatch() {
        let nodes = vec![node("a", "香港 01")];
        let spec = menu_spec_with(
            &nodes,
            Some("a"),
            None,
            true,
            &Phase::Running,
            false,
            TrayFlags {
                exiting: true,
                ..TrayFlags::default()
            },
        );
        fn assert_dispatch(items: &[TrayItemSpec]) {
            for item in items {
                match item {
                    TrayItemSpec::Action { id, .. } | TrayItemSpec::Check { id, .. } => {
                        assert!(action_of(id).is_some(), "菜单项 {id} 没有对应的领域动作");
                    }
                    TrayItemSpec::Submenu { items, .. } => assert_dispatch(items),
                    TrayItemSpec::Info { .. } | TrayItemSpec::Separator => {}
                }
            }
        }
        assert_dispatch(&spec);
    }

    #[test]
    fn tray_status_is_readable_without_color_and_does_not_reveal_errors() {
        for phase in [
            Phase::Stopped,
            Phase::Starting,
            Phase::Running,
            Phase::Stopping,
            Phase::failed_runtime("private error"),
            Phase::failed_start("private error"),
        ] {
            let menu = menu_spec(&[], None, None, false, &phase, false);
            let text = format!("{menu:?}");
            assert!(text.contains(phase.label()), "{text}");
            assert!(!text.contains("private error"));
        }
        let starting = TrayLook::Transition {
            label: Phase::Starting.label(),
        };
        let stopping = TrayLook::Transition {
            label: Phase::Stopping.label(),
        };
        assert_ne!(starting.tooltip(), stopping.tooltip());
        assert_eq!(
            TrayLook::Failed {
                label: Phase::failed_start("private").label(),
                detail: None
            }
            .tooltip(),
            "XUN Desktop：启动失败"
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    static PRIMARY_SHOW: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    #[cfg(not(target_arch = "wasm32"))]
    #[component]
    fn PrimaryClickTray() -> impl IntoElement {
        let presentation = Presentation {
            items: menu_spec(&[], None, None, false, &Phase::Stopped, false),
            look: TrayLook::Stopped,
        };
        bind(signal(Some(presentation)), |action| {
            if action == TrayAction::ShowWindow {
                PRIMARY_SHOW.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        });
        view()
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn tray_primary_click_shows_window_and_retains_context_menu() {
        use nsh_core::{
            Command, EventKind, EventPayload, MountItem, PayloadValue, ROOT_ID,
            desktop::{DesktopCommand, MenuItem},
        };
        use nsh_engine::{EngineConfig, Os, Root};
        use std::sync::atomic::Ordering;
        use std::time::{Duration, Instant};
        let before = PRIMARY_SHOW.load(Ordering::SeqCst);
        let mut config = EngineConfig::new(Root::of::<PrimaryClickTray>());
        config.environment.os = Os::Windows;
        let (engine, batches) = nsh_testing::start(config).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let click_id = loop {
            let batch = batches.recv_deadline(deadline).unwrap();
            if let Some(id) = batch.items.iter().find_map(|item| {
                let MountItem::Command {
                    command: Command::Desktop(command),
                    ..
                } = item
                else {
                    return None;
                };
                let DesktopCommand::SetTray(Some(tray)) = &**command else {
                    return None;
                };
                assert!(
                    tray.menu.iter().any(|entry| matches!(
                        entry,
                        MenuItem::Action(a) if a.label == "显示窗口"
                    )),
                    "右键菜单应保留显示窗口"
                );
                (tray.click != 0).then_some(tray.click)
            }) {
                break id;
            }
        };
        engine.control().dispatch_event(
            ROOT_ID,
            EventKind::Menu,
            EventPayload::Map(vec![("id", PayloadValue::Number(f64::from(click_id)))]),
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        while PRIMARY_SHOW.load(Ordering::SeqCst) == before && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            PRIMARY_SHOW.load(Ordering::SeqCst),
            before + 1,
            "托盘主键应触发显示窗口"
        );
    }
}

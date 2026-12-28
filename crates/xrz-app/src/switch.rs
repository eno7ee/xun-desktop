use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

use nsh_core::prelude::{Signal, signal};
use xrz_model::{DnsPrefs, KernelConfigValues, RoutingMode, RoutingPrefs};

use crate::data::DataStore;
use crate::proxy::ProxyService;
use crate::session::{KernelSession, Phase};
use crate::ui::Toasts;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingSwitch {
    pub target_id: String,
    pub rollback_to: Option<String>,
    pub intent: SwitchIntent,
    pub from_generation: u64,
}

impl PendingSwitch {
    pub fn node(target_id: String, rollback_to: Option<String>, from_generation: u64) -> Self {
        Self {
            target_id,
            rollback_to,
            intent: SwitchIntent::Node,
            from_generation,
        }
    }

    pub fn config(
        node_id: Option<String>,
        previous: KernelConfigValues,
        applied: KernelConfigValues,
        from_generation: u64,
    ) -> Self {
        Self {
            target_id: node_id.unwrap_or_default(),
            rollback_to: None,
            intent: SwitchIntent::Config {
                transaction: Rc::new(ConfigTransaction::new(previous, applied)),
            },
            from_generation,
        }
    }

    pub fn routing(
        node_id: Option<String>,
        previous: RoutingMode,
        applied: RoutingMode,
        from_generation: u64,
    ) -> Self {
        Self {
            target_id: node_id.unwrap_or_default(),
            rollback_to: None,
            intent: SwitchIntent::Routing { previous, applied },
            from_generation,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct ConfigTransaction {
    previous: KernelConfigValues,
    applied: KernelConfigValues,
    rollback_nodes: HashSet<String>,
    committed: Cell<bool>,
}

impl ConfigTransaction {
    fn new(previous: KernelConfigValues, applied: KernelConfigValues) -> Self {
        let rollback_nodes = previous
            .routing
            .rules
            .iter()
            .filter_map(|rule| rule.fixed_node_id.clone())
            .collect();
        Self {
            previous,
            applied,
            rollback_nodes,
            committed: Cell::new(false),
        }
    }

    pub(crate) fn commit(&self, flow: &SwitchFlow) {
        self.committed.set(true);
        flow.record_config_change(&self.previous, &self.applied);
    }

    pub(crate) fn committed(&self) -> bool {
        self.committed.get()
    }

    pub(crate) fn rollback(&self, data: &DataStore, flow: &SwitchFlow) -> Result<(), String> {
        let result = data.restore_kernel_config(&self.previous, &self.applied);
        if result.is_err() {
            flow.record_config_change(&self.previous, &self.applied);
        }
        result
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitchIntent {
    Node,
    ReapplyNode,
    Config {
        transaction: Rc<ConfigTransaction>,
    },
    Routing {
        previous: RoutingMode,
        applied: RoutingMode,
    },
}

impl SwitchIntent {
    pub fn success_text(&self, node_name: &str) -> String {
        match self {
            Self::ReapplyNode => format!("节点配置已生效 · {node_name}"),
            Self::Node => format!("已切换到 {node_name}"),
            Self::Config { transaction } => {
                let changed = describe_changes(&transaction.previous, &transaction.applied);
                if changed.is_empty() {
                    "内核设置已生效".to_owned()
                } else {
                    format!("内核设置已生效：{}", changed.join(" · "))
                }
            }
            Self::Routing { applied, .. } => format!("分流已切换 · {}", applied.label()),
        }
    }

    pub fn failure_text(&self, node_name: &str, reason: &str) -> (String, String) {
        match self {
            Self::ReapplyNode => (
                "节点配置未生效".to_owned(),
                format!("{reason}；已保留修改，请检查后重新启动"),
            ),
            Self::Node => (format!("切换到 {node_name} 失败"), reason.to_owned()),
            Self::Config { .. } => (
                "内核设置未生效".to_owned(),
                format!("{reason}；已还原为之前的设置"),
            ),
            Self::Routing { .. } => (
                "分流未生效".to_owned(),
                format!("{reason}；已还原为之前的档位"),
            ),
        }
    }
}

fn describe_changes(previous: &KernelConfigValues, applied: &KernelConfigValues) -> Vec<String> {
    let mut parts = Vec::new();
    if applied.socks_port != previous.socks_port || applied.http_port != previous.http_port {
        parts.push(format!(
            "端口 SOCKS {} / HTTP {}",
            applied.socks_port, applied.http_port
        ));
    }
    if applied.log_level != previous.log_level {
        parts.push(format!("日志级别 {}", applied.log_level.as_cli_str()));
    }
    if applied.geo_asset_dir != previous.geo_asset_dir {
        parts.push(match &applied.geo_asset_dir {
            Some(dir) => format!("geo 目录 {}", dir.display()),
            None => "geo 目录（默认）".to_owned(),
        });
    }
    if applied.routing != previous.routing {
        parts.push(format!(
            "分流规则 {} 条",
            applied.routing.active_rules().count()
        ));
    }
    if applied.dns != previous.dns {
        parts.push(format!(
            "DNS {} 台 · {}",
            applied.dns.servers.len(),
            applied.dns.query_strategy.label()
        ));
    }
    parts
}

pub(crate) fn node_rollback_failure_text(
    title: String,
    detail: String,
    rollback: Result<(), String>,
) -> (String, String) {
    match rollback {
        Ok(()) => (title, detail),
        Err(error) => (
            format!("{title}，且节点选择回滚失败"),
            format!("{detail}；节点选择回滚失败：{error}"),
        ),
    }
}

pub fn execute_switch(
    data: &DataStore,
    session: &KernelSession,
    flow: &SwitchFlow,
    toasts: &Toasts,
    target_id: String,
) {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (data, session, flow, toasts, target_id);
    }
    #[cfg(not(target_arch = "wasm32"))]
    execute_switch_desktop(data, session, flow, toasts, target_id);
}

#[cfg(not(target_arch = "wasm32"))]
fn execute_switch_desktop(
    data: &DataStore,
    session: &KernelSession,
    flow: &SwitchFlow,
    toasts: &Toasts,
    target_id: String,
) {
    if let Some(reason) = flow.switch_blocker(session) {
        if !session.is_exiting() {
            toasts.info(reason);
        }
        return;
    }
    let nodes = data.nodes();
    let Some(target) = nodes.iter().find(|node| node.id == target_id) else {
        return;
    };
    let current = data.current_node().map(|n| n.id);
    match plan(
        &session.phase(),
        flow.pending().is_some(),
        current.as_deref(),
        &target_id,
    ) {
        SwitchPlan::Ignore => {}
        SwitchPlan::Mark => {
            if let Err(error) = data.set_current_node(Some(target_id)) {
                toasts.failure("保存节点选择失败", error);
            }
        }
        SwitchPlan::Restart { rollback_to } => {
            session.switch_node(data, flow, toasts, target.clone(), rollback_to);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigApply {
    SaveOnly,
    SaveAndRestart,
}

pub(crate) fn reapply_node(
    data: &DataStore,
    session: &KernelSession,
    flow: &SwitchFlow,
    toasts: &Toasts,
) {
    if flow.switch_blocker(session).is_some() {
        return;
    }
    let Some(launch) = session.running_launch() else {
        return;
    };
    let Some(saved) = data.current_node() else {
        return;
    };
    #[cfg(not(target_arch = "wasm32"))]
    let fixed_changed = {
        let settings = data.settings();
        let nodes = data.nodes();
        xrz_model::fixed_outbounds_changed(&settings.routing, nodes.as_slice(), &launch.config)
    };
    #[cfg(target_arch = "wasm32")]
    let fixed_changed = {
        let _ = &launch;
        false
    };
    if launch.node.id != saved.id || (launch.node.same_target(&saved) && !fixed_changed) {
        return;
    }
    if let Err(error) = flow.restart(data, session, SwitchIntent::ReapplyNode) {
        toasts.failure("无法应用节点配置", error);
    }
}

pub fn plan_config_apply(phase: &Phase, reload_pending: bool) -> ConfigApply {
    if reload_pending {
        return ConfigApply::SaveOnly;
    }
    match phase {
        Phase::Running => ConfigApply::SaveAndRestart,
        Phase::Starting
        | Phase::Stopping
        | Phase::StopUnconfirmed(_)
        | Phase::Stopped
        | Phase::Failed(..) => ConfigApply::SaveOnly,
    }
}

pub(crate) async fn verify_candidate(
    data: &DataStore,
    session: &KernelSession,
    flow: &SwitchFlow,
    values: &KernelConfigValues,
) -> Result<bool, String> {
    values.validate()?;
    let nodes = data.nodes();
    values.routing.validate_node_refs(nodes.as_slice())?;
    if flow.configuration_busy(session) {
        return Err("内核正在切换或退出，请稍后再试".into());
    }
    let phase = session.phase();
    let node = data.current_node();
    let kernel = xrz_core::locate_kernel(&data.dir());
    let (Some(node), Ok(kernel)) = (node, kernel) else {
        return if phase == Phase::Running {
            Err("无法核对当前节点或内核，未应用更改".into())
        } else {
            Ok(false)
        };
    };
    let generation = session.start_generation();
    let previous = data.kernel_config();
    let mut settings = data.settings();
    values.apply_to(&mut settings);
    if previous.routing != values.routing {
        settings.routing.mode = RoutingMode::Rules;
    }
    let candidate = xrz_model::assemble_with_nodes(Some(&node), &settings, nodes.as_slice())
        .map_err(|e| e.to_string())?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("xrz-routing-check".into())
        .spawn(move || {
            let _ = tx.send(validate_candidate(&kernel, &candidate));
        })
        .map_err(|e| crate::io_copy::thread_spawn("校验分流设置", &e))?;
    loop {
        match rx.try_recv() {
            Ok(result) => {
                result?;
                break;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                nsh_core::prelude::timer(std::time::Duration::from_millis(40)).await
            }
            Err(_) => return Err("校验中断，未应用更改".into()),
        }
    }
    if flow.configuration_busy(session)
        || session.phase() != phase
        || session.start_generation() != generation
        || data.kernel_config() != previous
        || data.current_node().as_ref() != Some(&node)
        || data.nodes() != nodes
    {
        return Err("校验期间节点或配置已变化，请重新确认后再保存".into());
    }
    Ok(true)
}

fn validate_candidate(
    kernel: &std::path::Path,
    candidate: &xrz_model::AssembledConfig,
) -> Result<(), String> {
    let bytes =
        serde_json::to_vec(&candidate.json).map_err(|_| "配置生成失败，请重试".to_owned())?;
    let file = xrz_core::TempConfig::write(&bytes)
        .map_err(|e| format!("无法写入校验配置：{}", crate::io_copy::reason(&e)))?;
    let result = xrz_core::validate_config(kernel, file.path());
    if result.ok {
        Ok(())
    } else {
        Err(result.conclusion())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigSave {
    Saved,
    NextStart,
    Restarting(Rc<ConfigTransaction>),
}

pub fn apply_kernel_config(
    data: &DataStore,
    session: &KernelSession,
    flow: &SwitchFlow,
    values: KernelConfigValues,
) -> Result<ConfigSave, String> {
    if flow.configuration_busy(session) {
        return Err("内核正在切换或退出，请稍后再保存。草稿已保留。".into());
    }
    let previous = data.kernel_config();
    if previous == values {
        return Ok(ConfigSave::Saved);
    }
    values.validate()?;
    values.routing.validate_node_refs(data.nodes().as_slice())?;
    data.set_kernel_config(&values)?;
    if plan_config_apply(&session.phase(), flow.pending().is_some()) == ConfigApply::SaveOnly {
        session.ports_saved(
            (previous.socks_port, previous.http_port),
            (values.socks_port, values.http_port),
        );
        flow.record_config_change(&previous, &values);
        return Ok(ConfigSave::NextStart);
    }
    let transaction = Rc::new(ConfigTransaction::new(previous, values));
    let intent = SwitchIntent::Config {
        transaction: transaction.clone(),
    };
    match flow.restart(data, session, intent) {
        Ok(()) => Ok(ConfigSave::Restarting(transaction)),
        Err(message) => Err(match transaction.rollback(data, flow) {
            Ok(()) => format!("{message}（设置已还原）"),
            Err(error) => format!("{message}；还原设置也失败：{error}"),
        }),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitchPlan {
    Mark,
    Restart { rollback_to: Option<String> },
    Ignore,
}

pub fn plan(
    phase: &Phase,
    switching_in_progress: bool,
    current: Option<&str>,
    target: &str,
) -> SwitchPlan {
    if switching_in_progress {
        return SwitchPlan::Ignore;
    }
    if current == Some(target) {
        return SwitchPlan::Ignore;
    }
    match phase {
        Phase::Starting | Phase::Stopping | Phase::StopUnconfirmed(_) => SwitchPlan::Ignore,
        Phase::Running => SwitchPlan::Restart {
            rollback_to: current.map(str::to_owned),
        },
        Phase::Stopped | Phase::Failed(..) => SwitchPlan::Mark,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Settle {
    Pending,
    Succeeded,
    Rollback { reason: String },
}

pub fn settle(phase: &Phase, awaiting_generation: u64, started_generation: u64) -> Settle {
    match phase {
        Phase::Starting | Phase::Stopping => Settle::Pending,
        Phase::Running if started_generation == awaiting_generation => Settle::Pending,
        Phase::Running => Settle::Succeeded,
        Phase::StopUnconfirmed(reason) => Settle::Rollback {
            reason: reason.clone(),
        },
        Phase::Failed(_, message) => Settle::Rollback {
            reason: message.clone().unwrap_or_else(|| "内核启动失败".to_owned()),
        },
        Phase::Stopped => Settle::Rollback {
            reason: "内核已停止，切换中断".to_owned(),
        },
    }
}

pub const RUNTIME_SWITCH_COST: &str = "内核将重启，期间本地代理短暂中断";

#[derive(PartialEq, Eq)]
pub(crate) struct RoutingSnapshot {
    pub routing: RoutingPrefs,
    pub dns: DnsPrefs,
}

#[derive(Clone)]
pub struct SwitchFlow {
    pending: Signal<Option<PendingSwitch>>,
    history: Signal<Option<Rc<RoutingSnapshot>>>,
    proxy: Option<Rc<ProxyService>>,
}

impl SwitchFlow {
    pub fn new() -> Self {
        Self {
            pending: signal(None),
            history: signal(None),
            proxy: None,
        }
    }

    pub fn with_proxy(proxy: ProxyService) -> Self {
        Self {
            proxy: Some(Rc::new(proxy)),
            ..Self::new()
        }
    }

    pub(crate) fn switch_blocker(&self, session: &KernelSession) -> Option<&'static str> {
        self.configuration_blocker(session).or_else(|| {
            self.proxy
                .as_ref()?
                .pending()
                .map(|_| "系统代理操作中，请稍后切换")
        })
    }

    pub(crate) fn retry_choice(
        &self,
        data: &DataStore,
        session: &KernelSession,
        toasts: &Toasts,
        target: &str,
    ) {
        if self.configuration_busy(session) || data.unsaved_choice().as_deref() != Some(target) {
            toasts.info("选择或运行状态已变化，请重新确认节点");
            return;
        }
        match data.set_current_node(Some(target.to_owned())) {
            Ok(()) => toasts.success("已保存节点选择"),
            Err(message) => toasts.failure("保存节点选择失败", message),
        }
    }

    pub(crate) fn configuration_busy(&self, session: &KernelSession) -> bool {
        self.configuration_blocker(session).is_some()
    }

    pub(crate) fn pending_operation(&self, session: &KernelSession) -> Option<&'static str> {
        if session.recovering() {
            Some("正在恢复上次会话，请稍后切换")
        } else if session.install_stage().is_some() {
            Some("正在安装内核，请稍后切换")
        } else if self.pending.with(Option::is_some) {
            Some("正在切换节点，请稍后再选")
        } else {
            None
        }
    }

    fn configuration_blocker(&self, session: &KernelSession) -> Option<&'static str> {
        if session.is_exiting() {
            Some("正在退出，无法切换节点")
        } else if let Some(reason) = self.pending_operation(session) {
            Some(reason)
        } else if matches!(session.phase(), Phase::Starting | Phase::Stopping) {
            Some("内核正在启动或停止，请稍后切换")
        } else if matches!(session.phase(), Phase::StopUnconfirmed(_)) {
            Some("内核停止未确认，请先重试停止")
        } else {
            None
        }
    }

    pub(crate) fn return_target(&self, session: &KernelSession) -> Option<String> {
        if self.switch_blocker(session).is_some() {
            return None;
        }
        session.previous_node_id()
    }

    pub fn pending(&self) -> Option<PendingSwitch> {
        self.pending.get()
    }

    pub(crate) fn record_config_change(
        &self,
        previous: &KernelConfigValues,
        applied: &KernelConfigValues,
    ) {
        if previous.routing != applied.routing || previous.dns != applied.dns {
            self.history.set(Some(Rc::new(RoutingSnapshot {
                routing: previous.routing.clone(),
                dns: previous.dns.clone(),
            })));
        }
    }

    pub(crate) fn restart(
        &self,
        data: &DataStore,
        session: &KernelSession,
        intent: SwitchIntent,
    ) -> Result<(), String> {
        let (assembled, path) = data.assemble_for_launch()?;
        session.switch_to(&assembled, &path, data)?;
        self.begin(PendingSwitch {
            target_id: data.current_node().map(|n| n.id).unwrap_or_default(),
            rollback_to: None,
            intent,
            from_generation: session.start_generation(),
        });
        Ok(())
    }

    pub(crate) fn routing_history(&self) -> Option<Rc<RoutingSnapshot>> {
        if self.pending.with(Option::is_some) {
            return None;
        }
        self.history.get()
    }

    pub(crate) fn pending_config(&self) -> Option<Rc<ConfigTransaction>> {
        self.pending.with(|slot| match &slot.as_ref()?.intent {
            SwitchIntent::Config { transaction } => Some(transaction.clone()),
            _ => None,
        })
    }

    pub(crate) fn changing_geo_dir(&self) -> bool {
        self.pending_config()
            .is_some_and(|tx| tx.previous.geo_asset_dir != tx.applied.geo_asset_dir)
    }

    pub(crate) fn protects_node(&self, session: &KernelSession, id: &str) -> bool {
        session.holds_launch_node(id)
            || self.pending.with(|pending| pending.as_ref().is_some_and(|p| {
                p.target_id == id || p.rollback_to.as_deref() == Some(id)
                    || matches!(&p.intent, SwitchIntent::Config { transaction } if transaction.rollback_nodes.contains(id))
            }))
    }

    pub fn is_switching_to(&self, id: &str) -> bool {
        self.pending
            .get()
            .is_some_and(|p| p.intent == SwitchIntent::Node && p.target_id == id)
    }

    pub fn switching_target(&self) -> Option<String> {
        self.pending()
            .filter(|p| p.intent == SwitchIntent::Node)
            .map(|p| p.target_id.clone())
    }

    pub fn begin(&self, pending: PendingSwitch) {
        self.pending.set(Some(pending));
    }

    pub fn clear(&self) {
        self.pending.set(None);
    }
}

impl Default for SwitchFlow {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::FailureOrigin;
    use std::path::PathBuf;
    use xrz_model::{LogLevel, Settings};

    #[cfg(all(unix, not(target_arch = "wasm32")))]
    #[test]
    fn busy_session_rejects_stale_selection_in_memory_and_on_disk_until_ready() {
        use crate::install::{InstallEvent, InstallOutcome, InstallStage};
        use crate::session::KernelEvent;
        use nsh_core::prelude::Owner;
        use xrz_model::{Node, Store};

        let runtime = nsh_core::element::reactive::Runtime::default();
        let _entered = runtime.enter();
        let dir = std::env::temp_dir().join(Node::new_id());
        std::fs::create_dir(&dir).unwrap();
        Owner::detached().run(|| {
            let data = DataStore::open_in(&dir);
            let store = Store::new(&dir);
            let url = xrz_share::parse(
                "vless://b831381d-6324-4d53-ad4f-8cda48b30811@127.0.0.1:443?type=tcp&security=none#A",
            )
            .unwrap();
            let first = Node::from(&url);
            let mut second = first.clone();
            second.id = Node::new_id();
            second.name = "B".into();
            second.port += 1;
            data.add_node_selecting_first(first.clone()).unwrap();
            data.add_nodes(vec![second.clone()]).unwrap();
            let session = KernelSession::start();
            let flow = SwitchFlow::new();
            let toasts = Toasts::new();
            let select = |target: &Node, expected: &Node| {
                execute_switch(&data, &session, &flow, &toasts, target.id.clone());
                assert_eq!(data.current_node().as_ref(), Some(expected));
                assert_eq!(store.load_settings().current_node.as_ref(), Some(&expected.id));
            };
            session.set_recovering(true);
            assert_eq!(session.phase(), Phase::Stopped);
            select(&second, &first);
            session.set_recovering(false);
            session.apply(KernelEvent::Install(InstallEvent::Stage(InstallStage::Swapping)));
            select(&second, &first);
            session.apply(KernelEvent::Install(InstallEvent::Done(InstallOutcome::Installed)));
            flow.begin(PendingSwitch::node(second.id.clone(), None, 0));
            select(&second, &first);
            flow.clear();
            for phase in [Phase::Starting, Phase::Stopping, Phase::StopUnconfirmed("未退出".into())] {
                session.apply(KernelEvent::StateChanged(phase));
                select(&second, &first);
            }
            session.apply(KernelEvent::StateChanged(Phase::Stopped));
            select(&second, &second);
            session.begin_exit();
            select(&first, &second);
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stopped_click_marks_current_without_kernel() {
        let p = plan(&Phase::Stopped, false, Some("a"), "b");
        assert_eq!(p, SwitchPlan::Mark);
        assert_eq!(
            plan(
                &Phase::Failed(FailureOrigin::Start, Some("x".into())),
                false,
                None,
                "b"
            ),
            SwitchPlan::Mark
        );
    }

    #[test]
    fn running_click_restarts_with_rollback_target() {
        let p = plan(&Phase::Running, false, Some("a"), "b");
        assert_eq!(
            p,
            SwitchPlan::Restart {
                rollback_to: Some("a".into())
            }
        );
        assert_eq!(
            plan(&Phase::Running, false, None, "b"),
            SwitchPlan::Restart { rollback_to: None }
        );
    }

    #[test]
    fn running_click_on_current_is_ignored() {
        assert_eq!(
            plan(&Phase::Running, false, Some("a"), "a"),
            SwitchPlan::Ignore
        );
    }

    #[test]
    fn click_during_transition_or_pending_switch_is_ignored() {
        assert_eq!(
            plan(&Phase::Starting, false, Some("a"), "b"),
            SwitchPlan::Ignore
        );
        assert_eq!(
            plan(&Phase::Stopping, false, Some("a"), "b"),
            SwitchPlan::Ignore
        );
        assert_eq!(
            plan(&Phase::Running, true, Some("a"), "b"),
            SwitchPlan::Ignore
        );
    }

    #[test]
    fn settle_running_is_success() {
        assert_eq!(settle(&Phase::Running, 2, 3), Settle::Succeeded);
    }

    #[test]
    fn settle_old_running_is_pending() {
        assert_eq!(settle(&Phase::Running, 2, 2), Settle::Pending);
    }

    #[test]
    fn settle_transitions_are_pending() {
        assert_eq!(settle(&Phase::Starting, 2, 3), Settle::Pending);
        assert_eq!(settle(&Phase::Stopping, 2, 2), Settle::Pending);
    }

    #[test]
    fn settle_failed_rolls_back_with_reason() {
        assert_eq!(
            settle(
                &Phase::Failed(FailureOrigin::Runtime, Some("端口被占用".into())),
                2,
                2
            ),
            Settle::Rollback {
                reason: "端口被占用".into()
            }
        );
        assert_eq!(
            settle(&Phase::Failed(FailureOrigin::Start, None), 2, 2),
            Settle::Rollback {
                reason: "内核启动失败".into()
            }
        );
    }

    #[test]
    fn settle_stopped_rolls_back_as_interrupted() {
        assert_eq!(
            settle(&Phase::Stopped, 2, 2),
            Settle::Rollback {
                reason: "内核已停止，切换中断".into()
            }
        );
    }

    #[test]
    fn running_kernel_restarts_for_config_changes() {
        assert_eq!(
            plan_config_apply(&Phase::Running, false),
            ConfigApply::SaveAndRestart
        );
    }

    #[test]
    fn other_phases_and_pending_reload_only_save() {
        for phase in [
            Phase::Starting,
            Phase::Stopping,
            Phase::Stopped,
            Phase::Failed(FailureOrigin::Start, None),
        ] {
            assert_eq!(
                plan_config_apply(&phase, false),
                ConfigApply::SaveOnly,
                "{phase:?}"
            );
        }
        assert_eq!(
            plan_config_apply(&Phase::Running, true),
            ConfigApply::SaveOnly
        );
    }

    #[test]
    fn node_rollback_failure_preserves_both_errors() {
        let (_, detail) = node_rollback_failure_text(
            "切换失败".into(),
            "原始切换错误".into(),
            Err("保存设置失败：磁盘错误".into()),
        );
        assert!(detail.contains("原始切换错误"), "{detail}");
        assert!(detail.contains("保存设置失败：磁盘错误"), "{detail}");
    }

    #[test]
    fn successful_node_rollback_keeps_original_failure() {
        assert_eq!(
            node_rollback_failure_text("切换失败".into(), "原始切换错误".into(), Ok(())),
            ("切换失败".into(), "原始切换错误".into())
        );
    }

    #[test]
    fn config_intent_texts_summarize_changes() {
        let previous = KernelConfigValues::from_settings(&Settings::default());
        let mut applied = previous.clone();
        applied.http_port = 20809;
        applied.log_level = LogLevel::Warning;
        applied.geo_asset_dir = Some(PathBuf::from("/opt/geo"));
        applied
            .routing
            .add_rule(
                xrz_model::RuleKind::Domain,
                "geosite:cn",
                xrz_model::RuleAction::Direct,
            )
            .expect("add rule");
        applied
            .dns
            .add_server("https://dns.example/dns-query", Vec::new(), false)
            .expect("add dns");
        applied.dns.query_strategy = xrz_model::QueryStrategy::UseIpv4;
        let intent = PendingSwitch::config(None, previous, applied, 0).intent;

        let text = intent.success_text("");
        assert!(text.contains("HTTP 20809"), "应列出新端口：{text}");
        assert!(text.contains("warning"), "应列出日志级别：{text}");
        assert!(text.contains("/opt/geo"), "应列出 geo 目录：{text}");

        let (_, detail) = intent.failure_text("", "启动超时");
        assert!(detail.contains("启动超时"), "{detail}");
    }

    #[test]
    fn node_intent_keeps_node_wording() {
        assert_eq!(
            SwitchIntent::Node.success_text("香港 01"),
            "已切换到 香港 01"
        );
        assert_eq!(
            SwitchIntent::Node.failure_text("香港 01", "启动超时"),
            ("切换到 香港 01 失败".to_owned(), "启动超时".to_owned())
        );
    }
}

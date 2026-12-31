use super::*;
use crate::switch::{PendingSwitch, SwitchFlow};
use crate::ui::Toasts;
use xrz_model::{Node, Settings, store::PreparedWrite};

pub struct NodeRestart {
    next: SpawnSpec,
    previous: Arc<Launch>,
    exit: ExitGate,
}

impl std::fmt::Debug for NodeRestart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NodeRestart").finish_non_exhaustive()
    }
}

struct Prepared {
    assembled: AssembledConfig,
    config: PreparedWrite,
    settings: PreparedWrite,
}

fn prepare_config(
    dir: &Path,
    node: &Node,
    settings: &Settings,
    nodes: &[Node],
) -> Result<(AssembledConfig, PreparedWrite), String> {
    let assembled =
        xrz_model::assemble_with_nodes(Some(node), settings, nodes).map_err(|e| e.to_string())?;
    let bytes = serde_json::to_vec_pretty(&assembled.json).map_err(|_| "配置生成失败")?;
    let config = PreparedWrite::new(&dir.join("config.json"), &bytes)
        .map_err(|e| format!("写入配置失败：{}", crate::io_copy::reason(&e)))?;
    Ok((assembled, config))
}

fn prepare(
    dir: &Path,
    settings_path: &Path,
    node: &Node,
    settings: &Settings,
    nodes: &[Node],
    kernel: &Path,
) -> Result<Prepared, String> {
    let (assembled, config) = prepare_config(dir, node, settings, nodes)?;
    crate::update::check_spawn_compatibility(kernel, config.path())?;
    let mut next = settings.clone();
    next.current_node = Some(node.id.clone());
    let bytes = serde_json::to_vec_pretty(&next).map_err(|_| "节点选择序列化失败")?;
    let settings = PreparedWrite::new(settings_path, &bytes)
        .map_err(|e| format!("保存节点选择失败：{}", crate::io_copy::reason(&e)))?;
    Ok(Prepared {
        assembled,
        config,
        settings,
    })
}

impl KernelSession {
    pub(super) fn prepare_start(&self, data: &DataStore, node: Node) {
        let dir = data.dir();
        let settings = data.settings();
        let nodes = (*data.nodes()).clone();
        let candidate = node.clone();
        let expected = data.kernel_config();
        let session = self.clone();
        let data = data.clone();
        let prepared_nodes = nodes.clone();
        self.begin_start(StartStep::Prepare);
        self.owner.run(|| {
            spawn(async move {
                let prepared =
                    blocking(move || prepare_config(&dir, &candidate, &settings, &prepared_nodes))
                        .await
                        .unwrap_or_else(|_| Err("准备配置的任务未完成".into()));
                if session.is_exiting() || session.start_cancel.load(Ordering::SeqCst) {
                    session.apply(KernelEvent::StateChanged(Phase::Stopped));
                    return;
                }
                let result = prepared.and_then(|(assembled, config)| {
                    if data.current_node().as_ref() != Some(&node)
                        || data.kernel_config() != expected
                        || data.nodes().as_slice() != nodes.as_slice()
                    {
                        return Err("节点或内核配置已变化，请重新启动".into());
                    }
                    let kernel = locate_kernel(&data.dir())
                        .map_err(|error| kernel_error::describe(&error))?;
                    config
                        .commit()
                        .map_err(|e| format!("写入配置失败：{}", crate::io_copy::reason(&e)))?;
                    session.stage_launch(&data, &assembled, &kernel);
                    session
                        .commands
                        .send(KernelCommand::Start(launch_spec(
                            &kernel,
                            &data.dir(),
                            &assembled,
                        )))
                        .map_err(|_| "无法发送启动请求，请重新打开应用".to_owned())
                });
                if let Err(message) = result {
                    session.apply(KernelEvent::StartFailed(message));
                }
            })
        });
    }

    pub(crate) fn switch_node(
        &self,
        data: &DataStore,
        flow: &SwitchFlow,
        toasts: &Toasts,
        node: Node,
        rollback_to: Option<String>,
    ) {
        let Some(previous) = self.running_launch() else {
            toasts.failure("无法切换节点", "缺少原运行配置，请先停止内核");
            return;
        };
        let settings_path = match data.writable_settings_path() {
            Ok(path) => path,
            Err(reason) => {
                toasts.failure("无法切换节点", reason);
                return;
            }
        };
        let generation = self.start_generation();
        let request = PendingSwitch::node(node.id.clone(), rollback_to, generation);
        let original = data.settings();
        let dir = data.dir();
        let (session, data, flow, toasts) =
            (self.clone(), data.clone(), flow.clone(), toasts.clone());
        self.previous_launch.set(Some(previous.clone()));
        flow.begin(request.clone());
        let candidate = node.clone();
        let settings = original.clone();
        let nodes = (*data.nodes()).clone();
        let kernel = previous.kernel.clone();
        let prepared_nodes = nodes.clone();
        let task = blocking(move || {
            prepare(
                &dir,
                &settings_path,
                &candidate,
                &settings,
                &prepared_nodes,
                &kernel,
            )
        });
        self.owner.run(|| {
            spawn(async move {
                let prepared = task
                    .await
                    .unwrap_or_else(|_| Err("准备配置的任务未完成".into()));
                if flow.pending().as_ref() != Some(&request) {
                    return;
                }
                let result = prepared.and_then(|prepared| {
                    if session.is_exiting()
                        || session.phase() != Phase::Running
                        || session.start_generation() != generation
                        || session.install_stage().is_some()
                        || data.settings() != original
                        || data.nodes().as_slice() != nodes.as_slice()
                    {
                        return Err("节点、设置或运行状态已变化，请重新选择".into());
                    }
                    let next = launch_spec(&previous.kernel, &data.dir(), &prepared.assembled);
                    prepared
                        .config
                        .commit()
                        .map_err(|e| format!("无法保存配置：{}", crate::io_copy::reason(&e)))?;
                    session.start_cancel.store(false, Ordering::SeqCst);
                    session
                        .commands
                        .send(KernelCommand::Switch(Box::new(NodeRestart {
                            next: next.clone(),
                            previous: previous.clone(),
                            exit: session.exit_gate(),
                        })))
                        .map_err(|_| "无法发送切换请求，请重新打开应用")?;

                    session
                        .selection
                        .replace(Some((original, prepared.settings)));
                    session
                        .queue_ports(prepared.assembled.socks_port, prepared.assembled.http_port);
                    session.pending_launch.set(Some(Arc::new(Launch {
                        node,
                        kernel: next.kernel_path.clone(),
                        spec: next,
                        ports: (prepared.assembled.socks_port, prepared.assembled.http_port),
                        config: prepared.assembled.json,
                        geo_revision: crate::geo_manager::asset_revision(),
                    })));
                    Ok::<_, String>(())
                });
                if let Err(message) = result {
                    session.previous_launch.set(None);
                    flow.clear();
                    toasts.failure("切换未开始", message);
                }
            })
        });
    }

    pub(crate) fn finish_node_switch(
        &self,
        data: &DataStore,
        target: &str,
        success: bool,
    ) -> Result<(), String> {
        self.previous_launch.set(None);
        self.restoration.set(None);
        if let Some((original, staged)) = self.selection.replace(None)
            && success
        {
            data.confirm_switch(target.to_owned(), original, staged)?;
        }
        Ok(())
    }
}

pub(super) fn replace<F: KernelFactory>(
    factory: &F,
    mut state: HostState<F::Kernel>,
    events: &HostEvents,
    request: NodeRestart,
    cancel: &AtomicBool,
) -> HostState<F::Kernel> {
    if !state.admit_restart(events, "原内核已退出，切换未开始") {
        return state;
    }
    let attempt = HostEvents {
        tx: events.tx.clone(),
        background: events.background.clone(),
        wake: events.wake.clone(),
        switching: true,
    };
    if request.exit.is_exiting() || cancel.load(Ordering::SeqCst) {
        return state;
    }
    let state = stop_for_restart(state, &attempt);
    if state.unconfirmed_error().is_some() {
        return state;
    }
    if request.exit.is_exiting() || cancel.load(Ordering::SeqCst) {
        events.send(KernelEvent::StateChanged(Phase::Stopped)).ok();
        return state;
    }
    let reason = match try_start(factory, &attempt, request.next, Some(cancel)) {
        Ok(held) => return HostState::Running(held),
        Err(StartFailure::Cancelled) => {
            events.send(KernelEvent::StateChanged(Phase::Stopped)).ok();
            return HostState::Idle;
        }
        Err(StartFailure::Held { held, error }) => {
            return HostState::Unconfirmed {
                held,
                error,
                pending: None,
            };
        }
        Err(StartFailure::Reaped(reason)) => reason,
    };
    if request.exit.is_exiting() || cancel.load(Ordering::SeqCst) {
        events.send(KernelEvent::StartFailed(reason)).ok();
        return HostState::Idle;
    }
    events.send(KernelEvent::Restoring(reason)).ok();
    let old = &request.previous;
    let restore = serde_json::to_vec_pretty(&old.config)
        .map_err(std::io::Error::other)
        .and_then(|bytes| xrz_model::write_private(&old.spec.config_path, &bytes));
    if let Err(error) = restore {
        events
            .send(KernelEvent::StartFailed(format!(
                "原配置写入失败：{}",
                crate::io_copy::reason(&error)
            )))
            .ok();
        return HostState::Idle;
    }
    if request.exit.is_exiting() || cancel.load(Ordering::SeqCst) {
        events.send(KernelEvent::StateChanged(Phase::Stopped)).ok();
        return HostState::Idle;
    }
    if let Err(message) = factory.preflight(&old.spec) {
        events.send(KernelEvent::StartFailed(message)).ok();
        return HostState::Idle;
    }
    match try_start(factory, &attempt, old.spec.clone(), Some(cancel)) {
        Ok(held) => HostState::Running(held),
        Err(StartFailure::Held { held, error }) => HostState::Unconfirmed {
            held,
            error,
            pending: None,
        },
        Err(StartFailure::Cancelled) => {
            events.send(KernelEvent::StateChanged(Phase::Stopped)).ok();
            HostState::Idle
        }
        Err(StartFailure::Reaped(reason)) => {
            events.send(KernelEvent::StartFailed(reason)).ok();
            HostState::Idle
        }
    }
}

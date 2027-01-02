pub mod clock;
pub mod console;
pub mod data;
pub mod events;
pub mod exit;
pub mod exit_ui;
pub mod geo_manager;
pub mod import;
pub mod import_dialog;
pub mod install;
pub(crate) mod io_copy;
pub mod kernel_error;
pub mod link_hub;
pub mod login_item;
pub mod nav;
#[cfg(not(target_arch = "wasm32"))]
mod network_watch;
mod notifications;
pub mod preview;
pub mod probes;
pub mod proxy;
pub mod quick_switch;
pub mod session;
pub mod settings_window;
pub mod switch;
pub(crate) mod traffic;
pub mod tray;
pub mod ui;
#[cfg(not(target_arch = "wasm32"))]
pub mod update;
#[cfg(not(target_arch = "wasm32"))]
pub mod updater;
mod window_chrome;
mod window_lifecycle;
pub(crate) use window_lifecycle::can_hide_main_window;

use nsh_base::theme;
use nsh_core::prelude::*;

use crate::data::DataStore;
use crate::events::{EventKind, Events};
use crate::nav::Nav;
use crate::proxy::{ProxyService, should_auto_restore};
use crate::session::{KernelSession, PUMP_INTERVAL, Phase, connect_current};
use crate::switch::{Settle, SwitchFlow, SwitchIntent};
#[cfg(not(target_arch = "wasm32"))]
use crate::tray::{KernelUpdateEntry, TrayAction};
use crate::ui::{Toasts, Typography};
#[cfg(not(target_arch = "wasm32"))]
use crate::updater::{Updater, observe_install_outcome, observe_update_route};

#[native_module("xun-desktop/native")]
fn native(registry: &mut Registry) {
    registry.register::<Desktop>();
    registry.register::<Hairline>();
    registry.register::<SettingsWindow>();
    registry.register::<ui::toast::ErrorRecords>();
    registry.register::<ui::toast::CloseRecords>();
    exit_ui::register(registry);
    quick_switch::register(registry);
    console::register(registry);
    import_dialog::register(registry);
    settings_window::register(registry);
    registry.tokens_from(app_tokens);
}

#[component]
pub fn Hairline() -> impl IntoElement {
    ui::hairline()
}

fn app_tokens(json: Option<&str>) -> Result<(Tokens, Vec<String>), String> {
    nsh_base::tokens_of(json.or(Some(include_str!("../../../theme.json"))))
        .map(|tokens| (tokens, Vec::new()))
}

fn set_window_title(title: String) {
    let Some(window) = main_window_slot().get() else {
        return;
    };
    let mut attributes = nsh_core::desktop::WindowAttributes::default();
    attributes.title = Some(title);
    window.set(attributes);
}

fn apply_window_chrome() {
    let mut attributes = nsh_core::desktop::WindowAttributes::default();
    attributes.title_bar = Some(crate::window_chrome::title_bar_options());
    attributes.close_on_press = Some(false);
    let slot = main_window_slot();
    effect(move || {
        if let Some(window) = slot.get() {
            window.set(attributes.clone());
        }
    });
}

fn main_window_slot() -> Signal<Option<nsh_core::element::desktop::WindowRef>> {
    global::<Option<nsh_core::element::desktop::WindowRef>>()
}

fn focus_main_window() {
    let Some(window) = main_window_slot().get() else {
        return;
    };
    if window.state().is_some_and(|state| state.minimized) {
        window.restore();
    }
    window.show();
    window.focus();
}

fn capture_main_window() -> impl IntoElement {
    let window = nsh_core::element::desktop::current_window();
    let slot = main_window_slot();
    effect(move || slot.set(Some(window.clone())));
    cleanup(move || slot.set(None));
    view()
}

#[derive(Clone)]
pub(crate) struct AppServices {
    pub nav: Nav,
    pub data: DataStore,
    pub session: KernelSession,
    pub toasts: Toasts,
    pub flow: SwitchFlow,
    pub events: Events,
    pub proxy: ProxyService,
    pub probe: crate::probes::ProbeService,
    pub geo: crate::geo_manager::GeoManager,
    #[cfg(not(target_arch = "wasm32"))]
    pub updater: Updater,
}

impl AppServices {
    pub(crate) fn pump(&self, exit: Option<&crate::exit::ExitFlow>) {
        self.session.pump();
        self.probe.pump(&self.session, &self.data);
        self.geo.pump(&self.toasts);
        self.proxy.poll(&self.data, &self.toasts);
        if let Some(exit) = exit {
            exit.pump(&self.session, &self.proxy, &self.data);
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.updater.pump(&self.data, &self.session, &self.toasts);
    }
}

pub(crate) fn mount_services() -> AppServices {
    nsh_ui::set_translator(|label| {
        use nsh_ui::labels::Label;
        Some(match label {
            Label::ClearSelection => "清除全部勾选".into(),
            Label::CountSelected => "已选 {count} 个".into(),
            Label::Pagination => "分页".into(),
            Label::Previous | Label::GoToPreviousPage => "上一页".into(),
            Label::Next | Label::GoToNextPage => "下一页".into(),
            _ => return None,
        })
    });
    let nav = Nav::new();
    provide_context(nav);
    let isolated = use_context::<IsolatedData>();
    let data = isolated
        .as_ref()
        .map(|dir| DataStore::open_in(&dir.0))
        .unwrap_or_else(DataStore::open);
    provide_context(data.clone());
    crate::ui::accent::mount_theme(data.clone());
    crate::ui::fonts::mount_fonts(data.clone());
    let session = KernelSession::start();
    session.attach_traffic_dir(&data.dir());
    provide_context(session.clone());
    let toasts = Toasts::new();
    provide_context(toasts.clone());
    let proxy = ProxyService::new(&data);
    provide_context(proxy.clone());
    let flow = SwitchFlow::with_proxy(proxy.clone());
    provide_context(flow.clone());
    let events = Events::new();
    provide_context(events);
    let probe = crate::probes::ProbeService::new();
    provide_context(probe);
    let geo = crate::geo_manager::GeoManager::new();
    provide_context(geo.clone());
    provide_context(settings_window::SettingsDrafts::new());
    let login_item = crate::login_item::LoginItemService::new();

    provide_context(login_item);
    let relative_time = crate::probes::RelativeTimeTick::new();
    provide_context(relative_time);
    set_interval(crate::probes::RELATIVE_TIME_PERIOD, move || {
        relative_time.advance()
    });
    let day = session.clone();
    set_interval(crate::traffic::CHECK_PERIOD, move || day.refresh_day());
    observe_session_events(&session, &data, &flow, &events);
    observe_switch_settlement(&data, &session, &flow, &toasts, &events, &probe);
    observe_proxy_events(&proxy, &events);
    observe_sysproxy_auto_restore(&data, &session, &flow, &proxy, &toasts);
    #[cfg(not(target_arch = "wasm32"))]
    let updater = {
        if isolated.is_none()
            && let Some(notice) = install::recover(&data.dir())
        {
            match notice.result {
                Err(()) => {
                    events.record(EventKind::Failure, notice.message.clone());
                    toasts.failure("恢复内核文件失败", notice.message);
                }
                Ok(install::Repair::Restored) => {
                    events.record(EventKind::Success, notice.message.clone());
                    toasts.info(notice.message);
                }
                Ok(_) => events.record(EventKind::Info, notice.message),
            }
        }
        let updater = Updater::new(&data, session.exit_gate());
        provide_context(updater.clone());
        observe_install_outcome(&session, &updater, &data, &toasts, &events);
        observe_update_route(&session, &updater);
        updater
    };
    #[cfg(all(unix, not(target_arch = "wasm32")))]
    recover_previous_session(&data, &session, &toasts, &events);
    let startup_data = data.clone();
    #[cfg(not(target_arch = "wasm32"))]
    let startup_updater = updater.clone();
    on_startup_ready(&session, move |session| {
        #[cfg(not(target_arch = "wasm32"))]
        if startup_updater.start_blocker().is_some() {
            return;
        }
        if startup_data.settings().auto_connect && startup_data.current_node().is_some() {
            connect_current(session, &startup_data);
        }
    });
    AppServices {
        nav,
        data,
        session,
        toasts,
        flow,
        events,
        proxy,
        probe,
        geo,
        #[cfg(not(target_arch = "wasm32"))]
        updater,
    }
}

#[component]
pub fn App() -> impl IntoElement {
    app_shell(None)
}

#[derive(Debug, Clone, PartialEq, Props)]
pub struct DesktopProps {
    #[prop(default)]
    pub isolated: Prop<bool>,
    pub render_shortcuts: Prop<Option<Renderer<quick_switch::Shortcuts>>>,
    pub render_body: Prop<Option<Renderer<console::WorkspaceLayout>>>,
}

#[derive(Debug, Clone, PartialEq, Event)]
pub enum DesktopEvent {
    #[args(sharing, advanced, populated)]
    Presentation(bool, bool, bool),
}

#[derive(Clone)]
struct IsolatedData(std::path::PathBuf);

#[component]
pub fn Desktop(props: DesktopProps, cx: Scope<DesktopEvent>) -> impl IntoElement {
    if props.isolated.get_untracked() {
        let Some(root) = std::env::var_os("XUN_DESKTOP_DATA_DIR")
            .map(std::path::PathBuf::from)
            .filter(|dir| dir.is_absolute())
        else {
            return text("请将 XUN_DESKTOP_DATA_DIR 设为独立测试目录的绝对路径").into_element();
        };
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = root.join(format!("test-{}-{id}", std::process::id()));
        if std::fs::create_dir(&dir).is_err() {
            return text("无法创建独立测试目录").into_element();
        }
        provide_context(IsolatedData(dir));
    }
    provide_context(props.render_shortcuts);
    app_shell(Some((props, cx)))
}

#[component]
pub fn SettingsWindow(props: settings_window::SettingsSlots) -> impl IntoElement {
    let toasts = use_context::<Toasts>().expect("Toasts").for_window();
    provide_context(toasts);
    provide_context(props);
    settings_window::hub()
}

fn app_shell(hosted: Option<(DesktopProps, Scope<DesktopEvent>)>) -> AnyElement {
    let owns_window = hosted.is_none();
    let services = mount_services();
    report_corrupt_fallbacks(&services.data, &services.toasts, &services.events);
    #[cfg(not(target_arch = "wasm32"))]
    report_bundled_geo_failure(&services.data, &services.toasts, &services.events);
    #[cfg(not(target_arch = "wasm32"))]
    services.session.observe_events();
    crate::probes::observe_invalidation(&services.probe, &services.session, &services.flow);
    let import_request = crate::link_hub::ImportRequest::new();
    provide_context(import_request);
    crate::link_hub::observe_deep_links(import_request, &services.toasts);
    let exit_flow = crate::exit::ExitFlow::new();
    provide_context(exit_flow.clone());
    let drafts = use_context::<settings_window::SettingsDrafts>().expect("SettingsDrafts");
    let draft_data = services.data.clone();
    let editor = crate::import_dialog::EditSession::new();
    provide_context(editor);
    console::mount();
    if let Some((_, cx)) = hosted {
        let nav = services.nav;
        let data = services.data.clone();
        let presentation = computed(move || {
            (
                nav.sharing(),
                data.console_view() == xrz_model::ConsoleView::Advanced,
                !data.nodes().is_empty(),
            )
        });
        effect(move || {
            let (sharing, advanced, populated) = presentation.get();
            cx.emit(DesktopEvent::Presentation(sharing, advanced, populated));
        });
    }
    exit_flow.watch_drafts(std::rc::Rc::new(move || {
        let mut scopes = editor.unsaved();
        let settings = drafts.unsaved(&draft_data);
        if !settings.is_empty() {
            scopes.push(&settings);
        }
        scopes.join("、")
    }));
    #[cfg(not(target_arch = "wasm32"))]
    crate::geo_manager::observe_geo_route(&services.session, &services.geo);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let probe_session = services.session.clone();
        let probe_updater = services.updater.clone();
        exit_flow.watch_busy(std::rc::Rc::new(move || {
            probe_session.install_stage().is_some() || probe_updater.busy()
        }));
    }
    #[cfg(target_arch = "wasm32")]
    {
        let probe_session = services.session.clone();
        exit_flow.watch_busy(std::rc::Rc::new(move || {
            probe_session.install_stage().is_some()
        }));
    }
    apply_window_chrome();
    window_lifecycle::setup_lifecycle(
        &services.session,
        &services.data,
        &services.proxy,
        &exit_flow,
    );
    effect(crate::ui::apply_scrollbar_theme);
    let nav = services.nav;
    let title_session = services.session.clone();
    let title_data = services.data.clone();
    effect(move || {
        let phase = title_session.phase();
        let node = title_data
            .current_node()
            .map(|n| n.name)
            .unwrap_or_else(|| "未选择节点".to_owned());
        if !nav.sharing() && phase == crate::session::Phase::Running {
            set_window_title(format!("XUN Desktop — 运行中 · {node}"));
        } else {
            set_window_title(format!("XUN Desktop — {}", phase.label()));
        }
    });
    setup_app_menu(
        &services.session,
        &services.data,
        &services.proxy,
        &services.flow,
        &exit_flow,
        services.nav,
        &services.toasts,
    );
    #[cfg(not(target_arch = "wasm32"))]
    let tray_entry = TrayUpdater::new(services.updater.clone(), services.data.clone());
    #[cfg(not(target_arch = "wasm32"))]
    let tray_deps = std::rc::Rc::new(TrayDispatch {
        session: services.session.clone(),
        data: services.data.clone(),
        proxy: services.proxy.clone(),
        flow: services.flow.clone(),
        exit: exit_flow.clone(),
        toasts: services.toasts.clone(),
        nav: services.nav,
        entry: tray_entry,
        last: std::cell::RefCell::new(None),
        presentation: signal(None),
    });
    #[cfg(not(target_arch = "wasm32"))]
    {
        let dispatch = tray_deps.clone();
        tray::bind(tray_deps.presentation, move |action| {
            dispatch_tray(action, &dispatch)
        });
        let tray = tray_deps.clone();
        effect(move || tray_pump(&tray));
    }
    observe_start_minimized(
        &services.data,
        cfg!(any(target_os = "windows", target_os = "macos")),
    );
    let pump = services.clone();
    let pump_exit = exit_flow.clone();
    set_interval(PUMP_INTERVAL, move || {
        pump.pump(Some(&pump_exit));
    });
    #[cfg(not(target_arch = "wasm32"))]
    if is_desktop() {
        network_watch::observe(&services);
    }
    notifications::observe(&services);
    nsh_core::element::desktop::on_reopen(focus_main_window);
    let initial_size = main_window_size(services.data.console_view());
    let content = move || {
        if is_desktop() {
            observe_main_size(services.data.clone(), owns_window);
        }
        let records = services.toasts.clone();
        let root = view()
            .ui_font()
            .flex_1()
            .flex_col()
            .bg(move || theme().background)
            .text_color(move || theme().foreground)
            .child(capture_main_window());
        if let Some((props, _)) = &hosted
            && let Some(body) = props.render_body.get()
        {
            return root.child(body.render("desktop", console::LAYOUT).flex_1().min_h_0());
        }
        root.child(when(
            move || !nav.sharing(),
            move || records.record_panel().into_element(),
        ))
        .child(
            view()
                .relative()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .child(crate::console::console_root())
                .child(crate::exit_ui::exit_dialog(
                    &exit_flow,
                    &services.session,
                    &services.proxy,
                    &services.data,
                ))
                .child(crate::settings_window::hub()),
        )
    };
    if owns_window && is_desktop() {
        desktop_window("main", initial_size)
            .default_position(nsh_core::desktop::WindowPosition::Center)
            .content(content)
            .into_element()
    } else {
        content().into_element()
    }
}

pub(crate) fn observe_switch_settlement(
    data: &DataStore,
    session: &KernelSession,
    flow: &SwitchFlow,
    toasts: &Toasts,
    events: &Events,
    probe: &crate::probes::ProbeService,
) {
    let data = data.clone();
    let session = session.clone();
    let flow = flow.clone();
    let toasts = toasts.clone();
    let events = *events;
    let probe = *probe;
    effect(move || {
        let Some(pending) = flow.pending() else {
            return;
        };
        match switch::settle(
            &session.phase(),
            pending.from_generation,
            session.start_generation(),
        ) {
            Settle::Pending => {}
            Settle::Succeeded => {
                if let SwitchIntent::Config { transaction } = &pending.intent {
                    transaction.commit(&flow);
                }
                flow.clear();
                let name = node_display_name(&data, &pending.target_id);
                match &pending.intent {
                    SwitchIntent::Node => {
                        #[cfg(not(target_arch = "wasm32"))]
                        {
                            let restored = session.restoration();
                            let result = session.finish_node_switch(
                                &data,
                                &pending.target_id,
                                restored.is_none(),
                            );
                            if let Some(reason) = restored {
                                events.record(EventKind::Failure, "切换失败，原内核已恢复运行");
                                toasts.failure("切换失败，原内核已恢复运行", reason);
                                return;
                            }
                            if let Err(message) = result {
                                events.record(EventKind::Failure, "节点已切换，但未保存选择");
                                let data = data.clone();
                                let session = session.clone();
                                let flow = flow.clone();
                                let notices = toasts.clone();
                                let target = pending.target_id.clone();
                                toasts.failure_with_retry(
                                    "节点已切换，但未保存选择",
                                    message,
                                    move || flow.retry_choice(&data, &session, &notices, &target),
                                );
                                return;
                            }
                        }
                        let title = pending.intent.success_text(&name);
                        events.record(EventKind::Success, title.clone());
                        let generation = session.start_generation();
                        let target = pending.target_id.clone();
                        let (session, data, flow, notices) =
                            (session.clone(), data.clone(), flow.clone(), toasts.clone());
                        toasts.success_with_action(title, "验证", move || {
                            let Some(node) =
                                switch_probe_target(&session, &data, &flow, &target, generation)
                            else {
                                notices.info("连接已变化，请在主窗口重新检测当前节点");
                                return;
                            };
                            crate::probes::request(&probe, &node, &session, &data, &notices, false);
                        });
                    }
                    SwitchIntent::Config { .. } => {
                        events.record(EventKind::Success, "内核配置已生效");
                        toasts.success(pending.intent.success_text(&name));
                    }
                    SwitchIntent::ReapplyNode | SwitchIntent::Routing { .. } => {
                        let title = pending.intent.success_text(&name);
                        events.record(EventKind::Success, title.clone());
                        toasts.success(title);
                    }
                }
            }
            Settle::Rollback { reason } => {
                flow.clear();
                let name = node_display_name(&data, &pending.target_id);
                match &pending.intent {
                    SwitchIntent::Node => {
                        events.record(EventKind::Failure, format!("切换失败 · {name}"));
                    }
                    SwitchIntent::ReapplyNode | SwitchIntent::Config { .. } => {
                        events.record(EventKind::Failure, format!("设置未生效 · {reason}"));
                    }
                    SwitchIntent::Routing { .. } => {
                        events.record(EventKind::Failure, format!("分流未生效 · {reason}"));
                    }
                }
                let (title, detail) = pending.intent.failure_text(&name, &reason);
                match &pending.intent {
                    SwitchIntent::Node => {
                        #[cfg(not(target_arch = "wasm32"))]
                        let mut detail = detail;
                        #[cfg(not(target_arch = "wasm32"))]
                        {
                            if let Some(reason) = session.restoration() {
                                detail = format!("{reason}；原内核恢复未完成：{detail}");
                            }
                            let _ = session.finish_node_switch(&data, &pending.target_id, false);
                        }
                        let rollback = if data.settings().current_node == pending.rollback_to {
                            Ok(())
                        } else {
                            data.set_current_node(pending.rollback_to)
                        };
                        let (title, detail) =
                            switch::node_rollback_failure_text(title, detail, rollback);
                        toasts.failure(title, detail);
                    }
                    SwitchIntent::ReapplyNode => toasts.failure(title, detail),
                    SwitchIntent::Config { transaction } => {
                        report_rollback_restore(
                            &toasts,
                            transaction.rollback(&data, &flow),
                            title,
                            detail,
                            "设置未生效，且设置还原失败",
                            &reason,
                        );
                    }
                    SwitchIntent::Routing { previous, .. } => {
                        report_rollback_restore(
                            &toasts,
                            data.set_routing_mode(*previous),
                            title,
                            detail,
                            "分流未生效，且档位还原失败",
                            &reason,
                        );
                    }
                }
            }
        }
    });
}

fn report_corrupt_fallbacks(data: &DataStore, toasts: &Toasts, events: &Events) {
    for fallback in data.corrupt_fallbacks() {
        let (title, detail) = fallback_message(fallback);
        events.record(EventKind::Failure, &title);
        toasts.failure(title, detail);
    }
}

fn fallback_message(fallback: &xrz_model::CorruptFallback) -> (String, String) {
    use xrz_model::store::{ConfigFile, LoadFailure};
    let (problem, reason) = match &fallback.cause {
        LoadFailure::InvalidContent => ("配置损坏", "无法解析".to_owned()),
        LoadFailure::Unreadable(error) => ("配置读取失败", io_copy::reason(error)),
    };
    let (what, file, action) = match fallback.file {
        ConfigFile::Settings => (
            "设置",
            "settings.json",
            "已回退默认设置：本地端口回到 SOCKS 10808 / HTTP 10809。若旧端口仍被其它程序占用，连接可能失败。",
        ),
        ConfigFile::Nodes => ("节点", "nodes.json", "已回退为空节点列表。"),
        ConfigFile::NodePrefs => ("收藏与置顶", "node-prefs.json", "暂用空的收藏与置顶列表。"),
    };
    let backup = match &fallback.backup {
        Ok(path) if fallback.file == ConfigFile::NodePrefs => format!(
            "原文件已备份到数据目录下的 {}。",
            path.file_name().unwrap_or_default().to_string_lossy()
        ),
        Ok(path) => format!(
            "原文件已备份为 {}。",
            path.file_name().unwrap_or_default().to_string_lossy()
        ),
        Err(error) => {
            let reason = match fallback.cause {
                LoadFailure::Unreadable(_) => "未备份原文件。".to_owned(),
                LoadFailure::InvalidContent => {
                    format!("原文件备份失败：{}。", io_copy::reason(error))
                }
            };
            format!("{reason}已暂停保存{what}。请手动保留原件，修复文件或访问权限后重启。")
        }
    };
    (
        format!("{what}{problem}，已回退默认值"),
        format!("{file} {reason}，{action}{backup}"),
    )
}

#[test]
fn failed_node_prefs_backup_explains_write_protection() {
    let (title, detail) = fallback_message(&xrz_model::CorruptFallback {
        file: xrz_model::store::ConfigFile::NodePrefs,
        cause: xrz_model::store::LoadFailure::InvalidContent,
        backup: Err(std::io::ErrorKind::PermissionDenied.into()),
    });
    assert!(title.contains("收藏与置顶配置损坏"));
    assert!(detail.contains("node-prefs.json"));
    assert!(detail.contains("备份失败"));
    assert!(detail.contains("暂停保存"));
    assert!(detail.contains("重启"));
    assert!(!detail.contains("已备份"));
}

#[test]
fn failed_backup_is_not_reported_as_corruption_or_success() {
    use std::io::ErrorKind::PermissionDenied;
    let (title, detail) = fallback_message(&xrz_model::CorruptFallback {
        file: xrz_model::store::ConfigFile::Nodes,
        cause: xrz_model::store::LoadFailure::Unreadable(PermissionDenied.into()),
        backup: Err(std::io::Error::from_raw_os_error(9999)),
    });
    assert!(title.contains("读取失败"));
    assert!(detail.contains("未备份原文件"));
    assert!(detail.contains("暂停保存节点"));
    assert!(detail.contains("重启"));
    assert!(!detail.contains("已备份"));
}

#[cfg(not(target_arch = "wasm32"))]
const BUNDLED_GEO_FAILURE_TITLE: &str = "随包 geo 资产未导入";

#[cfg(not(target_arch = "wasm32"))]
const BUNDLED_GEO_FAILURE_HINT: &str = "可手动指定 geo 资产目录，或在设置中下载 geo 资产";

#[cfg(not(target_arch = "wasm32"))]
fn report_bundled_geo_failure(data: &DataStore, toasts: &Toasts, events: &Events) {
    let Some(reason) = data.bundled_geo_failure() else {
        return;
    };
    events.record(
        EventKind::Failure,
        format!("{BUNDLED_GEO_FAILURE_TITLE}：{reason}"),
    );
    toasts.failure(
        BUNDLED_GEO_FAILURE_TITLE,
        format!("{reason}；{BUNDLED_GEO_FAILURE_HINT}"),
    );
}

#[cfg(unix)]
fn recover_previous_session(
    data: &DataStore,
    session: &KernelSession,
    toasts: &Toasts,
    events: &Events,
) {
    let dir = data.dir();
    if matches!(dir.join(xrz_core::PIDFILE_NAME).try_exists(), Ok(false)) {
        return;
    }
    session.set_recovering(true);
    let (session, toasts, events) = (session.clone(), toasts.clone(), *events);
    spawn(async move {
        let result = blocking(move || xrz_core::reclaim_stale_kernel(&dir)).await;
        if let Ok(Some(notice)) = result {
            if !notice.reclaimed {
                session.fail(&notice.message);
            }
            report_orphan_reclaim(notice, &toasts, &events);
        } else if result.is_err() {
            session.fail("检查上次会话失败，请检查内核进程后重试");
        }
        session.set_recovering(false);
    });
}
#[cfg(all(unix, not(target_arch = "wasm32")))]
fn report_orphan_reclaim(notice: xrz_core::ReclaimNotice, toasts: &Toasts, events: &Events) {
    events.record(EventKind::Failure, notice.message.clone());
    if notice.reclaimed {
        toasts.info(notice.message);
    } else {
        toasts.failure("未能确认上次会话已结束", notice.message);
    }
}

fn switch_probe_target(
    session: &KernelSession,
    data: &DataStore,
    flow: &SwitchFlow,
    target: &str,
    generation: u64,
) -> Option<xrz_model::Node> {
    if flow.configuration_busy(session) || session.start_generation() != generation {
        return None;
    }
    let running = session.running_node()?;
    data.current_node()
        .filter(|node| node.id == target && running.id == target && running.same_target(node))
}

fn find_node(data: &DataStore, id: &str) -> Option<xrz_model::Node> {
    let nodes = data.nodes();
    nodes.iter().find(|n| n.id == id).cloned()
}

fn node_display_name(data: &DataStore, id: &str) -> String {
    find_node(data, id)
        .map(|n| n.name)
        .unwrap_or_else(|| format!("#{id}"))
}

fn report_rollback_restore(
    toasts: &Toasts,
    restore: Result<(), String>,
    title: String,
    detail: String,
    restore_failed_title: &'static str,
    reason: &str,
) {
    match restore {
        Ok(()) => toasts.failure(title, detail),
        Err(error) => toasts.failure(restore_failed_title, format!("{reason}；还原失败：{error}")),
    }
}

pub(crate) fn observe_session_events(
    session: &KernelSession,
    data: &DataStore,
    flow: &SwitchFlow,
    events: &Events,
) {
    let session = session.clone();
    let data = data.clone();
    let flow = flow.clone();
    let events = *events;
    let previous = std::rc::Rc::new(std::cell::Cell::new(None::<Phase>));
    effect(move || {
        let phase = session.phase();
        let last = previous.replace(Some(phase.clone()));
        let Some(last) = last else {
            return;
        };
        if last == phase {
            return;
        }
        let switching = flow.pending().is_some();
        match (last, phase) {
            (Phase::Stopped | Phase::Failed(..) | Phase::Starting, Phase::Running)
                if !switching =>
            {
                let name = data
                    .current_node()
                    .map(|node| node.name)
                    .unwrap_or_else(|| "节点".to_owned());
                events.record(EventKind::Success, format!("内核已启动 · {name}"));
            }
            (_, Phase::StopUnconfirmed(reason)) => {
                events.record(EventKind::Failure, format!("停止未确认 · {reason}"));
            }
            (
                Phase::Running | Phase::Starting | Phase::Stopping | Phase::StopUnconfirmed(_),
                Phase::Stopped,
            ) => {
                events.record(EventKind::Info, "内核已停止");
            }
            (Phase::Starting, Phase::Failed(_, reason)) => {
                let reason = reason.unwrap_or_else(|| "原因未提供".to_owned());
                events.record(EventKind::Failure, format!("启动失败 · {reason}"));
            }
            (Phase::Running | Phase::Stopping, Phase::Failed(_, reason)) => {
                let reason = reason.unwrap_or_else(|| "原因未提供".to_owned());
                events.record(EventKind::Failure, format!("异常退出 · {reason}"));
            }
            _ => {}
        }
    });
}

pub(crate) fn observe_proxy_events(proxy: &ProxyService, events: &Events) {
    let proxy = proxy.clone();
    let events = *events;
    let previous = std::cell::Cell::new(None);
    effect(move || {
        let status = (proxy.active(), proxy.needs_recovery());
        if previous
            .replace(Some(status))
            .is_some_and(|last| last != status)
        {
            let (kind, message) = match status {
                (_, true) => (EventKind::Failure, "系统代理状态未确认，请重试还原"),
                (true, false) => (EventKind::Info, "系统代理已开启"),
                (false, false) => (EventKind::Info, "本次系统代理接管已结束"),
            };
            events.record(kind, message);
        }
    });
}

pub(crate) fn observe_sysproxy_auto_restore(
    data: &DataStore,
    session: &KernelSession,
    flow: &SwitchFlow,
    proxy: &ProxyService,
    toasts: &Toasts,
) {
    let data = data.clone();
    let session = session.clone();
    let flow = flow.clone();
    let proxy = proxy.clone();
    let toasts = toasts.clone();
    effect(move || {
        if !should_auto_restore(session.is_exiting(), &session.phase(), proxy.active()) {
            return;
        }
        if flow.pending().is_some() || session.install_stage().is_some() {
            return;
        }
        proxy.auto_restore(&data, &toasts);
    });
}

fn on_startup_ready(session: &KernelSession, connect: impl FnOnce(&KernelSession) + 'static) {
    let session = session.clone();
    let pending = std::cell::Cell::new(Some(connect));
    effect(move || {
        if !session.recovering()
            && let Some(connect) = pending.take()
        {
            untracked(|| {
                if session.phase() == Phase::Stopped && !session.is_exiting() {
                    connect(&session);
                }
            });
        }
    });
}

fn observe_start_minimized(data: &DataStore, tray_available: bool) {
    if !tray_available || !untracked(|| data.settings()).start_minimized {
        return;
    }
    let done = std::cell::Cell::new(false);
    effect(move || {
        if done.get() {
            return;
        }
        let Some(window) = main_window_slot().get() else {
            return;
        };
        done.set(true);
        window.minimize();
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn tray_look(session: &KernelSession, data: &DataStore) -> tray::TrayLook {
    let phase = session.phase();
    let label = phase.label();
    match phase {
        crate::session::Phase::Running => tray::TrayLook::Running {
            detail: session
                .display_node(data)
                .map(|n| format!("（{}）", tray::node_label(&data.nodes(), &n)))
                .unwrap_or_default(),
        },
        phase @ (crate::session::Phase::Starting | crate::session::Phase::Stopping) => {
            tray::TrayLook::Transition {
                label: phase.label(),
            }
        }
        crate::session::Phase::Failed(_, detail) => tray::TrayLook::Failed { label, detail },
        crate::session::Phase::StopUnconfirmed(reason) => tray::TrayLook::Failed {
            label,
            detail: Some(reason),
        },
        crate::session::Phase::Stopped => tray::TrayLook::Stopped,
    }
}

#[cfg(not(target_arch = "wasm32"))]
struct TrayUpdater {
    updater: Updater,
    data: DataStore,
}

#[cfg(not(target_arch = "wasm32"))]
impl TrayUpdater {
    fn new(updater: Updater, data: DataStore) -> Self {
        Self { updater, data }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl tray::KernelUpdateEntry for TrayUpdater {
    fn busy(&self) -> bool {
        self.updater.busy()
    }

    fn start_blocker(&self) -> Option<&'static str> {
        self.updater.start_blocker()
    }

    fn check(&self) {
        self.updater.check(&self.data);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn tray_pump(deps: &std::rc::Rc<TrayDispatch>) {
    let key = tray_key(deps);
    if deps
        .last
        .borrow()
        .as_ref()
        .is_some_and(|known| known.same(&key))
    {
        return;
    }
    let spec = if key.sharing {
        vec![
            tray::status_line(&key.phase),
            tray::TrayItemSpec::Action {
                id: tray::ID_SHOW.into(),
                label: "显示窗口".into(),
                enabled: true,
            },
            tray::TrayItemSpec::Action {
                id: tray::ID_QUIT.into(),
                label: "退出".into(),
                enabled: !key.exiting,
            },
        ]
    } else {
        tray::connection_menu_spec(
            key.nodes.as_slice(),
            key.current.as_deref(),
            key.switching.as_deref(),
            key.proxy_active,
            (&key.phase, key.connection),
            key.busy,
            tray::TrayFlags {
                previous: key.previous.as_deref(),
                start_blocker: None,
                proxy_blocked: key.proxy_blocked,
                local_ports_only: key.local_ports_only,
                recovery: key.recovery,
                proxy_unconfirmed: key.proxy_unconfirmed,
                proxy_pending: key.proxy_pending,
                update_check_blocked: key.update_check_blocked,
                switch_pending: key.switch_pending,
                exiting: key.exiting,
            },
        )
    };
    let look = if key.sharing {
        match key.phase {
            Phase::Running => tray::TrayLook::Running {
                detail: String::new(),
            },
            Phase::Failed(..) | Phase::StopUnconfirmed(_) => tray::TrayLook::Failed {
                label: key.phase.label(),
                detail: None,
            },
            _ => tray_look(&deps.session, &deps.data),
        }
    } else {
        tray_look(&deps.session, &deps.data)
    };
    deps.presentation
        .set(Some(tray::Presentation { items: spec, look }));
    *deps.last.borrow_mut() = Some(key);
}

#[cfg(not(target_arch = "wasm32"))]
struct TrayDispatch {
    session: KernelSession,
    data: DataStore,
    proxy: ProxyService,
    flow: SwitchFlow,
    exit: crate::exit::ExitFlow,
    toasts: Toasts,
    nav: Nav,
    entry: TrayUpdater,
    last: std::cell::RefCell<Option<TrayKey>>,
    presentation: Signal<Option<tray::Presentation>>,
}

#[cfg(not(target_arch = "wasm32"))]
struct TrayKey {
    sharing: bool,
    nodes: std::rc::Rc<Vec<xrz_model::Node>>,
    current: Option<String>,
    previous: Option<String>,
    switching: Option<String>,
    connection: ConnectionMenu,
    proxy_blocked: bool,
    local_ports_only: bool,
    recovery: bool,
    proxy_active: bool,
    proxy_unconfirmed: bool,
    proxy_pending: bool,
    update_check_blocked: bool,
    switch_pending: bool,
    phase: Phase,
    busy: bool,
    exiting: bool,
}

#[cfg(not(target_arch = "wasm32"))]
impl TrayKey {
    fn same(&self, other: &Self) -> bool {
        self.sharing == other.sharing
            && std::rc::Rc::ptr_eq(&self.nodes, &other.nodes)
            && self.current == other.current
            && self.previous == other.previous
            && self.switching == other.switching
            && self.connection == other.connection
            && self.local_ports_only == other.local_ports_only
            && self.proxy_blocked == other.proxy_blocked
            && self.recovery == other.recovery
            && self.proxy_active == other.proxy_active
            && self.proxy_unconfirmed == other.proxy_unconfirmed
            && self.proxy_pending == other.proxy_pending
            && self.update_check_blocked == other.update_check_blocked
            && self.switch_pending == other.switch_pending
            && self.phase == other.phase
            && self.busy == other.busy
            && self.exiting == other.exiting
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn tray_key(deps: &TrayDispatch) -> TrayKey {
    TrayKey {
        sharing: deps.nav.sharing(),
        nodes: deps.data.nodes(),
        current: deps.session.display_node(&deps.data).map(|n| n.id),
        previous: deps.flow.return_target(&deps.session),
        switching: deps.flow.switching_target(),
        connection: current_connection_menu(&deps.session, &deps.entry.updater),
        proxy_blocked: deps.proxy.blocked(),
        local_ports_only: deps.proxy.port_hint().is_some(),
        recovery: deps.proxy.needs_recovery(),
        proxy_active: deps.proxy.active(),
        proxy_unconfirmed: deps.proxy.takeover_unconfirmed(),
        proxy_pending: deps.proxy.pending().is_some(),
        update_check_blocked: !deps.entry.updater.can_check(),
        switch_pending: deps.flow.pending_operation(&deps.session).is_some(),
        phase: deps.session.phase(),
        busy: deps.entry.busy(),
        exiting: deps.session.is_exiting(),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn dispatch_tray(action: TrayAction, deps: &TrayDispatch) {
    if (deps.session.is_exiting() && action != TrayAction::ShowWindow)
        || (deps.nav.sharing() && !matches!(action, TrayAction::ShowWindow | TrayAction::Quit))
    {
        return;
    }
    match action {
        TrayAction::ShowWindow => focus_main_window(),
        TrayAction::Connect | TrayAction::Disconnect | TrayAction::KernelSettings => {
            dispatch_connection(
                action,
                &deps.session,
                &deps.data,
                &deps.flow,
                deps.nav,
                &deps.entry.updater,
            );
        }
        TrayAction::ShowLogs => {
            focus_main_window();
            deps.nav.open_logs();
        }
        TrayAction::CheckKernelUpdate => deps.entry.check(),
        TrayAction::ReturnToNode(ref id)
            if deps.flow.return_target(&deps.session).as_ref() != Some(id) => {}
        TrayAction::ReturnToNode(target_id) | TrayAction::SwitchNode(target_id) => {
            if deps.proxy.pending().is_some() {
                return;
            }
            switch::execute_switch(
                &deps.data,
                &deps.session,
                &deps.flow,
                &deps.toasts,
                target_id,
            )
        }
        TrayAction::SearchNodes => {
            focus_main_window();
            deps.nav.request_quick_switch();
        }
        TrayAction::EnableSysProxy | TrayAction::RestoreSysProxy => {
            if !deps
                .proxy
                .can_toggle(&deps.session, deps.flow.pending().is_some())
            {
                return;
            }
            if action == TrayAction::RestoreSysProxy {
                deps.proxy.turn_off(&deps.session, &deps.data, &deps.toasts);
            } else {
                deps.proxy.turn_on(&deps.session, &deps.data, &deps.toasts);
            }
        }
        TrayAction::Quit => {
            focus_main_window();
            deps.exit.begin(&deps.session, &deps.proxy, &deps.data);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConnectionMenu {
    Stop,
    RetryStop,
    Starting,
    Stopping,
    Start,
    #[cfg(not(target_arch = "wasm32"))]
    Install,
    #[cfg(not(target_arch = "wasm32"))]
    InspectProblem,
    #[cfg(not(target_arch = "wasm32"))]
    Installing,
}

impl ConnectionMenu {
    fn for_phase(phase: &Phase, stopped: Self) -> Self {
        match phase {
            Phase::Running => Self::Stop,
            Phase::StopUnconfirmed(_) => Self::RetryStop,
            Phase::Starting => Self::Starting,
            Phase::Stopping => Self::Stopping,
            Phase::Stopped | Phase::Failed(..) => stopped,
        }
    }

    fn label_for(self, selected: bool) -> &'static str {
        if !selected && (self == Self::Start || self.opens_kernel_settings()) {
            "启动内核（先选择节点）"
        } else {
            self.label()
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Stop => "停止内核",
            Self::RetryStop => "重试停止内核",
            Self::Starting => "启动中…",
            Self::Stopping => "停止中…",
            Self::Start => "启动内核",
            #[cfg(not(target_arch = "wasm32"))]
            Self::Install => "安装内核…",
            #[cfg(not(target_arch = "wasm32"))]
            Self::InspectProblem => "查看内核问题…",
            #[cfg(not(target_arch = "wasm32"))]
            Self::Installing => "安装中",
        }
    }

    fn enabled(self) -> bool {
        matches!(self, Self::Start | Self::Stop | Self::RetryStop) || self.opens_kernel_settings()
    }

    fn allowed(self, selected: bool, busy: bool) -> bool {
        self.enabled()
            && (matches!(self, Self::Stop | Self::RetryStop) || selected)
            && (!self.opens_kernel_settings() || !busy)
    }

    fn opens_kernel_settings(self) -> bool {
        self.action() == tray::TrayAction::KernelSettings
    }

    fn action(self) -> tray::TrayAction {
        match self {
            #[cfg(not(target_arch = "wasm32"))]
            Self::Install | Self::InspectProblem => tray::TrayAction::KernelSettings,
            Self::Stop | Self::RetryStop | Self::Starting | Self::Stopping => {
                tray::TrayAction::Disconnect
            }
            Self::Start => tray::TrayAction::Connect,
            #[cfg(not(target_arch = "wasm32"))]
            Self::Installing => tray::TrayAction::Connect,
        }
    }

    fn accepts(self, action: &tray::TrayAction) -> bool {
        self.enabled() && &self.action() == action
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn current_connection_menu(session: &KernelSession, updater: &Updater) -> ConnectionMenu {
    connection_menu(
        &session.phase(),
        &updater.installed(),
        session.install_stage().is_some()
            || matches!(updater.phase(), crate::updater::UpdatePhase::Installing),
    )
}

#[cfg(not(target_arch = "wasm32"))]
fn connection_enabled(
    kind: ConnectionMenu,
    session: &KernelSession,
    data: &DataStore,
    flow: &SwitchFlow,
    nav: Nav,
    updater: &Updater,
) -> bool {
    (if kind == ConnectionMenu::RetryStop {
        !session.is_exiting() && flow.pending_operation(session).is_none()
    } else {
        !flow.configuration_busy(session)
    }) && !nav.sharing()
        && kind.allowed(data.current_node().is_some(), updater.busy())
}

#[cfg(not(target_arch = "wasm32"))]
fn dispatch_connection(
    action: TrayAction,
    session: &KernelSession,
    data: &DataStore,
    flow: &SwitchFlow,
    nav: Nav,
    updater: &Updater,
) {
    let kind = current_connection_menu(session, updater);
    if !kind.accepts(&action) || !connection_enabled(kind, session, data, flow, nav, updater) {
        return;
    }
    match kind {
        ConnectionMenu::Stop | ConnectionMenu::RetryStop => session.stop_kernel(),
        ConnectionMenu::Start => connect_current(session, data),
        ConnectionMenu::Install | ConnectionMenu::InspectProblem => {
            focus_main_window();
            nav.open_settings_at(crate::nav::SettingsSection::Kernel);
        }
        ConnectionMenu::Starting | ConnectionMenu::Stopping | ConnectionMenu::Installing => {}
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn connection_menu(
    phase: &Phase,
    installed: &crate::updater::InstalledKernel,
    installing: bool,
) -> ConnectionMenu {
    use crate::updater::InstalledKernel;

    let stopped = if installing {
        ConnectionMenu::Installing
    } else {
        match installed {
            InstalledKernel::Missing => ConnectionMenu::Install,
            InstalledKernel::Unusable { .. } => ConnectionMenu::InspectProblem,
            InstalledKernel::Unknown | InstalledKernel::Found { .. } => ConnectionMenu::Start,
        }
    };
    ConnectionMenu::for_phase(phase, stopped)
}

fn setup_app_menu(
    session: &KernelSession,
    data: &DataStore,
    proxy: &ProxyService,
    flow: &SwitchFlow,
    exit: &crate::exit::ExitFlow,
    nav: Nav,
    toasts: &Toasts,
) {
    let menu_session = session.clone();
    let menu_data = data.clone();
    let menu_proxy = proxy.clone();
    let menu_flow = flow.clone();
    let menu_exit = exit.clone();
    #[cfg(not(target_arch = "wasm32"))]
    let updater = use_context::<Updater>().expect("Updater");
    let menu_nav = nav;
    let menu_toasts = toasts.clone();
    effect(move || {
        use nsh_core::element::desktop::{MenuItem, set_application_menu};
        #[cfg(not(target_arch = "wasm32"))]
        let connection_kind = current_connection_menu(&menu_session, &updater);
        #[cfg(target_arch = "wasm32")]
        let connection_kind =
            ConnectionMenu::for_phase(&menu_session.phase(), ConnectionMenu::Start);
        let connection_label = connection_kind.label_for(menu_data.current_node().is_some());
        let connection = MenuItem::new(connection_label).shortcut("mod+enter");
        #[cfg(not(target_arch = "wasm32"))]
        let connection = connection.disabled(!connection_enabled(
            connection_kind,
            &menu_session,
            &menu_data,
            &menu_flow,
            menu_nav,
            &updater,
        ));
        let connection = connection.on_select({
            #[cfg(not(target_arch = "wasm32"))]
            let updater = updater.clone();
            let (session, data, flow) =
                (menu_session.clone(), menu_data.clone(), menu_flow.clone());
            move || {
                #[cfg(not(target_arch = "wasm32"))]
                dispatch_connection(
                    connection_kind.action(),
                    &session,
                    &data,
                    &flow,
                    menu_nav,
                    &updater,
                );
                #[cfg(target_arch = "wasm32")]
                if !flow.configuration_busy(&session)
                    && !menu_nav.sharing()
                    && ConnectionMenu::for_phase(&session.phase(), ConnectionMenu::Start)
                        .accepts(&connection_kind.action())
                {
                    if session.phase() == crate::session::Phase::Running {
                        session.stop_kernel();
                    } else {
                        crate::session::connect_current(&session, &data);
                    }
                }
            }
        });
        let view_mode = menu_data.console_view();
        set_application_menu(vec![
            MenuItem::submenu(
                "文件",
                vec![
                    connection,
                    MenuItem::separator(),
                    MenuItem::new("切换节点…")
                        .shortcut("mod+k")
                        .on_select(move || menu_nav.request_quick_switch()),
                    MenuItem::separator(),
                    MenuItem::new("设置…")
                        .shortcut("mod+,")
                        .on_select(move || menu_nav.open_settings()),
                    MenuItem::separator(),
                    MenuItem::new("退出").on_select({
                        let (exit, session, proxy, data) = (
                            menu_exit.clone(),
                            menu_session.clone(),
                            menu_proxy.clone(),
                            menu_data.clone(),
                        );
                        move || {
                            focus_main_window();
                            exit.begin(&session, &proxy, &data);
                        }
                    }),
                ],
            ),
            MenuItem::submenu(
                "视图",
                [
                    ("默认视图", xrz_model::ConsoleView::Default),
                    ("高级视图", xrz_model::ConsoleView::Advanced),
                ]
                .map(|(label, view)| {
                    MenuItem::new(label).checked(view_mode == view).on_select({
                        let (data, toasts) = (menu_data.clone(), menu_toasts.clone());
                        move || data.request_console_view(view, &toasts)
                    })
                }),
            ),
        ]);
    });
}

pub(crate) const TITLE_BAR_HEIGHT: f32 = 32.0;
pub const DESKTOP_WINDOW_SIZE: (i32, i32) = (960, 720);

const DEFAULT_WINDOW_SIZE: (i32, i32) = (560, 720);

fn main_window_size(mode: xrz_model::ConsoleView) -> (i32, i32) {
    match mode {
        xrz_model::ConsoleView::Default => DEFAULT_WINDOW_SIZE,
        xrz_model::ConsoleView::Advanced => DESKTOP_WINDOW_SIZE,
    }
}

fn observe_main_size(data: DataStore, owns_window: bool) {
    let mode = computed(move || data.console_view());
    let window = nsh_core::element::desktop::current_window();
    let initial = mode.get_untracked();
    let applied = std::cell::Cell::new(owns_window.then_some(initial));
    let anchor = std::cell::Cell::new(None::<MainWindowAnchor>);
    effect(move || {
        let next = mode.get();
        if applied.get() == Some(next) {
            return;
        }
        let starting = applied.get().is_none() && next == initial;
        let state = if starting {
            window.state()
        } else {
            untracked(|| window.state())
        }
        .filter(|state| {
            !state.minimized
                && state.bounds.size.width.0 > 0.0
                && state.content_bounds.size.width.0 > 0.0
        });
        if starting && state.is_none() {
            return;
        }
        applied.set(Some(next));
        let (bounds, attributes) = desktop_window_policy(main_window_size(next));
        let mut frame = nsh_core::desktop::WindowFrame {
            width: Some(bounds.width),
            animated: Some(false),
            ..Default::default()
        };
        if let Some(state) = state {
            if starting
                && (next == xrz_model::ConsoleView::Default
                    || state.content_bounds.size.width == bounds.width)
            {
                window.set(attributes);
                return;
            }
            let outer = state.bounds;
            let width =
                bounds.width.0 + (outer.size.width.0 - state.content_bounds.size.width.0).max(0.0);
            frame.width = Some(px(width));
            if let Some(display) = untracked(nsh_core::element::desktop::displays)
                .into_iter()
                .find(|d| Some(d.id) == state.display)
            {
                let (x, next_anchor) = main_window_switch_x(
                    anchor.get(),
                    display.id,
                    outer,
                    display.visible_bounds,
                    width,
                );
                anchor.set(Some(next_anchor));
                frame.x = Some(px(x));
            } else if starting {
                frame.x = Some(px(outer.origin.x.0 + (outer.size.width.0 - width) * 0.5));
            }
        }
        if os() == nsh_core::platform::Os::Windows {
            window.set(desktop_window_switch_attributes());
            window.set_bounds(frame);
            let deferred_window = window.clone();
            after_answer(move || {
                if mode.get_untracked() == next {
                    deferred_window.set(attributes);
                }
            });
        } else {
            window.set(attributes);
            window.set_bounds(frame);
        }
    });
}

const MAIN_WINDOW_MOVE_EPSILON: f32 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq)]
struct MainWindowAnchor {
    display: nsh_core::desktop::DisplayId,
    center_x: f32,
    origin_x: f32,
    width: f32,
}

impl MainWindowAnchor {
    fn matches(self, display: nsh_core::desktop::DisplayId, outer: Bounds<Points>) -> bool {
        self.display == display
            && (self.origin_x - outer.origin.x.0).abs() <= MAIN_WINDOW_MOVE_EPSILON
            && (self.width - outer.size.width.0).abs() <= MAIN_WINDOW_MOVE_EPSILON
    }
}

fn main_window_switch_x(
    anchor: Option<MainWindowAnchor>,
    display: nsh_core::desktop::DisplayId,
    outer: Bounds<Points>,
    visible: Bounds<Points>,
    width: f32,
) -> (f32, MainWindowAnchor) {
    let actual_center = outer.origin.x.0 + outer.size.width.0 * 0.5;
    let center = anchor
        .filter(|known| known.matches(display, outer))
        .map_or(actual_center, |known| known.center_x);
    let left = visible.origin.x.0;
    let x = (center - width * 0.5).clamp(left, left + (visible.size.width.0 - width).max(0.0));
    (
        x,
        MainWindowAnchor {
            display,
            center_x: center,
            origin_x: x,
            width,
        },
    )
}

fn desktop_window_policy(
    (width, height): (i32, i32),
) -> (Size<Points>, nsh_core::desktop::WindowAttributes) {
    let bounds = size(px(width as f32), px(height as f32));
    let mut attributes = nsh_core::desktop::WindowAttributes::default();
    attributes.title_bar = Some(crate::window_chrome::title_bar_options());
    attributes.min_size = Some(Some(bounds));
    attributes.max_size = Some(Some(bounds));
    attributes.resizable = Some(false);
    attributes.maximizable = Some(false);
    (bounds, attributes)
}

fn desktop_window_switch_attributes() -> nsh_core::desktop::WindowAttributes {
    let mut attributes = nsh_core::desktop::WindowAttributes::default();
    attributes.min_size = Some(Some(size(
        px(DEFAULT_WINDOW_SIZE.0 as f32),
        px(DEFAULT_WINDOW_SIZE.1 as f32),
    )));
    attributes.max_size = Some(Some(size(
        px(DESKTOP_WINDOW_SIZE.0 as f32),
        px(DESKTOP_WINDOW_SIZE.1 as f32),
    )));
    attributes.resizable = Some(false);
    attributes.maximizable = Some(false);
    attributes
}

fn desktop_window(id: &'static str, dimensions: (i32, i32)) -> nsh_core::element::desktop::Window {
    let (bounds, attributes) = desktop_window_policy(dimensions);
    nsh_core::element::desktop::window()
        .id(id)
        .default_size(bounds)
        .restore_bounds(false)
        .attributes(attributes)
}

#[test]
fn manifest_matches_desktop_window_policy() {
    let manifest: serde_json::Value =
        serde_json::from_str(include_str!("../../../nsh.json")).unwrap();
    let window = &manifest["window"];
    for (mode, width, keys) in [
        (
            xrz_model::ConsoleView::Default,
            560,
            &["defaultSize", "minSize"][..],
        ),
        (xrz_model::ConsoleView::Advanced, 960, &["maxSize"][..]),
    ] {
        let (bounds, attributes) = desktop_window_policy(main_window_size(mode));
        assert_eq!(bounds, size(px(width as f32), px(720.0)));
        assert_eq!(attributes.min_size, Some(Some(bounds)));
        assert_eq!(attributes.max_size, Some(Some(bounds)));
        assert_eq!(attributes.resizable, Some(false));
        assert_eq!(attributes.maximizable, Some(false));
        assert_eq!(attributes.close_on_press, None);
        let bar = attributes.title_bar.expect("两窗共用标题栏属性");
        assert_eq!(bar.style, nsh_core::desktop::TitleBarStyle::Hidden);
        assert_eq!(bar.height, Some(px(TITLE_BAR_HEIGHT)));
        for key in keys {
            assert_eq!(
                window[*key],
                serde_json::json!({"width":width,"height":720})
            );
        }
    }
    assert_eq!(window["titleBar"]["style"], "hidden");
    let launch = nsh_core::desktop::MainWindowOptions::from_json(window).unwrap();
    assert_eq!(
        launch.default_position,
        Some(nsh_core::desktop::WindowPosition::Center)
    );
    assert!(!launch.restore_bounds);
    assert_eq!(window["titleBar"]["height"], TITLE_BAR_HEIGHT as u32);
    assert_eq!(window["closeOnPress"], false);
    assert_eq!(window["resizable"], false);
    assert_eq!(window["maximizable"], false);
}

#[cfg(test)]
mod main_window_geometry_tests {
    use super::*;
    use nsh_core::desktop::DisplayId;

    fn rect(x: f32, width: f32) -> Bounds<Points> {
        Bounds::new(point(px(x), px(0.0)), size(px(width), px(720.0)))
    }

    #[test]
    fn edge_docked_default_view_returns_to_the_same_edge() {
        let visible = rect(0.0, 1440.0);
        for (x, expanded) in [(0.0, 0.0), (420.0, 220.0), (840.0, 480.0)] {
            let (wide, anchor) =
                main_window_switch_x(None, DisplayId(1), rect(x, 560.0), visible, 960.0);
            assert_eq!(wide, expanded);
            let (restored, _) = main_window_switch_x(
                Some(anchor),
                DisplayId(1),
                rect(wide, 960.0),
                visible,
                560.0,
            );
            assert_eq!(restored, x);
        }
    }

    #[test]
    fn moving_or_changing_displays_resets_the_anchor() {
        let visible = rect(0.0, 1440.0);
        let (_, anchor) =
            main_window_switch_x(None, DisplayId(1), rect(0.0, 560.0), visible, 960.0);
        let restore = |display, x, area| {
            main_window_switch_x(
                Some(anchor),
                DisplayId(display),
                rect(x, 960.0),
                area,
                560.0,
            )
            .0
        };
        assert_eq!(restore(1, 400.0, visible), 600.0);
        assert_eq!(restore(2, 0.0, visible), 200.0);
        assert_eq!(restore(2, -300.0, rect(100.0, 800.0)), 100.0);
        assert_eq!(restore(2, 600.0, rect(100.0, 800.0)), 340.0);
    }

    #[test]
    fn desktop_window_switch_attributes_widen_constraints_without_resizing() {
        let attributes = desktop_window_switch_attributes();
        assert_eq!(attributes.min_size, Some(Some(size(px(560.0), px(720.0)))));
        assert_eq!(attributes.max_size, Some(Some(size(px(960.0), px(720.0)))));
        assert_eq!(attributes.resizable, Some(false));
        assert_eq!(attributes.maximizable, Some(false));
    }
}

#[cfg(test)]
mod session_events_tests {
    use super::*;
    use crate::events::{EventKind, Events};
    use crate::session::KernelEvent;
    use crate::switch::PendingSwitch;
    use nsh_core::element::reactive::{Entered, Runtime};

    struct Bare {
        _entered: Entered,
        session: KernelSession,
        flow: SwitchFlow,
        events: Events,
    }

    fn switch_data_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "xrz-switch-{}-{}",
            std::process::id(),
            xrz_model::Node::new_id()
        ));
        std::fs::create_dir(&dir).expect("独占切换测试目录");
        dir
    }

    fn bare() -> Bare {
        static DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
        let dir = DIR.get_or_init(|| {
            let dir = std::env::temp_dir().join(format!("xrz-app-events-{}", std::process::id()));
            std::fs::create_dir_all(&dir).expect("建临时数据目录");
            dir
        });
        let runtime = Box::leak(Box::new(Runtime::default()));
        let entered = runtime.enter();
        let (session, flow, events) = Owner::detached().run(|| {
            let session = KernelSession::start();
            let flow = SwitchFlow::new();
            let events = Events::new();
            let data = DataStore::open_in(dir);
            observe_session_events(&session, &data, &flow, &events);
            (session, flow, events)
        });
        Bare {
            _entered: entered,
            session,
            flow,
            events,
        }
    }

    fn recorded(events: &Events) -> Vec<(EventKind, String)> {
        events
            .list()
            .with(|entries| entries.iter().map(|e| (e.kind, e.text.clone())).collect())
    }

    fn start_to_running(session: &KernelSession) {
        session.apply(KernelEvent::StateChanged(Phase::Starting));
        session.apply(KernelEvent::StateChanged(Phase::Running));
    }

    #[cfg(unix)]
    #[test]
    fn auto_connect_is_consumed_when_recovery_finishes_even_on_failure() {
        for recovered in [false, true] {
            let bare = bare();
            let session = &bare.session;
            session.set_recovering(true);
            let calls = std::rc::Rc::new(std::cell::Cell::new(0));
            let counter = calls.clone();
            Owner::detached()
                .run(|| on_startup_ready(session, move |_| counter.set(counter.get() + 1)));
            assert_eq!(calls.get(), 0);
            if !recovered {
                session.fail("上次会话未能恢复");
            }
            session.set_recovering(false);
            assert_eq!(calls.get(), i32::from(recovered));
            start_to_running(session);
            session.apply(KernelEvent::StateChanged(Phase::Stopped));
            assert_eq!(calls.get(), i32::from(recovered));
        }
    }

    #[test]
    fn unconfirmed_stop_keeps_selection_and_only_records_exit_when_confirmed() {
        let bare = bare();
        let session = &bare.session;
        start_to_running(session);
        session.apply(KernelEvent::StateChanged(Phase::Stopping));
        session.apply(KernelEvent::StateChanged(Phase::StopUnconfirmed(
            "未退出".into(),
        )));
        assert!(session.holds_selection());
        assert!(!session.can_install());
        assert!(bare.flow.switch_blocker(session).is_some());
        assert_eq!(
            recorded(&bare.events)[1..],
            [(EventKind::Failure, "停止未确认 · 未退出".into())]
        );
        session.apply(KernelEvent::StateChanged(Phase::Stopped));
        assert!(!session.holds_selection());
        assert!(session.can_install());
        assert_eq!(
            recorded(&bare.events)[2..],
            [(EventKind::Info, "内核已停止".into())]
        );
    }

    #[test]
    fn unconfirmed_switch_keeps_the_launch_protected_after_rollback() {
        let bare = bare();
        let dir = switch_data_dir();
        let session = &bare.session;
        let flow = &bare.flow;
        let (data, original, target) = Owner::detached().run(|| {
            let data = DataStore::open_in(&dir);
            let node = xrz_model::Node::from(xrz_share::parse(
                "vless://b831381d-6324-4d53-ad4f-8cda48b30811@127.0.0.1:443?type=tcp&security=none#A",
            ).unwrap());
            let original = node.id.clone();
            let mut other = node.clone();
            other.id = xrz_model::Node::new_id();
            other.port += 1;
            let target = other.id.clone();
            data.add_nodes(vec![node, other]).unwrap();
            data.set_current_node(Some(target.clone())).unwrap();
            session.stage_launch(&data, &data.assemble_current().unwrap(), &dir.join("kernel"));
            data.set_current_node(Some(original.clone())).unwrap();
            observe_switch_settlement(
                &data, session, flow, &Toasts::new(), &bare.events, &crate::probes::ProbeService::new(),
            );
            (data, original, target)
        });
        session.apply(KernelEvent::StateChanged(Phase::Starting));
        flow.begin(PendingSwitch::node(
            target.clone(),
            Some(original.clone()),
            0,
        ));
        session.apply(KernelEvent::StateChanged(Phase::StopUnconfirmed(
            "未退出".into(),
        )));
        assert!(flow.pending().is_none());
        assert_eq!(data.settings().current_node, Some(original));
        assert!(flow.protects_node(session, &target));
        session.apply(KernelEvent::StateChanged(Phase::Stopped));
        assert!(!flow.protects_node(session, &target));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rollback_keeps_fixed_nodes_and_concurrent_geo_backfill() {
        for success in [false, true] {
            let bare = bare();
            let (session, flow) = (&bare.session, &bare.flow);
            let dir = switch_data_dir();
            let data = Owner::detached().run(|| {
                let data = DataStore::open_in(&dir);
                observe_switch_settlement(
                    &data,
                    session,
                    flow,
                    &Toasts::new(),
                    &bare.events,
                    &crate::probes::ProbeService::new(),
                );
                data
            });
            let node = xrz_model::Node::from(xrz_share::parse(
                "vless://b831381d-6324-4d53-ad4f-8cda48b30811@127.0.0.1:443?type=tcp&security=none#B",
            ).unwrap());
            let id = node.id.clone();
            data.add_nodes(vec![node]).unwrap();
            let mut before = data.kernel_config();
            before.routing.rules[0].action = xrz_model::RuleAction::Proxy;
            before.routing.rules[0].fixed_node_id = Some(id.clone());
            before.routing.rules[0].enabled = false;
            before.routing.validate_node_refs(&data.nodes()).unwrap();
            data.set_kernel_config(&before).unwrap();
            start_to_running(session);
            let mut next = before.clone();
            next.routing.rules.clear();
            next.http_port += 2;
            data.set_kernel_config(&next).unwrap();
            flow.begin(PendingSwitch::config(
                None,
                before.clone(),
                next.clone(),
                session.start_generation(),
            ));
            assert!(flow.protects_node(session, &id));
            assert!(!flow.protects_node(session, "unrelated"));
            assert!(!flow.changing_geo_dir());
            let geo = dir.join("geo");
            std::fs::create_dir(&geo).unwrap();
            data.set_geo_asset_dir(Some(geo.clone())).unwrap();
            if success {
                start_to_running(session);
            } else {
                session.fail("启动失败");
            }
            assert!(!flow.protects_node(session, &id));
            assert_eq!(data.rule_reference_reason(&id).is_some(), !success);
            let mut expected = if success { next } else { before };
            expected.geo_asset_dir = Some(geo);
            let store = xrz_model::Store::new(&dir);
            let saved = store.load_settings();
            assert_eq!(data.kernel_config(), expected);
            assert_eq!(
                xrz_model::KernelConfigValues::from_settings(&saved),
                expected
            );
            saved
                .routing
                .validate_node_refs(&store.load_nodes())
                .unwrap();
            start_to_running(session);
            let mut cleared = expected.clone();
            cleared.geo_asset_dir = None;
            data.set_kernel_config(&cleared).unwrap();
            flow.begin(PendingSwitch::config(
                None,
                expected.clone(),
                cleared,
                session.start_generation(),
            ));
            assert!(flow.changing_geo_dir());
            session.fail("重启失败");
            assert_eq!(data.kernel_config(), expected);
            assert!(!flow.changing_geo_dir());
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn routing_history_follows_settled_settings_not_queued_restarts() {
        for (started, can_restore) in [(true, true), (false, true), (false, false)] {
            let bare = bare();
            let session = &bare.session;
            let flow = &bare.flow;
            let dir = switch_data_dir();
            let data = Owner::detached().run(|| {
                let data = DataStore::open_in(&dir);
                let toasts = Toasts::new();
                observe_switch_settlement(
                    &data,
                    session,
                    flow,
                    &toasts,
                    &bare.events,
                    &crate::probes::ProbeService::new(),
                );
                data
            });
            let initial = data.kernel_config();
            let mut previous = initial.clone();
            previous.dns.disable_cache = !initial.dns.disable_cache;
            switch::apply_kernel_config(&data, session, flow, previous.clone()).unwrap();
            assert_eq!(flow.routing_history().unwrap().dns, initial.dns);
            start_to_running(session);
            let mut next = previous.clone();
            next.routing.sniffing = !previous.routing.sniffing;
            data.set_kernel_config(&next).unwrap();
            flow.begin(PendingSwitch::config(
                None,
                previous.clone(),
                next.clone(),
                session.start_generation(),
            ));
            assert!(flow.routing_history().is_none());
            let transaction = flow.pending_config().unwrap();
            assert!(!transaction.committed());
            if !can_restore {
                let path = dir.join("settings.json");
                std::fs::remove_file(&path).unwrap();
                std::fs::create_dir(path).unwrap();
            }
            if started {
                start_to_running(session);
            } else {
                session.fail("启动失败");
            }
            assert_eq!(transaction.committed(), started);
            let snapshot = flow.routing_history().unwrap();
            let restored = !started && can_restore;
            assert_eq!(
                &data.kernel_config(),
                if restored { &previous } else { &next }
            );
            let expected = if restored { initial } else { previous };
            assert_eq!(snapshot.dns, expected.dns);
            assert_eq!(snapshot.routing, expected.routing);
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn unconfirmed_restart_restores_saved_ports_without_waiting_for_exit() {
        let bare = bare();
        let dir = switch_data_dir();
        let data = Owner::detached().run(|| {
            let data = DataStore::open_in(&dir);
            observe_switch_settlement(
                &data,
                &bare.session,
                &bare.flow,
                &Toasts::new(),
                &bare.events,
                &crate::probes::ProbeService::new(),
            );
            data
        });
        start_to_running(&bare.session);
        let previous = data.kernel_config();
        let mut next = previous.clone();
        next.socks_port += 10;
        data.set_kernel_config(&next).unwrap();
        bare.flow.begin(PendingSwitch::config(
            None,
            previous.clone(),
            next,
            bare.session.start_generation(),
        ));
        bare.session
            .apply(KernelEvent::StateChanged(Phase::StopUnconfirmed(
                "未退出".into(),
            )));
        assert!(bare.flow.pending().is_none());
        assert_eq!(data.kernel_config(), previous);
        let saved: xrz_model::Settings =
            serde_json::from_slice(&std::fs::read(dir.join("settings.json")).unwrap()).unwrap();
        assert_eq!(saved.socks_port, previous.socks_port);
        assert!(bare.flow.configuration_busy(&bare.session));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn switch_verification_requires_the_same_launch_and_connection() {
        let bare = bare();
        let dir = switch_data_dir();
        Owner::detached().run(|| {
            let data = DataStore::open_in(&dir);
            let url = xrz_share::parse(
                "vless://b831381d-6324-4d53-ad4f-8cda48b30811@127.0.0.1:443?type=tcp&security=none#A",
            )
            .unwrap();
            let mut node = xrz_model::Node::from(&url);
            let target = node.id.clone();
            data.add_node_selecting_first(node.clone()).unwrap();
            let start = || {
                let cfg = data.assemble_current().unwrap();
                bare.session.stage_launch(&data, &cfg, &dir.join("kernel"));
                start_to_running(&bare.session);
            };
            start();
            let generation = bare.session.start_generation();
            let resolve = || {
                switch_probe_target(&bare.session, &data, &bare.flow, &target, generation)
            };
            assert_eq!(resolve().unwrap().id, target);
            bare.flow.begin(PendingSwitch::node("other".into(), None, generation));
            assert!(resolve().is_none());
            bare.flow.clear();
            node.name = "重命名".into();
            data.update_node(&target, node.clone()).unwrap();
            assert_eq!(resolve().unwrap().name, "重命名");
            node.port += 1;
            data.update_node(&target, node.clone()).unwrap();
            assert!(resolve().is_none());
            bare.session.apply(KernelEvent::StateChanged(Phase::Stopped));
            assert!(resolve().is_none());
            start();
            assert!(resolve().is_none());
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn coalesced_start_records_the_connect() {
        let bare = bare();
        Owner::detached().run(|| {
            bare.session
                .apply(KernelEvent::StateChanged(Phase::Starting));
            bare.session
                .apply(KernelEvent::StateChanged(Phase::Running));
        });
        assert_eq!(
            recorded(&bare.events),
            vec![(EventKind::Success, "内核已启动 · 节点".to_owned())],
            "同拍合并的启动只记一条连接成功"
        );
    }

    #[test]
    fn cross_tick_start_records_the_connect() {
        let bare = bare();
        start_to_running(&bare.session);
        assert_eq!(
            recorded(&bare.events),
            vec![(EventKind::Success, "内核已启动 · 节点".to_owned())],
            "跨拍的启动同样只记一条连接成功"
        );
    }

    #[test]
    fn pending_switch_leaves_the_connect_record_to_the_settlement() {
        let bare = bare();
        bare.flow.begin(PendingSwitch::node(
            "target".to_owned(),
            None,
            bare.session.start_generation(),
        ));
        start_to_running(&bare.session);
        let recorded = recorded(&bare.events);
        assert!(
            recorded.iter().all(|(kind, _)| *kind != EventKind::Success),
            "切换在途不得记连接成功：{recorded:?}"
        );
    }

    #[test]
    fn connect_records_again_after_the_switch_settles() {
        let bare = bare();
        bare.flow.begin(PendingSwitch::node(
            "target".to_owned(),
            None,
            bare.session.start_generation(),
        ));
        start_to_running(&bare.session);
        bare.flow.clear();
        bare.session
            .apply(KernelEvent::StateChanged(Phase::Stopped));
        start_to_running(&bare.session);
        assert_eq!(
            recorded(&bare.events),
            vec![
                (EventKind::Info, "内核已停止".to_owned()),
                (EventKind::Success, "内核已启动 · 节点".to_owned()),
            ],
            "结算后的普通连接恢复记录"
        );
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod connection_menu_tests {
    use super::{ConnectionMenu, connection_menu};
    use crate::session::Phase;
    use crate::updater::InstalledKernel;

    #[test]
    fn stale_menu_actions_never_change_start_stop_or_maintenance_intent() {
        use ConnectionMenu::*;
        for maintenance in [Install, InspectProblem] {
            assert!(maintenance.accepts(&Install.action()));
            assert!(!maintenance.accepts(&Start.action()));
            assert!(!maintenance.accepts(&Stop.action()));
            for changed in [Start, Stop, Starting, Stopping, Installing] {
                assert!(!changed.accepts(&maintenance.action()));
            }
        }
        assert!(!Installing.accepts(&Start.action()));
        assert!(!Stop.accepts(&Start.action()));
        assert!(!Start.accepts(&Stop.action()));
    }

    #[test]
    fn connection_menu_reflects_kernel_state() {
        let found = InstalledKernel::Found {
            path: "/tmp/xun".into(),
            version: xrz_core::update::Version::parse("0.1.0").unwrap(),
        };
        let unusable = InstalledKernel::Unusable {
            path: "/tmp/old".into(),
            reason: "环境变量 XC_KERNEL_BIN 指向的文件不存在。".to_owned(),
        };
        let cases = [
            (
                Phase::Stopped,
                InstalledKernel::Missing,
                false,
                ConnectionMenu::Install,
                "安装内核…",
                true,
            ),
            (
                Phase::Stopped,
                unusable,
                false,
                ConnectionMenu::InspectProblem,
                "查看内核问题…",
                true,
            ),
            (
                Phase::Failed(crate::session::FailureOrigin::Runtime, None),
                InstalledKernel::Missing,
                true,
                ConnectionMenu::Installing,
                "安装中",
                false,
            ),
            (
                Phase::Stopped,
                found.clone(),
                false,
                ConnectionMenu::Start,
                "启动内核",
                true,
            ),
            (
                Phase::Stopped,
                InstalledKernel::Unknown,
                false,
                ConnectionMenu::Start,
                "启动内核",
                true,
            ),
            (
                Phase::Running,
                found.clone(),
                true,
                ConnectionMenu::Stop,
                "停止内核",
                true,
            ),
            (
                Phase::Starting,
                found,
                false,
                ConnectionMenu::Starting,
                "启动中…",
                false,
            ),
            (
                Phase::Stopping,
                InstalledKernel::Unknown,
                false,
                ConnectionMenu::Stopping,
                "停止中…",
                false,
            ),
        ];
        for (phase, installed, installing, kind, label, enabled) in cases {
            assert_eq!(
                connection_menu(&phase, &installed, installing),
                kind,
                "{phase:?} {installed:?} installing={installing}"
            );
            assert_eq!(kind.label(), label);
            assert_eq!(kind.enabled(), enabled);
        }
        assert!(ConnectionMenu::Install.opens_kernel_settings());
        assert!(ConnectionMenu::InspectProblem.opens_kernel_settings());
        assert!(!ConnectionMenu::Start.opens_kernel_settings());
        assert!(!ConnectionMenu::Stop.opens_kernel_settings());
        assert!(!ConnectionMenu::Installing.opens_kernel_settings());
    }
}

#[cfg(test)]
mod nsh_config_tests {
    #[test]
    fn packages_the_desktop_entry_with_native_components() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../../../nsh.json")).expect("nsh.json");
        assert_eq!(config["entry"], "App.tsx");
        assert_eq!(config["rust"], "crates/xrz-app");
        assert!(config.get("root").is_none());
        assert!(!include_str!("../../../App.tsx").is_empty());
    }

    #[test]
    fn grants_the_main_window_beside_the_settings_dialog() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../../../nsh.json")).expect("nsh.json");
        let windows = &config["capabilities"]["windows"];
        let kinds = windows["kinds"].as_array().expect("windows.kinds");
        assert!(
            kinds.iter().any(|kind| kind.as_str() == Some("normal")),
            "nsh.json must grant the normal kind: the app declares its main window"
        );
        assert!(
            kinds.iter().any(|kind| kind.as_str() == Some("dialog")),
            "nsh.json must grant the dialog kind: the settings window is a dialog"
        );
        assert!(
            windows["max"].as_u64().is_some_and(|max| max >= 2),
            "windows.max counts the main window: it must leave room for the settings dialog"
        );
    }
}

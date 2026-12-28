use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::thread;
use std::time::SystemTime;

use nsh_base::theme;
use nsh_core::prelude::*;
use tokio::sync::oneshot;
use xrz_core::{
    ChangeKind, ConfigDiff, ConfigSchema, DiffImpact, DoctorReport, DoctorStatus, InspectionError,
    KernelCapabilities, RuntimeStatus, TempConfig, diff_config_files, probe_capabilities,
    probe_config_schema, query_status, run_doctor,
};
use xrz_model::{AssembledConfig, Node, Settings};

use crate::data::DataStore;
use crate::session::KernelSession;
use crate::updater::Updater;

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileStamp {
    path: PathBuf,
    len: u64,
    modified: Option<SystemTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Target {
    kernel: FileStamp,
    running: Option<FileStamp>,
    generation: u64,
}

#[derive(Clone)]
struct Snapshot {
    kernel: PathBuf,
    settings: Settings,
    node: Option<Node>,
    nodes: Vec<Node>,
    running_config: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Section<T> {
    Ready(T),
    CapabilitiesUnconfirmed,
    NotRun(String),
    Unavailable(InspectionError),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ValidationSummary {
    ok: bool,
    issues: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Report {
    capabilities: Result<KernelCapabilities, InspectionError>,
    schema: Section<ConfigSchema>,
    validation: Section<ValidationSummary>,
    diff: Section<ConfigDiff>,
    doctor: Section<DoctorReport>,
    status: Section<RuntimeStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum State {
    #[default]
    Idle,
    Checking(Rc<Target>),
    Draining(Rc<Target>),
    Ready(Rc<Report>),
    Stale,
    Failed {
        message: String,
    },
}

impl State {
    fn busy(&self) -> bool {
        matches!(self, Self::Checking(_) | Self::Draining(_))
    }

    fn expired(&self) -> Option<Self> {
        match self {
            Self::Checking(request) => Some(Self::Draining(request.clone())),
            Self::Ready(_) | Self::Failed { .. } => Some(Self::Stale),
            _ => None,
        }
    }

    fn completed(
        &self,
        request: &Rc<Target>,
        current: impl FnOnce() -> Option<Target>,
        result: Result<Report, String>,
    ) -> Option<Self> {
        match self {
            Self::Checking(active) if Rc::ptr_eq(active, request) => {
                Some(if current().as_ref() != Some(request.as_ref()) {
                    Self::Stale
                } else {
                    match result {
                        Ok(report) => Self::Ready(Rc::new(report)),
                        Err(message) => Self::Failed { message },
                    }
                })
            }
            Self::Draining(active) if Rc::ptr_eq(active, request) => Some(Self::Stale),
            _ => None,
        }
    }
}

fn watch_context(state: Signal<State>, track: impl Fn() + 'static) {
    effect(move || {
        track();
        cleanup(move || {
            if let Some(next) = state.with_untracked(State::expired) {
                state.set(next);
            }
        });
    });
}

pub(super) fn section(session: &KernelSession, data: DataStore) -> View {
    let updater = use_context::<Updater>().expect("Updater context 由 App 提供");
    let state = global::<State>();
    let check_session = session.clone();
    let inputs = data.clone();
    let session = session.clone();
    watch_context(state, move || {
        inputs.track_configuration();
        session.start_generation();
        let _ = session.running_launch();
        updater.installed();
        updater.phase();
    });
    super::super::shared::setting_group(
        "内核检查",
        "",
        vec![panel(state, move || start_check(&data, &check_session, state)).into_element()],
    )
}

fn panel(state: Signal<State>, on_check: impl Fn() + 'static) -> View {
    view()
        .flex_row()
        .flex_wrap()
        .items_start()
        .justify_between()
        .gap_3()
        .test_id("about-kernel-inspection-card")
        .child(
            view()
                .flex_1()
                .min_w(px(180.0))
                .self_center()
                .child(dynamic(move || status_view(state.get()))),
        )
        .child(crate::ui::default_button_dynamic(
            move || state.with(action_label),
            move || !state.with(State::busy),
            on_check,
        ))
}

fn action_label(state: &State) -> &'static str {
    match state {
        State::Idle => "检查内核",
        State::Checking(_) | State::Draining(_) => "检查中…",
        State::Ready(_) | State::Stale | State::Failed { .. } => "重新检查",
    }
}

fn status_view(state: State) -> AnyElement {
    match state {
        State::Idle => crate::ui::meta_text("只读 · 已保存配置与运行状态").into_element(),
        State::Checking(_) => text("只读检查中…")
            .text_sm()
            .test_id("about-kernel-inspection-status")
            .text_color(|| theme().foreground)
            .into_element(),
        State::Draining(_) | State::Stale => stale_view(),
        State::Failed { message } => text(format!("无法完成内核检查：{message}"))
            .text_sm()
            .test_id("about-kernel-inspection-status")
            .text_color(crate::ui::destructive_color)
            .into_element(),
        State::Ready(report) => render_report(report),
    }
}

fn stale_view() -> AnyElement {
    text("内核或配置已变化，上次检查结果已过期")
        .text_sm()
        .test_id("about-kernel-inspection-status")
        .text_color(crate::ui::warning_color)
        .into_element()
}

fn render_report(report: Rc<Report>) -> AnyElement {
    let expanded = signal(false);
    view()
        .flex_col()
        .gap_2()
        .test_id("about-kernel-inspection-status")
        .children(summary_lines(&report).into_iter().map(|line| {
            text(line)
                .text_sm()
                .text_color(|| theme().foreground)
                .into_element()
        }))
        .child(view().flex_row().child(crate::ui::detail_button(
            expanded,
            "查看检查详情",
            "收起检查详情",
        )))
        .child(dynamic(move || {
            if !expanded.get() {
                return Vec::new();
            }
            report_lines(&report)
                .into_iter()
                .map(|line| crate::ui::meta_text(line).into_element())
                .collect::<Vec<_>>()
        }))
        .into_element()
}

fn start_check(data: &DataStore, session: &KernelSession, state: Signal<State>) {
    if state.with_untracked(State::busy) {
        return;
    }
    let request = match target(data, session) {
        Ok(target) => Rc::new(target),
        Err(message) => {
            state.set(State::Failed { message });
            return;
        }
    };
    let snapshot = Snapshot {
        kernel: request.kernel.path.clone(),
        settings: data.settings(),
        node: data.current_node(),
        nodes: (*data.nodes()).clone(),
        running_config: session.running_launch().map(|launch| launch.config.clone()),
    };
    state.set(State::Checking(request.clone()));
    let (sender, receiver) = oneshot::channel();
    let spawned = thread::Builder::new()
        .name("kernel-inspection".into())
        .spawn(move || {
            let report = run_inspection(snapshot);
            let _ = sender.send(report);
        });
    let check_data = data.clone();
    let check_session = session.clone();
    let finish = move |result| {
        let next = state.with_untracked(|state| {
            state.completed(
                &request,
                || target(&check_data, &check_session).ok(),
                result,
            )
        });
        if let Some(next) = next {
            state.set(next);
        }
    };
    if let Err(error) = spawned {
        finish(Err(crate::io_copy::thread_spawn("内核检查", &error)));
        return;
    }
    Owner::detached().run(|| {
        spawn(async move {
            finish(
                receiver
                    .await
                    .map_err(|_| "检查未能完成，请稍后重试".to_owned()),
            );
        });
    });
}

fn target(data: &DataStore, session: &KernelSession) -> Result<Target, String> {
    let path = xrz_core::locate_kernel(&data.dir())
        .map_err(|error| crate::kernel_error::describe(&error))?;
    let running = session.running_launch();
    inspect_target(
        &path,
        running.as_ref().map(|launch| launch.kernel.as_path()),
        session.start_generation(),
    )
}

fn inspect_target(path: &Path, running: Option<&Path>, generation: u64) -> Result<Target, String> {
    Ok(Target {
        kernel: file_stamp(path).ok_or("无法确认内核文件状态")?,
        running: running
            .map(|path| file_stamp(path).ok_or("无法确认运行内核文件状态"))
            .transpose()?,
        generation,
    })
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let metadata = std::fs::metadata(path).ok()?;
    if !metadata.is_file() {
        return None;
    }
    Some(FileStamp {
        path: path.to_path_buf(),
        len: metadata.len(),
        modified: metadata.modified().ok(),
    })
}

fn run_inspection(snapshot: Snapshot) -> Report {
    let capabilities = probe_capabilities(&snapshot.kernel);
    let candidate =
        build_candidate(&snapshot).and_then(|assembled| make_temp_config(&assembled.json));
    let candidate_file: Option<&TempConfig> = candidate.as_ref().ok();
    let candidate_error: Option<String> = candidate.as_ref().err().cloned();
    let validation = match candidate_file {
        Some(file) => {
            let outcome = xrz_core::validate_config(&snapshot.kernel, file.path());
            if outcome.timed_out {
                Section::Unavailable(InspectionError::Timeout)
            } else if outcome.exit_code.is_none() {
                Section::Unavailable(InspectionError::Failed { code: None })
            } else {
                Section::Ready(ValidationSummary {
                    ok: outcome.ok,
                    issues: outcome.safe_issues(),
                })
            }
        }
        None => Section::NotRun(
            candidate_error
                .clone()
                .unwrap_or_else(|| "无法装配保存配置".to_owned()),
        ),
    };
    let running_file = snapshot.running_config.as_ref().map(make_temp_config);
    let schema = match &capabilities {
        Ok(caps) if caps.supports_config_schema() => match probe_config_schema(&snapshot.kernel) {
            Ok(schema) => Section::Ready(schema),
            Err(error) => Section::Unavailable(error),
        },
        Ok(_) => Section::NotRun("内核未声明支持字段查询".to_owned()),
        Err(_) => Section::CapabilitiesUnconfirmed,
    };
    let diff = match &capabilities {
        Ok(caps) if caps.supports_config_diff() => {
            match (candidate_file, &candidate_error, &running_file) {
                (_, Some(message), _) => Section::NotRun(format!("无法装配保存配置：{message}")),
                (_, _, None) => Section::NotRun("没有可供比较的运行快照".to_owned()),
                (Some(candidate), _, Some(Ok(running))) => {
                    match diff_config_files(&snapshot.kernel, running.path(), candidate.path()) {
                        Ok(diff) => Section::Ready(diff),
                        Err(error) => Section::Unavailable(error),
                    }
                }
                (_, _, Some(Err(message))) => Section::NotRun(message.clone()),
                _ => Section::NotRun("无法准备差异比较的临时配置".to_owned()),
            }
        }
        Ok(_) => Section::NotRun("内核未声明支持配置比较".to_owned()),
        Err(_) => Section::CapabilitiesUnconfirmed,
    };
    let doctor = match &capabilities {
        Ok(caps) if caps.supports_doctor() => match (candidate_file, &candidate_error) {
            (Some(file), _) => match run_doctor(&snapshot.kernel, file.path()) {
                Ok(report) => Section::Ready(report),
                Err(error) => Section::Unavailable(error),
            },
            (None, Some(message)) => Section::NotRun(format!("无法装配保存配置：{message}")),
            (None, None) => Section::NotRun("无法装配保存配置".to_owned()),
        },
        Ok(_) => Section::NotRun("内核未声明支持环境检查".to_owned()),
        Err(_) => Section::CapabilitiesUnconfirmed,
    };
    let status = match &capabilities {
        Ok(caps) if caps.supports_status() => match &running_file {
            None => Section::NotRun("没有可用的运行快照，不查询运行状态".to_owned()),
            Some(Ok(file)) => match query_status(&snapshot.kernel, file.path()) {
                Ok(status) => Section::Ready(status),
                Err(error) => Section::Unavailable(error),
            },
            Some(Err(message)) => Section::NotRun(message.clone()),
        },
        Ok(_) => Section::NotRun("内核未声明支持运行状态查询".to_owned()),
        Err(_) => Section::CapabilitiesUnconfirmed,
    };
    Report {
        capabilities,
        schema,
        validation,
        diff,
        doctor,
        status,
    }
}

fn build_candidate(snapshot: &Snapshot) -> Result<AssembledConfig, String> {
    let mut assembled =
        xrz_model::assemble_with_nodes(snapshot.node.as_ref(), &snapshot.settings, &snapshot.nodes)
            .map_err(|error| error.to_string())?;
    align_candidate_api(&mut assembled.json, snapshot.running_config.as_ref());
    Ok(assembled)
}

fn align_candidate_api(candidate: &mut serde_json::Value, running: Option<&serde_json::Value>) {
    let Some(api) = running.and_then(|config| config.get("api")) else {
        return;
    };
    let Some(object) = candidate.as_object_mut() else {
        return;
    };
    object.insert("api".to_owned(), api.clone());
}

fn make_temp_config(value: &serde_json::Value) -> Result<TempConfig, String> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|_| "配置序列化失败".to_owned())?;
    TempConfig::write(&bytes)
        .map_err(|error| format!("无法写入临时配置：{}", xrz_core::io_reason(&error)))
}

fn error_text(error: &InspectionError) -> String {
    match error {
        InspectionError::Timeout => "检查超时，未采用该结果".to_owned(),
        InspectionError::Unsupported => "当前内核不支持该只读命令或版本不兼容".to_owned(),
        InspectionError::Invalid => "配置或命令参数无效（退出码 2），未采用该结果".to_owned(),
        InspectionError::Rejected => "内核回执未确认该检查".to_owned(),
        InspectionError::Failed { code: Some(code) } => {
            format!("只读命令执行失败（退出码 {code}）")
        }
        InspectionError::Failed { code: None } => "只读命令执行失败（未确认退出）".to_owned(),
        InspectionError::InvalidOutput => "输出不符合已确认的契约，未启用该结果".to_owned(),
        InspectionError::UnknownImpact => "差异影响为未知或无效，不视为可应用".to_owned(),
        InspectionError::Inconsistent => "内核返回相互矛盾的结果，不视为可应用".to_owned(),
        InspectionError::NonLoopback => "管理地址不是回环地址，拒绝查询运行状态".to_owned(),
        InspectionError::Io(reason) => format!("无法运行内核检查（{reason}）"),
    }
}

fn yes_no(value: bool) -> &'static str {
    if value { "已声明" } else { "未声明" }
}

fn option_word(
    value: Option<bool>,
    when_true: &'static str,
    when_false: &'static str,
) -> &'static str {
    match value {
        Some(true) => when_true,
        Some(false) => when_false,
        None => "无法判断",
    }
}

fn change_kind_label(kind: ChangeKind) -> &'static str {
    match kind {
        ChangeKind::Added => "新增",
        ChangeKind::Removed => "移除",
        ChangeKind::Changed => "变更",
        ChangeKind::Other => "其他",
    }
}

fn capability_line(result: &Result<KernelCapabilities, InspectionError>) -> String {
    match result {
        Ok(caps) => format!(
            "内核能力：v{} · config schema {} · config diff {} · doctor {} · status {} · HUP 重载 {}（本应用不执行 HUP）",
            caps.version,
            yes_no(caps.supports_config_schema()),
            yes_no(caps.supports_config_diff()),
            yes_no(caps.supports_doctor()),
            yes_no(caps.supports_status()),
            yes_no(caps.routing_reload_on_hup),
        ),
        Err(error) => format!(
            "内核能力：未确认扩展能力（{}）；仍使用固定 validate 兼容路径",
            error_text(error)
        ),
    }
}

fn schema_checks(schema: &ConfigSchema) -> [(&'static str, bool); 10] {
    [
        ("inbounds", schema.declares_top("inbounds")),
        ("outbounds", schema.declares_top("outbounds")),
        ("api", schema.declares_top("api")),
        ("routing", schema.declares_top("routing")),
        ("dns", schema.declares_top("dns")),
        (
            "routing.domainStrategy",
            schema.declares_routing("domainStrategy"),
        ),
        ("routing.rules", schema.declares_routing("rules")),
        (
            "routing.geoAssetDir",
            schema.declares_routing("geoAssetDir"),
        ),
        ("dns.servers", schema.declares_dns("servers")),
        ("dns.queryStrategy", schema.declares_dns("queryStrategy")),
    ]
}

fn schema_line(section: &Section<ConfigSchema>) -> String {
    match section {
        Section::Ready(schema) => {
            let checks = schema_checks(schema);
            let declared = checks.iter().filter(|(_, present)| *present).count();
            let missing: Vec<&str> = checks
                .iter()
                .filter(|(_, present)| !*present)
                .map(|(name, _)| *name)
                .collect();
            let missing_text = if missing.is_empty() {
                String::new()
            } else {
                format!("；未声明：{}", missing.join("、"))
            };
            format!(
                "配置 Schema：声明 {} 个顶层字段 · 已知装配字段 {}/{} 已声明{}；仅确认字段存在，实际装配以 validate 为准",
                schema.top_level_count(),
                declared,
                checks.len(),
                missing_text
            )
        }
        Section::CapabilitiesUnconfirmed => "配置 Schema：未启用（未确认扩展能力）".to_owned(),
        Section::NotRun(reason) => format!("配置 Schema：未启用（{reason}）"),
        Section::Unavailable(error) => {
            format!("配置 Schema：无法确认（{}）", error_text(error))
        }
    }
}

fn validation_line(section: &Section<ValidationSummary>) -> String {
    match section {
        Section::Ready(summary) if summary.ok => {
            "配置校验：通过（保存配置装配；实际装配以 validate 为准）".to_owned()
        }
        Section::Ready(summary) => {
            let listed: Vec<String> = summary.issues.iter().take(5).cloned().collect();
            let mut detail = if listed.is_empty() {
                "内核未给出结构化问题".to_owned()
            } else {
                listed.join("；")
            };
            if summary.issues.len() > 5 {
                detail.push_str(&format!("；另有 {} 项未展开", summary.issues.len() - 5));
            }
            format!("配置校验：未通过 · {detail}")
        }
        Section::CapabilitiesUnconfirmed => "配置校验：未执行（未确认扩展能力）".to_owned(),
        Section::NotRun(reason) => format!("配置校验：未执行（{reason}）"),
        Section::Unavailable(error) => {
            format!("配置校验：未确认（{}）", error_text(error))
        }
    }
}

fn diff_lines(section: &Section<ConfigDiff>) -> Vec<String> {
    match section {
        Section::Ready(diff)
            if diff.equal && diff.impact == DiffImpact::Unchanged && diff.changes.is_empty() =>
        {
            vec![
                "运行快照与保存配置（与保存值比较）：文件内容相同（仅比较文件，不读取磁盘旧文件）"
                    .to_owned(),
            ]
        }
        Section::Ready(diff) => {
            let impact = match diff.impact {
                DiffImpact::Unchanged => "文件差异标记为无变化",
                DiffImpact::Reloadable => {
                    "文件差异标记为可重载（仅描述文件差异；本应用不执行 HUP，仍按既有重启流程）"
                }
                DiffImpact::RestartRequired => "文件差异需要重启内核（本应用不执行 HUP）",
            };
            let equality = if diff.equal {
                "文件内容一致"
            } else {
                "文件内容有差异"
            };
            let mut lines = vec![format!(
                "运行快照与保存配置（与保存值比较）：{} · {} 项变更 · {}；只显示范围和影响，不显示旧值/新值",
                equality,
                diff.changes.len(),
                impact
            )];
            if !diff.changes.is_empty() {
                let shown: Vec<String> = diff
                    .changes
                    .iter()
                    .take(8)
                    .map(|change| format!("{}（{}）", change.path, change_kind_label(change.kind)))
                    .collect();
                let mut detail = format!("变更范围：{}", shown.join("、"));
                if diff.changes.len() > 8 {
                    detail.push_str(&format!("；另有 {} 项未展开", diff.changes.len() - 8));
                }
                lines.push(detail);
            }
            lines
        }
        Section::CapabilitiesUnconfirmed => {
            vec!["运行快照与保存配置（与保存值比较）：未比较（未确认扩展能力）".to_owned()]
        }
        Section::NotRun(reason) => vec![format!(
            "运行快照与保存配置（与保存值比较）：未比较（{reason}）"
        )],
        Section::Unavailable(error) => vec![format!(
            "运行快照与保存配置（与保存值比较）：未确认（{}）",
            error_text(error)
        )],
    }
}

fn doctor_lines(section: &Section<DoctorReport>) -> Vec<String> {
    match section {
        Section::Ready(report) => {
            let state = if report.failed() {
                "存在失败项（不得视为健康）"
            } else {
                "未报告失败"
            };
            let mut lines = vec![format!(
                "环境健康（模板配置）：{} · 通过 {} · 提醒 {} · 失败 {} · 未知 {}；基于保存配置模板，不代表运行实例健康",
                state,
                report.count(DoctorStatus::Ok),
                report.count(DoctorStatus::Warning),
                report.count(DoctorStatus::Error),
                report.count(DoctorStatus::Unknown),
            )];
            for check in report.checks.iter().take(12) {
                let (status, advice) = match check.status {
                    DoctorStatus::Ok => ("通过", ""),
                    DoctorStatus::Warning => ("提醒", "；建议核对相关环境"),
                    DoctorStatus::Error => ("失败", "；建议处理后重新检查"),
                    DoctorStatus::Unknown => ("未知", "；未确认状态"),
                };
                let mut parts = vec![format!("· {status}")];
                if let Some(id) = &check.id {
                    parts.push(id.clone());
                }
                if let Some(code) = &check.code {
                    parts.push(code.clone());
                }
                if let Some(path) = &check.path {
                    parts.push(path.clone());
                }
                lines.push(format!("{}{}", parts.join(" "), advice));
            }
            if report.checks.len() > 12 {
                lines.push(format!("· 另有 {} 项检查未展开", report.checks.len() - 12));
            }
            lines
        }
        Section::CapabilitiesUnconfirmed => {
            vec!["环境健康（模板配置）：未检查（未确认扩展能力）；不代表运行实例健康".to_owned()]
        }
        Section::NotRun(reason) => vec![format!(
            "环境健康（模板配置）：未检查（{reason}）；不代表运行实例健康"
        )],
        Section::Unavailable(error) => vec![format!(
            "环境健康（模板配置）：无法确认（{}）；不要把未执行结果当作健康，不代表运行实例健康",
            error_text(error)
        )],
    }
}

fn status_lines(section: &Section<RuntimeStatus>) -> Vec<String> {
    match section {
        Section::Ready(status) => {
            let mut lines = vec![format!(
                "运行一致性（本应用实例，回环管理地址）：磁盘与运行 {} · 重载启用 {} · 需要重启 {}；无法判断的值不显示为一致",
                option_word(status.disk_matches_runtime, "一致", "不一致"),
                option_word(status.reload_enabled, "是", "否"),
                option_word(status.restart_required, "是", "否"),
            )];
            let advice = if status.restart_required == Some(true) {
                "静态建议：按既有重启流程应用更改；本应用不执行 HUP"
            } else {
                "静态建议：本应用仅做只读检查，不执行 HUP 或更改运行状态"
            };
            lines.push(advice.to_owned());
            lines
        }
        Section::CapabilitiesUnconfirmed => {
            vec!["运行一致性（本应用实例）：未查询（未确认扩展能力）".to_owned()]
        }
        Section::NotRun(reason) => vec![format!("运行一致性（本应用实例）：未查询（{reason}）")],
        Section::Unavailable(error) => vec![format!(
            "运行一致性（本应用实例）：无法确认（{}）",
            error_text(error)
        )],
    }
}

fn section_summary<T>(section: &Section<T>, describe: impl FnOnce(&T) -> String) -> String {
    match section {
        Section::Ready(value) => describe(value),
        Section::CapabilitiesUnconfirmed => "未执行（未确认扩展能力）".to_owned(),
        Section::NotRun(reason) => format!("未执行（{reason}）"),
        Section::Unavailable(error) => format!("无法确认（{}）", error_text(error)),
    }
}

fn summary_lines(report: &Report) -> Vec<String> {
    let validation = section_summary(&report.validation, |result| {
        if result.ok {
            "通过".to_owned()
        } else {
            "未通过，请先检查配置".to_owned()
        }
    });
    let validation = format!("已保存配置校验：{validation}");
    if let Err(error) = &report.capabilities
        && matches!(report.schema, Section::CapabilitiesUnconfirmed)
        && matches!(report.diff, Section::CapabilitiesUnconfirmed)
        && matches!(report.doctor, Section::CapabilitiesUnconfirmed)
        && matches!(report.status, Section::CapabilitiesUnconfirmed)
    {
        return vec![
            validation,
            format!("未确认内核扩展能力：{}", error_text(error)),
            "未执行：配置字段查询、运行快照比较、模板环境检查、本应用运行实例查询".to_owned(),
        ];
    }
    let diff = section_summary(&report.diff, |diff| {
        let comparison = if diff.equal {
            "文件一致"
        } else {
            "文件不同"
        };
        let impact = match diff.impact {
            DiffImpact::Unchanged => "",
            DiffImpact::Reloadable => "；校验通过后，可重启内核使更改生效",
            DiffImpact::RestartRequired => "；内核报告需要重启",
        };
        format!("{comparison}{impact}")
    });
    let doctor = section_summary(&report.doctor, |doctor| {
        format!(
            "通过 {} · 提醒 {} · 失败 {} · 未知 {}",
            doctor.count(DoctorStatus::Ok),
            doctor.count(DoctorStatus::Warning),
            doctor.count(DoctorStatus::Error),
            doctor.count(DoctorStatus::Unknown),
        )
    });
    let status = section_summary(&report.status, |status| {
        format!(
            "磁盘与运行配置：{}；{}；重载状态：{}",
            option_word(status.disk_matches_runtime, "一致", "不一致"),
            match status.restart_required {
                Some(true) => "需要重启内核",
                Some(false) => "实例未要求重启",
                None => "是否需要重启未知",
            },
            option_word(status.reload_enabled, "已启用", "未启用"),
        )
    });
    let capabilities = match &report.capabilities {
        Ok(_) => "已读取".to_owned(),
        Err(error) => format!("未确认（{}）", error_text(error)),
    };
    let fields = section_summary(&report.schema, |schema| {
        let missing = schema_checks(schema)
            .iter()
            .filter(|(_, present)| !present)
            .count();
        if missing == 0 {
            "均已声明".to_owned()
        } else {
            format!("{missing} 项未声明")
        }
    });
    vec![
        validation,
        format!("已保存配置与运行快照：{diff}"),
        format!("模板环境：{doctor}（不代表运行实例健康）"),
        format!("本应用运行实例：{status}"),
        format!("内核扩展能力：{capabilities}；检查的配置字段：{fields}"),
    ]
}

fn report_lines(report: &Report) -> Vec<String> {
    let mut lines = vec![
        capability_line(&report.capabilities),
        schema_line(&report.schema),
        validation_line(&report.validation),
    ];
    lines.extend(diff_lines(&report.diff));
    lines.extend(doctor_lines(&report.doctor));
    lines.extend(status_lines(&report.status));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;

    const CAPABILITIES_JSON: &str = r#"{"schema_version":1,"ok":true,"command":"capabilities","version":"0.6.0","commands":["config","validate","doctor","status"],"features":{"config_schema":true,"routing_reload_on_hup":true,"runtime_status":true},"reload":{"supported":true,"requires_opt_in":true}}"#;
    const SCHEMA_JSON: &str = r##"{"type":"object","properties":{"inbounds":{},"outbounds":{},"api":{},"routing":{"anyOf":[{"$ref":"#/$defs/RoutingConfig"},{"type":"null"}],"default":null},"dns":{"anyOf":[{"$ref":"#/$defs/DnsConfig"},{"type":"null"}],"default":null}},"$defs":{"RoutingConfig":{"properties":{"domainStrategy":{},"rules":{},"geoAssetDir":{}}},"DnsConfig":{"properties":{"servers":{},"queryStrategy":{}}}}}"##;
    const DIFF_JSON: &str = r#"{"command":"config diff","schema_version":1,"ok":true,"equal":false,"impact":"reloadable","changes":[{"path":"routing.domainStrategy","kind":"changed","old":"secret-old","new":"secret-new"}]}"#;
    const DOCTOR_JSON: &str = r#"{"schema_version":1,"ok":true,"command":"doctor","checks":[{"status":"warning","id":"geo","code":"geo_missing","path":"routing.geoAssetDir","message":"raw-secret","hint":"raw-hint-secret"}]}"#;
    const STATUS_JSON: &str = r#"{"schema_version":1,"ok":true,"command":"status","config_state":{"disk_matches_runtime":false,"reload_enabled":null,"restart_required":true}}"#;

    fn sample_report() -> Report {
        Report {
            capabilities: xrz_core::parse_capabilities(CAPABILITIES_JSON),
            schema: Section::Ready(xrz_core::parse_config_schema(SCHEMA_JSON).expect("schema")),
            validation: Section::Ready(ValidationSummary {
                ok: false,
                issues: vec!["DNS 配置无效；请检查 DNS 服务器与解析策略".to_owned()],
            }),
            diff: Section::Ready(xrz_core::parse_config_diff(DIFF_JSON, Some(1)).expect("diff")),
            doctor: Section::Ready(xrz_core::parse_doctor(DOCTOR_JSON).expect("doctor")),
            status: Section::Ready(xrz_core::parse_runtime_status(STATUS_JSON).expect("status")),
        }
    }

    #[test]
    fn candidate_api_matches_running_instance_parameters() {
        let mut candidate = serde_json::json!({
            "api": {"listen": "127.0.0.1:1111", "token": "new-token"},
            "routing": {"domainStrategy": "AsIs"}
        });
        let running = serde_json::json!({
            "api": {"listen": "127.0.0.1:2222", "token": "old-token"},
            "routing": {"domainStrategy": "IPIfNonMatch"}
        });
        align_candidate_api(&mut candidate, Some(&running));
        assert_eq!(candidate["api"], running["api"]);
        assert_eq!(candidate["routing"]["domainStrategy"], "AsIs");
        assert_eq!(running["routing"]["domainStrategy"], "IPIfNonMatch");
        let before = candidate.clone();
        align_candidate_api(&mut candidate, None);
        assert_eq!(candidate, before);
    }

    #[test]
    fn report_lines_mark_comparison_boundaries_and_hide_raw_values() {
        let lines = report_lines(&sample_report()).join("\n");
        assert!(lines.contains("内核能力：v0.6.0"), "{lines}");
        assert!(lines.contains("本应用不执行 HUP"), "{lines}");
        assert!(lines.contains("配置 Schema：声明 5 个顶层字段"), "{lines}");
        assert!(lines.contains("已知装配字段 10/10 已声明"), "{lines}");
        assert!(lines.contains("配置校验：未通过"), "{lines}");
        assert!(lines.contains("DNS 配置无效"), "{lines}");
        assert!(lines.contains("与保存值比较"), "{lines}");
        assert!(lines.contains("文件差异标记为可重载"), "{lines}");
        assert!(lines.contains("不代表运行实例健康"), "{lines}");
        assert!(lines.contains("无法判断"), "{lines}");
        assert!(lines.contains("不一致"), "{lines}");
        assert!(lines.contains("建议核对相关环境"), "{lines}");
        for secret in [
            "secret-old",
            "secret-new",
            "raw-secret",
            "raw-hint-secret",
            "dns.servers",
            "check dns server",
        ] {
            assert!(!lines.contains(secret), "{secret} leaked: {lines}");
        }
    }

    #[test]
    fn equal_restart_and_explicit_doctor_failure_are_not_reported_healthy() {
        let mut report = sample_report();
        report.diff = Section::Ready(
            xrz_core::parse_config_diff(
                r#"{"command":"config diff","schema_version":1,"ok":true,"equal":true,"impact":"restart_required","changes":[]}"#,
                Some(0),
            )
            .expect("equal + restart"),
        );
        report.doctor = Section::Ready(
            xrz_core::parse_doctor(
                r#"{"schema_version":1,"ok":false,"command":"doctor","checks":[{"status":"error","id":"dns","code":"dns_unreachable","path":"dns.servers[0]","message":"raw-secret","hint":"raw-hint"}]}"#,
            )
            .expect("明确失败"),
        );
        let lines = report_lines(&report).join("\n");
        let summary = summary_lines(&report).join("\n");
        assert!(summary.contains("文件一致；内核报告需要重启"), "{summary}");
        assert!(summary.contains("失败 1"), "{summary}");
        assert!(lines.contains("文件内容一致"), "{lines}");
        assert!(lines.contains("需要重启内核"), "{lines}");
        assert!(!lines.contains("文件内容相同"), "{lines}");
        assert!(lines.contains("存在失败项"), "{lines}");
        assert!(lines.contains("失败 1"), "{lines}");
        assert!(lines.contains("不得视为健康"), "{lines}");
        assert!(!lines.contains("raw-secret"), "{lines}");
        assert!(!lines.contains("raw-hint"), "{lines}");
    }

    #[test]
    fn only_a_shared_capability_failure_groups_skipped_checks() {
        let mut report = Report {
            capabilities: Err(InspectionError::Unsupported),
            validation: Section::Ready(ValidationSummary {
                ok: true,
                issues: vec![],
            }),
            schema: Section::CapabilitiesUnconfirmed,
            diff: Section::CapabilitiesUnconfirmed,
            doctor: Section::CapabilitiesUnconfirmed,
            status: Section::CapabilitiesUnconfirmed,
        };
        let summary = summary_lines(&report);
        assert_eq!(summary.len(), 3);
        assert_eq!(summary[0], "已保存配置校验：通过");
        assert!(summary[1].contains("不支持该只读命令或版本不兼容"));
        assert_eq!(
            summary[2],
            "未执行：配置字段查询、运行快照比较、模板环境检查、本应用运行实例查询"
        );
        let details = report_lines(&report).join("\n");
        for label in [
            "配置 Schema：未启用",
            "未比较",
            "未检查",
            "未查询",
            "validate",
        ] {
            assert!(details.contains(label), "{details}");
        }

        report.validation = sample_report().validation;
        assert!(summary_lines(&report)[0].contains("校验：未通过"));
        report.status = Section::Unavailable(InspectionError::NonLoopback);
        let summary = summary_lines(&report).join("\n");
        assert!(summary.contains("拒绝查询运行状态"), "{summary}");
        assert!(!summary.contains("未执行：配置字段查询"), "{summary}");

        report.status = Section::NotRun("内核未运行，不查询运行状态".to_owned());
        let summary = summary_lines(&report).join("\n");
        assert!(summary.contains("内核未运行"), "{summary}");
        assert!(!summary.contains("未执行：配置字段查询"), "{summary}");

        report.status = Section::CapabilitiesUnconfirmed;
        report.diff = Section::Unavailable(InspectionError::UnknownImpact);
        let summary = summary_lines(&report).join("\n");
        assert!(summary.contains("差异影响为未知或无效"), "{summary}");
    }

    #[test]
    fn unavailable_sections_distinguish_unsupported_from_healthy() {
        let report = Report {
            capabilities: Err(InspectionError::Unsupported),
            schema: Section::NotRun(
                "未确认扩展能力（当前内核不支持该只读命令或版本不兼容）".to_owned(),
            ),
            validation: Section::NotRun("无法装配保存配置".to_owned()),
            diff: Section::NotRun("内核未运行，没有运行快照可比较".to_owned()),
            doctor: Section::Unavailable(InspectionError::Unsupported),
            status: Section::Unavailable(InspectionError::NonLoopback),
        };
        let lines = report_lines(&report).join("\n");
        assert!(lines.contains("未确认扩展能力"), "{lines}");
        assert!(lines.contains("不代表运行实例健康"), "{lines}");
        assert!(lines.contains("不要把未执行结果当作健康"), "{lines}");
        assert!(lines.contains("拒绝查询运行状态"), "{lines}");
        assert!(
            lines.contains("无法判断")
                || !lines.contains("运行一致性（本应用实例，回环管理地址）：")
        );
    }

    #[test]
    fn legacy_validation_issues_do_not_expose_uuids_or_passwords() {
        let outcome = xrz_core::ValidateOutcome {
            ok: false,
            exit_code: Some(1),
            timed_out: false,
            issues: vec![
                "config error: unknown 550e8400-e29b-41d4-a716-446655440000 password hunter2"
                    .to_owned(),
            ],
            locations: vec![xrz_core::ValidateIssue {
                path: None,
                code: None,
                hint: None,
            }],
            output: String::new(),
        };
        let mut report = sample_report();
        report.validation = Section::Ready(ValidationSummary {
            ok: outcome.ok,
            issues: outcome.safe_issues(),
        });
        let lines = report_lines(&report).join("\n");
        assert!(lines.contains("config error"), "{lines}");
        assert!(!lines.contains("550e8400"), "{lines}");
        assert!(!lines.contains("446655440000"), "{lines}");
        assert!(!lines.contains("hunter2"), "{lines}");
    }

    #[test]
    fn error_text_is_static_and_never_contains_raw_output() {
        assert!(error_text(&InspectionError::Timeout).contains("超时"));
        assert!(error_text(&InspectionError::Invalid).contains("无效"));
        assert!(error_text(&InspectionError::InvalidOutput).contains("契约"));
        assert!(error_text(&InspectionError::Inconsistent).contains("矛盾"));
        assert!(error_text(&InspectionError::UnknownImpact).contains("不视为可应用"));
        assert!(error_text(&InspectionError::Failed { code: Some(2) }).contains('2'));
        assert!(!error_text(&InspectionError::Invalid).contains("不支持"));
    }

    fn target_at(generation: u64) -> Target {
        Target {
            kernel: FileStamp {
                path: "kernel".into(),
                len: 123,
                modified: None,
            },
            running: None,
            generation,
        }
    }

    #[test]
    fn missing_running_binary_is_not_an_idle_session() {
        let available = std::env::current_exe().unwrap();
        assert!(inspect_target(&available, None, 1).is_ok());
        assert!(inspect_target(&available, Some(&available.join("missing")), 1).is_err());
    }

    #[test]
    fn same_snapshot_new_generation_or_replaced_binary_rejects_receipt() {
        let request = Rc::new(target_at(1));
        let checking = State::Checking(request.clone());
        let mut replaced = target_at(1);
        replaced.kernel.len += 1;
        for current in [Some(target_at(2)), Some(replaced), None] {
            assert_eq!(
                checking.completed(&request, || current, Ok(sample_report())),
                Some(State::Stale)
            );
        }
    }

    #[test]
    fn expired_check_drains_once_and_cannot_complete_a_same_target_retry() {
        let old = Rc::new(target_at(1));
        let draining = State::Checking(old.clone()).expired().unwrap();
        assert!(draining.busy());
        assert_eq!(draining.expired(), None);
        for result in [Ok(sample_report()), Err("旧错误".into())] {
            assert_eq!(
                draining.completed(&old, || panic!("不应读取已卸载的上下文"), result),
                Some(State::Stale)
            );
        }
        assert!(!State::Stale.busy());
        let new = Rc::new(target_at(1));
        let checking = State::Checking(new.clone());
        let current = || Some(target_at(1));
        assert_eq!(checking.completed(&old, current, Ok(sample_report())), None);
        assert_eq!(
            checking.completed(&new, current, Err("新错误".into())),
            Some(State::Failed {
                message: "新错误".into()
            })
        );
        let ready = checking
            .completed(&new, current, Ok(sample_report()))
            .unwrap();
        assert!(matches!(ready, State::Ready(_)));
        assert_eq!(ready.completed(&old, current, Err("旧错误".into())), None);
        assert_eq!(ready.expired(), Some(State::Stale));
    }

    #[component]
    fn ReadyFixture() -> impl IntoElement {
        let state = signal(State::Idle);
        let checks = signal(0);
        let check = move || {
            checks.update(|count| *count += 1);
            state.set(State::Ready(Rc::new(sample_report())));
        };
        view()
            .child(text(move || format!("检查次数：{}", checks.get())))
            .child(panel(state, check))
    }

    #[component]
    fn PartialFixture() -> impl IntoElement {
        let mut report = sample_report();
        report
            .capabilities
            .as_mut()
            .expect("capabilities")
            .config_schema = false;
        report.schema = Section::NotRun("内核未声明支持字段查询".to_owned());
        report.validation = Section::Unavailable(InspectionError::Timeout);
        report.diff = Section::Unavailable(InspectionError::UnknownImpact);
        report.doctor = Section::Ready(xrz_core::parse_doctor(
            r#"{"schema_version":1,"ok":false,"command":"doctor","checks":[{"status":"error"},{"status":"other"}]}"#
        ).expect("doctor"));
        report.status = Section::Ready(RuntimeStatus {
            disk_matches_runtime: Some(false),
            restart_required: None,
            reload_enabled: None,
        });
        let state = signal(State::Ready(Rc::new(report)));
        view().child(panel(state, || {}))
    }

    #[component]
    fn StaleFixture() -> impl IntoElement {
        let state = global::<State>();
        state.set(State::Ready(Rc::new(sample_report())));
        let current = signal(false);
        watch_context(state, move || {
            current.get();
        });
        view()
            .child(crate::ui::default_button(
                "更改配置",
                || true,
                move || {
                    current.update(|changed| *changed = !*changed);
                },
            ))
            .child(text(move || {
                if current.get() {
                    "配置乙"
                } else {
                    "配置甲"
                }
            }))
            .child(panel(state, || {}))
    }

    #[component]
    fn CheckingFixture() -> impl IntoElement {
        let state = signal(State::Checking(Rc::new(target_at(1))));
        view().child(panel(state, || {}))
    }

    #[component]
    fn LifetimeFixture() -> impl IntoElement {
        let state = global::<State>();
        let mounted = signal(true);
        let current = signal(false);
        let request = Rc::new(target_at(1));
        state.set(State::Checking(request.clone()));
        let retry = request.clone();
        view()
            .child(crate::ui::default_button(
                "切换分区",
                || true,
                move || {
                    mounted.update(|visible| *visible = !*visible);
                },
            ))
            .child(crate::ui::default_button(
                "切换再恢复",
                || true,
                move || {
                    batch(|| {
                        current.set(true);
                        current.set(false);
                    });
                },
            ))
            .child(crate::ui::default_button(
                "收到回执",
                || true,
                move || {
                    let next = state.with_untracked(|s| {
                        s.completed(&request, || Some(target_at(1)), Ok(sample_report()))
                    });
                    state.set(next.unwrap());
                },
            ))
            .child(dynamic(move || {
                mounted.get().then(|| {
                    watch_context(state, move || {
                        current.get();
                    });
                    let retry = retry.clone();
                    panel(state, move || state.set(State::Checking(retry.clone())))
                })
            }))
    }

    #[test]
    fn checking_expires_across_batched_restore_or_panel_unmount() -> Result<(), String> {
        for action in ["切换再恢复", "切换分区"] {
            let mut app = Headless::start(EngineConfig::new(Root::of::<LifetimeFixture>()))
                .map_err(|error| error.to_string())?;
            app.wait_for_within("只读检查中…", Duration::from_secs(10))?;
            app.press(&format!("role:button[{action}]"))?;
            if action == "切换分区" {
                assert!(!app.screen().matches("role:button[检查中…]")?);
                app.press("role:button[切换分区]")?;
            }
            app.wait_for_within("text:/上次检查结果已过期/", Duration::from_secs(10))?;
            assert!(!app.screen().enabled("role:button[检查中…]")?);
            app.press("role:button[收到回执]")?;
            app.wait_for_within("role:button[重新检查]", Duration::from_secs(10))?;
            assert!(app.screen().matches("text:/上次检查结果已过期/")?);
            assert!(!app.screen().matches("role:button[查看检查详情]")?);
        }
        Ok(())
    }

    #[test]
    fn completed_check_expires_on_panel_unmount() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<LifetimeFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("只读检查中…", Duration::from_secs(10))?;
        app.press("role:button[收到回执]")?;
        app.wait_for_within("role:button[查看检查详情]", Duration::from_secs(10))?;
        app.press("role:button[重新检查]")?;
        app.wait_for_within("role:button[检查中…]", Duration::from_secs(10))?;
        app.press("role:button[收到回执]")?;
        app.wait_for_within("role:button[查看检查详情]", Duration::from_secs(10))?;
        app.press("role:button[切换分区]")?;
        app.press("role:button[切换分区]")?;
        app.wait_for_within("text:/上次检查结果已过期/", Duration::from_secs(10))?;
        assert!(!app.screen().matches("role:button[查看检查详情]")?);
        Ok(())
    }

    #[test]
    fn panel_runs_on_demand_and_renders_the_result() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<ReadyFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("role:button[检查内核]", Duration::from_secs(10))?;
        assert!(!app.screen().matches("role:button[查看检查详情]")?);
        app.press("role:button[检查内核]")?;
        app.wait_for_within("role:button[查看检查详情]", Duration::from_secs(10))?;
        assert_eq!(
            app.screen()
                .accessibility_state("role:button[查看检查详情]")?
                .expanded,
            Some(false)
        );
        for selector in [
            "text:/已保存配置校验：未通过/",
            "text:/文件不同；校验通过后，可重启内核使更改生效/",
            "text:/提醒 1/",
            "text:/不代表运行实例健康/",
            "text:/不一致；需要重启内核/",
            "text:/重载状态：无法判断/",
        ] {
            assert!(app.screen().matches(selector)?, "{selector}");
        }
        assert!(!app.screen().matches("text:/Schema|validate|HUP/")?);
        app.press("role:button[查看检查详情]")?;
        app.wait_for_within("role:button[收起检查详情]", Duration::from_secs(10))?;
        assert_eq!(
            app.screen()
                .accessibility_state("role:button[收起检查详情]")?
                .expanded,
            Some(true)
        );
        app.wait_for_within("text:/内核能力：v0.6.0/", Duration::from_secs(10))?;
        app.wait_for_within("text:/不执行 HUP/", Duration::from_secs(10))?;
        assert!(app.screen().matches("text:/配置 Schema/")?);
        assert!(app.screen().matches("text:/validate/")?);
        assert!(
            !app.screen()
                .matches("text:/secret-old|secret-new|raw-secret|raw-hint-secret/")?
        );
        app.press("role:button[收起检查详情]")?;
        app.wait_for_within("role:button[查看检查详情]", Duration::from_secs(10))?;
        assert!(!app.screen().matches("text:/Schema|validate|HUP/")?);
        assert!(app.screen().matches("text:/已保存配置校验：未通过/")?);
        assert!(app.screen().matches("检查次数：1")?);
        app.wait_for_within("role:button[重新检查]", Duration::from_secs(10))?;
        Ok(())
    }

    #[test]
    fn collapsed_report_keeps_failures_and_unknowns_visible() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<PartialFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("role:button[查看检查详情]", Duration::from_secs(10))?;
        for selector in [
            "text:/检查超时/",
            "text:/未执行（内核未声明支持字段查询）/",
            "text:/差异影响为未知或无效/",
            "text:/失败 1 · 未知 1/",
            "text:/不一致；是否需要重启未知/",
        ] {
            assert!(app.screen().matches(selector)?, "{selector}");
        }
        assert!(
            !app.screen()
                .matches("text:/需要重启内核|请重启内核|无需重启/")?
        );
        Ok(())
    }

    #[test]
    fn checking_state_disables_duplicate_checks() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<CheckingFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("只读检查中…", Duration::from_secs(10))?;
        app.wait_for_within("role:button[检查中…]", Duration::from_secs(10))?;
        assert!(!app.screen().enabled("role:button[检查中…]")?);
        assert!(!app.screen().matches("role:button[重新检查]")?);
        Ok(())
    }

    #[test]
    fn stale_receipt_is_hidden_when_context_changes() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<StaleFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("role:button[查看检查详情]", Duration::from_secs(10))?;
        app.press("role:button[查看检查详情]")?;
        app.wait_for_within("text:/内核能力：v0.6.0/", Duration::from_secs(10))?;
        app.press("role:button[更改配置]")?;
        app.wait_for_within(
            "text:/内核或配置已变化，上次检查结果已过期/",
            Duration::from_secs(10),
        )?;
        assert!(!app.screen().matches("text:/内核能力：v0.6.0/")?);
        assert!(!app.screen().matches("role:button[查看检查详情]")?);
        assert!(!app.screen().matches("role:button[收起检查详情]")?);
        assert!(app.screen().enabled("role:button[重新检查]")?);
        assert!(!app.screen().matches("text:/已保存配置校验/")?);
        app.press("role:button[更改配置]")?;
        app.wait_for_within("text:配置甲", Duration::from_secs(10))?;
        assert!(app.screen().matches("text:/上次检查结果已过期/")?);
        assert!(!app.screen().matches("text:/已保存配置校验/")?);
        Ok(())
    }
}

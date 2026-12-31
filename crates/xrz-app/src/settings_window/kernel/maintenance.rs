use nsh_base::theme;
use nsh_core::prelude::*;

use crate::data::DataStore;
use crate::session::{KernelSession, Phase};
use crate::ui::{Toasts, meta_text, mono_family};
use crate::updater::{BackupKernel, InstalledKernel, Retry, UpdatePhase, Updater, status_text};

pub(super) fn update_card(
    session: &KernelSession,
    data: DataStore,
    toasts: Toasts,
) -> impl IntoElement {
    let updater = use_context::<Updater>().expect("Updater context 由 App 提供");
    let status_text_updater = updater.clone();
    let status_session = session.clone();
    let version = updater.clone();
    let bar_updater = updater.clone();
    let install_hint = session.clone();
    let destination = updater.clone();
    let backup_hint_updater = updater.clone();
    let backup_session = session.clone();
    let rollback_visible = updater.clone();
    let recheck_visible = updater.clone();
    let actions = Actions {
        updater,
        session: session.clone(),
        data,
        toasts,
    };
    view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .test_id("about-update-card")
        .child(
            view()
                .flex_1()
                .min_w(px(180.0))
                .gap_1()
                .child(
                    text(move || crate::updater::describe_installed(&version.installed()))
                        .text_sm()
                        .font_family(mono_family)
                        .test_id("settings-kernel-version")
                        .text_color(|| theme().foreground),
                )
                .child(dynamic(move || {
                    update_status_line(&status_text_updater, &status_session)
                }))
                .child(download_progress_bar(&bar_updater))
                .child(dynamic(move || {
                    if let Some(reason) = backup_hint_updater.write_blocker() {
                        return meta_text(reason).into_element();
                    }
                    match backup_hint(
                        &backup_hint_updater.backup(),
                        can_rollback(&backup_hint_updater, &backup_session),
                    ) {
                        Some(text) => meta_text(text).into_element(),
                        None => view().into_element(),
                    }
                }))
                .child(when(
                    move || {
                        destination.write_blocker().is_none()
                            && kernel_blocks_file_install(&install_hint.phase())
                    },
                    || meta_text("停止内核后可从文件安装"),
                )),
        )
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap_2()
                .child(when(
                    move || recheck_visible.retry() == Some(Retry::Online),
                    {
                        let actions = actions.clone();
                        move || actions.button(Slot::Recheck)
                    },
                ))
                .child(when(
                    move || {
                        rollback_visible.backup().is_some()
                            || rollback_visible.retry() == Some(Retry::Rollback)
                    },
                    {
                        let actions = actions.clone();
                        move || actions.button(Slot::Rollback)
                    },
                ))
                .child(actions.button(Slot::File))
                .child(actions.button(Slot::Primary)),
        )
}

#[derive(Clone, Copy)]
enum Slot {
    Primary,
    Recheck,
    File,
    Rollback,
}

fn action(slot: Slot, phase: &UpdatePhase, retry: Option<Retry>) -> Retry {
    match slot {
        Slot::File if retry != Some(Retry::File) => Retry::File,
        Slot::Rollback if retry != Some(Retry::Rollback) => Retry::Rollback,
        Slot::Primary => retry.unwrap_or(match phase {
            UpdatePhase::Available { .. } | UpdatePhase::Downloading { .. } => Retry::Online,
            _ => Retry::Check,
        }),
        _ => Retry::Check,
    }
}

#[derive(Clone)]
struct Actions {
    updater: Updater,
    session: KernelSession,
    data: DataStore,
    toasts: Toasts,
}

impl Actions {
    fn button(&self, slot: Slot) -> AnyElement {
        let updater = self.updater.clone();
        let label = move || {
            let phase = updater.phase();
            let retry = updater.retry();
            match action(slot, &phase, retry) {
                Retry::Online if updater.cancelling() => "正在取消",
                Retry::File if retry == Some(Retry::File) => "重新选择内核文件…",
                Retry::File => "从文件安装…",
                Retry::Rollback if retry == Some(Retry::Rollback) => "重试回退",
                Retry::Rollback => "回退到旧内核",
                Retry::Check if matches!(slot, Slot::Recheck) => "重新检查更新",
                Retry::Check if !matches!(slot, Slot::Primary) => "检查更新",
                _ => update_action_label(&updater.installed(), &phase, retry),
            }
        };
        let this = self.clone();
        let enabled = move || {
            let updater = &this.updater;
            let phase = updater.phase();
            if updater.cancelling()
                || !matches!(phase, UpdatePhase::Downloading { .. })
                    && (this.session.is_exiting() || !updater.can_check())
            {
                return false;
            }
            match action(slot, &phase, updater.retry()) {
                Retry::File => {
                    install_allowed(&this.session.phase(), updater.busy())
                        && this.session.can_install()
                }
                Retry::Rollback => can_rollback(updater, &this.session),
                Retry::Online if !matches!(phase, UpdatePhase::Downloading { .. }) => {
                    updater.has_installable() && this.session.can_install()
                }
                _ => update_action_enabled(&updater.installed(), &phase, updater.busy()),
            }
        };
        let this = self.clone();
        let press = move || {
            let phase = this.updater.phase();
            match action(slot, &phase, this.updater.retry()) {
                Retry::File => {
                    pick_and_install(&this.updater, &this.data, &this.toasts, &this.session)
                }
                Retry::Check => this.updater.check(&this.data),
                Retry::Online if matches!(phase, UpdatePhase::Downloading { .. }) => {
                    this.updater.cancel_download()
                }
                Retry::Online => this.replace("更新内核", |this, confirmed| {
                    this.updater.update_with_consent(&this.data, confirmed);
                }),
                Retry::Rollback => this.replace("回退内核", |this, confirmed| {
                    this.updater
                        .rollback_with_consent(&this.data, &this.session, confirmed);
                }),
            }
        };
        match slot {
            Slot::Primary => {
                crate::ui::primary_button_dynamic(label, enabled, press).into_element()
            }
            _ => crate::ui::default_button_dynamic(label, enabled, press).into_element(),
        }
    }

    fn replace(&self, label: &'static str, apply: impl FnOnce(&Self, Option<u64>) + 'static) {
        if !self.session.can_install() || self.updater.busy() {
            return;
        }
        if self.session.phase() != Phase::Running {
            apply(self, None);
            return;
        }
        let this = self.clone();
        let generation = self.session.start_generation();
        let phase = self.updater.phase();
        let backup = self.updater.backup();
        spawn(async move {
            let answer = nsh_base::alert_dialog()
                .title(format!("停止并{label}？"))
                .description(
                    "替换前将停止正在运行的内核，当前代理连接会中断。完成后将尝试恢复运行。",
                )
                .cancel("cancel", "取消")
                .close_on_escape(true)
                .destructive("continue", label)
                .show()
                .await;
            match answer {
                Ok(result) if result.action.as_deref() == Some("continue") => {}
                Ok(_) => return,
                Err(_) => {
                    this.toasts.info("无法确认中断，未执行操作");
                    return;
                }
            }
            if !this.session.can_install()
                || this.session.phase() != Phase::Running
                || this.session.start_generation() != generation
                || this.updater.phase() != phase
                || this.updater.backup() != backup
            {
                this.toasts.info("内核状态已变化，请重新操作");
                return;
            }
            apply(&this, Some(generation));
        });
    }
}

fn update_status_line(updater: &Updater, session: &KernelSession) -> AnyElement {
    let phase = updater.phase();
    if matches!(phase, UpdatePhase::Idle) {
        return view().hidden().into_element();
    }
    text(match (&phase, updater.retry()) {
        (UpdatePhase::Failed { reason }, Some(Retry::File)) => format!("从文件安装失败：{reason}"),
        (UpdatePhase::Failed { reason }, Some(Retry::Rollback)) => format!("回退失败：{reason}"),
        (UpdatePhase::Failed { reason }, Some(Retry::Check)) => format!("检查失败：{reason}"),
        _ => status_text(&updater.installed(), &phase, session.install_stage()),
    })
    .text_sm()
    .test_id("about-update-status")
    .text_color(move || match &phase {
        UpdatePhase::Failed { .. } => crate::ui::destructive_color(),
        UpdatePhase::NeedsAttention { .. } => crate::ui::warning_color(),
        UpdatePhase::UpToDate { .. } | UpdatePhase::RolledBack { .. } => crate::ui::success_color(),
        _ => theme().foreground,
    })
    .into_element()
}

fn can_rollback(updater: &Updater, session: &KernelSession) -> bool {
    !session.is_exiting()
        && updater.can_check()
        && session.can_install()
        && rollback_action_enabled(&updater.backup(), &updater.phase(), &session.phase())
}

fn backup_hint(backup: &Option<BackupKernel>, available: bool) -> Option<String> {
    let action = if available {
        "可手动回退"
    } else {
        "暂不能回退"
    };
    backup
        .as_ref()
        .map(|backup| format!("已保留旧内核 {}，{action}", backup.version))
}

fn rollback_action_enabled(
    backup: &Option<BackupKernel>,
    phase: &UpdatePhase,
    session_phase: &Phase,
) -> bool {
    backup.is_some()
        && !matches!(
            phase,
            UpdatePhase::Checking | UpdatePhase::Downloading { .. } | UpdatePhase::Installing
        )
        && matches!(
            session_phase,
            Phase::Stopped | Phase::Running | Phase::Failed(..)
        )
}

fn install_allowed(phase: &Phase, busy: bool) -> bool {
    !busy && matches!(phase, Phase::Stopped | Phase::Failed(..))
}

fn kernel_blocks_file_install(phase: &Phase) -> bool {
    phase.may_have_process()
}

fn update_action_enabled(installed: &InstalledKernel, phase: &UpdatePhase, busy: bool) -> bool {
    if matches!(phase, UpdatePhase::Downloading { .. }) {
        return true;
    }
    !busy
        && matches!(
            installed,
            InstalledKernel::Found { .. }
                | InstalledKernel::Unusable { .. }
                | InstalledKernel::Missing
        )
}

fn update_action_label(
    installed: &InstalledKernel,
    phase: &UpdatePhase,
    retry: Option<Retry>,
) -> &'static str {
    if matches!(installed, InstalledKernel::Missing) {
        match phase {
            UpdatePhase::Idle => return "检查可安装版本",
            UpdatePhase::Available { .. } => return "安装内核",
            _ => {}
        }
    }
    match phase {
        UpdatePhase::Checking => "检查中…",
        UpdatePhase::Available { .. } => "更新内核",
        UpdatePhase::Downloading { .. } => "取消下载",
        UpdatePhase::Installing => "安装中…",
        UpdatePhase::Failed { .. } => match retry {
            Some(Retry::Online) if matches!(installed, InstalledKernel::Missing) => "重试在线安装",
            Some(Retry::Online) => "重试在线更新",
            _ => "重新检查更新",
        },
        _ => "检查更新",
    }
}

fn file_install_blocker(
    phase: &Phase,
    updater_busy: bool,
    session_ready: bool,
) -> Option<&'static str> {
    if !matches!(phase, Phase::Stopped | Phase::Failed(..)) {
        return Some("内核正在运行或切换中，不能从文件安装；先停止内核再试");
    }
    if updater_busy {
        return Some("内核更新正在进行，请稍后再试");
    }
    if !session_ready {
        return Some("内核状态正在变化或应用正在退出，请稍后再试");
    }
    None
}

fn file_install_ready(session: &KernelSession, updater: &Updater) -> Option<&'static str> {
    file_install_blocker(
        &session.phase(),
        updater.busy(),
        session.can_install() && !session.is_exiting(),
    )
}

fn pick_and_install(updater: &Updater, data: &DataStore, toasts: &Toasts, session: &KernelSession) {
    if let Some(reason) = file_install_ready(session, updater) {
        toasts.info(reason);
        return;
    }
    let updater = updater.clone();
    let data = data.clone();
    let toasts = toasts.clone();
    let session = session.clone();
    spawn(async move {
        use nsh_base::alert_dialog;

        if let Some(reason) = file_install_ready(&session, &updater) {
            toasts.info(reason);
            return;
        }
        let picked = file_dialog()
            .title("选择内核文件")
            .button_label("选择")
            .open_file()
            .await;
        let path = match picked {
            Ok(Some(path)) => path,
            Ok(None) => return,
            Err(error) => {
                updater.file_install_failed("无法打开文件对话框，请重新选择文件".into());
                toasts.failure("无法打开文件对话框", error);
                return;
            }
        };
        if let Some(reason) = file_install_ready(&session, &updater) {
            toasts.info(reason);
            return;
        }
        let snapshot = match updater.file_install_snapshot(&data, &path) {
            Ok(snapshot) => snapshot,
            Err(reason) => {
                updater.file_install_failed(reason.clone());
                toasts.failure("无法从文件安装内核", reason);
                return;
            }
        };
        let (title, description) = file_confirmation(&snapshot, &path);
        let dialog = alert_dialog()
            .title(title)
            .description(description)
            .close_on_escape(true)
            .cancel("cancel", "取消");
        let dialog = if matches!(snapshot.installed, InstalledKernel::Missing) {
            dialog.action("install", "信任并安装")
        } else {
            dialog.destructive("install", "信任并替换")
        };
        match dialog.show().await {
            Ok(result) if result.action.as_deref() == Some("install") => {}
            Ok(_) => return,
            Err(_) => {
                updater.file_install_failed("无法打开安装确认框，未运行所选文件".into());
                return;
            }
        }
        if let Some(reason) = file_install_ready(&session, &updater) {
            toasts.info(reason);
            return;
        }
        let current = match updater.file_install_snapshot(&data, &path) {
            Ok(snapshot) => snapshot,
            Err(reason) => {
                updater.file_install_failed(reason.clone());
                toasts.failure("内核状态已变化，未安装", reason);
                return;
            }
        };
        if current != snapshot {
            updater.file_install_failed("内核或所选文件已变化，请重新选择文件".into());
            toasts.info("内核状态已变化，请重新选择文件后再安装");
            return;
        }
        updater.install_from_file(&data, path, current);
    });
}

fn file_confirmation(
    snapshot: &crate::updater::FileInstallSnapshot,
    path: &std::path::Path,
) -> (String, String) {
    let file_name = path.display();
    let title = match &snapshot.installed {
        InstalledKernel::Found { version, .. } => {
            format!("替换已安装的内核 {version}？")
        }
        InstalledKernel::Unusable { .. } => "替换不可用的内核？".to_owned(),
        InstalledKernel::Missing | InstalledKernel::Unknown => {
            return (
                "信任并安装此内核？".into(),
                format!("将运行“{file_name}”检查版本，通过后安装。请只运行来源可信的文件。"),
            );
        }
    };
    let mut description = format!(
        "将运行“{file_name}”检查版本，通过后覆盖当前内核。请只选择可信文件。此次安装不会新建备份或自动回滚，已有备份会保留。"
    );
    if let InstalledKernel::Unusable { reason, .. } = &snapshot.installed {
        description.push_str(&format!("当前内核不可用：{reason}。"));
    }
    (title, description)
}

fn download_progress_bar(updater: &Updater) -> impl IntoElement {
    let cond = updater.clone();
    let content = updater.clone();
    view()
        .test_id("about-update-progress")
        .h(px(6.0))
        .flex_row()
        .items_center()
        .child(when(
            move || download_ratio(&cond).is_some(),
            move || {
                let updater = content.clone();
                crate::ui::download_progress(move || {
                    download_ratio(&updater).unwrap_or(0.0) * 100.0
                })
            },
        ))
}

fn download_ratio(updater: &Updater) -> Option<f32> {
    download_phase_ratio(&updater.phase())
}

fn download_phase_ratio(phase: &UpdatePhase) -> Option<f32> {
    let UpdatePhase::Downloading { received, total } = phase else {
        return None;
    };
    let total = total.filter(|total| *total > 0)?;
    Some(((*received as f64 / total as f64).clamp(0.0, 1.0)) as f32)
}

#[cfg(test)]
mod update_card_tests {
    use super::{
        backup_hint, download_phase_ratio, rollback_action_enabled, update_action_enabled,
        update_action_label,
    };
    use crate::session::Phase;
    use crate::updater::{BackupKernel, InstalledKernel, UpdatePhase};
    use nsh_core::prelude::*;

    #[component]
    fn RunningRollback() -> impl IntoElement {
        use crate::session::{KernelEvent, KernelSession};
        let session = KernelSession::start();
        session.apply(KernelEvent::StateChanged(Phase::Starting));
        session.apply(KernelEvent::StateChanged(Phase::Running));
        let generation = session.start_generation();
        let actions = super::Actions {
            updater: super::Updater::new(session.exit_gate()),
            session: session.clone(),
            data: super::DataStore::open_in(
                &std::env::temp_dir().join(format!("xrz-rollback-prompt-{}", std::process::id())),
            ),
            toasts: super::Toasts::new(),
        };
        let submitted = signal(false);
        view()
            .child(crate::ui::default_button(
                "回退到旧内核",
                || true,
                move || {
                    actions.replace("回退内核", move |_, consent| {
                        assert_eq!(consent, Some(generation));
                        submitted.set(true);
                    });
                },
            ))
            .child(text(move || {
                if submitted.get() {
                    "已提交回退"
                } else if session.phase() == Phase::Running
                    && session.start_generation() == generation
                    && session.install_stage().is_none()
                {
                    "原实例运行中"
                } else {
                    "实例已变化"
                }
            }))
    }

    #[test]
    fn cancelling_running_rollback_preserves_the_instance() -> Result<(), String> {
        use nsh_engine::{EngineConfig, Root};
        use nsh_testing::{DialogAnswer, Headless};
        let mut app = Headless::start(EngineConfig::new(Root::of::<RunningRollback>()))
            .map_err(|e| e.to_string())?;
        app.answer_dialogs_myself();
        app.wait_for("原实例运行中")?;
        for (answer, expected) in [("取消", "原实例运行中"), ("回退内核", "已提交回退")]
        {
            app.press("role:button[回退到旧内核]")?;
            let dialog = app.pending_dialog().expect("必须确认中断");
            assert!(dialog.message.as_deref().unwrap().contains("中断"));
            app.answer_dialog(DialogAnswer::Press(answer.into()))?;
            app.wait_for(expected)?;
        }
        Ok(())
    }

    fn found() -> InstalledKernel {
        InstalledKernel::Found {
            path: "/usr/local/bin/xun".into(),
            version: version("0.1.1"),
        }
    }

    fn version(text: &str) -> xrz_core::update::Version {
        xrz_core::update::Version::parse(text).expect("合法语义版本")
    }

    #[test]
    fn download_progress_requires_a_known_nonzero_total_and_clamps() {
        assert_eq!(download_phase_ratio(&UpdatePhase::Idle), None);
        assert_eq!(
            download_phase_ratio(&UpdatePhase::Downloading {
                received: 5,
                total: None,
            }),
            None
        );
        assert_eq!(
            download_phase_ratio(&UpdatePhase::Downloading {
                received: 5,
                total: Some(0),
            }),
            None
        );
        assert_eq!(
            download_phase_ratio(&UpdatePhase::Downloading {
                received: 25,
                total: Some(100),
            }),
            Some(0.25)
        );
        assert_eq!(
            download_phase_ratio(&UpdatePhase::Downloading {
                received: 150,
                total: Some(100),
            }),
            Some(1.0)
        );
    }

    fn phases() -> Vec<(&'static str, UpdatePhase)> {
        vec![
            ("Idle", UpdatePhase::Idle),
            ("Checking", UpdatePhase::Checking),
            (
                "Available",
                UpdatePhase::Available {
                    current: Some(version("0.1.1")),
                    latest: version("0.2.0"),
                },
            ),
            (
                "UpToDate",
                UpdatePhase::UpToDate {
                    latest: version("0.2.0"),
                },
            ),
            (
                "Downloading",
                UpdatePhase::Downloading {
                    received: 128,
                    total: Some(1024),
                },
            ),
            ("Installing", UpdatePhase::Installing),
            (
                "Updated",
                UpdatePhase::Updated {
                    version: version("0.2.0"),
                },
            ),
            (
                "RolledBack",
                UpdatePhase::RolledBack {
                    version: version("0.1.1"),
                },
            ),
            (
                "Failed",
                UpdatePhase::Failed {
                    reason: "网络不可达".to_owned(),
                },
            ),
        ]
    }

    #[test]
    fn action_label_matrix_matches_phase() {
        let expected = [
            ("Idle", "检查更新"),
            ("Checking", "检查中…"),
            ("Available", "更新内核"),
            ("UpToDate", "检查更新"),
            ("Downloading", "取消下载"),
            ("Installing", "安装中…"),
            ("Updated", "检查更新"),
            ("RolledBack", "检查更新"),
            ("Failed", "重新检查更新"),
        ];
        for (name, phase) in phases() {
            assert_eq!(
                (name, update_action_label(&found(), &phase, None)),
                (name, expected.iter().find(|(n, _)| *n == name).unwrap().1),
                "相位 {name} 的主按钮文案不符"
            );
        }
    }

    #[test]
    fn missing_kernel_distinguishes_check_and_install() {
        for (name, phase) in phases() {
            let expected = match name {
                "Idle" => "检查可安装版本",
                "Available" => "安装内核",
                _ => update_action_label(&found(), &phase, None),
            };
            assert_eq!(
                update_action_label(&InstalledKernel::Missing, &phase, None),
                expected,
                "未装内核时相位 {name} 的主按钮文案不符"
            );
        }
    }

    #[test]
    fn primary_retries_only_the_original_action() {
        use super::{Retry, Slot, action};
        let phase = UpdatePhase::Failed {
            reason: "失败".into(),
        };
        for retry in [Retry::File, Retry::Rollback, Retry::Online, Retry::Check] {
            assert_eq!(action(Slot::Primary, &phase, Some(retry)), retry);
        }
        assert_eq!(action(Slot::Primary, &phase, None), Retry::Check);
        assert_eq!(update_action_label(&found(), &phase, None), "重新检查更新");
        assert_eq!(action(Slot::File, &phase, Some(Retry::File)), Retry::Check);
        assert_eq!(
            action(Slot::Recheck, &phase, Some(Retry::Online)),
            Retry::Check
        );
        assert_eq!(
            action(Slot::Rollback, &phase, Some(Retry::Rollback)),
            Retry::Check
        );
        assert_eq!(
            update_action_label(&found(), &phase, Some(Retry::Online)),
            "重试在线更新"
        );
        assert_eq!(
            update_action_label(&InstalledKernel::Missing, &phase, Some(Retry::Online)),
            "重试在线安装"
        );
    }

    #[test]
    fn action_enabled_matrix_gates_busy_and_unknown() {
        for (name, phase) in phases() {
            let want_downloading = name == "Downloading";
            for busy in [false, true] {
                assert_eq!(
                    update_action_enabled(&InstalledKernel::Unknown, &phase, busy),
                    want_downloading,
                    "Unknown × {name} × busy={busy} 启用不符"
                );
                for installed in [
                    InstalledKernel::Missing,
                    found(),
                    InstalledKernel::Unusable {
                        path: "/x".into(),
                        reason: "退出码 1".to_owned(),
                    },
                ] {
                    assert_eq!(
                        update_action_enabled(&installed, &phase, busy),
                        want_downloading || !busy,
                        "{installed:?} × {name} × busy={busy} 启用不符"
                    );
                }
            }
        }
    }

    fn backup() -> Option<BackupKernel> {
        Some(BackupKernel {
            target: "/usr/local/bin/xun".into(),
            version: version("0.4.0"),
        })
    }

    #[test]
    fn backup_hint_names_the_previous_version() {
        assert_eq!(backup_hint(&None, false), None);
        let text = backup_hint(&backup(), true).expect("有备份时应提示");
        assert!(text.contains("0.4.0"), "{text}");
        assert!(text.contains("回退"), "{text}");
        assert!(text.contains("可手动回退"), "{text}");
        assert_eq!(
            backup_hint(&backup(), false).as_deref(),
            Some("已保留旧内核 0.4.0，暂不能回退")
        );
    }

    #[test]
    fn rollback_requires_a_backup_idle_updater_and_settled_session() {
        for (name, phase) in phases() {
            let busy = matches!(
                phase,
                UpdatePhase::Checking | UpdatePhase::Downloading { .. } | UpdatePhase::Installing
            );
            for session_phase in [
                Phase::Stopped,
                Phase::Running,
                Phase::Failed(
                    crate::session::FailureOrigin::Runtime,
                    Some("异常".to_owned()),
                ),
                Phase::Starting,
                Phase::Stopping,
            ] {
                let session_ready = matches!(
                    &session_phase,
                    Phase::Stopped | Phase::Running | Phase::Failed(..)
                );
                assert_eq!(
                    rollback_action_enabled(&backup(), &phase, &session_phase),
                    !busy && session_ready,
                    "{name} × {session_phase:?}"
                );
            }
        }
        assert!(!rollback_action_enabled(
            &None,
            &UpdatePhase::Idle,
            &Phase::Stopped
        ));
    }

    #[test]
    fn file_install_gate_requires_stopped_settled_and_idle_updater() {
        use super::file_install_blocker;

        for phase in [
            Phase::Stopped,
            Phase::Running,
            Phase::Failed(
                crate::session::FailureOrigin::Runtime,
                Some("异常".to_owned()),
            ),
            Phase::Starting,
            Phase::Stopping,
        ] {
            let phase_ok = matches!(phase, Phase::Stopped | Phase::Failed(..));
            assert_eq!(
                file_install_blocker(&phase, false, true).is_none(),
                phase_ok,
                "{phase:?}"
            );
            assert!(file_install_blocker(&Phase::Stopped, true, true).is_some());
            assert!(file_install_blocker(&Phase::Stopped, false, false).is_some());
        }
    }

    #[test]
    fn file_install_confirmation_covers_first_install_and_existing_target() {
        use super::file_confirmation;
        use crate::updater::{FileInstallSnapshot, InstalledKernel};

        let path = std::path::Path::new("/tmp/picked-xun");
        let missing = FileInstallSnapshot {
            installed: InstalledKernel::Missing,
            target: "/usr/local/bin/xun".into(),
            target_fingerprint: None,
            source_fingerprint: None,
        };
        let (title, description) = file_confirmation(&missing, path);
        assert!(title.contains("安装") && !title.contains("替换"));
        assert!(description.contains("picked-xun"));
        assert!(description.contains("运行") && description.contains("可信"));
        assert!(!description.contains("覆盖"));

        let found = FileInstallSnapshot {
            installed: InstalledKernel::Found {
                path: "/usr/local/bin/xun".into(),
                version: version("0.5.0"),
            },
            target: "/usr/local/bin/xun".into(),
            target_fingerprint: None,
            source_fingerprint: None,
        };
        let (title, description) = file_confirmation(&found, path);
        assert!(title.contains("0.5.0"), "{title}");
        assert!(description.contains("picked-xun"), "{description}");
        assert!(
            description.contains("不会新建备份或自动回滚"),
            "{description}"
        );
        assert!(description.contains("已有备份会保留"), "{description}");

        let unusable = FileInstallSnapshot {
            installed: InstalledKernel::Unusable {
                path: "/usr/local/bin/xun".into(),
                reason: "退出码 1".to_owned(),
            },
            target: "/usr/local/bin/xun".into(),
            target_fingerprint: None,
            source_fingerprint: None,
        };
        let (title, description) = file_confirmation(&unusable, path);
        assert!(title.contains("不可用"), "{title}");
        assert!(description.contains("退出码 1"), "{description}");
    }
}

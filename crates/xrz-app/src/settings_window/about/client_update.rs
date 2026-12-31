use std::thread;

use nsh_base::theme;
use nsh_core::prelude::*;
use tokio::sync::oneshot;
use xrz_core::update::{Platform, Version};

use crate::data::DataStore;
use crate::session::{KernelSession, Phase};
use crate::ui::{Toasts, default_button, default_button_dynamic, destructive_color, success_color};
use crate::update::{APP_REPO, AppCheck, AppRelease, Client, DEFAULT_API_BASE, UpdateError};
use xrz_model::settings::UpdateChannel;

const RELEASE_TAG_BASE_URL: &str = "https://github.com/eno7ee/xun-desktop/releases/tag";

#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum State {
    #[default]
    Idle,
    Checking(AppCheck),
    UpToDate,
    Empty(UpdateChannel),
    Available {
        latest: AppRelease,
    },
    Failed {
        message: String,
    },
}

pub(super) fn section(session: &KernelSession) -> View {
    let state = global::<State>();
    let toasts = use_context::<Toasts>().expect("Toasts context 由 App 提供");
    let check_session = session.clone();
    let action_toasts = toasts.clone();
    let data = use_context::<DataStore>().expect("DataStore context 由 App 提供");
    let channel = {
        let store = data.clone();
        computed(move || store.display_preferences().update_channel)
    };
    super::super::shared::setting_group(
        "应用更新",
        "",
        vec![
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    nsh_base::radio_group().flex_row().gap_2().children(
                        [
                            (UpdateChannel::Stable, "稳定版"),
                            (UpdateChannel::Preview, "预览版"),
                        ]
                        .map(|(value, label)| {
                            let data = data.clone();
                            let toasts = toasts.clone();
                            crate::ui::radio_chip(
                                label,
                                "更新渠道",
                                move || action_enabled(&state.get()),
                                move || channel.get() == value,
                                move || {
                                    if channel.get() == value
                                        || !action_enabled(&state.get_untracked())
                                    {
                                        return;
                                    }
                                    data.request_preference(
                                        crate::data::Preference::UpdateChannel(value),
                                        &toasts,
                                    );
                                    state.set(State::Idle);
                                },
                            )
                        }),
                    ),
                )
                .child(
                    panel(
                        state,
                        move || {
                            if data.saved_update_channel() == channel.get() {
                                start_check(&check_session, state, channel.get());
                            } else {
                                toasts.info("更新渠道正在保存，请稍后检查");
                            }
                        },
                        move |latest| open_release_page(latest.clone(), action_toasts.clone()),
                    )
                    .flex_1()
                    .min_w(px(180.0)),
                )
                .into_element(),
        ],
    )
}

fn panel(
    state: Signal<State>,
    check: impl Fn() + Clone + 'static,
    open_release: impl Fn(&AppRelease) + Clone + 'static,
) -> View {
    let main_check = check.clone();
    let on_press = move || match state.get_untracked() {
        State::Available { .. } => {}
        State::Checking(check) => {
            check.cancel();
            state.set(State::Idle);
        }
        State::Idle | State::Empty(_) | State::UpToDate | State::Failed { .. } => main_check(),
    };
    view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .test_id("about-client-update-card")
        .child(view().flex_1().min_w_0().child(status_line(state)))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(when(
                    move || matches!(state.get(), State::Available { .. }),
                    move || default_button("重新检查", || true, check.clone()),
                ))
                .child(dynamic(move || {
                    if let State::Available { latest } = state.get() {
                        let open_release = open_release.clone();
                        crate::ui::default_link("打开发布页", move || open_release(&latest))
                            .into_element()
                    } else {
                        default_button_dynamic(
                            move || action_label(&state.get()),
                            || true,
                            on_press.clone(),
                        )
                        .into_element()
                    }
                })),
        )
}

fn status_line(state: Signal<State>) -> AnyElement {
    dynamic(move || match state.get() {
        State::Idle => view().hidden().into_element(),
        State::Checking(_) => text("正在检查应用更新…")
            .text_sm()
            .test_id("about-client-update-status")
            .text_color(|| theme().foreground)
            .into_element(),
        State::UpToDate => text("应用已是最新版本")
            .text_sm()
            .test_id("about-client-update-status")
            .text_color(success_color)
            .into_element(),
        State::Empty(channel) => text(match channel {
            UpdateChannel::Stable => "当前平台暂无稳定版 · 可切换预览版查看",
            UpdateChannel::Preview => "当前平台暂无可用版本",
        })
        .text_sm()
        .test_id("about-client-update-status")
        .text_color(|| theme().muted_foreground)
        .into_element(),
        State::Available { latest } => {
            let notice = if latest.legacy_windows {
                "未签名预览"
            } else if latest.version.is_prerelease() {
                "预览 · 签名未核验"
            } else {
                "签名未核验"
            };
            text(format!("v{} · {notice}", latest.version))
                .text_sm()
                .test_id("about-client-update-status")
                .text_color(|| theme().foreground)
                .into_element()
        }
        State::Failed { message } => text(format!("检查失败：{message}"))
            .text_sm()
            .test_id("about-client-update-status")
            .text_color(destructive_color)
            .into_element(),
    })
}

fn action_label(state: &State) -> &'static str {
    match state {
        State::Idle => "检查应用更新",
        State::Checking(_) => "取消检查",
        State::UpToDate | State::Empty(_) => "重新检查",
        State::Available { .. } => "打开发布页",
        State::Failed { .. } => "重试",
    }
}

fn action_enabled(state: &State) -> bool {
    !matches!(state, State::Checking(_))
}

fn proxy_endpoint(phase: &Phase, http_port: Option<u16>) -> Option<String> {
    (phase == &Phase::Running)
        .then_some(http_port)
        .flatten()
        .map(|port| format!("127.0.0.1:{port}"))
}

pub(super) fn current_version() -> Version {
    let manifest: serde_json::Value =
        serde_json::from_str(include_str!("../../../../../nsh.json")).expect("应用清单");
    installed_version(
        Platform::host(),
        env!("CARGO_PKG_VERSION"),
        manifest["build"].as_u64(),
    )
}

fn installed_version(platform: Option<Platform>, version: &str, build: Option<u64>) -> Version {
    use xrz_core::update::{Arch, Os};
    let legacy = matches!(
        platform,
        Some(Platform {
            os: Os::Windows,
            arch: Arch::X86_64
        })
    ) && version == "0.2.0"
        && build == Some(5);
    Version::parse(if legacy { "0.2.0-preview.1" } else { version }).expect("应用版本号")
}

type CheckResult = Result<Option<AppRelease>, String>;

fn apply_check(current: Version, result: CheckResult, channel: UpdateChannel) -> State {
    match result {
        Ok(Some(latest)) if latest.version > current => State::Available { latest },
        Ok(Some(_)) => State::UpToDate,
        Ok(None) => State::Empty(channel),
        Err(message) => State::Failed { message },
    }
}

fn check_latest(
    platform: Option<Platform>,
    endpoint: Option<String>,
    channel: UpdateChannel,
    check: &AppCheck,
) -> CheckResult {
    let platform = platform.ok_or_else(|| "暂不支持检查当前平台的应用更新".to_owned())?;
    let client = Client::with_endpoint(APP_REPO, DEFAULT_API_BASE, None, endpoint.as_deref());
    match client.check_app_with_budget(platform, channel, check) {
        Ok(app) => Ok(Some(app)),
        Err(UpdateError::NoRelease { .. }) => Ok(None),
        Err(error) => Err(describe_error(&error)),
    }
}

fn describe_error(error: &UpdateError) -> String {
    match error {
        UpdateError::NoRelease { .. } => "当前平台暂无可用版本".to_owned(),
        UpdateError::Network { .. } => "无法连接发布源，请检查网络后重试".to_owned(),
        UpdateError::Http { .. } => "发布源暂时不可用，请稍后重试".to_owned(),
        UpdateError::Unauthorized { .. } => "发布源暂时拒绝访问，请稍后重试".to_owned(),
        UpdateError::BadRelease { .. } => "发布信息无法解析，请稍后重试".to_owned(),
        UpdateError::Transfer { .. } | UpdateError::TooLarge { .. } => {
            "发布信息读取失败，请稍后重试".to_owned()
        }
        UpdateError::NotFound { .. } | UpdateError::MissingUrl { .. } => {
            "发布源缺少必要信息，请稍后重试".to_owned()
        }
        UpdateError::Checksum(_)
        | UpdateError::ChecksumEncoding
        | UpdateError::ChecksumMismatch { .. } => "发布校验信息异常，请稍后重试".to_owned(),
        UpdateError::Cancelled => "检查已取消，请重试".to_owned(),
        UpdateError::Io { .. } => "检查结果处理失败，请稍后重试".to_owned(),
    }
}

fn spawn_check(
    platform: Option<Platform>,
    endpoint: Option<String>,
    channel: UpdateChannel,
    check: AppCheck,
) -> Result<oneshot::Receiver<CheckResult>, String> {
    let (sender, receiver) = oneshot::channel();
    thread::Builder::new()
        .name("client-update-check".into())
        .spawn(move || {
            let result = check_latest(platform, endpoint, channel, &check);
            let _ = sender.send(result);
        })
        .map_err(|error| crate::io_copy::thread_spawn("应用更新检查", &error))?;
    Ok(receiver)
}

fn start_check(session: &KernelSession, state: Signal<State>, channel: UpdateChannel) {
    if !action_enabled(&state.get_untracked()) {
        return;
    }
    let check = AppCheck::new(crate::update::APP_CHECK_TIMEOUT);
    state.set(State::Checking(check.clone()));
    let phase = session.phase();
    let receiver = match spawn_check(
        Platform::host(),
        proxy_endpoint(&phase, session.http_port()),
        channel,
        check.clone(),
    ) {
        Ok(receiver) => receiver,
        Err(message) => {
            state.set(State::Failed { message });
            return;
        }
    };
    let current = current_version();
    Owner::detached().run(|| {
        let timer = check.clone();
        set_timeout(check.remaining(), move || finish_check(state, &timer, None));
        spawn(async move {
            let next = match receiver.await {
                Ok(result) => apply_check(current, result, channel),
                Err(_) => State::Failed {
                    message: "检查未能完成，请稍后重试".to_owned(),
                },
            };
            finish_check(state, &check, Some(next));
        });
    });
}

fn finish_check(state: Signal<State>, check: &AppCheck, next: Option<State>) {
    if !matches!(state.try_get(), Some(State::Checking(active)) if active == *check) {
        return;
    }
    check.cancel();
    state.set(match next {
        Some(result) if !check.remaining().is_zero() => result,
        _ => State::Failed {
            message: "检查超时，请重试".into(),
        },
    });
}

fn release_url(release: &AppRelease) -> String {
    format!("{RELEASE_TAG_BASE_URL}/{}", release.tag())
}

fn open_release_page(version: AppRelease, toasts: Toasts) {
    let url = release_url(&version);
    spawn(async move {
        if !open_url(url).await {
            toasts.failure("打开发布页失败", "无法打开浏览器，请稍后重试");
        }
    });
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;

    use super::*;

    fn version(text: &str) -> Version {
        Version::parse(text).expect("version")
    }

    fn release(text: &str) -> AppRelease {
        AppRelease {
            version: version(text),
            legacy_windows: false,
        }
    }

    #[test]
    fn preview_build_and_stable_with_the_same_version_are_distinct() {
        use xrz_core::update::{Arch, Os};
        let windows = Some(Platform {
            os: Os::Windows,
            arch: Arch::X86_64,
        });
        let current = installed_version(windows, "0.2.0", Some(5));
        assert_eq!(current, version("0.2.0-preview.1"));
        assert_eq!(
            installed_version(windows, "0.2.0", Some(6)),
            version("0.2.0")
        );
        assert_eq!(installed_version(None, "0.2.0", Some(5)), version("0.2.0"));
        let stable = UpdateChannel::Stable;
        assert_eq!(
            apply_check(current.clone(), Ok(None), stable),
            State::Empty(stable)
        );
        assert_eq!(
            apply_check(current, Ok(Some(release("0.2.0"))), stable),
            State::Available {
                latest: release("0.2.0")
            }
        );
    }

    #[test]
    fn check_outcomes_compare_versions_without_treating_older_release_as_update() {
        assert_eq!(
            apply_check(
                version("0.1.3"),
                Ok(Some(release("0.2.0"))),
                UpdateChannel::Stable
            ),
            State::Available {
                latest: release("0.2.0"),
            }
        );
        assert_eq!(
            apply_check(
                version("0.1.3"),
                Ok(Some(release("0.1.3"))),
                UpdateChannel::Stable
            ),
            State::UpToDate
        );
        assert_eq!(
            apply_check(
                version("0.2.0"),
                Ok(Some(release("0.1.3"))),
                UpdateChannel::Preview
            ),
            State::UpToDate
        );
        assert_eq!(
            apply_check(
                version("0.1.3"),
                Err("无法连接发布源，请检查网络后重试".to_owned()),
                UpdateChannel::Stable
            ),
            State::Failed {
                message: "无法连接发布源，请检查网络后重试".to_owned(),
            }
        );
    }

    #[test]
    fn proxy_endpoint_uses_the_local_http_port_only_while_running() {
        assert_eq!(
            proxy_endpoint(&Phase::Running, Some(7890)),
            Some("127.0.0.1:7890".to_owned())
        );
        assert_eq!(proxy_endpoint(&Phase::Running, None), None);
        assert_eq!(proxy_endpoint(&Phase::Stopped, Some(7890)), None);
        assert_eq!(proxy_endpoint(&Phase::Starting, Some(7890)), None);
        assert_eq!(
            proxy_endpoint(
                &Phase::Failed(crate::session::FailureOrigin::Start, None),
                Some(7890)
            ),
            None
        );
    }

    #[test]
    fn update_errors_are_chinese_and_never_expose_sensitive_details() {
        let url = "https://api.github.com/repos/owner/private/releases?token=secret";
        let errors = [
            UpdateError::NoRelease {
                repo: "owner/private".into(),
            },
            UpdateError::NotFound { url: url.into() },
            UpdateError::Unauthorized {
                status: 401,
                url: url.into(),
            },
            UpdateError::Http {
                status: 503,
                url: url.into(),
            },
            UpdateError::Network {
                url: url.into(),
                detail: "dns internal".into(),
            },
            UpdateError::BadRelease {
                detail: "serde secret".into(),
            },
            UpdateError::MissingUrl {
                name: "xun-desktop-secret.zip".into(),
            },
            UpdateError::Checksum(xrz_core::update::ChecksumError::Empty),
            UpdateError::ChecksumEncoding,
            UpdateError::ChecksumMismatch {
                asset: "secret".into(),
                expected: "aa".into(),
                actual: "bb".into(),
            },
            UpdateError::Transfer {
                url: url.into(),
                detail: "reset".into(),
            },
            UpdateError::TooLarge {
                url: url.into(),
                limit: 1024,
            },
            UpdateError::Cancelled,
            UpdateError::Io {
                path: std::path::PathBuf::from("/home/secret/settings.json"),
                source: std::io::Error::other("denied"),
            },
        ];
        for error in errors {
            let text = describe_error(&error);
            assert!(!text.is_empty());
            for forbidden in ["http", "secret", "/home", "serde", "token", "xun-desktop"] {
                assert!(!text.contains(forbidden), "{text}");
            }
        }
        assert_eq!(
            describe_error(&UpdateError::Http {
                status: 503,
                url: url.into(),
            }),
            "发布源暂时不可用，请稍后重试"
        );
    }

    #[test]
    fn only_an_in_flight_check_blocks_another_check() {
        assert!(action_enabled(&State::Idle));
        assert!(action_enabled(&State::UpToDate));
        assert!(action_enabled(&State::Available {
            latest: release("0.2.0"),
        }));
        assert!(action_enabled(&State::Failed {
            message: "无法连接发布源，请检查网络后重试".to_owned(),
        }));
        assert!(!action_enabled(&State::Checking(AppCheck::new(
            Duration::from_secs(1)
        ))));
    }

    #[test]
    fn release_url_targets_the_validated_tag_in_the_fixed_repository() {
        assert_eq!(
            release_url(&release("0.2.0")),
            "https://github.com/eno7ee/xun-desktop/releases/tag/v0.2.0"
        );
    }

    #[test]
    fn platform_mismatch_does_not_promise_a_future_package() {
        let unsupported = check_latest(
            None,
            None,
            UpdateChannel::Stable,
            &AppCheck::new(Duration::from_secs(1)),
        )
        .expect_err("unsupported platform");
        assert!(!unsupported.contains("稍后"), "{unsupported}");
        assert!(unsupported.contains("当前平台"), "{unsupported}");
        let missing = describe_error(&UpdateError::NoRelease {
            repo: APP_REPO.to_owned(),
        });
        assert!(!missing.contains("稍后"), "{missing}");
        assert!(missing.contains("当前平台"), "{missing}");
    }

    #[component]
    fn PanelFixture() -> impl IntoElement {
        let state = signal(State::Idle);
        let checks = signal(0_u32);
        let opens = signal(0_u32);
        let opened_version = signal(String::new());
        view()
            .child(panel(
                state,
                move || {
                    checks.update(|count| *count += 1);
                    state.set(State::Available {
                        latest: release("0.2.0"),
                    });
                },
                move |latest| {
                    opens.update(|count| *count += 1);
                    opened_version.set(latest.version.to_string());
                },
            ))
            .child(text(move || {
                format!(
                    "检查 {} 打开 {} {}",
                    checks.get(),
                    opens.get(),
                    opened_version.get()
                )
            }))
    }

    #[test]
    fn idle_panel_shows_only_the_check_entry_and_available_opens_release() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<PanelFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("role:button[检查应用更新]", Duration::from_secs(10))?;
        assert!(!app.screen().matches("text:/未检查/")?);
        assert!(!app.screen().matches("role:button[重新检查]")?);
        app.press("role:button[检查应用更新]")?;
        app.wait_for_within("v0.2.0 · 签名未核验", Duration::from_secs(10))?;
        app.wait_for_within("role:link[打开发布页]", Duration::from_secs(10))?;
        app.wait_for_within("role:button[重新检查]", Duration::from_secs(10))?;
        app.press("role:link[打开发布页]")?;
        app.wait_for_within("检查 1 打开 1 0.2.0", Duration::from_secs(10))?;
        app.press("role:button[重新检查]")?;
        app.wait_for_within("检查 2 打开 1 0.2.0", Duration::from_secs(10))?;
        Ok(())
    }

    #[component]
    fn CheckingFixture() -> impl IntoElement {
        panel(
            signal(State::Checking(AppCheck::new(Duration::from_secs(15)))),
            || {},
            |_| {},
        )
    }

    #[test]
    fn checking_state_disables_duplicate_check() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<CheckingFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("正在检查应用更新…", Duration::from_secs(10))?;
        app.press("role:button[取消检查]")?;
        app.wait_for("role:button[检查应用更新]")?;
        assert!(!app.screen().matches("role:button[重新检查]")?);
        Ok(())
    }

    #[component]
    fn AvailableFixture() -> impl IntoElement {
        let state = signal(State::Available {
            latest: release("0.2.0"),
        });
        let checks = signal(0_u32);
        view()
            .child(panel(
                state,
                move || {
                    checks.update(|count| *count += 1);
                    state.set(State::Checking(AppCheck::new(Duration::from_secs(15))));
                },
                |_| {},
            ))
            .child(text(move || format!("检查 {}", checks.get())))
    }

    #[test]
    fn available_panel_rechecks_without_allowing_concurrent_checks() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<AvailableFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("role:link[打开发布页]", Duration::from_secs(10))?;
        app.wait_for_within("role:button[重新检查]", Duration::from_secs(10))?;
        app.press("role:button[重新检查]")?;
        app.wait_for_within("正在检查应用更新…", Duration::from_secs(10))?;
        app.wait_for_within("role:button[取消检查]", Duration::from_secs(10))?;
        assert!(!app.screen().matches("role:button[检查应用更新]")?);
        assert!(!app.screen().matches("role:button[重新检查]")?);
        app.wait_for_within("检查 1", Duration::from_secs(10))?;
        Ok(())
    }

    #[component]
    fn FailedFixture() -> impl IntoElement {
        let state = signal(State::Failed {
            message: "无法连接发布源，请检查网络后重试".to_owned(),
        });
        let checks = signal(0_u32);
        view()
            .child(panel(
                state,
                move || {
                    checks.update(|count| *count += 1);
                    state.set(State::UpToDate);
                },
                |_| {},
            ))
            .child(text(move || format!("检查 {}", checks.get())))
    }

    #[test]
    fn timed_out_and_cancelled_checks_cannot_replace_retry_results() {
        let runtime = nsh_core::element::reactive::Runtime::default();
        let _entered = runtime.enter();
        let expired = AppCheck::new(Duration::ZERO);
        let state = signal(State::Checking(expired.clone()));
        finish_check(state, &expired, Some(State::UpToDate));
        assert!(matches!(state.get(), State::Failed {message} if message.contains("超时")));
        let cancelled = AppCheck::new(Duration::from_secs(15));
        state.set(State::Checking(cancelled.clone()));
        cancelled.cancel();
        state.set(State::Idle);
        let retry = AppCheck::new(Duration::from_secs(15));
        state.set(State::Checking(retry.clone()));
        finish_check(state, &expired, None);
        finish_check(state, &cancelled, Some(State::UpToDate));
        assert_eq!(state.get(), State::Checking(retry.clone()));
        finish_check(state, &retry, Some(State::Empty(UpdateChannel::Stable)));
        finish_check(state, &retry, None);
        assert_eq!(state.get(), State::Empty(UpdateChannel::Stable));
    }

    #[test]
    fn failed_check_can_be_retried() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<FailedFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("role:button[重试]", Duration::from_secs(10))?;
        assert!(app.screen().enabled("role:button[重试]")?);
        app.press("role:button[重试]")?;
        app.wait_for_within("应用已是最新版本", Duration::from_secs(10))?;
        app.wait_for_within("role:button[重新检查]", Duration::from_secs(10))?;
        app.wait_for_within("检查 1", Duration::from_secs(10))?;
        Ok(())
    }

    #[component]
    fn OpenReleaseFixture() -> impl IntoElement {
        let toasts = Toasts::new();
        let action_toasts = toasts.clone();
        view()
            .child(panel(
                signal(State::Available {
                    latest: release("0.2.0"),
                }),
                || {},
                move |latest| open_release_page(latest.clone(), action_toasts.clone()),
            ))
            .child(toasts.mount())
    }

    #[test]
    fn release_action_opens_only_the_validated_tag_page() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<OpenReleaseFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("role:link[打开发布页]", Duration::from_secs(10))?;
        app.press("role:link[打开发布页]")?;
        app.wait(Duration::from_millis(100))?;
        let opened = app.screen().opened_urls();
        assert_eq!(opened.len(), 1);
        assert_eq!(
            opened[0],
            "https://github.com/eno7ee/xun-desktop/releases/tag/v0.2.0"
        );
        app.fail_open_urls("https://github.com/eno7ee/xun-desktop/releases/tag/*")?;
        app.press("role:link[打开发布页]")?;
        app.wait_for("text:/打开发布页失败/")?;
        Ok(())
    }

    #[component]
    fn SectionFixture() -> impl IntoElement {
        let session = KernelSession::start();
        provide_context(DataStore::open());
        provide_context(Toasts::new());
        section(&session)
    }

    #[test]
    fn section_idle_exposes_only_the_check_entry() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<SectionFixture>()))
            .map_err(|error| error.to_string())?;
        app.wait_for_within("role:button[检查应用更新]", Duration::from_secs(10))?;
        app.wait_for_within("应用更新", Duration::from_secs(10))?;
        assert!(!app.screen().matches("text:/未检查/")?);
        Ok(())
    }
}

#[path = "../common/mod.rs"]
mod common;
mod geo;
mod kernel_row;
mod logs;
mod routing;
mod routing_controls;
mod settings;

use nsh_core::prelude::*;
use xrz_app::nav::SettingsSection;

#[derive(Debug, Clone, PartialEq, Props)]
struct SectionProps {
    section: Prop<SettingsSection>,
}

#[component]
fn SectionHost(props: SectionProps) -> impl IntoElement {
    xrz_app::settings_window::section_host(props.section.get_untracked())
}

fn section_root(section: SettingsSection) -> nsh_engine::Root {
    nsh_engine::Root::new::<SectionHost>(move || SectionProps {
        section: section.into(),
    })
}

fn assert_form_actions(app: &nsh_testing::Headless, labels: &[&str]) {
    common::assert_dialog_actions(app, "id:settings-form-card", labels);
    let bounds = |selector: &str| {
        app.screen()
            .layout(selector)
            .unwrap()
            .unwrap_or_else(|| panic!("找不到 {selector}"))
            .bounds
    };
    let card = bounds("id:settings-form-card");
    let body = bounds("id:settings-form-scroll");
    let footer = bounds("id:settings-form-actions");
    assert!((card.right().0 - footer.right().0 - 21.).abs() <= 1.);
    assert!((card.bottom().0 - footer.bottom().0 - 21.).abs() <= 1.);
    assert!((footer.top().0 - body.bottom().0 - 20.).abs() <= 1.);
    assert!(body.size.height.0 > 0.);
    for label in labels {
        let button = bounds(&format!("id:settings-form-actions >> role:button[{label}]"));
        assert!(
            button.is_contained_within(&footer),
            "{label}: {button:?} {footer:?}"
        );
    }
}

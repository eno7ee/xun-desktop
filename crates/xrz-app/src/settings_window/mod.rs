mod about;
mod diagnostics;
mod fonts;
mod general;
mod kernel;
mod network;
mod routing;
mod shared;
mod tsx;

use crate::ui::IconName;
use crate::ui::surface::ChoiceSurface;
use nsh_base::button;
use nsh_base::theme;
use nsh_core::desktop::WindowKind;
use nsh_core::prelude::*;

use crate::nav::{Nav, SettingsSection};
use crate::ui::{Toasts, Typography, icons, radius_tile};

pub use tsx::SettingsSlots;
pub(crate) use tsx::register;

const WINDOW_ID: &str = "settings";

const RAIL_WIDTH: f32 = 168.0;

#[derive(Clone, Copy)]
pub(crate) struct SettingsDrafts {
    network: network::NetworkDraft,
    kernel: kernel::KernelDraft,
    routing: routing::RoutingDraft,
    diagnostics: diagnostics::DiagnosticsDraft,
}

impl SettingsDrafts {
    pub(crate) fn new() -> Self {
        Self {
            network: network::NetworkDraft::new(),
            kernel: kernel::KernelDraft::new(),
            routing: routing::RoutingDraft::new(),
            diagnostics: diagnostics::DiagnosticsDraft::new(),
        }
    }

    pub(crate) fn unsaved(self, data: &crate::data::DataStore) -> String {
        let settings = data.settings();
        let mut scopes = Vec::new();
        if self.network.ports_changed(&settings) {
            scopes.push("本地端口");
        }
        if self.network.bypass_changed(&settings) {
            scopes.push("绕过列表");
        }
        if self.kernel.geo_dir_changed(&settings.geo_asset_dir) {
            scopes.push("geo 资产目录");
        }
        if self.kernel.geo_source_changed(&settings) {
            scopes.push("geo 来源");
        }
        if self.routing.changed(&settings) {
            scopes.push("分流规则与 DNS");
        }
        if self.diagnostics.log_level_changed(&settings) {
            scopes.push("记录级别");
        }
        scopes.join("、")
    }
}

pub fn hub() -> impl IntoElement {
    let nav = use_context::<Nav>().expect("Nav context 由 App 提供");
    let section = signal(nav.last_settings_section());
    provide_context(section);
    let drafts = use_context::<SettingsDrafts>().expect("SettingsDrafts");

    effect(move || {
        if let Some(target) = nav.take_pending_section() {
            if target == SettingsSection::Diagnostics {
                drafts.diagnostics.open(nav.logs_requested());
            }
            section.set(target);
            nav.visit_settings_section(target);
        }
    });

    crate::desktop_window(WINDOW_ID, crate::DESKTOP_WINDOW_SIZE)
        .kind(WindowKind::Dialog)
        .parent("main")
        .title("设置")
        .open(nav.settings_open())
        .on_open_change(move |change| nav.sync_settings_open(change.open))
        .content(move || settings_body(section))
}

fn settings_body(section: Signal<SettingsSection>) -> impl IntoElement {
    let nav = use_context::<Nav>().expect("Nav context 由 App 提供");
    let toasts = use_context::<Toasts>().expect("Toasts context 由 App 提供");
    let slots = use_context::<SettingsSlots>();
    let toasts = if slots.is_some() {
        toasts
    } else {
        toasts.for_window()
    };
    provide_context(toasts.clone());
    let rail = if let Some(render) = slots.and_then(|p| p.render_rail.get()) {
        render
            .render("rail", "XUN Desktop".to_owned())
            .w(px(RAIL_WIDTH))
            .flex_shrink_0()
            .into_element()
    } else {
        nav_rail(section, nav).into_element()
    };
    view()
        .ui_font()
        .flex_col()
        .size_full()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(crate::window_chrome::title_bar("设置", "settings-header"))
        .child(toasts.record_panel())
        .child(
            view()
                .relative()
                .flex_1()
                .min_h_0()
                .flex_row()
                .gap_4()
                .p(px(crate::ui::WORKSPACE_INSET))
                .child(rail)
                .child(
                    view()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .flex_col()
                        .rounded(|| px(theme().number("radius-panel").unwrap_or(20.0)))
                        .bg(|| theme().color("settings-panel").unwrap_or(theme().card))
                        .overflow_hidden()
                        .p(|| {
                            px(if crate::ui::compact_height() {
                                12.0
                            } else {
                                20.0
                            })
                        })
                        .child(
                            view()
                                .relative()
                                .flex_1()
                                .min_h_0()
                                .gap_4()
                                .child(
                                    text(move || section.get().label())
                                        .test_id("settings-page-title")
                                        .ui_title()
                                        .self_start()
                                        .flex_shrink_0(),
                                )
                                .child(view().flex_1().min_h_0().child(section_panel(section)))
                                .child(toasts.mount_in_header()),
                        ),
                ),
        )
}

fn section_panel(section: Signal<SettingsSection>) -> impl IntoElement {
    let drafts = use_context::<SettingsDrafts>().expect("SettingsDrafts");
    if let Some(render) = use_context::<SettingsSlots>().and_then(|p| p.render_page.get()) {
        return dynamic(move || {
            render
                .render("page", section.get())
                .flex_1()
                .min_h_0()
                .into_element()
        })
        .into_element();
    }
    dynamic(move || match section.get() {
        SettingsSection::General => general::general_section().into_element(),
        SettingsSection::Network => network::network_section(drafts.network).into_element(),
        SettingsSection::Kernel => kernel::kernel_section(drafts.kernel).into_element(),
        SettingsSection::Routing => routing::routing_section(drafts.routing).into_element(),
        SettingsSection::Diagnostics => {
            diagnostics::diagnostics_section(drafts.diagnostics).into_element()
        }
        SettingsSection::About => about::about_section().into_element(),
    })
    .into_element()
}

pub fn section_host(section: SettingsSection) -> impl IntoElement {
    let services = crate::mount_services();
    let toasts = services.toasts.clone();
    let pump = services.clone();
    set_interval(crate::session::PUMP_INTERVAL, move || pump.pump(None));
    view()
        .ui_font()
        .size_full()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(toasts.record_panel())
        .child(
            view()
                .relative()
                .size_full()
                .child({
                    let section = signal(section);
                    section_panel(section)
                })
                .child(toasts.mount()),
        )
}

#[component]
pub fn SectionGeneralHost() -> impl IntoElement {
    section_host(SettingsSection::General)
}

#[component]
pub fn SectionNetworkHost() -> impl IntoElement {
    section_host(SettingsSection::Network)
}

#[component]
pub fn SectionKernelHost() -> impl IntoElement {
    section_host(SettingsSection::Kernel)
}

#[component]
pub fn SectionRoutingHost() -> impl IntoElement {
    section_host(SettingsSection::Routing)
}

#[component]
pub fn SectionDiagnosticsHost() -> impl IntoElement {
    section_host(SettingsSection::Diagnostics)
}

#[component]
pub fn SettingsPreview() -> impl IntoElement {
    let services = crate::mount_services();
    set_interval(crate::session::PUMP_INTERVAL, move || services.pump(None));
    let open = signal(true);
    let section = signal(SettingsSection::Network);
    view()
        .size_full()
        .flex_col()
        .child(crate::ui::default_button_dynamic(
            move || {
                if open.get() {
                    "收起设置"
                } else {
                    "重开设置"
                }
            },
            || true,
            move || open.update(|value| *value = !*value),
        ))
        .child(when(move || open.get(), move || settings_body(section)))
}

#[component]
pub fn DraftResetHost() -> impl IntoElement {
    let services = crate::mount_services();
    let toasts = services.toasts.clone();
    let pump = services.clone();
    set_interval(crate::session::PUMP_INTERVAL, move || pump.pump(None));
    let data = use_context::<crate::data::DataStore>().expect("DataStore context 由 App 提供");
    let section = signal(SettingsSection::Kernel);
    view()
        .size_full()
        .child(
            view()
                .flex_row()
                .gap_2()
                .child(
                    button()
                        .test_id("draft-to-general")
                        .on_press(move || section.set(SettingsSection::General))
                        .child(text("去常规")),
                )
                .child(
                    button()
                        .test_id("draft-to-kernel")
                        .on_press(move || section.set(SettingsSection::Kernel))
                        .child(text("去内核")),
                )
                .child(
                    button()
                        .test_id("draft-backfill")
                        .on_press(move || {
                            let _ = data.set_geo_asset_dir(Some(std::path::PathBuf::from(
                                "/tmp/xrz-backfilled-geo",
                            )));
                        })
                        .child(text("回填目录")),
                ),
        )
        .child(section_panel(section))
        .child(toasts.mount())
}

fn nav_rail(section: Signal<SettingsSection>, nav: Nav) -> impl IntoElement {
    const SECTIONS: [SettingsSection; 6] = [
        SettingsSection::General,
        SettingsSection::Network,
        SettingsSection::Kernel,
        SettingsSection::Routing,
        SettingsSection::Diagnostics,
        SettingsSection::About,
    ];
    scroll()
        .w(px(RAIL_WIDTH))
        .flex_shrink_0()
        .flex_col()
        .gap_1()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .px_3()
                .py_3()
                .child(crate::ui::brand_mark(22.0))
                .child(
                    text("XUN Desktop")
                        .ui_section()
                        .text_color(|| theme().foreground),
                ),
        )
        .children(SECTIONS.map(|item| nav_item(section, nav, item)))
}

fn nav_item(section: Signal<SettingsSection>, nav: Nav, item: SettingsSection) -> impl IntoElement {
    let selected = move || section.get() == item;
    crate::ui::button_shell()
        .test_id(section_test_id(item))
        .justify_start()
        .group_named(icons::ICON_GROUP)
        .selected(selected)
        .flex_row()
        .items_center()
        .gap_3()
        .px_3()
        .min_h(px(40.0))
        .py_2()
        .rounded(move || px(radius_tile()))
        .choice_surface(selected)
        .on_press(move |_: &nsh_ui::PressEvent| {
            section.set(item);
            nav.visit_settings_section(item);
        })
        .child(icons::navigation_icon(section_icon(item), selected))
        .child(
            text(item.label())
                .ui_label()
                .text_color(move || crate::ui::surface::selection_ink(selected())),
        )
}

fn section_test_id(section: SettingsSection) -> &'static str {
    match section {
        SettingsSection::General => "settings-nav-item-general",
        SettingsSection::Network => "settings-nav-item-network",
        SettingsSection::Kernel => "settings-nav-item-kernel",
        SettingsSection::Routing => "settings-nav-item-routing",
        SettingsSection::Diagnostics => "settings-nav-item-diagnostics",
        SettingsSection::About => "settings-nav-item-about",
    }
}

fn section_icon(section: SettingsSection) -> IconName {
    match section {
        SettingsSection::General => IconName::Settings,
        SettingsSection::Network => IconName::Plug,
        SettingsSection::Kernel => IconName::Kernel,
        SettingsSection::Routing => IconName::Routing,
        SettingsSection::Diagnostics => IconName::Logs,
        SettingsSection::About => IconName::Brand,
    }
}

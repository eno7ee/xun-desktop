use super::{
    Nav, SettingsDrafts, SettingsSection, about, diagnostics, general, kernel, network, routing,
};
use nsh_core::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Props)]
pub struct SettingsSlots {
    pub render_page: Prop<Option<Renderer<SettingsSection>>>,
    pub render_rail: Prop<Option<Renderer<String>>>,
}

pub(crate) fn register(registry: &mut Registry) {
    routing::register(registry);
    registry
        .register::<SettingsNavItem>()
        .register::<SettingsBrand>()
        .register::<SettingsGroup>()
        .register::<GeneralRow>()
        .register::<InboundPorts>()
        .register::<network::SocksPort>()
        .register::<network::HttpPort>()
        .register::<network::PortActions>()
        .register::<KernelVersion>()
        .register::<DiagnosticPanel>()
        .register::<DiagnosticContent>()
        .register::<diagnostics::DiagnosticRow>()
        .register::<diagnostics::CopySummary>()
        .register::<diagnostics::PreviewReport>()
        .register::<LogSurface>()
        .register::<RoutingGroup>()
        .register::<DnsPanel>()
        .register::<SettingsBlock>();
}

#[derive(Debug, Clone, PartialEq, Props)]
pub struct NavItemProps {
    pub section: Prop<SettingsSection>,
}

#[component]
pub fn SettingsNavItem(props: NavItemProps) -> impl IntoElement {
    let section = use_context::<Signal<SettingsSection>>().expect("SettingsSection");
    let nav = use_context::<Nav>().expect("Nav");
    super::nav_item(section, nav, props.section.get_untracked())
}

#[component]
pub fn SettingsBrand() -> impl IntoElement {
    crate::ui::brand_mark(22.0)
}

#[derive(Debug, Clone, PartialEq, Props)]
pub struct PanelProps {
    pub children: Prop<Children>,
}

#[derive(Debug, Clone, PartialEq, Props)]
pub struct GroupProps {
    pub title: Prop<SharedString>,
    pub note: Prop<Option<SharedString>>,
    pub children: Prop<Children>,
}

#[component]
pub fn SettingsGroup(props: GroupProps) -> impl IntoElement {
    super::shared::setting_group_with_header(
        props.title.get_untracked(),
        props
            .note
            .get_untracked()
            .map(|note| crate::ui::meta_text(note.to_string()).into_element()),
        vec![props.children.get().into_element()],
    )
}

#[component]
pub fn LogSurface(props: PanelProps) -> impl IntoElement {
    super::shared::group_surface()
        .flex_1()
        .min_h_0()
        .child(props.children)
}

#[derive(Debug, Clone, PartialEq, Props)]
pub struct GeneralProps {
    pub field: Prop<general::GeneralField>,
}

#[component]
pub fn GeneralRow(props: GeneralProps) -> impl IntoElement {
    general::field(props.field.get_untracked())
}

#[component]
pub fn InboundPorts(props: PanelProps) -> impl IntoElement {
    let drafts = use_context::<SettingsDrafts>().expect("SettingsDrafts");
    network::ports(drafts.network, Some(props.children.get()))
}

#[component]
pub fn KernelVersion(props: PanelProps) -> impl IntoElement {
    kernel::version(Some(props.children.get()))
}

#[component]
pub fn DiagnosticPanel(props: PanelProps) -> impl IntoElement {
    diagnostics::prepare(
        use_context::<SettingsDrafts>()
            .expect("SettingsDrafts")
            .diagnostics,
    );
    view().flex_1().min_h_0().child(props.children)
}

#[derive(Debug, Clone, PartialEq, Props)]
pub struct DiagnosticContentProps {
    pub render_tab: Prop<Option<Renderer<diagnostics::DiagnosticTab>>>,
}

#[component]
pub fn DiagnosticContent(props: DiagnosticContentProps) -> impl IntoElement {
    let drafts = use_context::<SettingsDrafts>().expect("SettingsDrafts");
    diagnostics::content(drafts.diagnostics, props.render_tab.get())
}

#[component]
pub fn RoutingGroup(props: PanelProps) -> impl IntoElement {
    super::shared::group_surface()
        .p(px(crate::ui::CONTENT_INSET))
        .gap_3()
        .child(props.children)
}

#[component]
pub fn DnsPanel(props: PanelProps) -> impl IntoElement {
    routing::prepare_dns();
    view().w_full().child(props.children)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, PropEnum)]
pub enum Block {
    #[default]
    ProxyStatus,
    ProxyNotice,
    Protocols,
    Bypass,
    VersionInfo,
    UpdateActions,
    Inspection,
    Assets,
    SaveAssets,
    RoutingTabs,
    ModeBanner,
    Rules,
    Explain,
    Resolve,
    DnsServers,
    DnsPresets,
    DnsPolicy,
    DnsHosts,
    DnsAdvanced,
    Restore,
    SaveRouting,
    DiagnosticTabs,
    ReportPreview,
    KernelFailure,
    ProbeSummary,
    SessionSummary,
    SavedSummary,
    SaveDiagnostics,
    Identity,
    Updates,
    Project,
    Licenses,
}

#[derive(Debug, Clone, PartialEq, Props)]
pub struct BlockProps {
    pub kind: Prop<Block>,
}

#[component]
pub fn SettingsBlock(props: BlockProps) -> impl IntoElement {
    let drafts = use_context::<SettingsDrafts>().expect("SettingsDrafts");
    match props.kind.get_untracked() {
        Block::ProxyStatus => network::proxy_status().into_element(),
        Block::ProxyNotice => network::proxy_notice().into_element(),
        Block::Protocols => network::protocols().into_element(),
        Block::Bypass => network::bypass(drafts.network).into_element(),
        Block::VersionInfo => kernel::version_info(),
        #[cfg(not(target_arch = "wasm32"))]
        Block::UpdateActions => kernel::update_actions().into_element(),
        #[cfg(not(target_arch = "wasm32"))]
        Block::Inspection => kernel::inspect().into_element(),
        Block::Assets => kernel::assets(drafts.kernel).into_element(),
        Block::SaveAssets => kernel::geo_save(drafts.kernel).into_element(),
        Block::RoutingTabs => routing::tabs(drafts.routing).into_element(),
        Block::ModeBanner => routing::mode_banner(use_context().expect("DataStore")).into_element(),
        Block::Rules => routing::rule_list(drafts.routing).into_element(),
        Block::Explain => routing::explain_panel(drafts.routing).into_element(),
        Block::Resolve => routing::resolve_panel(drafts.routing).into_element(),
        Block::DnsServers => routing::dns_servers(drafts.routing).into_element(),
        Block::DnsPresets => routing::dns_presets(drafts.routing).into_element(),
        Block::DnsPolicy => routing::dns_policy(drafts.routing).into_element(),
        Block::DnsHosts => routing::dns_hosts(drafts.routing).into_element(),
        Block::DnsAdvanced => routing::dns_advanced(drafts.routing).into_element(),
        Block::Restore => routing::restore(drafts.routing).into_element(),
        Block::SaveRouting => routing::save_settings(drafts.routing).into_element(),
        Block::DiagnosticTabs => diagnostics::tabs(drafts.diagnostics).into_element(),
        Block::ReportPreview => diagnostics::preview_dialog().into_element(),
        Block::KernelFailure => diagnostics::failure().into_element(),
        Block::ProbeSummary => diagnostics::probe_group().into_element(),
        Block::SessionSummary => diagnostics::session_group(drafts.diagnostics).into_element(),
        Block::SavedSummary => diagnostics::saved_group().into_element(),
        Block::SaveDiagnostics => diagnostics::save_preferences(drafts.diagnostics).into_element(),
        Block::Identity => about::identity().into_element(),
        #[cfg(not(target_arch = "wasm32"))]
        Block::Updates => about::updates().into_element(),
        Block::Project => about::project().into_element(),
        Block::Licenses => about::licenses().into_element(),
        #[cfg(target_arch = "wasm32")]
        Block::Inspection | Block::Updates | Block::UpdateActions => view().hidden().into_element(),
    }
}

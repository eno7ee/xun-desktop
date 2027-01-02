use super::{DataStore, EditSession, Nav, Rc, Toasts, edit_hint, menu, panel, privacy, stage};
use nsh_core::prelude::*;

pub(crate) fn register(registry: &mut Registry) {
    registry
        .register::<stage::ImportNodeButton>()
        .register::<MainTitle>()
        .register::<Notifications>()
        .register::<RecordEntry>()
        .register::<MoreMenu>()
        .register::<AddNode>()
        .register::<PanelToggle>()
        .register::<ConnectionStage>()
        .register::<NodePanel>()
        .register::<PrivacyScreen>()
        .register::<ImportDialog>()
        .register::<QuickSwitch>();
    stage::register(registry);
    privacy::register(registry);
    panel::register(registry);
}

pub(super) fn open_import() -> Rc<dyn Fn()> {
    let editor = use_context::<EditSession>().expect("EditSession");
    Rc::new(move || editor.begin_import())
}

#[component]
pub fn MainTitle() -> impl IntoElement {
    crate::window_chrome::title_bar("XUN Desktop", "console-header")
}

#[component]
pub fn Notifications() -> impl IntoElement {
    use_context::<Toasts>()
        .expect("Toasts")
        .mount_in_toolbar()
        .into_element()
}

#[component]
pub fn RecordEntry() -> impl IntoElement {
    use_context::<Toasts>()
        .expect("Toasts")
        .record_entry()
        .into_element()
}

#[component]
pub fn MoreMenu() -> impl IntoElement {
    let nav = use_context::<Nav>().expect("Nav");
    let data = use_context::<DataStore>().expect("DataStore");
    dynamic(move || menu::more_menu(data.clone(), nav).into_element())
}

#[component]
pub fn AddNode() -> impl IntoElement {
    panel::add_node_button(open_import())
}

#[derive(Debug, Clone, PartialEq, Props)]
pub struct PanelToggleProps {
    pub label: Prop<SharedString>,
}

#[derive(Debug, Clone, PartialEq, Event)]
pub enum PanelToggleEvent {
    Toggle,
}

#[component]
pub fn PanelToggle(props: PanelToggleProps, cx: Scope<PanelToggleEvent>) -> impl IntoElement {
    crate::ui::compact_button(
        move || props.label.get(),
        || true,
        move || cx.emit(PanelToggleEvent::Toggle),
    )
}

#[derive(Debug, Clone, PartialEq, Props)]
pub struct StageProps {
    pub split: Prop<bool>,
    pub first_node: Prop<Option<Slot>>,
    pub unselected: Prop<Option<Slot>>,
    pub missing: Prop<Option<Slot>>,
    pub controls: Prop<Option<Slot>>,
    pub profile: Prop<Option<Slot>>,
    pub choices: Prop<Option<Slot>>,
}

#[component]
pub fn ConnectionStage(props: StageProps) -> impl IntoElement {
    let split = props.split;
    provide_context(props);
    let stats_open = use_context::<super::PortDisclosure>()
        .expect("PortDisclosure")
        .0;
    stage::stage(stats_open, computed(move || split.get()))
}

#[derive(Debug, Clone, PartialEq, Props)]
pub struct ContentProps {
    pub children: Prop<Children>,
}

#[component]
pub fn NodePanel(props: ContentProps) -> impl IntoElement {
    panel::mount();
    panel::surface().child(props.children)
}

#[component]
pub fn PrivacyScreen(props: ContentProps) -> impl IntoElement {
    privacy::frame(privacy::content().child(props.children))
}

#[component]
pub fn ImportDialog(props: crate::import_dialog::ImportSlots) -> impl IntoElement {
    provide_context(props);
    let editor = use_context::<EditSession>().expect("EditSession");
    crate::import_dialog::import_dialog(editor, edit_hint(editor))
}

#[component]
pub fn QuickSwitch() -> impl IntoElement {
    crate::quick_switch::hub(open_import())
}

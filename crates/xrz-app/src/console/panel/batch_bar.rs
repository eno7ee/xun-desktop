use std::rc::Rc;

use nsh_core::prelude::*;
use nsh_ui::{IconName, ScopeTokens, SelectionBarActionVariant, SelectionBarPlacement, Size};
use xrz_model::Node;

use crate::data::DataStore;
use crate::ui::node_row::BatchSelection;
use crate::ui::{Toasts, keyboard_focus};

pub(super) fn batch_bar(
    data: DataStore,
    filtered: Memo<Rc<Vec<Node>>>,
    batch: BatchSelection,
    render: Option<Renderer<super::batch_delete::DeleteSummary>>,
) -> impl IntoElement {
    let toasts = use_context::<Toasts>().expect("Toasts context 由 App 提供");
    let count = computed(move || batch.count());
    let all_selected = computed(move || filtered.with(|rows| batch.all_selected(rows)));
    let export_data = data.clone();
    let export_toasts = toasts.clone();
    let confirm = signal(false);
    let height = signal(40_f32);
    let bar = nsh_ui::selection_bar()
        .placement(SelectionBarPlacement::Container)
        .open(Some(true))
        .count(move || count.get() as u32)
        .size(Size::Sm)
        .on_clear(move || batch.clear())
        .clear_class("focus-visible:bg-focus-fill")
        .on_inset_change(move |inset: &f32| height.set(*inset))
        .child(
            nsh_ui::selection_bar_action()
                .label(move || {
                    if all_selected.get() {
                        "清空选择"
                    } else {
                        "全选"
                    }
                })
                .test_id("batch-select-all")
                .disabled(move || filtered.with(|rows| rows.is_empty()))
                .focus_visible(keyboard_focus)
                .on_press(move |_: &nsh_ui::PressEvent| {
                    filtered.with(|rows| batch.toggle_all(rows))
                }),
        )
        .child(nsh_ui::selection_bar_separator())
        .child(
            nsh_ui::selection_bar_action()
                .icon(IconName::Download)
                .label("导出…")
                .test_id("batch-export")
                .disabled(move || count.get() == 0)
                .focus_visible(keyboard_focus)
                .on_press(move |_: &nsh_ui::PressEvent| {
                    super::export_batch(&export_toasts, &export_data, &batch.selected_ids())
                }),
        )
        .child(
            nsh_ui::selection_bar_action()
                .icon(IconName::Trash2)
                .label("删除…")
                .test_id("batch-delete")
                .variant(SelectionBarActionVariant::Destructive)
                .disabled(move || count.get() == 0)
                .focus_visible(keyboard_focus)
                .on_press(move |_: &nsh_ui::PressEvent| confirm.set(true)),
        );
    view()
        .test_id("batch-bar")
        .flex_shrink_0()
        .pb_2()
        .child(
            nsh_ui::theme_scope()
                .tokens(
                    ScopeTokens::new()
                        .set("selection-bar-offset", 0)
                        .set("selection-bar-padding", 3)
                        .set("selection-bar-shadow", 0)
                        .set("ring-width", 0),
                )
                .h(move || px(height.get()))
                .child(bar),
        )
        .child(super::batch_delete::dialog(
            confirm, data, filtered, batch, toasts, render,
        ))
}

use nsh_core::prelude::*;

pub(crate) fn compact_pager(
    label: &'static str,
    page: Signal<usize>,
    total_pages: impl Fn() -> usize + 'static,
) -> nsh_ui::PaginationElement {
    let pages = computed(move || total_pages().clamp(1, u32::MAX as usize));
    nsh_ui::pagination()
        .compact(true)
        .size(nsh_ui::Size::Sm)
        .page(move || (page.get().min(pages.get() - 1) + 1) as u32)
        .total_pages(move || pages.get() as u32)
        .accessibility_label(label)
        .previous_accessibility_label("上一页")
        .next_accessibility_label("下一页")
        .justify_start()
        .gap_2()
        .flex_wrap()
        .item_class("bg-action-fill text-foreground hover:bg-action-hover focus-visible:bg-focus-fill focus-visible:ring-0 focus-visible:inset-ring-0")
        .item_style(|s| s.h_8().rounded(|| px(super::radius_tile())))
        .on_change(move |next: &u32| {
            page.set((next.saturating_sub(1) as usize).min(pages.get_untracked() - 1));
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::{assert_no_focus_decoration, desktop, observe_style};

    #[component]
    fn PagerFixture() -> impl IntoElement {
        nsh_core::element::set_tokens(crate::app_tokens(None).unwrap().0);
        let page = signal(0usize);
        view()
            .items_start()
            .child(
                compact_pager("测试分页", page, || 10)
                    .child(text(move || format!("第 {} / 10 页", page.get() + 1))),
            )
            .child(text(move || format!("page:{}", page.get())))
    }

    #[test]
    fn compact_pager_reports_controlled_changes_with_focus_fill() -> Result<(), String> {
        let mut app = desktop::<PagerFixture>();
        let nav = "role:navigation[测试分页]";
        let prev = format!("{nav} >> role:button[上一页]");
        let next = format!("{nav} >> role:button[下一页]");
        app.wait_for(nav)?;
        assert!(!app.screen().enabled(&prev)?);
        assert!(app.screen().enabled(&next)?);
        assert_eq!(app.screen().count("text:第 1 / 10 页")?, 1);
        let rest = app.screen().view_style(&next)?.unwrap();
        let next_id = app.screen().id(&next)?;
        let next_style = observe_style(&mut app, next_id);
        app.press_key("tab")?;
        let focused = app.screen().view_style(&next)?.unwrap();
        assert_ne!(focused.background_color, rest.background_color);
        let next_style_value = next_style();
        assert_no_focus_decoration(next_style_value);
        assert_eq!(focused.border_widths, [px(0.); 4]);
        app.press_key("enter")?;
        app.wait_for("text:page:1")?;
        assert_eq!(app.screen().count("text:第 2 / 10 页")?, 1);
        assert!(app.screen().enabled(&prev)?);
        app.press_key("space")?;
        app.wait_for("text:page:2")?;
        assert_eq!(app.screen().count("text:第 3 / 10 页")?, 1);
        Ok(())
    }

    #[test]
    fn compact_pager_disables_next_on_the_last_page_and_has_no_page_numbers() -> Result<(), String>
    {
        let mut app = desktop::<PagerFixture>();
        let nav = "role:navigation[测试分页]";
        let next = format!("{nav} >> role:button[下一页]");
        app.wait_for(nav)?;
        assert_eq!(app.screen().count("text:1")?, 0);
        for _ in 0..9 {
            app.press(&next)?;
        }
        app.wait_for("text:page:9")?;
        assert!(!app.screen().enabled(&next)?);
        assert_eq!(app.screen().count("text:第 10 / 10 页")?, 1);
        Ok(())
    }

    #[test]
    fn compact_pager_uses_zh_names_and_disables_previous_at_start() -> Result<(), String> {
        let mut app = desktop::<PagerFixture>();
        let nav = "role:navigation[测试分页]";
        let prev = format!("{nav} >> role:button[上一页]");
        let next = format!("{nav} >> role:button[下一页]");
        app.wait_for(nav)?;
        assert!(app.screen().matches(&prev)?);
        assert!(app.screen().matches(&next)?);
        app.press(&next)?;
        app.wait_for("text:page:1")?;
        assert!(app.screen().enabled(&prev)?);
        app.press(&prev)?;
        app.wait_for("text:page:0")?;
        assert!(!app.screen().enabled(&prev)?);
        assert_eq!(app.screen().count("text:第 1 / 10 页")?, 1);
        Ok(())
    }
}

//! The rows of the launcher's result list.

use std::sync::Arc;

use gpui_kit::base::{TestSupportExt as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::crisp_image;
use crate::search::SearchItem;
use crate::theme::ActiveTheme;

/// The icon's width and height. `apps` looks icons up for this size.
pub const ICON_SIZE: Rems = Rems(1.5);

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// One result: the item's icon, title and subtitle, and its kind when the
/// list mixes kinds.
///
/// Rows never take focus: the search field keeps it, and the owner moves the
/// selection from the keyboard.
#[derive(IntoElement)]
pub struct ResultRow {
    item: Arc<SearchItem>,
    selected: bool,
    shows_kind: bool,
    on_click: Option<ClickHandler>,
}

impl ResultRow {
    pub fn new(item: Arc<SearchItem>) -> Self {
        Self {
            item,
            selected: false,
            shows_kind: false,
            on_click: None,
        }
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Names the item's kind at the end of the row.
    pub fn shows_kind(mut self, shows_kind: bool) -> Self {
        self.shows_kind = shows_kind;
        self
    }

    pub fn on_click(
        mut self,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(on_click));
        self
    }
}

impl RenderOnce for ResultRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let item = &self.item;
        let muted_foreground = theme.muted_foreground;
        let item_hover = theme.item_hover;

        let fallback_icon = item.kind().fallback_icon();
        let symbol = move || {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_lg()
                .text_color(muted_foreground)
                .child(fallback_icon)
                .into_any_element()
        };
        let icon = match item.icon() {
            Some(path) => crisp_image(path.clone(), ICON_SIZE)
                .with_fallback(symbol)
                .into_any_element(),
            None => symbol(),
        };

        h_flex()
            .id(item.id())
            .role(Role::ListBoxOption)
            .aria_label(item.title().clone())
            .aria_selected(self.selected)
            .size_full()
            .gap_3()
            .px_2()
            .rounded(theme.item_radius)
            .text_sm()
            .map(|row| {
                if self.selected {
                    row.bg(theme.item_selected)
                } else {
                    row.hover(|style| style.bg(item_hover))
                }
            })
            .child(div().flex_shrink_0().size(ICON_SIZE).child(icon))
            .child(
                div()
                    .flex_shrink_0()
                    .max_w_3_4()
                    .truncate()
                    .text_color(theme.foreground)
                    .child(item.title().clone()),
            )
            .when_some(item.subtitle(), |row, subtitle| {
                row.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(muted_foreground)
                        .child(subtitle.clone()),
                )
            })
            .child(div().flex_1())
            .when(self.shows_kind, |row| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(muted_foreground)
                        .child(item.kind().label()),
                )
            })
            .when_some(self.on_click, |row, on_click| row.on_click(on_click))
            .test_support()
    }
}

/// Titles a section of the result list.
#[derive(IntoElement)]
pub struct ResultSectionHeader {
    title: SharedString,
}

impl ResultSectionHeader {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
        }
    }
}

impl RenderOnce for ResultSectionHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // Sits on the bottom of its row, so the gap above it separates sections.
        h_flex()
            .size_full()
            .items_end()
            .px_2()
            .pb_1()
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(cx.theme().muted_foreground)
            .child(self.title)
    }
}

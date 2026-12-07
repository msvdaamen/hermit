//! What an item's row shows in the launcher's result list.

use std::sync::Arc;

use gpui_kit::base::{TestSupportExt as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use hermit_ui::theme::ActiveTheme;

use super::SearchItem;
use crate::crisp_image::crisp_image;

/// The icon's width and height. `apps` looks icons up for this size.
pub const ICON_SIZE: Rems = Rems(1.5);

/// The item's icon, title and subtitle, and its kind when the list mixes
/// kinds.
#[derive(IntoElement)]
pub struct ItemContent {
    item: Arc<SearchItem>,
    shows_kind: bool,
}

impl ItemContent {
    pub fn new(item: Arc<SearchItem>) -> Self {
        Self {
            item,
            shows_kind: false,
        }
    }

    /// Names the item's kind at the end of the row.
    pub fn shows_kind(mut self, shows_kind: bool) -> Self {
        self.shows_kind = shows_kind;
        self
    }
}

impl RenderOnce for ItemContent {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let item = &self.item;
        let muted_foreground = theme.muted_foreground;

        let fallback_icon = item.symbol();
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
            .size_full()
            .gap_3()
            .px_2()
            .text_sm()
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
                        .id("kind")
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(muted_foreground)
                        .child(item.kind().label())
                        .test_support(),
                )
            })
    }
}

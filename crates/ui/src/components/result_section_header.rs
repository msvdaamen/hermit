//! The title over a section of the launcher's result list.

use gpui_kit::base::h_flex;
use gpui_kit::*;

use crate::theme::ActiveTheme;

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

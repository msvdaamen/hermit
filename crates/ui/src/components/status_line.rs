//! The line along the bottom of a page.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::ActiveTheme;

/// Says, below what a page shows, what that is or what the user can do with it.
#[derive(IntoElement)]
pub struct StatusLine {
    id: ElementId,
    text: SharedString,
    action: Option<AnyElement>,
}

impl StatusLine {
    pub fn new(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            action: None,
        }
    }

    /// Adds a button at the end, for something the user can do with all that
    /// the page shows.
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }
}

impl RenderOnce for StatusLine {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let text = div()
            .id(self.id)
            .role(Role::Status)
            .aria_label(self.text.clone())
            .flex_1()
            .min_w_0()
            .child(self.text)
            .test_support();
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_4()
            .px_4()
            .py_2()
            .border_t_1()
            .border_color(theme.border)
            .text_sm()
            .text_color(theme.muted_foreground)
            .child(text)
            .when_some(self.action, |line, action| line.child(action))
    }
}

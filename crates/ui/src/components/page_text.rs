//! What a page in the launcher says about itself: in place of content it does
//! not have, or below content it does.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::ActiveTheme;

/// A message that fills a page without anything else to show: that it is
/// waiting, or why there is nothing.
#[derive(IntoElement)]
pub struct PageMessage {
    id: ElementId,
    message: SharedString,
    focus_handle: Option<FocusHandle>,
}

impl PageMessage {
    pub fn new(id: impl Into<ElementId>, message: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            message: message.into(),
            focus_handle: None,
        }
    }

    /// Takes the page's keyboard focus, so keys such as Escape still work
    /// while there is nothing else to focus.
    pub fn track_focus(mut self, focus_handle: &FocusHandle) -> Self {
        self.focus_handle = Some(focus_handle.clone());
        self
    }
}

impl RenderOnce for PageMessage {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .id(self.id)
            .role(Role::Status)
            .aria_label(self.message.clone())
            .when_some(self.focus_handle, |message, focus_handle| {
                message.track_focus(&focus_handle)
            })
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .px_4()
            .text_center()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(div().max_w(rems(28.)).child(self.message))
            .test_support()
    }
}

/// A line along the bottom of a page: what was done to what it shows.
#[derive(IntoElement)]
pub struct PageStatus {
    id: ElementId,
    status: SharedString,
}

impl PageStatus {
    pub fn new(id: impl Into<ElementId>, status: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            status: status.into(),
        }
    }
}

impl RenderOnce for PageStatus {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .id(self.id)
            .role(Role::Status)
            .aria_label(self.status.clone())
            .flex_shrink_0()
            .px_4()
            .py_2()
            .border_t_1()
            .border_color(theme.border)
            .text_sm()
            .text_color(theme.muted_foreground)
            .child(self.status)
            .test_support()
    }
}

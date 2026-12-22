//! What a page says when it has nothing else to show.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::ActiveTheme;

/// A message in the middle of a page, such as that it is waiting, or why there
/// is nothing to show. It fills the space it is given.
#[derive(IntoElement)]
pub struct Message {
    id: ElementId,
    text: SharedString,
    detail: Option<SharedString>,
    focus_handle: Option<FocusHandle>,
}

impl Message {
    pub fn new(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            detail: None,
            focus_handle: None,
        }
    }

    /// Says more below the message, in smaller text.
    pub fn detail(mut self, detail: Option<SharedString>) -> Self {
        self.detail = detail;
        self
    }

    /// Takes the keys with the owner's focus handle: a page needs focus for
    /// Escape to work.
    pub fn track_focus(mut self, focus_handle: &FocusHandle) -> Self {
        self.focus_handle = Some(focus_handle.clone());
        self
    }
}

impl RenderOnce for Message {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let label = match &self.detail {
            Some(detail) => format!("{} {detail}", self.text).into(),
            None => self.text.clone(),
        };
        div()
            .id(self.id)
            .role(Role::Status)
            .aria_label(label)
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
            .child(
                div()
                    .max_w(rems(28.))
                    .child(self.text)
                    .when_some(self.detail, |message, detail| {
                        message.child(div().pt_2().text_xs().child(detail))
                    }),
            )
            .test_support()
    }
}

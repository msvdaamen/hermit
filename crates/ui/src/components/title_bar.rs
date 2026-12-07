//! The title bar Hermit draws on its ordinary windows, such as settings,
//! where the desktop leaves decorations to the app (GNOME).

use gpui_kit::assets::IconName;
use gpui_kit::base::{Button, h_flex};
use gpui_kit::*;

use crate::theme::ActiveTheme;

/// The window's title and a close button. Dragging the title moves the
/// window. Show it only when the window draws its own decorations.
#[derive(IntoElement)]
pub struct TitleBar {
    title: SharedString,
}

impl TitleBar {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
        }
    }
}

impl RenderOnce for TitleBar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let item_hover = theme.item_hover;
        h_flex()
            .flex_shrink_0()
            .h(rems(2.5))
            .pr_1p5()
            .border_b_1()
            .border_color(theme.border)
            .text_sm()
            .child(
                div()
                    .id("title-bar")
                    .flex_1()
                    .h_full()
                    .flex()
                    .items_center()
                    .px_4()
                    .font_weight(FontWeight::MEDIUM)
                    .child(self.title)
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move()),
            )
            .child(
                Button::new("close")
                    .accessibility_label("Close")
                    .tab_stop(false)
                    .size(rems(1.75))
                    .rounded(theme.item_radius)
                    .text_color(theme.muted_foreground)
                    .hover(move |style| style.bg(item_hover))
                    .child(IconName::Close)
                    .on_click(|_, window, _| window.remove_window()),
            )
    }
}

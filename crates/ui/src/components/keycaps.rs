//! A shortcut shown as the keys to press, one keycap each.

use gpui_kit::base::h_flex;
use gpui_kit::*;

use crate::theme::ActiveTheme;

/// The keys of a shortcut, such as `⌥` `Space`, side by side.
#[derive(IntoElement)]
pub struct Keycaps {
    keys: Vec<SharedString>,
}

impl Keycaps {
    pub fn new(keys: impl IntoIterator<Item = SharedString>) -> Self {
        Self {
            keys: keys.into_iter().collect(),
        }
    }
}

impl RenderOnce for Keycaps {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (fill, radius) = (theme.keycap, theme.control_radius);
        h_flex()
            .flex_shrink_0()
            .gap_1()
            .text_sm()
            .font_weight(FontWeight::MEDIUM)
            .children(self.keys.into_iter().map(move |key| {
                // At least square, so a one-character key does not look thin.
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .min_w(rems(1.75))
                    .h(rems(1.75))
                    .px_1p5()
                    .rounded(radius)
                    .bg(fill)
                    .child(key)
            }))
    }
}

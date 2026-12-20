//! Hermit's scrollbar: a slim thumb along the edge, without a track.

use gpui_kit::base::{Scrollbar, ScrollbarMode};
use gpui_kit::*;

use crate::theme::ActiveTheme;

/// Gives `scrollbar` Hermit's look. It shows whenever there is more than
/// fits, so the length is visible before scrolling.
pub fn styled_scrollbar(scrollbar: Scrollbar, cx: &App) -> Scrollbar {
    let theme = cx.theme();
    let (thumb, thumb_hover) = (theme.scrollbar_thumb, theme.scrollbar_thumb_hover);
    let (width, inset) = (theme.scrollbar_width, theme.scrollbar_inset);
    let radius = width / 2.;
    scrollbar.mode(ScrollbarMode::Always).styles(|styles| {
        styles
            .thumb(|style| style.bg(thumb).width(width).inset(inset).radius(radius))
            .thumb_hover(|style| style.bg(thumb_hover))
            .thumb_active(|style| {
                style
                    .bg(thumb_hover)
                    .width(width)
                    .inset(inset)
                    .radius(radius)
            })
    })
}

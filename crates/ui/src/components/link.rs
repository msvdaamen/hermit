//! A link to a page on the web.

use gpui_kit::base::Link as BaseLink;
use gpui_kit::*;

use crate::theme::ActiveTheme;

/// Text that opens a web page in the browser. For anything Hermit does
/// itself, use a [`Button`](super::Button).
#[derive(IntoElement)]
pub struct Link {
    id: ElementId,
    label: SharedString,
    url: &'static str,
}

impl Link {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        url: &'static str,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            url,
        }
    }
}

impl RenderOnce for Link {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (focus_ring, foreground) = (theme.focus_ring_around(), theme.foreground);
        BaseLink::new(self.id)
            .accessibility_label(self.label.clone())
            .href(self.url)
            .open_with(|url, _, _, cx| cx.open_url(url))
            .rounded(theme.control_radius)
            .text_sm()
            .text_color(theme.muted_foreground)
            .underline()
            .cursor_pointer()
            .hover(move |style| style.text_color(foreground))
            .focus_visible(move |style| style.shadow(focus_ring))
            .child(self.label)
    }
}

//! Hermit's look. Hermit paints every surface itself on gpui-kit's unstyled
//! Base layer, so this is the one place colors and shapes are defined.

use gpui_kit::*;

pub struct Theme {
    /// The launcher surface. Translucent, so the blurred desktop shows through.
    pub background: Hsla,
    /// The surface of an ordinary window, such as settings. Opaque, because
    /// not every compositor blurs what is behind a window.
    pub surface: Hsla,
    pub foreground: Hsla,
    /// Secondary text and icons, such as the search field's placeholder.
    pub muted_foreground: Hsla,
    /// Behind selected text; translucent, so the selected glyphs stay legible.
    pub selection: Hsla,
    /// Hairlines between regions.
    pub border: Hsla,
    /// Behind the selected result row.
    pub item_selected: Hsla,
    /// Behind a result row or button under the pointer; fainter than the
    /// selection.
    pub item_hover: Hsla,
    /// The result list's scrollbar thumb, and the same under the pointer or
    /// while dragged.
    pub scrollbar_thumb: Hsla,
    pub scrollbar_thumb_hover: Hsla,
    /// Text that reports a failure, such as an app that would not open.
    pub danger_foreground: Hsla,
    /// The launcher window's corner radius. In pixels, not rems, because the
    /// compositor shapes its blur with it and knows nothing of rem sizes.
    pub window_radius: Pixels,
    /// A result row's corner radius. The window's radius less the list's
    /// inset, so the corners of rows and window stay concentric.
    pub item_radius: Rems,
    /// The scrollbar thumb's width, and its gap from the window edge. In
    /// pixels, like the scrollbar itself. Together they fit inside the list's
    /// side inset, so the thumb never covers a row.
    pub scrollbar_width: Pixels,
    pub scrollbar_inset: Pixels,
}

impl Global for Theme {}

impl Default for Theme {
    fn default() -> Self {
        Self {
            background: hsla(0., 0., 0., 0.5),
            surface: hsla(0., 0., 0.1, 1.),
            foreground: hsla(0., 0., 0.98, 1.),
            muted_foreground: hsla(0., 0., 0.98, 0.55),
            selection: hsla(0., 0., 1., 0.25),
            border: hsla(0., 0., 1., 0.1),
            item_selected: hsla(0., 0., 1., 0.14),
            item_hover: hsla(0., 0., 1., 0.07),
            scrollbar_thumb: hsla(0., 0., 1., 0.22),
            scrollbar_thumb_hover: hsla(0., 0., 1., 0.4),
            danger_foreground: hsla(0., 0.85, 0.72, 1.),
            window_radius: px(16.),
            item_radius: rems(0.5),
            scrollbar_width: px(4.),
            scrollbar_inset: px(2.),
        }
    }
}

pub fn init(cx: &mut App) {
    cx.set_global(Theme::default());
}

/// `cx.theme()` in render code.
pub trait ActiveTheme {
    fn theme(&self) -> &Theme;
}

impl ActiveTheme for App {
    fn theme(&self) -> &Theme {
        self.global::<Theme>()
    }
}

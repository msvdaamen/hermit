//! Hermit's look. Hermit paints every surface itself on gpui-kit's unstyled
//! Base layer, so this is the one place colors and shapes are defined.

use gpui_kit::base::TypographyTokens;
use gpui_kit::*;

#[non_exhaustive]
pub struct Theme {
    /// The launcher's glass. Translucent, so the blurred desktop shows
    /// through, and lighter at the top, as if lit from above. Dark enough that
    /// light text stays legible over a bright desktop.
    pub background: Background,
    /// The surface of an ordinary window, such as settings: the launcher's
    /// glass, nearly opaque, because not every compositor blurs what is
    /// behind a window.
    pub surface: Background,
    /// The light a glass edge catches along its top.
    pub edge_highlight: Hsla,
    /// The fainter light all around a glass edge, and the glow just inside it.
    pub edge_glow: Hsla,
    /// The shade along a glass edge's bottom.
    pub edge_shade: Hsla,
    pub foreground: Hsla,
    /// Secondary text and icons, such as the search field's placeholder.
    pub muted_foreground: Hsla,
    /// Behind selected text; translucent, so the selected glyphs stay legible.
    pub selection: Hsla,
    /// Hairlines between regions.
    pub border: Hsla,
    /// Behind the selected result row. Flat, so the row reads as selected
    /// rather than as another pane of glass.
    pub item_selected: Hsla,
    /// Behind a result row or button under the pointer; fainter than the
    /// selection.
    pub item_hover: Hsla,
    /// The result list's scrollbar thumb, and the same under the pointer or
    /// while dragged.
    pub scrollbar_thumb: Hsla,
    pub scrollbar_thumb_hover: Hsla,
    /// The ring around a control that has keyboard focus.
    pub focus_ring: Hsla,
    /// Between a focus ring and the control it surrounds.
    pub focus_ring_gap: Hsla,
    /// A switch's track when off and when on. On is the light foreground, so
    /// the state reads without an accent color.
    pub switch_track: Hsla,
    pub switch_track_checked: Hsla,
    /// A switch's thumb when off and when on: dark on the light track.
    pub switch_thumb: Hsla,
    pub switch_thumb_checked: Hsla,
    /// Text that reports a failure, such as an app that would not open.
    pub danger_foreground: Hsla,
    /// An ordinary button's fill, and the same under the pointer.
    pub button: Hsla,
    pub button_hover: Hsla,
    /// The fill and text of the one button that commits a step, such as
    /// Continue, and its fill under the pointer. Light on the dark glass,
    /// like a switch that is on, so it stands out without an accent color.
    pub button_primary: Hsla,
    pub button_primary_hover: Hsla,
    pub button_primary_foreground: Hsla,
    /// Behind each key of a shortcut, such as the hotkey's.
    pub keycap: Hsla,
    /// Hermit's violet, from its icon. Spent sparingly, where setup
    /// welcomes the user: its progress, symbols and success badge.
    pub accent: Hsla,
    /// The accent, faint: behind a symbol drawn in the accent.
    pub accent_subtle: Hsla,
    /// The accent's light, glowing behind Hermit's icon in setup.
    pub accent_glow: Hsla,
    /// A group of related content lifted off a window, such as setup's
    /// choices: a faint fill inside a hairline border.
    pub card: Hsla,
    /// A list that opens over a window, such as a select's. Opaque, because the
    /// window's text would show through.
    pub popover: Hsla,
    /// The shade a popover casts on what is below it.
    pub popover_shade: Hsla,
    /// The typeface of code and data, such as JSON, whose characters line up.
    pub mono_font_family: SharedString,
    /// The radius of a button, a field or a keycap: one tier below a row's,
    /// since they are smaller.
    pub control_radius: Rems,
    /// A card's radius: one tier above a row's, since a card holds rows.
    pub card_radius: Rems,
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
            background: linear_gradient(
                180.,
                linear_color_stop(hsla(0., 0., 0.12, 0.62), 0.),
                linear_color_stop(hsla(0., 0., 0.02, 0.68), 1.),
            ),
            surface: linear_gradient(
                180.,
                linear_color_stop(hsla(0., 0., 0.1, 0.92), 0.),
                linear_color_stop(hsla(0., 0., 0.05, 0.95), 1.),
            ),
            edge_highlight: hsla(0., 0., 1., 0.22),
            edge_glow: hsla(0., 0., 1., 0.06),
            edge_shade: hsla(0., 0., 0., 0.25),
            foreground: hsla(0., 0., 0.98, 1.),
            muted_foreground: hsla(0., 0., 0.98, 0.55),
            selection: hsla(0., 0., 1., 0.25),
            border: hsla(0., 0., 1., 0.1),
            item_selected: hsla(0., 0., 1., 0.1),
            item_hover: hsla(0., 0., 1., 0.05),
            scrollbar_thumb: hsla(0., 0., 1., 0.22),
            scrollbar_thumb_hover: hsla(0., 0., 1., 0.4),
            focus_ring: hsla(0., 0., 1., 0.6),
            focus_ring_gap: hsla(0., 0., 0.06, 1.),
            switch_track: hsla(0., 0., 1., 0.16),
            switch_track_checked: hsla(0., 0., 0.98, 1.),
            switch_thumb: hsla(0., 0., 0.98, 1.),
            switch_thumb_checked: hsla(0., 0., 0.08, 1.),
            danger_foreground: hsla(0., 0.85, 0.72, 1.),
            button: hsla(0., 0., 1., 0.1),
            button_hover: hsla(0., 0., 1., 0.16),
            button_primary: hsla(0., 0., 0.98, 1.),
            button_primary_hover: hsla(0., 0., 0.86, 1.),
            button_primary_foreground: hsla(0., 0., 0.08, 1.),
            keycap: hsla(0., 0., 1., 0.12),
            accent: hsla(257. / 360., 0.82, 0.68, 1.),
            accent_subtle: hsla(257. / 360., 0.82, 0.68, 0.16),
            accent_glow: hsla(257. / 360., 0.9, 0.62, 0.6),
            card: hsla(0., 0., 1., 0.04),
            popover: hsla(0., 0., 0.13, 1.),
            popover_shade: hsla(0., 0., 0., 0.5),
            mono_font_family: TypographyTokens::default().mono,
            control_radius: rems(0.375),
            card_radius: rems(0.75),
            window_radius: px(16.),
            item_radius: rems(0.5),
            scrollbar_width: px(4.),
            scrollbar_inset: px(2.),
        }
    }
}

impl Theme {
    /// The rim of a glass surface, drawn inside its bounds: a highlight along
    /// the top, a hairline and a soft glow all around, and shade along the
    /// bottom. Together they give the pane its thickness.
    pub fn glass_edge(&self) -> Vec<BoxShadow> {
        vec![
            BoxShadow::new(px(0.), px(0.), self.edge_glow)
                .blur_radius(px(12.))
                .inset(),
            BoxShadow::new(px(0.), px(0.), self.edge_glow)
                .spread_radius(px(1.))
                .inset(),
            BoxShadow::new(px(0.), px(1.), self.edge_highlight).inset(),
            BoxShadow::new(px(0.), px(-1.), self.edge_shade).inset(),
        ]
    }

    /// A soft light around an element, in the accent: drawn outside its
    /// bounds and blurred far past them, so a small element casts a glow.
    /// In pixels, like other shadows.
    pub fn accent_glow(&self) -> Vec<BoxShadow> {
        vec![
            BoxShadow::new(px(0.), px(0.), self.accent_glow)
                .blur_radius(px(96.))
                .spread_radius(px(20.)),
        ]
    }

    /// The shadow of a surface that opens over a window. In pixels, like other
    /// shadows.
    pub fn popover_shadow(&self) -> Vec<BoxShadow> {
        vec![BoxShadow::new(px(0.), px(8.), self.popover_shade).blur_radius(px(24.))]
    }

    /// The keyboard focus ring of a row-like element, such as a sidebar item,
    /// drawn just inside its bounds so neither the layout nor a clipping
    /// parent cuts it.
    pub fn focus_ring_inside(&self) -> Vec<BoxShadow> {
        vec![
            BoxShadow::new(px(0.), px(0.), self.focus_ring)
                .spread_radius(px(2.))
                .inset(),
        ]
    }

    /// The keyboard focus ring of a small control, such as a switch, drawn
    /// around it with a dark gap, so it stays apart from a light control.
    pub fn focus_ring_around(&self) -> Vec<BoxShadow> {
        vec![
            BoxShadow::new(px(0.), px(0.), self.focus_ring).spread_radius(px(3.)),
            BoxShadow::new(px(0.), px(0.), self.focus_ring_gap).spread_radius(px(1.)),
        ]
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

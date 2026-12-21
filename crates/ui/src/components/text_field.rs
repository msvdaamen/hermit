//! Fields to type a setting into: one line, or several.

use std::rc::Rc;

use gpui_kit::base::input::{
    IndentInline, Input, InputAccessibility, InputEditorStyle, InputState, OutdentInline, Textarea,
    TextareaState,
};
use gpui_kit::base::{Scrollbar, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::styled_scrollbar;
use crate::theme::ActiveTheme;

/// The colors of text that can be typed or selected.
///
/// A state takes them when it is made and not while rendering: Hermit has one
/// theme. If themes become switchable, set them again when the theme changes.
pub(super) fn editor_style(cx: &App) -> InputEditorStyle {
    let theme = cx.theme();
    InputEditorStyle {
        foreground: theme.foreground,
        muted_foreground: theme.muted_foreground,
        selection: theme.selection,
        caret: theme.foreground,
        ..InputEditorStyle::default()
    }
}

/// The frame around a field, with a ring while it has keyboard focus.
fn frame(is_focused: bool, cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .w_full()
        .rounded(theme.control_radius)
        .bg(theme.card)
        .border_1()
        .border_color(theme.border)
        .text_sm()
        .when(is_focused, |frame| frame.shadow(theme.focus_ring_around()))
}

/// A field for one line of text, as wide as it can be.
///
/// The owner keeps the `Entity<InputState>`, made by [`TextField::new_secret_state`],
/// and hears of changes through its `InputEvent`s.
#[derive(IntoElement)]
pub struct TextField {
    state: Entity<InputState>,
}

impl TextField {
    pub fn new(state: &Entity<InputState>) -> Self {
        Self {
            state: state.clone(),
        }
    }

    /// The state of an empty field for a secret, such as a password: what is
    /// typed shows as dots, and cannot be copied. It is named `label` for
    /// assistive technology.
    pub fn new_secret_state(
        label: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<InputState> {
        let style = editor_style(cx);
        cx.new(|cx| {
            let mut state = InputState::new(window, cx).masked(true);
            state.set_editor_style(style);
            state.set_accessibility(
                InputAccessibility::new(Some(Role::PasswordInput)).with_label(Some(label.into())),
            );
            state
        })
    }
}

impl RenderOnce for TextField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let is_focused = self.state.focus_handle(cx).is_focused(window);
        frame(is_focused, cx).child(
            h_flex()
                .h(rems(2.))
                .px_3()
                .child(div().flex_1().min_w_0().child(Input::new(&self.state))),
        )
    }
}

/// A field for several lines of text, as wide as it can be. It scrolls when
/// they do not fit.
///
/// Tab moves on to the next control, as in the other fields of a window, rather
/// than into the text.
///
/// The owner keeps the `Entity<TextareaState>`, made by
/// [`TextArea::new_state`], and hears of changes through its `InputEvent`s.
#[derive(IntoElement)]
pub struct TextArea {
    state: Entity<TextareaState>,
}

impl TextArea {
    pub fn new(state: &Entity<TextareaState>) -> Self {
        Self {
            state: state.clone(),
        }
    }

    /// The state of a field that holds `value` and says `placeholder` when
    /// empty, named `label` for assistive technology.
    pub fn new_state(
        value: impl Into<SharedString>,
        placeholder: impl Into<SharedString>,
        label: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<TextareaState> {
        let style = editor_style(cx);
        // Set on the text rather than around it, so its scrollbar sits at the
        // edge of the field.
        let padding = |rows: f32| rems(rows).to_pixels(window.rem_size());
        let paddings = Edges {
            top: padding(0.375),
            bottom: padding(0.375),
            left: padding(0.75),
            right: padding(0.75),
        };
        cx.new(|cx| {
            let mut state = TextareaState::new(window, cx)
                .placeholder(placeholder)
                .default_value(value);
            state.set_editor_style(style);
            state.set_editor_paddings(paddings);
            // Lines wrap, so there is only ever one to scroll along.
            state.set_scrollbar_renderer(Some(Rc::new(|editor, _, cx| {
                styled_scrollbar(Scrollbar::vertical(&editor), cx).into_any_element()
            })));
            state.set_accessibility(
                InputAccessibility::new(Some(Role::MultilineTextInput))
                    .with_label(Some(label.into())),
            );
            state
        })
    }
}

impl RenderOnce for TextArea {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let is_focused = self.state.focus_handle(cx).is_focused(window);
        frame(is_focused, cx)
            .h(rems(6.))
            .capture_action(|_: &IndentInline, window, cx| {
                cx.stop_propagation();
                window.focus_next(cx);
            })
            .capture_action(|_: &OutdentInline, window, cx| {
                cx.stop_propagation();
                window.focus_prev(cx);
            })
            .child(Textarea::new(&self.state))
    }
}

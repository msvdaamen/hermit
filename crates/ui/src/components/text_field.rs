//! The fields a setting is typed in: one line, or several.

use std::rc::Rc;

use gpui_kit::base::input::{
    IndentInline, InputAccessibility, InputEditorStyle, InputState, OutdentInline, TextareaState,
};
use gpui_kit::base::{InputBase, RoleOverride, Scrollbar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::styled_scrollbar;
use crate::theme::{ActiveTheme, Theme};

/// How many lines a [`TextArea`] shows: it grows with its text from the
/// first to the second, and scrolls beyond that.
const TEXT_AREA_LINES: (usize, usize) = (3, 8);

/// A one-line text field in Hermit's look.
///
/// The owner keeps the text's `Entity<InputState>`, made by
/// [`TextField::new_state`] or [`TextField::new_secret_state`]; this element
/// only presents it.
#[derive(IntoElement)]
pub struct TextField {
    id: ElementId,
    state: Entity<InputState>,
}

impl TextField {
    pub fn new(id: impl Into<ElementId>, state: &Entity<InputState>) -> Self {
        Self {
            id: id.into(),
            state: state.clone(),
        }
    }

    /// The state of a text field. `accessibility_label` names it for
    /// assistive technology, usually like the label beside it.
    pub fn new_state(
        accessibility_label: impl Into<SharedString>,
        placeholder: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<InputState> {
        new_field_state(
            InputAccessibility::new(Some(Role::TextInput))
                .with_label(Some(accessibility_label.into())),
            placeholder.into(),
            window,
            cx,
        )
    }

    /// Like [`TextField::new_state`] for a secret, such as a password: what is
    /// typed shows as dots, and neither the clipboard nor assistive technology
    /// can get it out.
    pub fn new_secret_state(
        accessibility_label: impl Into<SharedString>,
        placeholder: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<InputState> {
        let state = new_field_state(
            InputAccessibility::new(Some(Role::PasswordInput))
                .with_label(Some(accessibility_label.into()))
                .with_value_exposed(false),
            placeholder.into(),
            window,
            cx,
        );
        state.update(cx, |state, cx| state.set_masked(true, window, cx));
        state
    }
}

fn new_field_state(
    accessibility: InputAccessibility,
    placeholder: SharedString,
    window: &mut Window,
    cx: &mut App,
) -> Entity<InputState> {
    let style = editor_style(cx.theme());
    cx.new(|cx| {
        let mut state = InputState::new(window, cx).placeholder(placeholder);
        state.set_editor_style(style);
        state.set_accessibility(accessibility);
        state
    })
}

impl RenderOnce for TextField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let is_focused = self.state.focus_handle(cx).is_focused(window);
        frame(self.id, self.state.entity_id(), is_focused, cx)
            .flex()
            .items_center()
            .h(rems(2.))
            .px_2p5()
            .child(div().flex_1().min_w_0().child(self.state))
    }
}

/// A field for several lines of text, in Hermit's look, that grows with them.
///
/// The owner keeps the text's `Entity<TextareaState>`, made by
/// [`TextArea::new_state`]; this element only presents it. Tab moves on to the
/// next control, as from any other, rather than into the text.
#[derive(IntoElement)]
pub struct TextArea {
    id: ElementId,
    state: Entity<TextareaState>,
}

impl TextArea {
    pub fn new(id: impl Into<ElementId>, state: &Entity<TextareaState>) -> Self {
        Self {
            id: id.into(),
            state: state.clone(),
        }
    }

    /// The state of a text area that starts with `text`. `accessibility_label`
    /// names it for assistive technology, usually like the label beside it.
    pub fn new_state(
        accessibility_label: impl Into<SharedString>,
        placeholder: impl Into<SharedString>,
        text: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<TextareaState> {
        let style = editor_style(cx.theme());
        let accessibility = InputAccessibility::new(Some(Role::MultilineTextInput))
            .with_label(Some(accessibility_label.into()));
        // Set on the text rather than around it, so the text scrolls to the
        // edges and its scrollbar sits there.
        let padding = |rows: f32| rems(rows).to_pixels(window.rem_size());
        let paddings = Edges {
            top: padding(0.375),
            bottom: padding(0.375),
            left: padding(0.625),
            right: padding(0.625),
        };
        let (min, max) = TEXT_AREA_LINES;
        cx.new(|cx| {
            let mut state = TextareaState::new(window, cx)
                .auto_grow(min, max)
                .placeholder(placeholder)
                .default_value(text.into());
            state.set_editor_style(style);
            state.set_editor_paddings(paddings);
            // Lines wrap, so there is only ever one to scroll along.
            state.set_scrollbar_renderer(Some(Rc::new(|editor, _, cx| {
                styled_scrollbar(Scrollbar::vertical(&editor), cx).into_any_element()
            })));
            state.set_accessibility(accessibility);
            state
        })
    }
}

impl RenderOnce for TextArea {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let is_focused = self.state.focus_handle(cx).is_focused(window);
        frame(self.id, self.state.entity_id(), is_focused, cx)
            .capture_action(|_: &IndentInline, window, cx| {
                cx.stop_propagation();
                window.focus_next(cx);
            })
            .capture_action(|_: &OutdentInline, window, cx| {
                cx.stop_propagation();
                window.focus_prev(cx);
            })
            .child(self.state)
    }
}

/// The box around a field, which stands for the `editor` in it: the field's
/// state, to be drawn as it is, for tests to find it by the id of the box.
fn frame(id: ElementId, editor: EntityId, is_focused: bool, cx: &App) -> InputBase {
    let theme = cx.theme();
    let focus_ring = theme.focus_ring_inside();
    InputBase::new(id)
        .semantic_owner(editor)
        // The editor says what it is; a second field around it would confuse.
        .role(RoleOverride::Presentational)
        .w_full()
        .rounded(theme.control_radius)
        .bg(theme.card)
        .border_1()
        .border_color(theme.border)
        .text_sm()
        .text_color(theme.foreground)
        // However it got focus: the user needs to see where they type.
        .when(is_focused, |frame| frame.shadow(focus_ring))
}

/// Hermit's colors for text that is edited. Set once, with the state: Hermit
/// has one theme.
fn editor_style(theme: &Theme) -> InputEditorStyle {
    InputEditorStyle {
        foreground: theme.foreground,
        muted_foreground: theme.muted_foreground,
        selection: theme.selection,
        caret: theme.foreground,
        ..InputEditorStyle::default()
    }
}

//! A text to read and copy from, such as a command's result.

use std::rc::Rc;

use gpui_kit::base::Scrollbar;
use gpui_kit::base::input::{InputAccessibility, InputEditorStyle, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::styled_scrollbar;
use crate::theme::ActiveTheme;

/// A text that fills the space it gets, and scrolls and can be copied from
/// with the keyboard, but not changed.
///
/// The owner keeps the text's `Entity<TextareaState>`, made by
/// [`ReadOnlyText::new_state`], and gives it keyboard focus.
#[derive(IntoElement)]
pub struct ReadOnlyText {
    state: Entity<TextareaState>,
    is_code: bool,
}

impl ReadOnlyText {
    pub fn new(state: &Entity<TextareaState>) -> Self {
        Self {
            state: state.clone(),
            is_code: false,
        }
    }

    /// Shows it in the typeface of code and data.
    pub fn code(mut self) -> Self {
        self.is_code = true;
        self
    }

    /// The state of a text, in Hermit's colors and named `label` for
    /// assistive technology.
    ///
    /// The colors are set here, once, and not while rendering: see
    /// [`CommandInput::new_state`](super::CommandInput::new_state).
    pub fn new_state(
        text: impl Into<SharedString>,
        label: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<TextareaState> {
        let theme = cx.theme();
        let style = InputEditorStyle {
            foreground: theme.foreground,
            muted_foreground: theme.muted_foreground,
            selection: theme.selection,
            caret: theme.foreground,
            ..InputEditorStyle::default()
        };
        // Set on the text rather than around it, so the text scrolls to the
        // edges and its scrollbar sits there.
        let padding = |rows: f32| rems(rows).to_pixels(window.rem_size());
        let paddings = Edges {
            top: padding(0.75),
            bottom: padding(0.75),
            left: padding(1.),
            right: padding(1.),
        };
        cx.new(|cx| {
            let mut state = TextareaState::new(window, cx).default_value(text);
            state.set_readonly(true, cx);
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

impl RenderOnce for ReadOnlyText {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .size_full()
            .text_sm()
            .when(self.is_code, |text| {
                text.font_family(cx.theme().mono_font_family.clone())
            })
            .child(Textarea::new(&self.state))
    }
}

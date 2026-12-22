//! Text a page shows, to read, scroll and copy from.

use std::rc::Rc;

use gpui_kit::base::Scrollbar;
use gpui_kit::base::input::{InputAccessibility, InputEditorStyle, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::styled_scrollbar;
use crate::theme::ActiveTheme;

/// A text that cannot be typed in, but that has a caret, so long text scrolls
/// and can be copied from with the keyboard. It takes the space that is left
/// in a column.
///
/// The owner keeps its state, made by [`ReadOnlyText::new_state`], and gives
/// that focus.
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

    /// Draws the text in the typeface of code, whose characters line up.
    pub fn code(mut self) -> Self {
        self.is_code = true;
        self
    }

    /// The state that shows `text`, named `label` for assistive technology.
    pub fn new_state(
        label: impl Into<SharedString>,
        text: impl Into<SharedString>,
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
        let (label, text) = (label.into(), text.into());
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
                InputAccessibility::new(Some(Role::MultilineTextInput)).with_label(Some(label)),
            );
            state
        })
    }
}

impl RenderOnce for ReadOnlyText {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .flex_1()
            .min_h_0()
            .text_sm()
            .when(self.is_code, |text| {
                text.font_family(cx.theme().mono_font_family.clone())
            })
            .child(Textarea::new(&self.state))
    }
}

//! The launcher's search field: what people type into to find anything.

use gpui_kit::assets::IconName;
use gpui_kit::base::h_flex;
use gpui_kit::base::input::{Input, InputAccessibility, InputEditorStyle, InputState};
use gpui_kit::*;

use crate::theme::ActiveTheme;

/// The search field at the top of the launcher.
///
/// The owner keeps the query's `Entity<InputState>`, made by
/// [`CommandInput::new_state`], so it can read and react to the text; this
/// element only presents it, with a leading search icon.
#[derive(IntoElement)]
pub struct CommandInput {
    state: Entity<InputState>,
}

impl CommandInput {
    pub fn new(state: &Entity<InputState>) -> Self {
        Self {
            state: state.clone(),
        }
    }

    /// The state of a search field, in Hermit's colors and named for
    /// assistive technology.
    ///
    /// The colors are set here, once, and not while rendering: Hermit has one
    /// theme. If themes become switchable, set them again when the theme changes.
    pub fn new_state(
        placeholder: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<InputState> {
        let theme = cx.theme();
        let style = InputEditorStyle {
            foreground: theme.foreground,
            muted_foreground: theme.muted_foreground,
            selection: theme.selection,
            caret: theme.foreground,
            ..InputEditorStyle::default()
        };
        let placeholder = placeholder.into();
        cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder(placeholder.clone());
            state.set_editor_style(style);
            // The placeholder too: it says what can be searched for.
            state.set_accessibility(
                InputAccessibility::new(Some(Role::TextInput))
                    .with_label(Some("Search".into()))
                    .with_placeholder(Some(placeholder)),
            );
            state
        })
    }
}

impl RenderOnce for CommandInput {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted_foreground = cx.theme().muted_foreground;
        h_flex()
            .w_full()
            .gap_2p5()
            .px_4()
            .py_2p5()
            .text_base()
            .child(div().text_color(muted_foreground).child(IconName::Search))
            .child(div().flex_1().child(Input::new(&self.state)))
    }
}

//! The launcher page that shows the text selected in another app.

use std::time::Duration;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::base::input::{InputAccessibility, InputEditorStyle, Textarea, TextareaState};
use gpui_kit::*;

use hermit_search::{Page, PageEvent};
use hermit_ui::theme::ActiveTheme;

use crate::{Reading, read};

/// Reads the selected text and makes the page that shows it, with keyboard
/// focus.
pub(crate) fn open(window: &mut Window, cx: &mut App) -> anyhow::Result<Page> {
    // Never fails: the page itself says when there is no text to show.
    Ok(Page::new(cx.new(|cx| SelectedTextPage::new(window, cx))))
}

/// How long a read may take before the page says it is waiting. Most are
/// done sooner, and a message that only flashes by is in the way.
const PATIENCE: Duration = Duration::from_millis(200);

enum Content {
    /// The other app has not answered yet.
    Reading { is_slow: bool },
    /// Read-only, so long text scrolls and can be copied from with the
    /// keyboard.
    Text(Entity<TextareaState>),
    /// Why there is no text.
    Message(SharedString),
}

struct SelectedTextPage {
    content: Content,
    /// Takes the keys while there is no text to, so Escape still works.
    focus_handle: FocusHandle,
    /// Reads the text, and shows that it takes long if it does. Dropping them
    /// with the page stops them.
    _tasks: [Task<()>; 2],
}

impl SelectedTextPage {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let reading = read(cx);
        let read = cx.spawn_in(window, async move |this, cx| {
            let reading = reading.await;
            // Fails when the page closed meanwhile.
            this.update_in(cx, |this, window, cx| {
                this.content = Self::content(reading, window, cx);
                cx.notify();
            })
            .ok();
        });
        let wait = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PATIENCE).await;
            this.update(cx, |this, cx| {
                if let Content::Reading { is_slow } = &mut this.content {
                    *is_slow = true;
                    cx.notify();
                }
            })
            .ok();
        });
        Self {
            content: Content::Reading { is_slow: false },
            focus_handle,
            _tasks: [read, wait],
        }
    }

    /// What to show for `reading`. Moves focus to the text, if there is any.
    fn content(reading: Reading, window: &mut Window, cx: &mut Context<Self>) -> Content {
        let text = match reading {
            Reading::Text(text) => text,
            Reading::Nothing => {
                return Content::Message(
                    "No selected text found. Select some in another app, then try again.".into(),
                );
            }
            Reading::NotAllowed => {
                return Content::Message(
                    "Hermit may not read text in other apps yet. Allow it in System Settings, \
                     under Privacy & Security → Accessibility, then try again."
                        .into(),
                );
            }
        };
        let theme = cx.theme();
        let style = InputEditorStyle {
            foreground: theme.foreground,
            muted_foreground: theme.muted_foreground,
            selection: theme.selection,
            caret: theme.foreground,
            ..InputEditorStyle::default()
        };
        let text = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx).default_value(text);
            state.set_readonly(true, cx);
            state.set_editor_style(style);
            state.set_accessibility(
                InputAccessibility::new(Some(Role::MultilineTextInput))
                    .with_label(Some("Selected text".into())),
            );
            state
        });
        window.focus(&text.focus_handle(cx), cx);
        Content::Text(text)
    }
}

/// The page only shows the text, so it asks nothing of the launcher: the
/// user leaves it with Escape, which the launcher takes.
impl EventEmitter<PageEvent> for SelectedTextPage {}

impl Render for SelectedTextPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let message: SharedString = match &self.content {
            Content::Text(text) => {
                return div()
                    .size_full()
                    .px_4()
                    .py_3()
                    .text_sm()
                    .child(Textarea::new(text))
                    .into_any_element();
            }
            Content::Reading { is_slow: true } => "Reading the selected text…".into(),
            Content::Reading { is_slow: false } => SharedString::default(),
            Content::Message(message) => message.clone(),
        };
        div()
            .id("no-selected-text")
            .role(Role::Status)
            .aria_label(message.clone())
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .px_4()
            .text_center()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(div().max_w(rems(28.)).child(message))
            .test_support()
            .into_any_element()
    }
}

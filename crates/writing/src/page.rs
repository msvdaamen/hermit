//! The launcher page that has the user's text corrected, shows the result and
//! copies it.

use std::time::Duration;

use gpui_kit::base::input::TextareaState;
use gpui_kit::*;

use hermit_search::{Page, PageEvent};
use hermit_selection::Reading;
use hermit_ui::components::{PageMessage, PageStatus, ReadOnlyText};

use crate::correction;

/// Makes the page, with keyboard focus, and starts on the text.
pub(crate) fn open(window: &mut Window, cx: &mut App) -> Page {
    Page::new(cx.new(|cx| CorrectionPage::new(window, cx)))
}

/// How long the text may take to read before the page says it is waiting. Most
/// is there sooner, and a message that only flashes by is in the way.
const PATIENCE: Duration = Duration::from_millis(200);

/// How much of a text shows while it is still to be corrected.
const PENDING_OPACITY: f32 = 0.5;

/// The user's text, before it is corrected.
struct Original {
    text: String,
    /// Where it came from, as in “the selected text”.
    source: &'static str,
}

enum Content {
    /// Waiting for the app that holds the text.
    Reading { is_slow: bool },
    Text {
        text: Entity<TextareaState>,
        status: SharedString,
        /// Whether this is still the user's own text, which is being
        /// corrected.
        is_pending: bool,
    },
    /// Why there is nothing to show.
    Message(SharedString),
}

struct CorrectionPage {
    content: Content,
    /// Takes the keys while there is no text to, so Escape still works.
    focus_handle: FocusHandle,
    /// Corrects the text, and shows that reading it takes long if it does.
    /// Dropping them with the page stops them, and the AI with them: when the
    /// user goes back, or the launcher closes because it lost focus. Nothing is
    /// copied then.
    _tasks: [Task<()>; 2],
}

impl CorrectionPage {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let work = cx.spawn_in(window, async move |this, cx| {
            // Fails when the page closed meanwhile.
            Self::correct(this, cx).await.ok();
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
            _tasks: [work, wait],
        }
    }

    /// Reads the user's text, has it corrected and shows how that goes.
    async fn correct(this: WeakEntity<Self>, cx: &mut AsyncWindowContext) -> Result<()> {
        let original = match read_text(cx).await? {
            Ok(original) => original,
            Err(message) => {
                return this.update_in(cx, |this, window, cx| {
                    this.show_message(message, window, cx);
                });
            }
        };
        let answer = this.update_in(cx, |this, window, cx| {
            let status = format!("Correcting {}…", original.source);
            this.show_text(&original.text, status, true, window, cx);
            hermit_ai::ask(correction::request(&original.text), cx)
        })?;
        let answer = answer.await;

        this.update_in(cx, |this, window, cx| {
            let answer = match answer {
                Ok(answer) => answer,
                Err(error) => return this.show_message(error.to_string(), window, cx),
            };
            let corrected = correction::fit(answer.text(), &original.text);
            let name = answer.provider().name();
            let source = original.source;
            let status = if corrected == original.text {
                // The clipboard keeps what it has, since there is no need for
                // a copy of what the user has already.
                format!("{name} found nothing to correct in {source}")
            } else {
                cx.write_to_clipboard(ClipboardItem::new_string(corrected.clone()));
                format!("{name} corrected {source}, and the result is copied")
            };
            this.show_text(&corrected, status, false, window, cx);
        })
    }

    fn show_text(
        &mut self,
        text: &str,
        status: String,
        is_pending: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = if is_pending {
            "Text to correct"
        } else {
            "Corrected text"
        };
        let text = ReadOnlyText::new_state(text.to_owned(), label, window, cx);
        window.focus(&text.focus_handle(cx), cx);
        self.content = Content::Text {
            text,
            status: status.into(),
            is_pending,
        };
        cx.notify();
    }

    fn show_message(
        &mut self,
        message: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The text that had focus is gone.
        window.focus(&self.focus_handle, cx);
        self.content = Content::Message(message.into());
        cx.notify();
    }
}

/// Reads the text to correct, or says why there is none, in words for the
/// user. Fails when the launcher closed.
///
/// The selected text comes first, and the clipboard is for when nothing is
/// selected.
async fn read_text(cx: &mut AsyncWindowContext) -> Result<Result<Original, String>> {
    let reading = cx.update(|_, cx| hermit_selection::read(cx))?.await;
    let is_allowed = reading != Reading::NotAllowed;
    let original = match reading {
        Reading::Text(text) => Some(Original {
            text,
            source: "the selected text",
        }),
        Reading::Nothing | Reading::NotAllowed => cx
            .update(|_, cx| cx.read_from_clipboard_async())?
            .await
            .unwrap_or_else(|error| {
                tracing::warn!("could not read the clipboard: {error}");
                None
            })
            .and_then(|item| item.text())
            .filter(|text| !text.trim().is_empty())
            .map(|text| Original {
                text,
                source: "the text on the clipboard",
            }),
    };
    Ok(match original {
        Some(Original { text, source }) if text.chars().count() > correction::MAX_CHARS => {
            Err(format!(
                "Hermit corrects up to 20,000 characters at a time, and {source} is longer. \
                 Select a part of it, then try again."
            ))
        }
        Some(original) => Ok(original),
        None if is_allowed => {
            Err("No text found. Select or copy some in another app, then try again.".to_owned())
        }
        None => Err(
            "Hermit may not read text in other apps yet. Allow it in System Settings, under \
             Privacy & Security → Accessibility, or copy some text, then try again."
                .to_owned(),
        ),
    })
}

/// The page only shows the text, so it asks nothing of the launcher: the
/// user leaves it with Escape, which the launcher takes.
impl EventEmitter<PageEvent> for CorrectionPage {}

impl Render for CorrectionPage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let message: SharedString = match &self.content {
            Content::Text {
                text,
                status,
                is_pending,
            } => {
                let opacity = if *is_pending { PENDING_OPACITY } else { 1. };
                return div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .opacity(opacity)
                            .child(ReadOnlyText::new(text)),
                    )
                    .child(PageStatus::new("correction-status", status.clone()))
                    .into_any_element();
            }
            Content::Reading { is_slow: true } => "Reading the text…".into(),
            Content::Reading { is_slow: false } => SharedString::default(),
            Content::Message(message) => message.clone(),
        };
        PageMessage::new("correction-message", message)
            .track_focus(&self.focus_handle)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AnyWindowHandle, AppContext as _, ClipboardItem, TestAppContext, WindowOptions,
    };
    use hermit_ai::{Error, Provider};
    use hermit_selection::Reading;

    use super::CorrectionPage;
    use crate::correction::MAX_CHARS;

    /// Opens the page with `reading` selected, `copied` on the clipboard and an
    /// AI that gives `answer`, and leaves it where it starts.
    fn open(
        cx: &mut TestAppContext,
        reading: Reading,
        copied: Option<&str>,
        answer: Result<&str, Error>,
    ) -> AnyWindowHandle {
        cx.update(|cx| {
            gpui_kit::init(cx);
            hermit_ui::theme::init(cx);
            hermit_selection::init_for_test(reading, cx);
            hermit_ai::init_for_test(answer.map(str::to_owned), cx);
            if let Some(copied) = copied {
                cx.write_to_clipboard(ClipboardItem::new_string(copied.into()));
            }
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| CorrectionPage::new(window, cx))
            })
            .expect("open a window")
            .0
        })
    }

    /// Waits until the page is done.
    fn finish(cx: &mut TestAppContext, handle: AnyWindowHandle) {
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .unwrap();
    }

    /// What the element with `id` says, if it is there.
    fn label(cx: &mut TestAppContext, handle: AnyWindowHandle, id: &'static str) -> Option<String> {
        cx.update_window(handle, |_, window, _| {
            window
                .try_find(id)
                .and_then(|element| element.label().map(str::to_owned))
        })
        .unwrap()
    }

    fn message(cx: &mut TestAppContext, handle: AnyWindowHandle) -> String {
        label(cx, handle, "correction-message").expect("a message")
    }

    fn clipboard(cx: &mut TestAppContext) -> Option<String> {
        cx.read_from_clipboard().and_then(|item| item.text())
    }

    /// The texts the AI was given.
    fn asked(cx: &mut TestAppContext) -> Vec<String> {
        cx.update(|cx| {
            hermit_ai::requests_for_test(cx)
                .iter()
                .map(|request| request.text().to_owned())
                .collect()
        })
    }

    #[gpui_kit::test]
    fn the_selected_text_is_corrected_shown_and_copied(cx: &mut TestAppContext) {
        let selected = Reading::Text("helo wrld\n".into());
        let page = open(cx, selected, Some("other"), Ok("hello world"));
        finish(cx, page);
        assert_eq!(
            label(cx, page, "correction-status").as_deref(),
            Some("Claude corrected the selected text, and the result is copied")
        );
        assert_eq!(asked(cx), ["helo wrld"]);
        assert_eq!(clipboard(cx).as_deref(), Some("hello world\n"));

        // The text has the keyboard, and shows the result.
        let (select_all, copy) = if cfg!(target_os = "macos") {
            ("cmd-a", "cmd-c")
        } else {
            ("ctrl-a", "ctrl-c")
        };
        cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("other".into())));
        cx.update_window(page, |_, window, cx| {
            window.input("x", cx);
            window.press(select_all, cx);
            window.press(copy, cx);
        })
        .unwrap();
        assert_eq!(clipboard(cx).as_deref(), Some("hello world\n"));
    }

    #[gpui_kit::test]
    fn a_text_without_mistakes_leaves_the_clipboard_alone(cx: &mut TestAppContext) {
        let selected = Reading::Text("hello world\n".into());
        let page = open(cx, selected, Some("other"), Ok("hello world"));
        finish(cx, page);
        assert_eq!(
            label(cx, page, "correction-status").as_deref(),
            Some("Claude found nothing to correct in the selected text")
        );
        assert_eq!(clipboard(cx).as_deref(), Some("other"));
    }

    #[gpui_kit::test]
    fn the_clipboard_is_used_when_nothing_is_selected(cx: &mut TestAppContext) {
        for reading in [Reading::Nothing, Reading::NotAllowed] {
            let page = open(cx, reading, Some("helo"), Ok("hello"));
            finish(cx, page);
            assert_eq!(
                label(cx, page, "correction-status").as_deref(),
                Some("Claude corrected the text on the clipboard, and the result is copied")
            );
            assert_eq!(clipboard(cx).as_deref(), Some("hello"));
        }
    }

    #[gpui_kit::test]
    fn an_ai_that_does_not_answer_is_explained(cx: &mut TestAppContext) {
        let selected = Reading::Text("helo".into());
        let page = open(
            cx,
            selected,
            Some("other"),
            Err(Error::NoKey(Provider::Claude)),
        );
        finish(cx, page);
        assert_eq!(
            message(cx, page),
            Error::NoKey(Provider::Claude).to_string()
        );
        assert_eq!(clipboard(cx).as_deref(), Some("other"));
    }

    #[gpui_kit::test]
    fn nothing_is_asked_without_a_text(cx: &mut TestAppContext) {
        for copied in [None, Some(" \n")] {
            let page = open(cx, Reading::Nothing, copied, Ok("hello"));
            finish(cx, page);
            let message = message(cx, page);
            assert!(message.starts_with("No text found."), "{message}");
            assert!(asked(cx).is_empty());
        }

        cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(String::new())));
        let page = open(cx, Reading::NotAllowed, None, Ok("hello"));
        finish(cx, page);
        let message = message(cx, page);
        assert!(message.contains("Accessibility"), "{message}");
        assert!(asked(cx).is_empty());
    }

    #[gpui_kit::test]
    fn a_text_that_is_too_long_is_not_sent(cx: &mut TestAppContext) {
        let longest = "é".repeat(MAX_CHARS);
        let page = open(cx, Reading::Text(longest.clone()), None, Ok("hello"));
        finish(cx, page);
        assert_eq!(asked(cx).len(), 1);

        let page = open(cx, Reading::Text(longest + "é"), None, Ok("hello"));
        finish(cx, page);
        let message = message(cx, page);
        assert!(message.contains("the selected text is longer"), "{message}");
        assert!(asked(cx).is_empty());
    }

    #[gpui_kit::test]
    fn nothing_is_copied_once_the_page_is_closed(cx: &mut TestAppContext) {
        let selected = Reading::Text("helo".into());
        let page = open(cx, selected, Some("other"), Ok("hello"));
        cx.update_window(page, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
        assert_eq!(clipboard(cx).as_deref(), Some("other"));
    }
}

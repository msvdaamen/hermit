//! The launcher page that formats the user's text, shows the result and
//! copies it.

use std::rc::Rc;
use std::time::Duration;

use gpui_kit::base::input::{InputAccessibility, InputEditorStyle, Textarea, TextareaState};
use gpui_kit::base::{Scrollbar, TestSupportExt as _};
use gpui_kit::*;

use hermit_search::{Page, PageEvent};
use hermit_selection::Reading;
use hermit_ui::components::styled_scrollbar;
use hermit_ui::theme::ActiveTheme;

use crate::Format;

/// Makes the page for `format`, with keyboard focus, and starts on the text.
pub(crate) fn open(format: Format, window: &mut Window, cx: &mut App) -> Page {
    Page::new(cx.new(|cx| FormatPage::new(format, window, cx)))
}

/// How long the text may take before the page says it is waiting. Most is
/// there sooner, and a message that only flashes by is in the way.
const PATIENCE: Duration = Duration::from_millis(200);

/// Where a text came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Origin {
    Selection,
    Clipboard,
}

impl Origin {
    /// The text from here, as the subject of a sentence.
    fn subject(self) -> &'static str {
        match self {
            Self::Selection => "The selected text",
            Self::Clipboard => "The text on the clipboard",
        }
    }

    /// Says what was done with the text from here.
    fn done(self) -> &'static str {
        match self {
            Self::Selection => "Formatted the selected text and copied the result",
            Self::Clipboard => "Formatted the text on the clipboard and copied the result",
        }
    }
}

struct Formatted {
    text: String,
    origin: Origin,
}

enum Content {
    /// Waiting for the app that holds the text.
    Waiting { is_slow: bool },
    Formatted {
        /// Read-only, so long text scrolls and can be copied from with the
        /// keyboard.
        text: Entity<TextareaState>,
        origin: Origin,
    },
    /// Why there is nothing to show.
    Message(SharedString),
}

struct FormatPage {
    content: Content,
    /// Takes the keys while there is no text to, so Escape still works.
    focus_handle: FocusHandle,
    /// Formats the text, and shows that it takes long if it does. Dropping
    /// them with the page stops them, so nothing is copied once it is gone.
    _tasks: [Task<()>; 2],
}

impl FormatPage {
    fn new(format: Format, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let work = cx.spawn_in(window, async move |this, cx| {
            let result = format_users_text(format, cx).await;
            // Fails when the page closed meanwhile.
            this.update_in(cx, |this, window, cx| {
                this.content = match result {
                    Ok(formatted) => Self::copy_and_show(format, formatted, window, cx),
                    Err(message) => Content::Message(message),
                };
                cx.notify();
            })
            .ok();
        });
        let wait = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PATIENCE).await;
            this.update(cx, |this, cx| {
                if let Content::Waiting { is_slow } = &mut this.content {
                    *is_slow = true;
                    cx.notify();
                }
            })
            .ok();
        });
        Self {
            content: Content::Waiting { is_slow: false },
            focus_handle,
            _tasks: [work, wait],
        }
    }

    /// Copies the formatted text, and moves focus to where it is shown.
    fn copy_and_show(
        format: Format,
        formatted: Formatted,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Content {
        cx.write_to_clipboard(ClipboardItem::new_string(formatted.text.clone()));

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
        let text = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx).default_value(formatted.text);
            state.set_readonly(true, cx);
            state.set_editor_style(style);
            state.set_editor_paddings(paddings);
            // Lines wrap, so there is only ever one to scroll along.
            state.set_scrollbar_renderer(Some(Rc::new(|editor, _, cx| {
                styled_scrollbar(Scrollbar::vertical(&editor), cx).into_any_element()
            })));
            state.set_accessibility(
                InputAccessibility::new(Some(Role::MultilineTextInput))
                    .with_label(Some(format!("Formatted {}", format.name).into())),
            );
            state
        });
        window.focus(&text.focus_handle(cx), cx);
        Content::Formatted {
            text,
            origin: formatted.origin,
        }
    }
}

/// Finds the text to format and formats it, or says why it could not, in
/// words for the user.
///
/// The selected text comes first. The clipboard is read only when that does
/// not look like the format: on Wayland a selection outlives its use, so some
/// unrelated text is nearly always still selected.
async fn format_users_text(
    format: Format,
    cx: &mut AsyncWindowContext,
) -> Result<Formatted, SharedString> {
    let name = format.name;
    // Fails when the launcher closed, so no one sees the message.
    let closed = |_| SharedString::default();

    let reading = cx
        .update(|_, cx| hermit_selection::read(cx))
        .map_err(closed)?
        .await;
    let is_allowed = reading != Reading::NotAllowed;
    let selected = match reading {
        Reading::Text(text) => Some(text),
        Reading::Nothing | Reading::NotAllowed => None,
    };

    let is_likely = |text: &Option<String>| text.as_deref().is_some_and(format.is_likely);
    let copied = if is_likely(&selected) {
        None
    } else {
        let item = cx
            .update(|_, cx| cx.read_from_clipboard_async())
            .map_err(closed)?
            .await;
        item.unwrap_or_else(|error| {
            tracing::warn!("could not read the clipboard: {error}");
            None
        })
        .and_then(|item| item.text())
        .filter(|text| !text.trim().is_empty())
    };

    if !is_allowed && !is_likely(&copied) {
        return Err(format!(
            "Hermit may not read text in other apps yet. Allow it in System Settings, under \
             Privacy & Security → Accessibility, or copy some {name}, then try again."
        )
        .into());
    }
    let (text, origin) = match (selected, copied) {
        (_, Some(copied)) if (format.is_likely)(&copied) => (copied, Origin::Clipboard),
        (Some(selected), _) => (selected, Origin::Selection),
        (None, Some(copied)) => (copied, Origin::Clipboard),
        (None, None) => {
            return Err(format!(
                "No text found. Select or copy some {name} in another app, then try again."
            )
            .into());
        }
    };

    // It may be long, so not on the thread that draws.
    cx.background_executor()
        .spawn(async move { (format.format)(&text) })
        .await
        .map(|text| Formatted { text, origin })
        .map_err(|error| format!("{} is not valid {name}: {error}.", origin.subject()).into())
}

/// The page only shows the text, so it asks nothing of the launcher: the
/// user leaves it with Escape, which the launcher takes.
impl EventEmitter<PageEvent> for FormatPage {}

impl Render for FormatPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let message: SharedString = match &self.content {
            Content::Formatted { text, origin } => {
                return div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .text_sm()
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .font_family(theme.mono_font_family.clone())
                            .child(Textarea::new(text)),
                    )
                    .child(
                        div()
                            .id("format-status")
                            .role(Role::Status)
                            .aria_label(origin.done())
                            .flex_shrink_0()
                            .px_4()
                            .py_2()
                            .border_t_1()
                            .border_color(theme.border)
                            .text_color(theme.muted_foreground)
                            .child(origin.done())
                            .test_support(),
                    )
                    .into_any_element();
            }
            Content::Waiting { is_slow: true } => "Reading the text…".into(),
            Content::Waiting { is_slow: false } => SharedString::default(),
            Content::Message(message) => message.clone(),
        };
        div()
            .id("format-message")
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
            .text_color(theme.muted_foreground)
            .child(div().max_w(rems(28.)).child(message))
            .test_support()
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AnyWindowHandle, AppContext as _, ClipboardItem, TestAppContext, WindowOptions,
    };
    use hermit_selection::Reading;

    use super::FormatPage;
    use crate::json;

    const FORMATTED: &str = "{\n  \"a\": 1\n}";
    const SELECTED: &str = "Formatted the selected text and copied the result";
    const COPIED: &str = "Formatted the text on the clipboard and copied the result";

    /// Opens the page for JSON with `reading` selected and `copied` on the
    /// clipboard, and waits until it is done.
    fn open(cx: &mut TestAppContext, reading: Reading, copied: Option<&str>) -> AnyWindowHandle {
        let handle = cx.update(|cx| {
            gpui_kit::init(cx);
            hermit_ui::theme::init(cx);
            hermit_selection::init_for_test(reading, cx);
            if let Some(copied) = copied {
                cx.write_to_clipboard(ClipboardItem::new_string(copied.into()));
            }
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| FormatPage::new(json::FORMAT, window, cx))
            })
            .expect("open a window")
            .0
        });
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .unwrap();
        handle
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

    fn clipboard(cx: &mut TestAppContext) -> Option<String> {
        cx.read_from_clipboard().and_then(|item| item.text())
    }

    #[gpui_kit::test]
    fn selected_json_is_shown_and_copied(cx: &mut TestAppContext) {
        let selected = Reading::Text(r#"{"a":1}"#.into());
        let page = open(cx, selected, Some(r#"{"copied":true}"#));
        assert_eq!(label(cx, page, "format-status").as_deref(), Some(SELECTED));
        assert_eq!(clipboard(cx).as_deref(), Some(FORMATTED));

        // The text has the keyboard, and shows the result: all of it can be
        // copied again, and it cannot be typed over.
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
        assert_eq!(clipboard(cx).as_deref(), Some(FORMATTED));
    }

    #[gpui_kit::test]
    fn the_clipboard_is_used_when_nothing_is_selected(cx: &mut TestAppContext) {
        let page = open(cx, Reading::Nothing, Some(r#"{"a":1}"#));
        assert_eq!(label(cx, page, "format-status").as_deref(), Some(COPIED));
        assert_eq!(clipboard(cx).as_deref(), Some(FORMATTED));
    }

    #[gpui_kit::test]
    fn json_on_the_clipboard_goes_before_other_selected_text(cx: &mut TestAppContext) {
        let page = open(cx, Reading::Text("hello".into()), Some(r#"{"a":1}"#));
        assert_eq!(label(cx, page, "format-status").as_deref(), Some(COPIED));
        assert_eq!(clipboard(cx).as_deref(), Some(FORMATTED));
    }

    #[gpui_kit::test]
    fn mistakes_in_selected_json_are_shown_and_nothing_is_copied(cx: &mut TestAppContext) {
        let copied = r#"{"copied":true}"#;
        let page = open(cx, Reading::Text(r#"{"a":1,}"#.into()), Some(copied));
        assert_eq!(
            label(cx, page, "format-message").as_deref(),
            Some("The selected text is not valid JSON: key must be a string at line 1 column 8.")
        );
        assert_eq!(clipboard(cx).as_deref(), Some(copied));
    }

    #[gpui_kit::test]
    fn the_page_says_when_there_is_no_text(cx: &mut TestAppContext) {
        let page = open(cx, Reading::Nothing, None);
        let message = label(cx, page, "format-message").unwrap();
        assert!(message.starts_with("No text found."), "{message}");

        let page = open(cx, Reading::Nothing, Some(" \n"));
        let message = label(cx, page, "format-message").unwrap();
        assert!(message.starts_with("No text found."), "{message}");
    }

    #[gpui_kit::test]
    fn the_clipboard_works_without_permission_to_read_other_apps(cx: &mut TestAppContext) {
        let page = open(cx, Reading::NotAllowed, Some(r#"{"a":1}"#));
        assert_eq!(label(cx, page, "format-status").as_deref(), Some(COPIED));
    }

    #[gpui_kit::test]
    fn the_page_asks_for_permission_when_it_needs_it(cx: &mut TestAppContext) {
        let page = open(cx, Reading::NotAllowed, Some("hello"));
        let message = label(cx, page, "format-message").unwrap();
        assert!(message.contains("Accessibility"), "{message}");
        assert_eq!(clipboard(cx).as_deref(), Some("hello"));
    }
}

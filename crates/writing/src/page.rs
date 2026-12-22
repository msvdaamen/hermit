//! The launcher page that has the user's text corrected, shows the result, and
//! puts it in place of the text when they press Enter.
//!
//! Text from the clipboard is shown first, and sent only when they press
//! Enter: they may have copied a password, and forgotten.

use std::time::Duration;

use gpui_kit::base::input::TextareaState;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use hermit_ai::Provider;
use hermit_search::{Page, PageEvent};
use hermit_selection::Reading;
use hermit_ui::components::{Button, Message, ReadOnlyText, StatusLine};

use crate::correction::{self, MAX_LENGTH};
use crate::replacing::replace_selection;

/// Makes the page, with keyboard focus, and starts on the text.
pub(crate) fn open(window: &mut Window, cx: &mut App) -> Page {
    Page::new(cx.new(|cx| CorrectionPage::new(window, cx)))
}

/// How long the text may take before the page says it is waiting. Most is
/// there sooner, and a message that only flashes by is in the way.
const PATIENCE: Duration = Duration::from_millis(200);

/// How long to wait for a pressed Enter to be let go. A release can get lost,
/// and the key must not seem dead then. One that is held repeats, which starts
/// the wait over.
const RELEASE_TIMEOUT: Duration = Duration::from_secs(1);

/// The keys that copy the result: those that copy what is selected in it, and
/// Shift.
const COPY_SHORTCUT: &str = if cfg!(target_os = "macos") {
    "⇧⌘C"
} else {
    "Ctrl+Shift+C"
};

/// What the keys do while there is no result, and once there will be none.
const WAITING: &str = "Enter does nothing until the text is corrected. Escape stops and goes back.";
const DONE: &str = "Enter closes Hermit, Escape goes back to the search.";

/// Why the page has the text on the clipboard, when the user may well have
/// selected some.
const NOT_ALLOWED: &str = "To correct selected text, allow Hermit in System Settings, under \
     Privacy & Security → Accessibility.";

/// Where a text came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Origin {
    Selection,
    Clipboard {
        /// Whether Hermit may read what is selected (macOS).
        may_read_selection: bool,
    },
}

impl Origin {
    /// Names the text from here, within a sentence.
    fn name(self) -> &'static str {
        match self {
            Self::Selection => "the selected text",
            Self::Clipboard { .. } => "the text on the clipboard",
        }
    }

    /// What there is to say about why the text is from here.
    fn note(self) -> Option<&'static str> {
        let is_kept_out = Self::Clipboard {
            may_read_selection: false,
        };
        (self == is_kept_out).then_some(NOT_ALLOWED)
    }

    /// Adds the note to `text`, if there is one.
    fn with_note(self, text: String) -> SharedString {
        match self.note() {
            Some(note) => format!("{text} {note}").into(),
            None => text.into(),
        }
    }

    /// Asks whether the text from here may go to `provider`.
    fn question(self, provider: Provider) -> SharedString {
        let provider = provider.name();
        self.with_note(format!(
            "This is {}. Enter sends it to {provider} to correct, Escape goes back without \
             sending it.",
            self.name()
        ))
    }

    /// Says what the page shows, and what the keys do with it.
    fn result(self) -> SharedString {
        let result = match self {
            Self::Selection => {
                "Corrected the selected text. Enter replaces it with this, Escape leaves it as it \
                 is."
            }
            Self::Clipboard { .. } => {
                "Corrected the text on the clipboard. Enter copies this and closes Hermit, Escape \
                 leaves it as it is."
            }
        };
        self.with_note(result.into())
    }

    /// Says why a text from here is not sent.
    fn too_long(self) -> String {
        let (subject, retry) = match self {
            Self::Selection => ("The selected text", "Select"),
            Self::Clipboard { .. } => ("The text on the clipboard", "Copy"),
        };
        let thousands = MAX_LENGTH / 1000;
        format!(
            "{subject} is longer than {thousands},000 characters. Hermit does not send that much \
             at once, because your AI provider charges you for all of it. {retry} a smaller part, \
             then try again."
        )
    }
}

enum Content {
    /// Waiting for the app that holds the text.
    Reading { is_slow: bool },
    /// Waiting for the user to say whether the text may go to the provider.
    Asking {
        /// What is sent. What is shown has other line breaks.
        text: String,
        shown: Entity<TextareaState>,
        origin: Origin,
        provider: Provider,
    },
    /// Waiting for the AI.
    Correcting { provider: Provider, origin: Origin },
    Corrected {
        /// What replaces the text. What is shown has other line breaks.
        text: String,
        shown: Entity<TextareaState>,
        origin: Origin,
    },
    /// Why there is no corrected text.
    Message {
        text: SharedString,
        detail: Option<SharedString>,
    },
}

struct CorrectionPage {
    content: Content,
    /// Takes the keys while there is no text to.
    focus_handle: FocusHandle,
    copy_focus_handle: FocusHandle,
    /// Set from when Enter is pressed until it is let go, or does its work
    /// without that.
    pressed: Option<Task<()>>,
    /// Finds the text, and then has it corrected. Dropping it with the page
    /// stops it, and the request.
    _work: Task<()>,
    /// Shows that reading the text takes long, if it does.
    _wait: Task<()>,
}

impl CorrectionPage {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let work = cx.spawn_in(window, async move |this, cx| {
            // Fails when the page closed meanwhile, so no one is waiting.
            Self::find(&this, cx).await.ok();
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
            copy_focus_handle: cx.focus_handle().tab_stop(true),
            pressed: None,
            _work: work,
            _wait: wait,
        }
    }

    /// Finds the text. Has it corrected when it is selected, and asks first
    /// when it is from the clipboard. Fails when the page is gone.
    async fn find(this: &WeakEntity<Self>, cx: &mut AsyncWindowContext) -> anyhow::Result<()> {
        let found = find_text(cx).await?;
        this.update_in(cx, |this, window, cx| match found {
            Err(message) => this.show_message(message, None, cx),
            Ok((text, origin)) if correction::is_too_long(&text) => {
                this.show_message(origin.too_long(), origin.note().map(Into::into), cx);
            }
            Ok((text, Origin::Selection)) => this.correct(text, Origin::Selection, window, cx),
            Ok((text, origin)) => this.ask(text, origin, window, cx),
        })
    }

    /// Shows the text, and asks whether it may be sent.
    fn ask(&mut self, text: String, origin: Origin, window: &mut Window, cx: &mut Context<Self>) {
        let shown = Self::show_text("Text on the clipboard", &text, window, cx);
        self.content = Content::Asking {
            text,
            shown,
            origin,
            provider: hermit_ai::settings(cx).provider(),
        };
        cx.notify();
    }

    /// Sends the text, and shows what comes of it.
    fn correct(
        &mut self,
        text: String,
        origin: Origin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        self.content = Content::Correcting {
            provider: hermit_ai::settings(cx).provider(),
            origin,
        };
        cx.notify();

        let correcting = correction::correct(text.clone(), cx);
        self._work = cx.spawn_in(window, async move |this, cx| {
            let corrected = correcting.await;
            this.update_in(cx, |this, window, cx| match corrected {
                Ok(corrected) if corrected == text => {
                    let message = format!("There is nothing to correct in {}.", origin.name());
                    this.show_message(message, origin.note().map(Into::into), cx);
                }
                Ok(corrected) => this.show_corrected(corrected, origin, window, cx),
                Err(error) => {
                    let detail = error.detail().map(|detail| detail.to_owned().into());
                    this.show_message(error.to_string(), detail, cx);
                }
            })
            // The page closed meanwhile.
            .ok();
        });
    }

    fn show_message(
        &mut self,
        text: impl Into<SharedString>,
        detail: Option<SharedString>,
        cx: &mut Context<Self>,
    ) {
        let text = text.into();
        self.content = Content::Message { text, detail };
        cx.notify();
    }

    /// Shows the corrected text.
    fn show_corrected(
        &mut self,
        text: String,
        origin: Origin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = Self::show_text("Corrected text", &text, window, cx);
        self.content = Content::Corrected {
            text,
            shown,
            origin,
        };
        cx.notify();
    }

    /// What shows `text`, which gets focus.
    fn show_text(
        label: &'static str,
        text: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<TextareaState> {
        // Carriage returns are not for showing.
        let plain = correction::with_newlines(text);
        let shown = ReadOnlyText::new_state(label, plain, window, cx);
        window.focus(&shown.focus_handle(cx), cx);
        shown
    }

    /// Handles Enter and the shortcut that copies as keys, not as actions,
    /// which do not say whether the key is held: the Enter that ran the
    /// command may still repeat when the answer arrives.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if keystroke.key == "c"
            && modifiers.secondary(cx)
            && modifiers.shift
            && modifiers.number_of_modifiers() == 2
        {
            if matches!(self.content, Content::Corrected { .. }) {
                cx.stop_propagation();
                if !event.is_held {
                    self.copy(cx);
                }
            }
            return;
        }
        // With focus, the button takes Enter itself.
        if keystroke.key != "enter"
            || modifiers.modified()
            || self.copy_focus_handle.is_focused(window)
        {
            return;
        }
        match &self.content {
            Content::Reading { .. } | Content::Correcting { .. } => return,
            Content::Asking { text, origin, .. } => {
                if !event.is_held {
                    let (text, origin) = (text.clone(), *origin);
                    self.correct(text, origin, window, cx);
                }
            }
            Content::Corrected { .. } | Content::Message { .. } => {
                if !event.is_held && self.pressed.is_some() {
                    // Pressed again, so letting go of it got lost.
                    self.finish(cx);
                } else if !event.is_held || self.pressed.is_some() {
                    self.pressed = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(RELEASE_TIMEOUT).await;
                        this.update(cx, Self::finish).ok();
                    }));
                }
            }
        }
        cx.stop_propagation();
    }

    /// Enter does what the status line says once it is let go. Before, it
    /// would go on in the app the user was in, over the selected text.
    fn on_key_up(&mut self, event: &KeyUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "enter" && self.pressed.is_some() {
            cx.stop_propagation();
            self.finish(cx);
        }
    }

    /// Does what Enter is for, and closes Hermit.
    fn finish(&mut self, cx: &mut Context<Self>) {
        self.pressed = None;
        if let Content::Corrected { text, origin, .. } = &self.content {
            match origin {
                Origin::Selection => replace_selection(text.clone(), cx),
                Origin::Clipboard { .. } => return self.copy(cx),
            }
        }
        cx.emit(PageEvent::Close);
    }

    /// Copies the corrected text, and closes Hermit.
    fn copy(&mut self, cx: &mut Context<Self>) {
        if let Content::Corrected { text, .. } = &self.content {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            cx.emit(PageEvent::Close);
        }
    }

    /// Says what the keys do. `None` while the page may not be there long
    /// enough to read it.
    fn status(&self) -> Option<SharedString> {
        match &self.content {
            Content::Reading { is_slow: false } => None,
            Content::Reading { is_slow: true } | Content::Correcting { .. } => Some(WAITING.into()),
            Content::Asking {
                origin, provider, ..
            } => Some(origin.question(*provider)),
            Content::Corrected { origin, .. } => Some(origin.result()),
            Content::Message { .. } => Some(DONE.into()),
        }
    }
}

/// Finds the text to correct: what is selected, or else what is on the
/// clipboard. When there is neither, gives the reason, worded for the user.
/// Fails when the launcher closed.
async fn find_text(
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<Result<(String, Origin), SharedString>> {
    let reading = cx.update(|_, cx| hermit_selection::read(cx))?.await;
    let may_read_selection = match reading {
        Reading::Text(text) => return Ok(Ok((text, Origin::Selection))),
        Reading::Nothing => true,
        Reading::NotAllowed => false,
    };

    let item = cx.update(|_, cx| cx.read_from_clipboard_async())?.await;
    let copied = item
        .unwrap_or_else(|error| {
            tracing::warn!("could not read the clipboard: {error}");
            None
        })
        .and_then(|item| item.text())
        .filter(|text| !text.trim().is_empty());
    Ok(match copied {
        Some(text) => Ok((text, Origin::Clipboard { may_read_selection })),
        None if may_read_selection => {
            Err("No text found. Select or copy some text in another app, then try again.".into())
        }
        None => Err(
            "Hermit may not read text in other apps yet. Allow it in System Settings, under \
             Privacy & Security → Accessibility, or copy some text, then try again."
                .into(),
        ),
    })
}

impl EventEmitter<PageEvent> for CorrectionPage {}

impl Render for CorrectionPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (message, detail) = match &self.content {
            Content::Reading { is_slow: false } => (SharedString::default(), None),
            Content::Reading { is_slow: true } => ("Reading the text…".into(), None),
            Content::Correcting { provider, origin } => (
                format!("{} is correcting {}…", provider.name(), origin.name()).into(),
                origin.note().map(Into::into),
            ),
            Content::Asking { .. } | Content::Corrected { .. } => (SharedString::default(), None),
            Content::Message { text, detail } => (text.clone(), detail.clone()),
        };
        let content = match &self.content {
            Content::Asking { shown, .. } | Content::Corrected { shown, .. } => {
                ReadOnlyText::new(shown).into_any_element()
            }
            _ => div()
                .flex_1()
                .min_h_0()
                .child(
                    Message::new("correction-message", message)
                        .detail(detail)
                        .track_focus(&self.focus_handle),
                )
                .into_any_element(),
        };
        let copy = matches!(self.content, Content::Corrected { .. }).then(|| {
            Button::new("copy-correction", "Copy")
                .shortcut(COPY_SHORTCUT)
                .track_focus(&self.copy_focus_handle)
                .on_click(cx.listener(|this, _, _, cx| this.copy(cx)))
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .on_key_down(cx.listener(Self::on_key_down))
            .on_key_up(cx.listener(Self::on_key_up))
            .child(content)
            .when_some(self.status(), |page, status| {
                let line = StatusLine::new("correction-status", status);
                page.child(match copy {
                    Some(copy) => line.action(copy),
                    None => line,
                })
            })
    }
}

#[cfg(test)]
mod tests;

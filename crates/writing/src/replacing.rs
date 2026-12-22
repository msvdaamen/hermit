//! Puts the corrected text in place of the selected text, and tells the user
//! when that did not work. The launcher has closed by then, so the system
//! shows it.
//!
//! The text is on the clipboard then, rather than behind a button of the
//! notification: Plasma takes the buttons away once the notification leaves
//! the screen, and macOS shows none at all to a user who turned them off.

use gpui_kit::{App, Global, SystemNotification, Task};
use hermit_selection::{Reason, Replacement};

/// Waits for what came of the last replacement. A next one takes its place:
/// the clipboard is then for its text.
struct Outcome {
    _task: Task<()>,
}

impl Global for Outcome {}

/// Replaces the selected text with `text` once the launcher has closed, so
/// close it right after.
pub(crate) fn replace_selection(text: String, cx: &mut App) {
    let replaced = hermit_selection::replace(text, cx);
    let task = cx.spawn(async move |cx| {
        let Replacement::NotReplaced { reason, is_copied } = replaced.await else {
            return;
        };
        let place = if is_copied { COPIED } else { NOT_COPIED };
        let body = match (reason, HOW_TO_ALLOW) {
            (Reason::NotAllowed, Some(how)) => format!("{place} {how}").into(),
            _ => place.into(),
        };
        cx.update(|cx| {
            cx.show_system_notification(SystemNotification {
                tag: "text-not-replaced".into(),
                title: "Could not replace the selected text".into(),
                body,
                actions: Vec::new(),
            });
        });
    });
    cx.set_global(Outcome { _task: task });
}

/// Where the corrected text is.
const COPIED: &str = "The corrected text is on the clipboard, ready to paste.";
const NOT_COPIED: &str = "The corrected text could not be put on the clipboard either. Run the \
     command again to get it.";

/// What to allow so that Hermit can replace the text the next time.
#[cfg(target_os = "macos")]
const HOW_TO_ALLOW: Option<&str> = Some(
    "To let Hermit replace text, allow it in System Settings, under Privacy & Security → \
     Accessibility.",
);
/// The desktop asks again the next time, as it keeps no refusal.
#[cfg(target_os = "linux")]
const HOW_TO_ALLOW: Option<&str> =
    Some("To let Hermit replace text, allow it to control the keyboard when your desktop asks.");
/// Windows has no permission to ask for.
#[cfg(target_os = "windows")]
const HOW_TO_ALLOW: Option<&str> = None;

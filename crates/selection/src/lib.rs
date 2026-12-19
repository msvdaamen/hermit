//! The text selected in other apps: reading it, and the launcher page that
//! shows it.
//!
//! Each platform offers it its own way:
//!
//! - **Linux:** Wayland's primary selection, which is whatever was
//!   selected last: most apps leave it in place when the user deselects it.
//! - **macOS:** the accessibility API, which the user has to allow.
//! - **Windows:** UI Automation.
//!
//! The last two ask the app the text is in, so it has to be known which app
//! that was before the launcher takes focus: see [`note_source`]. No text is
//! read until the user asks for it.

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod platform;

mod page;

use gpui_kit::assets::IconName;
use gpui_kit::{App, Global, Task};
use hermit_search::Command;

/// The launcher's command that shows the text selected in another app, for
/// the app to list among Hermit's commands.
pub const SHOW_SELECTED_TEXT: Command = Command::page(
    "show_selected_text",
    "Selected Text",
    IconName::TextCursorInput,
    page::open,
)
.with_keywords(&["Current Selection", "Highlighted"]);

/// What came of reading the selected text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reading {
    Text(String),
    /// Nothing is selected, or the app does not say what is.
    Nothing,
    /// The user has not allowed Hermit to read from other apps (macOS).
    NotAllowed,
}

impl Reading {
    /// Whitespace alone counts as nothing: there is nothing to see or use.
    fn from_text(text: Option<String>) -> Self {
        match text {
            Some(text) if !text.trim().is_empty() => Self::Text(text),
            _ => Self::Nothing,
        }
    }
}

/// Where the user was before the launcher opened.
#[derive(Default)]
struct Source(Option<platform::Source>);

impl Global for Source {}

/// Stands in for the platform in tests.
#[cfg(any(test, feature = "test-support"))]
struct FakeReading(Reading);

#[cfg(any(test, feature = "test-support"))]
impl Global for FakeReading {}

/// Makes every read give `reading`, without asking the platform.
#[cfg(any(test, feature = "test-support"))]
pub fn init_for_test(reading: Reading, cx: &mut App) {
    cx.set_global(FakeReading(reading));
}

/// Notes which app the user is in. Reads nothing from it yet.
///
/// It has to run right before the launcher opens and takes focus from that
/// app, so the app hands it to the launcher, among what to call then.
pub fn note_source(cx: &mut App) {
    cx.set_global(Source(platform::Source::current()));
}

/// Reads the text selected in the app last [noted](note_source).
///
/// The launcher must have focus by now, as it does when the user runs a
/// command: GNOME tells only the focused app what is selected.
fn read(cx: &App) -> Task<Reading> {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(fake) = cx.try_global::<FakeReading>() {
        let reading = fake.0.clone();
        return cx.background_executor().spawn(async move { reading });
    }
    match cx.try_global::<Source>() {
        Some(Source(Some(source))) => source.read(cx),
        Some(Source(None)) | None => Task::ready(Reading::Nothing),
    }
}

#[cfg(test)]
mod tests {
    use super::Reading;

    #[test]
    fn blank_text_counts_as_nothing() {
        assert_eq!(Reading::from_text(None), Reading::Nothing);
        assert_eq!(Reading::from_text(Some(" \n\t".into())), Reading::Nothing);
        // Text is kept as it was selected, with the space around it.
        assert_eq!(
            Reading::from_text(Some(" a\n".into())),
            Reading::Text(" a\n".into())
        );
    }
}

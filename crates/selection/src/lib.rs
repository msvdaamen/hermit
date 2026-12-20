//! The text selected in other apps, for features to work with: [`read`] gives
//! it. This crate shows nothing itself.
//!
//! Each platform offers it its own way:
//!
//! - **Linux:** Wayland's primary selection, which is whatever was
//!   selected last: most apps leave it in place when the user deselects it.
//! - **macOS:** the accessibility API, which the user has to allow. Releases
//!   are not signed with a Developer ID, so macOS may ask again after an
//!   update. Chrome, its relatives and Electron apps describe a page only once
//!   asked to, which takes a few seconds.
//! - **Windows:** UI Automation. Apps running as administrator cannot be read.
//!
//! The last two ask the app the text is in, so it has to be known which app
//! that was before the launcher takes focus: see [`note_source`]. An app that
//! does not offer its text to assistive technology looks as if nothing were
//! selected.
//!
//! The text is the user's: read it only when they ask for something that needs
//! it, and keep it out of logs and telemetry.

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod platform;

use gpui_kit::{App, Global, Task};

/// What came of reading the selected text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reading {
    Text(String),
    /// Nothing is selected, or the app does not say what is.
    Nothing,
    /// The user has not allowed Hermit to read from other apps (macOS). They
    /// do so in System Settings, under Privacy & Security → Accessibility.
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
/// The launcher must have focus until this is done: GNOME tells only the
/// focused app what is selected. So read from a page in the launcher, which
/// keeps it open, and not from a command that closes it. An app may take
/// seconds to answer, so have the page say that it is waiting.
///
/// Dropping the task gives up on the text.
pub fn read(cx: &App) -> Task<Reading> {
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
    use gpui_kit::TestAppContext;

    use super::{Reading, init_for_test, read};

    #[gpui_kit::test]
    async fn nothing_is_read_before_an_app_was_noted(cx: &mut TestAppContext) {
        assert_eq!(cx.update(|cx| read(cx)).await, Reading::Nothing);
    }

    #[gpui_kit::test]
    async fn a_test_gets_the_reading_it_set_up(cx: &mut TestAppContext) {
        let reading = Reading::Text("Hermit".into());
        cx.update(|cx| init_for_test(reading.clone(), cx));
        assert_eq!(cx.update(|cx| read(cx)).await, reading);
    }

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

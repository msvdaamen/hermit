//! Stands in for the other apps in tests, this crate's and others'.

use std::time::Duration;

use gpui_kit::{App, AsyncApp, BorrowAppContext as _, ClipboardItem, Global};

use crate::replace::{Obstacle, Target};
use crate::{Reading, Reason, Replacement};

struct Fake {
    reading: Reading,
    replacement: Replacement,
    replaced: Vec<String>,
}

impl Global for Fake {}

/// Makes every read give `reading`, without asking the platform, and every
/// replacement succeed, without touching another app. What was replaced starts
/// out empty.
pub fn init_for_test(reading: Reading, cx: &mut App) {
    cx.set_global(Fake {
        reading,
        replacement: Replacement::Replaced,
        replaced: Vec::new(),
    });
}

/// Makes every replacement from now on come out as `replacement`, with the
/// text on the clipboard when that says so. Call [`init_for_test`] first.
pub fn set_replacement_for_test(replacement: Replacement, cx: &mut App) {
    cx.update_global(|fake: &mut Fake, _| fake.replacement = replacement);
}

/// The texts that took the place of the selected text, oldest first. As with a
/// real app, one is here only once every window of Hermit's has lost focus.
pub fn replaced_for_test(cx: &App) -> Vec<String> {
    cx.global::<Fake>().replaced.clone()
}

/// What a read gives, if the test set that up.
pub(crate) fn reading(cx: &App) -> Option<Reading> {
    Some(cx.try_global::<Fake>()?.reading.clone())
}

/// The app to replace the text in, if the test set one up.
pub(crate) fn target(cx: &App) -> Option<FakeTarget> {
    cx.has_global::<Fake>()
        .then_some(FakeTarget { before: None })
}

pub(crate) struct FakeTarget {
    /// What was on the clipboard before the text.
    before: Option<ClipboardItem>,
}

impl Target for FakeTarget {
    async fn prepare(&mut self, cx: &mut AsyncApp) -> Result<(), Obstacle> {
        match cx.update(|cx| cx.global::<Fake>().replacement) {
            Replacement::Replaced => Ok(()),
            Replacement::NotReplaced { reason, .. } => Err(match reason {
                Reason::NotAllowed => Obstacle::NotAllowed,
                Reason::Failed => anyhow::anyhow!("the test wants it to fail").into(),
            }),
        }
    }

    fn is_ready(&mut self) -> bool {
        true
    }

    fn settle_time(&self) -> Duration {
        Duration::ZERO
    }

    async fn selected_text(&mut self, _: &mut AsyncApp) -> Option<String> {
        None
    }

    async fn lend_clipboard(&mut self, text: &str, cx: &mut AsyncApp) -> anyhow::Result<()> {
        cx.update(|cx| {
            self.before = cx.read_from_clipboard();
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        });
        Ok(())
    }

    /// Takes the text from the clipboard, as an app does.
    async fn paste(&mut self, cx: &mut AsyncApp) -> anyhow::Result<()> {
        cx.update(|cx| {
            let text = cx.read_from_clipboard().and_then(|item| item.text());
            cx.update_global(|fake: &mut Fake, _| fake.replaced.extend(text));
        });
        Ok(())
    }

    async fn was_read(&mut self, _: &mut AsyncApp) -> Option<bool> {
        Some(true)
    }

    async fn give_clipboard_back(&mut self, cx: &mut AsyncApp) {
        let before = self.before.take();
        // An item without entries is an empty clipboard.
        let before = before.unwrap_or(ClipboardItem { entries: vec![] });
        cx.update(|cx| cx.write_to_clipboard(before));
    }

    async fn leave_on_clipboard(&mut self, text: &str, cx: &mut AsyncApp) -> bool {
        cx.update(|cx| {
            let is_copied = matches!(
                cx.global::<Fake>().replacement,
                Replacement::NotReplaced {
                    is_copied: true,
                    ..
                }
            );
            if is_copied {
                cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
            }
            is_copied
        })
    }

    async fn finish(self, _: &mut AsyncApp) {}
}

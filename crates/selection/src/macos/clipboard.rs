//! The general pasteboard: putting text on it for a moment, and what was
//! there back.
//!
//! What is on it is the user's and stays out of the log.

use std::time::{Duration, Instant};

use anyhow::Context as _;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{
    NSPasteboard, NSPasteboardContentsOptions, NSPasteboardItem, NSPasteboardWriting,
};
use objc2_foundation::{NSArray, NSData, NSString};

use super::CLIPBOARD_TIMEOUT;

/// How long the app that copied the contents may take over them: some are
/// made only when asked for.
const SAVE_TIMEOUT: Duration = Duration::from_secs(2);

/// Marks of <https://nspasteboard.org>, which clipboard managers go by: one
/// for what only passes through, and one for secrets.
const TRANSIENT: &str = "org.nspasteboard.TransientType";
const CONCEALED: &str = "org.nspasteboard.ConcealedType";

const PLAIN_TEXT: &str = "public.utf8-plain-text";

/// What is on the clipboard for the app to paste.
pub(super) struct Lent {
    /// The state of the clipboard since. Any change makes it another one.
    change_count: isize,
    /// What to put there afterwards. Empty to empty it.
    before: Vec<Item>,
}

/// The data of one copied thing by type, the richest first.
type Item = Vec<(String, Vec<u8>)>;

/// Puts `text` in the place of what is on the clipboard. Waits for the app
/// that copied that, so this is for the background.
pub(super) fn lend(text: &str) -> anyhow::Result<Lent> {
    let started = Instant::now();
    autoreleasepool(|_| {
        let clipboard = NSPasteboard::generalPasteboard();
        let before = save(&clipboard).unwrap_or_else(|error| {
            tracing::info!("the clipboard will be empty after this: {error:#}");
            Vec::new()
        });
        // By now, the replacement has been given up.
        anyhow::ensure!(started.elapsed() < CLIPBOARD_TIMEOUT, "it took too long");
        // The text stays on this device.
        clipboard.prepareForNewContentsWithOptions(NSPasteboardContentsOptions::CurrentHostOnly);
        let item = vec![
            (PLAIN_TEXT.to_owned(), text.as_bytes().to_vec()),
            (TRANSIENT.to_owned(), Vec::new()),
        ];
        write(&clipboard, &[item]).context("macOS did not take the text")?;
        Ok(Lent {
            change_count: clipboard.changeCount(),
            before,
        })
    })
}

impl Lent {
    /// Whether the text is still there.
    pub(super) fn is_there(&self) -> bool {
        NSPasteboard::generalPasteboard().changeCount() == self.change_count
    }

    /// Puts back what was there, unless something else is by now.
    pub(super) fn give_back(self) -> anyhow::Result<()> {
        if !self.is_there() {
            return Ok(());
        }
        autoreleasepool(|_| {
            let clipboard = NSPasteboard::generalPasteboard();
            clipboard.clearContents();
            if self.before.is_empty() {
                return Ok(());
            }
            write(&clipboard, &self.before)
        })
    }
}

/// Everything on the clipboard. Fails when that cannot be kept.
fn save(clipboard: &NSPasteboard) -> anyhow::Result<Vec<Item>> {
    let deadline = Instant::now() + SAVE_TIMEOUT;
    let change_count = clipboard.changeCount();
    let Some(items) = clipboard.pasteboardItems() else {
        return Ok(Vec::new());
    };
    let types: Vec<Vec<String>> = items
        .iter()
        .map(|item| item.types().iter().map(|name| name.to_string()).collect())
        .collect();
    // Before any of it is read. A password manager clears a secret after a
    // while, and would not recognize it any more.
    anyhow::ensure!(
        !types.iter().flatten().any(|name| is_secret(name)),
        "it holds a secret"
    );

    let mut saved = Vec::with_capacity(types.len());
    for (item, types) in items.iter().zip(types) {
        let mut data = Item::with_capacity(types.len());
        for name in types {
            anyhow::ensure!(Instant::now() < deadline, "the app took too long");
            // What the app does not hand over, no other app would get either.
            if let Some(contents) = item.dataForType(&NSString::from_str(&name)) {
                data.push((name, contents.to_vec()));
            }
        }
        anyhow::ensure!(!data.is_empty(), "the app did not hand it over");
        saved.push(data);
    }
    anyhow::ensure!(
        clipboard.changeCount() == change_count,
        "it changed while it was read"
    );
    Ok(saved)
}

fn is_secret(name: &str) -> bool {
    [TRANSIENT, CONCEALED].contains(&name)
}

/// Adds `items` to the clipboard, which must have been emptied.
fn write(clipboard: &NSPasteboard, items: &[Item]) -> anyhow::Result<()> {
    let items: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = items
        .iter()
        .map(|data| {
            let item = NSPasteboardItem::new();
            for (name, contents) in data {
                item.setData_forType(&NSData::with_bytes(contents), &NSString::from_str(name));
            }
            ProtocolObject::from_retained(item)
        })
        .collect();
    let is_written = clipboard.writeObjects(&NSArray::from_retained_slice(&items));
    anyhow::ensure!(is_written, "macOS did not take the contents");
    Ok(())
}

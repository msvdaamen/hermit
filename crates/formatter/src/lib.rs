//! Formats text the user has at hand: what is selected in another app, or
//! else what is on the clipboard. Each [`Format`] has a command that shows the
//! result in the launcher and copies it.
//!
//! JSON is the only format so far. Another one is a module with its
//! [`Format`], and a [`Command`] here that opens a page for it.
//!
//! The text is the user's: it is read only when they run a command, and stays
//! out of logs and telemetry.

mod json;
mod page;

use gpui_kit::assets::IconName;
use hermit_search::Command;

/// Formats JSON, shows it and copies it.
pub const FORMAT_JSON: Command = Command::page(
    "format_json",
    "Format JSON",
    IconName::Braces,
    |window, cx| Ok(page::open(json::FORMAT, window, cx)),
)
.with_keywords(&["Formatter", "Beautify", "Pretty Print", "Indent"]);

/// A kind of text Hermit can format.
#[derive(Clone, Copy)]
struct Format {
    /// Its name, as used in a sentence: `JSON`.
    name: &'static str,
    /// Whether a text seems meant as this format, though it may have
    /// mistakes. Tells a text to format from one that is there by chance.
    is_likely: fn(&str) -> bool,
    /// Formats a text. The error says what is wrong with it, worded for the
    /// user, as the end of a sentence.
    format: fn(&str) -> anyhow::Result<String>,
}

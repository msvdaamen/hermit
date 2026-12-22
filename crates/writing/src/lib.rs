//! Helps the user write: [`FIX_SPELLING_AND_GRAMMAR`] has their AI correct the
//! text selected in another app, or else the text on the clipboard. It shows
//! the result in the launcher, and puts it in place of the selected text once
//! the user presses Enter.
//!
//! The text is the user's: it is read only when they run the command, goes to
//! the AI provider they chose, and stays out of logs and telemetry.

mod correction;
mod page;
mod replacing;

use gpui_kit::assets::IconName;
use hermit_search::Command;

/// Corrects a text, shows it, and replaces the original when the user agrees.
pub const FIX_SPELLING_AND_GRAMMAR: Command = Command::page(
    "fix_spelling_and_grammar",
    "Fix Spelling and Grammar",
    IconName::SpellCheck,
    |window, cx| Ok(page::open(window, cx)),
)
.with_keywords(&["Proofread", "Correct", "Typo", "Punctuation", "AI"]);

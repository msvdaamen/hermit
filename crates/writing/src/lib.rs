//! Improves text the user wrote, with AI: what is selected in another app, or
//! else what is on the clipboard. A command shows the result in the launcher
//! and copies it.
//!
//! Correcting spelling and grammar is the only one so far.
//!
//! The text is the user's: it is read, and sent to their AI provider, only
//! when they run a command, and stays out of logs and telemetry.

mod correction;
mod page;

use gpui_kit::assets::IconName;
use hermit_search::Command;

/// Corrects the spelling and grammar of a text, shows it and copies it.
pub const FIX_SPELLING_AND_GRAMMAR: Command = Command::page(
    "fix_spelling_and_grammar",
    "Fix Spelling and Grammar",
    IconName::SpellCheck,
    |window, cx| Ok(page::open(window, cx)),
)
.with_keywords(&["AI", "Correct", "Proofread", "Typos", "Writing"]);

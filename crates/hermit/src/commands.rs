//! Hermit's own commands, listed in the launcher beside applications.

use gpui_kit::assets::IconName;
use hermit_search::{COMMAND, Command, SearchItem, Source};

/// Every command, in the order the launcher lists them.
pub const ALL: &[Command] = &[SHOW_SELECTED_TEXT, OPEN_SETTINGS];

/// Hermit's commands, which stay the same while it runs.
pub fn source() -> Source {
    Source::fixed(COMMAND, ALL.iter().copied().map(SearchItem::from_command))
}

/// Shows the text selected in another app.
pub const SHOW_SELECTED_TEXT: Command = Command::page(
    "show_selected_text",
    "Selected Text",
    IconName::TextCursorInput,
    hermit_selection::open_page,
)
.with_keywords(&["Current Selection", "Highlighted"]);

/// Opens Hermit's settings window.
pub const OPEN_SETTINGS: Command = Command::new(
    "open_settings",
    // Names Hermit, so it reads apart from the system's own Settings app.
    "Hermit Settings",
    IconName::Settings,
    // Deferred until the launcher, which runs commands, has closed: its
    // overlay holds exclusive keyboard focus, which the new window needs.
    |cx| cx.defer(crate::settings::show),
)
.with_keywords(&["Preferences", "Options", "Configuration"]);

//! Hermit's own commands, listed in the launcher beside applications: the
//! app's own, and any its features offer.

use gpui_kit::assets::IconName;
use hermit_formatter::FORMAT_JSON;
use hermit_search::{COMMAND, Command, SearchItem, Source};
use hermit_writing::FIX_SPELLING_AND_GRAMMAR;

/// Every command, in the order the launcher lists them. Each has an id of
/// its own, whichever crate it comes from.
pub const ALL: &[Command] = &[FIX_SPELLING_AND_GRAMMAR, FORMAT_JSON, OPEN_SETTINGS];

/// Hermit's commands, which stay the same while it runs.
pub fn source() -> Source {
    Source::fixed(COMMAND, ALL.iter().copied().map(SearchItem::from_command))
}

/// Opens Hermit's settings window, which the app holds.
pub const OPEN_SETTINGS: Command = Command::new(
    "open_settings",
    // Names Hermit, so it reads apart from the system's own Settings app.
    "Hermit Settings",
    IconName::Settings,
    // Deferred until the launcher, which runs commands, has closed: its
    // overlay holds exclusive keyboard focus, which the new window needs.
    |cx| {
        cx.defer(crate::settings::show);
        Ok(())
    },
)
.with_keywords(&["Preferences", "Options", "Configuration"]);

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::ALL;

    #[test]
    fn every_command_has_an_id_of_its_own() {
        // The launcher opens an item by its id, and lists only the first of
        // two that share one: the other command would be missing.
        let mut ids = HashSet::new();
        for command in ALL {
            assert!(
                ids.insert(command.id()),
                "two commands have the id {:?}",
                command.id()
            );
        }
    }
}

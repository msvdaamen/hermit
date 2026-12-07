//! Hermit's own commands, listed in the launcher beside applications.

use gpui_kit::assets::IconName;

use hermit_search::Command;

/// Every command, in the order the launcher lists them.
pub const ALL: &[Command] = &[OPEN_SETTINGS];

/// Opens Hermit's settings window.
pub const OPEN_SETTINGS: Command = Command::new(
    "open_settings",
    // Names Hermit, so it reads apart from the system's own Settings app.
    "Hermit Settings",
    IconName::Settings,
    // Deferred until the launcher, which runs commands, has closed: its
    // overlay holds exclusive keyboard focus, which the new window needs.
    |cx| cx.defer(hermit_settings::show),
)
.with_keywords(&["Preferences", "Options", "Configuration"]);

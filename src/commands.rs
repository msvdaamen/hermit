//! Hermit's own commands, listed in the launcher beside applications.

use gpui_kit::App;
use gpui_kit::assets::IconName;

/// Something Hermit itself does when its result is opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// Opens Hermit's settings window.
    OpenSettings,
}

impl Command {
    /// Every command, in the order the launcher lists them.
    pub const ALL: &[Self] = &[Self::OpenSettings];

    /// Identifies the command among the others. Stable across releases.
    pub fn id(self) -> &'static str {
        match self {
            Self::OpenSettings => "open_settings",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            // Names Hermit, so it reads apart from the system's own Settings app.
            Self::OpenSettings => "Hermit Settings",
        }
    }

    /// Other words the command should be found by.
    pub fn keywords(self) -> &'static [&'static str] {
        match self {
            Self::OpenSettings => &["Preferences", "Options", "Configuration"],
        }
    }

    pub fn icon(self) -> IconName {
        match self {
            Self::OpenSettings => IconName::Settings,
        }
    }

    pub fn run(self, cx: &mut App) {
        match self {
            // Deferred until the launcher, which runs commands, has closed: its
            // overlay holds exclusive keyboard focus, which the new window needs.
            Self::OpenSettings => cx.defer(crate::settings::show),
        }
    }
}

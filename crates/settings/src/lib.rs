//! What the user sets up, and the windows where they do it: their
//! [preferences], the [hotkey] that opens the launcher, [starting at
//! login](autostart), the settings window ([`show`]) and the [setup
//! window](onboarding) that opens on the first start.

pub mod autostart;
pub mod hotkey;
pub mod onboarding;
pub mod preferences;
mod window;

pub use window::{init, show};

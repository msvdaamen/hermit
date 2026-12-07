//! Starting Hermit when the user logs in, the way each platform does it:
//!
//! - Linux: an XDG autostart entry in the user's `~/.config/autostart`.
//! - macOS: a launch agent in `~/Library/LaunchAgents`.
//! - Windows: a value under the current user's `Run` registry key, which
//!   Task Manager's Startup apps list shows and can turn off.
//!
//! The system keeps the setting, not Hermit, so it reflects changes made in
//! the system's own settings too. Read it with [`is_enabled`] and change it
//! with [`set_enabled`].

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

use gpui_kit::{App, Global};

/// The setting's label and description where the user turns it on or off,
/// in each platform's words: Windows signs in, the others log in.
#[cfg(target_os = "windows")]
pub const LABEL: &str = "Start at sign-in";
#[cfg(not(target_os = "windows"))]
pub const LABEL: &str = "Start at login";
#[cfg(target_os = "windows")]
pub const DESCRIPTION: &str =
    "Hermit starts in the background when you sign in, ready for the hotkey.";
#[cfg(not(target_os = "windows"))]
pub const DESCRIPTION: &str =
    "Hermit starts in the background when you log in, ready for the hotkey.";

/// Where the setting is kept, as a GPUI global.
enum Autostart {
    System,
    /// Kept in memory, as in tests; `fails` makes every change fail.
    #[cfg(any(test, feature = "test-support"))]
    Fake {
        enabled: bool,
        fails: bool,
    },
}

impl Global for Autostart {}

pub fn init(cx: &mut App) {
    cx.set_global(Autostart::System);
}

/// Keeps the setting in memory instead of the system, starting at `enabled`.
#[cfg(any(test, feature = "test-support"))]
pub fn init_for_test(enabled: bool, fails: bool, cx: &mut App) {
    cx.set_global(Autostart::Fake { enabled, fails });
}

/// Whether Hermit starts when the user logs in.
pub fn is_enabled(cx: &App) -> anyhow::Result<bool> {
    match cx.global::<Autostart>() {
        Autostart::System => system_is_enabled(),
        #[cfg(any(test, feature = "test-support"))]
        Autostart::Fake { enabled, .. } => Ok(*enabled),
    }
}

/// Makes Hermit start when the user logs in, or stops it from doing so.
pub fn set_enabled(enabled: bool, cx: &mut App) -> anyhow::Result<()> {
    match cx.global_mut::<Autostart>() {
        Autostart::System => {
            system_set_enabled(enabled)?;
            tracing::info!(
                "Hermit {} start at login",
                if enabled { "will" } else { "won't" }
            );
            Ok(())
        }
        #[cfg(any(test, feature = "test-support"))]
        Autostart::Fake {
            enabled: current,
            fails,
        } => {
            anyhow::ensure!(!*fails, "the test asked for a failure");
            *current = enabled;
            Ok(())
        }
    }
}

fn system_is_enabled() -> anyhow::Result<bool> {
    #[cfg(target_os = "linux")]
    return linux::is_enabled();
    #[cfg(target_os = "macos")]
    return macos::is_enabled();
    #[cfg(target_os = "windows")]
    return windows::is_enabled();
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    return Ok(false);
}

fn system_set_enabled(enabled: bool) -> anyhow::Result<()> {
    #[cfg(target_os = "linux")]
    return linux::set_enabled(enabled);
    #[cfg(target_os = "macos")]
    return macos::set_enabled(enabled);
    #[cfg(target_os = "windows")]
    return windows::set_enabled(enabled);
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = enabled;
        anyhow::bail!("starting at login is not supported on this platform")
    }
}

//! Hermit's place on the desktop, the way each platform does it: starting at
//! login ([`autostart`]), the [`tray`] icon, running only once
//! ([`single_instance`]), and on Linux the desktop entry that names Hermit to
//! the desktop (`desktop_entry`).

pub mod autostart;
#[cfg(target_os = "linux")]
pub mod desktop_entry;
mod icon;
pub mod single_instance;
pub mod tray;

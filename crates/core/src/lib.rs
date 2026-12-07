//! What every part of Hermit shares: its app id, where it keeps its
//! [files](storage), and on Linux its desktop entry (`desktop_entry`).

#[cfg(target_os = "linux")]
pub mod desktop_entry;
pub mod storage;

/// Reverse-DNS application id, shared by the windows and the desktop portal.
pub const APP_ID: &str = "dev.hermit.Hermit";

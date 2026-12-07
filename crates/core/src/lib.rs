//! What every part of Hermit shares: its app id, its [telemetry], where it
//! keeps its [files](storage), and on Linux its [desktop entry](desktop_entry).

#[cfg(target_os = "linux")]
pub mod desktop_entry;
pub mod storage;
pub mod telemetry;

/// Reverse-DNS application id, shared by the windows and the desktop portal.
pub const APP_ID: &str = "dev.hermit.Hermit";

//! What every part of Hermit shares: its app id and version, where it keeps
//! its [files](storage), and how it logs their [paths](private_path()).

mod private_path;
pub mod storage;

pub use private_path::{PrivatePath, private_path};

/// Reverse-DNS application id, shared by the windows and the desktop portal.
pub const APP_ID: &str = "dev.hermit.Hermit";

/// Hermit's version. The release workflow sets `HERMIT_VERSION` from the release's
/// tag, like `1.2.3` or a nightly's `1.2.4-nightly29853462`; other builds use
/// the workspace's placeholder.
pub const VERSION: &str = match option_env!("HERMIT_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

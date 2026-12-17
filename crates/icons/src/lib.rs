//! Icons, drawn sharp at the size they are shown at.
//!
//! An [`IconSet`] names an icon: the image files it comes in, one per size,
//! or a file whose icon only the system can draw, such as an app bundle
//! (macOS) or a shortcut (Windows). [`crisp_image()`] draws one.

mod crisp_image;
mod icon_set;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod platform;

use std::path::Path;

pub use crate::crisp_image::crisp_image;
pub use crate::icon_set::IconSet;

/// Where every icon is an image file, so there's never one to draw.
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod platform {
    use std::path::Path;

    pub(super) fn draw(_path: &Path, _pixels: u32) -> Option<anyhow::Result<image::RgbaImage>> {
        None
    }
}

/// Draws an icon only the system can draw, such as that of the app bundle
/// (macOS) or shortcut (Windows) an [`IconSet`] names, as a `pixels` square.
/// `None` when `path` is an ordinary image file.
///
/// Blocks on the system, so call it off the main thread.
fn draw_icon(path: &Path, pixels: u32) -> Option<anyhow::Result<image::RgbaImage>> {
    platform::draw(path, pixels)
}

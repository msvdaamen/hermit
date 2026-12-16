//! Icons, drawn sharp at any size.
//!
//! An [`IconSet`] names an icon: image files (PNG or SVG) made for each
//! size, or something whose icon only the system can draw, such as an app
//! bundle (macOS) or a shortcut (Windows). [`crisp_image()`] shows one.

mod crisp_image;
mod icon_set;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

use std::path::Path;

pub use crate::crisp_image::crisp_image;
pub use crate::icon_set::IconSet;

/// Draws an icon only the system can draw, such as an app bundle's (macOS) or
/// a shortcut's (Windows), as a `pixels` square. `None` when `path` is an
/// ordinary image file.
///
/// Blocks on the system, so call it off the main thread.
fn draw_icon(path: &Path, pixels: u32) -> Option<anyhow::Result<image::RgbaImage>> {
    #[cfg(target_os = "macos")]
    return macos::draw(path, pixels);
    #[cfg(target_os = "windows")]
    return windows::draw(path, pixels);
    // Everywhere else an icon is an image file, so there's never one to draw.
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = (path, pixels);
        None
    }
}

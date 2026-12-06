//! One icon in the sizes it comes in.
//!
//! Icon themes draw an icon separately for each size, aligned to that size's
//! pixel grid (Papirus has a 24px and a 48px 1Password logo, not one scaled).
//! Drawing the 48px design at 24px loses that alignment and looks soft, so
//! a set keeps every size found and each display picks its own.
//!
//! On macOS a set holds an app bundle instead, whose icon only the system
//! can draw: show a set with `crisp_image`, never by reading its
//! files directly.

use std::path::Path;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconSet {
    /// Image files (or an app bundle, see above) and the size in device
    /// pixels each was made for, smallest first, without repeated files.
    files: Vec<(u32, Arc<Path>)>,
}

impl IconSet {
    /// A set of one file, drawn at every size.
    #[cfg_attr(
        target_os = "windows",
        expect(dead_code, reason = "Windows doesn't read app icons yet")
    )]
    pub fn single(file: Arc<Path>) -> Self {
        Self {
            files: vec![(0, file)],
        }
    }

    /// A set of files, each with the size in device pixels it was made for.
    /// Returns `None` when there are none.
    #[cfg_attr(
        all(not(target_os = "linux"), not(test)),
        expect(dead_code, reason = "only Linux finds icons in sizes")
    )]
    pub fn new(files: impl IntoIterator<Item = (u32, Arc<Path>)>) -> Option<Self> {
        let mut files: Vec<_> = files.into_iter().collect();
        files.sort_by_key(|(pixels, _)| *pixels);
        // Keep each file at the smallest size it was found for.
        let mut seen = Vec::new();
        files.retain(|(_, file)| {
            let is_new = !seen.contains(file);
            seen.push(file.clone());
            is_new
        });
        (!files.is_empty()).then_some(Self { files })
    }

    /// The file to draw at `pixels`: the smallest made for at least that
    /// size, or the largest there is.
    pub fn for_pixels(&self, pixels: u32) -> &Arc<Path> {
        let (_, file) = self
            .files
            .iter()
            .find(|(size, _)| *size >= pixels)
            .or_else(|| self.files.last())
            .expect("an icon set holds at least one file");
        file
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str) -> Arc<Path> {
        Path::new(path).into()
    }

    #[test]
    fn picks_the_smallest_file_made_for_at_least_the_size() {
        let set = IconSet::new([(48, file("/48.svg")), (24, file("/24.svg"))]).unwrap();
        assert_eq!(set.for_pixels(24), &file("/24.svg"));
        assert_eq!(set.for_pixels(20), &file("/24.svg"));
        assert_eq!(set.for_pixels(36), &file("/48.svg"));
        // Nothing big enough: the largest there is.
        assert_eq!(set.for_pixels(96), &file("/48.svg"));
    }

    #[test]
    fn keeps_a_file_found_for_two_sizes_once() {
        let set = IconSet::new([(24, file("/a.png")), (48, file("/a.png"))]).unwrap();
        assert_eq!(set.files, [(24, file("/a.png"))]);
        assert_eq!(set.for_pixels(48), &file("/a.png"));
    }

    #[test]
    fn an_empty_set_is_none() {
        assert_eq!(IconSet::new([]), None);
    }
}

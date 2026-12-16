//! App icons from the desktop's icon theme, as the freedesktop Icon Theme
//! specification describes it.
//!
//! Themes hold icons as PNG and SVG files, which `crisp_image` draws itself:
//! none needs drawing by the system.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use super::{non_empty_var, trimmed};
use crate::icon_set::IconSet;

/// The size, in logical pixels, a result row draws an icon at:
/// the icon size of the search crate's `ResultRow`, at the default text size.
const ICON_SIZE: u16 = 24;

/// The display scales icons are looked up for: themes draw an icon separately
/// for HiDPI (`24x24@2x`), and the row picks the one for its display.
const DISPLAY_SCALES: [u16; 2] = [1, 2];

/// Every icon here is an image file, so there's never one to draw.
pub(super) fn draw(_path: &Path, _pixels: u32) -> Option<anyhow::Result<image::RgbaImage>> {
    None
}

/// The icon theme the desktop uses, with `hicolor` (every app's fallback)
/// behind it.
pub(super) struct IconTheme {
    name: String,
}

impl IconTheme {
    pub(super) fn current(desktops: &[String]) -> Self {
        let name = if desktops.iter().any(|desktop| desktop == "KDE") {
            // Plasma's default when the user has not picked one.
            Some(kde_icon_theme().unwrap_or_else(|| "breeze".to_owned()))
        } else {
            gnome_icon_theme().or_else(gtk_icon_theme)
        };
        name.map_or_else(Self::hicolor, |name| Self { name })
    }

    /// Only `hicolor`, the theme every app falls back to.
    pub(super) fn hicolor() -> Self {
        Self {
            name: "hicolor".to_owned(),
        }
    }

    /// Resolves an entry's `Icon` key, a theme icon name or an absolute path,
    /// to the files to draw it with on each display scale.
    pub(super) fn find(&self, icon: &str) -> Option<IconSet> {
        let path = Path::new(icon);
        if path.is_absolute() {
            return path.is_file().then(|| IconSet::single(path.into()));
        }
        let icon = theme_icon_name(icon);
        // Stops at the first scale without a file: a lookup hands back the
        // closest size there is, so an icon missing at one size is missing at
        // every size. Looking again would only search every theme again,
        // which is the slow part of a scan, and it is repeated by each one:
        // misses are not remembered, so an icon installed later still shows.
        let files = DISPLAY_SCALES
            .into_iter()
            .map(|scale| {
                let pixels = u32::from(ICON_SIZE * scale);
                self.find_for_scale(icon, scale, pixels)
                    .map(|file| (pixels, file))
            })
            .collect::<Option<Vec<_>>>()?;
        IconSet::new(files)
    }

    /// The file to draw `icon` with at `ICON_SIZE` on a display of `scale`,
    /// `pixels` device pixels wide: the theme's design for that size, unless
    /// it is a bitmap smaller than that (themes without the size hand back the
    /// closest one, which can be smaller). Then a larger one, to scale down.
    fn find_for_scale(&self, icon: &str, scale: u16, pixels: u32) -> Option<Arc<Path>> {
        let lookup = |size: u16, scale: u16| {
            freedesktop_icons::lookup(icon)
                .with_theme(&self.name)
                .with_size(size)
                .with_scale(scale)
                .with_cache()
                .find()
        };
        let designed = lookup(ICON_SIZE, scale)?;
        let is_big_enough =
            |file: &Path| is_vector(file) || bitmap_size(file).is_some_and(|size| size >= pixels);
        if is_big_enough(&designed) {
            return Some(designed.into());
        }
        let larger = u16::try_from(pixels * 2).unwrap_or(u16::MAX);
        let file = lookup(larger, 1)
            .filter(|file| is_big_enough(file))
            .unwrap_or(designed);
        Some(file.into())
    }
}

/// The name to look an `Icon` key up by. Some entries name the image file
/// (`Icon=app.png`) where the spec asks for the icon's name (`app`), and a
/// theme adds the extension itself, so the name as written is never found.
/// Desktops drop these three extensions for the same mistake.
fn theme_icon_name(icon: &str) -> &str {
    [".png", ".svg", ".xpm"]
        .into_iter()
        .find_map(|extension| icon.strip_suffix(extension))
        .filter(|name| !name.is_empty())
        .unwrap_or(icon)
}

fn is_vector(file: &Path) -> bool {
    file.extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("svg") || extension.eq_ignore_ascii_case("svgz")
    })
}

/// The shorter side of a bitmap, read from its header.
fn bitmap_size(file: &Path) -> Option<u32> {
    image::image_dimensions(file)
        .ok()
        .map(|(width, height)| width.min(height))
}

/// The icon theme picked in Plasma's settings.
fn kde_icon_theme() -> Option<String> {
    let kdeglobals = fs::read_to_string(config_home()?.join("kdeglobals")).ok()?;
    ini_value(&kdeglobals, "Icons", "Theme")
}

/// The icon theme in GNOME's settings, which other desktops' settings tools
/// often set too.
///
/// Not `freedesktop_icons::default_theme_gtk`: that returns the theme's
/// display name (`Breeze Dark`), and lookups need its directory (`breeze-dark`).
fn gnome_icon_theme() -> Option<String> {
    let output = Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "icon-theme"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    icon_theme_from_gsettings(&String::from_utf8_lossy(&output.stdout))
}

/// Reads the theme out of `gsettings get` output, a quoted string such as
/// `'breeze-dark'`.
fn icon_theme_from_gsettings(output: &str) -> Option<String> {
    trimmed(output.trim().trim_matches('\'')).map(String::from)
}

/// The icon theme in the GTK settings files, where compositors without a
/// settings daemon (Sway, Hyprland, niri) keep it.
fn gtk_icon_theme() -> Option<String> {
    let config_home = config_home()?;
    ["gtk-4.0", "gtk-3.0"].into_iter().find_map(|gtk| {
        let settings = fs::read_to_string(config_home.join(gtk).join("settings.ini")).ok()?;
        ini_value(&settings, "Settings", "gtk-icon-theme-name")
    })
}

fn config_home() -> Option<PathBuf> {
    non_empty_var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| non_empty_var("HOME").map(|home| PathBuf::from(home).join(".config")))
}

/// Reads `key` from `[group]` of an INI-style file such as `kdeglobals`.
fn ini_value(contents: &str, group: &str, key: &str) -> Option<String> {
    let mut in_group = false;
    for line in contents.lines().map(str::trim) {
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            in_group = name == group;
        } else if in_group
            && let Some((name, value)) = line.split_once('=')
            && name.trim() == key
        {
            return trimmed(value).map(String::from);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_an_icon_up_without_its_file_extension() {
        assert_eq!(theme_icon_name("app.png"), "app");
        assert_eq!(theme_icon_name("app.svg"), "app");
        assert_eq!(theme_icon_name("app.xpm"), "app");
        // Only the last one: the rest is the icon's name.
        assert_eq!(theme_icon_name("app.svg.png"), "app.svg");
    }

    #[test]
    fn keeps_an_icon_name_that_has_no_file_extension() {
        assert_eq!(theme_icon_name("firefox"), "firefox");
        // The dots of an app id are part of the name.
        assert_eq!(theme_icon_name("org.gnome.Nautilus"), "org.gnome.Nautilus");
        assert_eq!(
            theme_icon_name("org.example.png-viewer"),
            "org.example.png-viewer"
        );
        assert_eq!(theme_icon_name(".png"), ".png");
    }

    #[test]
    fn reads_the_icon_theme_from_kdeglobals() {
        let kdeglobals = "[General]\nTheme=ignored\n\n[Icons]\nTheme=Papirus-Dark\n\n[KDE]\n";
        assert_eq!(
            ini_value(kdeglobals, "Icons", "Theme").as_deref(),
            Some("Papirus-Dark")
        );
        assert_eq!(ini_value("[General]\nTheme=x\n", "Icons", "Theme"), None);
    }

    #[test]
    fn reads_the_icon_theme_from_gtk_settings() {
        let settings = "[Settings]\ngtk-theme-name=Breeze\ngtk-icon-theme-name = breeze-dark\n";
        assert_eq!(
            ini_value(settings, "Settings", "gtk-icon-theme-name").as_deref(),
            Some("breeze-dark")
        );
    }

    #[test]
    fn keeps_the_directory_name_gsettings_prints() {
        assert_eq!(
            icon_theme_from_gsettings("'breeze-dark'\n").as_deref(),
            Some("breeze-dark")
        );
        assert_eq!(icon_theme_from_gsettings("''\n"), None);
    }
}

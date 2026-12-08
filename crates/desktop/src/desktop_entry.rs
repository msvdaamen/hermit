//! Hermit's `.desktop` entry, which the hotkey portal needs to identify Hermit.
//!
//! Portals resolve an app id to its desktop entry; without one, registering the
//! app id fails and KDE refuses to bind shortcuts for an anonymous app. Desktops
//! also take a window's icon from the entry its app id names. An installed
//! package ships the entry and icon; a build run from anywhere else writes its own.

use std::path::{Path, PathBuf};
use std::{env, fs};

use anyhow::Context as _;

use hermit_base::private_path;

/// How every entry Hermit writes starts, so it can tell its own from one the user wrote.
const GENERATED_HEADER: &str = "[Desktop Entry]\n\
     Type=Application\n\
     Name=Hermit\n\
     Comment=Keyboard-driven launcher\n\
     Exec=";

/// The icon the generated entry points to. A package installs the same file
/// in the system's icon theme.
const ICON_SVG: &[u8] = include_bytes!("../../../assets/icon.svg");

/// Makes sure the portal finds a desktop entry for Hermit.
///
/// When a package installed one system-wide, that one is used, and an entry Hermit
/// wrote earlier is removed: it would shadow the package's and hide Hermit from
/// app menus. Otherwise this writes `$XDG_DATA_HOME/applications/<APP_ID>.desktop`,
/// pointing at the running executable and at Hermit's icon, which it writes to
/// `$XDG_DATA_HOME/icons`. Files that are up to date are left alone.
pub fn ensure_installed() -> anyhow::Result<()> {
    let data_home = data_home()?;
    let path = data_home.join("applications").join(file_name());
    let icon_path = icon_path(&data_home);
    let existing = fs::read_to_string(&path).ok();

    if let Some(system_entry) = system_entry() {
        if existing.as_deref().is_some_and(is_generated) {
            fs::remove_file(&path).with_context(|| format!("removing {}", private_path(&path)))?;
            tracing::info!(
                "removed {}, since {} is installed",
                private_path(&path),
                private_path(&system_entry)
            );
            // Only the icon Hermit wrote: one the user put there stays.
            if fs::read(&icon_path).is_ok_and(|icon| icon == ICON_SVG) {
                fs::remove_file(&icon_path)
                    .with_context(|| format!("removing {}", private_path(&icon_path)))?;
            }
        }
        return Ok(());
    }

    write_if_changed(&icon_path, ICON_SVG)?;
    let executable = env::current_exe().context("locating the hermit executable")?;
    let contents = generated_contents(&executable.to_string_lossy(), &icon_path.to_string_lossy());
    if write_if_changed(&path, contents.as_bytes())? {
        tracing::info!("installed desktop entry at {}", private_path(&path));
    }
    Ok(())
}

/// Writes `contents` to `path` unless it already holds them. Returns whether
/// it wrote.
fn write_if_changed(path: &Path, contents: &[u8]) -> anyhow::Result<bool> {
    if fs::read(path).is_ok_and(|existing| existing == contents) {
        return Ok(false);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creating {}", private_path(parent)))?;
    }
    fs::write(path, contents).with_context(|| format!("writing {}", private_path(path)))?;
    Ok(true)
}

pub(crate) fn file_name() -> String {
    format!("{}.desktop", hermit_base::APP_ID)
}

/// Where the hicolor theme, which every icon theme falls back to, looks for
/// Hermit's icon in the user's data directory.
fn icon_path(data_home: &Path) -> PathBuf {
    data_home
        .join("icons/hicolor/scalable/apps")
        .join(format!("{}.svg", hermit_base::APP_ID))
}

/// `icon` is an absolute path, which desktops read without searching (and
/// caching) icon themes.
fn generated_contents(executable: &str, icon: &str) -> String {
    format!(
        "{GENERATED_HEADER}{}\nIcon={}\nNoDisplay=true\n",
        quote_exec_argument(executable),
        escape_value(icon)
    )
}

fn is_generated(contents: &str) -> bool {
    contents.starts_with(GENERATED_HEADER)
}

/// Hermit's entry in one of `$XDG_DATA_DIRS`, where packages install it.
fn system_entry() -> Option<PathBuf> {
    // The spec ignores relative paths in this variable.
    let data_dirs = env::var_os("XDG_DATA_DIRS")
        .filter(|dirs| !dirs.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    env::split_paths(&data_dirs)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("applications").join(file_name()))
        .find(|entry| entry.is_file())
}

fn data_home() -> anyhow::Result<PathBuf> {
    match env::var_os("XDG_DATA_HOME").filter(|dir| !dir.is_empty()) {
        Some(dir) => Ok(PathBuf::from(dir)),
        None => {
            Ok(PathBuf::from(env::var_os("HOME").context("HOME is not set")?).join(".local/share"))
        }
    }
}

/// Escapes a string value per the Desktop Entry specification.
pub(crate) fn escape_value(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\\' => escaped.push_str("\\\\"),
            '\n' => escaped.push_str("\\n"),
            '\t' => escaped.push_str("\\t"),
            '\r' => escaped.push_str("\\r"),
            _ => escaped.push(character),
        }
    }
    escaped
}

/// Quotes one `Exec` argument per the Desktop Entry specification.
pub(crate) fn quote_exec_argument(argument: &str) -> String {
    let mut quoted = String::with_capacity(argument.len() + 2);
    quoted.push('"');
    for character in argument.chars() {
        if matches!(character, '"' | '`' | '$' | '\\') {
            quoted.push('\\');
        }
        // `%` introduces a field code even inside quotes.
        if character == '%' {
            quoted.push('%');
        }
        quoted.push(character);
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use super::{escape_value, generated_contents, is_generated, quote_exec_argument};

    #[test]
    fn recognizes_its_own_entry() {
        assert!(is_generated(&generated_contents(
            "/home/a/hermit",
            "/home/a/.local/share/icons/hermit.svg"
        )));
        assert!(!is_generated(
            "[Desktop Entry]\nType=Application\nName=Hermit\nExec=hermit\n"
        ));
    }

    #[test]
    fn points_at_the_icon() {
        let contents = generated_contents("/home/a/hermit", "/home/a/icons/hermit.svg");
        assert!(contents.contains("\nIcon=/home/a/icons/hermit.svg\n"));
    }

    #[test]
    fn escapes_values() {
        assert_eq!(escape_value("/home/a\\b\nc"), "/home/a\\\\b\\nc");
    }

    #[test]
    fn quotes_plain_path() {
        assert_eq!(
            quote_exec_argument("/usr/bin/hermit"),
            "\"/usr/bin/hermit\""
        );
    }

    #[test]
    fn escapes_reserved_characters() {
        assert_eq!(
            quote_exec_argument("/home/a b/$x\"%"),
            "\"/home/a b/\\$x\\\"%%\""
        );
    }
}

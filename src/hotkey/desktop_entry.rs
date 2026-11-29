//! The `.desktop` entry the portal needs to identify Hermit.
//!
//! Portals resolve an app id to its desktop entry; without one, registering the
//! app id fails and KDE refuses to bind shortcuts for an anonymous app. An
//! installed package ships the entry; a build run from anywhere else writes its own.

use std::path::PathBuf;
use std::{env, fs};

use anyhow::Context as _;

use crate::telemetry::private_path;

/// How every entry Hermit writes starts, so it can tell its own from one the user wrote.
const GENERATED_HEADER: &str = "[Desktop Entry]\n\
     Type=Application\n\
     Name=Hermit\n\
     Comment=Keyboard-driven launcher\n\
     Exec=";

/// Makes sure the portal finds a desktop entry for Hermit.
///
/// When a package installed one system-wide, that one is used, and an entry Hermit
/// wrote earlier is removed: it would shadow the package's and hide Hermit from
/// app menus. Otherwise this writes `$XDG_DATA_HOME/applications/<APP_ID>.desktop`,
/// pointing at the running executable, and leaves it alone when it is up to date.
pub(super) fn ensure_installed() -> anyhow::Result<()> {
    let path = applications_dir()?.join(file_name());
    let existing = fs::read_to_string(&path).ok();

    if let Some(system_entry) = system_entry() {
        if existing.as_deref().is_some_and(is_generated) {
            fs::remove_file(&path).with_context(|| format!("removing {}", private_path(&path)))?;
            tracing::info!(
                "removed {}, since {} is installed",
                private_path(&path),
                private_path(&system_entry)
            );
        }
        return Ok(());
    }

    let executable = env::current_exe().context("locating the hermit executable")?;
    let contents = generated_contents(&executable.to_string_lossy());
    if existing.is_some_and(|existing| existing == contents) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creating {}", private_path(parent)))?;
    }
    fs::write(&path, contents).with_context(|| format!("writing {}", private_path(&path)))?;
    tracing::info!("installed desktop entry at {}", private_path(&path));
    Ok(())
}

fn file_name() -> String {
    format!("{}.desktop", crate::APP_ID)
}

fn generated_contents(executable: &str) -> String {
    format!(
        "{GENERATED_HEADER}{}\nNoDisplay=true\n",
        quote_exec_argument(executable)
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

fn applications_dir() -> anyhow::Result<PathBuf> {
    let data_home = match env::var_os("XDG_DATA_HOME").filter(|dir| !dir.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(env::var_os("HOME").context("HOME is not set")?).join(".local/share"),
    };
    Ok(data_home.join("applications"))
}

/// Quotes one `Exec` argument per the Desktop Entry specification.
fn quote_exec_argument(argument: &str) -> String {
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
    use super::{generated_contents, is_generated, quote_exec_argument};

    #[test]
    fn recognizes_its_own_entry() {
        assert!(is_generated(&generated_contents("/home/a/hermit")));
        assert!(!is_generated(
            "[Desktop Entry]\nType=Application\nName=Hermit\nExec=hermit\n"
        ));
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

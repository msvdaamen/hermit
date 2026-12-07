//! Linux: an XDG autostart entry in the user's `$XDG_CONFIG_HOME/autostart`.
//! Desktops start it at login and list it in their own autostart settings,
//! where the user can turn it off too: KDE marks it `Hidden=true`, GNOME sets
//! `X-GNOME-Autostart-enabled=false`.

use std::path::{Path, PathBuf};
use std::{env, fs, io};

use anyhow::Context as _;

use hermit_core::desktop_entry::{escape_value, file_name, quote_exec_argument};
use hermit_core::storage::write_atomically;
use hermit_core::telemetry::private_path;

pub fn is_enabled() -> anyhow::Result<bool> {
    is_enabled_at(&entry_path()?)
}

pub fn set_enabled(enabled: bool) -> anyhow::Result<()> {
    let executable = env::current_exe().context("locating the hermit executable")?;
    set_enabled_at(
        &entry_path()?,
        enabled,
        &without_deleted_marker(&executable),
    )
}

fn entry_path() -> anyhow::Result<PathBuf> {
    let config_home = dirs::config_dir().context("no configuration directory")?;
    Ok(config_home.join("autostart").join(file_name()))
}

/// The path of an executable that was replaced on disk while it ran, as a
/// package upgrade does: Linux then reports it with ` (deleted)` appended,
/// while the new executable is at the original path.
fn without_deleted_marker(executable: &Path) -> PathBuf {
    let path = executable.to_string_lossy();
    match path.strip_suffix(" (deleted)") {
        Some(original) => PathBuf::from(original),
        None => executable.to_path_buf(),
    }
}

fn is_enabled_at(entry: &Path) -> anyhow::Result<bool> {
    match fs::read_to_string(entry) {
        Ok(contents) => Ok(!is_turned_off(&contents)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error).with_context(|| format!("reading {}", private_path(entry))),
    }
}

/// Writes an entry that starts `executable`, replacing one the desktop
/// turned off, or removes the entry.
fn set_enabled_at(entry: &Path, enabled: bool, executable: &Path) -> anyhow::Result<()> {
    if enabled {
        return write_atomically(entry, user_entry(&executable.to_string_lossy()).as_bytes());
    }
    match fs::remove_file(entry) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("removing {}", private_path(entry))),
    }
}

/// An entry that starts `executable` at login.
fn user_entry(executable: &str) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Hermit\n\
         Comment=Keyboard-driven launcher\n\
         Exec={}\n\
         Icon={}\n\
         NoDisplay=true\n",
        quote_exec_argument(executable),
        escape_value(hermit_core::APP_ID),
    )
}

/// Whether an entry is turned off: hidden, as the spec and KDE do it, or
/// with GNOME's own key set to false.
fn is_turned_off(contents: &str) -> bool {
    contents.lines().any(|line| {
        let Some((key, value)) = line.split_once('=') else {
            return false;
        };
        match key.trim() {
            "Hidden" => value.trim() == "true",
            "X-GNOME-Autostart-enabled" => value.trim() == "false",
            _ => false,
        }
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use hermit_core::storage::{TestDir, write_atomically};

    use super::{is_enabled_at, is_turned_off, set_enabled_at, without_deleted_marker};

    const EXECUTABLE: &str = "/home/a/hermit/target/debug/hermit";

    #[test]
    fn turning_on_writes_an_entry_for_this_executable_and_off_removes_it() {
        let dir = TestDir::new("autostart-toggle");
        let entry = dir.file("autostart/dev.hermit.Hermit.desktop");
        assert!(!is_enabled_at(&entry).unwrap());

        set_enabled_at(&entry, true, Path::new(EXECUTABLE)).unwrap();
        let contents = fs::read_to_string(&entry).unwrap();
        assert!(contents.contains(&format!("\nExec=\"{EXECUTABLE}\"\n")));
        assert!(is_enabled_at(&entry).unwrap());

        set_enabled_at(&entry, false, Path::new(EXECUTABLE)).unwrap();
        assert!(!entry.exists());
        assert!(!is_enabled_at(&entry).unwrap());
        // Turning off what is already off is fine.
        set_enabled_at(&entry, false, Path::new(EXECUTABLE)).unwrap();
    }

    #[test]
    fn an_entry_the_desktop_turned_off_is_off_until_turned_on_again() {
        let dir = TestDir::new("autostart-turned-off");
        let entry = dir.file("autostart/dev.hermit.Hermit.desktop");
        write_atomically(&entry, b"[Desktop Entry]\nExec=hermit\nHidden=true\n").unwrap();
        assert!(!is_enabled_at(&entry).unwrap());

        set_enabled_at(&entry, true, Path::new(EXECUTABLE)).unwrap();
        assert!(is_enabled_at(&entry).unwrap());
    }

    #[test]
    fn an_executable_replaced_by_an_upgrade_is_started_from_its_path() {
        assert_eq!(
            without_deleted_marker(Path::new("/usr/bin/hermit (deleted)")),
            Path::new("/usr/bin/hermit")
        );
        assert_eq!(
            without_deleted_marker(Path::new("/usr/bin/hermit")),
            Path::new("/usr/bin/hermit")
        );
    }

    #[test]
    fn an_entry_the_desktop_turned_off_reads_as_off() {
        assert!(is_turned_off("[Desktop Entry]\nHidden=true\n"));
        assert!(is_turned_off(
            "[Desktop Entry]\nX-GNOME-Autostart-enabled=false\n"
        ));
        assert!(!is_turned_off(
            "[Desktop Entry]\nExec=hermit\nHidden=false\n"
        ));
    }
}

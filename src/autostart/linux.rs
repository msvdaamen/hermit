//! Linux: XDG autostart entries.
//!
//! A user's `$XDG_CONFIG_HOME/autostart` entry takes the place of a
//! system-wide one with the same name, which is how desktops turn off an
//! entry a package installed: they write a copy marked `Hidden=true`.

use std::path::{Path, PathBuf};
use std::{env, fs, io};

use anyhow::Context as _;

use crate::desktop_entry::{escape_value, file_name, quote_exec_argument};
use crate::storage::write_atomically;
use crate::telemetry::private_path;

/// Where Hermit's autostart entries are, or would be.
struct Entries {
    /// The user's entry, which takes the place of a system-wide one.
    user: PathBuf,
    /// The first system-wide entry that exists, which an older package or an
    /// administrator installed.
    system: Option<PathBuf>,
}

pub fn is_enabled() -> anyhow::Result<bool> {
    entries()?.is_enabled()
}

pub fn set_enabled(enabled: bool) -> anyhow::Result<()> {
    let executable = env::current_exe().context("locating the hermit executable")?;
    entries()?.set_enabled(enabled, &without_deleted_marker(&executable))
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

fn entries() -> anyhow::Result<Entries> {
    let config_home = dirs::config_dir().context("no configuration directory")?;
    // The spec ignores relative paths in this variable.
    let config_dirs = env::var_os("XDG_CONFIG_DIRS")
        .filter(|dirs| !dirs.is_empty())
        .unwrap_or_else(|| "/etc/xdg".into());
    let system = env::split_paths(&config_dirs)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("autostart").join(file_name()))
        .find(|entry| entry.is_file());
    Ok(Entries {
        user: config_home.join("autostart").join(file_name()),
        system,
    })
}

impl Entries {
    fn is_enabled(&self) -> anyhow::Result<bool> {
        match fs::read_to_string(&self.user) {
            Ok(contents) => Ok(!is_turned_off(&contents)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => self.system_starts_hermit(),
            Err(error) => {
                Err(error).with_context(|| format!("reading {}", private_path(&self.user)))
            }
        }
    }

    /// Whether the system-wide entry, on its own, starts Hermit: there is
    /// one, and it is not itself turned off.
    fn system_starts_hermit(&self) -> anyhow::Result<bool> {
        let Some(system) = &self.system else {
            return Ok(false);
        };
        let contents = fs::read_to_string(system)
            .with_context(|| format!("reading {}", private_path(system)))?;
        Ok(!is_turned_off(&contents))
    }

    /// `executable` is what the user's entry starts, when it has to start
    /// Hermit itself.
    fn set_enabled(&self, enabled: bool, executable: &Path) -> anyhow::Result<()> {
        match (enabled, self.system_starts_hermit()?) {
            // The system-wide entry starts Hermit once nothing takes its place.
            (true, true) => self.remove_user_entry(),
            (true, false) => write_atomically(
                &self.user,
                user_entry(&executable.to_string_lossy()).as_bytes(),
            ),
            (false, true) => write_atomically(&self.user, HIDDEN_ENTRY.as_bytes()),
            (false, false) => self.remove_user_entry(),
        }
    }

    fn remove_user_entry(&self) -> anyhow::Result<()> {
        match fs::remove_file(&self.user) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => {
                Err(error).with_context(|| format!("removing {}", private_path(&self.user)))
            }
        }
    }
}

/// Takes the place of the system-wide entry, so Hermit does not start.
const HIDDEN_ENTRY: &str = "[Desktop Entry]\nType=Application\nName=Hermit\nHidden=true\n";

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
        escape_value(crate::APP_ID),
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

    use super::{Entries, HIDDEN_ENTRY, is_turned_off, without_deleted_marker};
    use crate::storage::{TestDir, write_atomically};

    fn entries(dir: &TestDir, packaged: bool) -> Entries {
        let system = dir.file("etc/xdg/autostart/dev.hermit.Hermit.desktop");
        if packaged {
            write_atomically(&system, b"[Desktop Entry]\nExec=hermit\n").unwrap();
        }
        Entries {
            user: dir.file("home/.config/autostart/dev.hermit.Hermit.desktop"),
            system: packaged.then_some(system),
        }
    }

    const EXECUTABLE: &str = "/home/a/hermit/target/debug/hermit";

    #[test]
    fn a_package_starts_hermit_at_login() {
        let dir = TestDir::new("autostart-packaged");
        assert!(entries(&dir, true).is_enabled().unwrap());
    }

    #[test]
    fn turning_off_hides_the_packages_entry_and_on_restores_it() {
        let dir = TestDir::new("autostart-packaged-toggle");
        let entries = entries(&dir, true);

        entries.set_enabled(false, Path::new(EXECUTABLE)).unwrap();
        assert_eq!(fs::read_to_string(&entries.user).unwrap(), HIDDEN_ENTRY);
        assert!(!entries.is_enabled().unwrap());

        entries.set_enabled(true, Path::new(EXECUTABLE)).unwrap();
        assert!(!entries.user.exists());
        assert!(entries.is_enabled().unwrap());
    }

    #[test]
    fn without_a_package_the_users_entry_starts_this_executable() {
        let dir = TestDir::new("autostart-unpackaged");
        let entries = entries(&dir, false);
        assert!(!entries.is_enabled().unwrap());

        entries.set_enabled(true, Path::new(EXECUTABLE)).unwrap();
        let contents = fs::read_to_string(&entries.user).unwrap();
        assert!(contents.contains(&format!("\nExec=\"{EXECUTABLE}\"\n")));
        assert!(entries.is_enabled().unwrap());

        entries.set_enabled(false, Path::new(EXECUTABLE)).unwrap();
        assert!(!entries.user.exists());
        assert!(!entries.is_enabled().unwrap());
    }

    #[test]
    fn a_system_entry_turned_off_is_off_and_turning_on_writes_the_users_own() {
        let dir = TestDir::new("autostart-system-hidden");
        let system = dir.file("etc/xdg/autostart/dev.hermit.Hermit.desktop");
        write_atomically(&system, b"[Desktop Entry]\nExec=hermit\nHidden=true\n").unwrap();
        let entries = Entries {
            user: dir.file("home/.config/autostart/dev.hermit.Hermit.desktop"),
            system: Some(system),
        };
        assert!(!entries.is_enabled().unwrap());

        entries.set_enabled(true, Path::new(EXECUTABLE)).unwrap();
        assert!(fs::read_to_string(&entries.user).unwrap().contains("Exec="));
        assert!(entries.is_enabled().unwrap());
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

//! The user's preferences, changed in the settings window and kept in a JSON
//! file in the user's configuration directory.
//!
//! [`load`] reads them before anything else starts, because telemetry needs
//! them before GPUI runs. [`init`] then makes them a GPUI global: read them
//! with [`get`], change them with [`update`] and follow changes with
//! [`observe`].

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::Context as _;
use gpui_kit::{App, AppContext as _, BorrowAppContext as _, Global, Subscription, Task};
use serde::{Deserialize, Serialize};

use crate::telemetry::private_path;

const FILE_NAME: &str = "settings.json";

/// What the user chose. A missing file or field means the default.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    telemetry: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self { telemetry: true }
    }
}

impl Preferences {
    /// Whether Hermit sends telemetry; see [`crate::telemetry`].
    pub fn telemetry(&self) -> bool {
        self.telemetry
    }

    pub fn set_telemetry(&mut self, telemetry: bool) {
        self.telemetry = telemetry;
    }

    /// What to use when the file is there but cannot be read: the defaults,
    /// with telemetry off, because the file may be where the user turned it off.
    pub fn unreadable() -> Self {
        Self { telemetry: false }
    }
}

/// The preferences as a GPUI global, with the file they are saved to.
struct Store {
    preferences: Preferences,
    /// `None` keeps them in memory only, as in tests.
    file: Option<PathBuf>,
    /// The last save, which the next one waits for so saves land in order.
    saving: Option<Task<()>>,
}

impl Global for Store {}

/// The file preferences are kept in, or `None` when the system names no
/// configuration directory.
pub fn file() -> Option<PathBuf> {
    // Each platform's convention for an app's folder name.
    let folder = if cfg!(target_os = "linux") {
        "hermit"
    } else {
        "Hermit"
    };
    dirs::config_dir().map(|dir| dir.join(folder).join(FILE_NAME))
}

/// Reads the preferences from `file`; the defaults when it does not exist.
pub fn load(file: &Path) -> anyhow::Result<Preferences> {
    match fs::read(file) {
        Ok(contents) => serde_json::from_slice(&contents)
            .with_context(|| format!("{} is not valid", private_path(file))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Preferences::default()),
        Err(error) => Err(error).with_context(|| format!("reading {}", private_path(file))),
    }
}

/// Makes `preferences` the global ones, saved to `file` when they change.
pub fn init(preferences: Preferences, file: Option<PathBuf>, cx: &mut App) {
    cx.set_global(Store {
        preferences,
        file,
        saving: None,
    });
}

pub fn get(cx: &App) -> &Preferences {
    &cx.global::<Store>().preferences
}

/// Calls `on_change` after each [`update`], for as long as the subscription
/// is kept.
pub fn observe(cx: &mut App, on_change: impl FnMut(&mut App) + 'static) -> Subscription {
    cx.observe_global::<Store>(on_change)
}

/// Changes the preferences and saves them in the background. Observers are
/// notified even when nothing changed.
pub fn update(cx: &mut App, change: impl FnOnce(&mut Preferences)) {
    cx.update_global::<Store, _>(|store, cx| {
        change(&mut store.preferences);
        let Some(file) = store.file.clone() else {
            return;
        };
        let preferences = store.preferences.clone();
        let previous = store.saving.take();
        store.saving = Some(cx.background_spawn(async move {
            if let Some(previous) = previous {
                previous.await;
            }
            if let Err(error) = save(&preferences, &file) {
                tracing::error!("could not save settings: {error:#}");
            }
        }));
    });
}

/// Writes through a temporary file, so a crash mid-write cannot leave a
/// truncated file behind.
fn save(preferences: &Preferences, file: &Path) -> anyhow::Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir).with_context(|| format!("creating {}", private_path(dir)))?;
    }
    let mut contents = serde_json::to_vec_pretty(preferences)?;
    contents.push(b'\n');
    let temporary = file.with_extension("json.tmp");
    fs::write(&temporary, contents)
        .with_context(|| format!("writing {}", private_path(&temporary)))?;
    fs::rename(&temporary, file).with_context(|| format!("replacing {}", private_path(file)))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{Preferences, load, save};

    /// A preferences file of its own for each test, removed when dropped.
    struct TestFile(PathBuf);

    impl TestFile {
        fn new(name: &str) -> Self {
            Self(std::env::temp_dir().join(format!(
                "hermit-test-{}-{name}/settings.json",
                std::process::id()
            )))
        }
    }

    impl Drop for TestFile {
        fn drop(&mut self) {
            if let Some(dir) = self.0.parent() {
                std::fs::remove_dir_all(dir).ok();
            }
        }
    }

    #[test]
    fn a_missing_file_means_the_defaults() {
        let file = TestFile::new("missing");
        assert_eq!(load(&file.0).unwrap(), Preferences::default());
        assert!(Preferences::default().telemetry());
    }

    #[test]
    fn saved_preferences_load_back() {
        let file = TestFile::new("round-trip");
        let mut preferences = Preferences::default();
        preferences.set_telemetry(false);
        save(&preferences, &file.0).unwrap();
        assert_eq!(load(&file.0).unwrap(), preferences);
    }

    #[test]
    fn missing_fields_take_their_defaults() {
        let file = TestFile::new("partial");
        std::fs::create_dir_all(file.0.parent().unwrap()).unwrap();
        std::fs::write(&file.0, "{}").unwrap();
        assert_eq!(load(&file.0).unwrap(), Preferences::default());
    }

    #[test]
    fn an_invalid_file_is_an_error() {
        let file = TestFile::new("invalid");
        std::fs::create_dir_all(file.0.parent().unwrap()).unwrap();
        std::fs::write(&file.0, "telemetry = false").unwrap();
        assert!(load(&file.0).is_err());
    }

    #[test]
    fn an_unreadable_file_turns_telemetry_off() {
        assert!(!Preferences::unreadable().telemetry());
    }
}

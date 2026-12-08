//! The user's preferences, changed in the settings window and kept in a JSON
//! file in the user's configuration directory.
//!
//! [`load`] reads them before anything else starts, because telemetry needs
//! them before GPUI runs. [`init`] then makes them a GPUI global: read them
//! with [`get`], change them with [`update`] and follow changes with
//! [`observe`].

use std::path::{Path, PathBuf};

use gpui_kit::{App, BorrowAppContext as _, Global, Subscription};
use serde::{Deserialize, Deserializer, Serialize};

use hermit_base::storage::{self, Saver};
use hermit_hotkey::Shortcut;

const FILE_NAME: &str = "settings.json";

/// What the user chose. A missing file or field means the default.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    telemetry: bool,
    /// The shortcut that opens the launcher on macOS and Windows; `None`
    /// for the default. On Linux the desktop keeps the shortcut instead.
    #[serde(
        deserialize_with = "hotkey_or_default",
        skip_serializing_if = "Option::is_none"
    )]
    hotkey: Option<Shortcut>,
    /// Whether the user has been through setup, which opens on the first
    /// start until they have.
    onboarded: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            telemetry: true,
            hotkey: None,
            onboarded: false,
        }
    }
}

impl Preferences {
    /// Whether Hermit sends telemetry; see [`hermit_telemetry`].
    pub fn telemetry(&self) -> bool {
        self.telemetry
    }

    pub fn set_telemetry(&mut self, telemetry: bool) {
        self.telemetry = telemetry;
    }

    /// The shortcut that opens the launcher, where Hermit registers it itself.
    pub fn hotkey(&self) -> Shortcut {
        self.hotkey.clone().unwrap_or_else(Shortcut::default_hotkey)
    }

    pub fn set_hotkey(&mut self, hotkey: Shortcut) {
        self.hotkey = (hotkey != Shortcut::default_hotkey()).then_some(hotkey);
    }

    /// Whether the user has been through setup.
    pub fn is_onboarded(&self) -> bool {
        self.onboarded
    }

    pub fn set_onboarded(&mut self, onboarded: bool) {
        self.onboarded = onboarded;
    }

    /// What to use when the file is there but cannot be read: the defaults,
    /// with telemetry off, because the file may be where the user turned it
    /// off. A file means Hermit has run before, so setup does not open again.
    pub fn unreadable() -> Self {
        Self {
            telemetry: false,
            onboarded: true,
            ..Self::default()
        }
    }
}

/// Reads the saved hotkey, falling back to the default for one Hermit cannot
/// use (say, edited by hand), rather than losing every other preference.
fn hotkey_or_default<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Shortcut>, D::Error> {
    // Any JSON value, so one that is not even a string falls back too.
    let value = serde_json::Value::deserialize(deserializer)?;
    let hotkey = match &value {
        serde_json::Value::Null => return Ok(None),
        serde_json::Value::String(text) => text.parse().map_err(|error| format!("{error}")),
        _ => Err(format!("{value} is not a shortcut")),
    };
    match hotkey {
        Ok(hotkey) => Ok(Some(hotkey)),
        Err(error) => {
            tracing::warn!("using the default hotkey: {error}");
            Ok(None)
        }
    }
}

/// The preferences as a GPUI global, with the file they are saved to.
struct Store {
    preferences: Preferences,
    saver: Saver,
    /// Whether there was no settings file when Hermit started: it had not
    /// run before, or not since the file was deleted.
    first_run: bool,
}

impl Global for Store {}

/// The file preferences are kept in, or `None` when the system names no
/// configuration directory.
pub fn file() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| storage::app_dir(dir).join(FILE_NAME))
}

/// Reads the preferences from `file`; the defaults when it does not exist.
pub fn load(file: &Path) -> anyhow::Result<Preferences> {
    storage::load_json(file)
}

/// Makes `preferences` the global ones, saved to `file` when they change;
/// `None` keeps them in memory only, as in tests.
pub fn init(preferences: Preferences, file: Option<PathBuf>, cx: &mut App) {
    let first_run = file.as_deref().is_none_or(|file| !file.exists());
    cx.set_global(Store {
        preferences,
        saver: Saver::new(file, "settings", cx),
        first_run,
    });
}

/// Like [`init`] with the preferences kept in memory, as if a settings file
/// had been there: Hermit has run before.
#[cfg(test)]
pub fn init_returning_for_test(preferences: Preferences, cx: &mut App) {
    init(preferences, None, cx);
    cx.global_mut::<Store>().first_run = false;
}

/// Whether Hermit found no settings file when it started, as on its first run.
pub fn is_first_run(cx: &App) -> bool {
    cx.global::<Store>().first_run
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
        store.saver.save(contents(&store.preferences), cx);
    });
}

/// Saves the shortcut the user records as the hotkey, for as long as Hermit
/// runs. The hotkey holds the shortcut in use; this keeps it for the next start.
pub fn save_hotkey_changes(cx: &mut App) {
    hermit_hotkey::observe(cx, |cx| {
        let shortcut = hermit_hotkey::shortcut(cx).clone();
        // The hotkey also tells its observers when only its status changed.
        if get(cx).hotkey() != shortcut {
            update(cx, |preferences| preferences.set_hotkey(shortcut));
        }
    })
    .detach();
}

/// The file's contents for `preferences`.
fn contents(preferences: &Preferences) -> Vec<u8> {
    let mut contents =
        serde_json::to_vec_pretty(preferences).expect("preferences serialize to JSON");
    contents.push(b'\n');
    contents
}

#[cfg(test)]
mod tests {
    use super::{Preferences, contents, load};
    use hermit_base::storage::{TestDir, write_atomically};
    use hermit_hotkey::Shortcut;

    #[test]
    fn a_missing_file_means_the_defaults() {
        let dir = TestDir::new("settings-missing");
        let file = dir.file("settings.json");
        assert_eq!(load(&file).unwrap(), Preferences::default());
        assert!(Preferences::default().telemetry());
    }

    #[test]
    fn saved_preferences_load_back() {
        let dir = TestDir::new("settings-round-trip");
        let file = dir.file("settings.json");
        let mut preferences = Preferences::default();
        preferences.set_telemetry(false);
        write_atomically(&file, &contents(&preferences)).unwrap();
        assert_eq!(load(&file).unwrap(), preferences);
    }

    #[test]
    fn missing_fields_take_their_defaults() {
        let dir = TestDir::new("settings-partial");
        let file = dir.file("settings.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "{}").unwrap();
        assert_eq!(load(&file).unwrap(), Preferences::default());
    }

    #[test]
    fn an_invalid_file_is_an_error() {
        let dir = TestDir::new("settings-invalid");
        let file = dir.file("settings.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "telemetry = false").unwrap();
        assert!(load(&file).is_err());
    }

    #[test]
    fn an_unreadable_file_turns_telemetry_off() {
        assert!(!Preferences::unreadable().telemetry());
        assert!(Preferences::unreadable().is_onboarded());
    }

    #[test]
    fn a_file_from_before_setup_existed_opens_setup() {
        let dir = TestDir::new("settings-before-setup");
        let file = dir.file("settings.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, r#"{"telemetry": false}"#).unwrap();
        let preferences = load(&file).unwrap();
        assert!(!preferences.telemetry());
        assert!(!preferences.is_onboarded());
        assert_eq!(preferences.hotkey(), Shortcut::default_hotkey());
    }

    #[test]
    fn a_changed_hotkey_loads_back() {
        let dir = TestDir::new("settings-hotkey");
        let file = dir.file("settings.json");
        let mut preferences = Preferences::default();
        let hotkey: Shortcut = "ctrl-alt-k".parse().unwrap();
        preferences.set_hotkey(hotkey.clone());
        preferences.set_onboarded(true);
        write_atomically(&file, &contents(&preferences)).unwrap();
        assert!(
            String::from_utf8(contents(&preferences))
                .unwrap()
                .contains("\"ctrl-alt-k\"")
        );
        let loaded = load(&file).unwrap();
        assert_eq!(loaded.hotkey(), hotkey);
        assert!(loaded.is_onboarded());
    }

    #[test]
    fn a_hotkey_hermit_cannot_use_keeps_the_other_preferences() {
        let dir = TestDir::new("settings-bad-hotkey");
        let file = dir.file("settings.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        for hotkey in [r#""space""#, "5", "[]", r#"{"key": "space"}"#] {
            std::fs::write(
                &file,
                format!(r#"{{"telemetry": false, "hotkey": {hotkey}}}"#),
            )
            .unwrap();
            let preferences = load(&file).unwrap();
            assert!(!preferences.telemetry(), "{hotkey}");
            assert_eq!(preferences.hotkey(), Shortcut::default_hotkey());
        }
    }

    #[test]
    fn the_default_hotkey_is_not_written_down() {
        let mut preferences = Preferences::default();
        preferences.set_hotkey("ctrl-k".parse().unwrap());
        preferences.set_hotkey(Shortcut::default_hotkey());
        assert_eq!(preferences, Preferences::default());
    }
}

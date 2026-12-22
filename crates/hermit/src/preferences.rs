//! The user's preferences, changed in the settings window and kept in a JSON
//! file in the user's configuration directory.
//!
//! [`load`] reads them before anything else starts, because telemetry needs
//! them before GPUI runs. [`init`] then makes them a GPUI global: read them
//! with [`get`], change them with [`update`] and follow changes with
//! [`observe`].

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui_kit::{App, BorrowAppContext as _, Global, Subscription, Task};
use serde::{Deserialize, Deserializer, Serialize};

use hermit_base::storage::{self, Saver};
use hermit_hotkey::Shortcut;

const FILE_NAME: &str = "settings.json";

/// How long the user has to stop typing for [`update_while_typing`] to save.
const TYPING_PAUSE: Duration = Duration::from_millis(500);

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
    /// Which AI to ask, and the user's own instructions for it. Never the API
    /// key: that is in the system's password store.
    #[serde(deserialize_with = "ai_or_default", skip_serializing_if = "is_default")]
    ai: hermit_ai::Settings,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            telemetry: true,
            hotkey: None,
            onboarded: false,
            ai: hermit_ai::Settings::default(),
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

    /// Which AI to ask, and the user's own instructions for it.
    pub fn ai(&self) -> &hermit_ai::Settings {
        &self.ai
    }

    pub fn ai_mut(&mut self) -> &mut hermit_ai::Settings {
        &mut self.ai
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

/// Reads the AI part, falling back to its defaults when it is something else
/// altogether, rather than losing every other preference. What only one of
/// its fields gets wrong, `hermit-ai` handles itself.
fn ai_or_default<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<hermit_ai::Settings, D::Error> {
    // Any JSON value first, so the rest is still read when it does not fit.
    let value = serde_json::Value::deserialize(deserializer)?;
    // Without the error, which would quote the value: the user's words.
    Ok(serde_json::from_value(value).unwrap_or_else(|_| {
        tracing::warn!("using the default AI settings: the saved ones cannot be read");
        hermit_ai::Settings::default()
    }))
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// The preferences as a GPUI global, with the file they are saved to.
struct Store {
    preferences: Preferences,
    saver: Saver,
    /// Whether there was no settings file when Hermit started: it had not
    /// run before, or not since the file was deleted.
    first_run: bool,
    /// Saves what the user is typing once they pause; `None` when everything
    /// is saved.
    typing: Option<Task<()>>,
    _quit: Subscription,
}

impl Store {
    fn save(&mut self, cx: &App) {
        self.typing = None;
        self.saver.save(contents(&self.preferences), cx);
    }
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
    // Before the saver's own, which waits for the last save: this may add one.
    let quit = cx.on_app_quit(|cx| {
        cx.update_global::<Store, _>(|store, cx| {
            if store.typing.is_some() {
                store.save(cx);
            }
        });
        async {}
    });
    cx.set_global(Store {
        preferences,
        saver: Saver::new(file, "settings", cx),
        first_run,
        typing: None,
        _quit: quit,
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
        store.save(cx);
    });
}

/// Like [`update`], for a change with each key the user types: it counts at
/// once, but is saved only when they pause, or when Hermit quits.
pub fn update_while_typing(cx: &mut App, change: impl FnOnce(&mut Preferences)) {
    cx.update_global::<Store, _>(|store, cx| {
        change(&mut store.preferences);
        store.typing = Some(cx.spawn(async move |cx| {
            cx.background_executor().timer(TYPING_PAUSE).await;
            cx.update(|cx| cx.update_global::<Store, _>(|store, cx| store.save(cx)));
        }));
    });
}

/// Has the AI asked the way the user chose, now and after each change, for as
/// long as Hermit runs.
pub fn apply_ai_settings(cx: &mut App) {
    hermit_ai::set_settings(get(cx).ai().clone(), cx);
    observe(cx, |cx| {
        let ai = get(cx).ai();
        if *ai != hermit_ai::settings(cx) {
            hermit_ai::set_settings(ai.clone(), cx);
        }
    })
    .detach();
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
    use gpui_kit::TestAppContext;

    use super::{Preferences, TYPING_PAUSE, contents, load};
    use hermit_ai::Provider;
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

    #[test]
    fn the_ai_settings_load_back() {
        let dir = TestDir::new("settings-ai");
        let file = dir.file("settings.json");
        let mut preferences = Preferences::default();
        preferences.ai_mut().set_provider(Provider::OpenAi);
        preferences.ai_mut().set_model(Provider::Claude, "claude-x");
        preferences
            .ai_mut()
            .set_instructions("Use British spelling.");
        write_atomically(&file, &contents(&preferences)).unwrap();
        assert_eq!(load(&file).unwrap(), preferences);
    }

    #[test]
    fn the_default_ai_settings_are_not_written_down() {
        let written = |preferences: &Preferences| String::from_utf8(contents(preferences)).unwrap();
        let mut preferences = Preferences::default();
        assert!(!written(&preferences).contains("ai"));
        preferences.ai_mut().set_provider(Provider::OpenAi);
        assert!(written(&preferences).contains("\"ai\""));
    }

    #[test]
    fn ai_settings_hermit_cannot_use_keep_the_other_preferences() {
        let dir = TestDir::new("settings-bad-ai");
        let file = dir.file("settings.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        for ai in ["5", r#""own words""#, "null", r#"["own words"]"#] {
            std::fs::write(&file, format!(r#"{{"telemetry": false, "ai": {ai}}}"#)).unwrap();
            let preferences = load(&file).unwrap();
            assert!(!preferences.telemetry(), "{ai}");
            assert_eq!(*preferences.ai(), hermit_ai::Settings::default());
        }
        // One field of it that is wrong keeps the others.
        std::fs::write(
            &file,
            r#"{"telemetry": false, "ai": {"provider": 5, "instructions": "own words"}}"#,
        )
        .unwrap();
        let preferences = load(&file).unwrap();
        assert!(!preferences.telemetry());
        assert_eq!(preferences.ai().instructions(), "own words");
        assert!(!format!("{preferences:?}").contains("own words"));
    }

    #[gpui_kit::test]
    fn the_ai_is_asked_as_the_preferences_say(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let mut preferences = Preferences::default();
            preferences.ai_mut().set_provider(Provider::OpenAi);
            super::init(preferences, None, cx);
            super::apply_ai_settings(cx);
            assert_eq!(hermit_ai::settings(cx).provider(), Provider::OpenAi);
            super::update(cx, |preferences| {
                preferences.ai_mut().set_provider(Provider::Claude);
            });
        });
        cx.update(|cx| assert_eq!(hermit_ai::settings(cx).provider(), Provider::Claude));
    }

    /// Types `text` as the instructions, a key at a time.
    fn type_instructions(text: &str, cx: &mut TestAppContext) {
        for (end, letter) in text.char_indices() {
            let typed = text[..end + letter.len_utf8()].to_owned();
            cx.update(|cx| {
                super::update_while_typing(cx, |p| p.ai_mut().set_instructions(typed));
            });
            cx.run_until_parked();
        }
    }

    #[gpui_kit::test]
    fn typing_is_saved_when_it_pauses(cx: &mut TestAppContext) {
        let dir = TestDir::new("settings-typing");
        let file = dir.file("settings.json");
        cx.update(|cx| super::init(Preferences::default(), Some(file.clone()), cx));
        type_instructions("Be brief", cx);
        assert!(!file.exists());
        cx.update(|cx| assert_eq!(super::get(cx).ai().instructions(), "Be brief"));

        cx.executor().advance_clock(TYPING_PAUSE);
        cx.run_until_parked();
        assert_eq!(load(&file).unwrap().ai().instructions(), "Be brief");
    }

    #[gpui_kit::test]
    fn quitting_saves_what_was_just_typed(cx: &mut TestAppContext) {
        let dir = TestDir::new("settings-typing-quit");
        let file = dir.file("settings.json");
        cx.update(|cx| super::init(Preferences::default(), Some(file.clone()), cx));
        type_instructions("Be brief", cx);
        assert!(!file.exists());
        cx.quit();
        assert_eq!(load(&file).unwrap().ai().instructions(), "Be brief");
    }

    #[gpui_kit::test]
    fn another_change_saves_what_is_being_typed_too(cx: &mut TestAppContext) {
        let dir = TestDir::new("settings-typing-change");
        let file = dir.file("settings.json");
        cx.update(|cx| super::init(Preferences::default(), Some(file.clone()), cx));
        type_instructions("Be brief", cx);
        cx.update(|cx| super::update(cx, |preferences| preferences.set_telemetry(false)));
        cx.run_until_parked();
        let saved = load(&file).unwrap();
        assert!(!saved.telemetry());
        assert_eq!(saved.ai().instructions(), "Be brief");
    }
}

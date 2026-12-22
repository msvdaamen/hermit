//! The user's API keys, in the system's password store: the Secret Service on
//! Linux (GNOME Keyring, KWallet), the Keychain on macOS and the Credential
//! Manager on Windows.
//!
//! Reading one can make the system prompt the user: on Linux to unlock the
//! store, and on macOS to let Hermit use the key, which it may ask again after
//! an update, as releases are not signed with a Developer ID. That prompt
//! takes focus, and so closes the launcher, which drops whatever wanted the
//! key. So a key is read apart from who wants it, and remembered until Hermit
//! quits: an answer to the prompt is never wasted, and is asked for once.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use futures::FutureExt as _;
use futures::channel::oneshot;
use futures::future::Shared;
use gpui_kit::{App, AsyncApp, Global, Task};
use hermit_base::APP_ID;

#[cfg(any(test, feature = "test-support"))]
use crate::FakeAi;
use crate::{Error, ErrorKind, Provider};

/// The store wants a user name with each password. It has to stay the same
/// for a new key to replace the old one.
const USER_NAME: &str = "api-key";

/// A provider's API key. Its `Debug` does not show it.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Key(Arc<str>);

impl Key {
    /// Reads what the user gave as a key; `None` when it cannot be one.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let is_key = !text.is_empty() && text.chars().all(|c| c.is_ascii_graphic());
        is_key.then(|| Self(text.into()))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key(…)")
    }
}

/// A key on its way from the store, for everyone who wants it.
type Reading = Shared<Task<Result<Option<Key>, Error>>>;

/// What is known of the keys. That there is none is not remembered, so that
/// it is found once it is there.
#[derive(Default)]
struct Keys {
    known: BTreeMap<Provider, Key>,
    /// The readings under way, numbered to tell one from a later one.
    reading: BTreeMap<Provider, (usize, Reading)>,
    readings: usize,
    /// Resolves once the last change asked for is done, for the next to wait.
    changing: BTreeMap<Provider, oneshot::Receiver<()>>,
}

impl Global for Keys {}

impl Keys {
    /// Has the key read again, also when that is already under way.
    fn forget(&mut self, provider: Provider) {
        self.known.remove(&provider);
        self.reading.remove(&provider);
    }
}

/// Keeps `key` for `provider` in the system's password store, in place of the
/// one it had. Space around it is left out.
///
/// Dropping the task gives up on hearing the outcome only: the key is still
/// saved.
pub fn save_key(provider: Provider, key: &str, cx: &mut App) -> Task<Result<(), Error>> {
    let Some(key) = Key::parse(key) else {
        return Task::ready(Err(Error::new(provider, ErrorKind::MalformedKey)));
    };
    change(provider, cx, async move |cx| {
        cx.update(|cx| store::write(provider, &key, cx))
            .await
            .map_err(|error| store_error(provider, "save", &error))?;
        cx.update(|cx| {
            let keys = cx.default_global::<Keys>();
            keys.forget(provider);
            keys.known.insert(provider, key);
        });
        Ok(())
    })
}

/// Removes the key of `provider` from the system's password store. It is fine
/// when there is none.
///
/// Dropping the task gives up on hearing the outcome only: the key is still
/// removed.
pub fn remove_key(provider: Provider, cx: &mut App) -> Task<Result<(), Error>> {
    change(provider, cx, async move |cx| {
        if let Err(error) = cx.update(|cx| store::delete(provider, cx)).await {
            // macOS and Windows also fail when there was no key.
            let left = cx.update(|cx| store::read(provider, cx)).await;
            if !matches!(left, Ok(None)) {
                return Err(store_error(provider, "remove", &error));
            }
        }
        cx.update(|cx| cx.default_global::<Keys>().forget(provider));
        Ok(())
    })
}

/// Runs `work`, which changes the key of `provider`, once the changes asked for
/// before it are done: the store may take a while over one, and the last one
/// asked for has to win. So each runs to the end, whoever still waits for it.
fn change(
    provider: Provider,
    cx: &mut App,
    work: impl AsyncFnOnce(&mut AsyncApp) -> Result<(), Error> + 'static,
) -> Task<Result<(), Error>> {
    let (done, is_done) = oneshot::channel();
    let keys = cx.default_global::<Keys>();
    keys.forget(provider);
    let previous = keys.changing.insert(provider, is_done);

    let (sender, outcome) = oneshot::channel();
    cx.spawn(async move |cx| {
        if let Some(previous) = previous {
            // Ends with an error, as the other side is only ever dropped.
            previous.await.ok();
        }
        let result = work(cx).await;
        drop(done);
        // Fails when no one waits for the outcome.
        sender.send(result).ok();
    })
    .detach();
    cx.foreground_executor().spawn(async move {
        outcome
            .await
            .unwrap_or_else(|_| Err(Error::new(provider, ErrorKind::KeyStoreUnavailable)))
    })
}

/// Whether the user gave a key for `provider`. The system can only be asked
/// for the key itself, so this may make it prompt the user, as asking the AI
/// does: call it from a window that stays open without focus.
pub fn has_key(provider: Provider, cx: &mut App) -> Task<Result<bool, Error>> {
    let key = read(provider, cx);
    cx.spawn(async move |_| Ok(key.await?.is_some()))
}

/// The key of `provider`, or `None` when the user gave none. It is read to
/// the end, also when this is dropped.
pub(crate) fn read(provider: Provider, cx: &mut App) -> Reading {
    let keys = cx.default_global::<Keys>();
    if let Some(key) = keys.known.get(&provider) {
        return Task::ready(Ok(Some(key.clone()))).shared();
    }
    if let Some((_, reading)) = keys.reading.get(&provider) {
        return reading.clone();
    }
    keys.readings += 1;
    let number = keys.readings;

    let stored = store::read(provider, cx);
    let reading = cx
        .spawn(async move |cx| {
            let key = stored
                .await
                .map_err(|error| store_error(provider, "read", &error));
            cx.update(|cx| {
                let keys = cx.default_global::<Keys>();
                // Not when the key was changed or removed meanwhile.
                if keys.reading.get(&provider).map(|(number, _)| *number) == Some(number) {
                    keys.reading.remove(&provider);
                    if let Ok(Some(key)) = &key {
                        keys.known.insert(provider, key.clone());
                    }
                }
            });
            key
        })
        .shared();
    cx.default_global::<Keys>()
        .reading
        .insert(provider, (number, reading.clone()));
    reading
}

/// Says that the store failed, and logs why.
fn store_error(provider: Provider, action: &str, error: &anyhow::Error) -> Error {
    tracing::warn!(
        provider = provider.id(),
        "could not {action} an API key: {error:#}"
    );
    Error::new(provider, ErrorKind::KeyStoreUnavailable)
}

/// The system's password store, or in tests the fake one.
mod store {
    use super::*;

    /// Names the key in the store, where every app's passwords are.
    fn name(provider: Provider) -> String {
        format!("{APP_ID}/ai/{}", provider.id())
    }

    pub(super) fn write(provider: Provider, key: &Key, cx: &App) -> Task<anyhow::Result<()>> {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(fake) = FakeAi::current(cx) {
            return fake.change_key(provider, Some(key.clone()));
        }
        cx.write_credentials(&name(provider), USER_NAME, key.as_str().as_bytes())
    }

    pub(super) fn delete(provider: Provider, cx: &App) -> Task<anyhow::Result<()>> {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(fake) = FakeAi::current(cx) {
            return fake.change_key(provider, None);
        }
        cx.delete_credentials(&name(provider))
    }

    pub(super) fn read(provider: Provider, cx: &App) -> Task<anyhow::Result<Option<Key>>> {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(fake) = FakeAi::current(cx) {
            return fake.stored_key(provider);
        }
        let stored = cx.read_credentials(&name(provider));
        cx.background_executor().spawn(async move {
            let password = stored.await?.map(|(_, password)| password);
            // One that cannot be a key was not saved here.
            Ok(password.and_then(|password| Key::parse(&String::from_utf8(password).ok()?)))
        })
    }
}

/// Has `key` be the known key of `provider`, without a password store.
#[cfg(test)]
pub(crate) fn remember_for_test(provider: Provider, key: &str, cx: &mut App) {
    let key = Key::parse(key).expect("a key");
    cx.default_global::<Keys>().known.insert(provider, key);
}

/// Has the key of `provider` be read from the store when it is wanted again.
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn forget_for_test(provider: Provider, cx: &mut App) {
    cx.default_global::<Keys>().forget(provider);
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use gpui_kit::TestAppContext;

    use super::*;
    use crate::{ask, init_for_test};

    const CLAUDE: Provider = Provider::Claude;

    #[test]
    fn a_key_is_one_piece_of_plain_text() {
        assert_eq!(Key::parse(" sk-1_2\n").unwrap().as_str(), "sk-1_2");
        for text in ["", " \n", "sk 1", "sk-1\r\nx-other: 2", "sk-é"] {
            assert_eq!(Key::parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_key_does_not_show_when_debugged() {
        assert_eq!(format!("{:?}", Key::parse("sk-secret")), "Some(Key(…))");
    }

    #[gpui_kit::test]
    async fn each_provider_has_its_own_key(cx: &mut TestAppContext) {
        let ai = cx.update(init_for_test);
        cx.update(|cx| {
            for provider in Provider::ALL {
                ai.set_key(provider, None, cx);
            }
        });
        assert!(!cx.update(|cx| has_key(CLAUDE, cx)).await.unwrap());

        cx.update(|cx| save_key(CLAUDE, " sk-1 ", cx))
            .await
            .unwrap();
        assert!(cx.update(|cx| has_key(CLAUDE, cx)).await.unwrap());
        assert!(!cx.update(|cx| has_key(Provider::OpenAi, cx)).await.unwrap());
        let key = cx.update(|cx| read(CLAUDE, cx)).await.unwrap();
        assert_eq!(key, Key::parse("sk-1"));

        cx.update(|cx| save_key(CLAUDE, "sk-2", cx)).await.unwrap();
        let key = cx.update(|cx| read(CLAUDE, cx)).await.unwrap();
        assert_eq!(key, Key::parse("sk-2"));

        cx.update(|cx| remove_key(CLAUDE, cx)).await.unwrap();
        assert!(!cx.update(|cx| has_key(CLAUDE, cx)).await.unwrap());
        // Nothing to remove is fine.
        cx.update(|cx| remove_key(CLAUDE, cx)).await.unwrap();
    }

    #[gpui_kit::test]
    async fn what_cannot_be_a_key_is_not_saved(cx: &mut TestAppContext) {
        let ai = cx.update(init_for_test);
        cx.update(|cx| ai.set_key(CLAUDE, Some("sk-1"), cx));
        let error = cx.update(|cx| save_key(CLAUDE, "my key", cx)).await;
        assert_eq!(error.unwrap_err().kind(), ErrorKind::MalformedKey);
        assert!(cx.update(|cx| has_key(CLAUDE, cx)).await.unwrap());
    }

    #[gpui_kit::test]
    async fn without_a_password_store_every_use_of_a_key_says_so(cx: &mut TestAppContext) {
        let ai = cx.update(init_for_test);
        cx.update(|cx| ai.set_key_store_available(false, cx));
        let kinds = [
            cx.update(|cx| save_key(CLAUDE, "sk-1", cx)).await.err(),
            cx.update(|cx| remove_key(CLAUDE, cx)).await.err(),
            cx.update(|cx| has_key(CLAUDE, cx)).await.err(),
            cx.update(|cx| ask("", "", cx)).await.err(),
        ];
        for error in kinds {
            assert_eq!(error.unwrap().kind(), ErrorKind::KeyStoreUnavailable);
        }

        // It is tried again rather than remembered.
        cx.update(|cx| ai.set_key_store_available(true, cx));
        assert!(cx.update(|cx| has_key(CLAUDE, cx)).await.unwrap());
    }

    #[gpui_kit::test]
    async fn a_key_is_read_to_the_end_when_who_asked_is_gone(cx: &mut TestAppContext) {
        let ai = cx.update(init_for_test);
        // The system prompts the user, who takes a moment.
        ai.set_key_prompt(Duration::from_secs(5));
        let asking = cx.update(|cx| ask("Fix it.", "Text", cx));
        cx.run_until_parked();
        // The prompt took focus, so the launcher closed.
        drop(asking);
        cx.executor().advance_clock(Duration::from_secs(5));
        cx.run_until_parked();
        assert_eq!(ai.key_prompts(), 1);
        assert_eq!(ai.questions(), []);

        cx.update(|cx| ask("Fix it.", "Text", cx)).await.unwrap();
        assert_eq!(ai.key_prompts(), 1, "the user is not asked twice");
    }

    #[gpui_kit::test]
    async fn the_last_change_wins_when_the_store_is_slow(cx: &mut TestAppContext) {
        let ai = cx.update(init_for_test);
        for is_removed in [true, false] {
            ai.set_change_delay(Duration::from_secs(5));
            // Not kept: it is saved all the same.
            drop(cx.update(|cx| save_key(CLAUDE, "sk-1", cx)));
            cx.run_until_parked();
            ai.set_change_delay(Duration::ZERO);
            let last = cx.update(|cx| {
                if is_removed {
                    remove_key(CLAUDE, cx)
                } else {
                    save_key(CLAUDE, "sk-2", cx)
                }
            });
            cx.run_until_parked();
            cx.executor().advance_clock(Duration::from_secs(5));
            last.await.unwrap();
            let expected = (!is_removed).then(|| Key::parse("sk-2").unwrap());
            assert_eq!(cx.update(|cx| read(CLAUDE, cx)).await.unwrap(), expected);
            cx.update(|cx| forget_for_test(CLAUDE, cx));
            assert_eq!(cx.update(|cx| read(CLAUDE, cx)).await.unwrap(), expected);
        }
    }

    #[gpui_kit::test]
    async fn a_key_saved_while_the_old_one_is_read_wins(cx: &mut TestAppContext) {
        let ai = cx.update(init_for_test);
        ai.set_key_prompt(Duration::from_secs(5));
        let old = cx.update(|cx| read(CLAUDE, cx));
        cx.update(|cx| save_key(CLAUDE, "sk-new", cx))
            .await
            .unwrap();
        cx.executor().advance_clock(Duration::from_secs(5));
        old.await.unwrap();
        let key = cx.update(|cx| read(CLAUDE, cx)).await.unwrap();
        assert_eq!(key, Key::parse("sk-new"));
    }
}

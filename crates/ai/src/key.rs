//! The user's API keys, in the system's password store: the login keychain
//! (macOS), Credential Manager (Windows) or the Secret Service (Linux).

use std::fmt;

use gpui_kit::{App, Task};

use crate::{Error, Provider};

/// An API key: a secret, which nothing prints.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Key(String);

impl Key {
    /// `None` when `text` cannot be one: it is empty, or not one word.
    pub fn new(text: &str) -> Option<Self> {
        let text = text.trim();
        let is_key = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_graphic());
        is_key.then(|| Self(text.to_owned()))
    }

    pub fn secret(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key(…)")
    }
}

/// The name the key of `provider` is stored by. Hermit's own, rather than the
/// provider's address: other apps keep their key by that, and would share it.
fn name(provider: Provider) -> String {
    format!("dev.hermit.Hermit/ai/{}", provider.id())
}

/// Reads the key of `provider`; `None` when there is none. The system may ask
/// the user to unlock its store first.
pub(crate) fn read(provider: Provider, cx: &App) -> Task<Result<Option<Key>, Error>> {
    let stored = cx.read_credentials(&name(provider));
    cx.background_executor().spawn(async move {
        match stored.await {
            Ok(None) => Ok(None),
            Ok(Some((_, secret))) => Ok(str::from_utf8(&secret).ok().and_then(Key::new)),
            Err(error) => {
                tracing::warn!("could not read the key of {}: {error:#}", provider.id());
                Err(Error::KeyNotRead(provider))
            }
        }
    })
}

/// Stores `key` as the one of `provider`, or with `None` removes it.
pub(crate) fn write(provider: Provider, key: Option<Key>, cx: &App) -> Task<Result<(), Error>> {
    let name = name(provider);
    let written = match key {
        Some(key) => cx.write_credentials(&name, "API key", key.secret().as_bytes()),
        None => cx.delete_credentials(&name),
    };
    cx.background_executor().spawn(async move {
        written.await.map_err(|error| {
            tracing::warn!("could not store the key of {}: {error:#}", provider.id());
            Error::KeyNotSaved(provider)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::Key;

    #[test]
    fn a_key_is_one_word() {
        assert_eq!(Key::new(" sk-abc_1\n").unwrap().secret(), "sk-abc_1");
        for text in ["", " ", "sk abc", "sk\nabc", "sk-é", "sk-\u{7f}"] {
            assert_eq!(Key::new(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_key_is_not_printed() {
        assert!(!format!("{:?}", Key::new("sk-secret")).contains("secret"));
    }
}

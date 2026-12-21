//! Why an AI did not answer.

use std::fmt;

use crate::Provider;

/// Why an AI did not answer. Displays as whole sentences for the user, which
/// say what they can do about it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The user has not given Hermit a key for the provider.
    NoKey(Provider),
    /// What the user entered cannot be a key.
    InvalidKey(Provider),
    /// The system's password store did not give the key.
    KeyNotRead(Provider),
    /// The system's password store did not take the key, or let go of it.
    KeyNotSaved(Provider),
    /// The provider does not know the key.
    KeyRejected(Provider),
    /// The provider was not reached.
    NotReached(Provider),
    /// The answer took too long.
    TimedOut(Provider),
    /// The provider has a problem, which usually passes.
    Busy(Provider),
    /// The answer is cut off, because it is longer than Hermit asks for.
    TooLong(Provider),
    /// The AI will not answer this.
    Declined(Provider),
    /// The provider refused, with what it said about it, if anything: about
    /// a spending limit or a model, for example.
    ///
    /// For the user's eyes only. It may repeat their text.
    Failed(Provider, Option<String>),
}

impl Error {
    /// Which error it is, for telemetry: nothing the provider said.
    pub(crate) fn id(&self) -> &'static str {
        match self {
            Self::NoKey(_) => "no_key",
            Self::InvalidKey(_) => "invalid_key",
            Self::KeyNotRead(_) => "key_not_read",
            Self::KeyNotSaved(_) => "key_not_saved",
            Self::KeyRejected(_) => "key_rejected",
            Self::NotReached(_) => "not_reached",
            Self::TimedOut(_) => "timed_out",
            Self::Busy(_) => "busy",
            Self::TooLong(_) => "too_long",
            Self::Declined(_) => "declined",
            Self::Failed(..) => "failed",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoKey(provider) => write!(
                f,
                "Hermit needs your API key for {}. Add it in Hermit Settings, under AI, where \
                 you can also choose another provider.",
                provider.name()
            ),
            Self::InvalidKey(provider) => write!(
                f,
                "This is not an API key for {}. Copy the whole key, and nothing else.",
                provider.name()
            ),
            Self::KeyNotRead(provider) => write!(
                f,
                "Hermit could not read your API key for {} from the system's password store. \
                 Unlock it, then try again.",
                provider.name()
            ),
            Self::KeyNotSaved(_) => f.write_str(if cfg!(target_os = "linux") {
                "Hermit could not change this in the system's password store. Unlock it, or set \
                 one up, such as KWallet or GNOME Keyring, then try again."
            } else {
                "Hermit could not change this in the system's password store. Try again."
            }),
            Self::KeyRejected(provider) => write!(
                f,
                "{} did not accept your API key. Check it in Hermit Settings, under AI.",
                provider.name()
            ),
            Self::NotReached(provider) => write!(
                f,
                "Hermit could not reach {}. Check your internet connection, then try again.",
                provider.name()
            ),
            Self::TimedOut(provider) => write!(
                f,
                "{} took too long. Try again, or select less text.",
                provider.name()
            ),
            Self::Busy(provider) => write!(
                f,
                "{} has a problem or is too busy. Try again in a moment.",
                provider.name()
            ),
            Self::TooLong(provider) => write!(
                f,
                "{} could not finish: the text is too long. Select less text, then try again.",
                provider.name()
            ),
            Self::Declined(provider) => {
                write!(f, "{} declined to work on this text.", provider.name())
            }
            Self::Failed(provider, Some(message)) => {
                write!(f, "{} says: {message}", provider.name())
            }
            Self::Failed(provider, None) => {
                write!(f, "{} gave no answer. Try again.", provider.name())
            }
        }
    }
}

impl std::error::Error for Error {}

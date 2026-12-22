//! What can go wrong, worded for the user.

use std::fmt;

use crate::Provider;

/// The longest that a provider's own message is shown, in characters.
const MAX_DETAIL: usize = 200;

/// Why there is no answer, or no key or list of models.
///
/// Its `Display` is worded for the user, and says nothing of the text, the
/// answer or the key, so it may be logged. The provider's own words are only
/// in [`Error::detail`].
#[derive(Clone, PartialEq, Eq)]
pub struct Error {
    provider: Provider,
    kind: ErrorKind,
    detail: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// The user has not given an API key for this provider.
    NoKey,
    /// What the user gave as a key cannot be one, so it was not saved.
    MalformedKey,
    /// The provider does not accept the key.
    KeyRejected,
    /// The system has no password store, or the user did not unlock it or did
    /// not let Hermit use it.
    KeyStoreUnavailable,
    /// The provider could not be reached.
    NoConnection,
    /// The provider went silent.
    TimedOut,
    /// Too many requests in a short time.
    RateLimited,
    /// The account is out of credit, or reached its spending limit.
    NoCredit,
    /// The provider has too much to do, or a problem of its own.
    Busy,
    /// The provider or its model declined.
    Refused,
    /// The text, or the answer to it, is more than the model can take.
    TooLong,
    /// The key cannot use the chosen model, or there is no such model.
    UnknownModel,
    /// The answer stopped before it was complete.
    Incomplete,
    /// The answer has nothing in it.
    Empty,
    /// Anything else. The provider often says what: see [`Error::detail`].
    Other,
}

impl Error {
    pub(crate) fn new(provider: Provider, kind: ErrorKind) -> Self {
        Self {
            provider,
            kind,
            detail: None,
        }
    }

    /// Adds what the provider said, cut down to one short line.
    pub(crate) fn with_detail(mut self, message: &str) -> Self {
        let mut line = message.split_whitespace().collect::<Vec<_>>().join(" ");
        if let Some((end, _)) = line.char_indices().nth(MAX_DETAIL) {
            line.truncate(end);
            line.push('…');
        }
        self.detail = (!line.is_empty()).then_some(line);
        self
    }

    pub fn provider(&self) -> Provider {
        self.provider
    }

    pub fn kind(&self) -> ErrorKind {
        self.kind
    }

    /// What the provider said about it, on one short line. Show it below the
    /// error, but do not log it: it may quote what was sent.
    pub fn detail(&self) -> Option<&str> {
        self.detail.as_deref()
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = self.provider.name();
        match self.kind {
            ErrorKind::NoKey => {
                write!(f, "Add an API key for {name} in Hermit Settings first.")
            }
            ErrorKind::MalformedKey => write!(
                f,
                "That is not an API key. Copy it from your {name} account as one piece."
            ),
            ErrorKind::KeyRejected => write!(
                f,
                "{name} did not accept your API key. Check it in Hermit Settings."
            ),
            ErrorKind::KeyStoreUnavailable => write!(
                f,
                "Hermit could not use your system's password store, where it keeps your API key \
                 for {name}. Check that it is running and unlocked."
            ),
            ErrorKind::NoConnection => {
                write!(f, "Could not reach {name}. Check your internet connection.")
            }
            ErrorKind::TimedOut => write!(f, "{name} stopped responding. Try again."),
            ErrorKind::RateLimited => write!(
                f,
                "{name} got too many requests with your API key. Wait a moment and try again."
            ),
            ErrorKind::NoCredit => write!(
                f,
                "Your {name} account is out of credit or reached its spending limit."
            ),
            ErrorKind::Busy => write!(
                f,
                "{name} is too busy or has a problem. Try again in a moment."
            ),
            ErrorKind::Refused => write!(f, "{name} declined to work on this text."),
            ErrorKind::TooLong => write!(f, "The text is too long for this model of {name}."),
            ErrorKind::UnknownModel => write!(
                f,
                "Your API key for {name} cannot use the chosen model. Choose another in Hermit \
                 Settings."
            ),
            ErrorKind::Incomplete => {
                write!(f, "The answer from {name} was cut off. Try again.")
            }
            ErrorKind::Empty => write!(f, "{name} gave an empty answer. Try again."),
            ErrorKind::Other => write!(f, "{name} could not do this."),
        }
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Error")
            .field("provider", &self.provider)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

impl std::error::Error for Error {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_providers_message_is_one_short_line() {
        let error = Error::new(Provider::OpenAi, ErrorKind::Other);
        assert_eq!(error.detail(), None);
        assert_eq!(error.clone().with_detail(" \n").detail(), None);
        assert_eq!(
            error.clone().with_detail("Bad\n  request.\n").detail(),
            Some("Bad request.")
        );
        let detail = error.with_detail(&"é".repeat(1000));
        assert_eq!(detail.detail().unwrap().chars().count(), MAX_DETAIL + 1);
    }

    #[test]
    fn the_providers_message_is_not_in_what_is_logged() {
        let error = Error::new(Provider::Claude, ErrorKind::Other).with_detail("quotes the text");
        assert!(!format!("{error}{error:?}{error:#}{error:#?}").contains("quotes"));
    }
}

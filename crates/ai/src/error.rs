//! Why an AI did not answer.

use std::fmt;

use crate::Provider;

/// Why an AI did not answer. Displays as whole sentences for the user, which
/// say what they can do about it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// No provider's tool was found.
    NothingInstalled,
    /// The tool of the provider the user chose was not found.
    NotInstalled(Provider),
    /// The tool is there, but the user is not signed in to it.
    SignedOut(Provider),
    /// The tool does not know what Hermit asks of it.
    Unsupported(Provider),
    /// The tool is there, but could not be run.
    NotStarted(Provider),
    /// The tool took too long.
    TimedOut(Provider),
    /// The tool failed, with what it said about it, if anything: about a
    /// reached usage limit, a lost connection or a model, for example.
    ///
    /// For the user's eyes only. It may repeat their text.
    Failed(Provider, Option<String>),
}

impl Error {
    /// Which error it is, for telemetry: nothing the tool said.
    pub(crate) fn id(&self) -> &'static str {
        match self {
            Self::NothingInstalled => "nothing_installed",
            Self::NotInstalled(_) => "not_installed",
            Self::SignedOut(_) => "signed_out",
            Self::Unsupported(_) => "unsupported",
            Self::NotStarted(_) => "not_started",
            Self::TimedOut(_) => "timed_out",
            Self::Failed(..) => "failed",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NothingInstalled => {
                let [claude, codex] = [Provider::Claude, Provider::OpenAi].map(Provider::tool);
                write!(
                    f,
                    "Hermit uses the AI you already have, through {claude} or {codex}. Install \
                     one of them, sign in to it, then try again."
                )
            }
            Self::NotInstalled(provider) => write!(
                f,
                "{} was not found. Install it, or choose another provider or its location in \
                 Hermit Settings, under AI.",
                provider.tool()
            ),
            Self::SignedOut(provider) => write!(
                f,
                "You are not signed in to {}. Run “{}” in a terminal, then try again.",
                provider.tool(),
                provider.sign_in_command()
            ),
            Self::Unsupported(provider) => write!(
                f,
                "Your version of {} does not work with Hermit. Update both, then try again.",
                provider.tool()
            ),
            Self::NotStarted(provider) => {
                write!(f, "Hermit could not start {}.", provider.tool())
            }
            Self::TimedOut(provider) => write!(
                f,
                "{} took too long. Try again, or select less text.",
                provider.tool()
            ),
            Self::Failed(provider, Some(message)) => {
                write!(f, "{} says: {message}", provider.tool())
            }
            Self::Failed(provider, None) => write!(
                f,
                "{} could not answer. Run it in a terminal to see what is wrong.",
                provider.tool()
            ),
        }
    }
}

impl std::error::Error for Error {}

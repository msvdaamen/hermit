//! The AI providers, and how the command line tool of each is asked.

mod claude;
mod codex;

use std::ffi::OsString;
use std::path::Path;

use crate::Error;

/// Who runs the AI: the user has a plan with them, and their command line tool
/// installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    /// Anthropic's, through Claude Code.
    Claude,
    /// The models behind ChatGPT, through Codex.
    OpenAi,
}

impl Provider {
    /// Every provider, the one to try first in front.
    pub const ALL: &[Self] = &[Self::Claude, Self::OpenAi];

    /// Its name, as people know it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::OpenAi => "OpenAI",
        }
    }

    /// The name of its command line tool.
    pub fn tool(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::OpenAi => "Codex",
        }
    }

    /// Names it in logs and telemetry.
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::OpenAi => "openai",
        }
    }

    /// The file name of the tool, without an extension.
    pub(crate) fn program(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::OpenAi => "codex",
        }
    }

    /// What signs the user in to the tool.
    pub(crate) fn sign_in_command(self) -> &'static str {
        match self {
            Self::Claude => "claude auth login",
            Self::OpenAi => "codex login",
        }
    }

    /// What to run the tool with so that it follows the instructions in the
    /// file `instructions` on the text it reads from its standard input.
    pub(crate) fn arguments(self, instructions: &Path) -> Vec<OsString> {
        match self {
            Self::Claude => claude::arguments(instructions),
            Self::OpenAi => codex::arguments(instructions),
        }
    }

    /// The answer in what the tool printed.
    pub(crate) fn answer(self, output: &Output) -> Result<String, Error> {
        let answer = match self {
            Self::Claude => claude::answer(output),
            Self::OpenAi => codex::answer(output),
        }?;
        if answer.trim().is_empty() {
            return Err(Error::Failed(self, None));
        }
        Ok(answer)
    }
}

/// What a tool printed, and whether it says it succeeded.
#[derive(Debug, Default)]
pub(crate) struct Output {
    pub succeeded: bool,
    pub stdout: String,
    pub stderr: String,
}

/// The longest message of a tool to show.
const MAX_MESSAGE_CHARS: usize = 300;

/// A tool's own message, made to fit on Hermit's page: on one line and not too
/// long. `None` when there is nothing in it.
fn message(text: &str) -> Option<String> {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        return None;
    }
    match line.char_indices().nth(MAX_MESSAGE_CHARS) {
        Some((end, _)) => Some(format!("{}…", &line[..end])),
        None => Some(line),
    }
}

/// Whether a tool stopped because it does not know one of Hermit's options:
/// `stderr` has one of the phrases it says so with.
fn refuses_options(stderr: &str, phrases: &[&str]) -> bool {
    let stderr = stderr.to_lowercase();
    phrases.iter().any(|phrase| stderr.contains(phrase))
}

#[cfg(test)]
mod tests {
    use super::{MAX_MESSAGE_CHARS, message};

    #[test]
    fn a_message_is_put_on_one_line_and_kept_short() {
        assert_eq!(message(" a\n\n b\t"), Some("a b".into()));
        assert_eq!(message(" \n"), None);
        let long = message(&"é".repeat(MAX_MESSAGE_CHARS + 1)).unwrap();
        assert_eq!(long.chars().count(), MAX_MESSAGE_CHARS + 1);
        assert!(long.ends_with('…'));
    }
}

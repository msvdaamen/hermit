//! Claude Code, run as `claude --print`: it answers once and exits.

use std::ffi::OsString;
use std::path::Path;

use serde::Deserialize;

use super::{Model, Output, message, refuses_options};
use crate::{Error, Provider};

/// The model to ask when the user chose none. Not the user's default for coding, which may be slow and
/// use up more of their plan, and not the smallest one, Haiku: that one is
/// barely faster here and dropped a sentence it should only have corrected.
const DEFAULT_MODEL: &str = "sonnet";
pub(super) const DEFAULT_MODEL_NAME: &str = "Sonnet";

/// The other models, from small to large. By names that mean the newest of
/// each, so a new one needs no new Hermit.
pub(super) fn models() -> Vec<Model> {
    [("haiku", "Haiku"), ("opus", "Opus"), ("fable", "Fable")]
        .map(|(id, name)| Model::new(id, name))
        .into()
}

/// Leaves out `--bare`, which would do much of this in one: it does not use the
/// plan the user is signed in with, only an API key.
pub(super) fn arguments(instructions: &Path, model: Option<&str>) -> Vec<OsString> {
    let mut arguments: Vec<OsString> = [
        "--print",
        "--output-format",
        "json",
        // Answers without thinking it over first.
        "--effort",
        "low",
        // No tools, so it can only answer.
        "--tools",
        "",
        // Without the user's hooks, plugins, instructions and MCP servers.
        "--safe-mode",
        "--strict-mcp-config",
        // Keeps the text out of the sessions Claude Code saves.
        "--no-session-persistence",
        "--model",
        model.unwrap_or(DEFAULT_MODEL),
        "--system-prompt-file",
    ]
    .map(Into::into)
    .into();
    arguments.push(instructions.into());
    arguments
}

/// The one JSON object it prints.
#[derive(Deserialize)]
struct Printed {
    is_error: bool,
    /// The answer, or what went wrong.
    #[serde(default)]
    result: String,
    /// Which kind of error, for some.
    #[serde(default)]
    api_error: Option<String>,
}

pub(super) fn answer(output: &Output) -> Result<String, Error> {
    const PROVIDER: Provider = Provider::Claude;

    let Ok(printed) = serde_json::from_str::<Printed>(&output.stdout) else {
        return Err(
            if refuses_options(&output.stderr, &["unknown option", "argument missing"]) {
                Error::Unsupported(PROVIDER)
            } else {
                Error::Failed(PROVIDER, message(&output.stderr))
            },
        );
    };
    if !printed.is_error && output.succeeded {
        return Ok(printed.result);
    }
    // Older versions do not say which kind of error it is.
    let is_signed_out =
        printed.api_error.as_deref() == Some("no_credential") || printed.result.contains("/login");
    Err(if is_signed_out {
        Error::SignedOut(PROVIDER)
    } else {
        Error::Failed(PROVIDER, message(&printed.result))
    })
}

#[cfg(test)]
mod tests {
    use super::{Output, answer};
    use crate::{Error, Provider};

    fn printed(succeeded: bool, stdout: &str) -> Output {
        Output {
            succeeded,
            stdout: stdout.into(),
            stderr: String::new(),
        }
    }

    #[test]
    fn the_answer_is_the_result() {
        let output = printed(
            true,
            r#"{"type":"result","is_error":false,"result":"Two\napples","usage":{}}"#,
        );
        assert_eq!(answer(&output), Ok("Two\napples".into()));
    }

    #[test]
    fn being_signed_out_is_told_from_other_errors() {
        for stdout in [
            r#"{"is_error":true,"api_error":"no_credential","result":"Not logged in"}"#,
            r#"{"is_error":true,"result":"Not logged in · Please run /login"}"#,
        ] {
            let error = answer(&printed(false, stdout)).unwrap_err();
            assert_eq!(error, Error::SignedOut(Provider::Claude), "{stdout}");
        }

        let limit = r#"{"is_error":true,"result":"You've hit your limit"}"#;
        assert_eq!(
            answer(&printed(false, limit)),
            Err(Error::Failed(
                Provider::Claude,
                Some("You've hit your limit".into())
            ))
        );
    }

    #[test]
    fn an_error_is_never_taken_for_an_answer() {
        // It may exit with success and still report an error, or the reverse.
        let error = r#"{"is_error":true,"result":"Overloaded"}"#;
        assert!(answer(&printed(true, error)).is_err());
        let failed = r#"{"is_error":false,"result":"Half an ans"}"#;
        assert!(answer(&printed(false, failed)).is_err());
        assert!(answer(&printed(true, "not JSON")).is_err());
    }

    #[test]
    fn a_version_without_an_option_is_unsupported() {
        let output = Output {
            stderr: "error: unknown option '--safe-mode'".into(),
            ..Output::default()
        };
        assert_eq!(answer(&output), Err(Error::Unsupported(Provider::Claude)));
    }
}

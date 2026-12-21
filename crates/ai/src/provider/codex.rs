//! Codex, run as `codex exec`: it answers once and exits.

use std::ffi::OsString;
use std::path::Path;

use serde::Deserialize;

use super::{Model, Output, message, refuses_options};
use crate::{Error, Provider};

/// Has Codex print the models it knows, which it does without being signed in.
pub(super) const LIST_MODELS: &[&str] = &["debug", "models"];

/// Without a `model`, it asks the one Codex uses by default.
///
/// Every option here is one that a version of Codex may not know, and Codex
/// refuses to run with those: add one only when it is worth that. Together
/// they more than halve what is sent along with the text.
pub(super) fn arguments(instructions: &Path, model: Option<&str>) -> Vec<OsString> {
    let mut arguments: Vec<OsString> = [
        "exec",
        "--json",
        // Keeps the text out of the sessions Codex saves.
        "--ephemeral",
        // Without the user's settings, rules, instructions and extensions.
        "--ignore-user-config",
        "--ignore-rules",
        "--disable",
        "hooks",
        "--disable",
        "plugins",
        "--disable",
        "apps",
        "--config",
        "project_doc_max_bytes=0",
        // Without a shell, so it can only answer. Were it to run something
        // after all, it could not change anything.
        "--disable",
        "shell_tool",
        "--sandbox",
        "read-only",
        // The folder it runs in is empty, and no Git repository.
        "--skip-git-repo-check",
        // Answers without thinking it over first.
        "--config",
        "model_reasoning_effort=\"low\"",
        "--config",
    ]
    .map(Into::into)
    .into();
    // Its value is TOML, where a JSON string means the same.
    let file = serde_json::Value::from(instructions.to_string_lossy());
    arguments.push(format!("model_instructions_file={file}").into());
    if let Some(model) = model {
        arguments.extend(["--model".into(), model.into()]);
    }
    // Reads the text from its standard input.
    arguments.push("-".into());
    arguments
}

/// The models in what [`LIST_MODELS`] prints, but for those Codex itself does
/// not offer. None when it cannot be read: the command is one for debugging,
/// so another version may print something else.
pub(super) fn models(output: &Output) -> Vec<Model> {
    #[derive(Deserialize)]
    struct Printed {
        models: Vec<Listed>,
    }

    #[derive(Deserialize)]
    struct Listed {
        slug: String,
        display_name: String,
        visibility: String,
    }

    match serde_json::from_str::<Printed>(&output.stdout) {
        Ok(printed) => printed
            .models
            .into_iter()
            .filter(|model| model.visibility == "list")
            .map(|model| Model::new(model.slug, model.display_name))
            .collect(),
        Err(error) => {
            tracing::warn!("could not read the models Codex lists: {error}");
            Vec::new()
        }
    }
}

/// The kinds of lines it prints that matter here, each a JSON object.
#[derive(Deserialize)]
#[serde(tag = "type")]
enum Line {
    #[serde(rename = "item.completed")]
    ItemCompleted { item: Item },
    #[serde(rename = "turn.completed")]
    TurnCompleted,
    #[serde(rename = "turn.failed")]
    TurnFailed { error: Failure },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum Item {
    #[serde(rename = "agent_message")]
    AgentMessage { text: String },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct Failure {
    message: String,
}

pub(super) fn answer(output: &Output) -> Result<String, Error> {
    const PROVIDER: Provider = Provider::OpenAi;

    let mut answer = None;
    let mut is_complete = false;
    // Other lines may be of a shape this does not know.
    for line in output.stdout.lines() {
        match serde_json::from_str(line) {
            // The last message is the answer.
            Ok(Line::ItemCompleted {
                item: Item::AgentMessage { text },
            }) => answer = Some(text),
            Ok(Line::TurnCompleted) => is_complete = true,
            Ok(Line::TurnFailed { error }) => {
                return Err(failure(&error.message));
            }
            Ok(Line::ItemCompleted { item: Item::Other } | Line::Other) | Err(_) => {}
        }
    }
    match answer {
        Some(answer) if is_complete && output.succeeded => Ok(answer),
        _ if refuses_options(
            &output.stderr,
            &[
                "unexpected argument",
                "unknown feature flag",
                "unknown configuration field",
            ],
        ) =>
        {
            Err(Error::Unsupported(PROVIDER))
        }
        // It prints warnings before the error.
        _ => Err(failure(
            output
                .stderr
                .lines()
                .rev()
                .find_map(|line| line.strip_prefix("Error: "))
                .unwrap_or_default(),
        )),
    }
}

/// The error for what Codex says went wrong.
fn failure(text: &str) -> Error {
    if text.contains("Not logged in") || text.contains("codex login") {
        Error::SignedOut(Provider::OpenAi)
    } else {
        Error::Failed(Provider::OpenAi, message(text))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{Model, Output, answer, arguments, models};
    use crate::{Error, Provider};

    const ANSWERED: &str = concat!(
        r#"{"type":"thread.started","thread_id":"1"}"#,
        "\n",
        r#"{"type":"item.completed","item":{"id":"0","type":"error","message":"A warning"}}"#,
        "\n",
        r#"{"type":"turn.started"}"#,
        "\n",
        r#"{"type":"item.completed","item":{"id":"1","type":"agent_message","text":"Two\napples"}}"#,
        "\n",
    );
    const COMPLETED: &str = r#"{"type":"turn.completed","usage":{"input_tokens":1}}"#;

    fn printed(succeeded: bool, stdout: impl Into<String>, stderr: &str) -> Output {
        Output {
            succeeded,
            stdout: stdout.into(),
            stderr: stderr.into(),
        }
    }

    #[test]
    fn the_answer_is_the_message_of_a_completed_turn() {
        let output = printed(true, format!("{ANSWERED}{COMPLETED}\n"), "WARNING: careful");
        assert_eq!(answer(&output), Ok("Two\napples".into()));
    }

    #[test]
    fn a_turn_that_did_not_complete_has_no_answer() {
        assert!(answer(&printed(true, ANSWERED, "")).is_err());
        assert!(answer(&printed(false, format!("{ANSWERED}{COMPLETED}"), "")).is_err());

        let failed =
            r#"{"type":"turn.failed","error":{"message":"The 'nope' model is not supported."}}"#;
        assert_eq!(
            answer(&printed(false, format!("{ANSWERED}{failed}"), "")),
            Err(Error::Failed(
                Provider::OpenAi,
                Some("The 'nope' model is not supported.".into())
            ))
        );
    }

    #[test]
    fn errors_before_the_turn_are_told_apart() {
        let error = |stderr| answer(&printed(false, "", stderr)).unwrap_err();
        assert_eq!(
            error(
                "WARNING: careful\nError: Not logged in. Run `codex login` or set CODEX_API_KEY."
            ),
            Error::SignedOut(Provider::OpenAi)
        );
        for stderr in [
            "error: unexpected argument '--ephemeral' found",
            "Error: Unknown feature flag: hooks",
            "Error: unknown configuration field `features.x` for -c/--config.",
        ] {
            assert_eq!(error(stderr), Error::Unsupported(Provider::OpenAi));
        }
        assert_eq!(
            error("WARNING: careful\nError: no space left"),
            Error::Failed(Provider::OpenAi, Some("no space left".into()))
        );
        assert_eq!(error("???"), Error::Failed(Provider::OpenAi, None));
    }

    #[test]
    fn the_path_of_the_instructions_is_quoted() {
        let arguments = arguments(Path::new(r#"C:\a "b"\i.md"#), None);
        assert!(arguments.contains(&r#"model_instructions_file="C:\\a \"b\"\\i.md""#.into()));
    }

    #[test]
    fn a_chosen_model_is_named_before_the_text() {
        let with_model = arguments(Path::new("i.md"), Some("gpt"));
        assert!(with_model.ends_with(&["--model".into(), "gpt".into(), "-".into()]));
        assert!(!arguments(Path::new("i.md"), None).contains(&"--model".into()));
    }

    #[test]
    fn the_models_codex_offers_are_listed() {
        let listed = r#"{"models": [
            {"slug": "gpt-2", "display_name": "GPT-2", "visibility": "list", "priority": 1},
            {"slug": "review", "display_name": "Review", "visibility": "hide", "priority": 2}
        ]}"#;
        assert_eq!(
            models(&printed(true, listed, "")),
            [Model::new("gpt-2", "GPT-2")]
        );
        assert!(models(&printed(false, "", "error: unrecognized subcommand")).is_empty());
    }
}

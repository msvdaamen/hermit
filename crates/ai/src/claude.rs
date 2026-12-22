//! Claude, through Anthropic's Messages API.
//!
//! See <https://platform.claude.com/docs/en/api/messages/create>.
//!
//! Requests ask for nothing to be stored: a conversation is kept only by the
//! models Anthropic says need it, and there is no setting for it in a request.
//! They do not ask for prompt caching either.

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Error, ErrorKind, Model, Provider, Question};

/// The middle one in size. A smaller one is faster and cheaper, but may leave
/// out a sentence, which is easy to miss once it has replaced the user's text.
pub(crate) const DEFAULT_MODEL: &str = "claude-sonnet-5-6";

pub(crate) const API_VERSION: &str = "2026-10-21";

/// How long an answer may get, in tokens, thinking included. The API wants a
/// limit; this is the most that every model in the list allows.
const MAX_TOKENS: u64 = 64_000;

pub(crate) fn request(question: &Question) -> Value {
    let mut request = json!({
        "model": question.model,
        "max_tokens": MAX_TOKENS,
        "stream": true,
        "system": question.instructions,
        "messages": [{"role": "user", "content": question.text}],
    });
    if takes_effort(&question.model) {
        // How much it thinks first, which is what takes the time. Thinking
        // cannot be turned off for every model.
        request["output_config"] = json!({"effort": "low"});
    }
    request
}

/// Whether requests to this model may say how much effort to make. All take
/// it, but for the last model from before there was such a thing.
fn takes_effort(model: &str) -> bool {
    !model.starts_with("claude-haiku-4-5")
}

/// An event in the stream of an answer. Others, such as `ping`, say nothing
/// that matters here, and new ones may be added.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Event {
    ContentBlockStart {
        content_block: Text,
    },
    ContentBlockDelta {
        delta: Text,
    },
    MessageDelta {
        delta: MessageDelta,
    },
    MessageStop,
    Error {
        error: Failure,
    },
    #[serde(other)]
    Other,
}

/// A part of the answer, or of something else, such as the model's thinking.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Text {
    #[serde(alias = "text_delta")]
    Text { text: String },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct MessageDelta {
    stop_reason: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Failure {
    r#type: String,
    message: String,
    details: Option<FailureDetails>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct FailureDetails {
    error_code: Option<String>,
}

/// Puts the answer together from the events of its stream.
pub(crate) fn read_answer(
    events: impl Iterator<Item = Result<String, Error>>,
) -> Result<String, Error> {
    let mut answer = String::new();
    let mut stop_reason = None;
    for event in events {
        let event = serde_json::from_str(&event?).map_err(|_| error(ErrorKind::Other))?;
        match event {
            Event::ContentBlockStart {
                content_block: Text::Text { text },
            }
            | Event::ContentBlockDelta {
                delta: Text::Text { text },
            } => answer.push_str(&text),
            Event::MessageDelta { delta } => stop_reason = delta.stop_reason.or(stop_reason),
            Event::MessageStop => {
                return match stop_reason.as_deref() {
                    Some("end_turn") => Ok(answer),
                    Some("refusal") => Err(error(ErrorKind::Refused)),
                    Some("max_tokens" | "model_context_window_exceeded") => {
                        Err(error(ErrorKind::TooLong))
                    }
                    _ => Err(error(ErrorKind::Incomplete)),
                };
            }
            Event::Error { error } => return Err(explain(None, &error)),
            Event::ContentBlockStart { .. } | Event::ContentBlockDelta { .. } | Event::Other => {}
        }
    }
    Err(error(ErrorKind::Incomplete))
}

/// Reads the response to a request that failed.
pub(crate) fn failure(status: u16, body: &str) -> Error {
    #[derive(Default, Deserialize)]
    struct Body {
        error: Failure,
    }
    let Body { error } = serde_json::from_str(body).unwrap_or_default();
    explain(Some(status), &error)
}

/// See <https://platform.claude.com/docs/en/api/errors>. A failure in the
/// middle of a stream has no status, only its type.
fn explain(status: Option<u16>, failure: &Failure) -> Error {
    let code = failure
        .details
        .as_ref()
        .and_then(|details| details.error_code.as_deref());
    let message = failure.message.as_str();
    let kind = match (failure.r#type.as_str(), status) {
        _ if code == Some("enforced_spend_limit_reached") => ErrorKind::NoCredit,
        ("billing_error", _) | (_, Some(402)) => ErrorKind::NoCredit,
        ("authentication_error", _) | (_, Some(401)) => ErrorKind::KeyRejected,
        ("rate_limit_error", _) | (_, Some(429)) => ErrorKind::RateLimited,
        ("request_too_large", _) | (_, Some(413)) => ErrorKind::TooLong,
        ("not_found_error", _) | (_, Some(404)) => ErrorKind::UnknownModel,
        ("timeout_error", _) | (_, Some(504)) => ErrorKind::TimedOut,
        ("overloaded_error" | "api_error", _) | (_, Some(500..)) => ErrorKind::Busy,
        // Only the message tells these apart from a mistake in the request.
        ("invalid_request_error", _) if message.starts_with("prompt is too long") => {
            ErrorKind::TooLong
        }
        ("invalid_request_error", _)
            if message.starts_with("You have reached your specified")
                || message.contains("credit balance is too low") =>
        {
            ErrorKind::NoCredit
        }
        _ => ErrorKind::Other,
    };
    error(kind).with_detail(message)
}

fn error(kind: ErrorKind) -> Error {
    Error::new(Provider::Claude, kind)
}

/// Picks the models that take the requests made here out of the list of all
/// models, which the API gives newest first.
pub(crate) fn read_models(list: &str) -> serde_json::Result<Vec<Model>> {
    #[derive(Deserialize)]
    struct List {
        data: Vec<Listed>,
    }
    #[derive(Deserialize)]
    struct Listed {
        id: String,
        display_name: String,
        max_tokens: Option<u64>,
        #[serde(default)]
        capabilities: Value,
    }
    let list: List = serde_json::from_str(list)?;
    Ok(list
        .data
        .into_iter()
        .filter(|model| {
            let has_low_effort =
                model.capabilities["effort"]["low"]["supported"].as_bool() == Some(true);
            let has_room = model.max_tokens.is_none_or(|max| max >= MAX_TOKENS);
            has_room && (has_low_effort || !takes_effort(&model.id))
        })
        .map(|model| Model::new(model.id, model.display_name))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Settings;

    fn answer(events: &[&str]) -> Result<String, Error> {
        read_answer(events.iter().map(|event| Ok((*event).to_owned())))
    }

    fn kind(events: &[&str]) -> ErrorKind {
        answer(events).unwrap_err().kind()
    }

    const START: &str = r#"{"type":"message_start","message":{"id":"msg_1","type":"message","role":"assistant","content":[],"stop_reason":null}}"#;
    const TEXT: &str =
        r#"{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"Hello"}}"#;
    const STOP: &str = r#"{"type":"message_stop"}"#;

    fn ending(stop_reason: &str) -> String {
        format!(
            r#"{{"type":"message_delta","delta":{{"stop_reason":"{stop_reason}","stop_sequence":null}},"usage":{{"output_tokens":15}}}}"#
        )
    }

    #[test]
    fn the_text_is_kept_apart_from_the_instructions() {
        let question = Question::new(&Settings::default(), "Fix it.", "Teh \"text\"");
        let request = request(&question);
        assert_eq!(request["model"], DEFAULT_MODEL);
        assert_eq!(request["stream"], true);
        assert_eq!(request["output_config"]["effort"], "low");
        assert_eq!(request["system"], question.instructions());
        assert_eq!(
            request["messages"],
            json!([{"role": "user", "content": "Teh \"text\""}])
        );
    }

    #[test]
    fn a_model_without_effort_is_not_sent_one() {
        let mut settings = Settings::default();
        settings.set_model(Provider::Claude, "claude-haiku-4-5-20251001");
        let request = request(&Question::new(&settings, "", ""));
        assert_eq!(request.get("output_config"), None);
    }

    #[test]
    fn reads_the_text_and_not_the_thinking() {
        let answer = answer(&[
            START,
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"","signature":""}}"#,
            r#"{"type":"ping"}"#,
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"Hmm"}}"#,
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"EqQ"}}"#,
            r#"{"type":"content_block_stop","index":0}"#,
            r#"{"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}"#,
            TEXT,
            r#"{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"\n“é”"}}"#,
            r#"{"type":"content_block_stop","index":1}"#,
            r#"{"type":"something_new","with":["anything"]}"#,
            &ending("end_turn"),
            STOP,
        ]);
        assert_eq!(answer.unwrap(), "Hello\n“é”");
    }

    #[test]
    fn a_partial_answer_is_an_error() {
        assert_eq!(kind(&[]), ErrorKind::Incomplete);
        assert_eq!(kind(&[START, TEXT]), ErrorKind::Incomplete);
        assert_eq!(
            kind(&[START, TEXT, &ending("end_turn")]),
            ErrorKind::Incomplete
        );
        assert_eq!(kind(&[START, TEXT, STOP]), ErrorKind::Incomplete);
        for (stop_reason, expected) in [
            ("max_tokens", ErrorKind::TooLong),
            ("model_context_window_exceeded", ErrorKind::TooLong),
            ("refusal", ErrorKind::Refused),
            ("pause_turn", ErrorKind::Incomplete),
            ("something_new", ErrorKind::Incomplete),
        ] {
            assert_eq!(
                kind(&[START, TEXT, &ending(stop_reason), STOP]),
                expected,
                "{stop_reason}"
            );
        }
    }

    #[test]
    fn a_failure_in_the_middle_of_the_stream_is_an_error() {
        let error = answer(&[
            START,
            TEXT,
            r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#,
        ])
        .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Busy);
        assert_eq!(error.detail(), Some("Overloaded"));
        assert_eq!(kind(&[START, "not JSON"]), ErrorKind::Other);
    }

    #[test]
    fn tells_failures_apart() {
        for (status, r#type, message, expected) in [
            (401, "authentication_error", "", ErrorKind::KeyRejected),
            (402, "billing_error", "", ErrorKind::NoCredit),
            (403, "permission_error", "", ErrorKind::Other),
            (404, "not_found_error", "", ErrorKind::UnknownModel),
            (413, "request_too_large", "", ErrorKind::TooLong),
            (429, "rate_limit_error", "", ErrorKind::RateLimited),
            (500, "api_error", "", ErrorKind::Busy),
            (504, "timeout_error", "", ErrorKind::TimedOut),
            (529, "overloaded_error", "", ErrorKind::Busy),
            (400, "invalid_request_error", "Bad.", ErrorKind::Other),
            (
                400,
                "invalid_request_error",
                "prompt is too long: 1000001 tokens > 1000000 maximum",
                ErrorKind::TooLong,
            ),
            (
                400,
                "invalid_request_error",
                "You have reached your specified API usage limits.",
                ErrorKind::NoCredit,
            ),
        ] {
            let body = json!({"type": "error", "error": {"type": r#type, "message": message}});
            let error = failure(status, &body.to_string());
            assert_eq!(error.kind(), expected, "{status} {type} {message}");
        }

        let spend_limit = r#"{"type":"error","error":{"type":"rate_limit_error","message":"You have reached your API usage limits","details":{"error_code":"enforced_spend_limit_reached"}}}"#;
        assert_eq!(failure(429, spend_limit).kind(), ErrorKind::NoCredit);

        // Not from the API itself.
        assert_eq!(failure(502, "<html>").kind(), ErrorKind::Busy);
        assert_eq!(failure(413, "").kind(), ErrorKind::TooLong);
        assert_eq!(failure(302, "").kind(), ErrorKind::Other);
    }

    #[test]
    fn lists_the_models_that_take_the_requests() {
        let effort = json!({"effort": {"supported": true, "low": {"supported": true}}});
        let no_effort = json!({"effort": {"supported": false, "low": {"supported": false}}});
        let list = json!({
            "data": [
                {"type": "model", "id": "claude-new-9", "display_name": "Claude New 9",
                 "max_tokens": 128_000, "capabilities": effort},
                {"type": "model", "id": "claude-odd-9", "display_name": "Claude Odd 9",
                 "max_tokens": 128_000, "capabilities": no_effort},
                {"type": "model", "id": "claude-short-9", "display_name": "Claude Short 9",
                 "max_tokens": 32_000, "capabilities": effort},
                {"type": "model", "id": "claude-unknown-9", "display_name": "Claude Unknown 9",
                 "max_tokens": null, "capabilities": null},
                {"type": "model", "id": "claude-haiku-4-5-20251001",
                 "display_name": "Claude Haiku 4.5",
                 "max_tokens": 64_000, "capabilities": no_effort},
            ],
            "has_more": false,
        });
        assert_eq!(
            read_models(&list.to_string()).unwrap(),
            [
                Model::new("claude-new-9", "Claude New 9"),
                Model::new("claude-haiku-4-5-20251001", "Claude Haiku 4.5"),
            ]
        );
        assert!(read_models("{}").is_err());
    }
}

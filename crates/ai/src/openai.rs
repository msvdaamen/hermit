//! OpenAI, through its Responses API.
//!
//! See <https://developers.openai.com/api/reference/resources/responses/methods/create>.
//!
//! Requests ask for as little to be stored as they can: `store` is off, or
//! OpenAI would keep the text and the answer for at least 30 days, and so is
//! prompt caching where that can be turned off. OpenAI may still keep both for
//! up to 30 days to look for abuse.

use std::cmp::Reverse;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Error, ErrorKind, Model, Provider, Question};

/// The middle one in size, for the same reason as Claude's.
pub(crate) const DEFAULT_MODEL: &str = "gpt-6.1-terra";

pub(crate) fn request(question: &Question) -> Value {
    let mut request = json!({
        "model": question.model,
        "stream": true,
        "store": false,
        // How much it thinks first, which is what takes the time. Some models
        // can do without, but not all.
        "reasoning": {"effort": "low"},
        "instructions": question.instructions,
        "input": [{"role": "user", "content": question.text}],
    });
    if version(&question.model).is_some_and(|(version, _)| version >= (5, 6)) {
        // Caches only what is marked, which is nothing. Older models refuse
        // the setting.
        request["prompt_cache_options"] = json!({"mode": "explicit"});
    }
    request
}

/// Reads an id such as `gpt-6.1-terra` as its version, `(6, 1)`, and what
/// comes after it, `terra`, or nothing.
fn version(id: &str) -> Option<((u32, u32), &str)> {
    let id = id.strip_prefix("gpt-")?;
    let (version, name) = id.split_once('-').unwrap_or((id, ""));
    let (major, minor) = version.split_once('.').unwrap_or((version, "0"));
    Some(((major.parse().ok()?, minor.parse().ok()?), name))
}

/// Whether the model with this id takes the requests made here. The list of
/// models says no more than their ids, so this goes by how OpenAI names them:
/// a version, and at most one word.
fn is_offered(id: &str) -> bool {
    /// Models for something else, or that think for minutes.
    const LEFT_OUT: [&str; 6] = ["pro", "codex", "cyber", "image", "audio", "realtime"];
    // Older ones cannot be told how much to think. Those whose name goes on,
    // such as `gpt-5.4-2026-03-05`, are mostly dated copies of another.
    version(id).is_some_and(|(version, name)| {
        version >= (5, 0)
            && name.chars().all(|c| c.is_ascii_lowercase())
            && !LEFT_OUT.contains(&name)
    })
}

/// An event in the stream of an answer. The last one has the whole answer, so
/// the ones before it, with a few words each, are only a sign of life.
#[derive(Deserialize)]
#[serde(tag = "type")]
enum Event {
    #[serde(rename = "response.completed")]
    Completed { response: Response },
    #[serde(rename = "response.incomplete")]
    Incomplete { response: Response },
    #[serde(rename = "response.failed")]
    Failed { response: Response },
    /// What went wrong is in the event itself or, as in the response to a
    /// request that failed, in its `error`.
    #[serde(rename = "error")]
    Error {
        error: Option<Failure>,
        #[serde(flatten)]
        failure: Failure,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct Response {
    #[serde(default)]
    output: Vec<Output>,
    error: Option<Failure>,
    incomplete_details: Option<IncompleteDetails>,
}

#[derive(Deserialize)]
struct IncompleteDetails {
    reason: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Output {
    Message {
        content: Vec<Content>,
        phase: Option<String>,
    },
    /// Such as the model's thinking.
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Content {
    OutputText {
        text: String,
    },
    Refusal,
    #[serde(other)]
    Other,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Failure {
    code: Option<String>,
    r#type: Option<String>,
    message: Option<String>,
}

/// Reads the answer from the events of its stream.
pub(crate) fn read_answer(
    events: impl Iterator<Item = Result<String, Error>>,
) -> Result<String, Error> {
    for event in events {
        let event = serde_json::from_str(&event?).map_err(|_| error(ErrorKind::Other))?;
        match event {
            Event::Completed { response } => return text(response.output),
            Event::Incomplete { response } => {
                let reason = response
                    .incomplete_details
                    .and_then(|details| details.reason);
                return Err(error(match reason.as_deref() {
                    Some("max_output_tokens") => ErrorKind::TooLong,
                    Some("content_filter") => ErrorKind::Refused,
                    _ => ErrorKind::Incomplete,
                }));
            }
            Event::Failed { response } => {
                return Err(explain(None, &response.error.unwrap_or_default()));
            }
            Event::Error { error, failure } => {
                return Err(explain(None, &error.unwrap_or(failure)));
            }
            Event::Other => {}
        }
    }
    Err(error(ErrorKind::Incomplete))
}

/// The text of a complete answer, without what the model says about its work.
fn text(output: Vec<Output>) -> Result<String, Error> {
    let mut answer = String::new();
    for output in output {
        let Output::Message { content, phase } = output else {
            continue;
        };
        for content in content {
            match content {
                Content::OutputText { text } if phase.as_deref() != Some("commentary") => {
                    answer.push_str(&text);
                }
                Content::Refusal => return Err(error(ErrorKind::Refused)),
                Content::OutputText { .. } | Content::Other => {}
            }
        }
    }
    Ok(answer)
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

/// See <https://developers.openai.com/api/docs/guides/error-codes>. A failure
/// in the middle of a stream has no status, only its code.
fn explain(status: Option<u16>, failure: &Failure) -> Error {
    let code = failure.code.as_deref().unwrap_or_default();
    let r#type = failure.r#type.as_deref().unwrap_or_default();
    let kind = match (code, status) {
        (
            "credit_balance_exhausted"
            | "insufficient_quota"
            | "organization_spend_limit_exceeded"
            | "project_spend_limit_exceeded"
            | "api_key_spend_limit_exceeded"
            | "organization_usage_limit_exceeded",
            _,
        ) => ErrorKind::NoCredit,
        _ if r#type == "insufficient_quota" => ErrorKind::NoCredit,
        ("invalid_api_key", _) | (_, Some(401)) => ErrorKind::KeyRejected,
        ("rate_limit_exceeded" | "slow_down", _) | (_, Some(429)) => ErrorKind::RateLimited,
        ("context_length_exceeded", _) | (_, Some(413)) => ErrorKind::TooLong,
        ("invalid_prompt" | "misalignment_policy_violation" | "bio_policy", _) => {
            ErrorKind::Refused
        }
        ("model_not_found", _) | (_, Some(404)) => ErrorKind::UnknownModel,
        (_, Some(504)) => ErrorKind::TimedOut,
        ("server_error" | "server_is_overloaded", _) | (_, Some(500..)) => ErrorKind::Busy,
        _ => ErrorKind::Other,
    };
    error(kind).with_detail(failure.message.as_deref().unwrap_or_default())
}

fn error(kind: ErrorKind) -> Error {
    Error::new(Provider::OpenAi, kind)
}

/// Picks the models that take the requests made here out of the list of all
/// models, and puts the newest first: the API promises no order.
pub(crate) fn read_models(list: &str) -> serde_json::Result<Vec<Model>> {
    #[derive(Deserialize)]
    struct List {
        data: Vec<Listed>,
    }
    #[derive(Deserialize)]
    struct Listed {
        id: String,
        /// In seconds since 1970.
        #[serde(default)]
        created: i64,
    }
    let mut list: List = serde_json::from_str(list)?;
    list.data.sort_by_key(|model| Reverse(model.created));
    Ok(list
        .data
        .into_iter()
        .filter(|model| is_offered(&model.id))
        .map(|model| {
            let name = name(&model.id);
            Model::new(model.id, name)
        })
        .collect())
}

/// The name OpenAI gives the model with this id: `GPT-6.1 Terra` for
/// `gpt-6.1-terra`. The API does not say it.
fn name(id: &str) -> String {
    let Some((_, word)) = version(id) else {
        return id.to_owned();
    };
    let number = id
        .trim_start_matches("gpt-")
        .trim_end_matches(word)
        .trim_end_matches('-');
    let mut name = format!("GPT-{number}");
    let mut letters = word.chars();
    if let Some(first) = letters.next() {
        name.push(' ');
        name.push(first.to_ascii_uppercase());
        name.push_str(letters.as_str());
    }
    name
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

    const CREATED: &str = r#"{"type":"response.created","response":{"id":"resp_1","status":"in_progress","error":null,"incomplete_details":null,"output":[]},"sequence_number":0}"#;
    const TEXT: &str = r#"{"type":"response.output_text.delta","item_id":"msg_1","output_index":0,"content_index":0,"delta":"Hel","logprobs":[],"sequence_number":4}"#;

    fn completed(output: Value) -> String {
        json!({
            "type": "response.completed",
            "sequence_number": 9,
            "response": {
                "id": "resp_1", "status": "completed", "error": null,
                "incomplete_details": null, "output": output,
            },
        })
        .to_string()
    }

    fn for_model(id: &str) -> Value {
        let mut settings = Settings::default();
        settings.set_provider(Provider::OpenAi);
        settings.set_model(Provider::OpenAi, id);
        request(&Question::new(&settings, "Fix it.", "Teh \"text\""))
    }

    #[test]
    fn the_text_is_kept_apart_from_the_instructions() {
        let request = for_model(DEFAULT_MODEL);
        assert_eq!(request["model"], DEFAULT_MODEL);
        assert_eq!(request["stream"], true);
        assert_eq!(request["reasoning"]["effort"], "low");
        let instructions = request["instructions"].as_str().unwrap();
        assert!(instructions.starts_with("Fix it.") && !instructions.contains("Teh"));
        assert_eq!(
            request["input"],
            json!([{"role": "user", "content": "Teh \"text\""}])
        );
    }

    #[test]
    fn asks_not_to_store_the_text() {
        for model in [DEFAULT_MODEL, "gpt-5.6-sol", "gpt-10"] {
            let request = for_model(model);
            assert_eq!(request["store"], false);
            assert_eq!(request["prompt_cache_options"]["mode"], "explicit");
        }
        // These refuse the setting for caching.
        for model in ["gpt-5.5", "gpt-5.4-mini", "unknown"] {
            let request = for_model(model);
            assert_eq!(request["store"], false);
            assert_eq!(request.get("prompt_cache_options"), None);
        }
    }

    #[test]
    fn reads_the_answer_and_nothing_else() {
        let answer = answer(&[
            CREATED,
            TEXT,
            r#"{"type":"something.new","with":["anything"]}"#,
            &completed(json!([
                {"type": "reasoning", "id": "rs_1", "summary": [], "encrypted_content": "gAA"},
                {"type": "message", "role": "assistant", "phase": "commentary",
                 "content": [{"type": "output_text", "text": "Let me see.", "annotations": []}]},
                {"type": "message", "role": "assistant", "phase": "final_answer",
                 "content": [{"type": "output_text", "text": "Hello\n“é”", "annotations": []}]},
            ])),
        ]);
        assert_eq!(answer.unwrap(), "Hello\n“é”");
    }

    #[test]
    fn a_partial_answer_is_an_error() {
        assert_eq!(kind(&[]), ErrorKind::Incomplete);
        assert_eq!(kind(&[CREATED, TEXT]), ErrorKind::Incomplete);
        for (reason, expected) in [
            ("max_output_tokens", ErrorKind::TooLong),
            ("content_filter", ErrorKind::Refused),
            ("something_new", ErrorKind::Incomplete),
        ] {
            let event = json!({
                "type": "response.incomplete",
                "response": {
                    "status": "incomplete", "error": null,
                    "incomplete_details": {"reason": reason},
                    "output": [{"type": "message", "content": [
                        {"type": "output_text", "text": "Hel"},
                    ]}],
                },
            });
            assert_eq!(kind(&[CREATED, TEXT, &event.to_string()]), expected);
        }
    }

    #[test]
    fn a_refusal_is_an_error() {
        let refusal = completed(json!([
            {"type": "message", "role": "assistant",
             "content": [{"type": "refusal", "refusal": "I can't help with that."}]},
        ]));
        assert_eq!(kind(&[CREATED, &refusal]), ErrorKind::Refused);
    }

    #[test]
    fn a_failure_in_the_middle_of_the_stream_is_an_error() {
        let failed = answer(&[
            CREATED,
            TEXT,
            r#"{"type":"response.failed","response":{"status":"failed","error":{"code":"server_error","message":"The model failed."},"incomplete_details":null,"output":[]}}"#,
        ])
        .unwrap_err();
        assert_eq!(failed.kind(), ErrorKind::Busy);
        assert_eq!(failed.detail(), Some("The model failed."));
        assert_eq!(
            kind(&[
                CREATED,
                r#"{"type":"error","code":"rate_limit_exceeded","message":"Slow down","param":null}"#
            ]),
            ErrorKind::RateLimited
        );
        let nested = answer(&[
            CREATED,
            r#"{"type":"error","sequence_number":2,"error":{"type":"insufficient_quota","code":null,"message":"No quota."}}"#,
        ])
        .unwrap_err();
        assert_eq!(nested.kind(), ErrorKind::NoCredit);
        assert_eq!(nested.detail(), Some("No quota."));
        assert_eq!(kind(&[CREATED, "not JSON"]), ErrorKind::Other);
    }

    #[test]
    fn tells_failures_apart() {
        for (status, code, expected) in [
            (401, "invalid_api_key", ErrorKind::KeyRejected),
            (400, "context_length_exceeded", ErrorKind::TooLong),
            (400, "invalid_prompt", ErrorKind::Refused),
            (400, "unsupported_value", ErrorKind::Other),
            (403, "unsupported_country", ErrorKind::Other),
            (404, "model_not_found", ErrorKind::UnknownModel),
            (429, "rate_limit_exceeded", ErrorKind::RateLimited),
            (429, "slow_down", ErrorKind::RateLimited),
            (429, "credit_balance_exhausted", ErrorKind::NoCredit),
            (429, "project_spend_limit_exceeded", ErrorKind::NoCredit),
            (500, "server_error", ErrorKind::Busy),
            (503, "server_is_overloaded", ErrorKind::Busy),
        ] {
            let body =
                json!({"error": {"message": "Why.", "type": "x", "param": null, "code": code}});
            let error = failure(status, &body.to_string());
            assert_eq!(error.kind(), expected, "{status} {code}");
            assert_eq!(error.detail(), Some("Why."));
        }

        let no_quota = r#"{"error":{"message":"","type":"insufficient_quota","code":null}}"#;
        assert_eq!(failure(429, no_quota).kind(), ErrorKind::NoCredit);

        // Not from the API itself.
        assert_eq!(failure(502, "<html>").kind(), ErrorKind::Busy);
        assert_eq!(failure(302, "").kind(), ErrorKind::Other);
    }

    #[test]
    fn lists_the_models_that_take_the_requests() {
        let ids = [
            "gpt-7.1-nova",
            "gpt-6.3-astra",
            "gpt-6-luna",
            "gpt-5.5",
            "gpt-5.4-mini",
            // Not these.
            "gpt-5.5-pro",
            "gpt-5.4-2026-03-05",
            "gpt-5.4-mini-2026-03-17",
            "gpt-5.3-codex",
            "gpt-6.2-cyber",
            "gpt-4.1",
            "gpt-4o-mini",
            "gpt-image-2.6-flare",
            "gpt-realtime-2.1",
            "gpt-audio-1.5",
            "gpt-live-1.2",
            "gpt-transcribe",
            "gpt-oss-120b",
            "chat-latest",
            "text-embedding-3-small",
            "omni-moderation-latest",
            "ft:gpt-4.1:me::1",
        ];
        let data: Vec<Value> = ids
            .iter()
            .map(|id| json!({"id": id, "object": "model", "created": 1, "owned_by": "openai"}))
            .collect();
        let list = json!({"object": "list", "data": data}).to_string();
        assert_eq!(
            read_models(&list).unwrap(),
            [
                Model::new("gpt-7.1-nova", "GPT-7.1 Nova"),
                Model::new("gpt-6.3-astra", "GPT-6.3 Astra"),
                Model::new("gpt-6-luna", "GPT-6 Luna"),
                Model::new("gpt-5.5", "GPT-5.5"),
                Model::new("gpt-5.4-mini", "GPT-5.4 Mini"),
            ]
        );
        assert!(read_models("{}").is_err());

        let shuffled = r#"{"data":[{"id":"gpt-5.5","created":1},{"id":"gpt-6.1-terra","created":3},{"id":"gpt-6-luna","created":2}]}"#;
        let models = read_models(shuffled).unwrap();
        let ids: Vec<&str> = models.iter().map(Model::id).collect();
        assert_eq!(ids, ["gpt-6.1-terra", "gpt-6-luna", "gpt-5.5"]);
    }
}

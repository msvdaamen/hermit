//! Claude, through Anthropic's [Messages API].
//!
//! [Messages API]: https://platform.claude.com/docs/en/api/messages

use serde_json::{Value, json};

use super::{MAX_TOKENS, Model, Provider};
use crate::http::Call;
use crate::key::Key;
use crate::{Error, Request};

/// Sonnet, by its id and name. A smaller model, Haiku, is hardly faster, and
/// left out a sentence of a text it was to correct.
pub(super) const DEFAULT_MODEL: (&str, &str) = ("claude-sonnet-5-5", "Claude Sonnet 5.5");

const API: &str = "https://api.anthropic.com/v1";

/// The version of the API this is written for.
const VERSION: &str = "2026-10-21";

fn headers(key: &Key) -> Vec<(&'static str, String)> {
    vec![
        ("x-api-key", key.secret().to_owned()),
        ("anthropic-version", VERSION.to_owned()),
    ]
}

pub(super) fn ask(model: &str, request: &Request, key: &Key) -> Call {
    Call {
        url: format!("{API}/messages"),
        headers: headers(key),
        body: Some(json!({
            "model": model,
            "max_tokens": MAX_TOKENS,
            // The user waits for it.
            "output_config": { "effort": "low" },
            "system": request.instructions(),
            "messages": [{ "role": "user", "content": request.text() }],
            "stream": true,
        })),
    }
}

/// Puts the answer together from the `events` of the stream. Part of one would
/// pass for all of it, so the stream has to say that it is whole.
pub(super) fn answer(events: &Value) -> Result<String, Error> {
    let mut answer = String::new();
    for event in events.as_array().into_iter().flatten() {
        match event["type"].as_str() {
            // The other kinds of delta are of what it thinks.
            Some("content_block_delta") => {
                answer.push_str(event["delta"]["text"].as_str().unwrap_or_default());
            }
            Some("message_delta") => match event["delta"]["stop_reason"].as_str() {
                Some("refusal") => return Err(Error::Declined(Provider::Claude)),
                Some("max_tokens" | "model_context_window_exceeded") => {
                    return Err(Error::TooLong(Provider::Claude));
                }
                _ => {}
            },
            Some("message_stop") => return Ok(answer),
            Some("error") => {
                let error = &event["error"];
                let is_passing = matches!(
                    error["type"].as_str(),
                    Some("overloaded_error" | "api_error")
                );
                return Err(if is_passing {
                    Error::Busy(Provider::Claude)
                } else {
                    Provider::Claude.failed(error)
                });
            }
            _ => {}
        }
    }
    Err(Error::NotReached(Provider::Claude))
}

pub(super) fn list_models(key: &Key) -> Call {
    Call {
        url: format!("{API}/models?limit=1000"),
        headers: headers(key),
        body: None,
    }
}

/// Those that know the effort [`ask`] asks for: older ones refuse it.
pub(super) fn models(body: &Value) -> Vec<Model> {
    body["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|model| model["capabilities"]["effort"]["low"]["supported"] == true)
        .filter_map(|model| {
            Some(Model::new(
                model["id"].as_str()?,
                model["display_name"].as_str()?,
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{answer, ask, models};
    use crate::key::Key;
    use crate::{Error, Provider, Request};

    #[test]
    fn the_text_is_kept_apart_from_the_instructions() {
        let request = Request::new("Correct it.", "helo");
        let call = ask("claude-test", &request, &Key::new("sk-1").unwrap());
        assert!(call.headers.contains(&("x-api-key", "sk-1".into())));
        let body = call.body.unwrap();
        assert_eq!(body["model"], "claude-test");
        assert_eq!(body["system"], "Correct it.");
        assert_eq!(
            body["messages"],
            json!([{ "role": "user", "content": "helo" }])
        );
    }

    /// The events of a stream that says `hello` and stops for `reason`.
    fn events(reason: &str) -> Vec<Value> {
        let delta = |delta: Value| json!({ "type": "content_block_delta", "delta": delta });
        vec![
            json!({ "type": "message_start", "message": { "content": [] } }),
            json!({ "type": "content_block_start", "content_block": { "type": "thinking" } }),
            delta(json!({ "type": "thinking_delta", "thinking": "Hm." })),
            delta(json!({ "type": "signature_delta", "signature": "x" })),
            json!({ "type": "content_block_start", "content_block": { "type": "text", "text": "" } }),
            delta(json!({ "type": "text_delta", "text": "hel" })),
            json!({ "type": "ping" }),
            delta(json!({ "type": "text_delta", "text": "lo" })),
            json!({ "type": "message_delta", "delta": { "stop_reason": reason } }),
            json!({ "type": "message_stop" }),
        ]
    }

    #[test]
    fn the_answer_is_the_text_without_the_thinking() {
        assert_eq!(answer(&events("end_turn").into()), Ok("hello".into()));
    }

    #[test]
    fn half_an_answer_is_none() {
        let mut cut_off = events("end_turn");
        cut_off.pop();
        let fails = |kind: &str| {
            let mut events = events("end_turn");
            events.truncate(6);
            let error = json!({ "type": kind, "message": "No." });
            events.push(json!({ "type": "error", "error": error }));
            events
        };
        for (events, error) in [
            (events("max_tokens"), Error::TooLong(Provider::Claude)),
            (events("refusal"), Error::Declined(Provider::Claude)),
            (cut_off, Error::NotReached(Provider::Claude)),
            (fails("overloaded_error"), Error::Busy(Provider::Claude)),
            (
                fails("invalid_request_error"),
                Error::Failed(Provider::Claude, Some("No.".into())),
            ),
        ] {
            assert_eq!(answer(&events.into()), Err(error));
        }
    }

    #[test]
    fn models_that_would_refuse_the_question_are_left_out() {
        let model = |id: &str, effort: bool| {
            json!({
                "id": id,
                "display_name": id.to_uppercase(),
                "capabilities": {
                    "effort": { "supported": effort, "low": { "supported": effort } },
                },
            })
        };
        let body = json!({
            "data": [model("new", true), model("old", false), { "id": "odd" }],
        });
        let models = models(&body);
        assert_eq!(models.len(), 1);
        assert_eq!((models[0].id(), models[0].name()), ("new", "NEW"));
    }
}

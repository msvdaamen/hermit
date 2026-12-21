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
        })),
    }
}

pub(super) fn answer(body: &Value) -> Result<String, Error> {
    match body["stop_reason"].as_str() {
        Some("refusal") => return Err(Error::Declined(Provider::Claude)),
        // Part of an answer would pass for all of it.
        Some("max_tokens" | "model_context_window_exceeded") => {
            return Err(Error::TooLong(Provider::Claude));
        }
        _ => {}
    }
    Ok(body["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|block| block["type"] == "text")
        .filter_map(|block| block["text"].as_str())
        .collect())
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
    use serde_json::json;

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

    #[test]
    fn the_answer_is_the_text_without_the_thinking() {
        let body = json!({
            "stop_reason": "end_turn",
            "content": [
                { "type": "thinking", "thinking": "Hm.", "signature": "" },
                { "type": "text", "text": "hel" },
                { "type": "text", "text": "lo" },
            ],
        });
        assert_eq!(answer(&body), Ok("hello".into()));
    }

    #[test]
    fn half_an_answer_is_none() {
        let content = json!([{ "type": "text", "text": "hel" }]);
        for (reason, error) in [
            ("max_tokens", Error::TooLong(Provider::Claude)),
            ("refusal", Error::Declined(Provider::Claude)),
        ] {
            let body = json!({ "stop_reason": reason, "content": content });
            assert_eq!(answer(&body), Err(error));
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

//! OpenAI, through its [Responses API].
//!
//! [Responses API]: https://developers.openai.com/api/docs/guides/text

use serde_json::{Value, json};

use super::{MAX_TOKENS, Model, Provider};
use crate::http::Call;
use crate::key::Key;
use crate::{Error, Request};

/// Their model for everyday work, by its id and name. A smaller one, Luna, left
/// out a sentence of a text it was to correct.
pub(super) const DEFAULT_MODEL: (&str, &str) = ("gpt-6.2-sol", "GPT-6.2 Sol");

const API: &str = "https://api.openai.com/v1";

fn headers(key: &Key) -> Vec<(&'static str, String)> {
    vec![("authorization", format!("Bearer {}", key.secret()))]
}

pub(super) fn ask(model: &str, request: &Request, key: &Key) -> Call {
    Call {
        url: format!("{API}/responses"),
        headers: headers(key),
        body: Some(json!({
            "model": model,
            "max_output_tokens": MAX_TOKENS,
            // The user waits for it.
            "reasoning": { "effort": "low" },
            "instructions": request.instructions(),
            "input": request.text(),
            // Not kept to go on from later, as it is by default.
            "store": false,
            "stream": true,
        })),
    }
}

/// Reads the answer from the `events` of the stream. The last one has all of
/// it; without that one it was cut off.
pub(super) fn answer(events: &Value) -> Result<String, Error> {
    let last = events
        .as_array()
        .into_iter()
        .flatten()
        .find(|event| {
            matches!(
                event["type"].as_str(),
                Some("response.completed" | "response.incomplete" | "response.failed" | "error")
            )
        })
        .ok_or(Error::NotReached(Provider::OpenAi))?;
    if last["type"] == "error" {
        return Err(Provider::OpenAi.failed(last));
    }
    read_response(&last["response"])
}

fn read_response(body: &Value) -> Result<String, Error> {
    match body["status"].as_str() {
        // Part of an answer would pass for all of it.
        Some("incomplete") => {
            let is_filtered = body["incomplete_details"]["reason"] == "content_filter";
            return Err(if is_filtered {
                Error::Declined(Provider::OpenAi)
            } else {
                Error::TooLong(Provider::OpenAi)
            });
        }
        Some("failed") => return Err(Error::Busy(Provider::OpenAi)),
        _ => {}
    }
    let parts: Vec<&Value> = body["output"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["type"] == "message")
        .filter_map(|item| item["content"].as_array())
        .flatten()
        .collect();
    if parts.iter().any(|part| part["type"] == "refusal") {
        return Err(Error::Declined(Provider::OpenAi));
    }
    Ok(parts
        .iter()
        .filter(|part| part["type"] == "output_text")
        .filter_map(|part| part["text"].as_str())
        .collect())
}

pub(super) fn list_models(key: &Key) -> Call {
    Call {
        url: format!("{API}/models"),
        headers: headers(key),
        body: None,
    }
}

/// Those that work on text and can be told how long to think, the newest first.
/// The list has every model, for sound and images too, and says nothing about
/// them but their ids.
pub(super) fn models(body: &Value) -> Vec<Model> {
    let mut models: Vec<_> = body["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|model| {
            let id = model["id"].as_str()?;
            let (version, name) = read_id(id)?;
            Some((version, Model::new(id, name)))
        })
        .collect();
    models.sort_by(|(a, model_a), (b, model_b)| b.cmp(a).then(model_a.id().cmp(model_b.id())));
    models.into_iter().map(|(_, model)| model).collect()
}

/// The version and name of a model with an id like `gpt-6.2-sol`. `None` for
/// others: a version as of some day (`gpt-6-2026-02-03`), one for another kind
/// of work (`gpt-image-2`), or one from before GPT-5, which cannot be told how
/// long to think.
fn read_id(id: &str) -> Option<((u32, u32), String)> {
    /// The last one thinks long, whatever it is told.
    const OTHER_WORK: &[&str] = &[
        "audio",
        "chat",
        "codex",
        "image",
        "live",
        "realtime",
        "search",
        "transcribe",
        "tts",
        "pro",
    ];

    let mut parts = id.strip_prefix("gpt-")?.split('-');
    let version = parts.next()?;
    let (major, minor) = version.split_once('.').unwrap_or((version, "0"));
    let number = (major.parse().ok()?, minor.parse().ok()?);
    let variant = parts.next();
    let is_listed = number.0 >= 5
        && parts.next().is_none()
        && variant.is_none_or(|variant| {
            !variant.is_empty()
                && variant.bytes().all(|byte| byte.is_ascii_lowercase())
                && !OTHER_WORK.contains(&variant)
        });
    is_listed.then(|| {
        let mut name = format!("GPT-{version}");
        if let Some(variant) = variant {
            let (first, rest) = variant.split_at(1);
            name.push(' ');
            name.push_str(&first.to_uppercase());
            name.push_str(rest);
        }
        (number, name)
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{DEFAULT_MODEL, answer, ask, models, read_id};
    use crate::key::Key;
    use crate::{Error, Provider, Request};

    #[test]
    fn the_text_is_kept_apart_from_the_instructions_and_not_stored() {
        let request = Request::new("Correct it.", "helo");
        let call = ask("gpt-test", &request, &Key::new("sk-1").unwrap());
        assert!(
            call.headers
                .contains(&("authorization", "Bearer sk-1".into()))
        );
        let body = call.body.unwrap();
        assert_eq!(body["model"], "gpt-test");
        assert_eq!(body["instructions"], "Correct it.");
        assert_eq!(body["input"], "helo");
        assert_eq!(body["store"], false);
    }

    /// The events of a stream that ends with `response`.
    fn stream(status: &str, response: Value) -> Value {
        json!([
            { "type": "response.created", "response": { "status": "in_progress", "output": [] } },
            { "type": "response.output_text.delta", "delta": "hel" },
            { "type": format!("response.{status}"), "response": response },
        ])
    }

    #[test]
    fn the_answer_is_the_message_without_the_reasoning() {
        let body = json!({
            "status": "completed",
            "output": [
                { "type": "reasoning", "summary": [], "content": [] },
                {
                    "type": "message",
                    "role": "assistant",
                    "content": [{ "type": "output_text", "text": "hello", "annotations": [] }],
                },
            ],
        });
        assert_eq!(answer(&stream("completed", body)), Ok("hello".into()));
    }

    #[test]
    fn half_an_answer_is_none() {
        let cut_off = |reason: &str| {
            json!({
                "status": "incomplete",
                "incomplete_details": { "reason": reason },
                "output": [{
                    "type": "message",
                    "content": [{ "type": "output_text", "text": "hel" }],
                }],
            })
        };
        let refusal = json!({
            "status": "completed",
            "output": [{ "type": "message", "content": [{ "type": "refusal", "refusal": "No." }] }],
        });
        for (body, error) in [
            (
                cut_off("max_output_tokens"),
                Error::TooLong(Provider::OpenAi),
            ),
            (cut_off("content_filter"), Error::Declined(Provider::OpenAi)),
            (refusal, Error::Declined(Provider::OpenAi)),
            (json!({ "status": "failed" }), Error::Busy(Provider::OpenAi)),
        ] {
            let status = body["status"].as_str().unwrap().to_owned();
            assert_eq!(answer(&stream(&status, body)), Err(error));
        }

        let started = json!([
            { "type": "response.created", "response": { "status": "in_progress" } },
            { "type": "response.output_text.delta", "delta": "hel" },
        ]);
        assert_eq!(answer(&started), Err(Error::NotReached(Provider::OpenAi)));
        let error = json!([{ "type": "error", "code": null, "message": "No." }]);
        assert_eq!(
            answer(&error),
            Err(Error::Failed(Provider::OpenAi, Some("No.".into())))
        );
    }

    #[test]
    fn only_models_for_text_are_listed_the_newest_first() {
        let ids = [
            "gpt-4.1",
            "gpt-5",
            "gpt-6-luna",
            "gpt-6.2-sol",
            "gpt-6.2-astra",
            "gpt-10",
            "gpt-6.2-sol-2026-08-01",
            "gpt-5-pro",
            "gpt-5-codex",
            "gpt-image-2",
            "gpt-realtime",
            "gpt-4o",
            "o3",
            "text-embedding-3-small",
            "gpt-",
            "gpt-6-",
        ];
        let data: Vec<_> = ids.iter().map(|id| json!({ "id": id })).collect();
        let models = models(&json!({ "data": data }));
        let names: Vec<_> = models.iter().map(|model| model.name()).collect();
        assert_eq!(
            names,
            [
                "GPT-10",
                "GPT-6.2 Astra",
                "GPT-6.2 Sol",
                "GPT-6 Luna",
                "GPT-5"
            ]
        );
    }

    #[test]
    fn the_default_model_is_named_as_in_the_list() {
        let (id, name) = DEFAULT_MODEL;
        assert_eq!(read_id(id).unwrap().1, name);
    }
}

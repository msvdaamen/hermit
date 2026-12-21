//! The AI providers, and how the API of each is asked.

mod claude;
mod openai;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::http::{Call, Reply};
use crate::key::Key;
use crate::{Error, Request};

/// The most an answer may be, in tokens: the longest text Hermit sends, in the
/// languages that take the most, and what the AI thinks before it answers. Only
/// what is used is billed.
const MAX_TOKENS: u32 = 64_000;

/// Who runs the AI: the user has an account and an API key with them.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    /// Anthropic's.
    #[default]
    Claude,
    OpenAi,
}

impl Provider {
    /// Every provider, the default one in front.
    pub const ALL: &[Self] = &[Self::Claude, Self::OpenAi];

    /// Its name, as people know it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::OpenAi => "OpenAI",
        }
    }

    /// Names it in logs, telemetry, settings and the password store.
    pub fn id(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::OpenAi => "openai",
        }
    }

    /// The page where the user makes an API key.
    pub fn keys_url(self) -> &'static str {
        match self {
            Self::Claude => "https://platform.claude.com/settings/keys",
            Self::OpenAi => "https://platform.openai.com/api-keys",
        }
    }

    /// The model asked when the user chose none.
    pub fn default_model(self) -> Model {
        let (id, name) = match self {
            Self::Claude => claude::DEFAULT_MODEL,
            Self::OpenAi => openai::DEFAULT_MODEL,
        };
        Model::new(id, name)
    }

    /// Has the model with the id `model` answer `request`, as a stream of
    /// events: the user may leave before it is done, and hanging up on a stream
    /// tells the provider to stop.
    pub(crate) fn ask(self, model: &str, request: &Request, key: &Key) -> Call {
        match self {
            Self::Claude => claude::ask(model, request, key),
            Self::OpenAi => openai::ask(model, request, key),
        }
    }

    /// The answer in the `reply` to [`Self::ask`].
    pub(crate) fn answer(self, reply: &Reply) -> Result<String, Error> {
        let body = self.accepted(reply)?;
        let answer = match self {
            Self::Claude => claude::answer(body),
            Self::OpenAi => openai::answer(body),
        }?;
        if answer.trim().is_empty() {
            return Err(Error::Failed(self, None));
        }
        Ok(answer)
    }

    /// Lists the models the key may use.
    pub(crate) fn list_models(self, key: &Key) -> Call {
        match self {
            Self::Claude => claude::list_models(key),
            Self::OpenAi => openai::list_models(key),
        }
    }

    /// The models to choose from in the `reply` to [`Self::list_models`],
    /// without the default one.
    pub(crate) fn models(self, reply: &Reply) -> Result<Vec<Model>, Error> {
        let body = self.accepted(reply)?;
        let mut models = match self {
            Self::Claude => claude::models(body),
            Self::OpenAi => openai::models(body),
        };
        let default = self.default_model();
        models.retain(|model| model.id != default.id);
        Ok(models)
    }

    /// The body of `reply`, unless it says that something is wrong. Both
    /// providers say so in the same way.
    fn accepted(self, reply: &Reply) -> Result<&Value, Error> {
        match reply.status {
            200..300 => Ok(&reply.body),
            401 => Err(Error::KeyRejected(self)),
            500.. => Err(Error::Busy(self)),
            _ => Err(self.failed(&reply.body["error"])),
        }
    }

    /// What the provider says went wrong in `error`.
    fn failed(self, error: &Value) -> Error {
        Error::Failed(self, error["message"].as_str().and_then(message))
    }
}

/// A model that can answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    id: String,
    name: String,
}

impl Model {
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
        }
    }

    /// What the provider's API knows it by.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// What people know it by.
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// The longest message of a provider to show.
const MAX_MESSAGE_CHARS: usize = 300;

/// A provider's own message, made to fit on Hermit's page: on one line and not
/// too long. `None` when there is nothing in it.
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

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{MAX_MESSAGE_CHARS, Provider, message};
    use crate::Error;
    use crate::http::Reply;

    #[test]
    fn a_message_is_put_on_one_line_and_kept_short() {
        assert_eq!(message(" a\n\n b\t"), Some("a b".into()));
        assert_eq!(message(" \n"), None);
        let long = message(&"é".repeat(MAX_MESSAGE_CHARS + 1)).unwrap();
        assert_eq!(long.chars().count(), MAX_MESSAGE_CHARS + 1);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn what_is_wrong_is_told_apart() {
        let limit = json!({ "error": { "message": "You reached\nyour limit." } });
        for &provider in Provider::ALL {
            for (status, body, error) in [
                (401, limit.clone(), Error::KeyRejected(provider)),
                (
                    429,
                    limit.clone(),
                    Error::Failed(provider, Some("You reached your limit.".into())),
                ),
                (404, Value::Null, Error::Failed(provider, None)),
                (302, Value::Null, Error::Failed(provider, None)),
                (500, limit.clone(), Error::Busy(provider)),
                (529, Value::Null, Error::Busy(provider)),
                // Cut off before the end.
                (200, json!([]), Error::NotReached(provider)),
            ] {
                let reply = Reply { status, body };
                assert_eq!(provider.answer(&reply), Err(error.clone()));
                if status != 200 {
                    assert_eq!(provider.models(&reply), Err(error));
                }
            }
        }
    }
}

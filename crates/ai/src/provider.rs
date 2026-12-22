//! The providers, and what is the same for each.

use serde::{Deserialize, Serialize};
use ureq::Agent;

use crate::keys::Key;
use crate::{Error, ErrorKind, Question, claude, http, openai};

/// Whose AI is asked. Each has keys and models of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    #[default]
    Claude,
    OpenAi,
}

impl Provider {
    pub const ALL: [Self; 2] = [Self::Claude, Self::OpenAi];

    /// Its name, to show.
    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::OpenAi => "OpenAI",
        }
    }

    /// Names it in logs and in the password store, where a change would lose
    /// the user's key.
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::OpenAi => "openai",
        }
    }

    /// The model asked when the user chose none.
    pub fn default_model(self) -> &'static str {
        match self {
            Self::Claude => claude::DEFAULT_MODEL,
            Self::OpenAi => openai::DEFAULT_MODEL,
        }
    }

    pub(crate) fn base_url(self) -> &'static str {
        match self {
            Self::Claude => "https://api.anthropic.com",
            Self::OpenAi => "https://api.openai.com",
        }
    }

    /// Asks `question` and reads the whole answer; blocks.
    pub(crate) fn ask(
        self,
        agent: &Agent,
        base_url: &str,
        key: &Key,
        question: &Question,
    ) -> Result<String, Error> {
        let (path, body) = match self {
            Self::Claude => ("/v1/messages", claude::request(question)),
            Self::OpenAi => ("/v1/responses", openai::request(question)),
        };
        let events = http::post(self, agent, &format!("{base_url}{path}"), key, &body)?;
        let answer = match self {
            Self::Claude => claude::read_answer(events),
            Self::OpenAi => openai::read_answer(events),
        }?;
        if answer.trim().is_empty() {
            return Err(Error::new(self, ErrorKind::Empty));
        }
        Ok(answer)
    }

    /// Lists the models that [`Provider::ask`] can ask; blocks.
    pub(crate) fn models(
        self,
        agent: &Agent,
        base_url: &str,
        key: &Key,
    ) -> Result<Vec<Model>, Error> {
        // Without a limit Claude lists only the newest 20. This is the most
        // it allows, and far more than there are.
        let list = http::get(
            self,
            agent,
            &format!("{base_url}/v1/models?limit=1000"),
            key,
        )?;
        match self {
            Self::Claude => claude::read_models(&list),
            Self::OpenAi => openai::read_models(&list),
        }
        .map_err(|_| Error::new(self, ErrorKind::Other))
    }

    /// The headers that tell the provider whose request it is.
    pub(crate) fn headers(self, key: &Key) -> Vec<(&'static str, String)> {
        match self {
            Self::Claude => vec![
                ("x-api-key", key.as_str().to_owned()),
                ("anthropic-version", claude::API_VERSION.to_owned()),
            ],
            Self::OpenAi => vec![("authorization", format!("Bearer {}", key.as_str()))],
        }
    }

    /// Reads the response to a request that failed with `status`.
    pub(crate) fn failure(self, status: u16, body: &str) -> Error {
        match self {
            Self::Claude => claude::failure(status, body),
            Self::OpenAi => openai::failure(status, body),
        }
    }
}

/// A model to choose from.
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

    /// What to choose it by; see [`Settings::set_model`](crate::Settings::set_model).
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Its name, to show.
    pub fn name(&self) -> &str {
        &self.name
    }
}

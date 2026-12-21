//! What the user chose about AI, which the app keeps and hands over.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::Provider;

/// What the user chose about AI. A missing field means the default.
///
/// Their API keys are not in here, since this is saved to a file: see
/// [`set_key`](crate::set_key).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    provider: Provider,
    #[serde(skip_serializing_if = "String::is_empty")]
    instructions: String,
    /// The ids of the models chosen instead of the default ones. Each provider
    /// keeps its own, so choosing another one and going back loses nothing.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    models: BTreeMap<Provider, String>,
}

impl Settings {
    /// Who to ask.
    pub fn provider(&self) -> Provider {
        self.provider
    }

    pub fn set_provider(&mut self, provider: Provider) {
        self.provider = provider;
    }

    /// The id of the model to ask, or `None` for the
    /// [default](Provider::default_model).
    pub fn model(&self, provider: Provider) -> Option<&str> {
        self.models.get(&provider).map(String::as_str)
    }

    pub fn set_model(&mut self, provider: Provider, model: Option<String>) {
        match model {
            Some(model) => self.models.insert(provider, model),
            None => self.models.remove(&provider),
        };
    }

    /// What the user wants of every answer, besides what a feature asks for.
    pub fn instructions(&self) -> &str {
        &self.instructions
    }

    pub fn set_instructions(&mut self, instructions: impl Into<String>) {
        self.instructions = instructions.into();
    }
}

#[cfg(test)]
mod tests {
    use super::Settings;
    use crate::Provider;

    #[test]
    fn choices_are_kept_per_provider() {
        let mut settings = Settings::default();
        settings.set_provider(Provider::OpenAi);
        settings.set_model(Provider::OpenAi, Some("gpt".into()));
        settings.set_model(Provider::Claude, Some("opus".into()));
        settings.set_instructions("Use British spelling.");

        let json = serde_json::to_string(&settings).unwrap();
        let loaded: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded, settings);
        assert_eq!(loaded.provider(), Provider::OpenAi);
        assert_eq!(loaded.model(Provider::Claude), Some("opus"));
        assert_eq!(loaded.model(Provider::OpenAi), Some("gpt"));

        settings.set_model(Provider::OpenAi, None);
        assert_eq!(settings.model(Provider::OpenAi), None);
    }

    #[test]
    fn they_are_saved_by_names_that_stay() {
        let json = r#"{"provider": "openai", "models": {"claude": "opus"}}"#;
        let settings: Settings = serde_json::from_str(json).unwrap();
        assert_eq!(settings.provider(), Provider::OpenAi);
        assert_eq!(settings.model(Provider::Claude), Some("opus"));
        let settings: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings, Settings::default());
    }
}

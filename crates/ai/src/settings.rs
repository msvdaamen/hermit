//! What the user chose about the AI.

use std::fmt;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};

use crate::Provider;

/// Which AI to ask, and what the user has to say to it. The app keeps these
/// and hands them over with [`set_settings`](crate::set_settings).
///
/// A field that is missing, or that Hermit cannot use, means its default,
/// rather than losing the others. The API keys are not in here: see
/// [`save_key`](crate::save_key).
///
/// Its `Debug` leaves out the user's instructions, which are not for logs.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    #[serde(deserialize_with = "or_default")]
    provider: Provider,
    #[serde(deserialize_with = "or_default")]
    models: Models,
    #[serde(deserialize_with = "or_default")]
    instructions: String,
}

/// The model chosen for each provider; `None` for its default, so users who
/// never chose get a newer one when the default changes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Models {
    #[serde(
        deserialize_with = "or_default",
        skip_serializing_if = "Option::is_none"
    )]
    claude: Option<String>,
    #[serde(
        deserialize_with = "or_default",
        skip_serializing_if = "Option::is_none"
    )]
    openai: Option<String>,
}

impl Settings {
    /// Whose AI is asked.
    pub fn provider(&self) -> Provider {
        self.provider
    }

    pub fn set_provider(&mut self, provider: Provider) {
        self.provider = provider;
    }

    /// The id of the model to ask at `provider`. It is kept while another
    /// provider is in use.
    pub fn model(&self, provider: Provider) -> &str {
        let model = match provider {
            Provider::Claude => &self.models.claude,
            Provider::OpenAi => &self.models.openai,
        };
        model
            .as_deref()
            .filter(|model| !model.is_empty())
            .unwrap_or_else(|| provider.default_model())
    }

    /// Chooses the model with this id, as [`models`](crate::models) lists it.
    pub fn set_model(&mut self, provider: Provider, id: &str) {
        let id = id.trim();
        let model = (!id.is_empty() && id != provider.default_model()).then(|| id.to_owned());
        match provider {
            Provider::Claude => self.models.claude = model,
            Provider::OpenAi => self.models.openai = model,
        }
    }

    /// The user's own instructions, added to those of every feature. Empty
    /// when they gave none.
    pub fn instructions(&self) -> &str {
        &self.instructions
    }

    pub fn set_instructions(&mut self, instructions: impl Into<String>) {
        self.instructions = instructions.into();
    }
}

impl fmt::Debug for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Settings")
            .field("provider", &self.provider)
            .field("models", &self.models)
            .finish_non_exhaustive()
    }
}

/// Reads a field, falling back to the default for a value of another kind,
/// such as a provider this version does not know.
fn or_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned + Default,
{
    // Any JSON value first, so the rest is still read when it does not fit.
    let value = serde_json::Value::deserialize(deserializer)?;
    // Without the error, which would quote the value.
    Ok(serde_json::from_value(value).unwrap_or_else(|_| {
        tracing::warn!("using the default for an AI setting that cannot be read");
        T::default()
    }))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_users_instructions_do_not_show_when_debugged() {
        let mut settings = super::Settings::default();
        settings.set_instructions("own words");
        assert!(!format!("{settings:?}").contains("own words"));
    }

    use serde_json::json;

    use super::*;

    #[test]
    fn missing_settings_are_the_defaults() {
        let settings: Settings = serde_json::from_value(json!({})).unwrap();
        assert_eq!(settings, Settings::default());
        assert_eq!(settings.provider(), Provider::Claude);
        assert_eq!(settings.instructions(), "");
        for provider in Provider::ALL {
            assert_eq!(settings.model(provider), provider.default_model());
        }
    }

    #[test]
    fn settings_load_back() {
        let mut settings = Settings::default();
        settings.set_provider(Provider::OpenAi);
        settings.set_model(Provider::Claude, "claude-opus-5-6");
        settings.set_instructions("Use British spelling.");
        let saved = serde_json::to_value(&settings).unwrap();
        assert_eq!(
            saved,
            json!({
                "provider": "openai",
                "models": {"claude": "claude-opus-5-6"},
                "instructions": "Use British spelling.",
            })
        );
        assert_eq!(serde_json::from_value::<Settings>(saved).unwrap(), settings);
    }

    #[test]
    fn a_setting_hermit_cannot_use_keeps_the_others() {
        let settings: Settings = serde_json::from_value(json!({
            "provider": "someone else",
            "models": {"claude": 5, "openai": "gpt-6.1-terra", "other": "x"},
            "instructions": "Use British spelling.",
            "from_a_later_version": true,
        }))
        .unwrap();
        assert_eq!(settings.provider(), Provider::Claude);
        assert_eq!(
            settings.model(Provider::Claude),
            Provider::Claude.default_model()
        );
        assert_eq!(settings.model(Provider::OpenAi), "gpt-6.1-terra");
        assert_eq!(settings.instructions(), "Use British spelling.");
    }

    #[test]
    fn the_default_model_is_not_written_down() {
        let mut settings = Settings::default();
        settings.set_model(Provider::OpenAi, "gpt-6.1-terra");
        assert_eq!(settings.model(Provider::OpenAi), "gpt-6.1-terra");
        settings.set_model(Provider::OpenAi, Provider::OpenAi.default_model());
        assert_eq!(settings, Settings::default());
    }
}

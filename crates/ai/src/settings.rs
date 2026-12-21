//! What the user chose about AI, which the app keeps and hands over.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::Provider;

/// What the user chose about AI. A missing field means the default.
///
/// Each provider keeps its own model and program, so choosing another one and
/// going back loses nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// `None` for the first that is installed.
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<Provider>,
    #[serde(skip_serializing_if = "String::is_empty")]
    instructions: String,
    #[serde(skip_serializing_if = "Tool::is_default")]
    claude: Tool,
    #[serde(skip_serializing_if = "Tool::is_default")]
    openai: Tool,
}

/// What the user chose about one provider's tool.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Tool {
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    program: Option<PathBuf>,
}

impl Tool {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

impl Settings {
    /// Who the user chose to ask, or `None` for the first whose tool is
    /// installed. See [`provider_in_use`](crate::provider_in_use).
    pub fn provider(&self) -> Option<Provider> {
        self.provider
    }

    pub fn set_provider(&mut self, provider: Provider) {
        self.provider = Some(provider);
    }

    /// The id of the model to ask, or `None` for the
    /// [default](Provider::default_model).
    pub fn model(&self, provider: Provider) -> Option<&str> {
        self.tool(provider).model.as_deref()
    }

    pub fn set_model(&mut self, provider: Provider, model: Option<String>) {
        self.tool_mut(provider).model = model.filter(|model| !model.trim().is_empty());
    }

    /// Where the user says the provider's tool is, or `None` to look for it.
    pub fn program(&self, provider: Provider) -> Option<&Path> {
        self.tool(provider).program.as_deref()
    }

    pub fn set_program(&mut self, provider: Provider, program: Option<PathBuf>) {
        self.tool_mut(provider).program = program.filter(|program| !program.as_os_str().is_empty());
    }

    /// What the user wants of every answer, besides what a feature asks for.
    pub fn instructions(&self) -> &str {
        &self.instructions
    }

    pub fn set_instructions(&mut self, instructions: impl Into<String>) {
        self.instructions = instructions.into();
    }

    fn tool(&self, provider: Provider) -> &Tool {
        match provider {
            Provider::Claude => &self.claude,
            Provider::OpenAi => &self.openai,
        }
    }

    fn tool_mut(&mut self, provider: Provider) -> &mut Tool {
        match provider {
            Provider::Claude => &mut self.claude,
            Provider::OpenAi => &mut self.openai,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::Settings;
    use crate::Provider;

    #[test]
    fn choices_are_kept_per_provider() {
        let mut settings = Settings::default();
        settings.set_provider(Provider::OpenAi);
        settings.set_model(Provider::OpenAi, Some("gpt".into()));
        settings.set_model(Provider::Claude, Some("opus".into()));
        settings.set_program(Provider::Claude, Some("/opt/claude".into()));
        settings.set_instructions("Use British spelling.");

        let json = serde_json::to_string(&settings).unwrap();
        let loaded: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded, settings);
        assert_eq!(loaded.provider(), Some(Provider::OpenAi));
        assert_eq!(loaded.model(Provider::Claude), Some("opus"));
        assert_eq!(loaded.model(Provider::OpenAi), Some("gpt"));
        assert_eq!(
            loaded.program(Provider::Claude),
            Some(Path::new("/opt/claude"))
        );
        assert_eq!(loaded.program(Provider::OpenAi), None);
    }

    #[test]
    fn a_blank_choice_is_the_default() {
        let mut settings = Settings::default();
        settings.set_model(Provider::Claude, Some(" ".into()));
        settings.set_program(Provider::Claude, Some("".into()));
        assert_eq!(settings, Settings::default());
        assert_eq!(serde_json::to_string(&settings).unwrap(), "{}");
    }

    #[test]
    fn providers_are_saved_by_a_name_that_stays() {
        let settings: Settings = serde_json::from_str(r#"{"provider": "openai"}"#).unwrap();
        assert_eq!(settings.provider(), Some(Provider::OpenAi));
        let settings: Settings = serde_json::from_str(r#"{"provider": "claude"}"#).unwrap();
        assert_eq!(settings.provider(), Some(Provider::Claude));
    }
}

//! Asks an AI to work on a text, for features to build on: [`ask`] does.
//! This crate shows nothing itself.
//!
//! Hermit has no account with an AI provider and never asks for a key. It runs
//! the provider's own command line tool, as the user installed it and signed
//! in to it, so what it uses counts towards the plan they already have. How
//! they are signed in is between them and that tool: Hermit does not read,
//! keep or change it.
//!
//! The tools are coding agents, made to run commands and edit files. Here they
//! only answer: each [provider](Provider) is run with its tools off, in an
//! empty folder, without the user's own instructions and extensions for it.
//!
//! The text goes to the provider, so ask only when the user runs something
//! that says so. It stays out of logs and telemetry, and so does whatever a
//! tool prints, which may repeat it.

mod error;
mod process;
mod program;
mod provider;
mod settings;

use std::path::PathBuf;
use std::time::Instant;

use gpui_kit::{App, Global, Task};
use tracing::Instrument as _;

pub use error::Error;
pub use provider::{Model, Provider};
pub use settings::Settings;

/// What to ask of an AI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    instructions: String,
    text: String,
}

impl Request {
    /// Has the AI follow `instructions` on `text`.
    ///
    /// The text may itself read like instructions. Say in `instructions` that
    /// it is not, or the AI may follow it.
    pub fn new(instructions: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            instructions: instructions.into(),
            text: text.into(),
        }
    }

    pub fn instructions(&self) -> &str {
        &self.instructions
    }

    /// Adds what the user wants of every answer, if anything.
    fn with_wishes(mut self, wishes: &str) -> Self {
        let wishes = wishes.trim();
        if !wishes.is_empty() {
            let instructions = self.instructions.trim_end();
            self.instructions = format!(
                "{instructions}\n\nThe user asks the following of every answer. It goes before \
                 the above where they differ:\n{wishes}\n"
            );
        }
        self
    }

    pub fn text(&self) -> &str {
        &self.text
    }
}

/// The user's settings, as the app last handed them over.
struct CurrentSettings(Settings);

impl Global for CurrentSettings {}

/// Uses `settings` from now on. The app keeps them, and calls this when it
/// starts and when the user changes them; until then, the defaults apply.
pub fn set_settings(settings: Settings, cx: &mut App) {
    cx.set_global(CurrentSettings(settings));
}

/// Where the tool of `provider` is, or `None` when it is not installed, or not
/// where `settings` say.
///
/// Looks in some folders, which is quick, but not for while drawing.
pub fn program(provider: Provider, settings: &Settings, cx: &App) -> Option<PathBuf> {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(fake) = cx.try_global::<FakeAi>() {
        return match settings.program(provider) {
            Some(_) => None,
            None => fake
                .installed
                .contains(&provider)
                .then(|| PathBuf::from("/test").join(provider.program())),
        };
    }
    #[cfg(not(any(test, feature = "test-support")))]
    let _ = cx;
    program::locate(provider, settings)
}

/// Who is asked with `settings`: the provider the user chose, or else the first
/// of [`Provider::ALL`] whose tool is installed. `None` when none is.
pub fn provider_in_use(settings: &Settings, cx: &App) -> Option<Provider> {
    settings.provider().or_else(|| {
        Provider::ALL
            .iter()
            .copied()
            .find(|&provider| program(provider, settings, cx).is_some())
    })
}

/// The models of `provider` the user can choose, besides its default one. Fewer
/// or none when its tool does not say which there are.
pub fn models(provider: Provider, settings: &Settings, cx: &App) -> Task<Vec<Model>> {
    #[cfg(any(test, feature = "test-support"))]
    if cx.has_global::<FakeAi>() {
        let id = provider.id();
        return Task::ready(vec![
            Model::new(format!("{id}-small"), format!("{} Small", provider.name())),
            Model::new(format!("{id}-large"), format!("{} Large", provider.name())),
        ]);
    }

    let executor = cx.background_executor().clone();
    let timeout = executor.timer(process::LIST_TIMEOUT);
    let program = program(provider, settings, cx);
    executor.spawn(async move { process::models(provider, program.as_deref(), timeout).await })
}

/// What came of asking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    text: String,
    provider: Provider,
}

impl Answer {
    /// What the AI answered, which is never blank.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Who answered.
    pub fn provider(&self) -> Provider {
        self.provider
    }
}

/// Stands in for the providers in tests.
#[cfg(any(test, feature = "test-support"))]
struct FakeAi {
    installed: Vec<Provider>,
    answer: Result<String, Error>,
    requests: Vec<Request>,
}

#[cfg(any(test, feature = "test-support"))]
impl Global for FakeAi {}

/// Makes every [`ask`] give `answer`, as if from Claude, without running
/// anything.
#[cfg(any(test, feature = "test-support"))]
pub fn init_for_test(answer: Result<String, Error>, cx: &mut App) {
    cx.set_global(FakeAi {
        installed: Provider::ALL.to_vec(),
        answer,
        requests: Vec::new(),
    });
}

/// Makes it look as if the tools of `installed` alone are installed, each with
/// two models: `<id>-small` and `<id>-large`.
#[cfg(any(test, feature = "test-support"))]
pub fn set_installed_for_test(installed: &[Provider], cx: &mut App) {
    cx.global_mut::<FakeAi>().installed = installed.to_vec();
}

/// Everything asked since [`init_for_test`].
#[cfg(any(test, feature = "test-support"))]
pub fn requests_for_test(cx: &App) -> Vec<Request> {
    cx.global::<FakeAi>().requests.clone()
}

/// Asks the user's provider, with the model they chose. What they want of every
/// answer comes after the instructions of `request`.
///
/// Takes seconds, and longer for a long text, so show that Hermit is waiting.
/// Dropping the task stops the tool.
///
/// # Errors
///
/// [`Error`] says what went wrong, worded for the user.
pub fn ask(request: Request, cx: &mut App) -> Task<Result<Answer, Error>> {
    let settings = cx
        .try_global::<CurrentSettings>()
        .map(|current| current.0.clone())
        .unwrap_or_default();
    let request = request.with_wishes(settings.instructions());
    let provider = provider_in_use(&settings, cx);

    #[cfg(any(test, feature = "test-support"))]
    if cx.has_global::<FakeAi>() {
        let fake = cx.global_mut::<FakeAi>();
        fake.requests.push(request);
        let answer = fake.answer.clone().map(|text| Answer {
            text,
            provider: provider.unwrap_or(Provider::Claude),
        });
        return cx.background_executor().spawn(async move { answer });
    }

    let program = provider.and_then(|provider| program(provider, &settings, cx));
    let executor = cx.background_executor().clone();
    let timeout = executor.timer(process::TIMEOUT);
    let span = tracing::info_span!(
        "ai.ask",
        ai.provider = provider.map(Provider::id),
        ai.outcome = tracing::field::Empty,
    );
    executor.spawn(
        async move {
            let started = Instant::now();
            let result = match (provider, program) {
                (Some(provider), Some(program)) => {
                    let model = settings.model(provider);
                    process::ask(provider, &program, model, &request, timeout)
                        .await
                        .map(|text| Answer { text, provider })
                }
                (Some(provider), None) => Err(Error::NotInstalled(provider)),
                (None, _) => Err(Error::NothingInstalled),
            };
            let outcome = result.as_ref().map_or_else(Error::id, |_| "answered");
            tracing::Span::current().record("ai.outcome", outcome);
            tracing::info!(
                outcome,
                seconds = started.elapsed().as_secs_f32(),
                "asked an AI"
            );
            result
        }
        .instrument(span),
    )
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    use super::{
        Error, Provider, Request, Settings, ask, init_for_test, provider_in_use, requests_for_test,
        set_installed_for_test, set_settings,
    };

    #[gpui_kit::test]
    async fn a_test_gets_the_answer_it_set_up(cx: &mut TestAppContext) {
        let request = Request::new("Correct it.", "helo");
        cx.update(|cx| init_for_test(Ok("hello".into()), cx));
        let answer = cx.update(|cx| ask(request.clone(), cx)).await.unwrap();
        assert_eq!(answer.text(), "hello");
        assert_eq!(answer.provider(), Provider::Claude);
        assert_eq!(
            cx.update(|cx| requests_for_test(cx)),
            std::slice::from_ref(&request)
        );

        cx.update(|cx| init_for_test(Err(Error::NothingInstalled), cx));
        let answer = cx.update(|cx| ask(request, cx)).await;
        assert_eq!(answer, Err(Error::NothingInstalled));
    }

    #[gpui_kit::test]
    async fn the_users_settings_apply_to_what_is_asked(cx: &mut TestAppContext) {
        let mut settings = Settings::default();
        settings.set_provider(Provider::OpenAi);
        settings.set_instructions(" Use British spelling.\n");
        cx.update(|cx| {
            init_for_test(Ok("colour".into()), cx);
            set_settings(settings, cx);
        });
        let request = Request::new("Correct it.\n", "color");
        let answer = cx.update(|cx| ask(request, cx)).await.unwrap();
        assert_eq!(answer.provider(), Provider::OpenAi);
        let asked = cx.update(|cx| requests_for_test(cx));
        assert_eq!(asked[0].text(), "color");
        let instructions = asked[0].instructions();
        assert!(instructions.starts_with("Correct it.\n\n"));
        assert!(instructions.ends_with(":\nUse British spelling.\n"));
    }

    #[gpui_kit::test]
    fn without_a_choice_the_first_that_is_installed_is_asked(cx: &mut TestAppContext) {
        cx.update(|cx| {
            init_for_test(Ok("hello".into()), cx);
            let mut settings = Settings::default();
            for (installed, expected) in [
                (Provider::ALL, Some(Provider::Claude)),
                (&[Provider::OpenAi], Some(Provider::OpenAi)),
                (&[], None),
            ] {
                set_installed_for_test(installed, cx);
                assert_eq!(provider_in_use(&settings, cx), expected);
            }
            // A choice stands, so the user hears that its tool is gone.
            settings.set_provider(Provider::Claude);
            assert_eq!(provider_in_use(&settings, cx), Some(Provider::Claude));
        });
    }
}

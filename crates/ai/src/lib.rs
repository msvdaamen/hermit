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

use std::time::Instant;

use gpui_kit::{App, Task};
use tracing::Instrument as _;

pub use error::Error;
pub use provider::Provider;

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

    pub fn text(&self) -> &str {
        &self.text
    }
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
    answer: Result<String, Error>,
    requests: Vec<Request>,
}

#[cfg(any(test, feature = "test-support"))]
impl gpui_kit::Global for FakeAi {}

/// Makes every [`ask`] give `answer`, as if from Claude, without running
/// anything.
#[cfg(any(test, feature = "test-support"))]
pub fn init_for_test(answer: Result<String, Error>, cx: &mut App) {
    cx.set_global(FakeAi {
        answer,
        requests: Vec::new(),
    });
}

/// Everything asked since [`init_for_test`].
#[cfg(any(test, feature = "test-support"))]
pub fn requests_for_test(cx: &App) -> Vec<Request> {
    cx.global::<FakeAi>().requests.clone()
}

/// Asks the first of [`Provider::ALL`] whose tool is installed.
///
/// Takes seconds, and longer for a long text, so show that Hermit is waiting.
/// Dropping the task stops the tool.
///
/// # Errors
///
/// [`Error`] says what went wrong, worded for the user.
pub fn ask(request: Request, cx: &mut App) -> Task<Result<Answer, Error>> {
    #[cfg(any(test, feature = "test-support"))]
    if cx.has_global::<FakeAi>() {
        let fake = cx.global_mut::<FakeAi>();
        fake.requests.push(request);
        let answer = fake.answer.clone().map(|text| Answer {
            text,
            provider: Provider::Claude,
        });
        return cx.background_executor().spawn(async move { answer });
    }

    let executor = cx.background_executor().clone();
    let timeout = executor.timer(process::TIMEOUT);
    let span = tracing::info_span!(
        "ai.ask",
        ai.provider = tracing::field::Empty,
        ai.outcome = tracing::field::Empty,
    );
    executor.spawn(
        async move {
            let started = Instant::now();
            let result = match program::find_first(Provider::ALL) {
                Some((provider, program)) => {
                    tracing::Span::current().record("ai.provider", provider.id());
                    process::ask(provider, &program, &request, timeout)
                        .await
                        .map(|text| Answer { text, provider })
                }
                None => Err(Error::NothingInstalled),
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

    use super::{Error, Provider, Request, ask, init_for_test, requests_for_test};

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
}

//! Asks an AI to work on a text, for features to build on: [`ask`] does.
//! This crate shows nothing itself.
//!
//! Hermit has no account with an AI provider. It calls the provider's API with
//! the user's own key, so what it uses is billed to them. The key is kept in
//! the system's password store and goes to that provider alone.
//!
//! The text goes to the provider, so ask only when the user runs something
//! that says so. It stays out of logs and telemetry, and so does whatever the
//! provider says, which may repeat it.

mod error;
mod http;
mod key;
mod provider;
mod settings;

#[cfg(any(test, feature = "test-support"))]
use std::collections::BTreeMap;
use std::time::Instant;

use gpui_kit::{App, Global, Task};
use tracing::Instrument as _;

pub use error::Error;
pub use provider::{Model, Provider};
pub use settings::Settings;

use key::Key;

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

/// Whether Hermit has a key for `provider`. The system may ask the user to
/// unlock its password store first.
///
/// # Errors
///
/// [`Error::KeyNotRead`] when the store does not say.
pub fn has_key(provider: Provider, cx: &App) -> Task<Result<bool, Error>> {
    let key = read_key(provider, cx);
    cx.background_executor()
        .spawn(async move { Ok(key.await?.is_some()) })
}

/// Keeps `key` as the user's key for `provider`, in place of an earlier one.
///
/// # Errors
///
/// [`Error::InvalidKey`] when it cannot be one, and [`Error::KeyNotSaved`] when
/// the system's password store does not take it. Whether the provider accepts
/// it shows when it is used, as by [`models`].
pub fn set_key(provider: Provider, key: &str, cx: &mut App) -> Task<Result<(), Error>> {
    match Key::new(key) {
        Some(key) => write_key(provider, Some(key), cx),
        None => Task::ready(Err(Error::InvalidKey(provider))),
    }
}

/// Forgets the user's key for `provider`.
///
/// # Errors
///
/// [`Error::KeyNotSaved`] when the system's password store keeps it.
pub fn remove_key(provider: Provider, cx: &mut App) -> Task<Result<(), Error>> {
    write_key(provider, None, cx)
}

fn read_key(provider: Provider, cx: &App) -> Task<Result<Option<Key>, Error>> {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(fake) = cx.try_global::<FakeAi>() {
        return Task::ready(Ok(fake.keys.get(&provider).cloned()));
    }
    key::read(provider, cx)
}

fn write_key(provider: Provider, key: Option<Key>, cx: &mut App) -> Task<Result<(), Error>> {
    #[cfg(any(test, feature = "test-support"))]
    if cx.has_global::<FakeAi>() {
        let keys = &mut cx.global_mut::<FakeAi>().keys;
        match key {
            Some(key) => keys.insert(provider, key),
            None => keys.remove(&provider),
        };
        return Task::ready(Ok(()));
    }
    key::write(provider, key, cx)
}

/// The models of `provider` the user can choose with their key, besides its
/// default one.
///
/// # Errors
///
/// [`Error`] says why they are not known, worded for the user:
/// [`Error::KeyRejected`] when the provider does not accept the key.
pub fn models(provider: Provider, cx: &App) -> Task<Result<Vec<Model>, Error>> {
    let key = read_key(provider, cx);

    #[cfg(any(test, feature = "test-support"))]
    if cx.has_global::<FakeAi>() {
        return cx.background_executor().spawn(async move {
            let key = key.await?.ok_or(Error::NoKey(provider))?;
            if key.secret() == REJECTED_KEY {
                return Err(Error::KeyRejected(provider));
            }
            let id = provider.id();
            Ok(["small", "large"]
                .map(|size| Model::new(format!("{id}-{size}"), format!("{id} {size}")))
                .into())
        });
    }

    cx.background_executor().spawn(async move {
        let key = key.await?.ok_or(Error::NoKey(provider))?;
        let reply = http::send(provider, provider.list_models(&key), http::LIST_TIMEOUT).await?;
        provider.models(&reply)
    })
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

/// Stands in for the providers and the password store in tests.
#[cfg(any(test, feature = "test-support"))]
struct FakeAi {
    keys: BTreeMap<Provider, Key>,
    answer: Result<String, Error>,
    requests: Vec<Request>,
}

#[cfg(any(test, feature = "test-support"))]
impl Global for FakeAi {}

/// The one key the providers do not accept after [`init_for_test`].
#[cfg(any(test, feature = "test-support"))]
pub const REJECTED_KEY: &str = "rejected";

/// Makes every [`ask`] give `answer`, without a key or a connection. There are
/// no keys yet, and with one, each provider lists two models: `<id>-small` and
/// `<id>-large`.
#[cfg(any(test, feature = "test-support"))]
pub fn init_for_test(answer: Result<String, Error>, cx: &mut App) {
    cx.set_global(FakeAi {
        keys: BTreeMap::new(),
        answer,
        requests: Vec::new(),
    });
}

/// The key kept for `provider` since [`init_for_test`].
#[cfg(any(test, feature = "test-support"))]
pub fn key_for_test(provider: Provider, cx: &App) -> Option<String> {
    let key = cx.global::<FakeAi>().keys.get(&provider)?;
    Some(key.secret().to_owned())
}

/// Everything asked since [`init_for_test`].
#[cfg(any(test, feature = "test-support"))]
pub fn requests_for_test(cx: &App) -> Vec<Request> {
    cx.global::<FakeAi>().requests.clone()
}

/// Asks the user's provider, with their key and the model they chose. What they
/// want of every answer comes after the instructions of `request`.
///
/// Takes seconds, and longer for a long text, so show that Hermit is waiting.
/// Dropping the task hangs up on the provider, so that it stops too. It bills
/// what it did until then.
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
    let provider = settings.provider();

    #[cfg(any(test, feature = "test-support"))]
    if cx.has_global::<FakeAi>() {
        let fake = cx.global_mut::<FakeAi>();
        fake.requests.push(request);
        let answer = fake.answer.clone().map(|text| Answer { text, provider });
        return cx.background_executor().spawn(async move { answer });
    }

    let model = settings
        .model(provider)
        .map_or_else(|| provider.default_model().id().to_owned(), str::to_owned);
    let key = read_key(provider, cx);
    let span = tracing::info_span!(
        "ai.ask",
        ai.provider = provider.id(),
        ai.outcome = tracing::field::Empty,
    );
    cx.background_executor().spawn(
        async move {
            let started = Instant::now();
            let result = answer(provider, &model, &request, key).await;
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

async fn answer(
    provider: Provider,
    model: &str,
    request: &Request,
    key: impl Future<Output = Result<Option<Key>, Error>>,
) -> Result<Answer, Error> {
    let key = key.await?.ok_or(Error::NoKey(provider))?;
    let call = provider.ask(model, request, &key);
    let reply = http::send(provider, call, http::ANSWER_TIMEOUT).await?;
    let text = provider.answer(&reply)?;
    Ok(Answer { text, provider })
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::future::ready;

    use futures::executor::block_on;
    use gpui_kit::TestAppContext;

    use super::key::Key;
    use super::{
        Error, Provider, REJECTED_KEY, Request, Settings, answer, ask, has_key, http,
        init_for_test, key_for_test, models, remove_key, requests_for_test, set_key, set_settings,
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

        let error = Error::NoKey(Provider::Claude);
        cx.update(|cx| init_for_test(Err(error.clone()), cx));
        assert_eq!(cx.update(|cx| ask(request, cx)).await, Err(error));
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
    async fn each_provider_has_its_own_key(cx: &mut TestAppContext) {
        let [claude, openai] = [Provider::Claude, Provider::OpenAi];
        cx.update(|cx| init_for_test(Ok(String::new()), cx));
        assert_eq!(
            cx.update(|cx| set_key(claude, "two words", cx)).await,
            Err(Error::InvalidKey(claude))
        );
        assert_eq!(
            cx.update(|cx| models(claude, cx)).await,
            Err(Error::NoKey(claude))
        );

        cx.update(|cx| set_key(claude, " sk-1\n", cx))
            .await
            .unwrap();
        cx.update(|cx| set_key(openai, REJECTED_KEY, cx))
            .await
            .unwrap();
        assert_eq!(
            cx.update(|cx| key_for_test(claude, cx)),
            Some("sk-1".into())
        );
        assert_eq!(cx.update(|cx| models(claude, cx)).await.unwrap().len(), 2);
        assert_eq!(
            cx.update(|cx| models(openai, cx)).await,
            Err(Error::KeyRejected(openai))
        );

        cx.update(|cx| remove_key(claude, cx)).await.unwrap();
        assert_eq!(cx.update(|cx| has_key(claude, cx)).await, Ok(false));
        assert_eq!(cx.update(|cx| has_key(openai, cx)).await, Ok(true));
    }

    /// Both providers turn down a key that is not one, which checks the
    /// address, the headers and the reading of their errors for free:
    /// `cargo test -p hermit-ai -- --ignored`
    #[test]
    #[ignore = "asks the providers over the internet"]
    fn the_providers_reject_a_made_up_key() {
        for &provider in Provider::ALL {
            let key = Key::new("sk-not-a-key").unwrap();
            let request = Request::new("Repeat it.", "Hello");
            let model = provider.default_model();
            let answer = answer(provider, model.id(), &request, ready(Ok(Some(key.clone()))));
            assert_eq!(block_on(answer), Err(Error::KeyRejected(provider)));
            let reply = http::send(provider, provider.list_models(&key), http::LIST_TIMEOUT);
            let reply = block_on(reply).unwrap();
            assert_eq!(provider.models(&reply), Err(Error::KeyRejected(provider)));
        }
    }

    /// Asks each provider whose key is in the environment, by the name its own
    /// tools use, which costs a fraction of a cent.
    #[test]
    #[ignore = "asks the providers with your keys, which they bill"]
    fn the_providers_answer() {
        let mut asked = 0;
        for (provider, variable) in [
            (Provider::Claude, "ANTHROPIC_API_KEY"),
            (Provider::OpenAi, "OPENAI_API_KEY"),
        ] {
            let Some(key) = env::var(variable).ok().and_then(|key| Key::new(&key)) else {
                continue;
            };
            asked += 1;
            let reply = http::send(provider, provider.list_models(&key), http::LIST_TIMEOUT);
            let models = provider.models(&block_on(reply).unwrap()).unwrap();
            assert!(!models.is_empty(), "{provider:?} lists no models");
            let request = Request::new(
                "Repeat the user's text, in capitals.\nReply with nothing else.",
                "Hermit “ß”\n\n  $HOME `ls`",
            );
            let model = provider.default_model();
            let answer = answer(provider, model.id(), &request, ready(Ok(Some(key))));
            let answer = block_on(answer).unwrap();
            assert!(answer.text().starts_with("HERMIT"), "{answer:?}");
            assert!(answer.text().ends_with("$HOME `LS`"), "{answer:?}");
        }
        assert!(asked > 0, "set ANTHROPIC_API_KEY or OPENAI_API_KEY");
    }
}

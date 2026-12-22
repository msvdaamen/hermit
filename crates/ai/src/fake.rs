//! Stands in for the providers and the password store in tests.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use anyhow::bail;
use gpui_kit::{App, BackgroundExecutor, Global, Task};

use crate::keys::{self, Key};
use crate::{Error, ErrorKind, Model, Provider, Question};

/// The AI in tests: set what it answers, and see what it was asked. Clones
/// are of the same one.
#[derive(Clone)]
pub struct FakeAi {
    state: Arc<Mutex<State>>,
    executor: BackgroundExecutor,
}

impl Global for FakeAi {}

struct State {
    /// `None` answers with the text it was given.
    answer: Option<Result<String, ErrorKind>>,
    error_detail: Option<String>,
    delay: Duration,
    questions: Vec<Question>,
    models: BTreeMap<Provider, Result<Vec<Model>, ErrorKind>>,
    /// `None` when there is no password store.
    keys: Option<BTreeMap<Provider, Key>>,
    key_prompt: Duration,
    key_prompts: usize,
    change_delay: Duration,
}

/// Has a fake AI answer from now on, without asking a provider or the
/// system's password store. It has a key for every provider, lists the default
/// model of each, and answers with the text it is given.
pub fn init_for_test(cx: &mut App) -> FakeAi {
    let state = State {
        answer: None,
        error_detail: None,
        delay: Duration::ZERO,
        questions: Vec::new(),
        models: BTreeMap::new(),
        keys: Some(all_keys()),
        key_prompt: Duration::ZERO,
        key_prompts: 0,
        change_delay: Duration::ZERO,
    };
    let fake = FakeAi {
        state: Arc::new(Mutex::new(state)),
        executor: cx.background_executor().clone(),
    };
    cx.set_global(fake.clone());
    fake.forget_keys(cx);
    fake
}

fn all_keys() -> BTreeMap<Provider, Key> {
    Provider::ALL
        .into_iter()
        .filter_map(|provider| Some((provider, Key::parse("sk-fake")?)))
        .collect()
}

impl FakeAi {
    /// Answers every question with this from now on.
    pub fn set_answer(&self, answer: Result<&str, ErrorKind>) {
        self.state().answer = Some(answer.map(str::to_owned));
    }

    /// Has the errors it answers with come with this as their
    /// [`detail`](Error::detail).
    pub fn set_error_detail(&self, detail: &str) {
        self.state().error_detail = Some(detail.to_owned());
    }

    /// Takes this long to answer. Tests pass the time with
    /// `cx.executor().advance_clock(…)`.
    pub fn set_delay(&self, delay: Duration) {
        self.state().delay = delay;
    }

    /// What was asked so far. A question whose task was dropped before the
    /// answer is here too.
    pub fn questions(&self) -> Vec<Question> {
        self.state().questions.clone()
    }

    /// Lists these models for `provider`.
    pub fn set_models(&self, provider: Provider, models: Result<Vec<Model>, ErrorKind>) {
        self.state().models.insert(provider, models);
    }

    /// Has this key in the password store, or none.
    pub fn set_key(&self, provider: Provider, key: Option<&str>, cx: &mut App) {
        let key = key.map(|key| Key::parse(key).expect("a key"));
        self.store_key(provider, key).expect("a password store");
        keys::forget_for_test(provider, cx);
    }

    /// Takes the password store away, or gives one with a key for every
    /// provider.
    pub fn set_key_store_available(&self, is_available: bool, cx: &mut App) {
        self.state().keys = is_available.then(all_keys);
        self.forget_keys(cx);
    }

    /// Has the system prompt the user before it gives a key, which takes them
    /// this long to answer.
    pub fn set_key_prompt(&self, delay: Duration) {
        self.state().key_prompt = delay;
    }

    /// How often a key was read from the password store.
    pub fn key_prompts(&self) -> usize {
        self.state().key_prompts
    }

    pub(crate) fn current(cx: &App) -> Option<Self> {
        cx.try_global::<Self>().cloned()
    }

    pub(crate) async fn answer(&self, question: Question) -> Result<String, Error> {
        let provider = question.provider();
        let text = question.text().to_owned();
        let delay = {
            let mut state = self.state();
            state.questions.push(question);
            state.delay
        };
        if !delay.is_zero() {
            self.executor.timer(delay).await;
        }
        let state = self.state();
        let answer = state.answer.clone().unwrap_or(Ok(text));
        answer.map_err(|kind| {
            let error = Error::new(provider, kind);
            match &state.error_detail {
                Some(detail) => error.with_detail(detail),
                None => error,
            }
        })
    }

    pub(crate) fn models(&self, provider: Provider) -> Result<Vec<Model>, Error> {
        let id = provider.default_model();
        let models = self.state().models.get(&provider).cloned();
        models
            .unwrap_or_else(|| Ok(vec![Model::new(id, id)]))
            .map_err(|kind| Error::new(provider, kind))
    }

    pub(crate) fn store_key(&self, provider: Provider, key: Option<Key>) -> anyhow::Result<()> {
        let mut state = self.state();
        let Some(keys) = &mut state.keys else {
            bail!("there is no password store");
        };
        match key {
            Some(key) => keys.insert(provider, key),
            None => keys.remove(&provider),
        };
        Ok(())
    }

    /// Has the password store take this long over the changes from now on.
    #[cfg(test)]
    pub(crate) fn set_change_delay(&self, delay: Duration) {
        self.state().change_delay = delay;
    }

    /// Changes the key as the password store does: when it is done, not before.
    pub(crate) fn change_key(
        &self,
        provider: Provider,
        key: Option<Key>,
    ) -> Task<anyhow::Result<()>> {
        let delay = self.state().change_delay;
        let fake = self.clone();
        self.executor.spawn(async move {
            if !delay.is_zero() {
                fake.executor.timer(delay).await;
            }
            fake.store_key(provider, key)
        })
    }

    pub(crate) fn stored_key(&self, provider: Provider) -> Task<anyhow::Result<Option<Key>>> {
        let (delay, key) = {
            let mut state = self.state();
            state.key_prompts += 1;
            let key = state.keys.as_ref().map(|keys| keys.get(&provider).cloned());
            (state.key_prompt, key)
        };
        let timer = (!delay.is_zero()).then(|| self.executor.timer(delay));
        self.executor.spawn(async move {
            if let Some(timer) = timer {
                timer.await;
            }
            match key {
                Some(key) => Ok(key),
                None => bail!("there is no password store"),
            }
        })
    }

    fn forget_keys(&self, cx: &mut App) {
        for provider in Provider::ALL {
            keys::forget_for_test(provider, cx);
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    use super::*;
    use crate::{ask, models};

    #[gpui_kit::test]
    async fn a_test_gets_the_answers_it_set_up(cx: &mut TestAppContext) {
        let ai = cx.update(init_for_test);
        assert_eq!(
            cx.update(|cx| ask("Fix.", "Same", cx)).await.unwrap(),
            "Same"
        );
        ai.set_answer(Ok("Other"));
        assert_eq!(
            cx.update(|cx| ask("Fix.", "Text", cx)).await.unwrap(),
            "Other"
        );
        ai.set_answer(Err(ErrorKind::Busy));
        let error = cx.update(|cx| ask("Fix.", "Text", cx)).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Busy);
        assert_eq!(error.detail(), None);
        ai.set_error_detail("Try later.");
        let error = cx.update(|cx| ask("Fix.", "Text", cx)).await.unwrap_err();
        assert_eq!(error.detail(), Some("Try later."));

        let texts: Vec<_> = ai.questions().iter().map(|q| q.text().to_owned()).collect();
        assert_eq!(texts, ["Same", "Text", "Text", "Text"]);
    }

    #[gpui_kit::test]
    async fn a_test_gets_the_models_it_set_up(cx: &mut TestAppContext) {
        let ai = cx.update(init_for_test);
        let list = vec![Model::new("gpt-7", "GPT-7")];
        ai.set_models(Provider::OpenAi, Ok(list.clone()));
        assert_eq!(
            cx.update(|cx| models(Provider::OpenAi, cx)).await.unwrap(),
            list
        );
        ai.set_models(Provider::OpenAi, Err(ErrorKind::KeyRejected));
        let error = cx
            .update(|cx| models(Provider::OpenAi, cx))
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::KeyRejected);
    }

    #[gpui_kit::test]
    async fn an_answer_takes_the_time_it_was_given(cx: &mut TestAppContext) {
        let ai = cx.update(init_for_test);
        ai.set_delay(Duration::from_secs(3));
        let asking = cx.update(|cx| ask("Fix.", "Text", cx));
        cx.run_until_parked();
        assert!(!asking.is_ready());
        cx.executor().advance_clock(Duration::from_secs(3));
        cx.run_until_parked();
        assert!(asking.is_ready());
    }
}

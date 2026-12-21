//! The AI settings: who answers, with which key and model, and what the user
//! wants of every answer.

use gpui_kit::base::input::{InputEvent, InputState, TextareaState};
use gpui_kit::base::{h_flex, v_flex};
use gpui_kit::*;

use hermit_ai::{Error, Model, Provider};
use hermit_ui::components::{
    Button, ButtonVariant, Select, SelectEvent, SelectOption, TextArea, TextField,
};

use super::{setting_column, setting_row};
use crate::preferences;

/// Whether there is a key for the provider that shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KeyStatus {
    /// Not known: the system's password store has not said yet, or did not say.
    Unknown,
    Missing,
    Saved,
}

/// The AI settings. Each change is kept right away, except for a key, which the
/// user saves once it is whole.
///
/// The key and the model are those of the provider that shows, and change with
/// it.
pub(super) struct AiPane {
    key_status: KeyStatus,
    /// What is wrong with the key, if anything.
    key_error: Option<SharedString>,
    /// The provider's models, once it has said which there are.
    models: Vec<Model>,
    provider: Entity<Select>,
    /// A new key, until it is saved. One that is saved never shows.
    key: Entity<InputState>,
    model: Entity<Select>,
    instructions: Entity<TextareaState>,
    /// Asks for the state of the key and the models. Replaced, and with that
    /// stopped, when either changes.
    _checking: Task<()>,
    _subscriptions: [Subscription; 4],
}

impl AiPane {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let instructions = preferences::get(cx).ai().instructions().to_owned();
        let provider = cx.new(|cx| Select::new("ai-provider", "Provider", window, cx));
        let key = TextField::new_secret_state("API key", window, cx);
        let model = cx.new(|cx| Select::new("ai-model", "Model", window, cx));
        let instructions = TextArea::new_state(
            instructions,
            "For example: use British spelling.",
            "Instructions",
            window,
            cx,
        );
        let subscriptions = [
            cx.subscribe_in(&provider, window, Self::choose_provider),
            cx.subscribe_in(&key, window, Self::key_event),
            cx.subscribe(&model, Self::choose_model),
            cx.subscribe(&instructions, Self::instructions_event),
        ];
        let mut this = Self {
            key_status: KeyStatus::Unknown,
            key_error: None,
            models: Vec::new(),
            provider,
            key,
            model,
            instructions,
            _checking: Task::ready(()),
            _subscriptions: subscriptions,
        };
        this.show_provider(window, cx);
        this
    }

    /// The provider that shows, which is the one the user chose.
    fn shown(cx: &App) -> Provider {
        preferences::get(cx).ai().provider()
    }

    /// Shows the settings of the chosen provider.
    fn show_provider(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.provider.update(cx, |select, cx| {
            let options = Provider::ALL
                .iter()
                .map(|provider| SelectOption::new(provider.id(), provider.name()))
                .collect();
            select.set_options(options, Self::shown(cx).id(), cx);
        });
        // A key that was not saved is for the provider that showed.
        self.key
            .update(cx, |field, cx| field.set_value("", window, cx));
        self.key_error = None;
        self.set_key_status(KeyStatus::Unknown, window, cx);
        self.check_key(window, cx);
    }

    /// Takes in whether there is a key. The models follow from it.
    fn set_key_status(&mut self, status: KeyStatus, window: &mut Window, cx: &mut Context<Self>) {
        self.key_status = status;
        let placeholder = match status {
            KeyStatus::Saved => "Saved. Paste another to replace it.",
            KeyStatus::Unknown | KeyStatus::Missing => "Paste your key",
        };
        self.key.update(cx, |field, cx| {
            field.set_placeholder(placeholder, window, cx);
        });
        self.models.clear();
        self.list_models(cx);
        cx.notify();
    }

    /// Finds out whether there is a key, and if so, which models it is for,
    /// which also tells whether the provider accepts it.
    fn check_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let provider = Self::shown(cx);
        let has_key = hermit_ai::has_key(provider, cx);
        self._checking = cx.spawn_in(window, async move |this, cx| {
            // Fails when the window closed meanwhile.
            Self::finish_checking(provider, has_key, this, cx)
                .await
                .ok();
        });
    }

    async fn finish_checking(
        provider: Provider,
        has_key: Task<Result<bool, Error>>,
        this: WeakEntity<Self>,
        cx: &mut AsyncWindowContext,
    ) -> Result<()> {
        let has_key = has_key.await;
        let models = this.update_in(cx, |this, window, cx| {
            let status = match has_key {
                Ok(true) => KeyStatus::Saved,
                Ok(false) => KeyStatus::Missing,
                Err(error) => {
                    this.key_error = Some(error.to_string().into());
                    KeyStatus::Unknown
                }
            };
            this.set_key_status(status, window, cx);
            (status == KeyStatus::Saved).then(|| hermit_ai::models(provider, cx))
        })?;
        let Some(models) = models else {
            return Ok(());
        };
        let models = models.await;
        this.update(cx, |this, cx| {
            match models {
                Ok(models) => {
                    this.models = models;
                    this.list_models(cx);
                }
                // Not in the words of the error, which send the user here.
                Err(Error::KeyRejected(_)) => {
                    let message = format!("{} did not accept this key.", provider.name());
                    this.key_error = Some(message.into());
                }
                // Such as without a connection, or with a key that may not list
                // them. The default model may still work.
                Err(error) => tracing::debug!("the models are not known: {error}"),
            }
            cx.notify();
        })
    }

    /// Lists the models to choose from: the default one, those the provider
    /// has, and the chosen one even when the provider does not name it.
    fn list_models(&mut self, cx: &mut Context<Self>) {
        let provider = Self::shown(cx);
        let default = provider.default_model();
        let chosen = preferences::get(cx)
            .ai()
            .model(provider)
            .unwrap_or(default.id())
            .to_owned();
        let mut options = vec![SelectOption::new(
            default.id().to_owned(),
            default.name().to_owned(),
        )];
        options.extend(
            self.models
                .iter()
                .map(|model| SelectOption::new(model.id().to_owned(), model.name().to_owned())),
        );
        if chosen != default.id() && !self.models.iter().any(|model| model.id() == chosen) {
            options.push(SelectOption::new(chosen.clone(), chosen.clone()));
        }
        self.model
            .update(cx, |select, cx| select.set_options(options, &chosen, cx));
    }

    fn choose_provider(
        &mut self,
        _: &Entity<Select>,
        SelectEvent(id): &SelectEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(&provider) = Provider::ALL.iter().find(|provider| id == provider.id()) else {
            return;
        };
        preferences::update(cx, |preferences| {
            preferences.ai_mut().set_provider(provider)
        });
        self.show_provider(window, cx);
    }

    fn choose_model(
        &mut self,
        _: Entity<Select>,
        SelectEvent(id): &SelectEvent,
        cx: &mut Context<Self>,
    ) {
        let provider = Self::shown(cx);
        let model = (id != provider.default_model().id()).then(|| id.to_string());
        preferences::update(cx, |preferences| {
            preferences.ai_mut().set_model(provider, model);
        });
        self.list_models(cx);
    }

    fn key_event(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            // Its button depends on whether there is something to save.
            InputEvent::Change => cx.notify(),
            InputEvent::PressEnter { .. } => self.save_key(window, cx),
            InputEvent::Focus | InputEvent::Blur => {}
        }
    }

    fn save_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.key.read(cx).value();
        if !key.is_empty() {
            let saving = hermit_ai::set_key(Self::shown(cx), &key, cx);
            self.finish_changing_key(saving, window, cx);
        }
    }

    fn remove_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let removing = hermit_ai::remove_key(Self::shown(cx), cx);
        self.finish_changing_key(removing, window, cx);
    }

    fn finish_changing_key(
        &mut self,
        changing: Task<Result<(), Error>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let provider = Self::shown(cx);
        self.key_error = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let changed = changing.await;
            this.update_in(cx, |this, window, cx| {
                if Self::shown(cx) != provider {
                    return;
                }
                match changed {
                    Ok(()) => this.show_provider(window, cx),
                    Err(error) => {
                        this.key_error = Some(error.to_string().into());
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        // The change is made even when the user moves on.
        .detach();
    }

    fn instructions_event(
        &mut self,
        field: Entity<TextareaState>,
        event: &InputEvent,
        cx: &mut Context<Self>,
    ) {
        if matches!(event, InputEvent::Change) {
            let instructions = field.read(cx).value().to_string();
            preferences::update(cx, |preferences| {
                preferences.ai_mut().set_instructions(instructions);
            });
        }
    }

    /// The field for the key, with the one thing to do next beside it.
    fn render_key(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let button = if !self.key.read(cx).value().is_empty() {
            Button::new("ai-key-save", "Save")
                .variant(ButtonVariant::Primary)
                .on_click(cx.listener(|this, _, window, cx| this.save_key(window, cx)))
        } else if self.key_status == KeyStatus::Saved {
            Button::new("ai-key-remove", "Remove")
                .on_click(cx.listener(|this, _, window, cx| this.remove_key(window, cx)))
        } else {
            Button::new("ai-key-get", "Get a key…")
                .on_click(cx.listener(|_, _, _, cx| cx.open_url(Self::shown(cx).keys_url())))
        };
        h_flex()
            .gap_2()
            .child(div().flex_1().min_w_0().child(TextField::new(&self.key)))
            .child(button)
    }
}

impl Render for AiPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let name = Self::shown(cx).name();
        v_flex()
            .gap_6()
            .child(setting_row(
                "ai-provider",
                "Provider",
                "Who answers, billed to your account with them.",
                None,
                self.provider.clone(),
                cx,
            ))
            .child(setting_column(
                "ai-key",
                format!("{name} API key"),
                "Kept in your system's password store.",
                self.key_error.clone(),
                self.render_key(cx),
                cx,
            ))
            .child(setting_row(
                "ai-model",
                "Model",
                "Hermit's choice comes first. Smaller ones are cheaper, but may miss more.",
                None,
                self.model.clone(),
                cx,
            ))
            .child(setting_column(
                "ai-instructions",
                "Instructions",
                "What you want of every answer, whichever command asks.",
                None,
                TextArea::new(&self.instructions),
                cx,
            ))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AnyWindowHandle, App, AppContext as _, TestAppContext, Window};

    use hermit_ai::{Provider, REJECTED_KEY, Settings};
    use hermit_desktop::autostart;

    use super::super::{self as settings, SettingsWindow};
    use crate::preferences::{self, Preferences};

    /// Opens the AI settings with `saved` as the user's, and a key for each of
    /// `with_key`.
    fn open(saved: Settings, with_key: &[Provider], cx: &mut TestAppContext) -> AnyWindowHandle {
        let handle = cx
            .update(|cx| {
                gpui_kit::init(cx);
                hermit_ui::theme::init(cx);
                let mut preferences = Preferences::default();
                *preferences.ai_mut() = saved;
                preferences::init(preferences, None, cx);
                autostart::init_for_test(true, false, cx);
                hermit_hotkey::init_for_test(preferences::get(cx).hotkey(), Vec::new(), cx);
                hermit_ai::init_for_test(Ok(String::new()), cx);
                for &provider in with_key {
                    hermit_ai::set_key(provider, "sk-saved", cx).detach();
                }
                settings::init(cx);
                settings::show(cx);
                cx.global::<SettingsWindow>().handle
            })
            .expect("settings opened");
        // Only the window in use hears that a field lost focus.
        act(handle, cx, |window, _| window.activate_window());
        act(handle, cx, |window, cx| window.click("ai", cx));
        handle
    }

    /// Draws the window, has `action` use it, and lets that take effect.
    fn act(
        handle: AnyWindowHandle,
        cx: &mut TestAppContext,
        action: impl FnOnce(&mut Window, &mut App),
    ) {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            action(window, cx);
        })
        .unwrap();
        cx.run_until_parked();
        // Twice: a list is placed once its control has been.
        for _ in 0..2 {
            cx.update_window(handle, |_, window, cx| window.render_frame(cx))
                .unwrap();
        }
    }

    fn click(handle: AnyWindowHandle, id: &'static str, cx: &mut TestAppContext) {
        act(handle, cx, |window, cx| window.click(id, cx));
    }

    fn press(handle: AnyWindowHandle, key: &str, cx: &mut TestAppContext) {
        act(handle, cx, |window, cx| window.press(key, cx));
    }

    fn input(handle: AnyWindowHandle, text: &str, cx: &mut TestAppContext) {
        act(handle, cx, |window, cx| window.input(text, cx));
    }

    fn is_shown(handle: AnyWindowHandle, id: &'static str, cx: &mut TestAppContext) -> bool {
        cx.update_window(handle, |_, window, _| window.try_find(id).is_some())
            .unwrap()
    }

    fn saved(cx: &mut TestAppContext) -> Settings {
        cx.update(|cx| preferences::get(cx).ai().clone())
    }

    fn key(provider: Provider, cx: &mut TestAppContext) -> Option<String> {
        cx.update(|cx| hermit_ai::key_for_test(provider, cx))
    }

    #[gpui_kit::test]
    fn looking_changes_nothing(cx: &mut TestAppContext) {
        let handle = open(Settings::default(), Provider::ALL, cx);
        assert!(!is_shown(handle, "ai-key-error", cx));
        // From the sidebar through every control and out again.
        for _ in 0..7 {
            press(handle, "tab", cx);
        }
        assert_eq!(saved(cx), Settings::default());
        assert_eq!(key(Provider::Claude, cx), Some("sk-saved".into()));
    }

    #[gpui_kit::test]
    fn a_key_is_saved_replaced_and_removed(cx: &mut TestAppContext) {
        let handle = open(Settings::default(), &[], cx);
        assert!(is_shown(handle, "ai-key-get", cx));
        for _ in 0..2 {
            press(handle, "tab", cx);
        }
        input(handle, "sk-first", cx);
        // Not before the user says so: half a key is none.
        assert_eq!(key(Provider::Claude, cx), None);
        click(handle, "ai-key-save", cx);
        assert_eq!(key(Provider::Claude, cx), Some("sk-first".into()));
        assert!(!is_shown(handle, "ai-key-error", cx));

        // The models came with it.
        click(handle, "ai-model-control", cx);
        assert!(is_shown(handle, "ai-model-claude-large", cx));
        press(handle, "escape", cx);

        press(handle, "shift-tab", cx);
        press(handle, "shift-tab", cx);
        input(handle, "sk-second", cx);
        press(handle, "enter", cx);
        assert_eq!(key(Provider::Claude, cx), Some("sk-second".into()));
        assert_eq!(key(Provider::OpenAi, cx), None);

        click(handle, "ai-key-remove", cx);
        assert_eq!(key(Provider::Claude, cx), None);
        assert!(is_shown(handle, "ai-key-get", cx));
        // It never was among the settings, which are saved to a file.
        assert_eq!(saved(cx), Settings::default());
    }

    #[gpui_kit::test]
    fn a_key_that_does_not_work_is_mentioned(cx: &mut TestAppContext) {
        let handle = open(Settings::default(), &[], cx);
        for _ in 0..2 {
            press(handle, "tab", cx);
        }
        input(handle, "two words", cx);
        press(handle, "enter", cx);
        assert!(is_shown(handle, "ai-key-error", cx));
        assert_eq!(key(Provider::Claude, cx), None);

        press(handle, "secondary-a", cx);
        input(handle, REJECTED_KEY, cx);
        press(handle, "enter", cx);
        assert_eq!(key(Provider::Claude, cx), Some(REJECTED_KEY.into()));
        assert!(is_shown(handle, "ai-key-error", cx));

        // It says nothing about the other provider.
        click(handle, "ai-provider-control", cx);
        click(handle, "ai-provider-openai", cx);
        assert!(!is_shown(handle, "ai-key-error", cx));
    }

    #[gpui_kit::test]
    fn a_key_that_was_not_saved_is_not_for_the_other_provider(cx: &mut TestAppContext) {
        let handle = open(Settings::default(), &[], cx);
        for _ in 0..2 {
            press(handle, "tab", cx);
        }
        input(handle, "sk-claude", cx);
        click(handle, "ai-provider-control", cx);
        click(handle, "ai-provider-openai", cx);
        assert_eq!(saved(cx).provider(), Provider::OpenAi);
        assert!(is_shown(handle, "ai-key-get", cx));
        for provider in Provider::ALL {
            assert_eq!(key(*provider, cx), None);
        }
    }

    #[gpui_kit::test]
    fn each_provider_keeps_its_model(cx: &mut TestAppContext) {
        let handle = open(Settings::default(), Provider::ALL, cx);
        click(handle, "ai-model-control", cx);
        click(handle, "ai-model-claude-large", cx);
        assert_eq!(saved(cx).model(Provider::Claude), Some("claude-large"));

        click(handle, "ai-provider-control", cx);
        click(handle, "ai-provider-openai", cx);
        assert_eq!(saved(cx).provider(), Provider::OpenAi);
        click(handle, "ai-model-control", cx);
        assert!(!is_shown(handle, "ai-model-claude-large", cx));
        click(handle, "ai-model-openai-small", cx);

        let settings = saved(cx);
        assert_eq!(settings.model(Provider::Claude), Some("claude-large"));
        assert_eq!(settings.model(Provider::OpenAi), Some("openai-small"));

        // The first option is the default again.
        for key in ["down", "up", "up", "enter"] {
            press(handle, key, cx);
        }
        assert_eq!(saved(cx).model(Provider::OpenAi), None);
    }

    #[gpui_kit::test]
    fn a_model_the_provider_does_not_name_stays_listed(cx: &mut TestAppContext) {
        let mut settings = Settings::default();
        settings.set_model(Provider::Claude, Some("claude-old".into()));
        let handle = open(settings, Provider::ALL, cx);
        click(handle, "ai-model-control", cx);
        cx.update_window(handle, |_, window, _| {
            assert_eq!(window.find("ai-model-claude-old").selected(), Some(true));
            assert_eq!(window.find("ai-model-claude-small").selected(), Some(false));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn instructions_are_kept_and_tab_leaves_them(cx: &mut TestAppContext) {
        let handle = open(Settings::default(), Provider::ALL, cx);
        for _ in 0..5 {
            press(handle, "tab", cx);
        }
        input(handle, "Use British spelling.", cx);
        assert_eq!(saved(cx).instructions(), "Use British spelling.");
        press(handle, "tab", cx);
        assert_eq!(saved(cx).instructions(), "Use British spelling.");
        // Back into it.
        press(handle, "shift-tab", cx);
        input(handle, " Be brief.", cx);
        assert!(saved(cx).instructions().contains("Be brief."));
    }
}

//! The AI settings: who answers, with which model, and what the user wants of
//! every answer.

use std::path::PathBuf;

use gpui_kit::base::input::{InputEvent, InputState, TextareaState};
use gpui_kit::base::v_flex;
use gpui_kit::*;

use hermit_ai::{Model, Provider};
use hermit_ui::components::{Select, SelectEvent, SelectOption, TextArea, TextField};

use super::{setting_column, setting_row};
use crate::preferences;

/// The id of the option for a provider's own choice of model. No model has it.
const DEFAULT_MODEL: &str = "";

/// The AI settings. Each change is kept right away.
///
/// The model and the location are those of the provider that shows, and change
/// with it.
pub(super) struct AiPane {
    /// The provider that shows: the one Hermit would ask, or the first when it
    /// has none to ask.
    shown: Provider,
    /// Where its tool is, or `None` when it is not there.
    program: Option<PathBuf>,
    /// Its models, once its tool has said which there are.
    models: Vec<Model>,
    provider: Entity<Select>,
    model: Entity<Select>,
    location: Entity<InputState>,
    instructions: Entity<TextareaState>,
    /// Replaced, and with that stopped, when another provider shows.
    _reading_models: Task<()>,
    _subscriptions: [Subscription; 5],
}

impl AiPane {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = preferences::get(cx).ai().clone();
        let shown = shown_provider(cx);

        let provider = cx.new(|cx| Select::new("ai-provider", "Provider", window, cx));
        let model = cx.new(|cx| Select::new("ai-model", "Model", window, cx));
        let location = TextField::new_state("", "Location", window, cx);
        let instructions = TextArea::new_state(
            settings.instructions().to_owned(),
            "For example: use British spelling.",
            "Instructions",
            window,
            cx,
        );

        let subscriptions = [
            cx.subscribe_in(&provider, window, Self::choose_provider),
            cx.subscribe(&model, Self::choose_model),
            cx.subscribe_in(&location, window, Self::location_event),
            cx.subscribe(&instructions, Self::instructions_event),
            // The user may have just installed the tool, or removed it.
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.look_for_program(window, cx);
                }
            }),
        ];
        let mut this = Self {
            shown,
            program: None,
            models: Vec::new(),
            provider,
            model,
            location,
            instructions,
            _reading_models: Task::ready(()),
            _subscriptions: subscriptions,
        };
        this.show(shown, window, cx);
        this
    }

    /// Shows the settings of `provider`.
    fn show(&mut self, provider: Provider, window: &mut Window, cx: &mut Context<Self>) {
        self.shown = provider;
        self.provider.update(cx, |select, cx| {
            let options = Provider::ALL
                .iter()
                .map(|provider| SelectOption::new(provider.id(), provider.name()))
                .collect();
            select.set_options(options, provider.id(), cx);
        });
        let location = preferences::get(cx)
            .ai()
            .program(provider)
            .map(|program| program.display().to_string())
            .unwrap_or_default();
        self.location.update(cx, |field, cx| {
            field.set_value(location, window, cx);
        });
        self.program = None;
        self.models.clear();
        // Those of the provider that showed must not come in here.
        self._reading_models = Task::ready(());
        self.list_models(cx);
        self.look_for_program(window, cx);
        cx.notify();
    }

    /// Looks for the tool of the provider that shows, and when it is somewhere
    /// new, asks it for its models.
    fn look_for_program(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = preferences::get(cx).ai().clone();
        // Without a choice, the provider follows what is installed.
        let provider = shown_provider(cx);
        if provider != self.shown {
            self.show(provider, window, cx);
            return;
        }

        // What Hermit finds by itself, which is used while the field is empty.
        let mut unset = settings.clone();
        unset.set_program(provider, None);
        let found = hermit_ai::program(provider, &unset, cx);
        let placeholder = match &found {
            Some(program) => program.display().to_string(),
            None => "Not found".to_owned(),
        };
        self.location.update(cx, |field, cx| {
            field.set_placeholder(placeholder, window, cx);
        });

        let program = hermit_ai::program(provider, &settings, cx);
        if program != self.program {
            self.program = program;
            let models = hermit_ai::models(provider, &settings, cx);
            self._reading_models = cx.spawn(async move |this, cx| {
                let models = models.await;
                this.update(cx, |this, cx| {
                    this.models = models;
                    this.list_models(cx);
                })
                .ok();
            });
        }
        cx.notify();
    }

    /// Lists the models to choose from, with the chosen one among them even
    /// when the tool does not name it.
    fn list_models(&mut self, cx: &mut Context<Self>) {
        let chosen = preferences::get(cx)
            .ai()
            .model(self.shown)
            .unwrap_or(DEFAULT_MODEL)
            .to_owned();
        let default = match self.shown.default_model() {
            Some(name) => format!("{name} (default)"),
            None => "Default".to_owned(),
        };
        let mut options = vec![SelectOption::new(DEFAULT_MODEL, default)];
        options.extend(
            self.models
                .iter()
                .map(|model| SelectOption::new(model.id().to_owned(), model.name().to_owned())),
        );
        if chosen != DEFAULT_MODEL && !self.models.iter().any(|model| model.id() == chosen) {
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
        self.show(provider, window, cx);
    }

    fn choose_model(
        &mut self,
        _: Entity<Select>,
        SelectEvent(id): &SelectEvent,
        cx: &mut Context<Self>,
    ) {
        let model = (id != DEFAULT_MODEL).then(|| id.to_string());
        let provider = self.shown;
        preferences::update(cx, |preferences| {
            preferences.ai_mut().set_model(provider, model);
        });
        self.list_models(cx);
    }

    fn location_event(
        &mut self,
        field: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                let location = field.read(cx).value().trim().to_owned();
                let program = (!location.is_empty()).then(|| PathBuf::from(location));
                let provider = self.shown;
                if preferences::get(cx).ai().program(provider) != program.as_deref() {
                    preferences::update(cx, |preferences| {
                        let settings = preferences.ai_mut();
                        // Otherwise a wrong location would have Hermit turn to
                        // another provider, and this page with it.
                        settings.set_provider(provider);
                        settings.set_program(provider, program);
                    });
                }
            }
            // Not on each change: half a path is not wrong yet, and may be
            // another program, which must not be run for its models.
            InputEvent::PressEnter { .. } | InputEvent::Blur => self.look_for_program(window, cx),
            InputEvent::Focus => {}
        }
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

    /// What is wrong with where the tool is, if anything.
    fn location_error(&self, cx: &App) -> Option<SharedString> {
        if self.program.is_some() {
            return None;
        }
        let tool = self.shown.tool();
        Some(match preferences::get(cx).ai().program(self.shown) {
            Some(_) => format!("{tool} is not at this location.").into(),
            None => format!("{tool} was not found. Install it, or enter where it is.").into(),
        })
    }
}

/// The provider to show: the one Hermit would ask, or the first when it has
/// none to ask.
fn shown_provider(cx: &App) -> Provider {
    hermit_ai::provider_in_use(preferences::get(cx).ai(), cx).unwrap_or(Provider::ALL[0])
}

impl Render for AiPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tool = self.shown.tool();
        v_flex()
            .gap_6()
            .child(setting_row(
                "ai-provider",
                "Provider",
                format!("Hermit asks it through {tool}, on the plan you have."),
                None,
                self.provider.clone(),
                cx,
            ))
            .child(setting_row(
                "ai-model",
                "Model",
                "Smaller models answer faster, but may miss more.",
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
            .child(setting_column(
                "ai-location",
                format!("{tool} location"),
                "Leave it empty to have Hermit look for it.",
                self.location_error(cx),
                TextField::new(&self.location),
                cx,
            ))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AnyWindowHandle, App, AppContext as _, TestAppContext, Window};

    use hermit_ai::{Provider, Settings};
    use hermit_desktop::autostart;

    use super::super::{self as settings, SettingsWindow};
    use crate::preferences::{self, Preferences};

    /// Opens the AI settings with `saved` as the user's, and the tools of
    /// `installed` there.
    fn open(saved: Settings, installed: &[Provider], cx: &mut TestAppContext) -> AnyWindowHandle {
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
                hermit_ai::set_installed_for_test(installed, cx);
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

    #[gpui_kit::test]
    fn looking_changes_nothing(cx: &mut TestAppContext) {
        let handle = open(Settings::default(), Provider::ALL, cx);
        assert!(!is_shown(handle, "ai-location-error", cx));
        // From the sidebar through every control and out again.
        for _ in 0..6 {
            press(handle, "tab", cx);
        }
        assert_eq!(saved(cx), Settings::default());
    }

    #[gpui_kit::test]
    fn each_provider_keeps_its_model(cx: &mut TestAppContext) {
        let handle = open(Settings::default(), Provider::ALL, cx);
        click(handle, "ai-model-control", cx);
        click(handle, "ai-model-claude-large", cx);
        assert_eq!(saved(cx).model(Provider::Claude), Some("claude-large"));

        click(handle, "ai-provider-control", cx);
        click(handle, "ai-provider-openai", cx);
        assert_eq!(saved(cx).provider(), Some(Provider::OpenAi));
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
    fn a_model_the_tool_does_not_name_stays_listed(cx: &mut TestAppContext) {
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
    fn without_a_choice_the_installed_provider_shows(cx: &mut TestAppContext) {
        let handle = open(Settings::default(), &[Provider::OpenAi], cx);
        assert!(!is_shown(handle, "ai-location-error", cx));
        click(handle, "ai-provider-control", cx);
        cx.update_window(handle, |_, window, _| {
            assert_eq!(window.find("ai-provider-openai").selected(), Some(true));
        })
        .unwrap();
        assert_eq!(saved(cx), Settings::default());
    }

    #[gpui_kit::test]
    fn a_missing_tool_is_mentioned(cx: &mut TestAppContext) {
        let handle = open(Settings::default(), &[], cx);
        assert!(is_shown(handle, "ai-location-error", cx));
    }

    #[gpui_kit::test]
    fn a_wrong_location_is_kept_and_mentioned_once_it_is_entered(cx: &mut TestAppContext) {
        let handle = open(Settings::default(), Provider::ALL, cx);
        for _ in 0..4 {
            press(handle, "tab", cx);
        }
        input(handle, "/opt/claude", cx);
        assert_eq!(
            saved(cx).program(Provider::Claude),
            Some(Path::new("/opt/claude"))
        );
        assert!(!is_shown(handle, "ai-location-error", cx));

        // The page stays with Claude, though OpenAI's tool is there.
        press(handle, "tab", cx);
        assert!(is_shown(handle, "ai-location-error", cx));
        press(handle, "shift-tab", cx);
        input(handle, "-code", cx);
        press(handle, "enter", cx);
        assert!(is_shown(handle, "ai-location-error", cx));
        assert_eq!(saved(cx).provider(), Some(Provider::Claude));

        // Each provider has its own.
        click(handle, "ai-provider-control", cx);
        click(handle, "ai-provider-openai", cx);
        assert!(!is_shown(handle, "ai-location-error", cx));
        assert_eq!(saved(cx).program(Provider::OpenAi), None);
        assert_eq!(
            saved(cx).program(Provider::Claude),
            Some(Path::new("/opt/claude-code"))
        );
    }

    #[gpui_kit::test]
    fn instructions_are_kept_and_tab_leaves_them(cx: &mut TestAppContext) {
        let handle = open(Settings::default(), Provider::ALL, cx);
        for _ in 0..3 {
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

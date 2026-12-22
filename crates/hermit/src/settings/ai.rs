//! The AI part of the settings window: whose AI Hermit asks, the user's API
//! key there, the model, and the user's own instructions.
//!
//! The key goes from its field to the system's password store, and is never
//! read back to be shown. Whether there is one is asked only once this part is
//! shown, as the system may then prompt the user.

use gpui_kit::assets::IconName;
use gpui_kit::base::input::{InputEvent, InputState, TextareaState};
use gpui_kit::base::{TestSupportExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use hermit_ai::{Error, ErrorKind, Model, Provider};
use hermit_ui::components::{Button, Link, Select, SelectOption, TextArea, TextField};
use hermit_ui::theme::ActiveTheme;

use super::{Revealed, error_text, setting_row};
use crate::preferences;

/// The option that stands for whatever the default model is. No model has an
/// empty id, and choosing it chooses none.
const DEFAULT_MODEL: &str = "";

/// What is known of the user's account at one provider. Each keeps its own,
/// so an answer that comes in after the user switched lands where it belongs,
/// and what is typed for one never reaches the other.
struct Account {
    provider: Provider,
    key: Key,
    /// What the user is typing as the key, until it is saved.
    field: Entity<InputState>,
    /// Whether the saved key is being replaced, so its field shows.
    is_replacing: bool,
    /// Why the last change to the key failed.
    change_error: Option<Error>,
    /// Saves or removes the key; `None` when neither is going on.
    change: Option<Task<()>>,
    models: Models,
    /// Finds out whether there is a key, or lists the models. Dropped for a
    /// newer one, so an answer for an old key does not count.
    reading: Option<Task<()>>,
}

enum Key {
    /// Not asked for yet.
    Unknown,
    /// Waiting for the password store, which may be prompting the user.
    Looking,
    Missing,
    Saved,
    /// The password store cannot be used.
    Unavailable,
}

enum Models {
    /// Nothing to list them with, or not asked for yet.
    Unknown,
    Loading,
    Listed(Vec<Model>),
    Failed(Error),
}

impl Account {
    fn new(provider: Provider, window: &mut Window, cx: &mut Context<AiSettings>) -> Self {
        let field = TextField::new_secret_state(
            format!("API key for {}", provider.name()),
            "Paste your API key",
            window,
            cx,
        );
        Self {
            provider,
            key: Key::Unknown,
            field,
            is_replacing: false,
            change_error: None,
            change: None,
            models: Models::Unknown,
            reading: None,
        }
    }

    /// What went wrong with the key: the last change to it, or the provider
    /// not accepting it.
    fn key_error(&self) -> Option<SharedString> {
        let name = self.provider.name();
        if let Some(error) = &self.change_error {
            return Some(match error.kind() {
                ErrorKind::KeyStoreUnavailable => format!(
                    "{NO_PASSWORD_STORE} Nothing was changed. Check that it is running and \
                     unlocked, then try again."
                )
                .into(),
                _ => error.to_string().into(),
            });
        }
        match &self.models {
            Models::Failed(error) if error.kind() == ErrorKind::KeyRejected => Some(
                format!("{name} did not accept this API key. Replace it with one that works.")
                    .into(),
            ),
            _ => None,
        }
    }
}

/// Says that there is no password store, or that it stays locked. A sentence.
#[cfg(target_os = "linux")]
const NO_PASSWORD_STORE: &str = "Hermit could not use your system's password store, such as GNOME \
                                 Keyring or KWallet.";
#[cfg(not(target_os = "linux"))]
const NO_PASSWORD_STORE: &str = "Hermit could not use your system's password store.";

/// Where the user makes an API key.
fn keys_page(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "https://platform.claude.com/settings/keys",
        Provider::OpenAi => "https://platform.openai.com/api-keys",
    }
}

/// How the password store and the controls name a provider.
fn provider_id(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "claude",
        Provider::OpenAi => "openai",
    }
}

pub(super) struct AiSettings {
    accounts: Vec<Account>,
    instructions: Entity<TextareaState>,
    /// Scrolls this part, which the window does.
    scroll: ScrollHandle,
    /// The buttons that go away when they are used, so focus can move on from
    /// them to what takes their place.
    save: FocusHandle,
    replace: FocusHandle,
    remove: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl AiSettings {
    pub(super) fn new(scroll: ScrollHandle, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let accounts: Vec<_> = Provider::ALL
            .into_iter()
            .map(|provider| Account::new(provider, window, cx))
            .collect();
        let instructions = TextArea::new_state(
            "Instructions for the AI",
            "For example: Use British spelling",
            preferences::get(cx).ai().instructions().to_owned(),
            window,
            cx,
        );

        let mut subscriptions: Vec<_> = accounts
            .iter()
            .map(|account| {
                let provider = account.provider;
                cx.subscribe_in(&account.field, window, move |this, _, event, window, cx| {
                    match event {
                        InputEvent::PressEnter { .. } => this.save_key(provider, window, cx),
                        // The button to save it depends on whether there is text.
                        InputEvent::Change => cx.notify(),
                        InputEvent::Focus | InputEvent::Blur => {}
                    }
                })
            })
            .collect();
        subscriptions.push(cx.subscribe(&instructions, |_, state, event, cx| {
            if matches!(event, InputEvent::Change) {
                let text = state.read(cx).value();
                preferences::update_while_typing(cx, |preferences| {
                    preferences.ai_mut().set_instructions(text);
                });
            }
        }));
        Self {
            accounts,
            instructions,
            scroll,
            save: cx.focus_handle(),
            replace: cx.focus_handle(),
            remove: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    /// Finds out about the chosen provider's key and models, unless that is
    /// known. Called when this part is shown.
    pub(super) fn show(&mut self, cx: &mut Context<Self>) {
        let provider = preferences::get(cx).ai().provider();
        let account = self.account(provider);
        match (&account.key, &account.models) {
            (Key::Unknown | Key::Unavailable, _) => self.look_for_key(provider, cx),
            (Key::Saved, Models::Failed(_)) => self.list_models(provider, cx),
            _ => {}
        }
    }

    fn account(&mut self, provider: Provider) -> &mut Account {
        self.accounts
            .iter_mut()
            .find(|account| account.provider == provider)
            .expect("an account for every provider")
    }

    fn look_for_key(&mut self, provider: Provider, cx: &mut Context<Self>) {
        let has_key = hermit_ai::has_key(provider, cx);
        let looking = cx.spawn(async move |this, cx| {
            let has_key = has_key.await;
            this.update(cx, |this, cx| {
                let account = this.account(provider);
                account.key = match has_key {
                    Ok(true) => Key::Saved,
                    Ok(false) => Key::Missing,
                    Err(_) => Key::Unavailable,
                };
                if matches!(account.key, Key::Saved) {
                    this.list_models(provider, cx);
                }
                cx.notify();
            })
            .ok();
        });
        let account = self.account(provider);
        account.key = Key::Looking;
        account.models = Models::Unknown;
        account.reading = Some(looking);
        cx.notify();
    }

    fn list_models(&mut self, provider: Provider, cx: &mut Context<Self>) {
        let models = hermit_ai::models(provider, cx);
        let listing = cx.spawn(async move |this, cx| {
            let models = models.await;
            this.update(cx, |this, cx| {
                let account = this.account(provider);
                account.models = match models {
                    Ok(models) => Models::Listed(models),
                    Err(error) => {
                        // Removed by something other than Hermit.
                        if error.kind() == ErrorKind::NoKey {
                            account.key = Key::Missing;
                        }
                        Models::Failed(error)
                    }
                };
                cx.notify();
            })
            .ok();
        });
        let account = self.account(provider);
        account.models = Models::Loading;
        account.reading = Some(listing);
        cx.notify();
    }

    /// Saves what is typed as the key of `provider`, and lists the models with
    /// it, which shows whether the provider accepts it.
    fn save_key(&mut self, provider: Provider, window: &mut Window, cx: &mut Context<Self>) {
        let account = self.account(provider);
        let key = account.field.read(cx).value();
        if account.change.is_some() || key.trim().is_empty() {
            return;
        }
        let saved = hermit_ai::save_key(provider, &key, cx);
        self.change_key(provider, saved, window, cx, move |this, window, cx| {
            let account = this.account(provider);
            account.key = Key::Saved;
            account.is_replacing = false;
            let field = account.field.clone();
            let had_focus = field.focus_handle(cx).is_focused(window);
            // Also forgets how to undo it, so nothing typed can come back.
            field.update(cx, |field, cx| field.set_value("", window, cx));
            if had_focus || this.save.is_focused(window) && this.is_chosen(provider, cx) {
                window.focus(&this.replace, cx);
            }
            this.list_models(provider, cx);
        });
    }

    fn remove_key(&mut self, provider: Provider, window: &mut Window, cx: &mut Context<Self>) {
        if self.account(provider).change.is_some() {
            return;
        }
        let removed = hermit_ai::remove_key(provider, cx);
        self.change_key(provider, removed, window, cx, move |this, window, cx| {
            let account = this.account(provider);
            account.key = Key::Missing;
            account.models = Models::Unknown;
            account.reading = None;
            let field = account.field.focus_handle(cx);
            if this.remove.is_focused(window) && this.is_chosen(provider, cx) {
                window.focus(&field, cx);
            }
        });
    }

    /// Waits for `change` to the key of `provider`, then calls `on_success`,
    /// or keeps why it failed.
    fn change_key(
        &mut self,
        provider: Provider,
        change: Task<Result<(), Error>>,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_success: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let changing = cx.spawn_in(window, async move |this, cx| {
            let result = change.await;
            // Fails when the window closed. The key is changed all the same.
            this.update_in(cx, |this, window, cx| {
                this.account(provider).change = None;
                match result {
                    Ok(()) => on_success(this, window, cx),
                    Err(error) => this.account(provider).change_error = Some(error),
                }
                cx.notify();
            })
            .ok();
        });
        let account = self.account(provider);
        account.change_error = None;
        account.change = Some(changing);
        cx.notify();
    }

    /// Shows the field to type another key in, or leaves the saved one as it
    /// is.
    fn set_replacing(
        &mut self,
        provider: Provider,
        is_replacing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let account = self.account(provider);
        account.is_replacing = is_replacing;
        account.change_error = None;
        let field = account.field.clone();
        if is_replacing {
            window.focus(&field.focus_handle(cx), cx);
        } else {
            field.update(cx, |field, cx| field.set_value("", window, cx));
            window.focus(&self.replace, cx);
        }
        cx.notify();
    }

    fn is_chosen(&self, provider: Provider, cx: &App) -> bool {
        preferences::get(cx).ai().provider() == provider
    }

    fn render_provider(&self, provider: Provider, cx: &mut Context<Self>) -> AnyElement {
        const LABEL: &str = "Provider";
        let name = provider.name();
        let view = cx.entity().downgrade();
        let select = Select::new("ai-provider", LABEL)
            .options(
                Provider::ALL
                    .map(|provider| SelectOption::new(provider_id(provider), provider.name())),
            )
            .selected(provider_id(provider))
            .on_change(move |id, _, cx| {
                let Some(provider) = Provider::ALL
                    .into_iter()
                    .find(|&provider| provider_id(provider) == id.as_ref())
                else {
                    return;
                };
                preferences::update(cx, |preferences| {
                    preferences.ai_mut().set_provider(provider);
                });
                view.update(cx, |this, cx| this.show(cx)).ok();
            });
        setting_row(
            "ai-provider",
            LABEL,
            format!(
                "What you have the AI work on goes to {name}, which bills your account for it."
            ),
            None,
            div().w(rems(9.)).child(select),
            cx,
        )
        .into_any_element()
    }

    /// The key: a field to type it in, or that there is one.
    fn render_key(&self, account: &Account, cx: &mut Context<Self>) -> AnyElement {
        let provider = account.provider;
        let control = match account.key {
            Key::Unknown | Key::Looking => Some(
                status_text(
                    "ai-key-status",
                    "Looking for your API key. Your system may ask you to unlock it.",
                    cx,
                )
                .into_any_element(),
            ),
            Key::Unavailable => None,
            Key::Saved if !account.is_replacing => {
                Some(self.render_saved_key(account, cx).into_any_element())
            }
            Key::Saved | Key::Missing => {
                Some(self.render_key_field(account, cx).into_any_element())
            }
        };
        let error = match account.key {
            Key::Unavailable => Some(
                format!(
                    "{NO_PASSWORD_STORE} Hermit keeps API keys only there, so the AI needs it. \
                     Check that it is running and unlocked."
                )
                .into(),
            ),
            _ => account.key_error(),
        };
        v_flex()
            .gap_2()
            .text_sm()
            .child(heading(
                "API key",
                "Hermit keeps it in your system's password store.",
                cx,
            ))
            .children(control)
            .when_some(error, |key, error| {
                key.child(error_text("ai-key-error", error, cx))
            })
            .when(matches!(account.key, Key::Unavailable), |key| {
                key.child(
                    h_flex().child(
                        Button::new("ai-key-retry", "Try again").on_click(cx.listener(
                            move |this, event, window, cx| {
                                focus_before(event, window, cx);
                                this.look_for_key(provider, cx);
                            },
                        )),
                    ),
                )
            })
            .into_any_element()
    }

    fn render_saved_key(&self, account: &Account, cx: &mut Context<Self>) -> impl IntoElement {
        let provider = account.provider;
        let is_changing = account.change.is_some();
        // A check beside a key that does not work would say it does.
        let is_fine = !is_changing && account.key_error().is_none();
        h_flex()
            .flex_wrap()
            .gap_x_4()
            .gap_y_2()
            .child(
                h_flex()
                    .flex_1()
                    .min_w(rems(9.))
                    .gap_2()
                    .when(is_fine, |status| status.child(IconName::Check))
                    .child(status_text(
                        "ai-key-status",
                        if is_changing {
                            "Removing your API key…"
                        } else {
                            "Your API key is saved"
                        },
                        cx,
                    )),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("ai-key-replace", "Replace…")
                            .track_focus(&self.replace)
                            .disabled(is_changing)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.set_replacing(provider, true, window, cx);
                            })),
                    )
                    .child(
                        Button::new("ai-key-remove", "Remove")
                            .track_focus(&self.remove)
                            .disabled(is_changing)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.remove_key(provider, window, cx);
                            })),
                    ),
            )
    }

    fn render_key_field(&self, account: &Account, cx: &mut Context<Self>) -> impl IntoElement {
        let provider = account.provider;
        let is_changing = account.change.is_some();
        let is_empty = account.field.read(cx).value().trim().is_empty();
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(rems(10.))
                            .child(TextField::new("ai-key", &account.field)),
                    )
                    .child(
                        Button::new("ai-key-save", if is_changing { "Saving…" } else { "Save" })
                            .track_focus(&self.save)
                            .disabled(is_changing || is_empty)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.save_key(provider, window, cx);
                            })),
                    )
                    .when(account.is_replacing, |row| {
                        row.child(
                            Button::new("ai-key-cancel", "Cancel")
                                .disabled(is_changing)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.set_replacing(provider, false, window, cx);
                                })),
                        )
                    }),
            )
            // In a row, so it is no wider than its text.
            .child(h_flex().child(Link::new(
                "ai-key-link",
                format!("Get an API key from {}", provider.name()),
                keys_page(provider),
            )))
    }

    fn render_model(&self, account: &Account, cx: &mut Context<Self>) -> AnyElement {
        const LABEL: &str = "Model";
        let provider = account.provider;
        let name = provider.name();
        let settings = preferences::get(cx).ai();
        let chosen = settings.model(provider);
        let is_default = chosen == provider.default_model();
        let listed = match &account.models {
            Models::Listed(models) => Some(models.as_slice()),
            _ => None,
        };
        let is_unlisted =
            !is_default && listed.is_some_and(|models| models.iter().all(|m| m.id() != chosen));

        let status: SharedString = match (&account.key, &account.models) {
            (Key::Unknown | Key::Looking, _) | (_, Models::Loading) => "Loading the models…".into(),
            (Key::Missing, _) => "Add an API key to see which models you can choose.".into(),
            (Key::Unavailable, _) | (_, Models::Unknown) => {
                "Without your API key, Hermit cannot see which models you can choose.".into()
            }
            (_, Models::Failed(error)) if error.kind() == ErrorKind::KeyRejected => {
                format!("{name} lists its models only for an API key it accepts.").into()
            }
            (_, Models::Failed(_)) => "Hermit could not list the models.".into(),
            (_, Models::Listed(models)) if models.is_empty() => {
                format!("{name} lists no models for your API key.").into()
            }
            (_, Models::Listed(_)) => {
                "Default is Hermit's choice, and moves on to newer models.".into()
            }
        };
        let failure = match (&account.key, &account.models) {
            (Key::Saved, Models::Failed(error)) if error.kind() != ErrorKind::KeyRejected => {
                Some(explain(error))
            }
            _ if is_unlisted => Some(
                format!(
                    "{name} does not list {chosen} for your API key, so AI commands may fail. \
                     Choose another model."
                )
                .into(),
            ),
            _ => None,
        };
        let can_retry = matches!(
            (&account.key, &account.models),
            (Key::Saved, Models::Failed(_))
        ) && failure.is_some();

        let select = Select::new("ai-model", LABEL)
            .options(model_options(provider, chosen, listed))
            .selected(if is_default {
                SharedString::from(DEFAULT_MODEL)
            } else {
                chosen.to_owned().into()
            })
            .on_change(move |id, _, cx| {
                preferences::update(cx, |preferences| {
                    preferences.ai_mut().set_model(provider, id);
                });
            });
        let model = v_flex()
            .gap_2()
            .text_sm()
            .child(heading(LABEL, status, cx))
            .child(select)
            .when_some(failure, |model, failure| {
                model.child(error_text("ai-model-error", failure, cx))
            })
            .into_any_element();
        v_flex()
            .gap_2()
            .child(Revealed::new("ai-model-row", &self.scroll, model))
            .when(can_retry, |row| {
                let retry = Button::new("ai-model-retry", "Try again").on_click(cx.listener(
                    move |this, event, window, cx| {
                        focus_before(event, window, cx);
                        this.list_models(provider, cx);
                    },
                ));
                // On its own, as what the provider said may be long.
                row.child(Revealed::new(
                    "ai-model-retry-row",
                    &self.scroll,
                    h_flex().child(retry),
                ))
            })
            .into_any_element()
    }

    fn render_instructions(&self, cx: &App) -> AnyElement {
        v_flex()
            .gap_2()
            .text_sm()
            .child(heading(
                "Instructions",
                "Added to what every AI command already asks. They do not replace it.",
                cx,
            ))
            .child(TextArea::new("ai-instructions", &self.instructions))
            .into_any_element()
    }
}

/// What to choose a model from: the default, the chosen one even when it is
/// not listed, and the listed ones.
fn model_options(provider: Provider, chosen: &str, listed: Option<&[Model]>) -> Vec<SelectOption> {
    let default = provider.default_model();
    let models = listed.unwrap_or_default();
    let name_of = |id: &str| {
        models
            .iter()
            .find(|model| model.id() == id)
            .map_or_else(|| id.to_owned(), |model| model.name().to_owned())
    };
    let mut options = vec![SelectOption::new(
        DEFAULT_MODEL,
        format!("Default ({})", name_of(default)),
    )];
    if chosen != default && models.iter().all(|model| model.id() != chosen) {
        options.push(SelectOption::new(chosen.to_owned(), chosen.to_owned()));
    }
    options.extend(
        models
            .iter()
            .filter(|model| model.id() != default)
            .map(|model| SelectOption::new(model.id().to_owned(), model.name().to_owned())),
    );
    options
}

/// What a setting is called and what to know about it, above its control.
fn heading(label: &'static str, description: impl Into<SharedString>, cx: &App) -> Div {
    let theme = cx.theme();
    v_flex()
        .gap_0p5()
        .child(div().text_color(theme.foreground).child(label))
        .child(
            div()
                .text_color(theme.muted_foreground)
                .child(description.into()),
        )
}

/// Moves focus from a button that goes away when it is used to the control
/// before it, so the keyboard goes on from there rather than from the top.
fn focus_before(event: &ClickEvent, window: &mut Window, cx: &mut App) {
    if event.is_keyboard() {
        window.focus_prev(cx);
    }
}

/// The error, with what the provider said about it.
fn explain(error: &Error) -> SharedString {
    match error.detail() {
        Some(detail) => format!("{error} It said: {detail}").into(),
        None => error.to_string().into(),
    }
}

/// How something is going, for the eye and for assistive technology.
fn status_text(id: &'static str, text: &'static str, cx: &App) -> impl IntoElement {
    div()
        .id(id)
        .role(Role::Status)
        .aria_label(text)
        .min_w_0()
        .text_color(cx.theme().foreground)
        .child(text)
        .test_support()
}

impl Render for AiSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let provider = preferences::get(cx).ai().provider();
        let account = self
            .accounts
            .iter()
            .find(|account| account.provider == provider);
        v_flex()
            .gap_6()
            .child(Revealed::new(
                "ai-provider-row",
                &self.scroll,
                self.render_provider(provider, cx),
            ))
            .when_some(account, |view, account| {
                view.child(Revealed::new(
                    "ai-key-row",
                    &self.scroll,
                    self.render_key(account, cx),
                ))
                .child(self.render_model(account, cx))
            })
            .child(Revealed::new(
                "ai-instructions-row",
                &self.scroll,
                self.render_instructions(cx),
            ))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use gpui_kit::test::{ElementSnapshot, TestQueryExt as _, TestWindowExt as _};
    use gpui_kit::{AnyWindowHandle, AppContext as _, TestAppContext, px, size};
    use hermit_ai::{ErrorKind, FakeAi, Model, Provider, init_for_test};

    use super::super::tests::{click, open, press};
    use crate::preferences;

    const SECRET: &str = "sk-secret-1";

    /// The fake AI, with a key for no provider.
    fn without_keys(cx: &mut TestAppContext) -> FakeAi {
        let ai = cx.update(init_for_test);
        for provider in Provider::ALL {
            cx.update(|cx| ai.set_key(provider, None, cx));
        }
        ai
    }

    /// Opens the settings window on the AI part, and waits until it is done
    /// finding out about the key and the models.
    fn open_ai(cx: &mut TestAppContext) -> AnyWindowHandle {
        let handle = open(cx);
        // Only the active window tells what gets and loses focus.
        cx.update_window(handle, |_, window, _| window.activate_window())
            .unwrap();
        click(handle, "ai", cx);
        cx.run_until_parked();
        handle
    }

    fn find(
        handle: AnyWindowHandle,
        id: &'static str,
        cx: &mut TestAppContext,
    ) -> Option<ElementSnapshot> {
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            // The first frame tells what lost and got focus, which scrolls to
            // it and closes lists for the next.
            window.render_frame(cx);
            window.render_frame(cx);
            window.try_find(id)
        })
        .unwrap()
    }

    /// What the element with `id` says, or nothing when it is not there.
    fn says(handle: AnyWindowHandle, id: &'static str, cx: &mut TestAppContext) -> String {
        find(handle, id, cx)
            .and_then(|element| element.label().map(str::to_owned))
            .unwrap_or_default()
    }

    /// What the select with `id` shows as chosen.
    fn chosen(handle: AnyWindowHandle, id: &'static str, cx: &mut TestAppContext) -> String {
        find(handle, id, cx)
            .and_then(|element| element.value().map(str::to_owned))
            .unwrap_or_default()
    }

    fn is_focused(handle: AnyWindowHandle, id: &'static str, cx: &mut TestAppContext) -> bool {
        find(handle, id, cx).is_some_and(|element| element.focused() == Some(true))
    }

    /// Types `text` where focus is.
    fn type_text(handle: AnyWindowHandle, text: &str, cx: &mut TestAppContext) {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.input(text, cx);
        })
        .unwrap();
    }

    /// Chooses the option with `option` of the select with `id`.
    fn choose(
        handle: AnyWindowHandle,
        id: &'static str,
        option: &'static str,
        cx: &mut TestAppContext,
    ) {
        click(handle, id, cx);
        click(handle, option, cx);
    }

    fn has_key(provider: Provider, cx: &mut TestAppContext) -> bool {
        let has_key = cx.update(|cx| hermit_ai::has_key(provider, cx));
        cx.foreground_executor().block_test(has_key).unwrap()
    }

    fn ai_settings(cx: &mut TestAppContext) -> hermit_ai::Settings {
        cx.update(|cx| preferences::get(cx).ai().clone())
    }

    fn model(id: &str) -> Model {
        Model::new(id, format!("Model {id}"))
    }

    #[gpui_kit::test]
    fn the_password_store_is_asked_only_once_the_ai_part_shows(cx: &mut TestAppContext) {
        let ai = cx.update(init_for_test);
        let handle = open(cx);
        click(handle, "telemetry", cx);
        cx.run_until_parked();
        assert_eq!(ai.key_prompts(), 0);

        click(handle, "ai", cx);
        cx.run_until_parked();
        // Only for the chosen provider, and once for the key and the models.
        assert_eq!(ai.key_prompts(), 1);
        click(handle, "general", cx);
        click(handle, "ai", cx);
        cx.run_until_parked();
        assert_eq!(ai.key_prompts(), 1);
    }

    #[gpui_kit::test]
    fn a_typed_key_is_saved_and_not_shown_again(cx: &mut TestAppContext) {
        let ai = without_keys(cx);
        ai.set_models(Provider::Claude, Ok(vec![model("claude-x")]));
        let handle = open_ai(cx);
        assert!(says(handle, "ai-model-option-", cx).is_empty());

        click(handle, "ai-key", cx);
        type_text(handle, SECRET, cx);
        assert_eq!(find(handle, "ai-key", cx).unwrap().value(), None);
        assert_nothing_tells(SECRET, handle, cx);

        click(handle, "ai-key-save", cx);
        assert_eq!(says(handle, "ai-key-status", cx), "Your API key is saved");
        assert!(find(handle, "ai-key", cx).is_none());
        // Focus moves on from the button that is gone.
        assert!(is_focused(handle, "ai-key-replace", cx));
        assert_nothing_tells(SECRET, handle, cx);
        assert!(has_key(Provider::Claude, cx));
        assert!(!has_key(Provider::OpenAi, cx));
        assert_eq!(ai_settings(cx), hermit_ai::Settings::default());

        // The models are listed with it.
        click(handle, "ai-model", cx);
        assert_eq!(
            says(handle, "ai-model-option-claude-x", cx),
            "Model claude-x"
        );
    }

    /// Checks that no element gives `secret` to assistive technology.
    fn assert_nothing_tells(secret: &str, handle: AnyWindowHandle, cx: &mut TestAppContext) {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            for element in window.elements() {
                for text in [element.label(), element.value()].into_iter().flatten() {
                    assert!(!text.contains(secret), "{text}");
                }
            }
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn a_saved_key_is_replaced_or_kept(cx: &mut TestAppContext) {
        cx.update(init_for_test);
        let handle = open_ai(cx);
        click(handle, "ai-key-replace", cx);
        assert!(is_focused(handle, "ai-key", cx));
        type_text(handle, "sk-other", cx);
        click(handle, "ai-key-cancel", cx);
        assert_eq!(says(handle, "ai-key-status", cx), "Your API key is saved");
        assert!(is_focused(handle, "ai-key-replace", cx));

        // What was typed is gone, so there is nothing to save by accident.
        click(handle, "ai-key-replace", cx);
        press(handle, "enter", cx);
        assert!(find(handle, "ai-key", cx).is_some());
        type_text(handle, "sk-new", cx);
        press(handle, "enter", cx);
        assert_eq!(says(handle, "ai-key-status", cx), "Your API key is saved");
        assert!(has_key(Provider::Claude, cx));
    }

    #[gpui_kit::test]
    fn a_key_is_removed(cx: &mut TestAppContext) {
        cx.update(init_for_test);
        let handle = open_ai(cx);
        click(handle, "ai-key-remove", cx);
        assert!(is_focused(handle, "ai-key", cx));
        assert!(!has_key(Provider::Claude, cx));
        assert!(has_key(Provider::OpenAi, cx));
    }

    #[gpui_kit::test]
    fn a_key_the_provider_rejects_says_so_until_it_is_replaced(cx: &mut TestAppContext) {
        let ai = without_keys(cx);
        ai.set_models(Provider::Claude, Err(ErrorKind::KeyRejected));
        let handle = open_ai(cx);
        click(handle, "ai-key", cx);
        type_text(handle, "sk-wrong", cx);
        press(handle, "enter", cx);
        assert!(says(handle, "ai-key-error", cx).contains("did not accept"));
        // Said once, by the key.
        assert!(find(handle, "ai-model-error", cx).is_none());

        ai.set_models(Provider::Claude, Ok(vec![model("claude-x")]));
        click(handle, "ai-key-replace", cx);
        type_text(handle, "sk-right", cx);
        press(handle, "enter", cx);
        assert!(find(handle, "ai-key-error", cx).is_none());
    }

    #[gpui_kit::test]
    fn what_is_not_a_key_stays_to_be_corrected(cx: &mut TestAppContext) {
        without_keys(cx);
        let handle = open_ai(cx);
        click(handle, "ai-key", cx);
        // Nothing to save yet.
        press(handle, "enter", cx);
        assert!(find(handle, "ai-key-error", cx).is_none());

        type_text(handle, "my key", cx);
        press(handle, "enter", cx);
        assert!(says(handle, "ai-key-error", cx).contains("not an API key"));
        assert!(is_focused(handle, "ai-key", cx));
        for _ in 0.." key".len() {
            press(handle, "backspace", cx);
        }
        press(handle, "enter", cx);
        assert_eq!(says(handle, "ai-key-status", cx), "Your API key is saved");
        assert!(find(handle, "ai-key-error", cx).is_none());
    }

    #[gpui_kit::test]
    fn without_a_password_store_the_page_says_so(cx: &mut TestAppContext) {
        let ai = cx.update(init_for_test);
        cx.update(|cx| ai.set_key_store_available(false, cx));
        let handle = open_ai(cx);
        assert!(says(handle, "ai-key-error", cx).contains("password store"));
        assert!(find(handle, "ai-key", cx).is_none());
        // The rest works on.
        assert!(chosen(handle, "ai-model", cx).starts_with("Default"));
        choose(handle, "ai-provider", "ai-provider-option-openai", cx);
        assert_eq!(ai_settings(cx).provider(), Provider::OpenAi);

        cx.run_until_parked();
        cx.update(|cx| ai.set_key_store_available(true, cx));
        click(handle, "ai-key-retry", cx);
        assert_eq!(says(handle, "ai-key-status", cx), "Your API key is saved");
    }

    #[gpui_kit::test]
    fn a_change_the_password_store_refuses_says_so(cx: &mut TestAppContext) {
        let ai = without_keys(cx);
        let handle = open_ai(cx);
        cx.update(|cx| ai.set_key_store_available(false, cx));
        click(handle, "ai-key", cx);
        type_text(handle, SECRET, cx);
        press(handle, "enter", cx);
        assert!(says(handle, "ai-key-error", cx).contains("Nothing was changed"));

        // What was typed is still there to try again.
        cx.update(|cx| ai.set_key_store_available(true, cx));
        press(handle, "enter", cx);
        assert_eq!(says(handle, "ai-key-status", cx), "Your API key is saved");

        cx.update(|cx| ai.set_key_store_available(false, cx));
        click(handle, "ai-key-remove", cx);
        assert!(says(handle, "ai-key-error", cx).contains("Nothing was changed"));
        assert_eq!(says(handle, "ai-key-status", cx), "Your API key is saved");
    }

    #[gpui_kit::test]
    fn an_unsaved_key_does_not_go_to_the_other_provider(cx: &mut TestAppContext) {
        without_keys(cx);
        let handle = open_ai(cx);
        click(handle, "ai-key", cx);
        type_text(handle, SECRET, cx);
        choose(handle, "ai-provider", "ai-provider-option-openai", cx);
        assert_eq!(says(handle, "ai-key", cx), "API key for OpenAI");
        click(handle, "ai-key", cx);
        press(handle, "enter", cx);
        click(handle, "ai-key-save", cx);
        assert!(find(handle, "ai-key", cx).is_some());
        assert!(!has_key(Provider::OpenAi, cx));

        // Back at its own provider, it is still there to be saved.
        choose(handle, "ai-provider", "ai-provider-option-claude", cx);
        click(handle, "ai-key-save", cx);
        assert_eq!(says(handle, "ai-key-status", cx), "Your API key is saved");
        assert!(has_key(Provider::Claude, cx));
        assert!(!has_key(Provider::OpenAi, cx));
    }

    #[gpui_kit::test]
    fn a_key_saved_while_switching_stays_with_its_provider(cx: &mut TestAppContext) {
        let ai = without_keys(cx);
        ai.set_models(Provider::Claude, Err(ErrorKind::KeyRejected));
        let handle = open_ai(cx);
        // Shown before, so nothing about it is still to be found out.
        choose(handle, "ai-provider", "ai-provider-option-openai", cx);
        cx.run_until_parked();
        choose(handle, "ai-provider", "ai-provider-option-claude", cx);
        click(handle, "ai-key", cx);
        type_text(handle, SECRET, cx);
        press(handle, "enter", cx);
        // Switched before the password store and the provider answered.
        choose(handle, "ai-provider", "ai-provider-option-openai", cx);
        click(handle, "ai-key", cx);
        type_text(handle, "sk-open", cx);
        cx.run_until_parked();

        assert!(find(handle, "ai-key-error", cx).is_none());
        assert!(is_focused(handle, "ai-key", cx));
        assert!(!has_key(Provider::OpenAi, cx));
        press(handle, "enter", cx);
        assert_eq!(says(handle, "ai-key-status", cx), "Your API key is saved");
        choose(handle, "ai-provider", "ai-provider-option-claude", cx);
        assert!(says(handle, "ai-key-error", cx).contains("Claude did not accept"));
    }

    #[gpui_kit::test]
    fn models_that_come_late_are_listed_for_their_provider(cx: &mut TestAppContext) {
        let ai = cx.update(init_for_test);
        ai.set_models(Provider::Claude, Ok(vec![model("claude-x")]));
        ai.set_models(Provider::OpenAi, Ok(vec![model("gpt-x")]));
        // The system prompts the user, who takes a moment.
        ai.set_key_prompt(Duration::from_secs(5));
        let handle = open_ai(cx);
        assert!(says(handle, "ai-key-status", cx).starts_with("Looking for"));
        choose(handle, "ai-provider", "ai-provider-option-openai", cx);
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(5));
        cx.run_until_parked();

        click(handle, "ai-model", cx);
        assert!(find(handle, "ai-model-option-gpt-x", cx).is_some());
        assert!(find(handle, "ai-model-option-claude-x", cx).is_none());
        press(handle, "escape", cx);
        choose(handle, "ai-provider", "ai-provider-option-claude", cx);
        click(handle, "ai-model", cx);
        assert!(find(handle, "ai-model-option-claude-x", cx).is_some());
        // The user was asked once for each.
        assert_eq!(ai.key_prompts(), 2);
    }

    #[gpui_kit::test]
    fn each_provider_keeps_its_model(cx: &mut TestAppContext) {
        let ai = cx.update(init_for_test);
        ai.set_models(Provider::Claude, Ok(vec![model("claude-x")]));
        ai.set_models(Provider::OpenAi, Ok(vec![model("gpt-x")]));
        let handle = open_ai(cx);
        choose(handle, "ai-model", "ai-model-option-claude-x", cx);
        choose(handle, "ai-provider", "ai-provider-option-openai", cx);
        cx.run_until_parked();
        choose(handle, "ai-model", "ai-model-option-gpt-x", cx);
        choose(handle, "ai-provider", "ai-provider-option-claude", cx);
        assert_eq!(chosen(handle, "ai-model", cx), "Model claude-x");
        let settings = ai_settings(cx);
        assert_eq!(settings.model(Provider::Claude), "claude-x");
        assert_eq!(settings.model(Provider::OpenAi), "gpt-x");
    }

    #[gpui_kit::test]
    fn the_default_model_is_chosen_as_no_model(cx: &mut TestAppContext) {
        let ai = cx.update(init_for_test);
        let default = Provider::Claude.default_model();
        ai.set_models(
            Provider::Claude,
            Ok(vec![model("claude-x"), Model::new(default, "Claude Best")]),
        );
        let handle = open_ai(cx);
        assert_eq!(chosen(handle, "ai-model", cx), "Default (Claude Best)");
        choose(handle, "ai-model", "ai-model-option-claude-x", cx);
        assert_ne!(ai_settings(cx), hermit_ai::Settings::default());
        choose(handle, "ai-model", "ai-model-option-", cx);
        // Nothing is kept, so it follows the default when that changes.
        assert_eq!(ai_settings(cx), hermit_ai::Settings::default());
    }

    #[gpui_kit::test]
    fn a_failed_list_of_models_can_be_tried_again(cx: &mut TestAppContext) {
        let ai = cx.update(init_for_test);
        ai.set_models(Provider::Claude, Err(ErrorKind::NoConnection));
        let handle = open_ai(cx);
        assert!(says(handle, "ai-model-error", cx).contains("Could not reach Claude"));
        assert!(find(handle, "ai-key-error", cx).is_none());
        assert!(chosen(handle, "ai-model", cx).starts_with("Default"));

        ai.set_models(Provider::Claude, Ok(vec![model("claude-x")]));
        while !is_focused(handle, "ai-model-retry", cx) {
            press(handle, "tab", cx);
        }
        press(handle, "enter", cx);
        assert!(find(handle, "ai-model-error", cx).is_none());
        // The button is gone, and focus did not go with it.
        assert!(is_focused(handle, "ai-model", cx));
        click(handle, "ai-model", cx);
        assert!(find(handle, "ai-model-option-claude-x", cx).is_some());
    }

    #[gpui_kit::test]
    fn a_chosen_model_that_is_not_listed_stays_chosen(cx: &mut TestAppContext) {
        let ai = without_keys(cx);
        ai.set_models(Provider::Claude, Ok(vec![model("claude-x")]));
        let handle = open(cx);
        cx.update(|cx| {
            preferences::update(cx, |p| p.ai_mut().set_model(Provider::Claude, "claude-old"));
        });
        click(handle, "ai", cx);
        // Without a list, there is nothing to say about it.
        assert_eq!(chosen(handle, "ai-model", cx), "claude-old");
        assert!(find(handle, "ai-model-error", cx).is_none());

        click(handle, "ai-key", cx);
        type_text(handle, SECRET, cx);
        press(handle, "enter", cx);
        assert_eq!(chosen(handle, "ai-model", cx), "claude-old");
        assert!(says(handle, "ai-model-error", cx).contains("claude-old"));
        click(handle, "ai-model", cx);
        assert!(find(handle, "ai-model-option-claude-old", cx).is_some());
        assert_eq!(ai_settings(cx).model(Provider::Claude), "claude-old");
    }

    #[gpui_kit::test]
    fn instructions_are_used_as_they_are_typed(cx: &mut TestAppContext) {
        cx.update(init_for_test);
        let handle = open_ai(cx);
        // High enough to click it without scrolling.
        cx.simulate_window_resize(handle, size(px(640.), px(800.)));
        click(handle, "ai-instructions", cx);
        type_text(handle, "Be brief", cx);
        press(handle, "enter", cx);
        type_text(handle, "Use British spelling", cx);
        cx.update(|cx| {
            assert_eq!(
                hermit_ai::settings(cx).instructions(),
                "Be brief\nUse British spelling"
            );
        });
        // Still there when the window opens again.
        press(handle, super::super::CLOSE_KEY, cx);
        cx.run_until_parked();
        cx.update(super::super::show);
        let handle = cx.windows()[0];
        click(handle, "ai", cx);
        assert_eq!(
            find(handle, "ai-instructions", cx).unwrap().value(),
            Some("Be brief\nUse British spelling")
        );
    }

    #[gpui_kit::test]
    fn the_link_opens_the_providers_page_for_keys(cx: &mut TestAppContext) {
        without_keys(cx);
        let handle = open_ai(cx);
        choose(handle, "ai-provider", "ai-provider-option-openai", cx);
        cx.run_until_parked();
        click(handle, "ai-key", cx);
        // Past the button to save, which has nothing to save yet.
        press(handle, "tab", cx);
        press(handle, "enter", cx);
        assert_eq!(
            cx.opened_url().as_deref(),
            Some("https://platform.openai.com/api-keys")
        );
    }

    /// The element that has focus, if it is one of `ids`.
    fn focused_in(
        ids: &[&'static str],
        handle: AnyWindowHandle,
        cx: &mut TestAppContext,
    ) -> Option<&'static str> {
        ids.iter().copied().find(|&id| is_focused(handle, id, cx))
    }

    #[gpui_kit::test]
    fn everything_is_reached_by_keyboard_in_the_smallest_window(cx: &mut TestAppContext) {
        const CONTROLS: [&str; 6] = [
            "ai-provider",
            "ai-key-replace",
            "ai-key-remove",
            "ai-model",
            "ai-model-retry",
            "ai-instructions",
        ];
        let ai = cx.update(init_for_test);
        ai.set_models(Provider::Claude, Err(ErrorKind::NoConnection));
        let handle = open_ai(cx);
        cx.simulate_window_resize(handle, size(px(480.), px(360.)));

        let mut reached = Vec::new();
        for key in ["tab", "shift-tab"] {
            for _ in 0..12 {
                press(handle, key, cx);
                let Some(id) = focused_in(&CONTROLS, handle, cx) else {
                    continue;
                };
                reached.push(id);
                let view = find(handle, "subject", cx).unwrap().bounds();
                let control = find(handle, id, cx).unwrap().bounds();
                assert!(
                    view.contains(&control.origin) && view.contains(&control.bottom_right()),
                    "{id} is at {control:?}, out of {view:?}"
                );
            }
        }
        // In the order they are shown, and Tab leaves the text area too.
        assert_eq!(reached[..CONTROLS.len()], CONTROLS);
        assert!(reached.len() >= 2 * CONTROLS.len(), "{reached:?}");
    }

    #[gpui_kit::test]
    fn a_select_works_by_keyboard(cx: &mut TestAppContext) {
        let ai = cx.update(init_for_test);
        ai.set_models(
            Provider::Claude,
            Ok(["a", "b", "c"].map(model).into_iter().collect()),
        );
        let handle = open_ai(cx);
        let is_open = |cx: &mut TestAppContext| find(handle, "ai-model-option-", cx).is_some();
        press(handle, "tab", cx);
        while !is_focused(handle, "ai-model", cx) {
            press(handle, "tab", cx);
        }

        // Opening only opens; the chosen option is where the arrows start.
        press(handle, "down", cx);
        assert!(is_open(cx));
        press(handle, "down", cx);
        press(handle, "down", cx);
        press(handle, "up", cx);
        press(handle, "enter", cx);
        assert!(!is_open(cx));
        assert_eq!(ai_settings(cx).model(Provider::Claude), "a");
        assert!(is_focused(handle, "ai-model", cx));

        press(handle, "space", cx);
        press(handle, "end", cx);
        press(handle, "space", cx);
        assert_eq!(ai_settings(cx).model(Provider::Claude), "c");

        // Escape keeps what was chosen, and so does moving on.
        for leave in ["escape", "tab"] {
            press(handle, "enter", cx);
            press(handle, "home", cx);
            press(handle, leave, cx);
            assert!(!is_open(cx), "{leave}");
            assert_eq!(ai_settings(cx).model(Provider::Claude), "c");
        }
        assert!(!is_focused(handle, "ai-model", cx));
    }

    #[gpui_kit::test]
    fn a_click_elsewhere_closes_a_select(cx: &mut TestAppContext) {
        cx.update(init_for_test);
        let handle = open_ai(cx);
        click(handle, "ai-model", cx);
        assert!(find(handle, "ai-model-option-", cx).is_some());
        // Also one on the select itself, which does not open it again.
        click(handle, "ai-model", cx);
        assert!(find(handle, "ai-model-option-", cx).is_none());
    }
}

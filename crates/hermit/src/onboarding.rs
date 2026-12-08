//! Setup: the window that opens when Hermit first starts. It walks through
//! three steps: a welcome, choosing the hotkey and whether Hermit starts at
//! login, and trying the hotkey.
//!
//! Nothing is committed until the user finishes the last step: only then
//! does Hermit start at login (if they chose it) and count setup as done.
//! Closing the window earlier changes nothing, so setup opens again the
//! next time Hermit starts. The hotkey is the exception: it changes as soon
//! as it is recorded, because the last step asks the user to try it.

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::base::{TestSupportExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use hermit_desktop::autostart;
use hermit_hotkey::{self as hotkey, HotkeyField, Owner, Status};
use hermit_ui::components::{Button, ButtonVariant, Keycaps, Switch, TitleBar};
use hermit_ui::theme::ActiveTheme;

use crate::preferences;
use crate::settings::{HOTKEY, HOTKEY_DESCRIPTION, START_AT_LOGIN, START_AT_LOGIN_DESCRIPTION};

actions!(
    onboarding,
    [
        /// Closes the setup window without finishing it.
        Close,
    ]
);

const CONTEXT: &str = "Onboarding";

const TITLE: &str = "Welcome to Hermit";

/// Hermit's icon, shown on the welcome step. An SVG, so it stays sharp at
/// any display scale.
const ICON_SVG: &[u8] = include_bytes!("../../../assets/icon.svg");

/// How long a step takes to fade in.
const STEP_FADE: Duration = Duration::from_millis(240);

/// What Hermit does, as the welcome step lists it: a symbol, a name and one line.
const FEATURES: [(&str, IconName, &str, &str); 3] = [
    (
        "feature-apps",
        IconName::Search,
        "Find apps",
        "Type a few letters to open any app.",
    ),
    (
        "feature-answers",
        IconName::Calculator,
        "Quick answers",
        "Sums, units, currencies and time zones.",
    ),
    (
        "feature-hotkey",
        IconName::Keyboard,
        "Always at hand",
        "One hotkey, from anywhere.",
    ),
];

/// The setup window, if one has been opened. The view is gone once the
/// window has closed; [`open_window_and_view`] handles that.
struct OnboardingWindow {
    opened: Option<(AnyWindowHandle, WeakEntity<OnboardingView>)>,
}

impl Global for OnboardingWindow {}

pub fn init(cx: &mut App) {
    cx.set_global(OnboardingWindow { opened: None });
    cx.bind_keys([KeyBinding::new("escape", Close, Some(CONTEXT))]);
}

/// Opens setup when the user has not finished it yet.
pub fn show_if_needed(cx: &mut App) {
    if !preferences::get(cx).is_onboarded() {
        show(cx);
    }
}

/// Opens the setup window, or brings it to the front when it is open.
pub fn show(cx: &mut App) {
    if let Some((handle, _)) = open_window_and_view(cx) {
        handle
            .update(cx, |_, window, _| window.activate_window())
            .ok();
        return;
    }
    // Hermit runs in the background (on macOS, without a Dock icon), so its
    // new window would otherwise open behind the app in front.
    cx.activate(true);
    match open_window(window_options(cx), cx, |window, cx| {
        cx.new(|cx| OnboardingView::new(window, cx))
    }) {
        Ok((handle, view)) => {
            tracing::info!("setup opened");
            cx.global_mut::<OnboardingWindow>().opened = Some((handle, view.downgrade()));
        }
        Err(error) => tracing::error!("could not open the setup window: {error:#}"),
    }
}

pub fn is_open(cx: &App) -> bool {
    open_window_and_view(cx).is_some()
}

/// Finishes setup when the hotkey is pressed on its last step, which asks
/// the user to try it: the launcher opening is the end of the tour.
///
/// Returns whether the launcher should open: not when finishing failed, so
/// it does not cover setup, which now says why.
pub fn hotkey_pressed(cx: &mut App) -> bool {
    let Some((handle, view)) = open_window_and_view(cx) else {
        return true;
    };
    if view.read(cx).step != Step::Try {
        return true;
    }
    handle
        .update(cx, |_, window, cx| {
            view.update(cx, |view, cx| view.finish(window, cx))
        })
        .unwrap_or(true)
}

/// The setup window and its view, while it is open.
fn open_window_and_view(cx: &App) -> Option<(AnyWindowHandle, Entity<OnboardingView>)> {
    let (handle, view) = cx.global::<OnboardingWindow>().opened.as_ref()?;
    // The view is released when its window closes.
    Some((*handle, view.upgrade()?))
}

fn window_options(cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(620.), px(480.)), cx)),
        titlebar: Some(TitlebarOptions {
            title: Some(TITLE.into()),
            ..TitlebarOptions::default()
        }),
        is_resizable: false,
        is_minimizable: false,
        // Desktops that draw no title bar (GNOME) get the one the view draws.
        window_decorations: Some(WindowDecorations::Server),
        // The settings window's glass: see `Theme::surface`.
        window_background: WindowBackgroundAppearance::Blurred,
        app_id: Some(hermit_base::APP_ID.to_owned()),
        ..WindowOptions::default()
    }
}

/// Where the user is in setup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Welcome,
    /// Choosing the hotkey and whether Hermit starts at login.
    Choose,
    /// Trying the hotkey, and finishing.
    Try,
}

impl Step {
    const ALL: [Self; 3] = [Self::Welcome, Self::Choose, Self::Try];

    fn id(self) -> &'static str {
        match self {
            Self::Welcome => "welcome",
            Self::Choose => "choose",
            Self::Try => "try",
        }
    }

    /// One-based, for "Step 2 of 3".
    fn number(self) -> usize {
        Self::ALL.iter().position(|&step| step == self).unwrap_or(0) + 1
    }
}

struct OnboardingView {
    focus_handle: FocusHandle,
    icon: Arc<Image>,
    /// The step's primary button, focused on each step so Enter takes it.
    primary: FocusHandle,
    step: Step,
    hotkey: Entity<HotkeyField>,
    /// Whether Hermit should start at login, applied when setup finishes.
    /// See [`initial_start_at_login`] for where it begins.
    start_at_login: bool,
    /// Why finishing failed, shown on the last step.
    error: Option<SharedString>,
    _hotkey_changed: Subscription,
}

impl OnboardingView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        let primary = cx.focus_handle();
        window.focus(&primary, cx);
        let view = cx.entity().downgrade();
        let hotkey_changed = hotkey::observe(cx, move |cx| {
            view.update(cx, |_, cx| cx.notify()).ok();
        });
        Self {
            focus_handle,
            icon: Arc::new(Image::from_bytes(ImageFormat::Svg, ICON_SVG.to_vec())),
            primary,
            step: Step::Welcome,
            hotkey: cx.new(|cx| HotkeyField::new(window, cx)),
            start_at_login: initial_start_at_login(cx),
            error: None,
            _hotkey_changed: hotkey_changed,
        }
    }

    fn go_to(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        self.step = step;
        self.error = None;
        window.focus(&self.primary, cx);
        cx.notify();
    }

    /// Applies the user's choices, counts setup as done and closes it. On
    /// failure, says why and stays open, so the user can change the choice.
    /// Returns whether setup finished.
    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Err(error) = autostart::set_enabled(self.start_at_login, cx) {
            tracing::error!("could not change whether Hermit starts at login: {error:#}");
            self.error = Some(format!("Couldn't set up starting at login: {error:#}").into());
            cx.notify();
            return false;
        }
        preferences::update(cx, |preferences| preferences.set_onboarded(true));
        tracing::info!("setup finished");
        window.remove_window();
        true
    }

    fn close(&mut self, _: &Close, window: &mut Window, _: &mut Context<Self>) {
        tracing::info!("setup closed before it finished");
        window.remove_window();
    }

    /// Hermit's icon in its glow, its name, and what it does.
    fn render_welcome(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        v_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_6()
            .child(glowing(
                img(self.icon.clone()).size(rems(4.5)).into_any_element(),
                rems(4.5),
                cx,
            ))
            .child(
                v_flex().items_center().gap_2().child(title(TITLE)).child(
                    div()
                        .max_w(rems(24.))
                        .text_center()
                        .text_color(muted)
                        .child("A keyboard launcher that stays out of your way."),
                ),
            )
            .child(
                h_flex()
                    .w_full()
                    .items_stretch()
                    .gap_3()
                    .children(FEATURES.map(|(id, icon, name, line)| {
                        feature(id, icon, name, line, cx).into_any_element()
                    })),
            )
            .into_any_element()
    }

    /// The two choices, as rows of one card.
    fn render_choose(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (card, border, radius, muted) = (
            theme.card,
            theme.border,
            theme.card_radius,
            theme.muted_foreground,
        );
        let view = cx.entity().downgrade();
        v_flex()
            .flex_1()
            .gap_6()
            .child(
                v_flex().gap_2().child(title("Make it yours")).child(
                    div()
                        .text_color(muted)
                        .child("Pick your hotkey, and how Hermit starts."),
                ),
            )
            .child(
                v_flex()
                    .rounded(radius)
                    .bg(card)
                    .border_1()
                    .border_color(border)
                    .child(choice(
                        IconName::Keyboard,
                        HOTKEY,
                        HOTKEY_DESCRIPTION,
                        self.hotkey.clone().into_any_element(),
                        cx,
                    ))
                    .child(div().h_px().mx_4().bg(border))
                    .child(choice(
                        IconName::Power,
                        START_AT_LOGIN,
                        START_AT_LOGIN_DESCRIPTION,
                        Switch::new("start-at-login-switch", START_AT_LOGIN)
                            .checked(self.start_at_login)
                            .on_change(move |enabled, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.start_at_login = enabled;
                                    cx.notify();
                                })
                                .ok();
                            })
                            .into_any_element(),
                        cx,
                    )),
            )
            .into_any_element()
    }

    /// A success badge, and the hotkey to try.
    fn render_try(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (accent, on_accent, muted, danger) = (
            theme.accent,
            theme.foreground,
            theme.muted_foreground,
            theme.danger_foreground,
        );
        let instruction = match hotkey::status(cx) {
            Status::Active(keys) => h_flex()
                .flex_wrap()
                .justify_center()
                .gap_2()
                .text_lg()
                .child("Press")
                .child(Keycaps::new(keys.clone()))
                .child("to open Hermit.")
                .into_any_element(),
            status => div()
                .id("no-hotkey")
                .max_w(rems(26.))
                .child(without_hotkey(status, hotkey::owner(cx)))
                .test_support()
                .into_any_element(),
        };
        let badge = div()
            .flex()
            .items_center()
            .justify_center()
            .size(rems(3.5))
            .rounded_full()
            .bg(accent)
            .text_color(on_accent)
            .text_2xl()
            .child(IconName::Check)
            .into_any_element();
        v_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_5()
            .text_center()
            .child(glowing(badge, rems(3.5), cx))
            .child(title("You're all set"))
            .child(instruction)
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child("Change these anytime: type “settings” in Hermit."),
            )
            .when_some(self.error.clone(), |content, error| {
                content.child(
                    div()
                        .id("setup-error")
                        .max_w(rems(28.))
                        .text_sm()
                        .text_color(danger)
                        .child(error)
                        .test_support(),
                )
            })
            .into_any_element()
    }

    /// How far along setup is, then Back, except on the first step, and the
    /// primary button that moves on.
    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let primary = match self.step {
            Step::Welcome => Button::new("get-started", "Get started")
                .on_click(cx.listener(|this, _, window, cx| this.go_to(Step::Choose, window, cx))),
            Step::Choose => Button::new("continue", "Continue")
                .on_click(cx.listener(|this, _, window, cx| this.go_to(Step::Try, window, cx))),
            Step::Try => {
                Button::new("finish", "Finish").on_click(cx.listener(|this, _, window, cx| {
                    this.finish(window, cx);
                }))
            }
        };
        let back = match self.step {
            Step::Welcome => None,
            Step::Choose => Some(Step::Welcome),
            Step::Try => Some(Step::Choose),
        };
        h_flex()
            .justify_between()
            .child(progress(self.step, cx))
            .child(
                h_flex()
                    .gap_2()
                    .when_some(back, |buttons, back| {
                        buttons.child(Button::new("back", "Back").on_click(
                            cx.listener(move |this, _, window, cx| this.go_to(back, window, cx)),
                        ))
                    })
                    .child(
                        primary
                            .variant(ButtonVariant::Primary)
                            .track_focus(&self.primary),
                    ),
            )
    }
}

/// Whether setup's start-at-login switch begins on. On for a first run: a
/// launcher is only useful while it runs. Otherwise what the system says, so
/// clicking through setup again does not undo an earlier choice.
fn initial_start_at_login(cx: &App) -> bool {
    if preferences::is_first_run(cx) {
        return true;
    }
    autostart::is_enabled(cx).unwrap_or(true)
}

/// What the last step says when there are no keys to try, by who owns them.
fn without_hotkey(status: &Status, owner: Owner) -> SharedString {
    const TRAY: &str = "or open Hermit from its icon in the tray.";
    match (status, owner) {
        (Status::Pending, _) => "Waiting for your desktop to set up the hotkey…".into(),
        (Status::Failed(message), Owner::Desktop { .. }) => {
            format!("{message} Open Hermit from its icon in the tray instead.").into()
        }
        (_, Owner::Desktop { configurable: true }) => format!(
            "Your desktop hasn't given Hermit a hotkey yet. Go back and choose one with \
             Change…, {TRAY}"
        )
        .into(),
        (
            _,
            Owner::Desktop {
                configurable: false,
            },
        ) => format!(
            "Your desktop hasn't given Hermit a hotkey yet. Set one in its keyboard shortcut \
             settings, {TRAY}"
        )
        .into(),
        (_, Owner::Hermit) => {
            format!("Hermit has no hotkey yet. Go back to choose one, {TRAY}").into()
        }
    }
}

/// A step's title.
fn title(text: &'static str) -> impl IntoElement {
    div()
        .text_2xl()
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

/// `element`, a `size` square, with the accent's light glowing behind it.
fn glowing(element: AnyElement, size: Rems, cx: &App) -> impl IntoElement {
    let glow = cx.theme().accent_glow();
    div()
        .relative()
        .size(size)
        .child(div().absolute().inset_2().rounded_full().shadow(glow))
        .child(element)
}

/// One thing Hermit does: its symbol on a faint accent tile, its name and a line.
fn feature(
    id: &'static str,
    icon: IconName,
    name: &'static str,
    line: &'static str,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    v_flex()
        .id(id)
        .flex_1()
        .min_w_0()
        .gap_2()
        .p_3()
        .rounded(theme.card_radius)
        .bg(theme.card)
        .border_1()
        .border_color(theme.border)
        .child(symbol(icon, cx))
        .child(
            v_flex()
                .gap_0p5()
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(name))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(line),
                ),
        )
}

/// A symbol in the accent, on a faint accent tile.
fn symbol(icon: IconName, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .size(rems(2.))
        .rounded(theme.control_radius)
        .bg(theme.accent_subtle)
        .text_color(theme.accent)
        .child(icon)
}

/// A choice in setup's card: its symbol, label and description, and its
/// control at the trailing edge.
fn choice(
    icon: IconName,
    label: &'static str,
    description: &'static str,
    control: AnyElement,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    h_flex()
        .gap_3()
        .p_4()
        .child(symbol(icon, cx))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .text_sm()
                .child(div().text_color(theme.foreground).child(label))
                .child(div().text_color(theme.muted_foreground).child(description)),
        )
        .child(control)
}

/// One dot per step: the current one drawn long, the ones done in the
/// accent, the ones to come faint.
fn progress(current: Step, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let (done, to_come) = (theme.accent, theme.button);
    h_flex()
        .id("progress")
        .role(Role::ProgressIndicator)
        .aria_label(SharedString::from(format!(
            "Step {} of {}",
            current.number(),
            Step::ALL.len()
        )))
        .gap_1p5()
        .children(Step::ALL.map(|step| {
            let reached = step.number() <= current.number();
            div()
                .h(rems(0.375))
                .w(if step == current {
                    rems(1.25)
                } else {
                    rems(0.375)
                })
                .rounded_full()
                .bg(if reached { done } else { to_come })
        }))
        .test_support()
}

impl Render for OnboardingView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let draws_title_bar = matches!(window.window_decorations(), Decorations::Client { .. });
        let content = match self.step {
            Step::Welcome => self.render_welcome(cx),
            Step::Choose => self.render_choose(cx),
            Step::Try => self.render_try(cx),
        };
        // Each step fades in and settles, unless the user asked for less motion.
        let step = div().flex_1().flex().flex_col().child(content);
        let step = if cx.reduce_motion() {
            step.into_any_element()
        } else {
            step.relative()
                .with_animation(
                    ("step-fade", self.step.number()),
                    Animation::new(STEP_FADE).with_easing(ease_out_quint()),
                    |step, delta| step.opacity(delta).top(rems((1. - delta) * 0.5)),
                )
                .into_any_element()
        };
        let theme = cx.theme();
        let (surface, edge, foreground) = (theme.surface, theme.glass_edge(), theme.foreground);
        v_flex()
            .key_context(CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::close))
            .size_full()
            .bg(surface)
            .shadow(edge)
            .text_color(foreground)
            .when(draws_title_bar, |view| view.child(TitleBar::new(TITLE)))
            .child(
                v_flex()
                    .id("step")
                    .role(Role::Group)
                    .aria_label(self.step.id())
                    .flex_1()
                    .min_h_0()
                    .gap_6()
                    .px_8()
                    .pt_8()
                    .pb_6()
                    .child(step)
                    .child(self.render_footer(cx))
                    .test_support(),
            )
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AnyWindowHandle, AppContext as _, TestAppContext};

    use super::{Step, open_window_and_view};
    use crate::preferences::{self, Preferences};
    use hermit_desktop::autostart;
    use hermit_hotkey as hotkey;

    /// Opens setup, with preferences kept in memory and start at login off.
    fn open(cx: &mut TestAppContext) -> AnyWindowHandle {
        open_with(false, cx)
    }

    fn open_with(autostart_fails: bool, cx: &mut TestAppContext) -> AnyWindowHandle {
        cx.update(|cx| {
            gpui_kit::init(cx);
            hermit_ui::theme::init(cx);
            preferences::init(Preferences::default(), None, cx);
            autostart::init_for_test(false, autostart_fails, cx);
            hotkey::init_for_test(preferences::get(cx).hotkey(), Vec::new(), cx);
            super::init(cx);
            super::show_if_needed(cx);
            open_window_and_view(cx).map(|(handle, _)| handle)
        })
        .expect("setup opened")
    }

    fn step(cx: &mut TestAppContext) -> Step {
        cx.update(|cx| open_window_and_view(cx).unwrap().1.read(cx).step)
    }

    fn click(handle: AnyWindowHandle, id: &'static str, cx: &mut TestAppContext) {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
        })
        .unwrap();
    }

    fn press(handle: AnyWindowHandle, key: &str, cx: &mut TestAppContext) {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.press(key, cx);
        })
        .unwrap();
    }

    fn is_onboarded(cx: &mut TestAppContext) -> bool {
        cx.update(|cx| preferences::get(cx).is_onboarded())
    }

    fn starts_at_login(cx: &mut TestAppContext) -> bool {
        cx.update(|cx| autostart::is_enabled(cx).unwrap())
    }

    #[gpui_kit::test]
    fn walks_through_the_steps_and_starts_at_login_when_finished(cx: &mut TestAppContext) {
        let handle = open(cx);
        assert_eq!(step(cx), Step::Welcome);

        click(handle, "get-started", cx);
        assert_eq!(step(cx), Step::Choose);

        click(handle, "continue", cx);
        assert_eq!(step(cx), Step::Try);
        // Nothing is committed before the end.
        assert!(!starts_at_login(cx));
        assert!(!is_onboarded(cx));

        click(handle, "finish", cx);
        cx.run_until_parked();
        assert!(cx.update(|cx| !super::is_open(cx)));
        assert!(starts_at_login(cx));
        assert!(is_onboarded(cx));
    }

    #[gpui_kit::test]
    fn shows_progress(cx: &mut TestAppContext) {
        let handle = open(cx);
        click(handle, "get-started", cx);
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("progress").label(), Some("Step 2 of 3"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn enter_takes_the_primary_button(cx: &mut TestAppContext) {
        let handle = open(cx);
        press(handle, "enter", cx);
        assert_eq!(step(cx), Step::Choose);
        press(handle, "enter", cx);
        assert_eq!(step(cx), Step::Try);
    }

    #[gpui_kit::test]
    fn turning_it_off_keeps_hermit_from_starting_at_login(cx: &mut TestAppContext) {
        let handle = open(cx);
        cx.update(|cx| autostart::set_enabled(true, cx).unwrap());
        click(handle, "get-started", cx);
        click(handle, "start-at-login-switch", cx);
        click(handle, "continue", cx);
        // Still on until setup finishes.
        assert!(starts_at_login(cx));
        click(handle, "finish", cx);
        assert!(!starts_at_login(cx));
        assert!(is_onboarded(cx));
    }

    #[gpui_kit::test]
    fn a_failure_to_start_at_login_keeps_setup_open(cx: &mut TestAppContext) {
        let handle = open_with(true, cx);
        click(handle, "get-started", cx);
        click(handle, "continue", cx);
        click(handle, "finish", cx);
        cx.run_until_parked();
        assert_eq!(step(cx), Step::Try);
        assert!(!is_onboarded(cx));
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("setup-error").visible());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn back_returns_to_the_previous_step(cx: &mut TestAppContext) {
        let handle = open(cx);
        click(handle, "get-started", cx);
        click(handle, "back", cx);
        assert_eq!(step(cx), Step::Welcome);
    }

    #[gpui_kit::test]
    fn closing_early_changes_nothing_and_setup_opens_again(cx: &mut TestAppContext) {
        let handle = open(cx);
        click(handle, "get-started", cx);
        click(handle, "continue", cx);
        press(handle, "escape", cx);
        cx.run_until_parked();
        assert!(cx.update(|cx| !super::is_open(cx)));
        assert!(!is_onboarded(cx));
        assert!(!starts_at_login(cx));

        // The next start.
        cx.update(super::show_if_needed);
        assert!(cx.update(|cx| super::is_open(cx)));
        assert_eq!(step(cx), Step::Welcome);
    }

    #[gpui_kit::test]
    fn the_hotkey_ends_setup_on_its_last_step_only(cx: &mut TestAppContext) {
        let handle = open(cx);
        assert!(cx.update(super::hotkey_pressed));
        assert!(cx.update(|cx| super::is_open(cx)));

        click(handle, "get-started", cx);
        click(handle, "continue", cx);
        assert!(cx.update(super::hotkey_pressed));
        cx.run_until_parked();
        assert!(cx.update(|cx| !super::is_open(cx)));
        assert!(is_onboarded(cx));
        assert!(starts_at_login(cx));
    }

    #[gpui_kit::test]
    fn the_hotkey_keeps_the_launcher_closed_when_finishing_fails(cx: &mut TestAppContext) {
        let handle = open_with(true, cx);
        click(handle, "get-started", cx);
        click(handle, "continue", cx);
        assert!(!cx.update(super::hotkey_pressed));
        assert!(cx.update(|cx| super::is_open(cx)));
        assert!(!is_onboarded(cx));
    }

    #[gpui_kit::test]
    fn a_returning_user_starts_from_the_systems_setting(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            hermit_ui::theme::init(cx);
            preferences::init_returning_for_test(Preferences::default(), cx);
            autostart::init_for_test(false, false, cx);
            hotkey::init_for_test(preferences::get(cx).hotkey(), Vec::new(), cx);
            super::init(cx);
            super::show_if_needed(cx);
        });
        let start_at_login =
            cx.update(|cx| open_window_and_view(cx).unwrap().1.read(cx).start_at_login);
        assert!(!start_at_login);
    }

    #[test]
    fn without_a_hotkey_the_advice_fits_who_owns_it() {
        use super::without_hotkey;
        use hermit_hotkey::{Owner, Status};

        let waiting = without_hotkey(&Status::Pending, Owner::Desktop { configurable: true });
        assert!(waiting.starts_with("Waiting"));
        let desktop = without_hotkey(
            &Status::Unassigned,
            Owner::Desktop {
                configurable: false,
            },
        );
        assert!(desktop.contains("keyboard shortcut settings"));
        assert!(!desktop.contains("Hermit Settings"));
        let hermit = without_hotkey(&Status::Failed("Taken.".into()), Owner::Hermit);
        assert!(hermit.contains("Go back to choose one"));
    }

    #[gpui_kit::test]
    fn setup_does_not_open_once_done(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            hermit_ui::theme::init(cx);
            let mut preferences = Preferences::default();
            preferences.set_onboarded(true);
            preferences::init(preferences, None, cx);
            super::init(cx);
            super::show_if_needed(cx);
            assert!(!super::is_open(cx));
        });
    }
}

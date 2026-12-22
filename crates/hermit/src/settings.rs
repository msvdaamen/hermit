//! The settings window, opened by the launcher's "Hermit Settings" command.
//! An ordinary window, unlike the launcher: it stays open until it is closed.

mod ai;

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::{ElementExt as _, Scrollbar, Tab, Tabs, TestSupportExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use hermit_desktop::autostart;
use hermit_hotkey::HotkeyField;
use hermit_ui::components::{Switch, TitleBar, styled_scrollbar};
use hermit_ui::theme::ActiveTheme;

use crate::preferences;
use ai::AiSettings;

actions!(
    settings,
    [
        /// Closes the settings window.
        Close,
    ]
);

const CONTEXT: &str = "Settings";

/// Closes the window, as in other apps.
#[cfg(target_os = "macos")]
const CLOSE_KEY: &str = "cmd-w";
#[cfg(not(target_os = "macos"))]
const CLOSE_KEY: &str = "ctrl-w";

/// The window's title, shown by the desktop and by the title bar Hermit draws
/// where the desktop draws none.
const TITLE: &str = "Hermit Settings";

/// The start-at-login setting's label and description, in each platform's
/// words: Windows signs in, the others log in.
#[cfg(target_os = "windows")]
pub const START_AT_LOGIN: &str = "Start at sign-in";
#[cfg(not(target_os = "windows"))]
pub const START_AT_LOGIN: &str = "Start at login";
#[cfg(target_os = "windows")]
pub const START_AT_LOGIN_DESCRIPTION: &str =
    "Hermit starts in the background when you sign in, ready for the hotkey.";
#[cfg(not(target_os = "windows"))]
pub const START_AT_LOGIN_DESCRIPTION: &str =
    "Hermit starts in the background when you log in, ready for the hotkey.";

/// The hotkey setting's label and description.
pub const HOTKEY: &str = "Hotkey";
pub const HOTKEY_DESCRIPTION: &str = "Opens Hermit from anywhere.";

/// The settings window, if one has been opened. The handle is stale once the
/// window has been closed; [`show`] handles that.
struct SettingsWindow {
    handle: Option<AnyWindowHandle>,
}

impl Global for SettingsWindow {}

pub fn init(cx: &mut App) {
    cx.set_global(SettingsWindow { handle: None });
    cx.bind_keys([KeyBinding::new(CLOSE_KEY, Close, Some(CONTEXT))]);
}

/// Opens the settings window, or brings it to the front when it is open.
pub fn show(cx: &mut App) {
    // `update` fails when the window has closed; the handle is stale then.
    let is_open = cx.global::<SettingsWindow>().handle.is_some_and(|handle| {
        handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    });
    if is_open {
        return;
    }

    // Hermit runs in the background (on macOS, without a Dock icon), so its
    // new window would otherwise open behind the app in front.
    cx.activate(true);
    match open_window(window_options(cx), cx, |window, cx| {
        cx.new(|cx| SettingsView::new(window, cx))
    }) {
        Ok((handle, _)) => {
            tracing::debug!("settings opened");
            cx.global_mut::<SettingsWindow>().handle = Some(handle);
        }
        Err(error) => tracing::error!("could not open the settings window: {error:#}"),
    }
}

fn window_options(cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(640.), px(480.)), cx)),
        titlebar: Some(TitlebarOptions {
            title: Some(TITLE.into()),
            ..TitlebarOptions::default()
        }),
        window_min_size: Some(size(px(480.), px(360.))),
        // Desktops that draw no title bar (GNOME) get the one `SettingsView` draws.
        window_decorations: Some(WindowDecorations::Server),
        // The launcher's glass, nearly opaque: see `Theme::surface`.
        window_background: WindowBackgroundAppearance::Blurred,
        app_id: Some(hermit_base::APP_ID.to_owned()),
        ..WindowOptions::default()
    }
}

/// A group of settings, listed in the sidebar and shown one at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Subject {
    General,
    Ai,
    Telemetry,
}

impl Subject {
    /// In sidebar order.
    const ALL: [Self; 3] = [Self::General, Self::Ai, Self::Telemetry];

    fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Ai => "AI",
            Self::Telemetry => "Telemetry",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Ai => "ai",
            Self::Telemetry => "telemetry",
        }
    }
}

/// Whether Hermit starts at login, as the system last said, and why the
/// last attempt to read or change it failed.
struct StartAtLogin {
    enabled: bool,
    error: Option<SharedString>,
}

impl StartAtLogin {
    fn read(cx: &App) -> Self {
        match autostart::is_enabled(cx) {
            Ok(enabled) => Self {
                enabled,
                error: None,
            },
            Err(error) => {
                tracing::warn!("could not read whether Hermit starts at login: {error:#}");
                Self {
                    enabled: false,
                    error: Some("Couldn't read this setting.".into()),
                }
            }
        }
    }
}

struct SettingsView {
    focus_handle: FocusHandle,
    subject: Subject,
    hotkey: Entity<HotkeyField>,
    start_at_login: StartAtLogin,
    ai: Entity<AiSettings>,
    /// How far the subject is scrolled.
    scroll: ScrollHandle,
    _subscriptions: [Subscription; 2],
}

impl SettingsView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Focused, so its key bindings work before anything is clicked.
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let view = cx.entity().downgrade();
        let preferences = preferences::observe(cx, move |cx| {
            view.update(cx, |_, cx| cx.notify()).ok();
        });
        // The system's own settings can change it while this window is in
        // the background, so read it again when the window comes forward.
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.start_at_login = StartAtLogin::read(cx);
                cx.notify();
            }
        });
        let scroll = ScrollHandle::new();
        Self {
            focus_handle,
            subject: Subject::General,
            hotkey: cx.new(|cx| HotkeyField::new(window, cx)),
            start_at_login: StartAtLogin::read(cx),
            ai: cx.new(|cx| AiSettings::new(scroll.clone(), window, cx)),
            scroll,
            _subscriptions: [preferences, activation],
        }
    }

    fn set_start_at_login(&mut self, enabled: bool, cx: &mut Context<Self>) {
        match autostart::set_enabled(enabled, cx) {
            Ok(()) => self.start_at_login = StartAtLogin::read(cx),
            Err(error) => {
                tracing::error!("could not change whether Hermit starts at login: {error:#}");
                self.start_at_login.error = Some(format!("Couldn't change this: {error:#}").into());
            }
        }
        cx.notify();
    }

    fn close(&mut self, _: &Close, window: &mut Window, _: &mut Context<Self>) {
        window.remove_window();
    }

    fn select(&mut self, subject: Subject, cx: &mut Context<Self>) {
        if self.subject != subject {
            self.subject = subject;
            self.scroll.set_offset(Point::default());
            if subject == Subject::Ai {
                self.ai.update(cx, |ai, cx| ai.show(cx));
            }
            cx.notify();
        }
    }

    /// The subjects, one selected. Up and Down move between them, and Enter or
    /// Space selects one.
    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (foreground, muted_foreground, item_selected, item_hover, radius) = (
            theme.foreground,
            theme.muted_foreground,
            theme.item_selected,
            theme.item_hover,
            theme.item_radius,
        );
        let focus_ring = theme.focus_ring_inside();
        let border = theme.border;

        Tabs::new("subjects")
            .axis(Axis::Vertical)
            .aria_label("Settings")
            .flex()
            .flex_col()
            .gap_0p5()
            .flex_shrink_0()
            .w(rems(11.))
            .h_full()
            .p_2()
            .border_r_1()
            .border_color(border)
            .children(Subject::ALL.iter().enumerate().map(|(index, &subject)| {
                let selected = subject == self.subject;
                Tab::new(subject.id())
                    .selected(selected)
                    .accessibility_label(subject.title())
                    .set_position(index + 1, Subject::ALL.len())
                    .justify_start()
                    .h(rems(2.))
                    .px_2()
                    .rounded(radius)
                    .text_sm()
                    .text_color(muted_foreground)
                    .hover(move |style| style.bg(item_hover))
                    .styles(|styles| {
                        styles.selected(|style| style.bg(item_selected).text_color(foreground))
                    })
                    .focus_visible({
                        let focus_ring = focus_ring.clone();
                        move |style| style.shadow(focus_ring)
                    })
                    .child(subject.title())
                    .on_click(cx.listener(move |this, _, _, cx| this.select(subject, cx)))
            }))
    }

    fn render_subject(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match self.subject {
            Subject::General => self.render_general(cx).into_any_element(),
            Subject::Ai => self.ai.clone().into_any_element(),
            Subject::Telemetry => self.render_telemetry(cx).into_any_element(),
        };
        let foreground = cx.theme().foreground;
        let panel = v_flex()
            .id("subject")
            .role(Role::TabPanel)
            .aria_label(self.subject.title())
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .gap_4()
            .px_6()
            .py_5()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(foreground)
                    .child(self.subject.title()),
            )
            .child(content)
            .test_support();
        let scrollbar = Scrollbar::vertical(&self.scroll).viewport_from_layout();
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(panel)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(styled_scrollbar(scrollbar, cx)),
            )
    }

    fn render_general(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let start_at_login = &self.start_at_login;
        let view = cx.entity().downgrade();
        v_flex()
            .gap_6()
            .child(setting_row(
                "hotkey",
                HOTKEY,
                HOTKEY_DESCRIPTION,
                None,
                self.hotkey.clone(),
                cx,
            ))
            .child(setting_row(
                "start-at-login",
                START_AT_LOGIN,
                START_AT_LOGIN_DESCRIPTION,
                start_at_login.error.clone(),
                Switch::new("start-at-login-switch", START_AT_LOGIN)
                    .checked(start_at_login.enabled)
                    .on_change(move |enabled, _, cx| {
                        view.update(cx, |this, cx| this.set_start_at_login(enabled, cx))
                            .ok();
                    }),
                cx,
            ))
    }

    fn render_telemetry(&self, cx: &mut Context<Self>) -> impl IntoElement {
        const LABEL: &str = "Send telemetry";
        setting_row(
            "telemetry",
            LABEL,
            "Crash reports, errors and usage statistics help improve Hermit. \
             Nothing is sent while this is off.",
            None,
            Switch::new("telemetry-switch", LABEL)
                .checked(preferences::get(cx).telemetry())
                .on_change(|telemetry, _, cx| {
                    preferences::update(cx, |preferences| {
                        preferences.set_telemetry(telemetry);
                    });
                }),
            cx,
        )
    }
}

/// A setting: its label and description, with `error` below them when the
/// last change failed, and its control at the trailing edge, or below them
/// where the window is too narrow for both. `id` names the setting, and its
/// error `<id>-error`.
fn setting_row(
    id: &'static str,
    label: &'static str,
    description: impl Into<SharedString>,
    error: Option<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    h_flex()
        .flex_wrap()
        .gap_x_4()
        .gap_y_2()
        .child(
            v_flex()
                .flex_1()
                .min_w(rems(10.))
                .gap_0p5()
                .text_sm()
                .child(div().text_color(theme.foreground).child(label))
                .child(
                    div()
                        .text_color(theme.muted_foreground)
                        .child(description.into()),
                )
                .when_some(error, |text, error| {
                    text.child(error_text(format!("{id}-error"), error, cx))
                }),
        )
        .child(control)
}

/// Says that something went wrong, below the setting it is about.
fn error_text(id: impl Into<SharedString>, error: SharedString, cx: &App) -> impl IntoElement {
    div()
        .id(id.into())
        .role(Role::Alert)
        .aria_label(error.clone())
        .text_sm()
        .text_color(cx.theme().danger_foreground)
        .child(error)
        .test_support()
}

/// Scrolls `child` into view when the user moves to something in it with the
/// keyboard, which would otherwise go on out of sight. Not on a click: what
/// is clicked is in view, and must not move away under the pointer.
#[derive(IntoElement)]
struct Revealed {
    id: &'static str,
    scroll: ScrollHandle,
    child: AnyElement,
}

impl Revealed {
    fn new(id: &'static str, scroll: &ScrollHandle, child: impl IntoElement) -> Self {
        Self {
            id,
            scroll: scroll.clone(),
            child: child.into_any_element(),
        }
    }
}

/// Where a [`Revealed`] is, and whether focus is in it.
struct RevealedState {
    focus_handle: FocusHandle,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    _focus: Subscription,
}

impl RenderOnce for Revealed {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { id, scroll, child } = self;
        let state = window.use_keyed_state(id, cx, |window, cx| {
            let focus_handle = cx.focus_handle();
            let bounds = Rc::new(Cell::new(Bounds::default()));
            let focus = cx.on_focus_in(&focus_handle, window, {
                let bounds = bounds.clone();
                move |_, window, _| {
                    if window.last_input_was_keyboard() {
                        // Clear of the edge, where a focus ring would be cut.
                        let margin = rems(0.5).to_pixels(window.rem_size());
                        reveal(bounds.get(), margin, &scroll);
                        window.refresh();
                    }
                }
            });
            RevealedState {
                focus_handle,
                bounds,
                _focus: focus,
            }
        });
        let state = state.read(cx);
        let bounds = state.bounds.clone();
        div()
            .relative()
            .track_focus(&state.focus_handle)
            .child(child)
            .on_prepaint(move |resolved, _, _| bounds.set(resolved))
    }
}

/// Scrolls as little as it takes to have all of `bounds` in view, or its top
/// when it is taller than the view.
fn reveal(bounds: Bounds<Pixels>, margin: Pixels, scroll: &ScrollHandle) {
    let view = scroll.bounds();
    let above = view.top() + margin - bounds.top();
    let below = bounds.bottom() + margin - view.bottom();
    let mut offset = scroll.offset();
    if above > Pixels::ZERO || bounds.size.height + margin * 2. > view.size.height {
        offset.y += above;
    } else if below > Pixels::ZERO {
        offset.y -= below;
    } else {
        return;
    }
    offset.y = offset.y.clamp(-scroll.max_offset().y, Pixels::ZERO);
    scroll.set_offset(offset);
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let draws_title_bar = matches!(window.window_decorations(), Decorations::Client { .. });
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
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .child(self.render_sidebar(cx))
                    .child(self.render_subject(cx)),
            )
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AnyWindowHandle, AppContext as _, TestAppContext};

    use super::SettingsWindow;
    use hermit_desktop::autostart;
    use hermit_hotkey::{self as hotkey, Shortcut, Status};

    use crate::preferences::{self, Preferences};

    fn open_count(cx: &mut TestAppContext) -> usize {
        cx.update(|cx| cx.windows().len())
    }

    /// Opens the settings window, with preferences and start at login kept in memory.
    pub(super) fn open(cx: &mut TestAppContext) -> AnyWindowHandle {
        open_with(&[], false, cx)
    }

    /// Opens the settings window, with a hotkey that refuses the shortcuts in
    /// `taken`, and start at login that fails to change when `autostart_fails`.
    fn open_with(
        taken: &[&str],
        autostart_fails: bool,
        cx: &mut TestAppContext,
    ) -> AnyWindowHandle {
        cx.update(|cx| {
            gpui_kit::init(cx);
            hermit_ui::theme::init(cx);
            preferences::init(Preferences::default(), None, cx);
            preferences::apply_ai_settings(cx);
            autostart::init_for_test(true, autostart_fails, cx);
            let taken = taken.iter().map(|text| text.parse().unwrap()).collect();
            hotkey::init_for_test(preferences::get(cx).hotkey(), taken, cx);
            preferences::save_hotkey_changes(cx);
            super::init(cx);
            super::show(cx);
            cx.global::<SettingsWindow>().handle
        })
        .expect("settings opened")
    }

    #[gpui_kit::test]
    fn showing_twice_keeps_one_window(cx: &mut TestAppContext) {
        open(cx);
        cx.update(super::show);
        assert_eq!(open_count(cx), 1);
    }

    pub(super) fn click(handle: AnyWindowHandle, id: &'static str, cx: &mut TestAppContext) {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
        })
        .unwrap();
    }

    pub(super) fn press(handle: AnyWindowHandle, key: &str, cx: &mut TestAppContext) {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.press(key, cx);
        })
        .unwrap();
    }

    fn checked(handle: AnyWindowHandle, id: &'static str, cx: &mut TestAppContext) -> Option<bool> {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.find(id).checked()
        })
        .unwrap()
    }

    fn label(handle: AnyWindowHandle, id: &'static str, cx: &mut TestAppContext) -> String {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.find(id).label().unwrap_or_default().to_owned()
        })
        .unwrap()
    }

    #[gpui_kit::test]
    fn the_sidebar_opens_on_general_and_selects_telemetry(cx: &mut TestAppContext) {
        let handle = open(cx);
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("general").selected(), Some(true));
            assert_eq!(window.find("subject").label(), Some("General"));
        })
        .unwrap();
        click(handle, "telemetry", cx);
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("telemetry").label(), Some("Telemetry"));
            assert_eq!(window.find("telemetry").selected(), Some(true));
            assert_eq!(window.find("subject").label(), Some("Telemetry"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn the_switch_turns_start_at_login_off_and_on(cx: &mut TestAppContext) {
        let handle = open(cx);
        let enabled = |cx: &mut TestAppContext| cx.update(|cx| autostart::is_enabled(cx).unwrap());
        assert_eq!(checked(handle, "start-at-login-switch", cx), Some(true));

        click(handle, "start-at-login-switch", cx);
        assert!(!enabled(cx));
        assert_eq!(checked(handle, "start-at-login-switch", cx), Some(false));

        click(handle, "start-at-login-switch", cx);
        assert!(enabled(cx));
        assert_eq!(checked(handle, "start-at-login-switch", cx), Some(true));
    }

    #[gpui_kit::test]
    fn a_failed_change_to_start_at_login_says_so(cx: &mut TestAppContext) {
        let handle = open_with(&[], true, cx);
        click(handle, "start-at-login-switch", cx);
        assert_eq!(checked(handle, "start-at-login-switch", cx), Some(true));
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("start-at-login-error").visible());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn records_a_new_hotkey(cx: &mut TestAppContext) {
        let handle = open(cx);
        click(handle, "hotkey-recorder", cx);
        assert!(label(handle, "hotkey-recorder", cx).starts_with("Recording"));
        // Paused, so pressing the current hotkey records it instead of opening Hermit.
        assert_eq!(cx.update(|cx| hotkey::registered_for_test(cx)), None);

        // Modifiers alone wait for the key.
        press(handle, "ctrl", cx);
        assert!(label(handle, "hotkey-recorder", cx).starts_with("Recording"));
        press(handle, "ctrl-alt-k", cx);

        let shortcut: Shortcut = "ctrl-alt-k".parse().unwrap();
        cx.update(|cx| {
            assert_eq!(preferences::get(cx).hotkey(), shortcut);
            assert_eq!(hotkey::registered_for_test(cx), Some(shortcut.clone()));
        });
        assert_eq!(
            label(handle, "hotkey-recorder", cx),
            format!("Hotkey: {}. Change", shortcut.keys().join(" "))
        );
    }

    #[gpui_kit::test]
    fn a_window_shortcut_is_recorded_rather_than_run(cx: &mut TestAppContext) {
        let handle = open(cx);
        click(handle, "hotkey-recorder", cx);
        press(handle, super::CLOSE_KEY, cx);
        cx.run_until_parked();
        assert_eq!(open_count(cx), 1);
        let expected: Shortcut = super::CLOSE_KEY.replace("cmd-", "super-").parse().unwrap();
        cx.update(|cx| assert_eq!(preferences::get(cx).hotkey(), expected));
    }

    #[gpui_kit::test]
    fn escape_cancels_recording_and_keeps_the_hotkey(cx: &mut TestAppContext) {
        let handle = open(cx);
        click(handle, "hotkey-recorder", cx);
        press(handle, "escape", cx);
        assert!(label(handle, "hotkey-recorder", cx).starts_with("Hotkey:"));
        cx.update(|cx| {
            assert_eq!(preferences::get(cx).hotkey(), Shortcut::default_hotkey());
            assert_eq!(
                hotkey::registered_for_test(cx),
                Some(Shortcut::default_hotkey())
            );
        });
    }

    #[gpui_kit::test]
    fn a_key_without_a_modifier_keeps_recording(cx: &mut TestAppContext) {
        let handle = open(cx);
        click(handle, "hotkey-recorder", cx);
        press(handle, "k", cx);
        assert!(label(handle, "hotkey-recorder", cx).starts_with("Recording"));
        cx.update(|cx| assert_eq!(preferences::get(cx).hotkey(), Shortcut::default_hotkey()));
    }

    #[gpui_kit::test]
    fn a_taken_hotkey_keeps_the_old_one(cx: &mut TestAppContext) {
        let handle = open_with(&["ctrl-alt-k"], false, cx);
        click(handle, "hotkey-recorder", cx);
        press(handle, "ctrl-alt-k", cx);
        cx.update(|cx| {
            assert_eq!(preferences::get(cx).hotkey(), Shortcut::default_hotkey());
            assert_eq!(
                hotkey::registered_for_test(cx),
                Some(Shortcut::default_hotkey())
            );
        });
        assert!(label(handle, "hotkey-recorder", cx).starts_with("Hotkey:"));
    }

    #[gpui_kit::test]
    fn closing_while_recording_registers_the_hotkey_again(cx: &mut TestAppContext) {
        let handle = open(cx);
        click(handle, "hotkey-recorder", cx);
        press(handle, super::CLOSE_KEY, cx);
        cx.update_window(handle, |_, window, _| window.remove_window())
            .ok();
        cx.run_until_parked();
        assert!(cx.update(|cx| hotkey::registered_for_test(cx)).is_some());
    }

    #[gpui_kit::test]
    fn a_desktop_owned_hotkey_offers_the_desktops_dialog(cx: &mut TestAppContext) {
        let handle = open(cx);
        cx.update(|cx| {
            hotkey::set_desktop_owned_for_test(
                Status::Active(vec!["Meta".into(), "Space".into()]),
                true,
                cx,
            )
        });
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("hotkey-configure").visible());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn the_switch_turns_telemetry_off_and_on(cx: &mut TestAppContext) {
        let handle = open(cx);
        click(handle, "telemetry", cx);
        let telemetry = |cx: &mut TestAppContext| cx.update(|cx| preferences::get(cx).telemetry());
        let switch_checked = |cx: &mut TestAppContext| {
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.find("telemetry-switch").checked()
            })
            .unwrap()
        };
        assert!(telemetry(cx));
        assert_eq!(switch_checked(cx), Some(true));

        cx.update_window(handle, |_, window, cx| window.click("telemetry-switch", cx))
            .unwrap();
        assert!(!telemetry(cx));
        assert_eq!(switch_checked(cx), Some(false));

        cx.update_window(handle, |_, window, cx| window.click("telemetry-switch", cx))
            .unwrap();
        assert!(telemetry(cx));
        assert_eq!(switch_checked(cx), Some(true));
    }

    #[gpui_kit::test]
    fn the_switch_follows_changes_made_elsewhere(cx: &mut TestAppContext) {
        let handle = open(cx);
        click(handle, "telemetry", cx);
        cx.update(|cx| preferences::update(cx, |p| p.set_telemetry(false)));
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("telemetry-switch").checked(), Some(false));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn the_close_shortcut_closes_the_window(cx: &mut TestAppContext) {
        let handle = open(cx);
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.press(super::CLOSE_KEY, cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(open_count(cx), 0);

        // A closed window opens anew.
        cx.update(super::show);
        assert_eq!(open_count(cx), 1);
    }
}

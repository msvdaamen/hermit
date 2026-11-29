//! The settings window, opened by the launcher's "Hermit Settings" command.
//! An ordinary window, unlike the launcher: it stays open until it is closed.

use gpui_kit::assets::IconName;
use gpui_kit::base::{Button, Tab, Tabs, TestSupportExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::Switch;
use crate::preferences;
use crate::theme::ActiveTheme;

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
        app_id: Some(crate::APP_ID.to_owned()),
        ..WindowOptions::default()
    }
}

/// A group of settings, listed in the sidebar and shown one at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Subject {
    Telemetry,
}

impl Subject {
    /// In sidebar order.
    const ALL: [Self; 1] = [Self::Telemetry];

    fn title(self) -> &'static str {
        match self {
            Self::Telemetry => "Telemetry",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Telemetry => "telemetry",
        }
    }
}

struct SettingsView {
    focus_handle: FocusHandle,
    subject: Subject,
    _preferences: Subscription,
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
        Self {
            focus_handle,
            subject: Subject::Telemetry,
            _preferences: preferences,
        }
    }

    fn close(&mut self, _: &Close, window: &mut Window, _: &mut Context<Self>) {
        window.remove_window();
    }

    fn select(&mut self, subject: Subject, cx: &mut Context<Self>) {
        if self.subject != subject {
            self.subject = subject;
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
            Subject::Telemetry => self.render_telemetry(cx).into_any_element(),
        };
        let foreground = cx.theme().foreground;
        v_flex()
            .id("subject")
            .role(Role::TabPanel)
            .aria_label(self.subject.title())
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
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
            .test_support()
    }

    fn render_telemetry(&self, cx: &mut Context<Self>) -> impl IntoElement {
        const LABEL: &str = "Send telemetry";
        let theme = cx.theme();
        h_flex()
            .gap_4()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .text_sm()
                    .child(div().text_color(theme.foreground).child(LABEL))
                    .child(div().text_color(theme.muted_foreground).child(
                        "Crash reports, errors and usage statistics help improve Hermit. \
                         Nothing is sent while this is off.",
                    )),
            )
            .child(
                Switch::new("telemetry-switch", LABEL)
                    .checked(preferences::get(cx).telemetry())
                    .on_change(|telemetry, _, cx| {
                        preferences::update(cx, |preferences| {
                            preferences.set_telemetry(telemetry);
                        });
                    }),
            )
    }

    /// The title and a close button, for desktops that leave decorations to
    /// the app. Dragging the title moves the window.
    fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let item_hover = theme.item_hover;
        h_flex()
            .flex_shrink_0()
            .h(rems(2.5))
            .pr_1p5()
            .border_b_1()
            .border_color(theme.border)
            .text_sm()
            .child(
                div()
                    .id("title-bar")
                    .flex_1()
                    .h_full()
                    .flex()
                    .items_center()
                    .px_4()
                    .font_weight(FontWeight::MEDIUM)
                    .child(TITLE)
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move()),
            )
            .child(
                Button::new("close")
                    .accessibility_label("Close")
                    .tab_stop(false)
                    .size(rems(1.75))
                    .rounded(theme.item_radius)
                    .text_color(theme.muted_foreground)
                    .hover(move |style| style.bg(item_hover))
                    .child(IconName::Close)
                    .on_click(|_, window, _| window.remove_window()),
            )
    }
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
            .when(draws_title_bar, |view| {
                view.child(self.render_title_bar(cx))
            })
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
    use crate::preferences::{self, Preferences};

    fn open_count(cx: &mut TestAppContext) -> usize {
        cx.update(|cx| cx.windows().len())
    }

    /// Opens the settings window, with preferences kept in memory.
    fn open(cx: &mut TestAppContext) -> AnyWindowHandle {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::init(cx);
            preferences::init(Preferences::default(), None, cx);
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

    #[gpui_kit::test]
    fn the_sidebar_selects_telemetry(cx: &mut TestAppContext) {
        let handle = open(cx);
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("telemetry").label(), Some("Telemetry"));
            assert_eq!(window.find("telemetry").selected(), Some(true));
            assert_eq!(window.find("subject").label(), Some("Telemetry"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn the_switch_turns_telemetry_off_and_on(cx: &mut TestAppContext) {
        let handle = open(cx);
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

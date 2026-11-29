//! The settings window, opened by the launcher's "Hermit Settings" command.
//! An ordinary window, unlike the launcher: it stays open until it is closed.

use gpui_kit::assets::IconName;
use gpui_kit::base::{Button, TestSupportExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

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

struct SettingsView {
    focus_handle: FocusHandle,
}

impl SettingsView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Focused, so its key bindings work before anything is clicked.
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        Self { focus_handle }
    }

    fn close(&mut self, _: &Close, window: &mut Window, _: &mut Context<Self>) {
        window.remove_window();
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
        let (surface, edge, foreground, muted_foreground) = (
            theme.surface,
            theme.glass_edge(),
            theme.foreground,
            theme.muted_foreground,
        );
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
                div()
                    .id("empty-state")
                    .role(Role::Status)
                    .aria_label("No settings yet")
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .px_4()
                    .text_sm()
                    .text_color(muted_foreground)
                    .child("No settings yet")
                    .test_support(),
            )
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, TestAppContext};

    use super::SettingsWindow;

    fn open_count(cx: &mut TestAppContext) -> usize {
        cx.update(|cx| cx.windows().len())
    }

    #[gpui_kit::test]
    fn showing_twice_keeps_one_window(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::init(cx);
            super::init(cx);
            super::show(cx);
            super::show(cx);
        });
        assert_eq!(open_count(cx), 1);

        let handle = cx
            .update(|cx| cx.global::<SettingsWindow>().handle)
            .expect("settings opened");
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("empty-state").label(), Some("No settings yet"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn the_close_shortcut_closes_the_window(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::init(cx);
            super::init(cx);
            super::show(cx);
        });
        let handle = cx
            .update(|cx| cx.global::<SettingsWindow>().handle)
            .expect("settings opened");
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

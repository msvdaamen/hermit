//! The hotkey control in setup and settings: shows the keys that open the
//! launcher, and changes them.
//!
//! Where Hermit owns the keys (macOS, Windows), it is a recorder: activate
//! it, press the new shortcut, and it takes effect. Escape or moving focus
//! away cancels. Where the desktop owns them (Linux), it shows the desktop's
//! keys with a button that opens the desktop's dialog for changing them.

use gpui_kit::base::{Button as BaseButton, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use hermit_ui::components::{Button, Keycaps};
use hermit_ui::theme::ActiveTheme;

use super::{Owner, Shortcut, Status};

/// The hotkey's keys, and the way to change them.
pub struct HotkeyField {
    /// Focused while recording, so the recorded keys are the user's next.
    focus_handle: FocusHandle,
    /// Set while the user is pressing a new shortcut. Holds the subscription
    /// that receives their keys before anything else in the window does.
    recording: Option<Subscription>,
    /// Why the last shortcut the user pressed could not be used. Cleared by
    /// the next attempt.
    error: Option<SharedString>,
    _subscriptions: [Subscription; 3],
}

impl HotkeyField {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle().tab_stop(true);
        let view = cx.entity().downgrade();
        let status_changed = super::observe(cx, move |cx| {
            view.update(cx, |_, cx| cx.notify()).ok();
        });
        let blurred = cx.on_blur(&focus_handle, window, |this, _, cx| this.stop_recording(cx));
        // A window closed mid-recording must not leave the hotkey paused.
        let released = cx.on_release(|this, cx| {
            if this.recording.take().is_some() {
                super::resume(cx);
            }
        });
        Self {
            focus_handle,
            recording: None,
            error: None,
            _subscriptions: [status_changed, blurred, released],
        }
    }

    pub fn is_recording(&self) -> bool {
        self.recording.is_some()
    }

    fn start_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.recording.is_some() {
            return;
        }
        // The current hotkey would open the launcher instead of being recorded.
        super::pause(cx);
        window.focus(&self.focus_handle, cx);
        let view = cx.entity().downgrade();
        let focus_handle = self.focus_handle.clone();
        // Intercepted before key bindings run, so a shortcut that is also a
        // binding here, such as Ctrl+W, is recorded rather than closing the window.
        let keystrokes = cx.intercept_keystrokes(move |event, window, cx| {
            if !focus_handle.is_focused(window) {
                return;
            }
            cx.stop_propagation();
            view.update(cx, |this, cx| this.record(&event.keystroke, cx))
                .ok();
        });
        self.recording = Some(keystrokes);
        self.error = None;
        cx.notify();
    }

    /// Takes the keys the user pressed while recording.
    fn record(&mut self, keystroke: &Keystroke, cx: &mut Context<Self>) {
        let unmodified = keystroke.modifiers == Modifiers::default();
        if unmodified && keystroke.key == "escape" {
            self.stop_recording(cx);
            return;
        }
        match Shortcut::from_keystroke(keystroke) {
            Ok(shortcut) => {
                if let Err(message) = super::set_shortcut(shortcut, cx) {
                    self.error = Some(message);
                }
                self.stop_recording(cx);
            }
            // Without a message, only modifiers so far: wait for the key.
            Err(error) => {
                if let Some(message) = error.message() {
                    self.error = Some(message.into());
                    cx.notify();
                }
            }
        }
    }

    fn stop_recording(&mut self, cx: &mut Context<Self>) {
        if self.recording.take().is_some() {
            super::resume(cx);
            cx.notify();
        }
    }

    fn render_recorder(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let recording = self.is_recording();
        let (item_hover, item_selected) = (theme.item_hover, theme.item_selected);
        let focus_ring = theme.focus_ring_around();
        let keys = match super::status(cx) {
            Status::Active(keys) => keys.clone(),
            _ => crate::preferences::get(cx).hotkey().keys(),
        };
        let content = if recording {
            div()
                .px_1()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("Press a shortcut…")
                .into_any_element()
        } else {
            Keycaps::new(keys.clone()).into_any_element()
        };
        let label = if recording {
            SharedString::from("Recording hotkey; press the new shortcut, or Escape to cancel")
        } else {
            format!("Hotkey: {}. Change", keys.join(" ")).into()
        };

        BaseButton::new("hotkey-recorder")
            .track_focus(&self.focus_handle)
            .accessibility_label(label)
            .selected(recording)
            .h(rems(2.25))
            .min_w(rems(8.))
            .px_1()
            .rounded(theme.control_radius)
            .bg(theme.button)
            .hover(move |style| style.bg(item_hover))
            .styles(|styles| styles.selected(|style| style.bg(item_selected)))
            .focus_visible(move |style| style.shadow(focus_ring))
            .when(recording, |button| {
                let focus_ring = cx.theme().focus_ring_around();
                button.shadow(focus_ring)
            })
            .child(content)
            .on_click(cx.listener(|this, _, window, cx| this.start_recording(window, cx)))
    }

    fn render_desktop(&self, configurable: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let current = match super::status(cx) {
            Status::Active(keys) => Keycaps::new(keys.clone()).into_any_element(),
            Status::Pending => div()
                .text_sm()
                .text_color(muted)
                .child("Waiting for your desktop…")
                .into_any_element(),
            Status::Unassigned => div()
                .text_sm()
                .text_color(muted)
                .child("Not set")
                .into_any_element(),
            // Said below, as the field's error.
            Status::Failed(_) => div().into_any_element(),
        };
        h_flex().gap_3().child(current).when(configurable, |row| {
            row.child(
                Button::new("hotkey-configure", "Change…")
                    .on_click(|_, _, cx| super::configure(cx)),
            )
        })
    }

    /// What the user should know about the hotkey besides its keys.
    fn message(&self, cx: &App) -> Option<(SharedString, bool)> {
        if let Some(error) = &self.error {
            return Some((error.clone(), true));
        }
        match (super::status(cx), super::owner(cx)) {
            (Status::Failed(message), _) => Some((message.clone(), true)),
            (
                _,
                Owner::Desktop {
                    configurable: false,
                },
            ) => Some((
                "Change it in your desktop's keyboard shortcut settings.".into(),
                false,
            )),
            _ => None,
        }
    }
}

impl Focusable for HotkeyField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for HotkeyField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let control = match super::owner(cx) {
            Owner::Hermit => self.render_recorder(cx).into_any_element(),
            Owner::Desktop { configurable } => {
                self.render_desktop(configurable, cx).into_any_element()
            }
        };
        let message = self.message(cx);
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger_foreground);
        v_flex()
            .id("hotkey-field")
            .items_end()
            .gap_1p5()
            .child(control)
            .when_some(message, |field, (message, is_error)| {
                field.child(
                    div()
                        .id("hotkey-message")
                        .max_w(rems(16.))
                        .text_xs()
                        .text_right()
                        .text_color(if is_error { danger } else { muted })
                        .child(message),
                )
            })
    }
}

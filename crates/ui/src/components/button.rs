//! A labelled button for a command, such as Continue in setup.

use std::rc::Rc;

use gpui_kit::base::Button as BaseButton;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::ActiveTheme;

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// How much a button stands out from the others around it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonVariant {
    /// An ordinary command, such as Back or Change….
    #[default]
    Secondary,
    /// The one button that commits a step, such as Continue, which Enter
    /// usually takes too. At most one in a group of buttons.
    Primary,
}

/// A text button in Hermit's look, in one of the [`ButtonVariant`]s.
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: SharedString,
    shortcut: Option<SharedString>,
    variant: ButtonVariant,
    disabled: bool,
    focus_handle: Option<FocusHandle>,
    on_click: Option<ClickHandler>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            shortcut: None,
            variant: ButtonVariant::default(),
            disabled: false,
            focus_handle: None,
            on_click: None,
        }
    }

    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    /// Shows the keys that do the same as the button. The owner handles them.
    pub fn shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }

    /// Whether the button can not be used now, such as while it still works on
    /// the last click.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Uses the owner's focus handle, so the owner can focus the button,
    /// such as the step's primary button, which Enter then activates.
    pub fn track_focus(mut self, focus_handle: &FocusHandle) -> Self {
        self.focus_handle = Some(focus_handle.clone());
        self
    }

    pub fn on_click(
        mut self,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(on_click));
        self
    }
}

impl RenderOnce for Button {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (fill, fill_hover, text) = match self.variant {
            ButtonVariant::Secondary => (theme.button, theme.button_hover, theme.foreground),
            ButtonVariant::Primary => (
                theme.button_primary,
                theme.button_primary_hover,
                theme.button_primary_foreground,
            ),
        };
        let focus_ring = theme.focus_ring_around();

        BaseButton::new(self.id)
            .disabled(self.disabled)
            .styles(|styles| styles.disabled(|style| style.opacity(0.5)))
            .flex_shrink_0()
            .h(rems(2.))
            .px_3()
            .rounded(theme.control_radius)
            .bg(fill)
            .text_color(text)
            .text_sm()
            .font_weight(FontWeight::MEDIUM)
            .hover(move |style| style.bg(fill_hover))
            .focus_visible(move |style| style.shadow(focus_ring))
            .gap_2()
            .child(self.label)
            .when_some(self.shortcut, |button, shortcut| {
                button.child(
                    div()
                        .font_weight(FontWeight::NORMAL)
                        .opacity(0.7)
                        .child(shortcut),
                )
            })
            .when_some(self.focus_handle, |button, focus_handle| {
                button.track_focus(&focus_handle)
            })
            .when_some(self.on_click, |button, on_click| {
                button.on_click(move |event, window, cx| on_click(event, window, cx))
            })
    }
}

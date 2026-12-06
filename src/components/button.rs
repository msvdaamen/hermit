//! A labelled button for a command, such as Change… beside the hotkey.

use std::rc::Rc;

use gpui_kit::base::Button as BaseButton;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::ActiveTheme;

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A text button in Hermit's look.
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: SharedString,
    on_click: Option<ClickHandler>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            on_click: None,
        }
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
        let (fill, fill_hover) = (theme.button, theme.button_hover);
        let focus_ring = theme.focus_ring_around();

        BaseButton::new(self.id)
            .flex_shrink_0()
            .h(rems(2.))
            .px_3()
            .rounded(theme.control_radius)
            .bg(fill)
            .text_color(theme.foreground)
            .text_sm()
            .font_weight(FontWeight::MEDIUM)
            .hover(move |style| style.bg(fill_hover))
            .focus_visible(move |style| style.shadow(focus_ring))
            .child(self.label)
            .when_some(self.on_click, |button, on_click| {
                button.on_click(move |event, window, cx| on_click(event, window, cx))
            })
    }
}

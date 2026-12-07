//! The rows of the launcher's result list.

use gpui_kit::base::{TestSupportExt as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::ActiveTheme;

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// One result that can be selected: the look of a selected or hovered row,
/// around content of the owner's choosing, which fills the row.
///
/// Rows never take focus: the search field keeps it, and the owner moves the
/// selection from the keyboard.
#[derive(IntoElement)]
pub struct ResultRow {
    id: ElementId,
    label: SharedString,
    selected: bool,
    on_click: Option<ClickHandler>,
    content: Option<AnyElement>,
}

impl ResultRow {
    /// `label` names the row for assistive technology.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            selected: false,
            on_click: None,
            content: None,
        }
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn on_click(
        mut self,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(on_click));
        self
    }

    /// What the row shows.
    pub fn child(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }
}

impl RenderOnce for ResultRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let item_hover = theme.item_hover;
        div()
            .id(self.id)
            .flex()
            .role(Role::ListBoxOption)
            .aria_label(self.label)
            .aria_selected(self.selected)
            .size_full()
            .rounded(theme.item_radius)
            .map(|row| {
                if self.selected {
                    row.bg(theme.item_selected)
                } else {
                    row.hover(|style| style.bg(item_hover))
                }
            })
            .children(self.content)
            .when_some(self.on_click, |row, on_click| row.on_click(on_click))
            .test_support()
    }
}

/// Titles a section of the result list.
#[derive(IntoElement)]
pub struct ResultSectionHeader {
    title: SharedString,
}

impl ResultSectionHeader {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
        }
    }
}

impl RenderOnce for ResultSectionHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // Sits on the bottom of its row, so the gap above it separates sections.
        h_flex()
            .size_full()
            .items_end()
            .px_2()
            .pb_1()
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(cx.theme().muted_foreground)
            .child(self.title)
    }
}

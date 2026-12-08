//! The calculator's answer in the launcher's result list.

use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::base::{TestSupportExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::calculator::Answer;
use hermit_ui::theme::ActiveTheme;

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// The question and its answer side by side, large enough to read at a
/// glance, with what the answer means beneath it.
///
/// Like a [`ResultRow`](super::ResultRow), it never takes focus: the search
/// field keeps it, and the owner moves the selection from the keyboard.
#[derive(IntoElement)]
pub struct AnswerRow {
    answer: Arc<Answer>,
    selected: bool,
    on_click: Option<ClickHandler>,
}

impl AnswerRow {
    pub fn new(answer: Arc<Answer>) -> Self {
        Self {
            answer,
            selected: false,
            on_click: None,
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
}

impl RenderOnce for AnswerRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let answer = &self.answer;
        let item_hover = theme.item_hover;

        // Each side takes half the row, so the arrow stays centered whatever
        // the lengths of question and answer.
        let side = || {
            v_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .justify_center()
                .gap_0p5()
        };

        h_flex()
            .id("answer")
            .role(Role::ListBoxOption)
            .aria_label(answer.value().clone())
            .aria_selected(self.selected)
            .size_full()
            .gap_3()
            .px_4()
            .rounded(theme.item_radius)
            .map(|row| {
                if self.selected {
                    row.bg(theme.item_selected)
                } else {
                    row.hover(|style| style.bg(item_hover))
                }
            })
            .child(
                side().child(
                    div()
                        .max_w_full()
                        .truncate()
                        .text_lg()
                        .text_color(theme.muted_foreground)
                        .child(answer.question().clone()),
                ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(theme.muted_foreground)
                    .child(IconName::ArrowRight),
            )
            .child(
                side()
                    .child(
                        div()
                            .max_w_full()
                            .truncate()
                            .text_xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(answer.value().clone()),
                    )
                    .when_some(answer.caption(), |side, caption| {
                        side.child(
                            div()
                                .max_w_full()
                                .truncate()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(caption.clone()),
                        )
                    }),
            )
            .when_some(self.on_click, |row, on_click| row.on_click(on_click))
            .test_support()
    }
}

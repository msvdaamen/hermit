//! What the calculator's answer shows in the launcher's result list.

use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::base::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use hermit_ui::theme::ActiveTheme;

use super::Answer;

/// The row's height: room for the answer and the caption beneath it.
pub const HEIGHT: Rems = Rems(4.5);

/// The question and its answer side by side, large enough to read at a
/// glance, with what the answer means beneath it.
#[derive(IntoElement)]
pub struct AnswerContent {
    answer: Arc<Answer>,
}

impl AnswerContent {
    pub fn new(answer: Arc<Answer>) -> Self {
        Self { answer }
    }
}

impl RenderOnce for AnswerContent {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let answer = &self.answer;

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
            .size_full()
            .gap_3()
            .px_4()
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
    }
}

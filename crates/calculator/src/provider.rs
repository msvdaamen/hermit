//! The calculator's answer as the launcher's first result: confirming it
//! copies it.

use std::sync::Arc;

use gpui_kit::{App, ClipboardItem, IntoElement as _, Subscription};

use hermit_core::telemetry::metrics;
use hermit_launcher::results::{Confirmed, ResultEntry, ResultId, ResultProvider, ResultSection};

use super::answer_content::{self, AnswerContent};
use super::{Answer, ExchangeRates, answer};

/// The header over the answer.
const TITLE: &str = "Calculator";

/// There is one answer at a time, so it keeps one id whatever it says.
const ANSWER_ID: &str = "calculator:answer";

/// Answers the query, when it asks something the calculator can work out.
pub struct AnswerProvider;

impl ResultProvider for AnswerProvider {
    fn sections(&self, query: &str, cx: &mut App) -> Vec<ResultSection> {
        match answer(query, cx) {
            Some(answer) => vec![ResultSection::new(TITLE).entry(entry(Arc::new(answer)))],
            None => Vec::new(),
        }
    }

    /// Exchange rates arrived: a query that converts money has its answer.
    fn observe(&self, on_change: Box<dyn FnMut(&mut App)>, cx: &mut App) -> Option<Subscription> {
        Some(cx.observe_global::<ExchangeRates>(on_change))
    }
}

/// The row for `answer`; confirming it copies the answer.
fn entry(answer: Arc<Answer>) -> ResultEntry {
    let shown = answer.clone();
    ResultEntry::new(
        ResultId::new(ANSWER_ID),
        answer.value().clone(),
        move |_, _| AnswerContent::new(shown.clone()).into_any_element(),
    )
    .with_height(answer_content::HEIGHT)
    .on_confirm(move |cx| {
        copy(&answer, cx);
        Ok(Confirmed::Copied)
    })
}

/// Copies the answer, so it can be pasted where the user was.
fn copy(answer: &Answer, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(answer.value().to_string()));
    metrics::count(
        "hermit.launcher.answer_copies",
        &[("answer.kind", answer.kind().as_str())],
    );
}

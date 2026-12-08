//! Answers the launcher shows as the user types: arithmetic (`12*7%`), units
//! (`5 km in mi`), currencies (`100 usd in eur`), time zones (`3pm london in
//! tokyo`) and dates (`monday in 3 weeks`).
//!
//! Queries are worked out on this computer and never sent anywhere. Only
//! converting money needs the network, for the day's
//! [exchange rates](ExchangeRates).
//!
//! [`init`] sets the calculator up, [`answer`] works a query out, and
//! [`AnswerRow`] draws the answer; where it goes is up to the app.

mod answer_row;
mod dates;
mod exchange_rates;
mod math;
mod time_zones;

use std::path::PathBuf;

pub use answer_row::AnswerRow;
pub use exchange_rates::ExchangeRates;
#[cfg(any(test, feature = "test-support"))]
pub use exchange_rates::{Fetch, Rates};
use gpui_kit::{App, Global, SharedString};
use jiff::ZonedDateTime;

/// What an answer works out. Recorded in telemetry, never with the query.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnswerKind {
    Math,
    Currency,
    Date,
    Time,
}

impl AnswerKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Math => "math",
            Self::Currency => "currency",
            Self::Date => "date",
            Self::Time => "time",
        }
    }
}

/// The answer to a query, shown above the results.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    kind: AnswerKind,
    question: SharedString,
    value: SharedString,
    caption: Option<SharedString>,
}

impl Answer {
    /// An answer as given, without working anything out.
    #[cfg(any(test, feature = "test-support"))]
    pub fn new(kind: AnswerKind, question: &str, value: &str, caption: Option<&str>) -> Self {
        Self {
            kind,
            question: question.to_owned().into(),
            value: value.to_owned().into(),
            caption: caption.map(|caption| caption.to_owned().into()),
        }
    }

    pub fn kind(&self) -> AnswerKind {
        self.kind
    }

    /// The query, as the user wrote it.
    pub fn question(&self) -> &SharedString {
        &self.question
    }

    /// The answer itself, which is what gets copied: `0.84`, `3.106856 mi`.
    pub fn value(&self) -> &SharedString {
        &self.value
    }

    /// What the answer means or where it comes from: "In 21 days", "Tokyo ·
    /// UTC+9".
    pub fn caption(&self) -> Option<&SharedString> {
        self.caption.as_ref()
    }
}

/// The calculator's state between queries.
struct Calculator {
    /// fend's settings, which read exchange rates from [`ExchangeRates`].
    context: fend_core::Context,
}

impl Global for Calculator {}

/// Sets up the calculator, with the last exchange rates known.
pub fn init(cx: &mut App) {
    set_up(
        exchange_rates::file(),
        Some(exchange_rates::fetch_from_bank),
        cx,
    );
}

/// Sets up the calculator for a test, with exchange rates kept in
/// `rates_file` and fetched by `fetch_rates`; `None` for either keeps them in
/// memory, or never fetches them.
#[cfg(any(test, feature = "test-support"))]
pub fn init_with(rates_file: Option<PathBuf>, fetch_rates: Option<Fetch>, cx: &mut App) {
    set_up(rates_file, fetch_rates, cx);
}

fn set_up(rates_file: Option<PathBuf>, fetch_rates: Option<exchange_rates::Fetch>, cx: &mut App) {
    exchange_rates::init(rates_file, fetch_rates, cx);
    let mut context = fend_core::Context::new();
    context.set_exchange_rate_handler_v2(exchange_rates::handler(cx));
    cx.set_global(Calculator { context });
}

/// The answer to `query`, or `None` when it asks nothing the calculator can
/// answer. Fetches exchange rates when the query needs them and they are
/// missing or old; observe [`ExchangeRates`] to answer again once they arrive.
pub fn answer(query: &str, cx: &mut App) -> Option<Answer> {
    let question: SharedString = query.trim().to_owned().into();
    if question.is_empty() {
        return None;
    }
    let now = ZonedDateTime::now();
    let answer = |kind, value: String, caption: Option<String>| Answer {
        kind,
        question: question.clone(),
        value: value.into(),
        caption: caption.map(Into::into),
    };

    let today = now.date();
    if let Some(date) = dates::evaluate(&question, today) {
        return Some(answer(
            AnswerKind::Date,
            date.strftime("%A %-d %B %Y").to_string(),
            Some(dates::distance(date, today)),
        ));
    }

    if let Some(at) = time_zones::evaluate(&question, &now) {
        let caption = format!(
            "{} · {} · {}",
            at.place,
            at.time.strftime("%A %-d %B"),
            time_zones::utc_offset(&at.time),
        );
        return Some(answer(
            AnswerKind::Time,
            at.time.strftime("%H:%M").to_string(),
            Some(caption),
        ));
    }

    let value = math::evaluate(&question, &cx.global::<Calculator>().context);
    if exchange_rates::take_asked(cx) {
        let value = math::round_numbers(&value?, Some(2));
        let caption = exchange_rates::current(cx)
            .and_then(|rates| rates.date())
            .map(|date| {
                format!(
                    "European Central Bank rate of {}",
                    date.strftime("%-d %B %Y")
                )
            });
        return Some(answer(AnswerKind::Currency, value, caption));
    }
    Some(answer(
        AnswerKind::Math,
        math::round_numbers(&value?, None),
        None,
    ))
}

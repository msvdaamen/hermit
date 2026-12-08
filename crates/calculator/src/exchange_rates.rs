//! What currencies are worth, from the European Central Bank's daily
//! reference rates.
//!
//! Fetched only once a query converts money, and again when they are
//! [`STALE_AFTER`] old and one does. Kept in the user's cache directory, so
//! they work offline with the last rates known. The request names nothing
//! about the query or the user.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, bail};
use fend_core::{ExchangeRateFnV2, ExchangeRateFnV2Options};
use gpui_kit::{App, AppContext as _, BorrowAppContext as _, Global};
use serde::{Deserialize, Serialize};

use hermit_base::storage::{self, Saver};

const FILE_NAME: &str = "exchange-rates.json";

/// The bank's latest rates, published around 16:00 CET on working days.
const SOURCE: &str = "https://www.ecb.europa.eu/stats/eurofxref/eurofxref-daily.xml";

/// How old rates may get before a query that uses them fetches new ones.
const STALE_AFTER: Duration = Duration::from_secs(6 * 60 * 60);

/// How long to wait after a fetch failed before trying again.
const RETRY_AFTER: Duration = Duration::from_secs(60);

/// Exchange rates on one day.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rates {
    /// The day the bank set them, as `2026-11-27`.
    date: String,
    /// When Hermit fetched them, in seconds since the Unix epoch.
    fetched_at: u64,
    /// What one euro buys of each other currency, by ISO 4217 code.
    per_euro: BTreeMap<String, f64>,
}

impl Rates {
    /// Rates fetched just now, set by the bank on `date`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn new(date: &str, per_euro: &[(&str, f64)]) -> Self {
        Self {
            date: date.to_owned(),
            fetched_at: unix_secs(SystemTime::now()),
            per_euro: per_euro
                .iter()
                .map(|(code, rate)| ((*code).to_owned(), *rate))
                .collect(),
        }
    }

    /// The day the bank set the rates.
    pub fn date(&self) -> Option<jiff::civil::Date> {
        self.date.parse().ok()
    }

    fn is_stale(&self, now: SystemTime) -> bool {
        unix_secs(now).saturating_sub(self.fetched_at) >= STALE_AFTER.as_secs()
    }
}

/// The rates fend reads as it calculates, on whichever thread that is, and
/// whether a calculation asked for any since it was last checked.
#[derive(Default)]
struct Table {
    rates: RwLock<Option<Arc<Rates>>>,
    asked: AtomicBool,
}

/// Answers fend's questions about currencies from the [`Table`].
pub struct Handler(Arc<Table>);

impl ExchangeRateFnV2 for Handler {
    fn relative_to_base_currency(
        &self,
        currency: &str,
        _: &ExchangeRateFnV2Options,
    ) -> Result<f64, Box<dyn std::error::Error + Send + Sync + 'static>> {
        self.0.asked.store(true, Ordering::Relaxed);
        let rates = self
            .0
            .rates
            .read()
            .unwrap_or_else(|error| error.into_inner());
        let Some(rates) = rates.as_ref() else {
            return Err("no exchange rates yet".into());
        };
        if currency == "EUR" {
            return Ok(1.);
        }
        rates
            .per_euro
            .get(currency)
            .copied()
            .ok_or_else(|| format!("no exchange rate for {currency}").into())
    }
}

/// Fetches the latest rates; blocks.
pub type Fetch = fn() -> anyhow::Result<Rates>;

/// The exchange rates as a GPUI global. Observe it to learn when new ones
/// arrive.
pub struct ExchangeRates {
    table: Arc<Table>,
    saver: Saver,
}

impl Global for ExchangeRates {}

/// How fetching is going. Kept apart from [`ExchangeRates`], whose observers
/// are notified on every mutable access.
struct Fetcher {
    /// `None` never fetches, as in tests.
    fetch: Option<Fetch>,
    state: FetchState,
}

impl Global for Fetcher {}

enum FetchState {
    Idle,
    Fetching,
    Failed(Instant),
}

/// The file the rates are kept in, or `None` when the system names no cache
/// directory.
pub fn file() -> Option<PathBuf> {
    dirs::cache_dir().map(|dir| storage::app_dir(dir).join(FILE_NAME))
}

/// Reads the last rates known from `file` and makes them the global ones,
/// fetched with `fetch` when a query needs newer ones.
pub fn init(file: Option<PathBuf>, fetch: Option<Fetch>, cx: &mut App) {
    let rates = file.as_deref().and_then(|file| {
        storage::load_json::<Option<Rates>>(file)
            .inspect_err(|error| tracing::warn!("ignoring the saved exchange rates: {error:#}"))
            .ok()
            .flatten()
    });
    let table = Table {
        rates: RwLock::new(rates.map(Arc::new)),
        asked: AtomicBool::new(false),
    };
    cx.set_global(ExchangeRates {
        table: Arc::new(table),
        saver: Saver::new(file, "exchange rates", cx),
    });
    cx.set_global(Fetcher {
        fetch,
        state: FetchState::Idle,
    });
}

/// What fend asks for a currency's worth.
pub fn handler(cx: &App) -> Handler {
    Handler(cx.global::<ExchangeRates>().table.clone())
}

/// The rates in use, if any.
pub fn current(cx: &App) -> Option<Arc<Rates>> {
    let table = &cx.global::<ExchangeRates>().table;
    table
        .rates
        .read()
        .unwrap_or_else(|error| error.into_inner())
        .clone()
}

/// Whether a calculation asked for an exchange rate since the last call.
/// Fetches new rates when it did and there are none, or they are stale.
pub fn take_asked(cx: &mut App) -> bool {
    let asked = cx
        .global::<ExchangeRates>()
        .table
        .asked
        .swap(false, Ordering::Relaxed);
    if asked {
        refresh_if_stale(cx);
    }
    asked
}

fn refresh_if_stale(cx: &mut App) {
    let is_fresh = current(cx).is_some_and(|rates| !rates.is_stale(SystemTime::now()));
    let fetcher = cx.global::<Fetcher>();
    let is_waiting = match fetcher.state {
        FetchState::Idle => false,
        FetchState::Fetching => true,
        FetchState::Failed(at) => at.elapsed() < RETRY_AFTER,
    };
    let Some(fetch) = fetcher.fetch.filter(|_| !is_fresh && !is_waiting) else {
        return;
    };
    cx.global_mut::<Fetcher>().state = FetchState::Fetching;

    let fetching = cx.background_spawn(async move {
        let _span = tracing::info_span!("calculator.exchange_rates.fetch").entered();
        fetch()
    });
    cx.spawn(async move |cx| {
        let fetched = fetching.await;
        cx.update(|cx| match fetched {
            Ok(rates) => {
                cx.global_mut::<Fetcher>().state = FetchState::Idle;
                set(rates, cx);
            }
            Err(error) => {
                tracing::warn!("could not fetch exchange rates: {error:#}");
                cx.global_mut::<Fetcher>().state = FetchState::Failed(Instant::now());
            }
        });
    })
    .detach();
}

/// Makes `rates` the ones in use and saves them. Updating the global tells
/// its observers.
fn set(rates: Rates, cx: &mut App) {
    let contents = serde_json::to_vec(&rates);
    cx.update_global::<ExchangeRates, _>(|exchange_rates, cx| {
        *exchange_rates
            .table
            .rates
            .write()
            .unwrap_or_else(|error| error.into_inner()) = Some(Arc::new(rates));
        match contents {
            Ok(contents) => exchange_rates.saver.save(contents, cx),
            Err(error) => tracing::error!("could not save exchange rates: {error}"),
        }
    });
}

/// Fetches the latest rates from the European Central Bank.
pub fn fetch_from_bank() -> anyhow::Result<Rates> {
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(15)))
            .build(),
    );
    let xml = agent
        .get(SOURCE)
        .call()
        .context("requesting the rates")?
        .body_mut()
        .read_to_string()
        .context("reading the rates")?;
    parse(&xml, SystemTime::now())
}

/// Reads the bank's XML, whose rates read
/// `<Cube time='2026-11-27'><Cube currency='USD' rate='1.0450'/>…</Cube>`.
fn parse(xml: &str, now: SystemTime) -> anyhow::Result<Rates> {
    let date = attribute(xml, "time").context("the rates have no date")?;
    let mut per_euro = BTreeMap::new();
    let mut rest = xml;
    while let Some(start) = rest.find("currency=") {
        rest = &rest[start..];
        let end = rest.find('>').unwrap_or(rest.len());
        let element = &rest[..end];
        if let (Some(code), Some(rate)) =
            (attribute(element, "currency"), attribute(element, "rate"))
            && let Ok(rate) = rate.parse::<f64>()
            && rate > 0.
        {
            per_euro.insert(code.to_owned(), rate);
        }
        rest = &rest[end..];
    }
    if per_euro.is_empty() {
        bail!("the response lists no rates");
    }
    Ok(Rates {
        date: date.to_owned(),
        fetched_at: unix_secs(now),
        per_euro,
    })
}

/// The value of the first `name='…'` or `name="…"` in `text`.
fn attribute<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let start = text.find(&format!("{name}="))? + name.len() + 1;
    let quote = text[start..]
        .chars()
        .next()
        .filter(|c| matches!(c, '\'' | '"'))?;
    let value = &text[start + 1..];
    Some(&value[..value.find(quote)?])
}

fn unix_secs(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_banks_rates() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<gesmes:Envelope xmlns:gesmes="http://www.gesmes.org/xml/2002-08-01" xmlns="http://www.ecb.int/vocabulary/2002-08-01/eurofxref">
	<gesmes:subject>Reference rates</gesmes:subject>
	<Cube>
		<Cube time='2026-11-27'>
			<Cube currency='USD' rate='1.0450'/>
			<Cube currency='JPY' rate='160.12'/>
			<Cube currency='XXX' rate='not a number'/>
		</Cube>
	</Cube>
</gesmes:Envelope>"#;
        let rates = parse(xml, UNIX_EPOCH).unwrap();
        assert_eq!(rates.date, "2026-11-27");
        assert_eq!(
            rates.per_euro,
            BTreeMap::from([("JPY".to_owned(), 160.12), ("USD".to_owned(), 1.045)])
        );
        assert!(parse("<html>Service unavailable</html>", UNIX_EPOCH).is_err());
    }

    #[test]
    fn rates_go_stale_after_six_hours() {
        let rates = parse(
            "<Cube time='2026-11-27'><Cube currency='USD' rate='1'/></Cube>",
            UNIX_EPOCH,
        )
        .unwrap();
        assert!(!rates.is_stale(UNIX_EPOCH + Duration::from_secs(60)));
        assert!(rates.is_stale(UNIX_EPOCH + STALE_AFTER));
    }

    /// Reaches the bank over the network: `cargo test -- --ignored`.
    #[test]
    #[ignore = "needs the network"]
    fn fetches_from_the_bank() {
        let rates = fetch_from_bank().unwrap();
        assert!(rates.date().is_some());
        assert!(rates.per_euro.contains_key("USD"));
    }
}

//! The [`Catalog`]'s items as the launcher's results: every item under its
//! kind until the user types, then the matches, best first.

use std::cell::RefCell;
use std::sync::Arc;
use std::time::SystemTime;

use anyhow::Context as _;
use gpui_kit::{App, IntoElement as _, SharedString, Subscription};

use hermit_core::telemetry::metrics;
use hermit_launcher::results::{Confirmed, ResultEntry, ResultId, ResultProvider, ResultSection};

use super::item_content::ItemContent;
use super::{Catalog, ItemId, MatchText, Ranker, SearchItem, catalog, usage};

/// The header over ranked results, which mix every kind of item.
const RESULTS_TITLE: &str = "Results";

/// Lists the catalog's items for a query.
pub struct CatalogProvider {
    /// Kept between queries: the matcher holds a sizeable scratch buffer.
    ranker: RefCell<Ranker>,
}

impl CatalogProvider {
    pub fn new() -> Self {
        Self {
            ranker: RefCell::new(Ranker::new()),
        }
    }
}

impl ResultProvider for CatalogProvider {
    fn sections(&self, query: &str, cx: &mut App) -> Vec<ResultSection> {
        let items = cx.global::<Catalog>().items();
        let usage = usage::get(cx);
        let now = SystemTime::now();
        sections(
            query,
            &items,
            |id| usage.score(id, now),
            &mut self.ranker.borrow_mut(),
        )
    }

    /// A rescan finished.
    fn observe(&self, on_change: Box<dyn FnMut(&mut App)>, cx: &mut App) -> Option<Subscription> {
        Some(cx.observe_global::<Catalog>(on_change))
    }

    /// Picks up apps installed or removed since the last scan.
    fn refresh(&self, cx: &mut App) {
        catalog::refresh(cx);
    }

    /// Why there are no items to list: the first scan is still running, or
    /// it found nothing. A query that matches none of them is not for the
    /// catalog to explain.
    fn empty_message(&self, query: &str, cx: &App) -> Option<SharedString> {
        if cx.global::<Catalog>().is_loading() {
            Some("Loading applications…".into())
        } else if query.trim().is_empty() {
            Some("No applications found".into())
        } else {
            None
        }
    }
}

/// The sections for `query`. A blank query lists every item in a section per
/// kind; otherwise the matches are listed best first under one header, helped
/// by each item's `usage`: see [`Usage::score`](usage::Usage::score).
fn sections(
    query: &str,
    items: &[Arc<SearchItem>],
    usage: impl Fn(&ItemId) -> f64,
    ranker: &mut Ranker,
) -> Vec<ResultSection> {
    if query.trim().is_empty() {
        // The catalog's order: grouped by kind.
        return items
            .chunk_by(|a, b| a.kind() == b.kind())
            .map(|group| {
                ResultSection::new(group[0].kind().section_title())
                    .entries(group.iter().map(|item| entry(item, false)))
            })
            .collect();
    }

    let ranked = ranker.rank(query, items, |item| MatchText {
        title: item.title(),
        all: item.match_text(),
        usage: usage(item.id()),
    });
    if ranked.is_empty() {
        return Vec::new();
    }
    // The matches mix kinds under one header, so each row names its kind.
    let entries = ranked.into_iter().map(|ix| entry(&items[ix], true));
    vec![ResultSection::new(RESULTS_TITLE).entries(entries)]
}

/// The row for `item`; confirming it opens the item.
fn entry(item: &Arc<SearchItem>, shows_kind: bool) -> ResultEntry {
    let shown = item.clone();
    let opened = item.clone();
    ResultEntry::new(
        ResultId::from(item.id()),
        item.title().clone(),
        move |_, _| {
            ItemContent::new(shown.clone())
                .shows_kind(shows_kind)
                .into_any_element()
        },
    )
    .on_confirm(move |cx| open(&opened, cx))
}

/// Opens `item` and counts the open towards its ranking, or says why it
/// could not be opened.
fn open(item: &SearchItem, cx: &mut App) -> anyhow::Result<Confirmed> {
    let kind = item.kind().as_str();
    let _span = tracing::info_span!("launcher.open_item", item.kind = kind).entered();
    match item.action().perform(cx) {
        Ok(()) => {
            metrics::count("hermit.launcher.item_opens", &[("item.kind", kind)]);
            usage::record(item.id(), cx);
            Ok(Confirmed::Opened)
        }
        Err(error) => {
            tracing::error!("could not open the selected {kind}: {error:#}");
            // The launcher shows this with the reason, which is often
            // something the user can fix, such as a missing terminal emulator.
            Err(error).with_context(|| format!("Could not open “{}”", item.title()))
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::assets::IconName;

    use crate::apps::Launch;

    use super::*;

    use crate::{Command, ItemAction, ItemKind};

    fn apps(titles: &[&str]) -> Vec<Arc<SearchItem>> {
        titles
            .iter()
            .map(|title| {
                Arc::new(SearchItem::new(
                    ItemId::new(ItemKind::Application, title),
                    ItemKind::Application,
                    (*title).into(),
                    None,
                    &[],
                    ItemAction::OpenApplication(Launch::placeholder()),
                ))
            })
            .collect()
    }

    fn settings_command() -> Command {
        Command::new(
            "open_settings",
            "Hermit Settings",
            IconName::Settings,
            |_| {},
        )
    }

    /// Each section's title and its entries' labels.
    fn listed(query: &str, items: &[Arc<SearchItem>]) -> Vec<(String, Vec<String>)> {
        sections(query, items, |_| 0., &mut Ranker::new())
            .into_iter()
            .map(|section| {
                let (title, entries) = section.into_parts();
                let labels = entries
                    .iter()
                    .map(|entry| entry.label().to_string())
                    .collect();
                (title.to_string(), labels)
            })
            .collect()
    }

    fn section(title: &str, labels: &[&str]) -> (String, Vec<String>) {
        let labels = labels.iter().map(|label| (*label).to_owned()).collect();
        (title.to_owned(), labels)
    }

    #[test]
    fn a_blank_query_lists_every_item_under_its_kind() {
        let mut items = apps(&["Files", "Firefox"]);
        items.push(Arc::new(SearchItem::from_command(settings_command())));
        assert_eq!(
            listed(" ", &items),
            [
                section("Applications", &["Files", "Firefox"]),
                section("Commands", &["Hermit Settings"]),
            ]
        );
    }

    #[test]
    fn a_query_lists_the_matches_under_one_header_best_first() {
        let mut items = apps(&["Files", "Settings", "Firefox"]);
        items.push(Arc::new(SearchItem::from_command(settings_command())));
        assert_eq!(listed("fire", &items), [section("Results", &["Firefox"])]);
        assert_eq!(
            listed("settings", &items),
            [section("Results", &["Settings", "Hermit Settings"])]
        );
    }

    #[test]
    fn no_match_lists_nothing() {
        assert!(listed("zzz", &apps(&["Files", "Firefox"])).is_empty());
        assert!(listed("", &[]).is_empty());
    }

    #[test]
    fn an_entry_is_identified_by_its_item() {
        let items = apps(&["Files"]);
        let sections = sections("", &items, |_| 0., &mut Ranker::new());
        let (_, entries) = sections.into_iter().next().unwrap().into_parts();
        assert_eq!(entries[0].id(), &ResultId::from(items[0].id()));
    }
}

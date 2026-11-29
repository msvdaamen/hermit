//! Everything the launcher can find, gathered from each source.

use std::sync::Arc;
use std::time::Instant;

use gpui_kit::*;

use super::{ItemKind, SearchItem};
use crate::apps;
use crate::commands::Command;
use crate::telemetry::metrics;

/// Every item the launcher can find. Observe it to learn when a source has
/// been rescanned.
#[derive(Default)]
pub struct Catalog {
    /// Grouped by kind, in [`ItemKind`] order; each kind in its source's order.
    items: Arc<[Arc<SearchItem>]>,
    /// Whether applications have been scanned at least once.
    has_applications: bool,
}

impl Global for Catalog {}

impl Catalog {
    /// A cheap snapshot of every item, grouped by kind.
    pub fn items(&self) -> Arc<[Arc<SearchItem>]> {
        self.items.clone()
    }

    /// Whether the first scan is still running, so an empty list means
    /// "not yet" rather than "nothing".
    pub fn is_loading(&self) -> bool {
        !self.has_applications
    }

    /// A catalog holding `items`, as if every source had been scanned.
    #[cfg(test)]
    pub fn with_items(items: Vec<Arc<SearchItem>>) -> Self {
        let mut catalog = Self::default();
        catalog.set_items(ItemKind::Application, items);
        catalog
    }

    /// Replaces the items of one kind.
    fn set_items(&mut self, kind: ItemKind, items: Vec<Arc<SearchItem>>) {
        let mut all: Vec<_> = self
            .items
            .iter()
            .filter(|item| item.kind() != kind)
            .cloned()
            .chain(items)
            .collect();
        // Stable, so each kind keeps its source's order.
        all.sort_by_key(|item| item.kind());
        self.items = all.into();
        if kind == ItemKind::Application {
            self.has_applications = true;
        }
    }
}

/// Whether a rescan is running. Kept apart from [`Catalog`], whose observers
/// are notified on every mutable access.
#[derive(Default)]
struct Scan {
    is_running: bool,
}

impl Global for Scan {}

pub fn init(cx: &mut App) {
    let mut catalog = Catalog::default();
    // Hermit's own commands never change while it runs, so they are listed once.
    catalog.set_items(ItemKind::Command, command_items());
    cx.set_global(catalog);
    cx.set_global(Scan::default());
    refresh(cx);
}

fn command_items() -> Vec<Arc<SearchItem>> {
    Command::ALL
        .iter()
        .map(|&command| Arc::new(SearchItem::from_command(command)))
        .collect()
}

/// Rescans the sources in the background, so apps installed or removed since
/// the last scan show up. Does nothing while a scan is running.
pub fn refresh(cx: &mut App) {
    if cx.global::<Scan>().is_running {
        return;
    }
    cx.global_mut::<Scan>().is_running = true;

    let scan = cx
        .background_executor()
        .spawn(async { scan_applications() });
    cx.spawn(async move |cx| {
        let items = scan.await;
        cx.update(|cx| {
            cx.global_mut::<Catalog>()
                .set_items(ItemKind::Application, items);
            cx.global_mut::<Scan>().is_running = false;
        });
    })
    .detach();
}

fn scan_applications() -> Vec<Arc<SearchItem>> {
    let span = tracing::info_span!("apps.discover", apps.count = tracing::field::Empty).entered();
    let started = Instant::now();
    let items: Vec<_> = apps::discover()
        .into_iter()
        .map(|application| Arc::new(SearchItem::from_application(application)))
        .collect();
    span.record("apps.count", items.len());
    metrics::duration("hermit.apps.discover.duration", started.elapsed(), &[]);
    tracing::debug!("found {} applications", items.len());
    items
}

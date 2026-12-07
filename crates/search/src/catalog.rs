//! Everything the launcher can find, gathered from each source.

use std::sync::Arc;
use std::time::Instant;

use gpui_kit::*;

use hermit_apps as apps;
use hermit_telemetry::metrics;

use super::{ItemKind, SearchItem};
use crate::Command;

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
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_items(items: Vec<Arc<SearchItem>>) -> Self {
        let mut catalog = Self::default();
        catalog.set_items(ItemKind::Application, items);
        catalog
    }

    /// Whether `items` are what the catalog already lists for `kind`, so
    /// replacing them would tell its observers nothing new.
    fn is_current(&self, kind: ItemKind, items: &[Arc<SearchItem>]) -> bool {
        // The first scan always counts: it ends [`is_loading`](Self::is_loading).
        if kind == ItemKind::Application && !self.has_applications {
            return false;
        }
        self.items
            .iter()
            .filter(|item| item.kind() == kind)
            .eq(items)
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

pub fn init(commands: impl IntoIterator<Item = Command>, cx: &mut App) {
    let mut catalog = Catalog::default();
    // Hermit's own commands never change while it runs, so they are listed once.
    let commands = commands
        .into_iter()
        .map(|command| Arc::new(SearchItem::from_command(command)))
        .collect();
    catalog.set_items(ItemKind::Command, commands);
    cx.set_global(catalog);
    cx.set_global(Scan::default());
    refresh(cx);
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
            // Most rescans find what the last one did. Taking the catalog
            // mutably notifies its observers, so an open launcher would rank
            // and draw the same list again.
            if !cx
                .global::<Catalog>()
                .is_current(ItemKind::Application, &items)
            {
                cx.global_mut::<Catalog>()
                    .set_items(ItemKind::Application, items);
            }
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hermit_apps::Launch;

    use super::Catalog;
    use crate::{ItemAction, ItemId, ItemKind, SearchItem};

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

    #[test]
    fn the_first_scan_always_counts() {
        // Even an empty one: it is what ends the loading state.
        let catalog = Catalog::default();
        assert!(catalog.is_loading());
        assert!(!catalog.is_current(ItemKind::Application, &[]));
    }

    #[test]
    fn a_rescan_that_finds_the_same_apps_changes_nothing() {
        let catalog = Catalog::with_items(apps(&["Files", "Firefox"]));
        // A rescan builds its items anew; they compare by what they hold.
        assert!(catalog.is_current(ItemKind::Application, &apps(&["Files", "Firefox"])));
    }

    #[test]
    fn a_rescan_that_finds_other_apps_is_a_change() {
        let catalog = Catalog::with_items(apps(&["Files", "Firefox"]));
        assert!(!catalog.is_current(ItemKind::Application, &apps(&["Files"])));
        assert!(!catalog.is_current(
            ItemKind::Application,
            &apps(&["Files", "Firefox", "Settings"])
        ));
        assert!(!catalog.is_current(ItemKind::Application, &apps(&["Firefox", "Files"])));
    }
}

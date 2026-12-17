//! Everything the launcher can find, gathered from each source.

use std::sync::Arc;

use gpui_kit::*;

use crate::source::{Items, Scan, listed};
use crate::{ItemKind, SearchItem, Source};

/// Every item the launcher can find. Observe it to learn when a source has
/// been rescanned.
#[derive(Default)]
pub struct Catalog {
    /// Grouped by kind, in the order of `kinds`; each kind in its source's order.
    items: Arc<[Arc<SearchItem>]>,
    /// The kind of every source, in the order their sections are listed.
    kinds: Vec<ItemKind>,
    /// The kinds whose source has not been scanned yet.
    unscanned: Vec<ItemKind>,
}

impl Global for Catalog {}

impl Catalog {
    /// A cheap snapshot of every item, grouped by kind.
    pub fn items(&self) -> Arc<[Arc<SearchItem>]> {
        self.items.clone()
    }

    /// Whether a source's first scan is still running, so an empty list
    /// means "not yet" rather than "nothing".
    pub fn is_loading(&self) -> bool {
        !self.unscanned.is_empty()
    }

    /// A catalog holding `items`, as if every source had been scanned. Its
    /// kinds are listed in the order `items` first names them.
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_items(items: Vec<Arc<SearchItem>>) -> Self {
        let mut kinds = Vec::new();
        for item in &items {
            if !kinds.contains(&item.kind()) {
                kinds.push(item.kind());
            }
        }
        let mut catalog = Self {
            kinds,
            ..Self::default()
        };
        catalog.items = catalog.grouped(items);
        catalog
    }

    /// Whether `items` are what the catalog already lists for `kind`, so
    /// replacing them would tell its observers nothing new.
    fn is_current(&self, kind: ItemKind, items: &[Arc<SearchItem>]) -> bool {
        // The first scan always counts: it ends [`is_loading`](Self::is_loading).
        if self.unscanned.contains(&kind) {
            return false;
        }
        self.items
            .iter()
            .filter(|item| item.kind() == kind)
            .eq(items)
    }

    /// Replaces the items of one kind, as its source lists them now.
    fn set_items(&mut self, kind: ItemKind, items: Vec<Arc<SearchItem>>) {
        debug_assert!(
            self.kinds.contains(&kind),
            "no source lists the kind {kind:?}"
        );
        debug_assert!(
            items.iter().all(|item| item.kind() == kind),
            "a source lists items of another kind than its own, {kind:?}"
        );
        let all = self
            .items
            .iter()
            .filter(|item| item.kind() != kind)
            .cloned()
            .chain(items)
            .collect();
        self.items = self.grouped(all);
        self.unscanned.retain(|unscanned| *unscanned != kind);
    }

    /// `items` with each kind's together, in the order of `kinds`.
    fn grouped(&self, mut items: Vec<Arc<SearchItem>>) -> Arc<[Arc<SearchItem>]> {
        // Stable, so each kind keeps its source's order.
        items.sort_by_key(|item| self.kinds.iter().position(|kind| *kind == item.kind()));
        items.into()
    }
}

/// The sources that are scanned, and which of them are being scanned now.
/// Kept apart from [`Catalog`], whose observers are notified on every
/// mutable access.
struct Scans(Vec<ScannedSource>);

struct ScannedSource {
    kind: ItemKind,
    scan: Scan,
    is_running: bool,
}

impl Global for Scans {}

pub fn init(sources: impl IntoIterator<Item = Source>, cx: &mut App) {
    let mut catalog = Catalog::default();
    let mut fixed = Vec::new();
    let mut scanned = Vec::new();
    for source in sources {
        // Replacing one source's items would remove the other's.
        assert!(
            !catalog.kinds.contains(&source.kind),
            "two sources list the kind {:?}",
            source.kind
        );
        catalog.kinds.push(source.kind);
        match source.items {
            Items::Fixed(items) => fixed.push((source.kind, items)),
            Items::Scanned(scan) => {
                catalog.unscanned.push(source.kind);
                scanned.push(ScannedSource {
                    kind: source.kind,
                    scan,
                    is_running: false,
                });
            }
        }
    }
    for (kind, items) in fixed {
        catalog.set_items(kind, items);
    }
    cx.set_global(catalog);
    cx.set_global(Scans(scanned));
    refresh(cx);
}

/// Rescans the sources in the background, so what came or went since the
/// last scan shows up, such as an app installed or removed. A source that is
/// still being scanned is left to finish.
pub fn refresh(cx: &mut App) {
    let idle: Vec<(ItemKind, Scan)> = cx
        .global_mut::<Scans>()
        .0
        .iter_mut()
        .filter(|source| !source.is_running)
        .map(|source| {
            source.is_running = true;
            (source.kind, source.scan.clone())
        })
        .collect();

    for (kind, scan) in idle {
        let scan = cx
            .background_executor()
            .spawn(async move { listed(kind, scan()) });
        cx.spawn(async move |cx| {
            let items = scan.await;
            cx.update(|cx| {
                // Most rescans find what the last one did. Taking the catalog
                // mutably notifies its observers, so an open launcher would rank
                // and draw the same list again.
                if !cx.global::<Catalog>().is_current(kind, &items) {
                    cx.global_mut::<Catalog>().set_items(kind, items);
                }
                for source in &mut cx.global_mut::<Scans>().0 {
                    if source.kind == kind {
                        source.is_running = false;
                    }
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use gpui_kit::assets::IconName;
    use gpui_kit::{AnyView, App, TestAppContext, Window};

    use super::{Catalog, init, refresh};
    use crate::{COMMAND, Command, ItemAction, ItemId, ItemKind, SearchItem, Source};

    // Kinds `search` knows nothing of, as another crate would declare them.
    const BOOKMARK: ItemKind = ItemKind::new("bookmark", "Bookmark", "Bookmarks", IconName::Star);
    const NOTE: ItemKind = ItemKind::new("note", "Note", "Notes", IconName::File);

    #[derive(PartialEq, Eq)]
    struct Open;

    impl ItemAction for Open {
        fn perform(&self, _: &mut Window, _: &mut App) -> anyhow::Result<Option<AnyView>> {
            Ok(None)
        }
    }

    fn item(kind: ItemKind, title: &str) -> SearchItem {
        SearchItem::new(
            ItemId::new(kind, title),
            kind,
            title.to_owned().into(),
            None,
            &[],
            Open,
        )
    }

    fn items(kind: ItemKind, titles: &[&str]) -> Vec<Arc<SearchItem>> {
        titles
            .iter()
            .map(|title| Arc::new(item(kind, title)))
            .collect()
    }

    fn titles(cx: &mut TestAppContext) -> Vec<String> {
        cx.update(|cx| {
            cx.global::<Catalog>()
                .items()
                .iter()
                .map(|item| item.title().to_string())
                .collect()
        })
    }

    /// Counts how often the catalog's observers are told of a change.
    fn count_changes(cx: &mut App) -> Arc<AtomicUsize> {
        let changes = Arc::new(AtomicUsize::new(0));
        let counted = changes.clone();
        cx.observe_global::<Catalog>(move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
        })
        .detach();
        changes
    }

    /// A catalog whose only source lists `kind`, and has not been scanned.
    fn unscanned(kind: ItemKind) -> Catalog {
        Catalog {
            kinds: vec![kind],
            unscanned: vec![kind],
            ..Catalog::default()
        }
    }

    #[test]
    fn the_first_scan_always_counts() {
        // Even an empty one: it is what ends the loading state.
        let mut catalog = unscanned(NOTE);
        assert!(catalog.is_loading());
        assert!(!catalog.is_current(NOTE, &[]));

        catalog.set_items(NOTE, Vec::new());
        assert!(!catalog.is_loading());
        assert!(catalog.is_current(NOTE, &[]));
    }

    #[test]
    fn a_rescan_that_finds_the_same_items_changes_nothing() {
        let catalog = Catalog::with_items(items(NOTE, &["Groceries", "Ideas"]));
        // A rescan builds its items anew; they compare by what they hold.
        assert!(catalog.is_current(NOTE, &items(NOTE, &["Groceries", "Ideas"])));
    }

    #[test]
    fn a_rescan_that_finds_other_items_is_a_change() {
        let catalog = Catalog::with_items(items(NOTE, &["Groceries", "Ideas"]));
        assert!(!catalog.is_current(NOTE, &items(NOTE, &["Groceries"])));
        assert!(!catalog.is_current(NOTE, &items(NOTE, &["Groceries", "Ideas", "Plans"])));
        assert!(!catalog.is_current(NOTE, &items(NOTE, &["Ideas", "Groceries"])));
    }

    #[test]
    fn a_catalog_given_its_items_lists_each_kind_together() {
        let mixed = [
            item(NOTE, "Groceries"),
            item(BOOKMARK, "Rust"),
            item(NOTE, "Ideas"),
        ];
        let catalog = Catalog::with_items(mixed.into_iter().map(Arc::new).collect());
        let titles: Vec<_> = catalog
            .items()
            .iter()
            .map(|item| item.title().clone())
            .collect();
        assert_eq!(titles, ["Groceries", "Ideas", "Rust"]);
        assert!(!catalog.is_loading());
    }

    #[gpui_kit::test]
    fn sources_are_listed_in_the_order_they_were_given(cx: &mut TestAppContext) {
        let command = Command::new("sync", "Sync", IconName::Settings, |_| ());
        cx.update(|cx| {
            init(
                [
                    Source::scanned(BOOKMARK, || vec![item(BOOKMARK, "Rust")]),
                    Source::fixed(COMMAND, [SearchItem::from_command(command)]),
                    Source::scanned(NOTE, || vec![item(NOTE, "Ideas"), item(NOTE, "Groceries")]),
                ],
                cx,
            );
        });
        // What is fixed is listed at once; the rest is being scanned.
        assert_eq!(titles(cx), ["Sync"]);
        assert!(cx.update(|cx| cx.global::<Catalog>().is_loading()));

        cx.run_until_parked();
        // Each kind where its source was given, in the order its source listed it.
        assert_eq!(titles(cx), ["Rust", "Sync", "Ideas", "Groceries"]);
        assert!(!cx.update(|cx| cx.global::<Catalog>().is_loading()));
    }

    #[gpui_kit::test]
    fn a_refresh_lists_what_a_source_finds_now(cx: &mut TestAppContext) {
        let scans = Arc::new(AtomicUsize::new(0));
        let scan = {
            let scans = scans.clone();
            move || match scans.fetch_add(1, Ordering::SeqCst) {
                0 => vec![item(NOTE, "Groceries")],
                _ => vec![item(NOTE, "Groceries"), item(NOTE, "Ideas")],
            }
        };
        cx.update(|cx| init([Source::scanned(NOTE, scan)], cx));
        cx.run_until_parked();
        assert_eq!(titles(cx), ["Groceries"]);

        // A source that is still being scanned is not scanned again.
        cx.update(|cx| {
            refresh(cx);
            refresh(cx);
        });
        cx.run_until_parked();
        assert_eq!(scans.load(Ordering::SeqCst), 2);
        assert_eq!(titles(cx), ["Groceries", "Ideas"]);
    }

    #[gpui_kit::test]
    fn a_rescan_that_finds_nothing_new_leaves_the_catalog_alone(cx: &mut TestAppContext) {
        let changes = cx.update(|cx| {
            init(
                [Source::scanned(NOTE, || vec![item(NOTE, "Groceries")])],
                cx,
            );
            count_changes(cx)
        });
        cx.run_until_parked();
        assert_eq!(changes.load(Ordering::SeqCst), 1);

        // An open launcher would rank and draw the same list again.
        cx.update(refresh);
        cx.run_until_parked();
        assert_eq!(changes.load(Ordering::SeqCst), 1);
    }

    #[gpui_kit::test]
    fn a_first_scan_that_finds_nothing_still_tells_observers(cx: &mut TestAppContext) {
        let changes = cx.update(|cx| {
            init([Source::scanned(NOTE, Vec::new)], cx);
            count_changes(cx)
        });
        cx.run_until_parked();
        // An open launcher stops saying it is loading.
        assert_eq!(changes.load(Ordering::SeqCst), 1);
        assert!(!cx.update(|cx| cx.global::<Catalog>().is_loading()));
    }

    #[gpui_kit::test]
    fn an_item_of_another_sources_kind_is_left_out(cx: &mut TestAppContext) {
        cx.update(|cx| {
            init(
                [
                    Source::scanned(NOTE, || vec![item(NOTE, "Ideas"), item(BOOKMARK, "Stray")]),
                    Source::fixed(BOOKMARK, [item(BOOKMARK, "Rust"), item(NOTE, "Stray")]),
                ],
                cx,
            );
        });
        cx.run_until_parked();
        assert_eq!(titles(cx), ["Ideas", "Rust"]);

        // Kept, it would be listed once more by every scan: the catalog
        // replaces a source's items by their kind.
        let changes = cx.update(|cx| {
            refresh(cx);
            count_changes(cx)
        });
        cx.run_until_parked();
        assert_eq!(titles(cx), ["Ideas", "Rust"]);
        assert_eq!(changes.load(Ordering::SeqCst), 0);
    }

    #[gpui_kit::test]
    #[should_panic(expected = "two sources list the kind")]
    fn two_sources_cannot_list_one_kind(cx: &mut TestAppContext) {
        cx.update(|cx| {
            init(
                [
                    Source::scanned(NOTE, Vec::new),
                    Source::fixed(NOTE, [item(NOTE, "Ideas")]),
                ],
                cx,
            );
        });
    }
}

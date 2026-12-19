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
    /// Whether [`refresh`] scans it again, and not only [`rescan`].
    on_refresh: bool,
    is_running: bool,
    /// Whether a [`rescan`] was asked for while it was being scanned: that
    /// scan may have read the items before they changed, so another follows.
    is_stale: bool,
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
            Items::Scanned { scan, on_refresh } => {
                catalog.unscanned.push(source.kind);
                scanned.push(ScannedSource {
                    kind: source.kind,
                    scan,
                    on_refresh,
                    is_running: false,
                    is_stale: false,
                });
            }
        }
    }
    for (kind, items) in fixed {
        catalog.set_items(kind, items);
    }
    let unscanned = catalog.unscanned.clone();
    cx.set_global(catalog);
    cx.set_global(Scans(scanned));
    for kind in unscanned {
        start_scan(kind, cx);
    }
}

/// Rescans the sources in the background, so what came or went since the
/// last scan shows up, such as an app installed or removed. A source that is
/// still being scanned is left to finish, and one that is
/// [scanned on request](Source::scanned_on_request) is left as it is.
pub fn refresh(cx: &mut App) {
    let idle: Vec<ItemKind> = cx
        .global::<Scans>()
        .0
        .iter()
        .filter(|source| source.on_refresh && !source.is_running)
        .map(|source| source.kind)
        .collect();
    for kind in idle {
        start_scan(kind, cx);
    }
}

/// Rescans the one source that lists `kind`, in the background, leaving the
/// others alone: for whoever lists those items to call when it knows they
/// changed. Asked while that source is being scanned, it scans once more
/// after, since the scan under way may have read the items before the change.
///
/// Does nothing when no scanned source lists `kind`, which is not for the
/// caller to know: the app says what the launcher lists, and may leave a
/// source out, or list its items once as a fixed one.
pub fn rescan(kind: ItemKind, cx: &mut App) {
    // Not there either when the app never set the catalog up, as in the
    // tests of a crate that only offers a source.
    if !cx.has_global::<Scans>() {
        return;
    }
    let source = cx
        .global_mut::<Scans>()
        .0
        .iter_mut()
        .find(|source| source.kind == kind);
    let Some(source) = source else {
        tracing::debug!(
            "not rescanning the kind {}: no scanned source lists it",
            kind.as_str()
        );
        return;
    };
    if source.is_running {
        source.is_stale = true;
        return;
    }
    start_scan(kind, cx);
}

/// Scans the source that lists `kind` in the background, and lists what it
/// found once it is done.
fn start_scan(kind: ItemKind, cx: &mut App) {
    let Some(source) = cx
        .global_mut::<Scans>()
        .0
        .iter_mut()
        .find(|source| source.kind == kind)
    else {
        return;
    };
    source.is_running = true;
    let scan = source.scan.clone();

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
            let mut is_stale = false;
            for source in &mut cx.global_mut::<Scans>().0 {
                if source.kind == kind {
                    source.is_running = false;
                    is_stale = std::mem::take(&mut source.is_stale);
                }
            }
            if is_stale {
                start_scan(kind, cx);
            }
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use gpui_kit::assets::IconName;
    use gpui_kit::{App, TestAppContext, Window};

    use super::{Catalog, init, refresh, rescan};
    use crate::{COMMAND, Command, ItemAction, ItemKind, Page, SearchItem, Source};

    // Kinds `search` knows nothing of, as another crate would declare them.
    const BOOKMARK: ItemKind = ItemKind::new("bookmark", "Bookmark", "Bookmarks", IconName::Star);
    const NOTE: ItemKind = ItemKind::new("note", "Note", "Notes", IconName::File);

    #[derive(PartialEq, Eq)]
    struct Open;

    impl ItemAction for Open {
        fn perform(&self, _: &mut Window, _: &mut App) -> anyhow::Result<Option<Page>> {
            Ok(None)
        }
    }

    fn item(kind: ItemKind, title: &str) -> SearchItem {
        SearchItem::new(kind, title, title.to_owned().into(), None, &[], Open)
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
        let command = Command::new("sync", "Sync", IconName::Settings, |_| Ok(()));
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
    fn an_item_with_the_id_of_another_is_left_out(cx: &mut TestAppContext) {
        // Opening the second would open the first: the launcher opens an
        // item by its id.
        let renamed = || SearchItem::new(NOTE, "Ideas", "Plans".into(), None, &[], Open);
        cx.update(|cx| {
            init(
                [
                    Source::scanned(NOTE, move || {
                        vec![item(NOTE, "Ideas"), renamed(), item(NOTE, "Groceries")]
                    }),
                    Source::fixed(BOOKMARK, [item(BOOKMARK, "Rust"), item(BOOKMARK, "Rust")]),
                ],
                cx,
            );
        });
        cx.run_until_parked();
        assert_eq!(titles(cx), ["Ideas", "Groceries", "Rust"]);
    }

    /// A source of `kind` that lists `title`, and counts its scans.
    fn counted(kind: ItemKind, title: &'static str) -> (Source, Arc<AtomicUsize>) {
        let scans = Arc::new(AtomicUsize::new(0));
        let counted = scans.clone();
        let source = Source::scanned(kind, move || {
            counted.fetch_add(1, Ordering::SeqCst);
            vec![item(kind, title)]
        });
        (source, scans)
    }

    #[gpui_kit::test]
    fn a_rescan_reads_one_source_and_leaves_the_others(cx: &mut TestAppContext) {
        let (notes, note_scans) = counted(NOTE, "Ideas");
        let (bookmarks, bookmark_scans) = counted(BOOKMARK, "Rust");
        cx.update(|cx| init([notes, bookmarks], cx));
        cx.run_until_parked();

        cx.update(|cx| rescan(NOTE, cx));
        cx.run_until_parked();
        assert_eq!(note_scans.load(Ordering::SeqCst), 2);
        assert_eq!(bookmark_scans.load(Ordering::SeqCst), 1);
    }

    #[gpui_kit::test]
    fn a_source_scanned_on_request_is_left_alone_by_a_refresh(cx: &mut TestAppContext) {
        let scans = Arc::new(AtomicUsize::new(0));
        let scan = {
            let scans = scans.clone();
            move || match scans.fetch_add(1, Ordering::SeqCst) {
                0 => vec![item(NOTE, "Groceries")],
                _ => vec![item(NOTE, "Groceries"), item(NOTE, "Ideas")],
            }
        };
        cx.update(|cx| init([Source::scanned_on_request(NOTE, scan)], cx));
        cx.run_until_parked();
        // Scanned when Hermit starts, like any other.
        assert_eq!(titles(cx), ["Groceries"]);
        assert!(!cx.update(|cx| cx.global::<Catalog>().is_loading()));

        cx.update(refresh);
        cx.run_until_parked();
        assert_eq!(scans.load(Ordering::SeqCst), 1);
        assert_eq!(titles(cx), ["Groceries"]);

        cx.update(|cx| rescan(NOTE, cx));
        cx.run_until_parked();
        assert_eq!(scans.load(Ordering::SeqCst), 2);
        assert_eq!(titles(cx), ["Groceries", "Ideas"]);
    }

    #[gpui_kit::test]
    fn a_rescan_of_a_kind_no_source_scans_does_nothing(cx: &mut TestAppContext) {
        // Whoever lists the items cannot know: the app may have left its
        // source out, or not have set the catalog up at all.
        cx.update(|cx| rescan(NOTE, cx));

        let (bookmarks, bookmark_scans) = counted(BOOKMARK, "Rust");
        cx.update(|cx| {
            init([bookmarks, Source::fixed(NOTE, [item(NOTE, "Ideas")])], cx);
        });
        cx.run_until_parked();
        cx.update(|cx| {
            rescan(NOTE, cx);
            rescan(COMMAND, cx);
        });
        cx.run_until_parked();
        assert_eq!(titles(cx), ["Rust", "Ideas"]);
        assert_eq!(bookmark_scans.load(Ordering::SeqCst), 1);
    }

    #[gpui_kit::test]
    fn a_rescan_asked_for_during_a_scan_scans_once_more(cx: &mut TestAppContext) {
        let (notes, scans) = counted(NOTE, "Ideas");
        cx.update(|cx| {
            init([notes], cx);
            // The first scan is under way, and may have read the notes
            // before they changed. However often it is asked, one more scan
            // is enough: it reads them as they are after every change.
            rescan(NOTE, cx);
            rescan(NOTE, cx);
        });
        cx.run_until_parked();
        assert_eq!(scans.load(Ordering::SeqCst), 2);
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

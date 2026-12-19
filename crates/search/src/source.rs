//! Where the catalog's items come from.

use std::collections::HashSet;
use std::sync::Arc;

use crate::{ItemKind, SearchItem};

/// Reads a source's items anew.
pub(crate) type Scan = Arc<dyn Fn() -> Vec<SearchItem> + Send + Sync>;

/// Somewhere items come from, such as the installed applications. Each
/// source lists the items of one kind, and no other source lists that kind.
///
/// The app hands every source to [`init`](crate::init), in the order the
/// launcher lists their sections.
pub struct Source {
    pub(crate) kind: ItemKind,
    pub(crate) items: Items,
}

pub(crate) enum Items {
    Fixed(Vec<Arc<SearchItem>>),
    Scanned {
        scan: Scan,
        /// Whether [`refresh`](crate::refresh) scans the source again, and
        /// not only [`rescan`](crate::rescan).
        on_refresh: bool,
    },
}

impl Source {
    /// Items that stay the same while Hermit runs, so they are listed once.
    pub fn fixed(kind: ItemKind, items: impl IntoIterator<Item = SearchItem>) -> Self {
        Self {
            kind,
            items: Items::Fixed(listed(kind, items)),
        }
    }

    /// Items that come and go while Hermit runs, without Hermit being told.
    /// `scan` reads them all, in the order to list them: when Hermit starts,
    /// again on every [`refresh`](crate::refresh), which is each time the
    /// launcher opens, and when [`rescan`](crate::rescan) asks for its kind.
    /// It runs on a background thread, so it may block on the file system.
    pub fn scanned(
        kind: ItemKind,
        scan: impl Fn() -> Vec<SearchItem> + Send + Sync + 'static,
    ) -> Self {
        Self {
            kind,
            items: Items::Scanned {
                scan: Arc::new(scan),
                on_refresh: true,
            },
        }
    }

    /// Items that come and go while Hermit runs, which whoever lists them
    /// knows of, or which take too long to read each time the launcher
    /// opens. `scan` reads them as for [`scanned`](Self::scanned), but only
    /// when Hermit starts and when [`rescan`](crate::rescan) asks for its
    /// kind: a [`refresh`](crate::refresh) leaves them as they are.
    pub fn scanned_on_request(
        kind: ItemKind,
        scan: impl Fn() -> Vec<SearchItem> + Send + Sync + 'static,
    ) -> Self {
        Self {
            kind,
            items: Items::Scanned {
                scan: Arc::new(scan),
                on_refresh: false,
            },
        }
    }
}

/// What a source of `kind` listed, as the catalog holds it, without the
/// items that are the source's mistake:
///
/// - An item of another kind. The catalog replaces a source's items by their
///   kind, so it would never be replaced, and each scan would list it once
///   more.
/// - An item with the id of one listed before it. The launcher opens an item
///   by its id, so choosing the second would open the first, and both would
///   share one history of use.
pub(crate) fn listed(
    kind: ItemKind,
    items: impl IntoIterator<Item = SearchItem>,
) -> Vec<Arc<SearchItem>> {
    let mut strays = 0_usize;
    let mut duplicates = 0_usize;
    let mut ids = HashSet::new();
    let items = items
        .into_iter()
        .filter(|item| {
            if item.kind() != kind {
                strays += 1;
                return false;
            }
            if !ids.insert(item.id().clone()) {
                duplicates += 1;
                return false;
            }
            true
        })
        .map(Arc::new)
        .collect();
    if strays > 0 {
        tracing::error!(
            "left out {strays} items the source of kind {} listed under another kind",
            kind.as_str()
        );
    }
    // Only how many: an id may be a path, with the user's name in it.
    if duplicates > 0 {
        tracing::error!(
            "left out {duplicates} items the source of kind {} listed under an id it had used",
            kind.as_str()
        );
    }
    items
}

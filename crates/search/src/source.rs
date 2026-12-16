//! Where the catalog's items come from.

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
    Scanned(Scan),
}

impl Source {
    /// Items that stay the same while Hermit runs, so they are listed once.
    pub fn fixed(kind: ItemKind, items: impl IntoIterator<Item = SearchItem>) -> Self {
        Self {
            kind,
            items: Items::Fixed(items.into_iter().map(Arc::new).collect()),
        }
    }

    /// Items that come and go while Hermit runs. `scan` reads them all, in
    /// the order to list them: when Hermit starts, and again on every
    /// [`refresh`](crate::refresh). It runs on a background thread, so it may
    /// block on the file system.
    pub fn scanned(
        kind: ItemKind,
        scan: impl Fn() -> Vec<SearchItem> + Send + Sync + 'static,
    ) -> Self {
        Self {
            kind,
            items: Items::Scanned(Arc::new(scan)),
        }
    }
}

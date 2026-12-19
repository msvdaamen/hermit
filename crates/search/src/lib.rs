//! What the launcher searches: a catalog of the items every source lists
//! (the app says which: applications and Hermit's own commands today), the
//! history of what the user opened, the ranking that orders them for a
//! query, and the row that shows one.
//!
//! This crate knows no source by name, and depends on none. A crate with
//! items for the launcher depends on this one: it declares the [`ItemKind`]
//! of its items, builds them as [`SearchItem`]s with the [`ItemAction`] that
//! opens each, and offers them as a [`Source`], which the app hands to
//! [`init`]. When it knows its items changed, it asks for a [`rescan`] of
//! their kind. Opening an item may show a [`Page`] in the launcher, which
//! tells the launcher when it is done with a [`PageEvent`].

mod catalog;
mod command;
mod item;
mod page;
mod ranking;
mod result_row;
mod source;
pub mod usage;

pub use catalog::{Catalog, refresh, rescan};
pub use command::{COMMAND, Command};
pub use item::{ItemAction, ItemId, ItemKind, SearchItem};
pub use page::{Page, PageEvent};
pub use ranking::{MatchText, Ranker};
pub use result_row::ResultRow;
pub use source::Source;

use gpui_kit::App;

/// Loads the usage history, lists what each of `sources` holds, in the order
/// they are given, and starts scanning those that are scanned.
pub fn init(sources: impl IntoIterator<Item = Source>, cx: &mut App) {
    usage::init(usage::file(), cx);
    catalog::init(sources, cx);
}

/// Like [`init`], with the usage history kept in memory instead of in the
/// user's file.
#[cfg(any(test, feature = "test-support"))]
pub fn init_for_test(sources: impl IntoIterator<Item = Source>, cx: &mut App) {
    usage::init(None, cx);
    catalog::init(sources, cx);
}

//! What the launcher searches: a catalog of the items every source lists
//! (the app says which: applications and Hermit's own commands today), the
//! history of what the user opened, the ranking that orders them for a
//! query, and the row that shows one.
//!
//! This crate knows no source by name. A source declares the [`ItemKind`] of
//! its items, builds them as [`SearchItem`]s with the [`ItemAction`] that
//! opens each, and is handed to [`init`] as a [`Source`].

mod catalog;
mod command;
mod item;
mod ranking;
mod result_row;
mod source;
pub mod usage;

pub use catalog::{Catalog, refresh};
pub use command::{COMMAND, Command};
pub use item::{ItemAction, ItemId, ItemKind, SearchItem};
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

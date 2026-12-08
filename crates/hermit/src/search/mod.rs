//! What the launcher searches: a catalog of items from every source
//! (applications today; commands, settings and shortcuts later), the history
//! of what the user opened, and the ranking that orders them for a query.

mod catalog;
mod item;
mod ranking;
pub mod usage;

pub use catalog::{Catalog, refresh};
#[cfg(test)]
pub use item::ItemAction;
pub use item::{ItemId, ItemKind, SearchItem};
pub use ranking::{MatchText, Ranker};

use gpui_kit::App;

/// Loads the usage history and starts scanning for items.
pub fn init(cx: &mut App) {
    usage::init(usage::file(), cx);
    catalog::init(cx);
}

//! What the launcher searches: a catalog of items from every source
//! (applications and Hermit's own commands today; settings and shortcuts
//! later), the history of what the user opened, the ranking that orders
//! them for a query, and the row that shows one.

mod catalog;
mod command;
mod item;
mod ranking;
mod result_row;
pub mod usage;

pub use catalog::{Catalog, refresh};
pub use command::Command;
pub use item::{ItemAction, ItemId, ItemKind, SearchItem};
pub use ranking::{MatchText, Ranker};
pub use result_row::ResultRow;

use gpui_kit::App;

/// Loads the usage history, lists `commands` beside the applications, and
/// starts scanning for those.
pub fn init(commands: impl IntoIterator<Item = Command>, cx: &mut App) {
    usage::init(usage::file(), cx);
    catalog::init(commands, cx);
}

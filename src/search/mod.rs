//! What the launcher searches: a catalog of items from every source
//! (applications today; commands, settings and shortcuts later), the history
//! of what the user opened, and the ranking that orders them for a query.
//! [`result_provider`] lists them in the launcher.

mod catalog;
mod item;
mod item_content;
mod provider;
mod ranking;
pub mod usage;

use std::rc::Rc;

pub use catalog::{Catalog, refresh};
#[cfg(test)]
pub use item::ItemAction;
pub use item::{ItemId, ItemKind, SearchItem};
use ranking::{MatchText, Ranker};

use gpui_kit::App;

use crate::results::ResultProvider;

/// Loads the usage history and starts scanning for items.
pub fn init(cx: &mut App) {
    usage::init(usage::file(), cx);
    catalog::init(cx);
}

/// Lists the catalog's items in the launcher: every item until the user
/// types, then the ones that match.
pub fn result_provider() -> Rc<dyn ResultProvider> {
    Rc::new(provider::CatalogProvider::new())
}

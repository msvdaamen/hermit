//! What the launcher searches: a catalog of items from every source
//! (applications and Hermit's own commands today; settings and shortcuts
//! later), the history of what the user opened, and the ranking that orders
//! them for a query. [`result_provider`] lists them in the launcher.

pub mod apps;
mod catalog;
mod command;
mod crisp_image;
mod item;
mod item_content;
mod provider;
mod ranking;
pub mod usage;

use std::rc::Rc;

use gpui_kit::App;

use hermit_launcher::results::ResultProvider;

pub use catalog::Catalog;
pub use command::Command;
pub use item::{ItemAction, ItemId, ItemKind, SearchItem};
use ranking::{MatchText, Ranker};

/// Loads the usage history, lists `commands` beside the applications, and
/// starts scanning for those.
pub fn init(commands: impl IntoIterator<Item = Command>, cx: &mut App) {
    usage::init(usage::file(), cx);
    catalog::init(commands, cx);
}

/// Lists the catalog's items in the launcher: every item until the user
/// types, then the ones that match.
pub fn result_provider() -> Rc<dyn ResultProvider> {
    Rc::new(provider::CatalogProvider::new())
}

//! What the launcher searches: a catalog of items from every source
//! (applications today; commands, settings and shortcuts later), and the
//! fuzzy ranking that orders them for a query.

mod catalog;
mod item;
mod ranking;

pub use catalog::{Catalog, init, refresh};
#[cfg(test)]
pub use item::ItemAction;
pub use item::{ItemId, ItemKind, SearchItem};
pub use ranking::{MatchText, Ranker};

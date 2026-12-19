//! One thing the launcher can find and open.

use std::any::Any;

use gpui_kit::assets::IconName;
use gpui_kit::{App, ElementId, SharedString, Window};
use serde::{Deserialize, Serialize};

use hermit_icons::IconSet;

use crate::command::COMMAND;
use crate::{Command, Page};

/// What sort of thing an item is. Each kind is a section of the launcher's
/// list, and a [`Source`](crate::Source) in the [`Catalog`](crate::Catalog).
///
/// Whoever lists the items of a kind declares it, as a constant: see
/// [`COMMAND`].
#[derive(Clone, Copy, Debug)]
pub struct ItemKind {
    id: &'static str,
    label: &'static str,
    section_title: &'static str,
    fallback_icon: IconName,
}

impl ItemKind {
    /// `id` names the kind in telemetry and in item ids, such as
    /// `"application"`. Keep it across releases: what the user opened is
    /// remembered by it. `label` names one item of the kind ("Application"),
    /// `section_title` all of them ("Applications"), and `fallback_icon` is
    /// shown for an item without an icon of its own.
    pub const fn new(
        id: &'static str,
        label: &'static str,
        section_title: &'static str,
        fallback_icon: IconName,
    ) -> Self {
        Self {
            id,
            label,
            section_title,
            fallback_icon,
        }
    }

    /// The kind in telemetry and item ids.
    pub fn as_str(self) -> &'static str {
        self.id
    }

    /// Names one item of this kind, next to it in mixed results.
    pub fn label(self) -> &'static str {
        self.label
    }

    /// Titles the section that lists every item of this kind.
    pub fn section_title(self) -> &'static str {
        self.section_title
    }

    /// Shown when an item has no icon of its own, or it fails to load.
    pub fn fallback_icon(self) -> IconName {
        self.fallback_icon
    }
}

/// Kinds are the same when their ids are.
impl PartialEq for ItemKind {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for ItemKind {}

/// Identifies an item across rescans and restarts, so a selection survives
/// them, and so does what the user [opened](crate::usage).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ItemId(SharedString);

impl ItemId {
    /// `key` identifies the item among those of its kind. Of two items a
    /// source lists under one key, the launcher lists only the first.
    pub fn new(kind: ItemKind, key: &str) -> Self {
        Self(format!("{}:{key}", kind.as_str()).into())
    }
}

impl From<&ItemId> for ElementId {
    fn from(id: &ItemId) -> Self {
        ElementId::Name(id.0.clone())
    }
}

/// What opening an item does.
///
/// An item takes an action that is `Eq` too, so a rescan can tell an item
/// that opens something else from one that did not change.
pub trait ItemAction: Send + Sync + 'static {
    /// Opens the item from the launcher's `window`. Returns the page to show
    /// there, if it has one; otherwise the launcher is done, and closes.
    ///
    /// An error says why the item could not be opened, in words for the
    /// user: the launcher stays open and shows it, and the open does not
    /// count towards the item's history of use.
    fn perform(&self, window: &mut Window, cx: &mut App) -> anyhow::Result<Option<Page>>;
}

/// An [`ItemAction`] that compares with one of any type, for [`SearchItem`]
/// to hold without naming the type.
trait DynAction: ItemAction {
    fn as_any(&self) -> &dyn Any;

    fn equals(&self, other: &dyn DynAction) -> bool;
}

impl<T: ItemAction + Eq> DynAction for T {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn equals(&self, other: &dyn DynAction) -> bool {
        other
            .as_any()
            .downcast_ref::<T>()
            .is_some_and(|other| self == other)
    }
}

/// An item's action. Two are the same when they are of one type and equal.
struct Action(Box<dyn DynAction>);

impl PartialEq for Action {
    fn eq(&self, other: &Self) -> bool {
        self.0.equals(&*other.0)
    }
}

impl Eq for Action {}

/// One entry in the launcher's list.
#[derive(PartialEq, Eq)]
pub struct SearchItem {
    id: ItemId,
    kind: ItemKind,
    title: SharedString,
    subtitle: Option<SharedString>,
    icon: Option<IconSet>,
    /// Shown when there is no icon, or it fails to load.
    symbol: IconName,
    /// The title followed by every other word the item is found by.
    match_text: SharedString,
    action: Action,
}

impl SearchItem {
    /// `key` identifies the item among those of its kind, and makes its
    /// [`ItemId`] with the kind: see [`ItemId::new`]. `terms` are other
    /// words the item should be found by, such as keywords.
    pub fn new(
        kind: ItemKind,
        key: &str,
        title: SharedString,
        subtitle: Option<SharedString>,
        terms: &[SharedString],
        action: impl ItemAction + Eq,
    ) -> Self {
        let match_text = std::iter::once(&title)
            .chain(&subtitle)
            .chain(terms)
            .map(SharedString::as_ref)
            .collect::<Vec<_>>()
            .join(" ")
            .into();
        Self {
            id: ItemId::new(kind, key),
            kind,
            title,
            subtitle,
            icon: None,
            symbol: kind.fallback_icon(),
            match_text,
            action: Action(Box::new(action)),
        }
    }

    pub fn from_command(command: Command) -> Self {
        let keywords: Vec<SharedString> =
            command.keywords().iter().copied().map(Into::into).collect();
        Self::new(
            COMMAND,
            command.id(),
            command.title().into(),
            None,
            &keywords,
            command,
        )
        .with_symbol(command.icon())
    }

    /// An icon to show instead of the kind's.
    pub fn with_icon(mut self, icon: Option<IconSet>) -> Self {
        self.icon = icon;
        self
    }

    /// A symbol to show instead of the kind's when there is no icon.
    pub fn with_symbol(mut self, symbol: IconName) -> Self {
        self.symbol = symbol;
        self
    }

    pub fn id(&self) -> &ItemId {
        &self.id
    }

    pub fn kind(&self) -> ItemKind {
        self.kind
    }

    pub fn title(&self) -> &SharedString {
        &self.title
    }

    /// Secondary text shown after the title, such as "Web Browser".
    pub fn subtitle(&self) -> Option<&SharedString> {
        self.subtitle.as_ref()
    }

    pub fn icon(&self) -> Option<&IconSet> {
        self.icon.as_ref()
    }

    /// Shown when there is no [`icon`](Self::icon), or it fails to load.
    pub fn symbol(&self) -> IconName {
        self.symbol
    }

    /// The title and every other word the item is found by, space separated.
    pub fn match_text(&self) -> &str {
        &self.match_text
    }

    pub fn action(&self) -> &dyn ItemAction {
        &*self.action.0
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::assets::IconName;
    use gpui_kit::{App, Window};

    use super::{ItemAction, ItemId, ItemKind, SearchItem};
    use crate::{Command, Page};

    const NOTE: ItemKind = ItemKind::new("note", "Note", "Notes", IconName::File);

    #[derive(PartialEq, Eq)]
    struct OpenNote(u32);

    impl ItemAction for OpenNote {
        fn perform(&self, _: &mut Window, _: &mut App) -> anyhow::Result<Option<Page>> {
            Ok(None)
        }
    }

    #[derive(PartialEq, Eq)]
    struct DeleteNote(u32);

    impl ItemAction for DeleteNote {
        fn perform(&self, _: &mut Window, _: &mut App) -> anyhow::Result<Option<Page>> {
            Ok(None)
        }
    }

    fn note(action: impl ItemAction + Eq) -> SearchItem {
        SearchItem::new(NOTE, "groceries", "Groceries".into(), None, &[], action)
    }

    #[test]
    fn an_id_is_the_kinds_id_and_the_items_key() {
        // The usage history is kept by these strings: changing one forgets
        // what the user opened.
        let id = serde_json::to_string(&ItemId::new(NOTE, "groceries")).unwrap();
        assert_eq!(id, r#""note:groceries""#);
        // An item's id is of its own kind, so no two kinds share one.
        assert_eq!(note(OpenNote(1)).id(), &ItemId::new(NOTE, "groceries"));

        let command = Command::new("open_settings", "Settings", IconName::Settings, |_| Ok(()));
        let id = serde_json::to_string(SearchItem::from_command(command).id()).unwrap();
        assert_eq!(id, r#""command:open_settings""#);
    }

    #[test]
    fn kinds_are_the_same_when_their_ids_are() {
        let renamed = ItemKind::new("note", "Memo", "Memos", IconName::Settings);
        assert_eq!(NOTE, renamed);
        assert_ne!(NOTE, crate::COMMAND);
    }

    #[test]
    fn items_compare_by_what_opening_them_does() {
        assert!(note(OpenNote(1)) == note(OpenNote(1)));
        assert!(note(OpenNote(1)) != note(OpenNote(2)));
        // Another type of action is another action, even holding the same.
        assert!(note(OpenNote(1)) != note(DeleteNote(1)));
    }
}

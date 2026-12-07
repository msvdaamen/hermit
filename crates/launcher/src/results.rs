//! What the launcher lists, and how a feature adds to it.
//!
//! A feature implements [`ResultProvider`]: for each query it returns
//! [`ResultSection`]s of [`ResultEntry`]s, and each entry brings what its row
//! shows and what confirming it does. The launcher owns the rest: the list,
//! the selection, the keyboard, each row's selected and hovered look, and
//! closing once an entry is confirmed.
//!
//! The app gives the launcher its providers, in the order their sections
//! are listed. The launcher knows none of them: it knows only this module,
//! which is also all a feature needs of the launcher.

use std::rc::Rc;

use gpui_kit::{AnyElement, App, ElementId, Rems, SharedString, Subscription, Window};

/// The height of an entry's row unless it asks for
/// [another](ResultEntry::with_height).
pub const ENTRY_HEIGHT: Rems = Rems(2.5);

/// A feature's results for the launcher, such as the apps that match a query,
/// or the answer to a calculation.
pub trait ResultProvider {
    /// What to list for `query`, in order. Called on every change to the
    /// query, so it must be fast: start slow work in the background and
    /// report its results through [`observe`](Self::observe).
    fn sections(&self, query: &str, cx: &mut App) -> Vec<ResultSection>;

    /// Calls `on_change` whenever [`sections`](Self::sections) may answer the
    /// same query differently, for as long as the subscription is kept. The
    /// launcher then lists the sections again, keeping the selection.
    ///
    /// The default is for results that depend on nothing but the query.
    fn observe(&self, _on_change: Box<dyn FnMut(&mut App)>, _cx: &mut App) -> Option<Subscription> {
        None
    }

    /// Brings the results up to date with the world, such as apps installed
    /// since. Called each time the launcher opens, so it must not block:
    /// report what it finds through [`observe`](Self::observe).
    fn refresh(&self, _cx: &mut App) {}

    /// What to say in place of the list when no provider lists anything for
    /// `query`, if this one knows why: say, that it is still loading. The
    /// first provider with something to say is heard; when none has, the
    /// launcher says that nothing matches.
    fn empty_message(&self, _query: &str, _cx: &App) -> Option<SharedString> {
        None
    }
}

/// Entries listed together under a title.
pub struct ResultSection {
    title: SharedString,
    entries: Vec<ResultEntry>,
}

impl ResultSection {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            entries: Vec::new(),
        }
    }

    /// Adds an entry below those already added.
    pub fn entry(mut self, entry: ResultEntry) -> Self {
        self.entries.push(entry);
        self
    }

    /// Adds entries below those already added.
    pub fn entries(mut self, entries: impl IntoIterator<Item = ResultEntry>) -> Self {
        self.entries.extend(entries);
        self
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The title and the entries, in order.
    pub fn into_parts(self) -> (SharedString, Vec<ResultEntry>) {
        (self.title, self.entries)
    }
}

/// Identifies an entry among every provider's, for as long as it stands for
/// the same thing: the selection follows it when the list is rebuilt. Start
/// it with the provider's name, as in `calculator:answer`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ResultId(SharedString);

impl ResultId {
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self(id.into())
    }
}

impl From<&ResultId> for ElementId {
    fn from(id: &ResultId) -> Self {
        ElementId::Name(id.0.clone())
    }
}

/// What confirming an entry did. The launcher closes, and records this as
/// the reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confirmed {
    /// Something was opened or run.
    Opened,
    /// Something was copied to the clipboard.
    Copied,
}

type ContentRenderer = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;
type ConfirmHandler = Rc<dyn Fn(&mut App) -> anyhow::Result<Confirmed>>;

/// One row of the launcher's list that can be selected and confirmed.
#[derive(Clone)]
pub struct ResultEntry {
    id: ResultId,
    label: SharedString,
    height: Rems,
    content: ContentRenderer,
    on_confirm: ConfirmHandler,
}

impl ResultEntry {
    /// An entry whose row shows what `content` renders, filling the row. The
    /// launcher draws the row's background, so the content draws none; it
    /// handles no clicks and takes no focus either.
    ///
    /// `content` runs each time the row is drawn, so it only builds elements.
    /// `label` names the entry for assistive technology.
    ///
    /// Until [`on_confirm`](Self::on_confirm) says otherwise, confirming the
    /// entry closes the launcher and does nothing else.
    pub fn new(
        id: ResultId,
        label: impl Into<SharedString>,
        content: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        Self {
            id,
            label: label.into(),
            height: ENTRY_HEIGHT,
            content: Rc::new(content),
            on_confirm: Rc::new(|_| Ok(Confirmed::Opened)),
        }
    }

    /// A row of another height than [`ENTRY_HEIGHT`].
    pub fn with_height(mut self, height: Rems) -> Self {
        self.height = height;
        self
    }

    /// What Enter or a click on the entry does. The launcher closes when it
    /// succeeds. When it fails the launcher stays open and shows the error,
    /// chain and all, so word it for the user: "Could not open “Files”". The
    /// launcher does not log the error; that is left to the provider, which
    /// knows what is safe to record.
    pub fn on_confirm(
        mut self,
        on_confirm: impl Fn(&mut App) -> anyhow::Result<Confirmed> + 'static,
    ) -> Self {
        self.on_confirm = Rc::new(on_confirm);
        self
    }

    pub fn id(&self) -> &ResultId {
        &self.id
    }

    pub fn label(&self) -> &SharedString {
        &self.label
    }

    pub fn height(&self) -> Rems {
        self.height
    }

    /// The row's content, for this frame.
    pub fn render_content(&self, window: &mut Window, cx: &mut App) -> AnyElement {
        (self.content)(window, cx)
    }

    /// Does what the entry is for.
    pub fn confirm(&self, cx: &mut App) -> anyhow::Result<Confirmed> {
        (self.on_confirm)(cx)
    }
}

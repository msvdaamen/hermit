//! One thing the launcher can find and open.

use gpui_kit::assets::IconName;
use gpui_kit::{AnyView, App, ElementId, SharedString, Window};
use serde::{Deserialize, Serialize};

use hermit_apps::{Application, Launch};
use hermit_icons::IconSet;

use crate::Command;

/// What sort of thing an item is. Each kind is a section of the launcher's
/// list, and a source in the [`Catalog`](crate::Catalog).
///
/// Declared in the order the sections are listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ItemKind {
    Application,
    Command,
}

impl ItemKind {
    /// The kind in telemetry and item ids.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Application => "application",
            Self::Command => "command",
        }
    }

    /// Names one item of this kind, next to it in mixed results.
    pub fn label(self) -> &'static str {
        match self {
            Self::Application => "Application",
            Self::Command => "Command",
        }
    }

    /// Titles the section that lists every item of this kind.
    pub fn section_title(self) -> &'static str {
        match self {
            Self::Application => "Applications",
            Self::Command => "Commands",
        }
    }

    /// Shown when an item has no icon of its own, or it fails to load.
    pub fn fallback_icon(self) -> IconName {
        match self {
            Self::Application => IconName::AppWindow,
            Self::Command => IconName::Settings,
        }
    }
}

/// Identifies an item across rescans and restarts, so a selection survives
/// them, and so does what the user [opened](crate::usage).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ItemId(SharedString);

impl ItemId {
    /// `key` identifies the item among those of its kind.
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
#[derive(PartialEq, Eq)]
pub enum ItemAction {
    OpenApplication(Launch),
    RunCommand(Command),
}

impl ItemAction {
    /// Opens the item from the launcher's `window`. Returns the page to show
    /// there, if it has one; otherwise the launcher is done.
    pub fn perform(&self, window: &mut Window, cx: &mut App) -> anyhow::Result<Option<AnyView>> {
        match self {
            Self::OpenApplication(launch) => launch.open().map(|()| None),
            Self::RunCommand(command) => Ok(command.run(window, cx)),
        }
    }
}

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
    action: ItemAction,
}

impl SearchItem {
    /// `terms` are other words the item should be found by, such as keywords.
    pub fn new(
        id: ItemId,
        kind: ItemKind,
        title: SharedString,
        subtitle: Option<SharedString>,
        terms: &[SharedString],
        action: ItemAction,
    ) -> Self {
        let match_text = std::iter::once(&title)
            .chain(&subtitle)
            .chain(terms)
            .map(SharedString::as_ref)
            .collect::<Vec<_>>()
            .join(" ")
            .into();
        Self {
            id,
            kind,
            title,
            subtitle,
            icon: None,
            symbol: kind.fallback_icon(),
            match_text,
            action,
        }
    }

    pub fn from_application(application: Application) -> Self {
        let id = ItemId::new(ItemKind::Application, application.id());
        let title = application.name().clone();
        let subtitle = application.description().cloned();
        let keywords = application.keywords().to_vec();
        let icon = application.icon().cloned();
        Self::new(
            id,
            ItemKind::Application,
            title,
            subtitle,
            &keywords,
            ItemAction::OpenApplication(application.into_launch()),
        )
        .with_icon(icon)
    }

    pub fn from_command(command: Command) -> Self {
        let keywords: Vec<SharedString> =
            command.keywords().iter().copied().map(Into::into).collect();
        Self::new(
            ItemId::new(ItemKind::Command, command.id()),
            ItemKind::Command,
            command.title().into(),
            None,
            &keywords,
            ItemAction::RunCommand(command),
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

    pub fn action(&self) -> &ItemAction {
        &self.action
    }
}

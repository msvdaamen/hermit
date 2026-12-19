//! Hermit's own commands, listed in the launcher beside what else it finds.

use gpui_kit::assets::IconName;
use gpui_kit::{App, Window};

use crate::{ItemAction, ItemKind, Page};

/// The kind of a [`Command`]'s item.
pub const COMMAND: ItemKind = ItemKind::new("command", "Command", "Commands", IconName::Settings);

/// Something Hermit itself does when its result is opened, such as showing
/// its settings. The app says which there are, and what running one does:
/// it lists each as an item, made with
/// [`SearchItem::from_command`](crate::SearchItem::from_command), in a
/// [`Source`](crate::Source).
#[derive(Clone, Copy, Debug)]
pub struct Command {
    id: &'static str,
    title: &'static str,
    keywords: &'static [&'static str],
    icon: IconName,
    effect: Effect,
}

/// What running a command does.
#[derive(Clone, Copy, Debug)]
enum Effect {
    Run(fn(&mut App) -> anyhow::Result<()>),
    OpenPage(fn(&mut Window, &mut App) -> anyhow::Result<Page>),
}

impl Command {
    /// A command that does its work and is done with the launcher, which
    /// closes. When `run` fails, the launcher stays open instead and shows
    /// the error, so word it for the user.
    ///
    /// `id` identifies the command among the others, whichever crate they
    /// come from: of two with one id, the launcher lists only the first.
    /// Keep it across releases: how often the user ran the command is
    /// remembered by it.
    pub const fn new(
        id: &'static str,
        title: &'static str,
        icon: IconName,
        run: fn(&mut App) -> anyhow::Result<()>,
    ) -> Self {
        Self::with_effect(id, title, icon, Effect::Run(run))
    }

    /// A command that shows a page in the launcher, under its title, in place
    /// of the search. `build` makes the [`Page`], and gives it keyboard
    /// focus.
    ///
    /// When there is no page to show, `build` fails: the launcher stays on
    /// the search and shows the error, so word it for the user. It cannot
    /// ask the launcher to go back or to close instead, because the launcher
    /// hears a page only once it has it.
    ///
    /// For `id`, see [`new`](Self::new).
    pub const fn page(
        id: &'static str,
        title: &'static str,
        icon: IconName,
        build: fn(&mut Window, &mut App) -> anyhow::Result<Page>,
    ) -> Self {
        Self::with_effect(id, title, icon, Effect::OpenPage(build))
    }

    const fn with_effect(
        id: &'static str,
        title: &'static str,
        icon: IconName,
        effect: Effect,
    ) -> Self {
        Self {
            id,
            title,
            keywords: &[],
            icon,
            effect,
        }
    }

    /// Other words the command should be found by.
    pub const fn with_keywords(mut self, keywords: &'static [&'static str]) -> Self {
        self.keywords = keywords;
        self
    }

    pub fn id(self) -> &'static str {
        self.id
    }

    pub fn title(self) -> &'static str {
        self.title
    }

    pub fn keywords(self) -> &'static [&'static str] {
        self.keywords
    }

    pub fn icon(self) -> IconName {
        self.icon
    }

    /// Runs the command in the launcher's `window`. Returns the page to show
    /// there, if it has one, or why the command could not do its work.
    pub fn run(self, window: &mut Window, cx: &mut App) -> anyhow::Result<Option<Page>> {
        match self.effect {
            Effect::Run(run) => run(cx).map(|()| None),
            Effect::OpenPage(build) => build(window, cx).map(Some),
        }
    }
}

/// Commands are the same when their ids are.
impl PartialEq for Command {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for Command {}

impl ItemAction for Command {
    fn perform(&self, window: &mut Window, cx: &mut App) -> anyhow::Result<Option<Page>> {
        self.run(window, cx)
    }
}

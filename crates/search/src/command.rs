//! Hermit's own commands, listed in the launcher beside what else it finds.

use gpui_kit::App;
use gpui_kit::assets::IconName;

use crate::{ItemAction, ItemKind};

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
    run: fn(&mut App),
}

impl Command {
    /// `id` identifies the command among the others. Keep it across
    /// releases: how often the user ran the command is remembered by it.
    pub const fn new(
        id: &'static str,
        title: &'static str,
        icon: IconName,
        run: fn(&mut App),
    ) -> Self {
        Self {
            id,
            title,
            keywords: &[],
            icon,
            run,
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

    pub fn run(self, cx: &mut App) {
        (self.run)(cx);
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
    fn perform(&self, cx: &mut App) -> anyhow::Result<()> {
        self.run(cx);
        Ok(())
    }
}

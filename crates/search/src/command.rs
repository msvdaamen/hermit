//! Hermit's own commands, listed in the launcher beside applications.

use gpui_kit::assets::IconName;
use gpui_kit::{AnyView, App, Window};

/// Something Hermit itself does when its result is opened, such as showing
/// its settings. The app says which there are, and what running one does:
/// see [`init`](crate::init).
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
    Run(fn(&mut App)),
    OpenPage(fn(&mut Window, &mut App) -> AnyView),
}

impl Command {
    /// A command that does its work and is done with the launcher.
    ///
    /// `id` identifies the command among the others. Keep it across
    /// releases: how often the user ran the command is remembered by it.
    pub const fn new(
        id: &'static str,
        title: &'static str,
        icon: IconName,
        run: fn(&mut App),
    ) -> Self {
        Self::with_effect(id, title, icon, Effect::Run(run))
    }

    /// A command that shows a page in the launcher, under its title, in place
    /// of the search. `build` makes the page, and gives it keyboard focus.
    ///
    /// For `id`, see [`new`](Self::new).
    pub const fn page(
        id: &'static str,
        title: &'static str,
        icon: IconName,
        build: fn(&mut Window, &mut App) -> AnyView,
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
    /// there, if it has one.
    pub fn run(self, window: &mut Window, cx: &mut App) -> Option<AnyView> {
        match self.effect {
            Effect::Run(run) => {
                run(cx);
                None
            }
            Effect::OpenPage(build) => Some(build(window, cx)),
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

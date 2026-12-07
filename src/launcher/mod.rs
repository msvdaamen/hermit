//! The launcher window: opened and closed by the global hotkey, it lists what
//! its [providers](ResultProvider) answer the query with as the user types,
//! and confirms the selected entry.
//!
//! The launcher knows nothing of what an entry is. Its provider says what the
//! row shows and what confirming it does: see [`crate::results`].

mod list;

use std::rc::Rc;
use std::time::Instant;

use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::base::{
    Scrollbar, ScrollbarMode, TestSupportExt as _, VirtualListScrollHandle, v_flex, v_virtual_list,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use self::list::{ResultList, Row, Selection};
use crate::components::{CommandInput, ResultRow, ResultSectionHeader};
use crate::results::{Confirmed, ENTRY_HEIGHT, ResultId, ResultProvider};
use crate::search::{self, Catalog};
use crate::telemetry::metrics;
use crate::theme::ActiveTheme;

actions!(
    launcher,
    [
        /// Clears the query, or closes the launcher when it is already empty.
        Dismiss,
        SelectNext,
        SelectPrevious,
        SelectNextPage,
        SelectPreviousPage,
        /// Does what the selected result is for, such as opening an app.
        Confirm,
    ]
);

const CONTEXT: &str = "Launcher";

/// The height of a section's header in the result list, in rems so it
/// follows the text size. Each entry says its own.
const HEADER_HEIGHT: Rems = Rems(2.);

/// What asked for the launcher. Recorded on its spans and metrics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    /// The global hotkey.
    Hotkey,
    /// The tray icon or its menu.
    Tray,
    /// Startup, when no hotkey could be registered.
    Startup,
}

impl Trigger {
    fn as_str(self) -> &'static str {
        match self {
            Self::Hotkey => "hotkey",
            Self::Tray => "tray",
            Self::Startup => "startup",
        }
    }
}

/// How the launcher was closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CloseReason {
    Escape,
    FocusLost,
    /// A result was confirmed, which opened something.
    Opened,
    /// A result was confirmed, which copied something.
    Copied,
    /// Closed from outside: the hotkey toggled it, or Hermit quit.
    Toggled,
}

impl CloseReason {
    fn as_str(self) -> &'static str {
        match self {
            Self::Escape => "escape",
            Self::FocusLost => "focus_lost",
            Self::Opened => "opened",
            Self::Copied => "copied",
            Self::Toggled => "toggled",
        }
    }
}

impl From<Confirmed> for CloseReason {
    fn from(confirmed: Confirmed) -> Self {
        match confirmed {
            Confirmed::Opened => Self::Opened,
            Confirmed::Copied => Self::Copied,
        }
    }
}

/// The launcher window, if one has been opened. The handle may be stale when the
/// window closed itself (Escape, focus loss); [`toggle`] and [`show`] handle that.
struct LauncherWindow {
    handle: Option<AnyWindowHandle>,
    /// Whether a launcher window has opened since Hermit started.
    has_opened: bool,
}

impl Global for LauncherWindow {}

/// What the launcher lists: each provider's sections, in this order.
struct Providers(Rc<[Rc<dyn ResultProvider>]>);

impl Global for Providers {}

/// Sets up the launcher to list the results of `providers`, in that order.
pub fn init(providers: impl IntoIterator<Item = Rc<dyn ResultProvider>>, cx: &mut App) {
    cx.set_global(Providers(providers.into_iter().collect()));
    cx.set_global(LauncherWindow {
        handle: None,
        has_opened: false,
    });
    cx.bind_keys([
        KeyBinding::new("escape", Dismiss, Some(CONTEXT)),
        KeyBinding::new("up", SelectPrevious, Some(CONTEXT)),
        KeyBinding::new("down", SelectNext, Some(CONTEXT)),
        KeyBinding::new("pageup", SelectPreviousPage, Some(CONTEXT)),
        KeyBinding::new("pagedown", SelectNextPage, Some(CONTEXT)),
        KeyBinding::new("enter", Confirm, Some(CONTEXT)),
    ]);
}

/// Opens the launcher, or closes it when it is already open.
pub fn toggle(trigger: Trigger, cx: &mut App) {
    if !close(cx) {
        show(trigger, cx);
    }
}

/// Opens the launcher unless it is already open.
pub fn show(trigger: Trigger, cx: &mut App) {
    // `update` fails when the window has closed itself; the handle is stale then.
    let is_open = cx
        .global::<LauncherWindow>()
        .handle
        .is_some_and(|handle| handle.update(cx, |_, _, _| ()).is_ok());
    if is_open {
        return;
    }
    // Picks up apps installed or removed since the last open; the list updates
    // in place when the scan finishes.
    search::refresh(cx);

    // Every show creates a new window, but the first one also sets up the GPU
    // renderer and takes far longer. A separate span name keeps it from skewing
    // the timings of `launcher.show`.
    let is_first = !cx.global::<LauncherWindow>().has_opened;
    let span = if is_first {
        tracing::info_span!(
            "launcher.first_show",
            trigger = trigger.as_str(),
            window.kind = tracing::field::Empty,
        )
    } else {
        tracing::info_span!(
            "launcher.show",
            trigger = trigger.as_str(),
            window.kind = tracing::field::Empty,
        )
    }
    .entered();
    let started = Instant::now();
    match open(cx) {
        Ok((handle, kind)) => {
            span.record("window.kind", kind);
            let attributes = [
                ("trigger", trigger.as_str()),
                ("window.kind", kind),
                ("first_open", if is_first { "true" } else { "false" }),
            ];
            metrics::count("hermit.launcher.opens", &attributes);
            metrics::duration(
                "hermit.launcher.open.duration",
                started.elapsed(),
                &attributes,
            );
            tracing::debug!("launcher opened");
            let launcher = cx.global_mut::<LauncherWindow>();
            launcher.handle = Some(handle);
            launcher.has_opened = true;
        }
        Err(error) => tracing::error!("failed to open the launcher window: {error:#}"),
    }
}

/// Closes the launcher. Returns whether it was open.
pub fn close(cx: &mut App) -> bool {
    let Some(handle) = cx.global_mut::<LauncherWindow>().handle.take() else {
        return false;
    };
    let closed = handle
        .update(cx, |_, window, _| window.remove_window())
        .is_ok();
    if closed {
        tracing::debug!("launcher closed");
    }
    closed
}

/// Opens the window, returning it and its `window.kind` attribute.
fn open(cx: &mut App) -> Result<(AnyWindowHandle, &'static str)> {
    let build = |window: &mut Window, cx: &mut App| cx.new(|cx| LauncherView::new(window, cx));

    // Not every compositor implements layer shell (GNOME does not).
    #[cfg(target_os = "linux")]
    match open_window(window_options(layer_shell_kind(), cx), cx, build) {
        Ok((handle, _)) => return Ok((handle, "layer_shell")),
        Err(error) => {
            tracing::warn!("layer-shell window unavailable, using a popup window: {error:#}")
        }
    }

    open_window(window_options(WindowKind::PopUp, cx), cx, build)
        .map(|(handle, _)| (handle, "popup"))
}

fn window_options(kind: WindowKind, cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(720.), px(420.)), cx)),
        titlebar: None,
        kind,
        // Lets the compositor show (and blur) what is behind the window; the view's
        // background alpha decides how much shows through.
        window_background: WindowBackgroundAppearance::Blurred,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        app_id: Some(crate::APP_ID.to_owned()),
        ..WindowOptions::default()
    }
}

/// A Wayland overlay surface: centered above all windows, with exclusive keyboard focus.
/// Regular Wayland windows can neither position themselves nor reliably take focus.
#[cfg(target_os = "linux")]
fn layer_shell_kind() -> WindowKind {
    use gpui_kit::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};

    WindowKind::LayerShell(LayerShellOptions {
        namespace: "hermit".to_owned(),
        layer: Layer::Overlay,
        anchor: Anchor::empty(),
        keyboard_interactivity: KeyboardInteractivity::Exclusive,
        ..LayerShellOptions::default()
    })
}

struct LauncherView {
    /// What the user is searching for.
    query: Entity<InputState>,
    providers: Rc<[Rc<dyn ResultProvider>]>,
    results: ResultList,
    scroll: VirtualListScrollHandle,
    /// The result rows' heights, and the rem size they were computed for.
    /// Cleared whenever the rows change.
    row_sizes: Option<(Pixels, Rc<Vec<Size<Pixels>>>)>,
    /// Why the last result could not be confirmed. Cleared by the next query.
    error: Option<SharedString>,
    opened_at: Instant,
    /// Set when the view closes its own window; anything else is [`CloseReason::Toggled`].
    close_reason: Option<CloseReason>,
    /// Set once the window has gained focus, so the deactivation that can precede
    /// the first activation does not close the window immediately.
    was_active: bool,
    _subscriptions: Vec<Subscription>,
}

impl LauncherView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // The launcher opens ready to type into. Nothing else in it takes focus, so
        // clicking elsewhere in the window leaves the search field focused.
        let query = CommandInput::new_state("Search apps and commands…", window, cx);
        window.focus(&query.focus_handle(cx), cx);

        window.set_client_corner_radii(Corners::all(cx.theme().window_radius));

        // Close when the user clicks or switches away, like other launchers.
        let activation = cx.observe_window_activation(window, |this, window, _| {
            if window.is_window_active() {
                this.was_active = true;
            } else if this.was_active {
                this.close_reason = Some(CloseReason::FocusLost);
                window.remove_window();
            }
        });
        let query_changed = cx.subscribe_in(&query, window, |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.error = None;
                this.update_results(Selection::First, cx);
            }
        });
        let mut subscriptions = vec![activation, query_changed];

        // A provider's results changed, as when a rescan finishes: show what
        // changed without moving the selection.
        let providers = cx.global::<Providers>().0.clone();
        for provider in providers.iter() {
            let view = cx.weak_entity();
            let on_change = Box::new(move |cx: &mut App| {
                view.update(cx, |this, cx| this.update_results(Selection::Keep, cx))
                    .ok();
            });
            subscriptions.extend(provider.observe(on_change, cx));
        }

        let mut this = Self {
            query,
            providers,
            results: ResultList::default(),
            scroll: VirtualListScrollHandle::new(),
            row_sizes: None,
            error: None,
            opened_at: Instant::now(),
            close_reason: None,
            was_active: false,
            _subscriptions: subscriptions,
        };
        this.update_results(Selection::First, cx);
        this
    }

    /// Lists what the providers answer the current query with.
    fn update_results(&mut self, selection: Selection, cx: &mut Context<Self>) {
        let query = self.query.read(cx).value();
        let mut sections = Vec::new();
        for provider in self.providers.iter() {
            sections.extend(provider.sections(&query, cx));
        }
        self.results.update(sections, selection);
        self.row_sizes = None;
        match selection {
            Selection::First => self.scroll.scroll_to_item(0, ScrollStrategy::Top),
            // Rows added above the selection push it down, possibly out of view.
            Selection::Keep => {
                if let Some(row_ix) = self.results.selected_row_ix() {
                    self.scroll.scroll_to_item(row_ix, ScrollStrategy::Nearest);
                }
            }
        }
        cx.notify();
    }

    fn dismiss(&mut self, _: &Dismiss, window: &mut Window, cx: &mut Context<Self>) {
        // Like other launchers: the first Escape clears a query, the next closes.
        if !self.query.read(cx).value().is_empty() {
            self.query
                .update(cx, |query, cx| query.set_value("", window, cx));
            // Setting the value does not report a change.
            self.error = None;
            self.update_results(Selection::First, cx);
            return;
        }
        self.close_reason = Some(CloseReason::Escape);
        window.remove_window();
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.select_by(1, cx);
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.select_by(-1, cx);
    }

    fn select_next_page(
        &mut self,
        _: &SelectNextPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_by(self.page_size(window), cx);
    }

    fn select_previous_page(
        &mut self,
        _: &SelectPreviousPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_by(-self.page_size(window), cx);
    }

    fn select_by(&mut self, delta: isize, cx: &mut Context<Self>) {
        if !self.results.select_by(delta) {
            return;
        }
        if let Some(row_ix) = self.results.selected_row_ix() {
            self.scroll.scroll_to_item(row_ix, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    /// How many entries one Page Up or Page Down moves: a viewport less one,
    /// so the row that was at the edge stays in sight.
    fn page_size(&self, window: &Window) -> isize {
        let entry_height = ENTRY_HEIGHT.to_pixels(window.rem_size());
        let viewport = self.scroll.base_handle().bounds().size.height;
        let rows = (viewport / entry_height).floor() as isize;
        (rows - 1).max(1)
    }

    fn confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self
            .results
            .selected_entry()
            .map(|entry| entry.id().clone())
        {
            self.confirm_entry(&id, window, cx);
        }
    }

    /// Confirms a listed entry and closes the launcher, or says why it failed.
    fn confirm_entry(&mut self, id: &ResultId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.results.select(id) {
            return;
        }
        let Some(entry) = self.results.selected_entry().cloned() else {
            return;
        };
        match entry.confirm(cx) {
            Ok(confirmed) => {
                self.close_reason = Some(confirmed.into());
                window.remove_window();
            }
            Err(error) => {
                self.error = Some(format!("{error:#}").into());
                cx.notify();
            }
        }
    }

    /// The rows' heights for the virtual list, recomputed when the rows or
    /// the rem size change.
    fn row_sizes(&mut self, window: &Window) -> Rc<Vec<Size<Pixels>>> {
        let rem_size = window.rem_size();
        if let Some((cached_rem_size, sizes)) = &self.row_sizes
            && *cached_rem_size == rem_size
        {
            return sizes.clone();
        }
        let sizes: Rc<Vec<_>> = Rc::new(
            self.results
                .rows()
                .iter()
                .map(|row| {
                    let height = match row {
                        Row::Header(_) => HEADER_HEIGHT,
                        Row::Entry(entry) => entry.height(),
                    };
                    size(px(0.), height.to_pixels(rem_size))
                })
                .collect(),
        );
        self.row_sizes = Some((rem_size, sizes.clone()));
        sizes
    }

    fn render_results(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.results.is_empty() {
            return self.render_empty_state(cx);
        }

        let row_sizes = self.row_sizes(window);
        let theme = cx.theme();
        let (thumb, thumb_hover) = (theme.scrollbar_thumb, theme.scrollbar_thumb_hover);
        let (thumb_width, thumb_inset) = (theme.scrollbar_width, theme.scrollbar_inset);
        let thumb_radius = thumb_width / 2.;
        div()
            .id("results")
            .role(Role::ListBox)
            .aria_label("Results")
            .relative()
            .flex_1()
            .min_h_0()
            .child(
                v_virtual_list(
                    cx.entity(),
                    "result-rows",
                    row_sizes,
                    |this, range, window, cx| {
                        range
                            .map(|row_ix| this.render_row(row_ix, window, cx))
                            .collect()
                    },
                )
                .track_scroll(&self.scroll)
                .size_full()
                .px_2()
                .pb_2(),
            )
            // Shown whenever the list is longer than the window, so its length
            // is visible before scrolling. Kept clear of the window's rounded
            // bottom corner, which would clip the thumb.
            .child(
                div()
                    .absolute()
                    .top_1()
                    .bottom_2()
                    .right_0()
                    .left_0()
                    .child(
                        Scrollbar::vertical(&self.scroll)
                            .viewport_from_layout()
                            .mode(ScrollbarMode::Always)
                            .styles(|styles| {
                                styles
                                    .thumb(|style| {
                                        style
                                            .bg(thumb)
                                            .width(thumb_width)
                                            .inset(thumb_inset)
                                            .radius(thumb_radius)
                                    })
                                    .thumb_hover(|style| style.bg(thumb_hover))
                                    .thumb_active(|style| {
                                        style
                                            .bg(thumb_hover)
                                            .width(thumb_width)
                                            .inset(thumb_inset)
                                            .radius(thumb_radius)
                                    })
                            }),
                    ),
            )
            .into_any_element()
    }

    /// A section's header, or an entry: its provider's content in a row
    /// that shows the selection and confirms the entry when clicked.
    fn render_row(&self, row_ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match &self.results.rows()[row_ix] {
            Row::Header(title) => ResultSectionHeader::new(title.clone()).into_any_element(),
            Row::Entry(entry) => {
                let id = entry.id().clone();
                ResultRow::new(entry.id(), entry.label().clone())
                    .selected(self.results.selected_row_ix() == Some(row_ix))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.confirm_entry(&id, window, cx);
                    }))
                    .child(entry.render_content(window, cx))
                    .into_any_element()
            }
        }
    }

    /// Says why the list is empty: still loading, or nothing matches.
    fn render_empty_state(&self, cx: &mut Context<Self>) -> AnyElement {
        let query = self.query.read(cx).value();
        let message: SharedString = if cx.global::<Catalog>().is_loading() {
            "Loading applications…".into()
        } else if query.trim().is_empty() {
            "No applications found".into()
        } else {
            format!("No results for “{}”", query.trim()).into()
        };
        div()
            .id("empty-state")
            .role(Role::Status)
            .aria_label(message.clone())
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .px_4()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(message)
            .test_support()
            .into_any_element()
    }
}

/// The view is released with its window, however that closed.
impl Drop for LauncherView {
    fn drop(&mut self) {
        let reason = self.close_reason.unwrap_or(CloseReason::Toggled);
        metrics::duration(
            "hermit.launcher.visible.duration",
            self.opened_at.elapsed(),
            &[("close.reason", reason.as_str())],
        );
    }
}

impl Render for LauncherView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // No `track_focus` here: a focusable root would take focus from the search
        // field on every click. Keys reach the handlers below through the field,
        // which passes on what a single-line field has no use for: Up, Down, Page
        // Up and Page Down, Enter, and Escape when there is nothing to clear.
        v_flex()
            .key_context(CONTEXT)
            .on_action(cx.listener(Self::dismiss))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::select_next_page))
            .on_action(cx.listener(Self::select_previous_page))
            .on_action(cx.listener(Self::confirm))
            .size_full()
            .bg(cx.theme().background)
            .shadow(cx.theme().glass_edge())
            .text_color(cx.theme().foreground)
            .rounded(cx.theme().window_radius)
            .child(
                div()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(CommandInput::new(&self.query)),
            )
            .child(self.render_results(window, cx))
            .when_some(self.error.clone(), |launcher, error| {
                launcher.child(
                    div()
                        .id("error")
                        .role(Role::Alert)
                        .aria_label(error.clone())
                        .px_4()
                        .py_2()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .text_sm()
                        .text_color(cx.theme().danger_foreground)
                        .child(error)
                        .test_support(),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::time::SystemTime;

    use gpui_kit::test::{TestQueryExt as _, TestSupportExt as _, TestWindowExt as _};
    use gpui_kit::{
        AnyWindowHandle, App, AppContext as _, Bounds, ElementId, InteractiveElement as _,
        IntoElement as _, ParentElement as _, Role, Styled as _, TestAppContext, Window,
        WindowBounds, WindowOptions, div, px, rems, size,
    };

    use super::LauncherView;
    use crate::apps::Launch;
    use crate::calculator::Rates;
    use crate::commands::Command;
    use crate::results::{Confirmed, ResultEntry, ResultId, ResultProvider, ResultSection};
    use crate::search::{Catalog, ItemAction, ItemId, ItemKind, SearchItem, usage};

    fn app(title: &str) -> Arc<SearchItem> {
        Arc::new(SearchItem::new(
            ItemId::new(ItemKind::Application, title),
            ItemKind::Application,
            title.into(),
            None,
            &[],
            ItemAction::OpenApplication(Launch::placeholder()),
        ))
    }

    fn catalog(titles: &[&str]) -> Catalog {
        Catalog::with_items(titles.iter().map(|title| app(title)).collect())
    }

    fn rows(window: &Window) -> Vec<String> {
        window
            .find_all_by_role(Role::ListBoxOption)
            .into_iter()
            .filter_map(|row| row.label().map(str::to_owned))
            .collect()
    }

    fn selected(window: &Window) -> Option<String> {
        window
            .find_all_by_role(Role::ListBoxOption)
            .into_iter()
            .find(|row| row.selected() == Some(true))
            .and_then(|row| row.label().map(str::to_owned))
    }

    fn open_launcher(cx: &mut TestAppContext, titles: &[&str]) -> AnyWindowHandle {
        open_launcher_with(cx, catalog(titles))
    }

    fn open_launcher_with(cx: &mut TestAppContext, catalog: Catalog) -> AnyWindowHandle {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::init(cx);
            cx.set_global(catalog);
            crate::preferences::init(Default::default(), None, cx);
            crate::search::usage::init(None, cx);
            crate::calculator::init_with(None, Some(fetch_rates), cx);
            // The providers `main` lists, in its order.
            super::init(
                [
                    crate::calculator::result_provider(),
                    crate::search::result_provider(),
                ],
                cx,
            );
            crate::autostart::init_for_test(false, false, cx);
            crate::hotkey::init_for_test(Vec::new(), cx);
            crate::settings::init(cx);
        });
        reopen_launcher(cx)
    }

    /// Opens a launcher that lists the results of `providers` alone.
    fn open_launcher_listing(
        cx: &mut TestAppContext,
        providers: Vec<Rc<dyn ResultProvider>>,
    ) -> AnyWindowHandle {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::init(cx);
            // An empty list asks the catalog whether apps are still loading.
            cx.set_global(Catalog::with_items(Vec::new()));
            super::init(providers, cx);
        });
        reopen_launcher(cx)
    }

    /// A feature the launcher has never heard of: it lists the notes that
    /// hold the query, in rows of its own, and writes down the ones confirmed.
    struct Notes {
        confirmed: Rc<RefCell<Vec<&'static str>>>,
    }

    impl ResultProvider for Notes {
        fn sections(&self, query: &str, _: &mut App) -> Vec<ResultSection> {
            let entries = ["Groceries", "Gift ideas"]
                .into_iter()
                .filter(|note| note.to_lowercase().contains(&query.to_lowercase()))
                .map(|note| {
                    let confirmed = self.confirmed.clone();
                    ResultEntry::new(note_id(note), note, move |_, _| {
                        div()
                            .id(format!("content:{note}"))
                            .size_full()
                            .child(note)
                            .test_support()
                            .into_any_element()
                    })
                    .with_height(rems(3.))
                    .on_confirm(move |_| {
                        confirmed.borrow_mut().push(note);
                        Ok(Confirmed::Opened)
                    })
                });
            vec![ResultSection::new("Notes").entries(entries)]
        }
    }

    fn note_id(note: &str) -> ResultId {
        ResultId::new(format!("notes:{note}"))
    }

    /// Stands in for the bank: one euro buys 1.05 dollars.
    fn fetch_rates() -> anyhow::Result<Rates> {
        Ok(Rates::new("2026-11-27", &[("USD", 1.05)]))
    }

    /// Opens another launcher, keeping what the last one changed.
    fn reopen_launcher(cx: &mut TestAppContext) -> AnyWindowHandle {
        cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    size(px(720.), px(420.)),
                ))),
                ..WindowOptions::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| LauncherView::new(window, cx))
            })
            .expect("open the launcher")
            .0
        })
    }

    /// Performs `action`, then lets the app settle and renders the result.
    /// The search field reports changes once the current update ends, so
    /// typing only shows in the list after this. Fails once the window closed.
    fn act(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        action: impl FnOnce(&mut Window, &mut App),
    ) -> anyhow::Result<()> {
        cx.update_window(handle, |_, window, cx| action(window, cx))?;
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
    }

    #[gpui_kit::test]
    fn arrow_keys_move_the_selection_from_the_search_field(cx: &mut TestAppContext) {
        let handle = open_launcher(cx, &["Files", "Firefox", "Settings"]);
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(rows(window), ["Files", "Firefox", "Settings"]);
            assert_eq!(selected(window).as_deref(), Some("Files"));

            window.press("down", cx);
            window.press("down", cx);
            assert_eq!(selected(window).as_deref(), Some("Settings"));
            // The last item stays selected.
            window.press("down", cx);
            assert_eq!(selected(window).as_deref(), Some("Settings"));
            window.press("up", cx);
            assert_eq!(selected(window).as_deref(), Some("Firefox"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn typing_filters_and_escape_clears_before_closing(cx: &mut TestAppContext) {
        let handle = open_launcher(cx, &["Files", "Firefox", "Settings"]);
        act(cx, handle, |window, cx| window.input("fire", cx)).unwrap();
        cx.update_window(handle, |_, window, _| {
            assert_eq!(rows(window), ["Firefox"]);
            assert_eq!(selected(window).as_deref(), Some("Firefox"));
        })
        .unwrap();

        act(cx, handle, |window, cx| window.input("zzz", cx)).unwrap();
        cx.update_window(handle, |_, window, _| {
            assert!(rows(window).is_empty());
            assert_eq!(
                window.find("empty-state").label(),
                Some("No results for “firezzz”")
            );
        })
        .unwrap();

        // The first Escape clears the query and keeps the launcher open.
        act(cx, handle, |window, cx| window.press("escape", cx)).unwrap();
        cx.update_window(handle, |_, window, _| {
            assert_eq!(rows(window), ["Files", "Firefox", "Settings"]);
        })
        .unwrap();

        // The second closes it.
        assert!(act(cx, handle, |window, cx| window.press("escape", cx)).is_err());
    }

    #[gpui_kit::test]
    fn a_rescan_keeps_the_selected_row_in_view(cx: &mut TestAppContext) {
        let apps: Vec<String> = (1..=20).map(|n| format!("App {n:02}")).collect();
        let titles: Vec<&str> = apps.iter().map(String::as_str).collect();
        let handle = open_launcher(cx, &titles);
        for _ in 0..6 {
            act(cx, handle, |window, cx| window.press("down", cx)).unwrap();
        }
        cx.update_window(handle, |_, window, _| {
            assert_eq!(selected(window).as_deref(), Some("App 07"));
        })
        .unwrap();

        // Ten apps installed since: they sort above the selection and push it
        // past the bottom of the list.
        let installed: Vec<String> = (1..=10).map(|n| format!("Added {n:02}")).collect();
        let rescanned: Vec<&str> = installed.iter().chain(&apps).map(String::as_str).collect();
        let rescanned = catalog(&rescanned);
        cx.update(|cx| cx.set_global(rescanned));
        act(cx, handle, |_, _| ()).unwrap();

        // Only rows in view are rendered, so finding it proves it is visible.
        cx.update_window(handle, |_, window, _| {
            assert_eq!(selected(window).as_deref(), Some("App 07"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn enter_reports_an_app_that_would_not_open(cx: &mut TestAppContext) {
        let handle = open_launcher(cx, &["Files", "Firefox"]);
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.press("down", cx);
            window.press("enter", cx);
            // The placeholder app cannot be opened: the launcher stays open and
            // says so, with the reason, which differs by platform.
            let error = window.find("error").label().map(str::to_owned);
            assert!(
                error.as_deref().is_some_and(|error| {
                    error.starts_with("Could not open “Firefox”: the app has no ")
                }),
                "{error:?}"
            );
            assert_eq!(selected(window).as_deref(), Some("Firefox"));
        })
        .unwrap();
        // Nor does it count as opened.
        cx.update(|cx| {
            let firefox = ItemId::new(ItemKind::Application, "Firefox");
            assert_eq!(usage::get(cx).score(&firefox, SystemTime::now()), 0.);
        });
    }

    #[gpui_kit::test]
    fn the_settings_command_opens_the_settings_window(cx: &mut TestAppContext) {
        let catalog = Catalog::with_items(vec![
            app("Settings"),
            Arc::new(SearchItem::from_command(Command::OpenSettings)),
        ]);
        let handle = open_launcher_with(cx, catalog);
        act(cx, handle, |window, cx| window.input("settings", cx)).unwrap();
        cx.update_window(handle, |_, window, _| {
            assert_eq!(rows(window), ["Settings", "Hermit Settings"]);
        })
        .unwrap();

        act(cx, handle, |window, cx| window.press("down", cx)).unwrap();
        // The launcher closes, and the settings window takes its place.
        assert!(act(cx, handle, |window, cx| window.press("enter", cx)).is_err());
        let windows = cx.update(|cx| cx.windows());
        assert_eq!(windows.len(), 1);
        assert_ne!(windows[0], handle);
    }

    #[gpui_kit::test]
    fn an_item_opened_before_ranks_above_an_equal_match(cx: &mut TestAppContext) {
        let catalog = Catalog::with_items(vec![
            app("Settings"),
            Arc::new(SearchItem::from_command(Command::OpenSettings)),
        ]);
        let handle = open_launcher_with(cx, catalog);
        act(cx, handle, |window, cx| window.input("settings", cx)).unwrap();
        act(cx, handle, |window, cx| window.press("down", cx)).unwrap();
        assert!(act(cx, handle, |window, cx| window.press("enter", cx)).is_err());

        let handle = reopen_launcher(cx);
        act(cx, handle, |window, cx| window.input("settings", cx)).unwrap();
        cx.update_window(handle, |_, window, _| {
            assert_eq!(rows(window), ["Hermit Settings", "Settings"]);
            assert_eq!(selected(window).as_deref(), Some("Hermit Settings"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn enter_copies_the_calculators_answer(cx: &mut TestAppContext) {
        let handle = open_launcher(cx, &["Files", "Firefox"]);
        act(cx, handle, |window, cx| window.input("12*7%", cx)).unwrap();
        cx.update_window(handle, |_, window, _| {
            assert_eq!(rows(window), ["0.84"]);
            assert_eq!(selected(window).as_deref(), Some("0.84"));
        })
        .unwrap();

        // The launcher closes, with the answer ready to paste.
        assert!(act(cx, handle, |window, cx| window.press("enter", cx)).is_err());
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied.as_deref(), Some("0.84"));
    }

    #[gpui_kit::test]
    fn the_answer_sits_above_matching_items(cx: &mut TestAppContext) {
        let handle = open_launcher(cx, &["Files", "Tomorrow Planner"]);
        act(cx, handle, |window, cx| window.input("tomorrow", cx)).unwrap();
        cx.update_window(handle, |_, window, cx| {
            let rows = rows(window);
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[1], "Tomorrow Planner");
            assert_eq!(selected(window), Some(rows[0].clone()));
            window.press("down", cx);
            assert_eq!(selected(window).as_deref(), Some("Tomorrow Planner"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn a_word_or_a_number_alone_is_no_calculation(cx: &mut TestAppContext) {
        let handle = open_launcher(cx, &["Files", "Firefox"]);
        act(cx, handle, |window, cx| window.input("f", cx)).unwrap();
        cx.update_window(handle, |_, window, _| {
            assert_eq!(rows(window), ["Files", "Firefox"]);
        })
        .unwrap();
        act(cx, handle, |window, cx| window.input("42", cx)).unwrap();
        cx.update_window(handle, |_, window, _| {
            assert!(rows(window).is_empty());
            assert_eq!(
                window.find("empty-state").label(),
                Some("No results for “f42”")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn converting_money_fetches_exchange_rates_then_answers(cx: &mut TestAppContext) {
        let handle = open_launcher(cx, &["Files"]);
        // The first query that needs rates fetches them; the answer follows
        // once they arrive.
        act(cx, handle, |window, cx| window.input("100 usd in eur", cx)).unwrap();
        cx.update_window(handle, |_, window, _| {
            assert_eq!(rows(window), ["95.24 EUR"]);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn a_providers_entries_are_listed_selected_and_confirmed(cx: &mut TestAppContext) {
        let confirmed = Rc::new(RefCell::new(Vec::new()));
        let notes = Notes {
            confirmed: confirmed.clone(),
        };
        let handle = open_launcher_listing(cx, vec![Rc::new(notes)]);
        act(cx, handle, |window, cx| window.input("g", cx)).unwrap();
        cx.update_window(handle, |_, window, cx| {
            assert_eq!(rows(window), ["Groceries", "Gift ideas"]);
            assert_eq!(selected(window).as_deref(), Some("Groceries"));
            // The row is as high as the entry asked, and its content fills it.
            let row = window.find(&note_id("Groceries")).bounds();
            assert_eq!(row.size.height, rems(3.).to_pixels(window.rem_size()));
            assert_eq!(window.find("content:Groceries").bounds(), row);
            window.press("down", cx);
            assert_eq!(selected(window).as_deref(), Some("Gift ideas"));
        })
        .unwrap();

        // A section without entries is not listed.
        act(cx, handle, |window, cx| window.input("z", cx)).unwrap();
        cx.update_window(handle, |_, window, _| {
            assert!(rows(window).is_empty());
            assert_eq!(
                window.find("empty-state").label(),
                Some("No results for “gz”")
            );
        })
        .unwrap();

        // Clicking a row confirms its entry, and the launcher closes.
        act(cx, handle, |window, cx| window.press("backspace", cx)).unwrap();
        let groceries = ElementId::from(&note_id("Groceries"));
        assert!(act(cx, handle, |window, cx| window.click(groceries, cx)).is_err());
        assert_eq!(*confirmed.borrow(), ["Groceries"]);
    }
}

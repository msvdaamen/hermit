//! The launcher window: opened and closed by the global hotkey, it searches
//! the [`Catalog`] as the user types and opens the selected result. Above
//! the results, the [calculator] answers what it can;
//! choosing its answer copies it. An item may show a page of its own here,
//! in place of the search, which says when to go back or to close.

mod results;

use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use gpui_kit::assets::IconName;
use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::base::{
    Button, Scrollbar, ScrollbarMode, TestSupportExt as _, VirtualListScrollHandle, h_flex, v_flex,
    v_virtual_list,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use hermit_calculator::{self as calculator, Answer, AnswerRow, ExchangeRates};
use hermit_search::{self as search, Catalog, ItemId, PageEvent, Ranker, ResultRow};
use hermit_telemetry::metrics;
use hermit_ui::components::{CommandInput, ResultSectionHeader};
use hermit_ui::theme::ActiveTheme;

use self::results::{Results, Row, Selection};

actions!(
    launcher,
    [
        /// Leaves the open page, else clears the query, else closes the launcher.
        Dismiss,
        SelectNext,
        SelectPrevious,
        SelectNextPage,
        SelectPreviousPage,
        /// Opens the selected result, or copies the calculator's answer.
        Confirm,
    ]
);

const CONTEXT: &str = "Launcher";

/// Row heights in the result list, in rems so they follow the text size.
const HEADER_HEIGHT: f32 = 2.;
const ITEM_HEIGHT: f32 = 2.5;
const ANSWER_HEIGHT: f32 = 4.5;

/// How long a search outlives a launcher that closed because it lost focus.
/// Long enough to open the launcher again and go on, short enough that it does
/// not open with a search the user has moved on from.
const INTERRUPTED_SEARCH_LIFETIME: Duration = Duration::from_secs(15);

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
    /// A result was opened.
    Opened,
    /// The calculator's answer was copied.
    Copied,
    /// A page did what the user came for.
    PageDone,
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
            Self::PageDone => "page_done",
            Self::Toggled => "toggled",
        }
    }
}

/// The launcher window, if one has been opened. The handle may be stale when the
/// window closed itself (Escape, focus loss); [`toggle`] and [`show`] handle that.
struct LauncherWindow {
    handle: Option<AnyWindowHandle>,
    /// Whether a launcher window has opened since Hermit started.
    has_opened: bool,
    /// Called right before a launcher window opens, in this order.
    before_show: Vec<fn(&mut App)>,
    /// What the launcher picks up again when it next opens.
    interrupted_search: Option<InterruptedSearch>,
}

impl Global for LauncherWindow {}

/// A search cut short because the launcher lost focus. Nothing tells Hermit
/// whether the user clicked away or another window took focus uninvited, so
/// it is kept for a while in either case.
struct InterruptedSearch {
    query: SharedString,
    /// By the wall clock, which goes on while the computer sleeps. Timers may not.
    kept_at: SystemTime,
    /// Forgets the search after [`INTERRUPTED_SEARCH_LIFETIME`], so what the
    /// user typed does not stay in memory until the launcher next opens.
    _expiry: Task<()>,
}

impl InterruptedSearch {
    /// Keeps `query` for the next launcher, unless there is nothing to keep.
    fn keep(query: SharedString, cx: &mut App) {
        if query.trim().is_empty() {
            return;
        }
        let expiry = cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(INTERRUPTED_SEARCH_LIFETIME)
                .await;
            cx.update(|cx| cx.global_mut::<LauncherWindow>().interrupted_search = None);
        });
        cx.global_mut::<LauncherWindow>().interrupted_search = Some(Self {
            query,
            kept_at: SystemTime::now(),
            _expiry: expiry,
        });
    }

    /// The query to pick up again, if any. Only the first launcher to ask gets it.
    fn take(cx: &mut App) -> Option<SharedString> {
        let search = cx
            .global_mut::<LauncherWindow>()
            .interrupted_search
            .take()?;
        // The age is unknown when the clock was set back; the timer, which has
        // not run out, has the say then.
        let is_expired = search
            .kept_at
            .elapsed()
            .is_ok_and(|age| age >= INTERRUPTED_SEARCH_LIFETIME);
        (!is_expired).then_some(search.query)
    }
}

/// Sets the launcher up. Each of `before_show` is called right before the
/// launcher opens, while the app the user is in still has focus: what a
/// feature needs to know of that app, it notes then.
pub fn init(before_show: &[fn(&mut App)], cx: &mut App) {
    cx.set_global(LauncherWindow {
        handle: None,
        has_opened: false,
        before_show: before_show.to_vec(),
        interrupted_search: None,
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
    let started = Instant::now();
    // First of all: opening the launcher takes focus from the app the user is in.
    let before_show = cx.global::<LauncherWindow>().before_show.clone();
    for prepare in before_show {
        prepare(cx);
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
        app_id: Some(hermit_base::APP_ID.to_owned()),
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

/// What an item shows in place of the search.
struct OpenPage {
    /// The item's.
    title: SharedString,
    view: AnyView,
    /// Hears what the page asks for, for as long as it is shown.
    _events: Subscription,
}

struct LauncherView {
    /// What the user is searching for.
    query: Entity<InputState>,
    results: Results,
    /// Over the search, whose query and results it leaves as they were.
    page: Option<OpenPage>,
    ranker: Ranker,
    scroll: VirtualListScrollHandle,
    /// The result rows' heights, and the rem size they were computed for.
    /// Cleared whenever the rows change.
    row_sizes: Option<(Pixels, Rc<Vec<Size<Pixels>>>)>,
    /// Why the last result could not be opened. Cleared by the next query.
    error: Option<SharedString>,
    opened_at: Instant,
    /// Set when the view closes its own window; anything else is [`CloseReason::Toggled`].
    close_reason: Option<CloseReason>,
    /// Set once the window has gained focus, so the deactivation that can precede
    /// the first activation does not close the window immediately.
    was_active: bool,
    _subscriptions: [Subscription; 4],
}

impl LauncherView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // The launcher opens ready to type into. Nothing else in it takes focus, so
        // clicking elsewhere in the window leaves the search field focused.
        let query = CommandInput::new_state("Search apps and commands…", window, cx);
        window.focus(&query.focus_handle(cx), cx);
        if let Some(interrupted) = InterruptedSearch::take(cx) {
            // Leaves the caret at the end, ready to type on.
            query.update(cx, |query, cx| query.set_value(interrupted, window, cx));
        }

        window.set_client_corner_radii(Corners::all(cx.theme().window_radius));

        // Close when the user clicks or switches away, like other launchers. A
        // window that opens meanwhile can take focus too: not every compositor
        // honors the overlay's claim to it (seen on KDE Plasma).
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.was_active = true;
            } else if this.was_active {
                this.close_reason = Some(CloseReason::FocusLost);
                // The search that led to an open page is done, not interrupted.
                if this.page.is_none() {
                    InterruptedSearch::keep(this.query.read(cx).value(), cx);
                }
                window.remove_window();
            }
        });
        let query_changed = cx.subscribe_in(&query, window, |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.error = None;
                this.update_results(Selection::First, cx);
            }
        });
        // A rescan finished: show what changed without moving the selection.
        let catalog_changed = cx.observe_global::<Catalog>(|this, cx| {
            this.update_results(Selection::Keep, cx);
        });
        // Exchange rates arrived: a query that converts money has its answer.
        let rates_changed = cx.observe_global::<ExchangeRates>(|this, cx| {
            this.update_results(Selection::Keep, cx);
        });

        let mut this = Self {
            query,
            results: Results::default(),
            page: None,
            ranker: Ranker::new(),
            scroll: VirtualListScrollHandle::new(),
            row_sizes: None,
            error: None,
            opened_at: Instant::now(),
            close_reason: None,
            was_active: false,
            _subscriptions: [activation, query_changed, catalog_changed, rates_changed],
        };
        this.update_results(Selection::First, cx);
        this
    }

    /// Answers the current query and ranks the catalog against it.
    fn update_results(&mut self, selection: Selection, cx: &mut Context<Self>) {
        let query = self.query.read(cx).value();
        let answer = calculator::answer(&query, cx);
        let items = cx.global::<Catalog>().items();
        let usage = search::usage::get(cx);
        let now = SystemTime::now();
        self.results.update(
            &query,
            answer,
            &items,
            |id| usage.score(id, now),
            &mut self.ranker,
            selection,
        );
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
        if self.page.is_some() {
            self.close_page(window, cx);
            return;
        }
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

    /// Returns from an item's page to the search it was opened from.
    fn close_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.page = None;
        window.focus(&self.query.focus_handle(cx), cx);
        cx.notify();
    }

    /// Does what the open page asks for.
    fn on_page_event(&mut self, event: PageEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            PageEvent::Back => self.close_page(window, cx),
            PageEvent::Close => {
                self.close_reason = Some(CloseReason::PageDone);
                window.remove_window();
            }
        }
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

    /// How many items one Page Up or Page Down moves: a viewport less one, so
    /// the row that was at the edge stays in sight.
    fn page_size(&self, window: &Window) -> isize {
        let item_height = rems(ITEM_HEIGHT).to_pixels(window.rem_size());
        let viewport = self.scroll.base_handle().bounds().size.height;
        let rows = (viewport / item_height).floor() as isize;
        (rows - 1).max(1)
    }

    fn confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        match self.results.selected_row() {
            Some(Row::Answer(answer)) => {
                let answer = answer.clone();
                self.copy(&answer, window, cx);
            }
            Some(Row::Item(item)) => {
                let id = item.id().clone();
                self.open(&id, window, cx);
            }
            Some(Row::Header(_)) | None => {}
        }
    }

    /// Copies the calculator's answer and closes the launcher, so it can be
    /// pasted where the user was.
    fn copy(&mut self, answer: &Answer, window: &mut Window, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(answer.value().to_string()));
        metrics::count(
            "hermit.launcher.answer_copies",
            &[("answer.kind", answer.kind().as_str())],
        );
        self.close_reason = Some(CloseReason::Copied);
        window.remove_window();
    }

    /// Opens a listed item and closes the launcher, or shows the item's page,
    /// or says why it failed.
    fn open(&mut self, id: &ItemId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.results.select(id) {
            return;
        }
        let Some(item) = self.results.selected_item().cloned() else {
            return;
        };

        let kind = item.kind().as_str();
        let _span = tracing::info_span!("launcher.open_item", item.kind = kind).entered();
        match item.action().perform(window, cx) {
            Ok(page) => {
                metrics::count("hermit.launcher.item_opens", &[("item.kind", kind)]);
                search::usage::record(item.id(), cx);
                if let Some(page) = page {
                    let this = cx.weak_entity();
                    let (view, events) = page.into_view(window, cx, move |event, window, cx| {
                        // Fails when the launcher closed meanwhile.
                        this.update(cx, |this, cx| this.on_page_event(event, window, cx))
                            .ok();
                    });
                    self.error = None;
                    self.page = Some(OpenPage {
                        title: item.title().clone(),
                        view,
                        _events: events,
                    });
                    cx.notify();
                    return;
                }
                self.close_reason = Some(CloseReason::Opened);
                window.remove_window();
            }
            Err(error) => {
                tracing::error!("could not open the selected {kind}: {error:#}");
                // The reason too: it is often something the user can fix,
                // such as a missing terminal emulator.
                self.error = Some(format!("Could not open “{}”: {error:#}", item.title()).into());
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
        let height = |rows: f32| rems(rows).to_pixels(rem_size);
        let sizes: Rc<Vec<_>> = Rc::new(
            self.results
                .rows()
                .iter()
                .map(|row| match row {
                    Row::Header(_) => size(px(0.), height(HEADER_HEIGHT)),
                    Row::Answer(_) => size(px(0.), height(ANSWER_HEIGHT)),
                    Row::Item(_) => size(px(0.), height(ITEM_HEIGHT)),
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
                    |this, range, _, cx| range.map(|row_ix| this.render_row(row_ix, cx)).collect(),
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

    fn render_row(&self, row_ix: usize, cx: &mut Context<Self>) -> AnyElement {
        match &self.results.rows()[row_ix] {
            Row::Header(title) => ResultSectionHeader::new(*title).into_any_element(),
            Row::Answer(answer) => {
                let copied = answer.clone();
                AnswerRow::new(answer.clone())
                    .selected(self.results.selected_row_ix() == Some(row_ix))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.copy(&copied, window, cx)),
                    )
                    .into_any_element()
            }
            Row::Item(item) => {
                let id = item.id().clone();
                ResultRow::new(item.clone())
                    .selected(self.results.selected_row_ix() == Some(row_ix))
                    .shows_kind(self.results.is_mixed())
                    .on_click(cx.listener(move |this, _, window, cx| this.open(&id, window, cx)))
                    .into_any_element()
            }
        }
    }

    /// The page's title, after a button that leads back to the search.
    fn render_page_header(&self, title: &SharedString, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let item_hover = theme.item_hover;
        h_flex()
            .flex_shrink_0()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(theme.border)
            .child(
                Button::new("back")
                    .accessibility_label("Back")
                    // Escape does the same from the page, which keeps focus.
                    .tab_stop(false)
                    .size(rems(1.75))
                    .rounded(theme.control_radius)
                    .text_color(theme.muted_foreground)
                    .hover(move |style| style.bg(item_hover))
                    .child(IconName::ArrowLeft)
                    .on_click(cx.listener(|this, _, window, cx| this.close_page(window, cx))),
            )
            .child(
                div()
                    .id("page-title")
                    .role(Role::Heading)
                    .aria_label(title.clone())
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(title.clone())
                    .test_support(),
            )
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
        let launcher = v_flex()
            .key_context(CONTEXT)
            .on_action(cx.listener(Self::dismiss))
            .size_full()
            .bg(cx.theme().background)
            .shadow(cx.theme().glass_edge())
            .text_color(cx.theme().foreground)
            .rounded(cx.theme().window_radius);

        if let Some(page) = &self.page {
            return launcher
                .child(self.render_page_header(&page.title, cx))
                .child(div().flex_1().min_h_0().child(page.view.clone()));
        }

        launcher
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::select_next_page))
            .on_action(cx.listener(Self::select_previous_page))
            .on_action(cx.listener(Self::confirm))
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
    use std::sync::Arc;
    use std::time::{Duration, SystemTime};

    use gpui_kit::assets::IconName;
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
    use gpui_kit::{
        AnyWindowHandle, App, AppContext as _, Bounds, Context, Empty, Entity, EventEmitter,
        Global, IntoElement, Render, Role, TestAppContext, VisualTestContext, Window, WindowBounds,
        WindowOptions, px, size,
    };

    use hermit_calculator::Rates;
    use hermit_search::{COMMAND, Catalog, Command, ItemId, Page, PageEvent, SearchItem, usage};
    use hermit_selection::Reading;

    use super::{INTERRUPTED_SEARCH_LIFETIME, LauncherView, LauncherWindow, Trigger};
    use crate::commands::OPEN_SETTINGS;

    fn app(title: &str) -> Arc<SearchItem> {
        Arc::new(hermit_apps::placeholder(title))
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
            set_up(&[], cx);
            cx.set_global(catalog);
        });
        reopen_launcher(cx)
    }

    /// Starts what the launcher uses, with nothing listed in it yet.
    fn set_up(before_show: &[fn(&mut App)], cx: &mut App) {
        gpui_kit::init(cx);
        hermit_ui::theme::init(cx);
        hermit_search::init_for_test([], cx);
        super::init(before_show, cx);
        crate::preferences::init(Default::default(), None, cx);
        hermit_calculator::init_with(None, Some(fetch_rates), cx);
        hermit_desktop::autostart::init_for_test(false, false, cx);
        hermit_hotkey::init_for_test(crate::preferences::get(cx).hotkey(), Vec::new(), cx);
        crate::settings::init(cx);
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

    /// Types `query` into a launcher, then has another window take its focus.
    fn interrupt_search(cx: &mut TestAppContext, query: &str) {
        let handle = open_launcher(cx, &["Files", "Firefox", "Settings"]);
        act(cx, handle, |window, cx| window.input(query, cx)).unwrap();
        lose_focus(cx, handle);
    }

    /// Has another window take the launcher's focus, which closes it.
    fn lose_focus(cx: &mut TestAppContext, handle: AnyWindowHandle) {
        act(cx, handle, |window, _| window.activate_window()).unwrap();
        VisualTestContext::from_window(handle, cx).deactivate_window();
        assert!(
            act(cx, handle, |_, _| ()).is_err(),
            "the launcher closes when it loses focus"
        );
    }

    #[gpui_kit::test]
    fn a_search_interrupted_by_losing_focus_is_picked_up_again(cx: &mut TestAppContext) {
        interrupt_search(cx, "fir");
        cx.executor()
            .advance_clock(INTERRUPTED_SEARCH_LIFETIME - Duration::from_secs(1));

        let handle = reopen_launcher(cx);
        act(cx, handle, |_, _| ()).unwrap();
        cx.update_window(handle, |_, window, _| {
            assert_eq!(rows(window), ["Firefox"]);
        })
        .unwrap();
        // Typing goes on where it stopped.
        act(cx, handle, |window, cx| window.input("zzz", cx)).unwrap();
        cx.update_window(handle, |_, window, _| {
            assert_eq!(
                window.find("empty-state").label(),
                Some("No results for “firzzz”")
            );
        })
        .unwrap();

        // Closed on purpose, as the hotkey does, it starts afresh.
        cx.update_window(handle, |_, window, _| window.remove_window())
            .unwrap();
        let handle = reopen_launcher(cx);
        act(cx, handle, |_, _| ()).unwrap();
        cx.update_window(handle, |_, window, _| {
            assert_eq!(rows(window), ["Files", "Firefox", "Settings"]);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn an_interrupted_search_is_forgotten_after_a_while(cx: &mut TestAppContext) {
        interrupt_search(cx, "fir");
        cx.executor().advance_clock(INTERRUPTED_SEARCH_LIFETIME);
        cx.run_until_parked();

        let handle = reopen_launcher(cx);
        act(cx, handle, |_, _| ()).unwrap();
        cx.update_window(handle, |_, window, _| {
            assert_eq!(rows(window), ["Files", "Firefox", "Settings"]);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn an_interrupted_search_is_forgotten_while_the_computer_sleeps(cx: &mut TestAppContext) {
        interrupt_search(cx, "fir");
        // The timer stands still meanwhile, so only the wall clock tells.
        cx.update(|cx| {
            let launcher = cx.global_mut::<LauncherWindow>();
            let search = launcher.interrupted_search.as_mut().expect("a kept search");
            search.kept_at -= INTERRUPTED_SEARCH_LIFETIME;
        });

        let handle = reopen_launcher(cx);
        act(cx, handle, |_, _| ()).unwrap();
        cx.update_window(handle, |_, window, _| {
            assert_eq!(rows(window), ["Files", "Firefox", "Settings"]);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn losing_focus_on_a_page_does_not_keep_the_search_behind_it(cx: &mut TestAppContext) {
        let handle = open_selected_text(cx, Reading::Text("Hermit".into()));
        lose_focus(cx, handle);

        let handle = reopen_launcher(cx);
        act(cx, handle, |_, _| ()).unwrap();
        cx.update_window(handle, |_, window, _| {
            let rows = rows(window);
            assert!(rows.iter().any(|row| row == "Files"), "{rows:?}");
        })
        .unwrap();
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
            let firefox = ItemId::new(hermit_apps::APPLICATION, "Firefox");
            assert_eq!(usage::get(cx).score(&firefox, SystemTime::now()), 0.);
        });
    }

    /// A command that cannot do its work, as a feature's might not.
    const LOCK_SCREEN: Command =
        Command::new("lock_screen", "Lock Screen", IconName::Settings, |_| {
            anyhow::bail!("the session did not answer")
        });

    #[gpui_kit::test]
    fn enter_reports_a_command_that_failed(cx: &mut TestAppContext) {
        let catalog = Catalog::with_items(vec![Arc::new(SearchItem::from_command(LOCK_SCREEN))]);
        let handle = open_launcher_with(cx, catalog);
        // The launcher stays open, and says why.
        act(cx, handle, |window, cx| window.press("enter", cx)).unwrap();
        cx.update_window(handle, |_, window, _| {
            assert_eq!(
                window.find("error").label(),
                Some("Could not open “Lock Screen”: the session did not answer")
            );
        })
        .unwrap();
        // Nor does it count as run.
        cx.update(|cx| {
            let lock_screen = ItemId::new(COMMAND, LOCK_SCREEN.id());
            assert_eq!(usage::get(cx).score(&lock_screen, SystemTime::now()), 0.);
        });
    }

    /// A command with no page to show, as a feature's might have none.
    const SHOW_NOTES: Command = Command::page("show_notes", "Notes", IconName::Settings, |_, _| {
        anyhow::bail!("the notes folder is missing")
    });

    #[gpui_kit::test]
    fn enter_reports_a_page_that_could_not_be_shown(cx: &mut TestAppContext) {
        let catalog = Catalog::with_items(vec![Arc::new(SearchItem::from_command(SHOW_NOTES))]);
        let handle = open_launcher_with(cx, catalog);
        // The launcher stays on the search, and says why.
        act(cx, handle, |window, cx| window.press("enter", cx)).unwrap();
        cx.update_window(handle, |_, window, _| {
            assert!(window.try_find("page-title").is_none());
            assert_eq!(rows(window), ["Notes"]);
            assert_eq!(
                window.find("error").label(),
                Some("Could not open “Notes”: the notes folder is missing")
            );
        })
        .unwrap();
    }

    /// Counts how often the launcher said it was about to open.
    #[derive(Default)]
    struct Told(usize);

    impl Global for Told {}

    #[gpui_kit::test]
    fn a_feature_is_told_right_before_the_launcher_opens(cx: &mut TestAppContext) {
        cx.update(|cx| {
            set_up(&[|cx| cx.default_global::<Told>().0 += 1], cx);
            assert!(cx.try_global::<Told>().is_none());

            super::show(Trigger::Hotkey, cx);
            assert_eq!(cx.global::<Told>().0, 1);
            assert_eq!(cx.windows().len(), 1);

            // Already open: nothing takes focus from another app.
            super::show(Trigger::Hotkey, cx);
            assert_eq!(cx.global::<Told>().0, 1);

            assert!(super::close(cx));
            super::show(Trigger::Tray, cx);
            assert_eq!(cx.global::<Told>().0, 2);
        });
    }

    /// A page that shows nothing, as a feature's would show its own.
    struct History;

    impl EventEmitter<PageEvent> for History {}

    impl Render for History {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            Empty
        }
    }

    /// The page [`SHOW_HISTORY`] opened last, for a test to speak for.
    struct OpenHistory(Entity<History>);

    impl Global for OpenHistory {}

    const SHOW_HISTORY: Command = Command::page(
        "show_history",
        "Clipboard History",
        IconName::Settings,
        |_, cx| {
            let history = cx.new(|_| History);
            cx.set_global(OpenHistory(history.clone()));
            Ok(Page::new(history))
        },
    );

    /// Opens the launcher on the page of [`SHOW_HISTORY`].
    fn open_history(cx: &mut TestAppContext) -> AnyWindowHandle {
        let catalog = Catalog::with_items(vec![
            app("Files"),
            Arc::new(SearchItem::from_command(SHOW_HISTORY)),
        ]);
        let handle = open_launcher_with(cx, catalog);
        act(cx, handle, |window, cx| window.input("history", cx)).unwrap();
        act(cx, handle, |window, cx| window.press("enter", cx)).unwrap();
        cx.update_window(handle, |_, window, _| {
            assert_eq!(window.find("page-title").label(), Some("Clipboard History"));
        })
        .unwrap();
        handle
    }

    /// Has the open page ask `event` of the launcher.
    fn ask(cx: &mut TestAppContext, event: PageEvent) {
        cx.update(|cx| {
            let history = cx.global::<OpenHistory>().0.clone();
            history.update(cx, |_, cx| cx.emit(event));
        });
    }

    #[gpui_kit::test]
    fn a_page_leads_back_to_the_search_when_it_asks_to(cx: &mut TestAppContext) {
        let handle = open_history(cx);
        ask(cx, PageEvent::Back);
        // The search is as it was, and can be typed in again.
        act(cx, handle, |_, _| ()).unwrap();
        cx.update_window(handle, |_, window, _| {
            assert!(window.try_find("page-title").is_none());
            assert_eq!(rows(window), ["Clipboard History"]);
        })
        .unwrap();
        act(cx, handle, |window, cx| window.input("zzz", cx)).unwrap();
        cx.update_window(handle, |_, window, _| {
            assert_eq!(
                window.find("empty-state").label(),
                Some("No results for “historyzzz”")
            );
        })
        .unwrap();

        // No longer shown, the page is no longer heard.
        ask(cx, PageEvent::Close);
        act(cx, handle, |_, _| ()).unwrap();
    }

    #[gpui_kit::test]
    fn a_page_closes_the_launcher_when_it_asks_to(cx: &mut TestAppContext) {
        let handle = open_history(cx);
        ask(cx, PageEvent::Close);
        assert!(act(cx, handle, |_, _| ()).is_err());
    }

    #[gpui_kit::test]
    fn the_settings_command_opens_the_settings_window(cx: &mut TestAppContext) {
        let catalog = Catalog::with_items(vec![
            app("Settings"),
            Arc::new(SearchItem::from_command(OPEN_SETTINGS)),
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

    const SELECT_ALL: &str = if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    };
    const COPY: &str = if cfg!(target_os = "macos") {
        "cmd-c"
    } else {
        "ctrl-c"
    };

    fn open_selected_text(cx: &mut TestAppContext, reading: Reading) -> AnyWindowHandle {
        cx.update(|cx| hermit_selection::init_for_test(reading, cx));
        let catalog = Catalog::with_items(vec![
            app("Files"),
            Arc::new(SearchItem::from_command(
                hermit_selection::SHOW_SELECTED_TEXT,
            )),
        ]);
        let handle = open_launcher_with(cx, catalog);
        act(cx, handle, |window, cx| window.input("selected", cx)).unwrap();
        act(cx, handle, |window, cx| window.press("enter", cx)).unwrap();
        handle
    }

    #[gpui_kit::test]
    fn the_selected_text_command_shows_the_text_and_escape_returns(cx: &mut TestAppContext) {
        let text = "{\n  \"name\": \"Hermit\"\n}";
        let handle = open_selected_text(cx, Reading::Text(text.into()));
        cx.update_window(handle, |_, window, _| {
            assert_eq!(window.find("page-title").label(), Some("Selected Text"));
            assert!(window.try_find("no-selected-text").is_none());
        })
        .unwrap();

        // The page has the keyboard, and shows the text: all of it can be copied.
        act(cx, handle, |window, cx| {
            window.press(SELECT_ALL, cx);
            window.press(COPY, cx);
        })
        .unwrap();
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied.as_deref(), Some(text));

        // It cannot be typed over.
        act(cx, handle, |window, cx| {
            window.input("x", cx);
            window.press(SELECT_ALL, cx);
            window.press(COPY, cx);
        })
        .unwrap();
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied.as_deref(), Some(text));

        // Escape leads back to the search as it was, which can be typed in again.
        act(cx, handle, |window, cx| window.press("escape", cx)).unwrap();
        cx.update_window(handle, |_, window, _| {
            assert_eq!(rows(window), ["Selected Text"]);
        })
        .unwrap();
        act(cx, handle, |window, cx| window.input("zzz", cx)).unwrap();
        cx.update_window(handle, |_, window, _| {
            assert_eq!(
                window.find("empty-state").label(),
                Some("No results for “selectedzzz”")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn the_selected_text_command_says_when_there_is_none(cx: &mut TestAppContext) {
        let handle = open_selected_text(cx, Reading::Nothing);
        cx.update_window(handle, |_, window, _| {
            let message = window.find("no-selected-text").label().map(str::to_owned);
            assert!(message.is_some_and(|message| message.starts_with("No selected text found.")),);
        })
        .unwrap();
        // Escape works there too.
        act(cx, handle, |window, cx| window.press("escape", cx)).unwrap();
        cx.update_window(handle, |_, window, _| {
            assert_eq!(rows(window), ["Selected Text"]);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn an_item_opened_before_ranks_above_an_equal_match(cx: &mut TestAppContext) {
        let catalog = Catalog::with_items(vec![
            app("Settings"),
            Arc::new(SearchItem::from_command(OPEN_SETTINGS)),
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
}

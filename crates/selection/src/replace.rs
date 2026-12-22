//! Putting text in the place of the selected text.
//!
//! Every platform goes through the same steps, which are here: Hermit gets
//! out of the way, the app the user was in gets focus back, the text is pasted
//! into it by way of the clipboard, it is checked that the app took it, and
//! the clipboard gets back what it held. What differs is behind [`Target`].

use std::convert::Infallible;
use std::pin::pin;
use std::rc::Rc;
use std::time::Duration;

use anyhow::Context as _;
use futures::FutureExt as _;
use futures::channel::oneshot;
use futures::lock::Mutex;
use gpui_kit::{App, AppContext as _, AsyncApp, ClipboardItem, Global, Task};

use crate::Source;

/// How long the user's app may take to get focus back, and how often to look.
const FOCUS_TIMEOUT: Duration = Duration::from_secs(2);
const FOCUS_INTERVAL: Duration = Duration::from_millis(10);

/// How long the app may take to put pasted text in place, and how often to
/// look whether it did.
const PASTE_TIMEOUT: Duration = Duration::from_secs(1);
const PASTE_INTERVAL: Duration = Duration::from_millis(50);

/// How long the clipboard keeps the text once the app is known to have read
/// it, as some apps read it more than once for one paste.
const TAKEN_TIME: Duration = Duration::from_millis(300);

/// The same when nothing tells whether the app has read it. An app that takes
/// longer would paste what the clipboard held before. Waiting costs little:
/// the user does not notice, and what they copy meanwhile stays.
const UNKNOWN_TIME: Duration = Duration::from_secs(3);

/// What came of replacing the selected text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Replacement {
    /// The text was pasted into the app. Not every app says whether it took
    /// it: it may still have ignored the paste.
    Replaced,
    /// The app still has its own text.
    NotReplaced {
        reason: Reason,
        /// Whether the new text is on the clipboard, for the user to paste. It
        /// is wherever Hermit can put it there without having focus.
        is_copied: bool,
    },
}

/// Why the text was not replaced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// The user has not allowed Hermit to type in other apps: they turned down
    /// what the desktop asked them (Linux), or have not allowed Hermit under
    /// Privacy & Security → Accessibility in System Settings (macOS).
    NotAllowed,
    /// It could not be done, or the app did not take the text. The log says
    /// why.
    Failed,
}

/// Puts `text` in the place of the text selected in the app last
/// [noted](crate::note_source), once Hermit has closed its window.
///
/// Call it from a page in the launcher when the user confirms, and have the
/// page close the launcher right after:
///
/// ```ignore
/// fn confirm(&mut self, _: &Confirm, _: &mut Window, cx: &mut Context<Self>) {
///     let replaced = hermit_selection::replace(self.corrected.clone(), cx);
///     // Not kept in the page, which is gone by the time there is an outcome.
///     cx.spawn(async move |_, cx| {
///         if let Replacement::NotReplaced { is_copied, .. } = replaced.await {
///             // Tell the user, and whether the text is on the clipboard.
///         }
///     })
///     .detach();
///     cx.emit(PageEvent::Close);
/// }
/// ```
///
/// Nothing is pasted before Hermit's windows have lost focus. When they do not
/// within two seconds, as when the page forgot to close, it gives up.
///
/// The text is on the clipboard only for the moment the app needs to paste
/// it, marked so that clipboard histories leave it out. Then what was there
/// before comes back, unless the user or an app copied something meanwhile.
/// Some of it does not, and leaves the clipboard empty rather than with less
/// than there was, or with a password that would stay:
///
/// - what a password manager marked as secret: it clears that after a while,
///   but would not recognize it any more;
/// - what the app that holds it does not hand over in time;
/// - on GNOME, what was there at the first replacement since Hermit started,
///   as the clipboard is out of reach until the user allows it.
///
/// When the text could not be replaced, it stays on the clipboard instead, so
/// that the user can paste it.
///
/// Dropping the task gives up on hearing the outcome only: the text is still
/// replaced. A later call takes over from one that has not pasted yet.
pub fn replace(text: String, cx: &mut App) -> Task<Replacement> {
    let turn = Turn::next(cx);

    #[cfg(any(test, feature = "test-support"))]
    if let Some(target) = crate::fake::target(cx) {
        return start(target, text, turn, cx);
    }
    let target = cx
        .try_global::<Source>()
        .and_then(|source| source.0.as_ref())
        .map(|source| source.target(cx));
    match target {
        Some(target) => start(target, text, turn, cx),
        None => {
            tracing::warn!("could not replace the selected text: no app was noted");
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            Task::ready(Replacement::NotReplaced {
                reason: Reason::Failed,
                is_copied: true,
            })
        }
    }
}

/// The app whose text is replaced, and the clipboard it goes through, as each
/// platform gets at them.
pub(crate) trait Target: 'static {
    /// Called at once, while Hermit still has focus, for what cannot be done
    /// without.
    fn start(&mut self, _text: &str, _: &mut App) {}

    /// Makes sure Hermit may paste into the app, asking the user if need be.
    async fn prepare(&mut self, cx: &mut AsyncApp) -> Result<(), Obstacle>;

    /// Whether the app has focus, and no key is held that would change what
    /// the paste does. Helps it get focus back from Hermit. Asked again and
    /// again, and only while no window of Hermit's has focus.
    fn is_ready(&mut self) -> bool;

    /// How long the app must have been ready before it is pasted into.
    fn settle_time(&self) -> Duration;

    /// The text selected in the app, or `None` when it does not say.
    async fn selected_text(&mut self, cx: &mut AsyncApp) -> Option<String>;

    /// Puts `text` on the clipboard for the app to paste, and remembers what
    /// was there.
    async fn lend_clipboard(&mut self, text: &str, cx: &mut AsyncApp) -> anyhow::Result<()>;

    /// Has the app paste what is on the clipboard.
    async fn paste(&mut self, cx: &mut AsyncApp) -> anyhow::Result<()>;

    /// Waits until an app has read the text from the clipboard since the
    /// paste. `Some(false)` when none did in a time that suffices, and `None`
    /// when there is no telling.
    async fn was_read(&mut self, cx: &mut AsyncApp) -> Option<bool>;

    /// Puts back what was on the clipboard before it was
    /// [lent](Self::lend_clipboard), unless it holds something else by now.
    async fn give_clipboard_back(&mut self, cx: &mut AsyncApp);

    /// Leaves `text` on the clipboard, for the user to paste. Returns whether
    /// it is there.
    async fn leave_on_clipboard(&mut self, text: &str, cx: &mut AsyncApp) -> bool;

    /// Gives up what [`prepare`](Self::prepare) got and the next replacement
    /// has no use for.
    async fn finish(self, cx: &mut AsyncApp);
}

/// What kept the text from being replaced.
#[derive(Debug)]
pub(crate) enum Obstacle {
    #[cfg_attr(
        target_os = "windows",
        allow(dead_code, reason = "Windows has no permission to ask for")
    )]
    NotAllowed,
    Other(anyhow::Error),
}

impl From<anyhow::Error> for Obstacle {
    fn from(error: anyhow::Error) -> Self {
        Self::Other(error)
    }
}

/// Held for a replacement until the next one is asked for, which takes over.
struct Turn(oneshot::Receiver<Infallible>);

/// Ends the turn of the last replacement when it is dropped.
struct LastTurn {
    _end: oneshot::Sender<Infallible>,
}

impl Global for LastTurn {}

impl Turn {
    fn next(cx: &mut App) -> Self {
        let (end, turn) = oneshot::channel();
        cx.set_global(LastTurn { _end: end });
        Self(turn)
    }

    fn is_over(&mut self) -> bool {
        self.0.try_recv().is_err()
    }

    /// What `future` gives, unless the turn is over before.
    async fn unless_over<T>(&mut self, future: impl Future<Output = T>) -> anyhow::Result<T> {
        futures::select_biased! {
            // Fused anew, as a turn that was over from the start would be
            // skipped.
            _ = (&mut self.0).fuse() => Err(anyhow::anyhow!(TURN_IS_OVER)),
            output = pin!(future.fuse()) => Ok(output),
        }
    }
}

const TURN_IS_OVER: &str = "another text is to be pasted instead";

/// Held by a replacement for as long as it is at work, so that the next one
/// finds the clipboard as the user left it.
#[derive(Clone, Default)]
struct AtWork(Rc<Mutex<()>>);

impl Global for AtWork {}

/// Replaces the text in the background. The task only hears of the outcome.
fn start(mut target: impl Target, text: String, mut turn: Turn, cx: &mut App) -> Task<Replacement> {
    target.start(&text, cx);
    let at_work = cx.default_global::<AtWork>().clone();
    let (done, outcome) = oneshot::channel();
    cx.spawn(async move |cx| {
        let not_replaced = |reason, is_copied| Replacement::NotReplaced { reason, is_copied };
        // The one before may only just have pasted. Its turn is over, so it
        // does not take long.
        let Ok(_at_work) = turn.unless_over(at_work.0.lock()).await else {
            tracing::info!("the selected text is not replaced: {TURN_IS_OVER}");
            done.send(not_replaced(Reason::Failed, false)).ok();
            return;
        };

        let result = run(&mut target, &text, &mut turn, cx).await;
        // Sending fails when no one waits for the outcome.
        match result {
            Ok(lend_time) => {
                done.send(Replacement::Replaced).ok();
                let timer = cx.background_executor().timer(lend_time);
                turn.unless_over(timer).await.ok();
                target.give_clipboard_back(cx).await;
            }
            Err(obstacle) => {
                let reason = match obstacle {
                    Obstacle::NotAllowed => {
                        tracing::info!("Hermit may not replace the selected text");
                        Reason::NotAllowed
                    }
                    Obstacle::Other(error) => {
                        tracing::warn!("could not replace the selected text: {error:#}");
                        Reason::Failed
                    }
                };
                let is_copied = if turn.is_over() {
                    // The user has moved on to another text.
                    target.give_clipboard_back(cx).await;
                    false
                } else {
                    target.leave_on_clipboard(&text, cx).await
                };
                done.send(not_replaced(reason, is_copied)).ok();
            }
        }
        target.finish(cx).await;
    })
    .detach();
    cx.foreground_executor().spawn(async move {
        outcome.await.unwrap_or(Replacement::NotReplaced {
            reason: Reason::Failed,
            is_copied: false,
        })
    })
}

/// Replaces the text, and returns how much longer the app may need it on the
/// clipboard.
async fn run(
    target: &mut impl Target,
    text: &str,
    turn: &mut Turn,
    cx: &mut AsyncApp,
) -> Result<Duration, Obstacle> {
    // Before preparing: that may open a dialog, which has no place over the
    // launcher, and would close it before it was done.
    wait_until(cx, Duration::ZERO, |cx| !has_focus(cx))
        .await
        .context("Hermit kept focus")?;
    // Not once the turn is over, nor any longer than that: a question to the
    // user that is still open could get the next text instead of their app.
    turn.unless_over(target.prepare(cx)).await??;

    let settle_time = target.settle_time();
    wait_until(cx, settle_time, |cx| !has_focus(cx) && target.is_ready())
        .await
        .context("the app did not get focus back")?;
    let before = target.selected_text(cx).await;
    // As late as possible, for the user's clipboard to be gone only shortly.
    target
        .lend_clipboard(text, cx)
        .await
        .context("putting the text on the clipboard")?;

    // That took a moment, in which the user may have gone on.
    if cx.update(|cx| has_focus(cx) || !target.is_ready()) {
        return Err(anyhow::anyhow!("the app lost focus again").into());
    }
    if turn.is_over() {
        return Err(anyhow::anyhow!(TURN_IS_OVER).into());
    }
    target.paste(cx).await.context("pasting")?;

    match before {
        // Where the old text and the new are the same, nothing will change.
        Some(before) if before != text => {
            confirm(target, &before, cx).await?;
            Ok(TAKEN_TIME)
        }
        _ => match target.was_read(cx).await {
            Some(true) => Ok(TAKEN_TIME),
            Some(false) => Err(anyhow::anyhow!("no app asked for the text").into()),
            None => Ok(UNKNOWN_TIME),
        },
    }
}

/// Waits until `before` is no longer what is selected, which says that the
/// app took what was pasted.
async fn confirm(
    target: &mut impl Target,
    before: &str,
    cx: &mut AsyncApp,
) -> Result<(), Obstacle> {
    let executor = cx.background_executor().clone();
    let deadline = executor.now() + PASTE_TIMEOUT;
    while target.selected_text(cx).await.as_deref() == Some(before) {
        if executor.now() >= deadline {
            return Err(anyhow::anyhow!("the app left its text as it was").into());
        }
        executor.timer(PASTE_INTERVAL).await;
    }
    Ok(())
}

/// Waits until `is_met` has held for as long as `hold`. Fails when it does
/// not come to that in time.
async fn wait_until(
    cx: &mut AsyncApp,
    hold: Duration,
    mut is_met: impl FnMut(&mut App) -> bool,
) -> anyhow::Result<()> {
    let executor = cx.background_executor().clone();
    let deadline = executor.now() + FOCUS_TIMEOUT;
    let mut met_since = None;
    loop {
        let is_met = cx.update(&mut is_met);
        let now = executor.now();
        if is_met {
            if now - *met_since.get_or_insert(now) >= hold {
                return Ok(());
            }
        } else {
            met_since = None;
        }
        anyhow::ensure!(now < deadline, "waited for {FOCUS_TIMEOUT:?}");
        executor.timer(FOCUS_INTERVAL).await;
    }
}

/// What `future` gives, or `None` when that takes longer than `limit`.
pub(crate) async fn within<T>(
    limit: Duration,
    future: impl Future<Output = T>,
    cx: &AsyncApp,
) -> Option<T> {
    let timer = cx.background_executor().timer(limit);
    futures::select_biased! {
        output = pin!(future.fuse()) => Some(output),
        () = pin!(timer.fuse()) => None,
    }
}

/// Copies `text` as GPUI does, for a platform where that works without focus.
/// Returns whether it is there.
#[cfg(not(target_os = "linux"))]
pub(crate) fn copy(text: &str, cx: &mut AsyncApp) -> bool {
    cx.update(|cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        // GPUI does not say when another app kept it from the clipboard.
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        copied.as_deref() == Some(text)
    })
}

/// Whether a window of Hermit's has focus.
fn has_focus(cx: &mut App) -> bool {
    cx.windows().into_iter().any(|window| {
        // Fails when the window has closed.
        cx.update_window(window, |_, window, _| window.is_window_active())
            .unwrap_or(false)
    })
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::time::Duration;

    use gpui_kit::{
        AnyWindowHandle, AppContext as _, AsyncApp, ClipboardItem, Context, Empty, IntoElement,
        Render, Task, TestAppContext, Window, WindowOptions,
    };

    use super::{
        FOCUS_TIMEOUT, Obstacle, Reason, Replacement, TAKEN_TIME, Target, Turn, UNKNOWN_TIME, start,
    };
    use crate::{Reading, init_for_test, replace, replaced_for_test, set_replacement_for_test};

    /// The text is not replaced, but on the clipboard.
    const FAILED: Replacement = Replacement::NotReplaced {
        reason: Reason::Failed,
        is_copied: true,
    };
    const NOT_ALLOWED: Replacement = Replacement::NotReplaced {
        reason: Reason::NotAllowed,
        is_copied: true,
    };
    /// The user has moved on to another text, which is on the clipboard.
    const SUPERSEDED: Replacement = Replacement::NotReplaced {
        reason: Reason::Failed,
        is_copied: false,
    };

    /// The steps when all goes well.
    const DONE: [&str; 5] = ["prepare", "lend", "paste", "give back", "finish"];

    /// An app that does what the test set it up to, and notes the steps.
    #[derive(Clone)]
    struct App {
        steps: Rc<RefCell<Vec<&'static str>>>,
        /// Why Hermit may not paste into it.
        obstacle: Rc<RefCell<Option<Obstacle>>>,
        is_ready: Rc<Cell<bool>>,
        settle_time: Duration,
        selected: Rc<RefCell<Option<String>>>,
        /// What is selected once it was pasted into.
        selected_after: Option<String>,
        can_paste: bool,
        /// Whether it is known to have read the clipboard.
        was_read: Option<bool>,
        /// Whether it loses focus while it is asked what is selected.
        is_left: bool,
        /// How long the user takes to allow it.
        question: Duration,
    }

    impl App {
        /// One that takes what is pasted.
        fn new() -> Self {
            Self {
                steps: Rc::default(),
                obstacle: Rc::default(),
                is_ready: Rc::new(Cell::new(true)),
                settle_time: Duration::ZERO,
                selected: Rc::new(RefCell::new(Some("teh".into()))),
                selected_after: None,
                can_paste: true,
                was_read: Some(true),
                is_left: false,
                question: Duration::ZERO,
            }
        }

        fn steps(&self) -> Vec<&'static str> {
            self.steps.borrow().clone()
        }

        /// Replaces what is selected in it with "the".
        fn replace(&self, cx: &mut TestAppContext) -> Task<Replacement> {
            cx.update(|cx| {
                let turn = Turn::next(cx);
                start(self.clone(), "the".into(), turn, cx)
            })
        }
    }

    impl Target for App {
        async fn prepare(&mut self, cx: &mut AsyncApp) -> Result<(), Obstacle> {
            self.steps.borrow_mut().push("prepare");
            if !self.question.is_zero() {
                cx.background_executor().timer(self.question).await;
            }
            self.obstacle.take().map_or(Ok(()), Err)
        }

        fn is_ready(&mut self) -> bool {
            self.is_ready.get()
        }

        fn settle_time(&self) -> Duration {
            self.settle_time
        }

        async fn selected_text(&mut self, _: &mut AsyncApp) -> Option<String> {
            if self.is_left {
                self.is_ready.set(false);
            }
            self.selected.borrow().clone()
        }

        async fn lend_clipboard(&mut self, text: &str, _: &mut AsyncApp) -> anyhow::Result<()> {
            assert_eq!(text, "the");
            self.steps.borrow_mut().push("lend");
            Ok(())
        }

        async fn paste(&mut self, _: &mut AsyncApp) -> anyhow::Result<()> {
            self.steps.borrow_mut().push("paste");
            anyhow::ensure!(self.can_paste, "no such key");
            *self.selected.borrow_mut() = self.selected_after.clone();
            Ok(())
        }

        async fn was_read(&mut self, _: &mut AsyncApp) -> Option<bool> {
            self.was_read
        }

        async fn give_clipboard_back(&mut self, _: &mut AsyncApp) {
            self.steps.borrow_mut().push("give back");
        }

        async fn leave_on_clipboard(&mut self, text: &str, _: &mut AsyncApp) -> bool {
            assert_eq!(text, "the");
            self.steps.borrow_mut().push("leave");
            true
        }

        async fn finish(self, _: &mut AsyncApp) {
            self.steps.borrow_mut().push("finish");
        }
    }

    struct Launcher;

    impl Render for Launcher {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            Empty
        }
    }

    /// Opens a window of Hermit's, which has focus.
    fn open_launcher(cx: &mut TestAppContext) -> AnyWindowHandle {
        let handle = cx.update(|cx| {
            gpui_kit::init(cx);
            let (handle, _) =
                gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|_| Launcher))
                    .expect("open a window");
            handle
                .update(cx, |_, window, _| window.activate_window())
                .expect("the window is open");
            handle
        });
        cx.run_until_parked();
        assert!(cx.update(super::has_focus));
        handle
    }

    fn close(window: AnyWindowHandle, cx: &mut TestAppContext) {
        cx.update_window(window, |_, window, _| window.remove_window())
            .expect("the window is open");
    }

    fn pass(time: Duration, cx: &mut TestAppContext) {
        cx.executor().advance_clock(time);
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn nothing_happens_before_the_launcher_has_closed(cx: &mut TestAppContext) {
        let launcher = open_launcher(cx);
        let app = App::new();
        let _replaced = app.replace(cx);
        pass(Duration::from_millis(500), cx);
        assert!(app.steps().is_empty());

        close(launcher, cx);
        pass(Duration::from_millis(500), cx);
        assert_eq!(app.steps(), DONE);
    }

    #[gpui_kit::test]
    async fn a_launcher_that_stays_open_is_not_pasted_into(cx: &mut TestAppContext) {
        open_launcher(cx);
        let app = App::new();
        let replaced = app.replace(cx);
        pass(FOCUS_TIMEOUT, cx);
        assert_eq!(replaced.await, FAILED);
        assert_eq!(app.steps(), ["leave", "finish"]);
    }

    #[gpui_kit::test]
    fn the_text_is_replaced_when_no_one_waits_for_it(cx: &mut TestAppContext) {
        let app = App::new();
        drop(app.replace(cx));
        cx.run_until_parked();
        pass(TAKEN_TIME, cx);
        assert_eq!(app.steps(), DONE);
    }

    #[gpui_kit::test]
    fn the_app_must_have_had_focus_for_a_while(cx: &mut TestAppContext) {
        let app = App {
            settle_time: Duration::from_millis(100),
            ..App::new()
        };
        app.is_ready.set(false);
        let _replaced = app.replace(cx);
        pass(Duration::from_millis(50), cx);
        app.is_ready.set(true);
        pass(Duration::from_millis(60), cx);
        // The wait starts over.
        app.is_ready.set(false);
        pass(Duration::from_millis(20), cx);
        app.is_ready.set(true);
        pass(Duration::from_millis(60), cx);
        assert_eq!(app.steps(), ["prepare"]);
        pass(Duration::from_millis(60), cx);
        pass(TAKEN_TIME, cx);
        assert_eq!(app.steps(), DONE);
    }

    #[gpui_kit::test]
    async fn another_app_is_not_pasted_into(cx: &mut TestAppContext) {
        let app = App::new();
        app.is_ready.set(false);
        let replaced = app.replace(cx);
        pass(FOCUS_TIMEOUT, cx);
        assert_eq!(replaced.await, FAILED);
        assert_eq!(app.steps(), ["prepare", "leave", "finish"]);

        // Nor when the user goes there at the last moment.
        let app = App {
            is_left: true,
            ..App::new()
        };
        assert_eq!(app.replace(cx).await, FAILED);
        assert_eq!(app.steps(), ["prepare", "lend", "leave", "finish"]);
    }

    #[gpui_kit::test]
    async fn nothing_is_pasted_without_permission(cx: &mut TestAppContext) {
        let app = App::new();
        *app.obstacle.borrow_mut() = Some(Obstacle::NotAllowed);
        assert_eq!(app.replace(cx).await, NOT_ALLOWED);
        assert_eq!(app.steps(), ["prepare", "leave", "finish"]);

        *app.obstacle.borrow_mut() = Some(anyhow::anyhow!("no portal").into());
        assert_eq!(app.replace(cx).await, FAILED);
    }

    #[gpui_kit::test]
    async fn a_failed_paste_is_reported_and_cleaned_up_after(cx: &mut TestAppContext) {
        let app = App {
            can_paste: false,
            ..App::new()
        };
        assert_eq!(app.replace(cx).await, FAILED);
        cx.run_until_parked();
        assert_eq!(app.steps(), ["prepare", "lend", "paste", "leave", "finish"]);
    }

    #[gpui_kit::test]
    async fn an_app_that_leaves_its_text_as_it_was_did_not_replace_it(cx: &mut TestAppContext) {
        let app = App {
            selected_after: Some("teh".into()),
            ..App::new()
        };
        let replaced = app.replace(cx);
        cx.run_until_parked();
        for _ in 0..30 {
            pass(super::PASTE_INTERVAL, cx);
        }
        assert_eq!(replaced.await, FAILED);
    }

    #[gpui_kit::test]
    async fn text_that_was_right_already_counts_as_replaced(cx: &mut TestAppContext) {
        let app = App {
            selected: Rc::new(RefCell::new(Some("the".into()))),
            selected_after: Some("the".into()),
            ..App::new()
        };
        assert_eq!(app.replace(cx).await, Replacement::Replaced);
    }

    #[gpui_kit::test]
    async fn an_app_that_does_not_say_what_is_selected_is_trusted(cx: &mut TestAppContext) {
        let app = App {
            selected: Rc::default(),
            ..App::new()
        };
        assert_eq!(app.replace(cx).await, Replacement::Replaced);
    }

    #[gpui_kit::test]
    async fn a_later_text_takes_over_from_one_that_waits(cx: &mut TestAppContext) {
        let launcher = open_launcher(cx);
        let (first, second) = (App::new(), App::new());
        let first_replaced = first.replace(cx);
        let second_replaced = second.replace(cx);
        close(launcher, cx);
        pass(Duration::from_millis(500), cx);
        assert_eq!(first_replaced.await, SUPERSEDED);
        assert_eq!(second_replaced.await, Replacement::Replaced);
        // It does not even ask the user.
        assert!(first.steps().is_empty());
    }

    #[gpui_kit::test]
    async fn a_later_text_withdraws_the_question_of_an_earlier_one(cx: &mut TestAppContext) {
        let first = App {
            question: Duration::from_secs(60),
            ..App::new()
        };
        let first_replaced = first.replace(cx);
        cx.run_until_parked();
        assert_eq!(first.steps(), ["prepare"]);

        let second = App::new();
        assert_eq!(second.replace(cx).await, Replacement::Replaced);
        assert_eq!(first_replaced.await, SUPERSEDED);
        assert_eq!(first.steps(), ["prepare", "give back", "finish"]);
    }

    #[gpui_kit::test]
    async fn the_clipboard_comes_back_once_the_app_has_read_it(cx: &mut TestAppContext) {
        // Without word from the app, it gets longer.
        for (was_read, time) in [(Some(true), TAKEN_TIME), (None, UNKNOWN_TIME)] {
            let app = App {
                selected: Rc::default(),
                was_read,
                ..App::new()
            };
            // The outcome does not wait for the clipboard.
            assert_eq!(app.replace(cx).await, Replacement::Replaced);
            pass(time - Duration::from_millis(1), cx);
            assert_eq!(app.steps(), ["prepare", "lend", "paste"]);
            pass(Duration::from_millis(1), cx);
            assert_eq!(app.steps(), DONE);
        }
    }

    #[gpui_kit::test]
    async fn an_app_that_did_not_read_the_text_did_not_replace_it(cx: &mut TestAppContext) {
        let app = App {
            selected: Rc::default(),
            was_read: Some(false),
            ..App::new()
        };
        assert_eq!(app.replace(cx).await, FAILED);
        assert!(app.steps().contains(&"leave"));
    }

    #[gpui_kit::test]
    async fn the_clipboard_is_back_before_a_later_text_takes_it(cx: &mut TestAppContext) {
        let app = App::new();
        assert_eq!(app.replace(cx).await, Replacement::Replaced);
        // Shares the steps, and does not wait for the time to pass.
        assert_eq!(app.replace(cx).await, Replacement::Replaced);
        pass(TAKEN_TIME, cx);
        assert_eq!(app.steps(), [DONE, DONE].concat());
    }

    fn clipboard(cx: &mut TestAppContext) -> Option<String> {
        cx.read_from_clipboard().and_then(|item| item.text())
    }

    #[gpui_kit::test]
    async fn the_text_is_on_the_clipboard_when_no_app_was_noted(cx: &mut TestAppContext) {
        let replaced = cx.update(|cx| replace("the".into(), cx));
        assert_eq!(clipboard(cx).as_deref(), Some("the"));
        assert_eq!(replaced.await, FAILED);
    }

    #[gpui_kit::test]
    async fn a_test_sees_what_was_replaced_and_chooses_the_outcome(cx: &mut TestAppContext) {
        let launcher = open_launcher(cx);
        cx.update(|cx| init_for_test(Reading::Text("teh".into()), cx));
        let copied = ClipboardItem::new_string("copied before".into());
        cx.write_to_clipboard(copied);
        let replaced = cx.update(|cx| replace("the".into(), cx));
        cx.run_until_parked();
        // As for a real app, the launcher has to close first.
        assert!(cx.update(|cx| replaced_for_test(cx)).is_empty());
        close(launcher, cx);
        pass(Duration::from_millis(500), cx);
        assert_eq!(replaced.await, Replacement::Replaced);
        assert_eq!(cx.update(|cx| replaced_for_test(cx)), ["the"]);
        assert_eq!(clipboard(cx).as_deref(), Some("copied before"));

        for outcome in [NOT_ALLOWED, FAILED] {
            cx.update(|cx| set_replacement_for_test(outcome, cx));
            let replaced = cx.update(|cx| replace("then".into(), cx));
            assert_eq!(replaced.await, outcome);
            assert_eq!(cx.update(|cx| replaced_for_test(cx)), ["the"]);
            assert_eq!(clipboard(cx).as_deref(), Some("then"));
        }
        // Where the text could not be copied either.
        cx.write_to_clipboard(ClipboardItem::new_string("copied before".into()));
        cx.update(|cx| set_replacement_for_test(SUPERSEDED, cx));
        let replaced = cx.update(|cx| replace("then".into(), cx));
        assert_eq!(replaced.await, SUPERSEDED);
        assert_eq!(clipboard(cx).as_deref(), Some("copied before"));
    }
}

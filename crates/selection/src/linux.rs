//! Linux backend: Wayland's primary selection, and the portal's keyboard to
//! paste with.
//!
//! The app that holds the text writes it into a pipe. An app that hangs never
//! does, so the text is read in the background and only for so long.

mod clipboard;
mod keyboard;
mod remote_desktop;

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui_kit::{App, AsyncApp, ClipboardItem, Global, Subscription, Task};
use wl_clipboard_rs::paste::{self, ClipboardType, MimeType, Seat};

use self::clipboard::{Backend as _, Clipboard, DataControl, Entry, PortalClipboard};
use self::remote_desktop::{Keyboard, Token};
use crate::replace::{Obstacle, within};
use crate::{Reading, replace};

/// How long the portal or the compositor may take over one step, and the user
/// to answer whether Hermit may paste. After that, they have moved on.
const STEP_TIMEOUT: Duration = Duration::from_secs(5);
const ANSWER_TIMEOUT: Duration = Duration::from_secs(60);

/// How long to wait once Hermit no longer has focus, or the desktop's
/// question has been answered. Wayland does not say when the user's app has
/// focus again; it does as soon as the compositor has closed the window.
const SETTLE_TIME: Duration = Duration::from_millis(150);

/// How long the app that holds the text may take to hand all of it over.
const READ_TIMEOUT: Duration = Duration::from_secs(2);

/// How long the text is on the clipboard before it is pasted. A clipboard
/// manager reads it at once, so that what reads it later is the app.
const MANAGERS_TIME: Duration = Duration::from_millis(100);

/// How long the app may take to ask for the text once it was sent the paste.
const ASK_TIMEOUT: Duration = Duration::from_secs(3);

/// Nothing to note: the compositor keeps the selection, whichever app it is in.
pub(crate) struct Source;

impl Source {
    pub(crate) fn current() -> Option<Self> {
        Some(Self)
    }

    pub(crate) fn read(&self, cx: &App) -> Task<Reading> {
        let text = cx
            .background_executor()
            .spawn(async { text_on(ClipboardType::Primary) });
        cx.spawn(async move |cx| {
            let text = match text.await {
                Ok(text) => text,
                Err(Unavailable) => cx.update(|cx| {
                    // Waits for the other app on the main thread, for up to
                    // four seconds; GPUI has no other way.
                    cx.read_from_primary().and_then(|item| item.text())
                }),
            };
            Reading::from_text(text)
        })
    }

    pub(crate) fn target(&self, cx: &App) -> Target {
        Target {
            layout: cx.keyboard_layout().name().to_owned(),
            paste_key: None,
            session: None,
            is_session_suspect: false,
            clipboard: None,
            is_copied: false,
            lent: None,
        }
    }
}

/// What the first replacement opens and the later ones use too.
#[derive(Default)]
struct Kept {
    data_control: Option<Arc<DataControl>>,
    /// Only one that the user allowed.
    session: Option<Session>,
    /// Hears when that is ended from outside. Goes with it: when Hermit closes
    /// the session itself, there is nothing to hear.
    watch: Option<Task<()>>,
    /// Closes the session when Hermit quits.
    on_quit: Option<Subscription>,
}

impl Global for Kept {}

/// A session with the portal that may type.
#[derive(Clone)]
struct Session {
    keyboard: Arc<Keyboard>,
    /// Where the clipboard is part of it, and the user allowed that.
    clipboard: Option<Arc<PortalClipboard>>,
}

impl Session {
    fn is(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.keyboard, &other.keyboard)
    }
}

impl Kept {
    /// The clipboard, where the compositor lets an app without focus at it.
    fn data_control(&mut self) -> Option<Arc<DataControl>> {
        if self.data_control.as_ref().is_none_or(|it| it.is_closed()) {
            self.data_control = DataControl::open()
                .inspect_err(|error| tracing::info!("no clipboard in the background: {error:#}"))
                .ok()
                .map(Arc::new);
        }
        self.data_control.clone()
    }

    /// Keeps `session` until Hermit quits, or it is ended from outside.
    fn keep(session: Session, cx: &mut App) {
        let kept = session.clone();
        let watch = cx.spawn(async move |cx| {
            kept.keyboard.closed().await;
            tracing::info!("the remote desktop session was ended");
            cx.update(|cx| Self::forget(&kept, cx));
        });
        let this = cx.default_global::<Self>();
        this.session = Some(session);
        this.watch = Some(watch);
        if cx.global::<Self>().on_quit.is_none() {
            let on_quit = cx.on_app_quit(|cx| {
                let session = cx.global_mut::<Self>().session.take();
                async move {
                    if let Some(session) = session {
                        session.keyboard.close().await;
                    }
                }
            });
            cx.global_mut::<Self>().on_quit = Some(on_quit);
        }
    }

    fn forget(session: &Session, cx: &mut App) {
        let this = cx.default_global::<Self>();
        if this.session.take_if(|kept| kept.is(session)).is_some() {
            this.watch = None;
        }
    }
}

/// Whichever app has focus once Hermit's windows and the desktop's question
/// are gone: Wayland does not say which that is, but it is the one the user
/// was in, unless they went elsewhere in that moment.
pub(crate) struct Target {
    /// The name of the keyboard layout the user had in the launcher.
    layout: String,
    paste_key: Option<i32>,
    session: Option<Session>,
    /// Whether the session did not do what it was asked.
    is_session_suspect: bool,
    /// `None` when Hermit cannot get at it now.
    clipboard: Option<Clipboard>,
    /// Whether the text was copied while Hermit still had focus.
    is_copied: bool,
    lent: Option<Lent>,
}

/// What is on the clipboard for the app to paste.
struct Lent {
    entry: Arc<Entry>,
    /// When it was asked for.
    reads: mpsc::UnboundedReceiver<Instant>,
    /// When the app was sent the paste.
    pasted_at: Option<Instant>,
    /// What to put there afterwards.
    before: Option<Arc<Entry>>,
}

impl Target {
    async fn session(&mut self, cx: &mut AsyncApp) -> Result<Session, Obstacle> {
        let kept = cx.update(|cx| cx.default_global::<Kept>().session.clone());
        if let Some(session) = kept {
            let is_open = within(STEP_TIMEOUT, session.keyboard.is_open(), cx).await;
            if is_open == Some(true) {
                return Ok(session);
            }
            cx.update(|cx| Kept::forget(&session, cx));
        }

        let opened = within(STEP_TIMEOUT, Keyboard::open(), cx).await;
        let keyboard = opened
            .context("the portal did not answer")?
            .context("opening a remote desktop session")?;
        // Noted before it is allowed anything, so it is closed in any case,
        // and the desktop's question with it.
        let session = self.session.insert(Session {
            keyboard: Arc::new(keyboard),
            clipboard: None,
        });
        // KDE gives a remembered permission only to the same request, so the
        // clipboard is asked for only where there is no other way to it.
        let executor = self
            .clipboard
            .is_none()
            .then(|| cx.background_executor().clone());
        let token = Token::new();
        let allowed = session.keyboard.allow(&token, executor);
        let clipboard = within(ANSWER_TIMEOUT, allowed, cx)
            .await
            .context("the user did not answer")??;
        session.clipboard = clipboard.map(Arc::new);
        let session = session.clone();
        cx.update(|cx| Kept::keep(session.clone(), cx));
        Ok(session)
    }
}

impl replace::Target for Target {
    /// GNOME lets Hermit copy only while it has focus, until the user allows
    /// it more. So there, the text is copied now, in case they do not.
    fn start(&mut self, text: &str, cx: &mut App) {
        let kept = cx.default_global::<Kept>();
        self.clipboard = kept.data_control().map(Clipboard::DataControl);
        let is_in_session = kept
            .session
            .as_ref()
            .is_some_and(|session| session.clipboard.is_some());
        if self.clipboard.is_none() && !is_in_session {
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
            self.is_copied = true;
        }
    }

    async fn prepare(&mut self, cx: &mut AsyncApp) -> Result<(), Obstacle> {
        let layout = self.layout.clone();
        let paste_key = cx
            .background_executor()
            .spawn(async move { keyboard::paste_key(&layout) });

        let session = self.session(cx).await?;
        if self.clipboard.is_none() {
            self.clipboard = session.clipboard.clone().map(Clipboard::Portal);
        }
        self.session = Some(session);
        let paste_key = within(STEP_TIMEOUT, paste_key, cx)
            .await
            .context("the compositor did not send its keymap")?;
        self.paste_key = Some(paste_key);
        Ok(())
    }

    fn is_ready(&mut self) -> bool {
        true
    }

    fn settle_time(&self) -> Duration {
        SETTLE_TIME
    }

    /// The primary selection would not tell: it outlives the text it was made
    /// from, so it stays as it was when that is replaced.
    async fn selected_text(&mut self, _: &mut AsyncApp) -> Option<String> {
        None
    }

    async fn lend_clipboard(&mut self, text: &str, cx: &mut AsyncApp) -> anyhow::Result<()> {
        let Some(clipboard) = self.clipboard.clone() else {
            // The user did not allow it. The text is there already, unless the
            // clipboard was to be that of a session that has ended since.
            anyhow::ensure!(self.is_copied, "the desktop does not allow the clipboard");
            return Ok(());
        };
        let before = {
            let clipboard = clipboard.clone();
            let saved = cx
                .background_executor()
                .spawn(async move { clipboard::save(&clipboard).await });
            within(STEP_TIMEOUT, saved, cx).await.flatten()
        };
        let (entry, reads) = Entry::temporary(text);
        self.lent = Some(Lent {
            entry: entry.clone(),
            reads,
            pasted_at: None,
            before,
        });
        within(STEP_TIMEOUT, clipboard.set(Some(entry)), cx)
            .await
            .context("the desktop did not answer")??;
        cx.background_executor().timer(MANAGERS_TIME).await;
        Ok(())
    }

    async fn paste(&mut self, cx: &mut AsyncApp) -> anyhow::Result<()> {
        let session = self.session.as_ref().context("no session is open")?;
        let paste_key = self.paste_key.context("no key was looked up")?;
        if let (Some(clipboard), Some(lent)) = (&self.clipboard, &mut self.lent) {
            // The user may have copied something else in this very moment.
            let is_there = within(STEP_TIMEOUT, clipboard::holds(clipboard, &lent.entry), cx).await;
            anyhow::ensure!(
                is_there == Some(true),
                "the clipboard no longer holds the text"
            );
            lent.pasted_at = Some(Instant::now());
        }
        self.is_session_suspect = true;
        session
            .keyboard
            .press(keyboard::CTRL, paste_key, cx)
            .await?;
        self.is_session_suspect = false;
        Ok(())
    }

    async fn was_read(&mut self, cx: &mut AsyncApp) -> Option<bool> {
        let lent = self.lent.as_mut()?;
        let pasted_at = lent.pasted_at?;
        let mut was_read_before = false;
        let read = async {
            while let Some(read_at) = lent.reads.next().await {
                if read_at >= pasted_at {
                    return;
                }
                was_read_before = true;
            }
        };
        if within(ASK_TIMEOUT, read, cx).await.is_some() {
            return Some(true);
        }
        if was_read_before {
            // By a clipboard manager, or by an app that reads what is copied
            // before anyone pastes it.
            return None;
        }
        self.is_session_suspect = true;
        Some(false)
    }

    async fn give_clipboard_back(&mut self, cx: &mut AsyncApp) {
        let (Some(clipboard), Some(lent)) = (&self.clipboard, self.lent.take()) else {
            return;
        };
        let given_back = async {
            if clipboard::holds(clipboard, &lent.entry).await {
                clipboard.set(lent.before).await?;
            }
            anyhow::Ok(())
        };
        match within(STEP_TIMEOUT, given_back, cx).await {
            Some(Ok(())) => {}
            Some(Err(error)) => tracing::warn!("could not give the clipboard back: {error:#}"),
            None => tracing::warn!("could not give the clipboard back in time"),
        }
    }

    async fn leave_on_clipboard(&mut self, text: &str, cx: &mut AsyncApp) -> bool {
        let Some(clipboard) = &self.clipboard else {
            return self.is_copied;
        };
        let lent = self.lent.take();
        let left = async {
            if let Some(lent) = lent
                && !clipboard::holds(clipboard, &lent.entry).await
            {
                // What the user copied meanwhile matters more to them.
                return false;
            }
            let entry = Entry::text(text);
            clipboard.set(Some(entry.clone())).await.is_ok()
                && clipboard::holds(clipboard, &entry).await
        };
        let is_left = within(STEP_TIMEOUT, left, cx).await == Some(true);
        if is_left && matches!(clipboard, Clipboard::Portal(_)) {
            // It would go with the session.
            self.is_session_suspect = false;
        }
        is_left
    }

    async fn finish(self, cx: &mut AsyncApp) {
        let Some(session) = self.session else {
            return;
        };
        let is_kept = cx.update(|cx| {
            if self.is_session_suspect {
                Kept::forget(&session, cx);
            }
            let kept = &cx.default_global::<Kept>().session;
            kept.as_ref().is_some_and(|kept| kept.is(&session))
        });
        if !is_kept
            && within(STEP_TIMEOUT, session.keyboard.close(), cx)
                .await
                .is_none()
        {
            tracing::debug!("the portal did not close the remote desktop session in time");
        }
    }
}

/// The compositor does not let apps read the selection in the background.
/// GNOME does not: there, only the focused app is told of it, through GPUI.
struct Unavailable;

/// The text on `clipboard`, of which the primary one holds the selected text.
/// `None` when there is none or it did not arrive.
fn text_on(clipboard: ClipboardType) -> Result<Option<String>, Unavailable> {
    use paste::Error::{ClipboardEmpty, NoMimeType, NoSeats};

    let contents = paste::get_contents(clipboard, Seat::Unspecified, MimeType::Text);
    match contents {
        Ok((pipe, _)) => {
            match clipboard::read_until(pipe, Instant::now() + READ_TIMEOUT, usize::MAX) {
                Ok(text) => Ok(Some(String::from_utf8_lossy(&text).into_owned())),
                Err(error) => {
                    tracing::warn!("could not read the text from the app that holds it: {error:#}");
                    Ok(None)
                }
            }
        }
        Err(ClipboardEmpty | NoMimeType | NoSeats) => Ok(None),
        Err(error) => {
            tracing::debug!("could not ask for the text in the background: {error}");
            Err(Unavailable)
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    use super::Target;
    use crate::replace::Target as _;

    /// The user's own text would be pasted over the selected text otherwise.
    #[gpui_kit::test]
    async fn without_the_clipboard_the_text_has_to_be_there_already(cx: &mut TestAppContext) {
        for is_copied in [true, false] {
            let mut target = Target {
                layout: String::new(),
                paste_key: None,
                session: None,
                is_session_suspect: false,
                clipboard: None,
                is_copied,
                lent: None,
            };
            let lent = target.lend_clipboard("the", &mut cx.to_async()).await;
            assert_eq!(lent.is_ok(), is_copied);
        }
    }
}

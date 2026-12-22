//! The clipboard through the desktop portal, as part of a session that may
//! type in other apps. GNOME's way: it lets no app without focus near the
//! clipboard otherwise.
//!
//! What Hermit put there goes when the session is closed.

use std::io::PipeReader;
use std::os::fd::OwnedFd;
use std::pin::pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use anyhow::Context as _;
use ashpd::desktop::Session;
use ashpd::desktop::clipboard::{Clipboard, SetSelectionOptions};
use ashpd::desktop::remote_desktop::RemoteDesktop;
use ashpd::zbus;
use futures::StreamExt as _;
use futures::channel::oneshot;
use gpui_kit::{BackgroundExecutor, Task};

use super::{Backend, Entry, Held};

pub(in crate::linux) struct PortalClipboard {
    portal: Arc<Clipboard>,
    session: Arc<Session<RemoteDesktop>>,
    shared: Arc<Mutex<Shared>>,
    /// Hears of changes, and hands over what Hermit put there.
    _tasks: [Task<()>; 2],
}

#[derive(Default)]
struct Shared {
    /// `None` until something was copied since the session began: the portal
    /// does not say what was there before.
    types: Option<Vec<String>>,
    /// What Hermit put there, until something else is.
    own: Option<Arc<Entry>>,
    changes: u64,
}

impl PortalClipboard {
    /// Has the desktop ask for the clipboard too when `session` starts.
    pub(in crate::linux) async fn request(
        connection: zbus::Connection,
        session: Arc<Session<RemoteDesktop>>,
        executor: &BackgroundExecutor,
    ) -> anyhow::Result<Self> {
        let portal = Arc::new(Clipboard::with_connection(connection).await?);
        portal.request(&session, Default::default()).await?;

        let shared = Arc::new(Mutex::new(Shared::default()));
        // Both listen before the session starts, to miss nothing.
        let (hears, is_hearing) = oneshot::channel();
        let hear = hear_changes(portal.clone(), shared.clone(), hears);
        let (hands_over, is_handing_over) = oneshot::channel();
        let hand_over = answer_requests(
            portal.clone(),
            session.clone(),
            shared.clone(),
            hands_over,
            executor.clone(),
        );
        let _tasks = [executor.spawn(hear), executor.spawn(hand_over)];
        is_hearing.await??;
        is_handing_over.await??;
        Ok(Self {
            portal,
            session,
            shared,
            _tasks,
        })
    }
}

/// Tells the one who waits whether listening has begun.
type Began = oneshot::Sender<ashpd::Result<()>>;

/// Notes what is copied. The connection to the portal has no other session,
/// so all it says is about this one.
async fn hear_changes(portal: Arc<Clipboard>, shared: Arc<Mutex<Shared>>, began: Began) {
    let changes = portal
        .receive_selection_owner_changed::<RemoteDesktop>()
        .await;
    let mut changes = pin!(match changes {
        Ok(changes) => changes,
        Err(error) => {
            began.send(Err(error)).ok();
            return;
        }
    });
    began.send(Ok(())).ok();
    while let Some((_, change)) = changes.next().await {
        let mut shared = lock(&shared);
        shared.changes += 1;
        if change.session_is_owner() != Some(true) {
            shared.own = None;
            shared.types = Some(change.mime_types().to_vec());
        }
    }
}

/// Hands over what Hermit put there to each app that asks for it.
async fn answer_requests(
    portal: Arc<Clipboard>,
    session: Arc<Session<RemoteDesktop>>,
    shared: Arc<Mutex<Shared>>,
    began: Began,
    executor: BackgroundExecutor,
) {
    let requests = portal.receive_selection_transfer::<RemoteDesktop>().await;
    let mut requests = pin!(match requests {
        Ok(requests) => requests,
        Err(error) => {
            began.send(Err(error)).ok();
            return;
        }
    });
    began.send(Ok(())).ok();
    while let Some((_, name, serial)) = requests.next().await {
        let own = lock(&shared).own.clone();
        let (portal, session) = (portal.clone(), session.clone());
        // On its own, as the app may take its time.
        executor
            .spawn(async move {
                if let Err(error) = hand_over(own, &name, serial, &portal, &session).await {
                    tracing::debug!("an app did not take what is on the clipboard: {error:#}");
                }
            })
            .detach();
    }
}

async fn hand_over(
    own: Option<Arc<Entry>>,
    name: &str,
    serial: u32,
    portal: &Clipboard,
    session: &Session<RemoteDesktop>,
) -> anyhow::Result<()> {
    let pipe = OwnedFd::from(portal.selection_write(session, serial).await?);
    let written = own
        .context("Hermit has nothing there any more")
        .and_then(|own| own.hand_over(name, pipe));
    portal
        .selection_write_done(session, serial, written.is_ok())
        .await?;
    written
}

impl Backend for PortalClipboard {
    async fn held(&self) -> anyhow::Result<(Held, u64)> {
        let shared = lock(&self.shared);
        let held = match (&shared.own, &shared.types) {
            (Some(own), _) => Held::Own(own.clone()),
            (None, None) => Held::Unknown,
            (None, Some(types)) if types.is_empty() => Held::Nothing,
            (None, Some(types)) => Held::Other(types.clone()),
        };
        Ok((held, shared.changes))
    }

    async fn receive(&self, name: &str) -> anyhow::Result<PipeReader> {
        let pipe = self.portal.selection_read(&self.session, name).await?;
        Ok(OwnedFd::from(pipe).into())
    }

    async fn set(&self, entry: Option<Arc<Entry>>) -> anyhow::Result<()> {
        let offered = entry.clone();
        let types: Vec<&str> = offered.iter().flat_map(|entry| entry.types()).collect();
        // Noted first, as an app may ask for it before the portal is done.
        // Without contents, no one has any until something is copied.
        {
            let mut shared = lock(&self.shared);
            if entry.is_none() {
                shared.types = Some(Vec::new());
            }
            shared.own = entry;
        }
        let options = SetSelectionOptions::default().set_mime_types(&types);
        let set = self.portal.set_selection(&self.session, options).await;
        if set.is_err() {
            let mut shared = lock(&self.shared);
            shared.own = None;
            shared.types = None;
        }
        Ok(set?)
    }
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    // Nothing that panics runs while it is held.
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

//! Pressing keys in other apps, through the desktop portal's `RemoteDesktop`
//! interface. KDE and GNOME have it; Sway and Hyprland do not.
//!
//! The desktop asks the user whether Hermit may. They can have it remember
//! that, and it then hands out a token that gives the permission back the next
//! time, which Hermit keeps.
//!
//! The desktop shows that there is a session for as long as it is open, KDE
//! with a notification each time one begins, too. So the first replacement
//! opens one, and it stays until Hermit quits, or the user or the desktop ends
//! it.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::{fs, io};

use anyhow::Context as _;
use ashpd::desktop::remote_desktop::{
    DeviceType, KeyState, RemoteDesktop, SelectDevicesOptions, StartOptions,
};
use ashpd::desktop::{PersistMode, ResponseError, Session};
use ashpd::zbus::zvariant::{self, OwnedObjectPath};
use ashpd::zbus::{self, names::InterfaceName};
use futures::StreamExt as _;
use gpui_kit::{AsyncApp, BackgroundExecutor};
use hermit_base::{private_path, storage};

use super::STEP_TIMEOUT;
use super::clipboard::PortalClipboard;
use crate::replace::{Obstacle, within};

/// The first version of the portal that remembers the permission.
const PERSIST_VERSION: u32 = 2;

const FILE_NAME: &str = "remote-desktop-token";

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const SESSION_INTERFACE: &str = "org.freedesktop.portal.Session";

/// The keyboard of a session with the portal.
pub(super) struct Keyboard {
    connection: zbus::Connection,
    portal: RemoteDesktop,
    session: Arc<Session<RemoteDesktop>>,
    /// The keys that are held down, or may be.
    down: Mutex<Vec<i32>>,
}

impl Keyboard {
    /// Opens a session, which may press keys once it is
    /// [allowed](Self::allow) to. Shows nothing yet.
    pub(super) async fn open() -> anyhow::Result<Self> {
        let connection = hermit_desktop::portal::connect().await?;
        let portal = RemoteDesktop::with_connection(connection.clone())
            .await
            .context("the desktop has no portal for it")?;
        let devices = portal.available_device_types().await?;
        anyhow::ensure!(
            devices.contains(DeviceType::Keyboard),
            "the desktop's portal has no keyboard"
        );
        let session = portal.create_session(Default::default()).await?;
        Ok(Self {
            connection,
            portal,
            session: Arc::new(session),
            down: Mutex::default(),
        })
    }

    /// Asks the user whether Hermit may press keys, unless `token` says that
    /// they allowed it. Waits for as long as they take to answer.
    ///
    /// With `clipboard`, it asks for the clipboard too, and gives it when the
    /// user allows it.
    pub(super) async fn allow(
        &self,
        token: &Token,
        clipboard: Option<BackgroundExecutor>,
    ) -> Result<Option<PortalClipboard>, Obstacle> {
        let mut options =
            SelectDevicesOptions::default().set_devices(Some(DeviceType::Keyboard.into()));
        let can_persist = self.portal.version() >= PERSIST_VERSION;
        if can_persist {
            options = options
                .set_persist_mode(PersistMode::ExplicitlyRevoked)
                .set_restore_token(token.load().as_deref());
        }
        self.portal
            .select_devices(&self.session, options)
            .await
            .and_then(|request| request.response())
            .context("choosing the keyboard")?;
        let clipboard = match clipboard {
            Some(executor) => self.request_clipboard(&executor).await,
            None => None,
        };
        // Without a parent window: the launcher has closed.
        let started = self
            .portal
            .start(&self.session, None, StartOptions::default())
            .await
            .and_then(|request| request.response());
        let allowed = match started {
            Ok(allowed) => allowed,
            Err(ashpd::Error::Response(ResponseError::Cancelled)) => {
                return Err(Obstacle::NotAllowed);
            }
            Err(error) => {
                return Err(anyhow::Error::from(error)
                    .context("starting the session")
                    .into());
            }
        };
        if can_persist {
            // Each token is good for one use, so the last one is spent.
            token.save(allowed.restore_token());
        }
        if !allowed.devices().contains(DeviceType::Keyboard) {
            return Err(Obstacle::NotAllowed);
        }
        Ok(clipboard.filter(|_| allowed.is_clipboard_enabled()))
    }

    async fn request_clipboard(&self, executor: &BackgroundExecutor) -> Option<PortalClipboard> {
        let (connection, session) = (self.connection.clone(), self.session.clone());
        PortalClipboard::request(connection, session, executor)
            .await
            .inspect_err(|error| tracing::info!("the portal has no clipboard: {error:#}"))
            .ok()
    }

    /// Whether the session is still there.
    pub(super) async fn is_open(&self) -> bool {
        let asked = async {
            let session = zvariant::to_bytes(
                zvariant::serialized::Context::new_dbus(zvariant::LE, 0),
                &*self.session,
            )?;
            let (path, _): (OwnedObjectPath, _) = session.deserialize()?;
            // Any question will do: one that is gone answers none.
            let session = zbus::fdo::PropertiesProxy::new(&self.connection, PORTAL, path).await?;
            let interface = InterfaceName::try_from(SESSION_INTERFACE)?;
            session.get(interface, "version").await?;
            anyhow::Ok(())
        };
        asked
            .await
            .inspect_err(|error| tracing::info!("the remote desktop session is gone: {error:#}"))
            .is_ok()
    }

    /// Waits until the user or the desktop ends the session.
    pub(super) async fn closed(&self) {
        match self.session.receive_closed().await {
            Ok(mut closed) => {
                closed.next().await;
            }
            // It is asked whether it is open before each use, too.
            Err(error) => {
                tracing::debug!("will not hear when the remote desktop session ends: {error}");
                futures::future::pending().await
            }
        }
    }

    /// Presses `key` with `modifier` held. Lets go of both whatever comes of
    /// it: a key left down would keep typing.
    pub(super) async fn press(&self, modifier: i32, key: i32, cx: &AsyncApp) -> anyhow::Result<()> {
        let pressed = async {
            self.hold(modifier, cx).await?;
            self.hold(key, cx).await
        }
        .await;
        let released = self.release_all(cx).await;
        pressed.and(released)
    }

    async fn hold(&self, key: i32, cx: &AsyncApp) -> anyhow::Result<()> {
        // Before it is known whether it worked: when the portal does not
        // answer in time, it may still press the key.
        self.lock_down().push(key);
        within(STEP_TIMEOUT, self.notify(key, KeyState::Pressed), cx)
            .await
            .context("the portal did not answer")??;
        Ok(())
    }

    /// Lets go of every key that is down, the last one first.
    async fn release_all(&self, cx: &AsyncApp) -> anyhow::Result<()> {
        let mut released = Ok(());
        while let Some(key) = self.last_down() {
            let done = within(STEP_TIMEOUT, self.notify(key, KeyState::Released), cx).await;
            match done {
                Some(Ok(())) => {}
                Some(Err(error)) => released = Err(error.into()),
                None => released = Err(anyhow::anyhow!("the portal did not answer")),
            }
            // Only now, for closing to let go of it if this was cut short.
            self.lock_down().pop();
        }
        released
    }

    fn last_down(&self) -> Option<i32> {
        self.lock_down().last().copied()
    }

    fn lock_down(&self) -> MutexGuard<'_, Vec<i32>> {
        self.down.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn notify(&self, key: i32, state: KeyState) -> ashpd::Result<()> {
        self.portal
            .notify_keyboard_keycode(&self.session, key, state, Default::default())
            .await
    }

    /// Lets go of what is still down, and ends the session.
    pub(super) async fn close(&self) {
        let down = std::mem::take(&mut *self.lock_down());
        for key in down.into_iter().rev() {
            self.notify(key, KeyState::Released).await.ok();
        }
        if let Err(error) = self.session.close().await {
            tracing::debug!("could not close the remote desktop session: {error}");
        }
    }
}

/// Where the token is kept that gives the permission back. It is a secret of
/// the user's, so it stays out of the log.
pub(super) struct Token {
    /// `None` when the system names no data directory: the desktop then asks
    /// each time.
    file: Option<PathBuf>,
}

impl Token {
    pub(super) fn new() -> Self {
        Self {
            file: dirs::data_dir().map(|dir| storage::app_dir(dir).join(FILE_NAME)),
        }
    }

    fn load(&self) -> Option<String> {
        let file = self.file.as_deref()?;
        match fs::read_to_string(file) {
            Ok(token) => Some(token),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => {
                tracing::warn!("could not read {}: {error}", private_path(file));
                None
            }
        }
    }

    /// Keeps `token` in place of the last one. `None` when the user did not
    /// want the desktop to remember.
    fn save(&self, token: Option<&str>) {
        let Some(file) = self.file.as_deref() else {
            return;
        };
        let saved = match token {
            Some(token) => storage::write_secret_atomically(file, token.as_bytes()),
            None => remove(file),
        };
        if let Err(error) = saved {
            tracing::warn!("could not keep the permission to press keys: {error:#}");
        }
    }
}

fn remove(file: &Path) -> anyhow::Result<()> {
    match fs::remove_file(file) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            Err(error).with_context(|| format!("removing {}", private_path(file)))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use hermit_base::storage::TestDir;

    use super::Token;

    #[test]
    fn a_token_is_kept_until_the_next_one() {
        let dir = TestDir::new("token");
        let token = Token {
            file: Some(dir.file("token")),
        };
        assert_eq!(token.load(), None);
        token.save(Some("first"));
        token.save(Some("second"));
        assert_eq!(token.load().as_deref(), Some("second"));
        // The user no longer wants the desktop to remember.
        token.save(None);
        assert_eq!(token.load(), None);
        token.save(None);
    }
}

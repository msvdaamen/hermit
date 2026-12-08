//! Wayland backend: the XDG desktop portal `GlobalShortcuts` interface.

use std::fmt;
use std::time::{Duration, Instant};

use ashpd::desktop::Session;
use ashpd::desktop::global_shortcuts::{
    ConfigureShortcutsOptions, GlobalShortcuts, NewShortcut, Shortcut,
};
use ashpd::{AppID, register_host_app_with_connection, zbus};
use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use gpui_kit::{App, AsyncApp, SharedString, Task};
use tracing::Instrument as _;

use super::{Owner, Status};

const SHORTCUT_ID: &str = "toggle-launcher";
/// Trigger syntax from the XDG "shortcuts" specification. The compositor treats it
/// as a suggestion: the user may pick another key when confirming the binding.
const PREFERRED_TRIGGER: &str = "LOGO+space";
/// The first portal version with `ConfigureShortcuts`, which opens the
/// desktop's dialog for changing the shortcut.
const CONFIGURE_VERSION: u32 = 2;

/// How long to wait before binding again once a binding is lost, and what the
/// wait doubles up to while that keeps failing.
const FIRST_RETRY_DELAY: Duration = Duration::from_secs(1);
const MAX_RETRY_DELAY: Duration = Duration::from_secs(60);

/// The shortcut as bound with the portal, for as long as Hermit runs.
pub(super) struct Portal {
    requests: UnboundedSender<Request>,
    _task: Task<()>,
}

impl Portal {
    /// Asks the desktop to show its dialog for changing the shortcut.
    pub(super) fn configure(&self) {
        // Fails only once the task is gone, when there is nothing to configure.
        self.requests.unbounded_send(Request::Configure).ok();
    }
}

/// What the rest of Hermit asks of the binding.
enum Request {
    Configure,
}

/// The shortcut as bound with the portal. The desktop keeps it for as long as
/// the session is open.
struct Binding {
    portal: GlobalShortcuts,
    session: Session<GlobalShortcuts>,
}

/// Why a binding stopped delivering presses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lost {
    /// The portal exited or was replaced, and its sessions went with it.
    PortalRestarted,
    /// The portal closed the session, as it does when its backend restarts.
    SessionClosed,
    /// The connection to the session bus ended.
    Disconnected,
}

impl fmt::Display for Lost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::PortalRestarted => "the desktop portal restarted",
            Self::SessionClosed => "the desktop portal closed the session",
            Self::Disconnected => "the session bus connection ended",
        })
    }
}

pub(super) fn listen(
    cx: &mut App,
    on_press: impl Fn(&mut App) + 'static,
    on_unavailable: impl FnOnce(&mut App) + 'static,
) -> Portal {
    // Created here, so it is a child of the startup span although it finishes later.
    let registration = tracing::info_span!("hotkey.register", backend = "xdg-portal");
    let (requests, received) = unbounded();
    let task =
        cx.spawn(async move |cx| run(cx, registration, received, &on_press, on_unavailable).await);
    Portal {
        requests,
        _task: task,
    }
}

async fn run(
    cx: &mut AsyncApp,
    registration: tracing::Span,
    mut requests: UnboundedReceiver<Request>,
    on_press: &impl Fn(&mut App),
    on_unavailable: impl FnOnce(&mut App),
) {
    let bound = async {
        bind()
            .await
            .inspect_err(|error| tracing::error!("could not bind the global shortcut: {error:#}"))
    }
    .instrument(registration)
    .await;
    // A desktop that cannot bind the shortcut at startup (no portal, or one
    // without global shortcuts) will not be able to later either.
    let Ok((mut binding, mut status)) = bound else {
        cx.update(|cx| {
            super::set_status(
                Status::Failed("Your desktop doesn't support global shortcuts.".into()),
                cx,
            );
            on_unavailable(cx);
        });
        return;
    };

    // A binding lives in the portal's memory, so it is gone when the portal
    // restarts or drops the session. Hermit has no other way in but the tray,
    // so bind again, for as long as it takes.
    let mut delay = FIRST_RETRY_DELAY;
    loop {
        let owner = Owner::Desktop {
            configurable: binding.portal.version() >= CONFIGURE_VERSION,
        };
        cx.update(|cx| {
            super::set_owner(owner, cx);
            super::set_status(status, cx);
        });

        let bound_at = Instant::now();
        match listen_until_lost(cx, &binding, &mut requests, on_press).await {
            Ok(lost) => tracing::warn!("the global shortcut stopped working: {lost}"),
            Err(error) => tracing::warn!("the global shortcut stopped working: {error:#}"),
        }
        // Until it is bound again, pressing the keys does nothing.
        cx.update(|cx| super::set_status(Status::Pending, cx));
        // A binding that held was a good one: start over with a short wait.
        if bound_at.elapsed() >= MAX_RETRY_DELAY {
            delay = FIRST_RETRY_DELAY;
        }
        (binding, status) = loop {
            cx.background_executor().timer(delay).await;
            delay = next_retry_delay(delay);
            match bind().await {
                Ok(bound) => {
                    // A Change… clicked while unbound would otherwise open the
                    // desktop's dialog now, long after the user gave up on it.
                    while requests.try_recv().is_ok() {}
                    break bound;
                }
                // Not a warning each time: this can go on for as long as the
                // portal is away.
                Err(error) => {
                    tracing::debug!("could not bind the global shortcut again: {error:#}")
                }
            }
        };
    }
}

fn next_retry_delay(delay: Duration) -> Duration {
    delay.saturating_mul(2).min(MAX_RETRY_DELAY)
}

/// Calls `on_press` for each press of the shortcut, and serves `requests`,
/// until the binding is lost.
async fn listen_until_lost(
    cx: &mut AsyncApp,
    binding: &Binding,
    requests: &mut UnboundedReceiver<Request>,
    on_press: &impl Fn(&mut App),
) -> anyhow::Result<Lost> {
    let mut activations = binding.portal.receive_activated().await?.fuse();
    let mut changes = binding.portal.receive_shortcuts_changed().await?.fuse();
    // Reports the portal's bus name changing hands: to nobody when it exits,
    // to a new process when it is started again.
    let mut owners = binding.portal.receive_owner_changed().await?.fuse();
    let mut closed = binding.session.receive_closed().await?.fuse();
    loop {
        futures::select! {
            activation = activations.next() => match activation {
                Some(activation) if activation.shortcut_id() == SHORTCUT_ID => {
                    cx.update(|cx| on_press(cx));
                }
                Some(_) => {}
                None => return Ok(Lost::Disconnected),
            },
            // The user changed the shortcut in the desktop's settings.
            change = changes.next() => match change {
                Some(change) => {
                    let status = status_of(change.shortcuts());
                    tracing::info!("the desktop changed the global shortcut: {status:?}");
                    cx.update(|cx| super::set_status(status, cx));
                }
                None => return Ok(Lost::Disconnected),
            },
            request = requests.next() => match request {
                Some(Request::Configure) => configure(binding).await,
                // Hermit is shutting down.
                None => return Ok(Lost::Disconnected),
            },
            _ = owners.next() => return Ok(Lost::PortalRestarted),
            _ = closed.next() => return Ok(Lost::SessionClosed),
        }
    }
}

/// Opens the desktop's dialog for changing the shortcut. Changes it makes
/// arrive as `ShortcutsChanged`.
async fn configure(binding: &Binding) {
    if binding.portal.version() < CONFIGURE_VERSION {
        return;
    }
    let configured = binding
        .portal
        .configure_shortcuts(&binding.session, None, ConfigureShortcutsOptions::default())
        .await;
    if let Err(error) = configured {
        tracing::warn!("could not open the desktop's shortcut settings: {error}");
    }
}

/// Binds the shortcut through the portal, returning the binding and the
/// keys the desktop gave it.
async fn bind() -> anyhow::Result<(Binding, Status)> {
    // A dedicated connection: the host app registration must be the first portal
    // call on a connection, and GPUI already uses the shared one for settings.
    let connection = zbus::Connection::session().await?;
    // Registration resolves the app id to its desktop entry, so install that first.
    if let Err(error) = hermit_desktop::desktop_entry::ensure_installed() {
        tracing::warn!("could not install the desktop entry: {error:#}");
    }
    let app_id: AppID = hermit_base::APP_ID.parse()?;
    if let Err(error) = register_host_app_with_connection(connection.clone(), app_id).await {
        // Older portals lack the registry; some desktops then still bind the shortcut
        // under an empty app id, while KDE refuses it with "An app id is required".
        tracing::warn!("could not register with the desktop portal: {error}");
    }

    let portal = GlobalShortcuts::with_connection(connection).await?;
    let session = portal.create_session(Default::default()).await?;
    let shortcut =
        NewShortcut::new(SHORTCUT_ID, "Open Hermit").preferred_trigger(PREFERRED_TRIGGER);
    let bound = portal
        .bind_shortcuts(&session, &[shortcut], None, Default::default())
        .await?
        .response()?;

    let status = status_of(bound.shortcuts());
    match &status {
        Status::Active(_) => tracing::info!(
            "global shortcut bound to {:?} (change it in the desktop's shortcut settings)",
            trigger_description(bound.shortcuts())
        ),
        _ => tracing::warn!("the desktop did not give the global shortcut any keys"),
    }
    Ok((Binding { portal, session }, status))
}

/// The desktop's description of Hermit's shortcut's keys, such as
/// `Meta+Space`; empty when it has none.
fn trigger_description(shortcuts: &[Shortcut]) -> &str {
    shortcuts
        .iter()
        .find(|shortcut| shortcut.id() == SHORTCUT_ID)
        .map_or("", |shortcut| shortcut.trigger_description())
}

fn status_of(shortcuts: &[Shortcut]) -> Status {
    match keys(trigger_description(shortcuts)) {
        keys if keys.is_empty() => Status::Unassigned,
        keys => Status::Active(keys),
    }
}

/// One keycap per key of a trigger description such as `Meta+Space`. A
/// description lists alternatives one after another (KDE separates them
/// with commas); the first is shown.
fn keys(description: &str) -> Vec<SharedString> {
    let first = description.split([',', '\t']).next().unwrap_or_default();
    first
        .split('+')
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .map(|key| SharedString::from(key.to_owned()))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{FIRST_RETRY_DELAY, MAX_RETRY_DELAY, keys, next_retry_delay};

    #[test]
    fn the_wait_before_binding_again_doubles_up_to_a_limit() {
        assert_eq!(next_retry_delay(FIRST_RETRY_DELAY), Duration::from_secs(2));
        assert_eq!(next_retry_delay(Duration::from_secs(40)), MAX_RETRY_DELAY);
        assert_eq!(next_retry_delay(MAX_RETRY_DELAY), MAX_RETRY_DELAY);
        assert_eq!(next_retry_delay(Duration::MAX), MAX_RETRY_DELAY);
    }

    #[test]
    fn a_trigger_description_shows_one_keycap_per_key() {
        assert_eq!(keys("Meta+Space"), ["Meta", "Space"]);
        assert_eq!(keys("Ctrl+Alt+K"), ["Ctrl", "Alt", "K"]);
    }

    #[test]
    fn only_the_first_of_several_triggers_is_shown() {
        assert_eq!(keys("Alt+Space, Meta+Space"), ["Alt", "Space"]);
    }

    #[test]
    fn no_trigger_means_no_keys() {
        assert!(keys("").is_empty());
    }
}

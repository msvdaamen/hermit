//! Wayland backend: the XDG desktop portal `GlobalShortcuts` interface.

use std::fmt;
use std::time::{Duration, Instant};

use ashpd::desktop::Session;
use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};
use ashpd::{AppID, register_host_app_with_connection, zbus};
use futures::StreamExt as _;
use gpui_kit::{App, AsyncApp, Task};
use tracing::Instrument as _;

const SHORTCUT_ID: &str = "toggle-launcher";
/// Trigger syntax from the XDG "shortcuts" specification. The compositor treats it
/// as a suggestion: the user may pick another key when confirming the binding.
const PREFERRED_TRIGGER: &str = "LOGO+space";

/// How long to wait before binding again once a binding is lost, and what the
/// wait doubles up to while that keeps failing.
const FIRST_RETRY_DELAY: Duration = Duration::from_secs(1);
const MAX_RETRY_DELAY: Duration = Duration::from_secs(60);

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
) -> Task<()> {
    // Created here, so it is a child of the startup span although it finishes later.
    let registration = tracing::info_span!("hotkey.register", backend = "xdg-portal");
    cx.spawn(async move |cx| run(cx, registration, &on_press, on_unavailable).await)
}

async fn run(
    cx: &mut AsyncApp,
    registration: tracing::Span,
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
    let Ok(mut binding) = bound else {
        cx.update(on_unavailable);
        return;
    };

    // A binding lives in the portal's memory, so it is gone when the portal
    // restarts or drops the session. Hermit has no other way in but the tray,
    // so bind again, for as long as it takes.
    let mut delay = FIRST_RETRY_DELAY;
    loop {
        let bound_at = Instant::now();
        match listen_until_lost(cx, &binding, on_press).await {
            Ok(lost) => tracing::warn!("the global shortcut stopped working: {lost}"),
            Err(error) => tracing::warn!("the global shortcut stopped working: {error:#}"),
        }
        // A binding that held was a good one: start over with a short wait.
        if bound_at.elapsed() >= MAX_RETRY_DELAY {
            delay = FIRST_RETRY_DELAY;
        }
        binding = loop {
            cx.background_executor().timer(delay).await;
            delay = next_retry_delay(delay);
            match bind().await {
                Ok(binding) => break binding,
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

/// Calls `on_press` for each press of the shortcut, until the binding is lost.
async fn listen_until_lost(
    cx: &mut AsyncApp,
    binding: &Binding,
    on_press: &impl Fn(&mut App),
) -> anyhow::Result<Lost> {
    let mut activations = binding.portal.receive_activated().await?.fuse();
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
            _ = owners.next() => return Ok(Lost::PortalRestarted),
            _ = closed.next() => return Ok(Lost::SessionClosed),
        }
    }
}

/// Binds the shortcut through the portal.
async fn bind() -> anyhow::Result<Binding> {
    // A dedicated connection: the host app registration must be the first portal
    // call on a connection, and GPUI already uses the shared one for settings.
    let connection = zbus::Connection::session().await?;
    // Registration resolves the app id to its desktop entry, so install that first.
    if let Err(error) = crate::desktop_entry::ensure_installed() {
        tracing::warn!("could not install the desktop entry: {error:#}");
    }
    let app_id: AppID = crate::APP_ID.parse()?;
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

    match bound
        .shortcuts()
        .iter()
        .find(|shortcut| shortcut.id() == SHORTCUT_ID)
    {
        Some(shortcut) => tracing::info!(
            "global shortcut bound to {} (change it in the desktop's shortcut settings)",
            shortcut.trigger_description()
        ),
        None => tracing::warn!("the desktop did not bind the global shortcut"),
    }
    Ok(Binding { portal, session })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{FIRST_RETRY_DELAY, MAX_RETRY_DELAY, next_retry_delay};

    #[test]
    fn the_wait_before_binding_again_doubles_up_to_a_limit() {
        assert_eq!(next_retry_delay(FIRST_RETRY_DELAY), Duration::from_secs(2));
        assert_eq!(next_retry_delay(Duration::from_secs(40)), MAX_RETRY_DELAY);
        assert_eq!(next_retry_delay(MAX_RETRY_DELAY), MAX_RETRY_DELAY);
        assert_eq!(next_retry_delay(Duration::MAX), MAX_RETRY_DELAY);
    }
}

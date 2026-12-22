//! Reaching the XDG desktop portal as Hermit, for the hotkey and for typing in
//! other apps.

use std::sync::{Mutex, PoisonError};

use ashpd::{AppID, register_host_app_with_connection, zbus};

use crate::desktop_entry;

/// Whether the desktop entry was installed since Hermit started.
static IS_ENTRY_INSTALLED: Mutex<bool> = Mutex::new(false);

/// A connection to the session bus on which the portal knows Hermit by its
/// app id, for the desktop to name it by and to remember permissions for.
///
/// It is a new one each time: naming the app must be the first thing asked of
/// the portal on a connection, and GPUI already uses the shared one for the
/// desktop's settings.
pub async fn connect() -> anyhow::Result<zbus::Connection> {
    let connection = zbus::Connection::session().await?;
    // Registration resolves the app id to its desktop entry, so install that first.
    install_entry();
    let app_id: AppID = hermit_base::APP_ID.parse()?;
    if let Err(error) = register_host_app_with_connection(connection.clone(), app_id).await {
        // Older portals lack the registry; some desktops then still bind the shortcut
        // under an empty app id, while KDE refuses it with "An app id is required".
        tracing::warn!("could not register with the desktop portal: {error}");
    }
    Ok(connection)
}

/// Installs the desktop entry, until that has worked once: when Hermit is
/// updated while it runs, its own path no longer leads anywhere, and an entry
/// with that path is of no use to the portal.
fn install_entry() {
    let mut is_installed = IS_ENTRY_INSTALLED
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if *is_installed {
        return;
    }
    match desktop_entry::ensure_installed() {
        Ok(_) => *is_installed = true,
        Err(error) => tracing::warn!("could not install the desktop entry: {error:#}"),
    }
}

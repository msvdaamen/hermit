//! Gives an app Hermit started a systemd scope of its own.
//!
//! A process starts in its parent's control group, so without this every app
//! opened from the launcher lives in Hermit's. systemd then treats them as one:
//! stopping Hermit's unit stops them, the out-of-memory daemon ends them
//! together, and their memory counts as Hermit's. Desktops put each app in an
//! `app-….scope` instead (systemd's "Desktop Environment Integration"), and
//! so does Hermit.

use ashpd::zbus;
use ashpd::zbus::zvariant::Value;

/// The most of an app id a scope's name carries: escaped, it still fits the
/// 255 bytes systemd allows a unit name.
const MAX_APP_ID_BYTES: usize = 48;

/// Moves the process into a new scope under the user's `app.slice`. Blocks on
/// D-Bus, so call it off the main thread.
///
/// Fails where systemd does not manage the user's session; the app then stays
/// in Hermit's control group, as it started.
pub(super) fn isolate(pid: u32, app_id: &str) -> anyhow::Result<()> {
    futures::executor::block_on(async {
        let connection = zbus::Connection::session().await?;
        let name = scope_name(app_id, pid);
        let properties = [
            ("PIDs", Value::from(vec![pid])),
            ("Slice", Value::from("app.slice")),
            // Forget the scope once the app has exited, however it exited.
            ("CollectMode", Value::from("inactive-or-failed")),
        ];
        let auxiliary: [(&str, Vec<(&str, Value<'_>)>); 0] = [];
        connection
            .call_method(
                Some("org.freedesktop.systemd1"),
                "/org/freedesktop/systemd1",
                Some("org.freedesktop.systemd1.Manager"),
                "StartTransientUnit",
                // "fail": do not replace a unit that has this name already.
                &(name.as_str(), "fail", &properties[..], &auxiliary[..]),
            )
            .await?;
        Ok(())
    })
}

/// The scope's name, as desktops name them: `app-<launcher>-<app id>-<unique>.scope`.
/// The process id is unique among running processes.
fn scope_name(app_id: &str, pid: u32) -> String {
    format!("app-hermit-{}-{pid}.scope", escape(app_id))
}

/// Escapes an app id for a unit name, as `systemd-escape` does. `-` separates
/// the parts of the name, so one inside the app id is escaped too.
fn escape(app_id: &str) -> String {
    use std::fmt::Write as _;

    let mut escaped = String::with_capacity(app_id.len());
    for (ix, byte) in app_id.bytes().take(MAX_APP_ID_BYTES).enumerate() {
        let is_plain = byte.is_ascii_alphanumeric()
            || matches!(byte, b':' | b'_')
            // A leading dot would hide the unit.
            || (byte == b'.' && ix > 0);
        if is_plain {
            escaped.push(char::from(byte));
        } else {
            // Writing to a `String` cannot fail.
            let _ = write!(escaped, "\\x{byte:02x}");
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::{escape, scope_name};

    #[test]
    fn names_the_scope_after_the_app_and_process() {
        assert_eq!(
            scope_name("org.mozilla.firefox", 4321),
            "app-hermit-org.mozilla.firefox-4321.scope"
        );
    }

    #[test]
    fn escapes_what_a_unit_name_cannot_hold() {
        // A dash would read as the end of the app id.
        assert_eq!(escape("visual-studio-code"), "visual\\x2dstudio\\x2dcode");
        assert_eq!(escape("my app@2"), "my\\x20app\\x402");
        assert_eq!(escape(".hidden"), "\\x2ehidden");
        assert_eq!(escape("café"), "caf\\xc3\\xa9");
    }

    #[test]
    fn keeps_the_name_within_what_systemd_allows() {
        // Every byte of this id needs four when escaped.
        let name = scope_name(&"-".repeat(500), u32::MAX);
        assert!(name.len() <= 255, "{}", name.len());
    }
}

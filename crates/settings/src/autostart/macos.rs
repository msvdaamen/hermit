//! macOS: a launch agent, which launchd runs when the user logs in. It is
//! listed in System Settings → General → Login Items, where the user can
//! turn it off too. Turning it off there (macOS 13 and later) leaves the
//! agent's file in place, so whether it is on is asked of the system too.

use std::ffi::CString;
use std::mem::MaybeUninit;
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::{env, fs, io};

use anyhow::Context as _;
use objc2_foundation::{NSString, NSURL};
use objc2_service_management::{SMAppService, SMAppServiceStatus};

use hermit_core::storage::write_atomically;
use hermit_core::telemetry::private_path;

pub fn is_enabled() -> anyhow::Result<bool> {
    let path = agent_path()?;
    Ok(path.is_file() && !is_turned_off_in_login_items(&path))
}

pub fn set_enabled(enabled: bool) -> anyhow::Result<()> {
    let path = agent_path()?;
    if enabled {
        let executable = env::current_exe().context("locating the hermit executable")?;
        anyhow::ensure!(
            is_installed(&executable),
            "Hermit is running from a read-only disk, such as its disk image. \
             Move it to Applications first."
        );
        write_atomically(&path, agent(&executable.to_string_lossy()).as_bytes())?;
        // An agent the user turned off in Login Items stays off, whatever its
        // file says: only System Settings can turn it back on.
        if is_turned_off_in_login_items(&path) {
            // SAFETY: a class method without arguments, called on the main thread.
            unsafe { SMAppService::openSystemSettingsLoginItems() };
            anyhow::bail!(
                "Turn Hermit on under Login Items, in the System Settings window that opened."
            );
        }
        Ok(())
    } else {
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error).with_context(|| format!("removing {}", private_path(&path))),
        }
    }
}

fn agent_path() -> anyhow::Result<PathBuf> {
    let home = dirs::home_dir().context("no home directory")?;
    Ok(home
        .join("Library/LaunchAgents")
        .join(format!("{}.plist", hermit_core::APP_ID)))
}

/// Whether the user turned the agent at `path` off in System Settings →
/// General → Login Items. Only macOS 13 and later have that switch.
fn is_turned_off_in_login_items(path: &Path) -> bool {
    if !objc2::available!(macos = 13.0) {
        return false;
    }
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    // SAFETY: `url` is a valid file URL; the method only reads it.
    let status = unsafe { SMAppService::statusForLegacyURL(&url) };
    // Not yet registered (just written) or not found counts as on: launchd
    // reads the file at the next login regardless.
    status == SMAppServiceStatus::RequiresApproval
}

/// Whether `executable` stays where it is: not on a read-only volume, such
/// as the mounted disk image, and not in the read-only copy macOS runs a
/// quarantined app from ("app translocation"), both of which disappear.
fn is_installed(executable: &Path) -> bool {
    !executable.to_string_lossy().contains("/AppTranslocation/")
        && !is_on_read_only_volume(executable)
}

fn is_on_read_only_volume(path: &Path) -> bool {
    let Ok(path) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    let mut stats = MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: `path` is NUL-terminated and `stats` is writable for one `statfs`.
    if unsafe { libc::statfs(path.as_ptr(), stats.as_mut_ptr()) } != 0 {
        return false;
    }
    // SAFETY: `statfs` succeeded, so it filled `stats`.
    let stats = unsafe { stats.assume_init() };
    stats.f_flags & libc::MNT_RDONLY as u32 != 0
}

/// The launch agent's property list, which starts `executable` once at login.
fn agent(executable: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{label}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{executable}</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>ProcessType</key>
  <string>Interactive</string>
  <key>LimitLoadToSessionType</key>
  <string>Aqua</string>
</dict>
</plist>
"#,
        label = hermit_core::APP_ID,
        executable = escape_xml(executable),
    )
}

fn escape_xml(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            _ => escaped.push(character),
        }
    }
    escaped
}

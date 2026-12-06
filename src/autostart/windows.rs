//! Windows: a value under the current user's `Run` registry key, as the
//! installer writes it. Task Manager lists it under Startup apps; turning it
//! off there marks it in the `StartupApproved` key instead of removing it.

use std::path::PathBuf;
use std::{env, fs, io};

use anyhow::Context as _;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, WIN32_ERROR};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_ROUTINE_FLAGS, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ,
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::core::{PCWSTR, w};

const RUN_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const APPROVED_KEY: PCWSTR =
    w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run");
const VALUE_NAME: PCWSTR = w!("Hermit");

pub fn is_enabled() -> anyhow::Result<bool> {
    if legacy_shortcut().is_some_and(|shortcut| shortcut.is_file()) {
        return Ok(true);
    }
    if !has_value(RUN_KEY, RRF_RT_REG_SZ)? {
        return Ok(false);
    }
    Ok(!is_turned_off_in_task_manager()?)
}

pub fn set_enabled(enabled: bool) -> anyhow::Result<()> {
    if enabled {
        let executable = env::current_exe().context("locating hermit.exe")?;
        let command: Vec<u16> = format!("\"{}\"", executable.display())
            .encode_utf16()
            .chain([0])
            .collect();
        // SAFETY: the data is a NUL-terminated UTF-16 string of the given size in bytes.
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN_KEY,
                VALUE_NAME,
                REG_SZ.0,
                Some(command.as_ptr().cast()),
                u32::try_from(command.len() * 2)?,
            )
        }
        .ok()
        .context("adding Hermit to the Run key")?;
        // Clears a "disabled" mark Task Manager left, which would win over the Run key.
        delete_value(APPROVED_KEY, "clearing Task Manager's startup setting")?;
    } else {
        delete_value(RUN_KEY, "removing Hermit from the Run key")?;
    }
    remove_legacy_shortcut()
}

/// Whether the user turned Hermit off under Task Manager's Startup apps,
/// which marks the value with an odd first byte.
fn is_turned_off_in_task_manager() -> anyhow::Result<bool> {
    let mut data = [0u8; 12];
    let mut size = u32::try_from(data.len())?;
    // SAFETY: `data` is writable for `size` bytes, as `size` says.
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            APPROVED_KEY,
            VALUE_NAME,
            RRF_RT_REG_BINARY,
            None,
            Some(data.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if is_missing(result) {
        return Ok(false);
    }
    result
        .ok()
        .context("reading Task Manager's startup setting")?;
    Ok(size > 0 && data[0] & 1 == 1)
}

fn has_value(key: PCWSTR, kind: REG_ROUTINE_FLAGS) -> anyhow::Result<bool> {
    // SAFETY: no data is read, only whether the value exists.
    let result =
        unsafe { RegGetValueW(HKEY_CURRENT_USER, key, VALUE_NAME, kind, None, None, None) };
    if is_missing(result) {
        return Ok(false);
    }
    result.ok().context("reading the Run key")?;
    Ok(true)
}

/// Deletes Hermit's value under `key`; `doing` says what that is for, in errors.
fn delete_value(key: PCWSTR, doing: &'static str) -> anyhow::Result<()> {
    // SAFETY: both names are NUL-terminated constants.
    let result = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key, VALUE_NAME) };
    if is_missing(result) {
        return Ok(());
    }
    result.ok().context(doing)
}

fn is_missing(result: WIN32_ERROR) -> bool {
    result == ERROR_FILE_NOT_FOUND
}

/// The Startup folder shortcut that installers before the Run key created.
fn legacy_shortcut() -> Option<PathBuf> {
    dirs::config_dir()
        .map(|roaming| roaming.join(r"Microsoft\Windows\Start Menu\Programs\Startup\Hermit.lnk"))
}

/// Removes the Startup folder shortcut, so the Run key alone decides.
fn remove_legacy_shortcut() -> anyhow::Result<()> {
    let Some(shortcut) = legacy_shortcut() else {
        return Ok(());
    };
    match fs::remove_file(&shortcut) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).context("removing the old Startup folder shortcut"),
    }
}

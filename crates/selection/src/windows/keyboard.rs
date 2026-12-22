//! Pressing Ctrl+V in the window that is in front.

use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, MapVirtualKeyW, SendInput, VIRTUAL_KEY, VK_CONTROL, VK_LWIN,
    VK_MENU, VK_RETURN, VK_RWIN, VK_SHIFT, VK_V,
};

/// The keys the user may still hold from opening the launcher or confirming
/// in it, that would make the shortcut another one.
const HELD: [VIRTUAL_KEY; 6] = [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN, VK_RETURN];

/// Whether the user holds a key that would make Ctrl+V another shortcut.
pub(super) fn is_shortcut_changed() -> bool {
    HELD.into_iter().any(|key| {
        // SAFETY: passes no pointers. Negative while the key is down.
        unsafe { GetAsyncKeyState(key.0.into()) < 0 }
    })
}

/// Presses the shortcut. The key is given by its meaning, so it is the one
/// that types a `v` in the user's keyboard layout.
pub(super) fn paste() -> anyhow::Result<()> {
    let (down, up) = (KEYBD_EVENT_FLAGS(0), KEYEVENTF_KEYUP);
    // In one call, so nothing the user types ends up in between.
    let keys = [
        press(VK_CONTROL, down),
        press(VK_V, down),
        press(VK_V, up),
        press(VK_CONTROL, up),
    ];
    let sent = send(&keys);
    if sent < keys.len() {
        // The first ones may have been, and a key left down would keep typing.
        send(&keys[2..]);
        return Err(anyhow::Error::from(windows::core::Error::from_thread())
            .context("Windows did not take the key presses"));
    }
    Ok(())
}

/// Returns how many of `keys` were sent.
fn send(keys: &[INPUT]) -> usize {
    // SAFETY: the binding passes the length along, and each is a keyboard
    // input that says so.
    let sent = unsafe { SendInput(keys, size_of::<INPUT>() as i32) };
    usize::try_from(sent).unwrap_or(0)
}

fn press(key: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    // Some apps go by where the key is. SAFETY: passes no pointers.
    let scan_code = unsafe { MapVirtualKeyW(key.0.into(), MAPVK_VK_TO_VSC) };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                wScan: u16::try_from(scan_code).unwrap_or(0),
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

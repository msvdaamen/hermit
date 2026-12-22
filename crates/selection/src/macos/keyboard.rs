//! Pressing Cmd+V in the app that is in front.

use std::ffi::c_void;
use std::ptr::NonNull;

use anyhow::Context as _;
use objc2_core_foundation::{CFData, CFRetained, CFString, CFType};
use objc2_core_graphics::{
    CGEvent, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation,
};

/// Where V is on a QWERTY keyboard.
const QWERTY_V: u16 = 9;

/// How many keys there are to look through.
const KEYS: u16 = 128;

/// Presses the shortcut. Must run on the main thread, where macOS wants to be
/// asked for the keyboard layout.
pub(super) fn paste() -> anyhow::Result<()> {
    // In a layout without a V, macOS takes the key where QWERTY has it.
    let key = key_typing_v().unwrap_or(QWERTY_V);
    // Of its own, so that a key the user still holds does not count.
    let source =
        CGEventSource::new(CGEventSourceStateID::Private).context("no source for key presses")?;
    let event = |is_down| {
        let event = CGEvent::new_keyboard_event(Some(&source), key, is_down)
            .context("could not make a key press")?;
        CGEvent::set_flags(Some(&event), CGEventFlags::MaskCommand);
        anyhow::Ok(event)
    };
    // Both are made before either is sent, so a key goes up that went down.
    let (down, up) = (event(true)?, event(false)?);
    CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&down));
    CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&up));
    Ok(())
}

/// The key that types a `v` with Cmd held, in the user's keyboard layout: some
/// layouts move their keys while it is, such as "Dvorak - QWERTY ⌘".
fn key_typing_v() -> Option<u16> {
    // SAFETY: follows Core Foundation's Create Rule, so what it returns is
    // ours to release.
    let input_source = unsafe {
        let input_source = TISCopyCurrentKeyboardLayoutInputSource();
        CFRetained::from_raw(NonNull::new(input_source)?)
    };
    // SAFETY: the property is documented to be a `CFData`, which lives as long
    // as the input source does.
    let layout = unsafe {
        TISGetInputSourceProperty(&input_source, kTISPropertyUnicodeKeyLayoutData).as_ref()?
    };
    (0..KEYS).find(|key| typed_with_command(layout, *key) == Some(u16::from(b'v')))
}

/// The one character that `key` types with Cmd held.
fn typed_with_command(layout: &CFData, key: u16) -> Option<u16> {
    const KEY_ACTION_DOWN: u16 = 0;
    /// `cmdKey` of Carbon's `Events.h`, shifted right by 8 as documented.
    const COMMAND: u32 = 1;
    const NO_DEAD_KEYS: u32 = 1;

    let mut dead_keys = 0;
    let mut length = 0;
    let mut typed = [0; 4];
    // SAFETY: `layout` holds a `UCKeyboardLayout`, which is what the property
    // it comes from is documented to be. The rest are valid to write to for
    // the call, `typed` for as many characters as is said.
    let status = unsafe {
        UCKeyTranslate(
            layout.byte_ptr().cast(),
            key,
            KEY_ACTION_DOWN,
            COMMAND,
            LMGetKbdType().into(),
            NO_DEAD_KEYS,
            &mut dead_keys,
            typed.len(),
            &mut length,
            typed.as_mut_ptr(),
        )
    };
    (status == 0 && length == 1).then_some(typed[0])
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn TISCopyCurrentKeyboardLayoutInputSource() -> *mut CFType;
    fn TISGetInputSourceProperty(input_source: &CFType, key: &CFString) -> *const CFData;
    fn UCKeyTranslate(
        layout: *const c_void,
        key: u16,
        action: u16,
        modifiers: u32,
        keyboard_type: u32,
        options: u32,
        dead_keys: *mut u32,
        max_length: usize,
        length: *mut usize,
        typed: *mut u16,
    ) -> i32;
    fn LMGetKbdType() -> u8;
    static kTISPropertyUnicodeKeyLayoutData: &'static CFString;
}

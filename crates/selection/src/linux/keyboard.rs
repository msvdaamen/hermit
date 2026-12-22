//! Which key types a `v`, for the shortcut that pastes.
//!
//! The portal takes a key by its place on the keyboard or by what it types.
//! The latter goes wrong in a layout without a `v`, such as Russian: GNOME
//! does nothing, and KDE types a `v` without Ctrl, over the selected text. So
//! the key is looked up here, in the keymap that the compositor sends every
//! app.

use std::fs::File;
use std::os::fd::OwnedFd;
use std::os::unix::fs::FileExt as _;

use anyhow::Context as _;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_keyboard::{self, WlKeyboard};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::{self, WlSeat};
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum};
use xkbcommon::xkb;

/// Left Ctrl and the key right of C on a QWERTY keyboard, by the kernel's key
/// codes, which the portal takes.
pub(super) const CTRL: i32 = 29;
const V: i32 = 47;

/// How far the key codes of a keymap are ahead of the kernel's.
const KEYMAP_OFFSET: u32 = 8;

/// The key that types a `v` in the layout named `layout`. In a layout without
/// one it is where QWERTY has it, which apps take for a `v` with Ctrl held.
pub(super) fn paste_key(layout: &str) -> i32 {
    match keymap() {
        Ok(keymap) => key_typing_v(&keymap, layout).unwrap_or(V),
        Err(error) => {
            tracing::warn!("could not look up the key that pastes: {error:#}");
            V
        }
    }
}

fn key_typing_v(keymap: &xkb::Keymap, layout: &str) -> Option<i32> {
    let layout = (0..keymap.num_layouts()).find(|ix| keymap.layout_get_name(*ix) == layout)?;
    let key = (keymap.min_keycode().raw()..=keymap.max_keycode().raw()).find(|key| {
        keymap
            .key_get_syms_by_level((*key).into(), layout, 0)
            .contains(&xkb::Keysym::v)
    })?;
    i32::try_from(key.checked_sub(KEYMAP_OFFSET)?).ok()
}

/// The keymap in use, asked of the compositor on a connection of its own:
/// GPUI keeps its one to itself. Waits for the compositor.
fn keymap() -> anyhow::Result<xkb::Keymap> {
    let connection = Connection::connect_to_env().context("connecting to the compositor")?;
    let (globals, mut queue) =
        registry_queue_init::<Received>(&connection).context("listing what it offers")?;
    let seat: WlSeat = globals
        .bind(&queue.handle(), 1..=1, ())
        .context("finding the seat")?;
    seat.get_keyboard(&queue.handle(), ());
    let mut received = Received::default();
    queue
        .roundtrip(&mut received)
        .context("asking for the keymap")?;

    let (file, size) = received.keymap.context("no keymap was sent")?;
    let mut contents = vec![0; usize::try_from(size)?];
    // From the start, wherever another app left the position of the file.
    File::from(file)
        .read_exact_at(&mut contents, 0)
        .context("reading the keymap")?;
    parse(contents).context("the keymap is not valid")
}

/// `contents` ends with a zero byte, which is not part of the text.
fn parse(mut contents: Vec<u8>) -> Option<xkb::Keymap> {
    contents.truncate(contents.iter().position(|byte| *byte == 0)?);
    xkb::Keymap::new_from_string(
        &xkb::Context::new(xkb::CONTEXT_NO_FLAGS),
        String::from_utf8(contents).ok()?,
        xkb::KEYMAP_FORMAT_TEXT_V1,
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    )
}

/// What the compositor sent.
#[derive(Default)]
struct Received {
    keymap: Option<(OwnedFd, u32)>,
}

impl Dispatch<WlKeyboard, ()> for Received {
    fn event(
        this: &mut Self,
        _: &WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_keyboard::Event::Keymap {
            format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1),
            fd,
            size,
        } = event
        {
            this.keymap = Some((fd, size));
        }
    }
}

impl Dispatch<WlSeat, ()> for Received {
    fn event(
        _: &mut Self,
        _: &WlSeat,
        _: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Received {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

#[cfg(test)]
mod tests {
    use super::{key_typing_v, parse};

    /// Two keys in three layouts, as a compositor sends them.
    const KEYMAP: &str = r#"xkb_keymap {
        xkb_keycodes { minimum = 8; maximum = 255; <AB04> = 55; <AB09> = 60; };
        xkb_types {
            type "ALPHABETIC" {
                modifiers = Shift;
                map[Shift] = Level2;
                level_name[Level1] = "Base";
                level_name[Level2] = "Caps";
            };
        };
        xkb_compatibility { };
        xkb_symbols {
            name[Group1] = "English (US)";
            name[Group2] = "English (Dvorak)";
            name[Group3] = "Russian";
            key <AB04> {
                type = "ALPHABETIC",
                symbols[Group1] = [ v, V ],
                symbols[Group2] = [ k, K ],
                symbols[Group3] = [ Cyrillic_em, Cyrillic_EM ]
            };
            key <AB09> {
                type = "ALPHABETIC",
                symbols[Group1] = [ period, greater ],
                symbols[Group2] = [ v, V ],
                symbols[Group3] = [ Cyrillic_yu, Cyrillic_YU ]
            };
        };
    };"#;

    #[test]
    fn the_key_is_the_one_that_types_a_v_in_the_layout() {
        let keymap = parse(format!("{KEYMAP}\0").into_bytes()).expect("a valid keymap");
        assert_eq!(key_typing_v(&keymap, "English (US)"), Some(47));
        assert_eq!(key_typing_v(&keymap, "English (Dvorak)"), Some(52));
        assert_eq!(key_typing_v(&keymap, "Russian"), None);
        assert_eq!(key_typing_v(&keymap, "unknown"), None);
    }

    #[test]
    fn a_keymap_that_was_cut_short_is_refused() {
        assert!(parse(KEYMAP.as_bytes().to_vec()).is_none());
    }
}

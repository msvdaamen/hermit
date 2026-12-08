//! The system-wide hotkey that summons the launcher.
//!
//! - Linux (Wayland only): the XDG desktop portal `GlobalShortcuts` interface. The
//!   compositor owns the binding, so the user may be asked to confirm it and
//!   changes it in the desktop's own shortcut settings, which Hermit can open.
//! - macOS and Windows: the `global-hotkey` crate, which registers the key
//!   directly. The user records the shortcut in Hermit, with a
//!   [`HotkeyField`].
//!
//! [`init`] registers it and keeps it as a GPUI global, which the setup and
//! settings windows read through [`status`] and [`owner`] and change through
//! [`set_shortcut`] or [`configure`]. The app chooses the first [`shortcut()`]
//! and keeps the one the user records: [`observe`] says when it changed.

mod field;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod native;
#[cfg(target_os = "linux")]
mod portal;
mod shortcut;

use gpui_kit::{App, BorrowAppContext as _, Global, SharedString, Subscription};

pub use field::HotkeyField;
pub use shortcut::Shortcut;

/// Whether the hotkey works.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// Registering, or registering again after the desktop portal went
    /// away: pressing the keys does nothing until the portal answers.
    Pending,
    /// Pressing these keys, one keycap each, opens the launcher.
    Active(Vec<SharedString>),
    /// The desktop keeps a shortcut for Hermit but has given it no keys.
    Unassigned,
    /// No hotkey could be registered; why, in words for the user.
    Failed(SharedString),
}

/// Who chooses the hotkey's keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    /// Hermit: the user records a shortcut in Hermit (macOS, Windows).
    Hermit,
    /// The desktop (Linux). `configurable` when Hermit can open the
    /// desktop's dialog for changing it; otherwise the user goes to the
    /// desktop's shortcut settings themselves.
    Desktop { configurable: bool },
}

/// The registered hotkey, as a GPUI global.
struct Hotkey {
    /// The keys Hermit registers where it owns them; see [`shortcut()`].
    shortcut: Shortcut,
    status: Status,
    owner: Owner,
    backend: Backend,
}

impl Global for Hotkey {}

enum Backend {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    Native(native::Registration),
    #[cfg(target_os = "linux")]
    Portal(portal::Portal),
    /// Registers nothing: no backend could start, or this platform has none.
    #[cfg(not(target_os = "linux"))]
    None,
    /// Records what Hermit asked for; refuses the shortcuts in `taken`.
    #[cfg(any(test, feature = "test-support"))]
    Fake {
        taken: Vec<Shortcut>,
        registered: Option<Shortcut>,
    },
}

impl Backend {
    /// Registers `shortcut` in place of the current one, which stays
    /// registered when this fails.
    fn register(&mut self, shortcut: &Shortcut) -> Result<(), SharedString> {
        match self {
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            Self::Native(registration) => registration.register(shortcut).map_err(|error| {
                tracing::warn!("could not register the hotkey {shortcut}: {error:#}");
                SharedString::from(
                    "Couldn't use this shortcut. Another app may be using it; try a different one.",
                )
            }),
            #[cfg(target_os = "linux")]
            Self::Portal(_) => {
                tracing::warn!("not registering {shortcut}: the desktop sets the hotkey");
                Err("Your desktop sets this shortcut.".into())
            }
            #[cfg(not(target_os = "linux"))]
            Self::None => Err("Global shortcuts aren't available.".into()),
            #[cfg(any(test, feature = "test-support"))]
            Self::Fake { taken, registered } => {
                if taken.contains(shortcut) {
                    return Err("Couldn't use this shortcut.".into());
                }
                *registered = Some(shortcut.clone());
                Ok(())
            }
        }
    }

    /// Stops listening for the current shortcut until it is registered again.
    fn unregister(&mut self) {
        match self {
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            Self::Native(registration) => registration.unregister(),
            #[cfg(target_os = "linux")]
            Self::Portal(_) => {}
            #[cfg(not(target_os = "linux"))]
            Self::None => {}
            #[cfg(any(test, feature = "test-support"))]
            Self::Fake { registered, .. } => *registered = None,
        }
    }

    /// Opens the desktop's dialog for changing the shortcut, if it has one.
    fn configure(&self) {
        match self {
            #[cfg(target_os = "linux")]
            Self::Portal(portal) => portal.configure(),
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            Self::Native(_) => {}
            #[cfg(not(target_os = "linux"))]
            Self::None => {}
            #[cfg(any(test, feature = "test-support"))]
            Self::Fake { .. } => {}
        }
    }
}

/// Registers the global hotkey and calls `on_press` on the main thread each time it
/// is pressed. When the hotkey cannot be registered, logs why and calls
/// `on_unavailable` once on the main thread; on Linux that happens later, once the
/// desktop portal has answered.
///
/// `shortcut` is the keys to register where Hermit owns them: the ones the
/// user last recorded, or [`Shortcut::default_hotkey`].
pub fn init(
    shortcut: Shortcut,
    cx: &mut App,
    on_press: impl Fn(&mut App) + 'static,
    on_unavailable: impl FnOnce(&mut App) + 'static,
) {
    #[cfg(target_os = "linux")]
    {
        let portal = portal::listen(cx, on_press, on_unavailable);
        cx.set_global(Hotkey {
            shortcut,
            status: Status::Pending,
            // Until the portal says which version it speaks.
            owner: Owner::Desktop {
                configurable: false,
            },
            backend: Backend::Portal(portal),
        });
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        let (backend, status) = match native::Registration::new(cx, on_press) {
            Ok(registration) => {
                let mut backend = Backend::Native(registration);
                let status = match backend.register(&shortcut) {
                    Ok(()) => {
                        tracing::info!("global hotkey registered: {shortcut}");
                        Status::Active(shortcut.keys())
                    }
                    Err(message) => Status::Failed(message),
                };
                (backend, status)
            }
            Err(error) => {
                tracing::error!("could not register the global hotkey: {error:#}");
                (
                    Backend::None,
                    Status::Failed("Global shortcuts aren't available.".into()),
                )
            }
        };
        let failed = matches!(status, Status::Failed(_));
        cx.set_global(Hotkey {
            shortcut,
            status,
            owner: Owner::Hermit,
            backend,
        });
        if failed {
            on_unavailable(cx);
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = on_press;
        tracing::error!("global hotkeys are not supported on this platform");
        cx.set_global(Hotkey {
            shortcut,
            status: Status::Failed("Global shortcuts aren't available.".into()),
            owner: Owner::Hermit,
            backend: Backend::None,
        });
        on_unavailable(cx);
    }
}

/// Whether the hotkey works, and its keys when it does.
pub fn status(cx: &App) -> &Status {
    &cx.global::<Hotkey>().status
}

/// Who chooses the hotkey's keys.
pub fn owner(cx: &App) -> Owner {
    cx.global::<Hotkey>().owner
}

/// The keys Hermit registers where it owns them ([`Owner::Hermit`]): those
/// [`init`] was given, until the user records others. Where the desktop owns
/// the keys, [`status`] has the ones it chose.
pub fn shortcut(cx: &App) -> &Shortcut {
    &cx.global::<Hotkey>().shortcut
}

/// Calls `on_change` whenever the hotkey's shortcut, status or owner changes,
/// for as long as the subscription is kept.
pub fn observe(cx: &mut App, on_change: impl FnMut(&mut App) + 'static) -> Subscription {
    cx.observe_global::<Hotkey>(on_change)
}

/// Makes `shortcut` the hotkey, when Hermit owns the keys. On failure the
/// previous shortcut stays, and the error says why in words for the user.
///
/// Nothing is saved here: [`observe`] the hotkey to keep its [`shortcut()`].
pub fn set_shortcut(shortcut: Shortcut, cx: &mut App) -> Result<(), SharedString> {
    cx.update_global::<Hotkey, _>(|hotkey, _| hotkey.backend.register(&shortcut))?;
    tracing::info!("global hotkey changed to {shortcut}");
    cx.update_global::<Hotkey, _>(|hotkey, _| {
        hotkey.status = Status::Active(shortcut.keys());
        hotkey.shortcut = shortcut;
    });
    Ok(())
}

/// Stops the hotkey from opening the launcher, so the keys can be recorded
/// as a new shortcut, until [`resume`].
pub fn pause(cx: &mut App) {
    cx.update_global::<Hotkey, _>(|hotkey, _| hotkey.backend.unregister());
}

/// Registers the [`shortcut()`] again after [`pause`].
pub fn resume(cx: &mut App) {
    if owner(cx) != Owner::Hermit {
        return;
    }
    let shortcut = shortcut(cx).clone();
    let registered = cx.update_global::<Hotkey, _>(|hotkey, _| hotkey.backend.register(&shortcut));
    match registered {
        Ok(()) => set_status(Status::Active(shortcut.keys()), cx),
        Err(message) => set_status(Status::Failed(message), cx),
    }
}

/// Opens the desktop's dialog for changing the shortcut, when the desktop
/// owns it and has one; see [`Owner::Desktop`].
pub fn configure(cx: &mut App) {
    cx.global::<Hotkey>().backend.configure();
}

fn set_status(status: Status, cx: &mut App) {
    cx.update_global::<Hotkey, _>(|hotkey, _| hotkey.status = status);
}

#[cfg(target_os = "linux")]
fn set_owner(owner: Owner, cx: &mut App) {
    cx.update_global::<Hotkey, _>(|hotkey, _| hotkey.owner = owner);
}

/// Sets up the hotkey as Hermit-owned and registered as `shortcut`, with a
/// backend that registers nothing, except that it refuses the shortcuts in
/// `taken`.
#[cfg(any(test, feature = "test-support"))]
pub fn init_for_test(shortcut: Shortcut, taken: Vec<Shortcut>, cx: &mut App) {
    cx.set_global(Hotkey {
        status: Status::Active(shortcut.keys()),
        owner: Owner::Hermit,
        backend: Backend::Fake {
            taken,
            registered: Some(shortcut.clone()),
        },
        shortcut,
    });
}

/// The shortcut the test backend has registered; `None` while paused.
#[cfg(any(test, feature = "test-support"))]
pub fn registered_for_test(cx: &App) -> Option<Shortcut> {
    match &cx.global::<Hotkey>().backend {
        Backend::Fake { registered, .. } => registered.clone(),
        _ => panic!("not set up with init_for_test"),
    }
}

/// Makes the desktop the owner of the keys, as on Linux.
#[cfg(any(test, feature = "test-support"))]
pub fn set_desktop_owned_for_test(status: Status, configurable: bool, cx: &mut App) {
    cx.update_global::<Hotkey, _>(|hotkey, _| {
        hotkey.status = status;
        hotkey.owner = Owner::Desktop { configurable };
    });
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    use super::{Shortcut, Status};

    fn init(taken: &[&str], cx: &mut TestAppContext) {
        cx.update(|cx| {
            let taken = taken.iter().map(|text| text.parse().unwrap()).collect();
            super::init_for_test(Shortcut::default_hotkey(), taken, cx);
        });
    }

    #[gpui_kit::test]
    fn a_new_shortcut_is_registered_and_kept(cx: &mut TestAppContext) {
        init(&[], cx);
        let shortcut: Shortcut = "ctrl-alt-k".parse().unwrap();
        cx.update(|cx| super::set_shortcut(shortcut.clone(), cx))
            .unwrap();
        cx.update(|cx| {
            assert_eq!(super::registered_for_test(cx), Some(shortcut.clone()));
            assert_eq!(super::shortcut(cx), &shortcut);
            assert_eq!(super::status(cx), &Status::Active(shortcut.keys()));
        });
    }

    #[gpui_kit::test]
    fn a_taken_shortcut_keeps_the_old_one(cx: &mut TestAppContext) {
        init(&["ctrl-alt-k"], cx);
        let result = cx.update(|cx| super::set_shortcut("ctrl-alt-k".parse().unwrap(), cx));
        assert!(result.is_err());
        cx.update(|cx| {
            let default = Shortcut::default_hotkey();
            assert_eq!(super::registered_for_test(cx), Some(default.clone()));
            assert_eq!(super::shortcut(cx), &default);
        });
    }

    #[gpui_kit::test]
    fn pausing_unregisters_until_resumed(cx: &mut TestAppContext) {
        init(&[], cx);
        cx.update(super::pause);
        cx.update(|cx| assert_eq!(super::registered_for_test(cx), None));
        cx.update(super::resume);
        cx.update(|cx| {
            assert_eq!(
                super::registered_for_test(cx),
                Some(Shortcut::default_hotkey())
            );
        });
    }
}

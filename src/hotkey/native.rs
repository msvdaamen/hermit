//! macOS and Windows backend: a direct registration through the `global-hotkey` crate.

use std::cell::Cell;
use std::rc::Rc;

use futures::StreamExt;
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use gpui_kit::{App, Task};

use super::Shortcut;

/// The registration of at most one hotkey, which can be replaced or paused.
pub(super) struct Registration {
    manager: GlobalHotKeyManager,
    /// The hotkey registered now; `None` while paused.
    registered: Option<HotKey>,
    /// The id of [`Self::registered`], shared with the task that receives
    /// presses, so a press of a hotkey just replaced is ignored.
    active_id: Rc<Cell<Option<u32>>>,
    _presses: Task<()>,
}

impl Registration {
    /// Listens for presses, calling `on_press` on the main thread for each
    /// press of the registered hotkey. Registers nothing yet.
    ///
    /// Must run on the main thread: macOS requires it, and on Windows the
    /// hotkey messages arrive on the thread that created the manager.
    pub(super) fn new(cx: &mut App, on_press: impl Fn(&mut App) + 'static) -> anyhow::Result<Self> {
        let manager = GlobalHotKeyManager::new()?;

        // The handler runs on the crate's event thread; forward presses to the main thread.
        let (sender, mut presses) = futures::channel::mpsc::unbounded();
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            if event.state() == HotKeyState::Pressed {
                // Fails only once the listener task is gone, when presses are moot.
                sender.unbounded_send(event.id()).ok();
            }
        }));

        let active_id = Rc::new(Cell::new(None));
        let presses = cx.spawn({
            let active_id = active_id.clone();
            async move |cx| {
                while let Some(id) = presses.next().await {
                    if active_id.get() == Some(id) {
                        cx.update(|cx| on_press(cx));
                    }
                }
            }
        });

        Ok(Self {
            manager,
            registered: None,
            active_id,
            _presses: presses,
        })
    }

    /// Registers `shortcut` in place of the current hotkey. The current one
    /// stays registered when this fails.
    pub(super) fn register(&mut self, shortcut: &Shortcut) -> anyhow::Result<()> {
        let hotkey: HotKey = shortcut.hotkey_spec().parse()?;
        if self.registered == Some(hotkey) {
            return Ok(());
        }
        self.manager.register(hotkey)?;
        if let Some(previous) = self.registered.replace(hotkey)
            && let Err(error) = self.manager.unregister(previous)
        {
            tracing::warn!("could not unregister the previous hotkey: {error}");
        }
        self.active_id.set(Some(hotkey.id()));
        Ok(())
    }

    /// Unregisters the current hotkey, so its keys reach the focused app.
    pub(super) fn unregister(&mut self) {
        self.active_id.set(None);
        if let Some(hotkey) = self.registered.take()
            && let Err(error) = self.manager.unregister(hotkey)
        {
            tracing::warn!("could not unregister the hotkey: {error}");
        }
    }
}

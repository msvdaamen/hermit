//! The clipboard through the compositor's data-control protocol, which is
//! made for clipboard managers: it works without focus. It exists under two
//! names that are the same but for that: the standard's and, on compositors
//! of before it, that of wlroots.

use std::io::{PipeReader, PipeWriter};
use std::os::fd::{AsFd as _, OwnedFd};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use anyhow::Context as _;
use futures::channel::oneshot;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_callback::{self, WlCallback};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Dispatch, QueueHandle, event_created_child};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self as ext_device, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_offer_v1::{self as ext_offer, ExtDataControlOfferV1},
    ext_data_control_source_v1::{self as ext_source, ExtDataControlSourceV1},
};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1::{self as wlr_device, ZwlrDataControlDeviceV1},
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
    zwlr_data_control_offer_v1::{self as wlr_offer, ZwlrDataControlOfferV1},
    zwlr_data_control_source_v1::{self as wlr_source, ZwlrDataControlSourceV1},
};

use super::{Backend, Entry, Held};

/// A connection to the compositor of its own, with a thread that hands over
/// what Hermit put on the clipboard. It stays for as long as Hermit runs, as
/// what it put there would go with it.
pub(in crate::linux) struct DataControl {
    connection: Connection,
    queue: QueueHandle<Events>,
    device: Device,
    shared: Arc<Mutex<Shared>>,
}

#[derive(Default)]
struct Shared {
    /// What the compositor says is on the clipboard, Hermit's own included.
    offer: Option<(Offer, Vec<String>)>,
    /// What Hermit put there, until something else is.
    own: Option<Arc<Entry>>,
    changes: u64,
    /// Whether the connection was lost, or the compositor ended the device.
    is_closed: bool,
}

impl DataControl {
    /// Fails when the compositor has no such protocol. Waits for it to answer,
    /// which takes a millisecond or so.
    pub(in crate::linux) fn open() -> anyhow::Result<Self> {
        let connection = Connection::connect_to_env().context("connecting to the compositor")?;
        let (globals, mut events) =
            registry_queue_init::<Events>(&connection).context("listing what it offers")?;
        let queue = events.handle();
        let seat: WlSeat = globals
            .bind(&queue, 1..=1, ())
            .context("finding the seat")?;
        let device = if let Ok(manager) = globals.bind(&queue, 1..=1, ()) {
            Device::new_ext(manager, &seat, &queue)
        } else {
            let manager = globals
                .bind(&queue, 1..=2, ())
                .context("the compositor has no data control")?;
            Device::new_wlr(manager, &seat, &queue)
        };

        let shared = Arc::new(Mutex::new(Shared::default()));
        let mut state = Events {
            shared: shared.clone(),
            offers: Vec::new(),
        };
        // For what is on the clipboard to be known from the start.
        events
            .roundtrip(&mut state)
            .context("asking for the clipboard")?;
        thread::Builder::new()
            .name("clipboard".into())
            .spawn(move || {
                let error = loop {
                    if let Err(error) = events.blocking_dispatch(&mut state) {
                        break error;
                    }
                };
                tracing::warn!("lost the connection to the clipboard: {error}");
                lock(&state.shared).is_closed = true;
            })
            .context("starting a thread")?;
        Ok(Self {
            connection,
            queue,
            device,
            shared,
        })
    }

    pub(in crate::linux) fn is_closed(&self) -> bool {
        lock(&self.shared).is_closed
    }

    /// Waits until the compositor has done everything asked of it, and Hermit
    /// has heard of what happened before.
    async fn sync(&self) -> anyhow::Result<()> {
        anyhow::ensure!(!self.is_closed(), "the connection was lost");
        let (done, is_done) = oneshot::channel();
        let done = Mutex::new(Some(done));
        self.connection.display().sync(&self.queue, done);
        self.connection.flush().context("asking the compositor")?;
        is_done.await.context("the connection was lost")
    }
}

impl Backend for DataControl {
    async fn held(&self) -> anyhow::Result<(Held, u64)> {
        self.sync().await?;
        let shared = lock(&self.shared);
        let held = match (&shared.own, &shared.offer) {
            (Some(own), _) => Held::Own(own.clone()),
            (None, Some((_, types))) => Held::Other(types.clone()),
            (None, None) => Held::Nothing,
        };
        Ok((held, shared.changes))
    }

    async fn receive(&self, name: &str) -> anyhow::Result<PipeReader> {
        let (reader, writer) = std::io::pipe()?;
        {
            let shared = lock(&self.shared);
            let (offer, _) = shared.offer.as_ref().context("the clipboard is empty")?;
            offer.receive(name.to_owned(), &writer);
        }
        // Sends the pipe. Hermit's own end of it must be closed after that,
        // for the reader to see when the app closes its.
        self.connection.flush().context("asking the compositor")?;
        Ok(reader)
    }

    async fn set(&self, entry: Option<Arc<Entry>>) -> anyhow::Result<()> {
        {
            // Held until Hermit's note agrees with what it asked for.
            let mut shared = lock(&self.shared);
            self.device.set_selection(entry.as_ref(), &self.queue);
            shared.own = entry;
        }
        self.sync().await
    }
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    // Nothing that panics runs while it is held.
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Hears what the compositor says.
struct Events {
    shared: Arc<Mutex<Shared>>,
    /// Those announced, of which it is not yet known what they are for.
    offers: Vec<(Offer, Vec<String>)>,
}

impl Events {
    fn offer_type(&mut self, offer: Offer, name: String) {
        if let Some((_, types)) = self.offers.iter_mut().find(|(known, _)| *known == offer) {
            types.push(name);
        }
    }

    fn take(&mut self, offer: Option<Offer>) -> Option<(Offer, Vec<String>)> {
        let offer = offer?;
        let ix = self.offers.iter().position(|(known, _)| *known == offer)?;
        Some(self.offers.swap_remove(ix))
    }

    fn clipboard_changed(&mut self, offer: Option<Offer>) {
        let offer = self.take(offer);
        let mut shared = lock(&self.shared);
        shared.changes += 1;
        if let Some((old, _)) = std::mem::replace(&mut shared.offer, offer) {
            old.destroy();
        }
    }

    fn selection_changed(&mut self, offer: Option<Offer>) {
        if let Some((offer, _)) = self.take(offer) {
            offer.destroy();
        }
    }

    fn replaced(&self, entry: &Arc<Entry>) {
        let mut shared = lock(&self.shared);
        if shared
            .own
            .as_ref()
            .is_some_and(|own| Arc::ptr_eq(own, entry))
        {
            shared.own = None;
        }
    }
}

/// Hands over `entry` on a thread of its own, as the app may take its time.
fn hand_over(entry: &Arc<Entry>, name: String, pipe: OwnedFd) {
    let entry = entry.clone();
    let started = thread::Builder::new()
        .name("clipboard-send".into())
        .spawn(move || {
            if let Err(error) = entry.hand_over(&name, pipe) {
                tracing::debug!("an app did not take what is on the clipboard: {error:#}");
            }
        });
    if let Err(error) = started {
        tracing::warn!("could not hand over what is on the clipboard: {error}");
    }
}

#[derive(PartialEq)]
enum Offer {
    Ext(ExtDataControlOfferV1),
    Wlr(ZwlrDataControlOfferV1),
}

impl Offer {
    fn receive(&self, name: String, pipe: &PipeWriter) {
        match self {
            Self::Ext(offer) => offer.receive(name, pipe.as_fd()),
            Self::Wlr(offer) => offer.receive(name, pipe.as_fd()),
        }
    }

    fn destroy(&self) {
        match self {
            Self::Ext(offer) => offer.destroy(),
            Self::Wlr(offer) => offer.destroy(),
        }
    }
}

/// The clipboard of a seat, and what makes the contents to put there.
enum Device {
    Ext(ExtDataControlManagerV1, ExtDataControlDeviceV1),
    Wlr(ZwlrDataControlManagerV1, ZwlrDataControlDeviceV1),
}

impl Device {
    fn new_ext(
        manager: ExtDataControlManagerV1,
        seat: &WlSeat,
        queue: &QueueHandle<Events>,
    ) -> Self {
        let device = manager.get_data_device(seat, queue, ());
        Self::Ext(manager, device)
    }

    fn new_wlr(
        manager: ZwlrDataControlManagerV1,
        seat: &WlSeat,
        queue: &QueueHandle<Events>,
    ) -> Self {
        let device = manager.get_data_device(seat, queue, ());
        Self::Wlr(manager, device)
    }

    fn set_selection(&self, entry: Option<&Arc<Entry>>, queue: &QueueHandle<Events>) {
        match self {
            Self::Ext(manager, device) => {
                let source = entry.map(|entry| {
                    let source = manager.create_data_source(queue, entry.clone());
                    entry.types().for_each(|name| source.offer(name.to_owned()));
                    source
                });
                device.set_selection(source.as_ref());
            }
            Self::Wlr(manager, device) => {
                let source = entry.map(|entry| {
                    let source = manager.create_data_source(queue, entry.clone());
                    entry.types().for_each(|name| source.offer(name.to_owned()));
                    source
                });
                device.set_selection(source.as_ref());
            }
        }
    }
}

/// What to do on the events of the protocol, for one of its names.
macro_rules! hear {
    ($offer:path, $manager:ty, $device:ty, $device_event:ident, $offer_proxy:ty, $offer_event:ident, $source:ty, $source_event:ident) => {
        ignore!($manager);

        impl Dispatch<$device, ()> for Events {
            fn event(
                this: &mut Self,
                _: &$device,
                event: $device_event::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                match event {
                    $device_event::Event::DataOffer { id } => {
                        this.offers.push(($offer(id), Vec::new()));
                    }
                    $device_event::Event::Selection { id } => {
                        this.clipboard_changed(id.map($offer));
                    }
                    $device_event::Event::PrimarySelection { id } => {
                        this.selection_changed(id.map($offer));
                    }
                    // Nothing put there gets anywhere any more.
                    $device_event::Event::Finished => lock(&this.shared).is_closed = true,
                    _ => {}
                }
            }

            event_created_child!(Events, $device, [
                $device_event::EVT_DATA_OFFER_OPCODE => ($offer_proxy, ()),
            ]);
        }

        impl Dispatch<$offer_proxy, ()> for Events {
            fn event(
                this: &mut Self,
                offer: &$offer_proxy,
                event: $offer_event::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                if let $offer_event::Event::Offer { mime_type } = event {
                    this.offer_type($offer(offer.clone()), mime_type);
                }
            }
        }

        impl Dispatch<$source, Arc<Entry>> for Events {
            fn event(
                this: &mut Self,
                source: &$source,
                event: $source_event::Event,
                entry: &Arc<Entry>,
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                match event {
                    $source_event::Event::Send { mime_type, fd } => {
                        hand_over(entry, mime_type, fd);
                    }
                    $source_event::Event::Cancelled => {
                        this.replaced(entry);
                        source.destroy();
                    }
                    _ => {}
                }
            }
        }
    };
}

/// These say nothing that matters here.
macro_rules! ignore {
    ($proxy:ty) => {
        impl Dispatch<$proxy, ()> for Events {
            fn event(
                _: &mut Self,
                _: &$proxy,
                _: <$proxy as wayland_client::Proxy>::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }
    };
}

hear!(
    Offer::Ext,
    ExtDataControlManagerV1,
    ExtDataControlDeviceV1,
    ext_device,
    ExtDataControlOfferV1,
    ext_offer,
    ExtDataControlSourceV1,
    ext_source
);
hear!(
    Offer::Wlr,
    ZwlrDataControlManagerV1,
    ZwlrDataControlDeviceV1,
    wlr_device,
    ZwlrDataControlOfferV1,
    wlr_offer,
    ZwlrDataControlSourceV1,
    wlr_source
);

ignore!(WlSeat);

impl Dispatch<WlRegistry, GlobalListContents> for Events {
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

type Done = Mutex<Option<oneshot::Sender<()>>>;

impl Dispatch<WlCallback, Done> for Events {
    fn event(
        _: &mut Self,
        _: &WlCallback,
        _: wl_callback::Event,
        done: &Done,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let done = done.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(done) = done {
            // Fails when no one waits any more.
            done.send(()).ok();
        }
    }
}

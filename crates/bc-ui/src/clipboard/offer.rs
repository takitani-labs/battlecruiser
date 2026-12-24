//! The clipboard over a connection of our own, through ext-data-control. That needs neither focus nor a window, so any
//! thread may read.

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::retry_on_intr;
use std::io::{self, PipeReader, Read as _};
use std::os::fd::AsFd as _;
use std::sync::Mutex;
use std::time::Instant;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop, event_created_child,
};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self as device, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_offer_v1::{self as offer, ExtDataControlOfferV1},
};

/// What the clipboard held when somebody asked. Its programs can be asked for it until something else is copied.
pub struct Offer {
    connection: Connection,
    offer: ExtDataControlOfferV1,
    pub types: Vec<String>,
    /// The objects live as long as it does.
    _queue: EventQueue<Seen>,
}

#[derive(Default)]
struct Seen {
    selection: Option<ExtDataControlOfferV1>,
}

type Types = Mutex<Vec<String>>;

impl Offer {
    /// Two round trips to the compositor and no other program: well below a millisecond. `None` when nothing was copied,
    /// or when the compositor keeps the clipboard to itself.
    pub fn current() -> Option<Self> {
        let connection = Connection::connect_to_env().ok()?;
        let (globals, mut queue) = registry_queue_init::<Seen>(&connection).ok()?;
        let handle = queue.handle();
        let manager: ExtDataControlManagerV1 = globals.bind(&handle, 1..=1, ()).ok()?;
        let seat: WlSeat = globals.bind(&handle, 1..=1, ()).ok()?;
        manager.get_data_device(&seat, &handle, ());
        let mut seen = Seen::default();
        queue.roundtrip(&mut seen).ok()?;
        let offer = seen.selection?;
        let types = offer.data::<Types>()?.lock().ok()?.clone();
        Some(Self {
            connection,
            offer,
            types,
            _queue: queue,
        })
    }

    /// Asks the program that holds it to write into a pipe. It has been asked once this returns, whatever is copied
    /// after that.
    pub fn ask(&self, kind: &str) -> io::Result<PipeReader> {
        let (pipe, writer) = io::pipe()?;
        self.offer.receive(kind.into(), writer.as_fd());
        self.connection.roundtrip().map_err(io::Error::other)?;
        Ok(pipe)
    }
}

/// Waits until `end` for whoever writes.
pub fn drain(mut pipe: PipeReader, max: usize, end: Instant) -> io::Result<Vec<u8>> {
    let mut bytes = vec![];
    let mut piece = vec![0; 64 * 1024];
    loop {
        let left = end.saturating_duration_since(Instant::now());
        let left = Timespec::try_from(left).map_err(io::Error::other)?;
        let mut ready = [PollFd::new(&pipe, PollFlags::IN)];
        if retry_on_intr(|| poll(&mut ready, Some(&left)))? == 0 {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let count = pipe.read(&mut piece)?;
        if count == 0 {
            return Ok(bytes);
        }
        bytes.extend_from_slice(&piece[..count]);
        if bytes.len() > max {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
    }
}

delegate_noop!(Seen: ignore WlSeat);
delegate_noop!(Seen: ignore ExtDataControlManagerV1);

impl Dispatch<WlRegistry, GlobalListContents> for Seen {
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

impl Dispatch<ExtDataControlDeviceV1, ()> for Seen {
    fn event(
        seen: &mut Self,
        _: &ExtDataControlDeviceV1,
        event: device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let device::Event::Selection { id } = event {
            seen.selection = id;
        }
    }

    event_created_child!(Seen, ExtDataControlDeviceV1, [
        device::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, Types::default()),
    ]);
}

impl Dispatch<ExtDataControlOfferV1, Types> for Seen {
    fn event(
        _: &mut Self,
        _: &ExtDataControlOfferV1,
        event: offer::Event,
        types: &Types,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let offer::Event::Offer { mime_type } = event
            && let Ok(mut types) = types.lock()
        {
            types.push(mime_type);
        }
    }
}

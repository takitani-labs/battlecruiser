//! The clipboard over a connection of our own, through ext-data-control. That needs neither focus nor a window, so any
//! thread may read.

use std::io::{self, PipeReader};
use std::os::fd::AsFd as _;
use std::sync::Mutex;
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

//! Holds a picture for the other programs. GPUI offers them text and nothing else.

use std::fs::File;
use std::io::Write as _;
use std::thread;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop, event_created_child};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self as device, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_offer_v1::ExtDataControlOfferV1,
    ext_data_control_source_v1::{self as source, ExtDataControlSourceV1},
};

struct Held {
    png: Vec<u8>,
    /// Somebody copied something else.
    over: bool,
}

/// A thread waits for whoever pastes, until something else is copied. `None` when the compositor keeps the clipboard to
/// itself.
pub fn picture(png: Vec<u8>) -> Option<()> {
    let connection = Connection::connect_to_env().ok()?;
    let (globals, mut queue) = registry_queue_init::<Held>(&connection).ok()?;
    let handle = queue.handle();
    let manager: ExtDataControlManagerV1 = globals.bind(&handle, 1..=1, ()).ok()?;
    let seat: WlSeat = globals.bind(&handle, 1..=1, ()).ok()?;
    let device = manager.get_data_device(&seat, &handle, ());
    let source = manager.create_data_source(&handle, ());
    source.offer("image/png".into());
    device.set_selection(Some(&source));
    let mut held = Held { png, over: false };
    queue.roundtrip(&mut held).ok()?;
    let wait = move || while !held.over && queue.blocking_dispatch(&mut held).is_ok() {};
    let thread = thread::Builder::new().name("clipboard".into());
    thread.spawn(wait).ok()?;
    Some(())
}

delegate_noop!(Held: ignore WlSeat);
delegate_noop!(Held: ignore ExtDataControlManagerV1);
delegate_noop!(Held: ignore ExtDataControlOfferV1);

impl Dispatch<WlRegistry, GlobalListContents> for Held {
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

impl Dispatch<ExtDataControlDeviceV1, ()> for Held {
    fn event(
        _: &mut Self,
        _: &ExtDataControlDeviceV1,
        _: device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }

    event_created_child!(Held, ExtDataControlDeviceV1, [
        device::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ()),
    ]);
}

impl Dispatch<ExtDataControlSourceV1, ()> for Held {
    fn event(
        held: &mut Self,
        _: &ExtDataControlSourceV1,
        event: source::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            // Whoever stops reading in the middle has all it wants.
            source::Event::Send { fd, .. } => drop(File::from(fd).write_all(&held.png)),
            source::Event::Cancelled => held.over = true,
            _ => {}
        }
    }
}

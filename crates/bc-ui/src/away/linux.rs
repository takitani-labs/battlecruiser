//! Over a Wayland connection of its own, through `ext-idle-notify-v1`.

use super::IDLE_MS;
use crate::format::now;
use bc_proto::Millis;
use smol::channel::Sender;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Dispatch, Proxy as _, QueueHandle, delegate_noop};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1::{self as notification, ExtIdleNotificationV1},
    ext_idle_notifier_v1::ExtIdleNotifierV1,
};

const TIMEOUT_MS: u32 = IDLE_MS as u32;

struct State {
    tx: Sender<Option<Millis>>,
    sent: bool,
    closed: bool,
}

impl State {
    fn tell(&mut self, since: Option<Millis>) {
        self.sent = true;
        if self.tx.send_blocking(since).is_err() {
            self.closed = true;
        }
    }
}

/// Ends when the desktop does not support the protocol or the connection ends.
pub fn run(tx: Sender<Option<Millis>>) {
    let Ok(connection) = Connection::connect_to_env() else {
        return;
    };
    let Ok((globals, mut queue)) = registry_queue_init::<State>(&connection) else {
        return;
    };
    let handle = queue.handle();
    let Ok(notifier) = globals.bind::<ExtIdleNotifierV1, _, _>(&handle, 1..=2, ()) else {
        return;
    };
    let Ok(seat) = globals.bind::<WlSeat, _, _>(&handle, 1..=1, ()) else {
        return;
    };
    let _notification = if notifier.version() >= 2 {
        notifier.get_input_idle_notification(TIMEOUT_MS, &seat, &handle, ())
    } else {
        notifier.get_idle_notification(TIMEOUT_MS, &seat, &handle, ())
    };
    let mut state = State {
        tx,
        sent: false,
        closed: false,
    };
    if queue.roundtrip(&mut state).is_err() || state.closed {
        return;
    }
    if !state.sent && state.tx.send_blocking(None).is_err() {
        return;
    }
    while !state.closed && queue.blocking_dispatch(&mut state).is_ok() {}
}

delegate_noop!(State: ignore WlSeat);
delegate_noop!(State: ignore ExtIdleNotifierV1);

impl Dispatch<WlRegistry, GlobalListContents> for State {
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

impl Dispatch<ExtIdleNotificationV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtIdleNotificationV1,
        event: notification::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            notification::Event::Idled => state.tell(Some(now().saturating_sub(IDLE_MS))),
            notification::Event::Resumed => state.tell(None),
            _ => {}
        }
    }
}

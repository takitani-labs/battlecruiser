//! The way in for phones needs what Tailscale and the network tell, and nobody asks them on Windows yet.

pub mod push;

use crate::core::Input;
use crate::core::phones::AtDoor;
use crate::hub::Sender;
use bc_proto::Access;

#[derive(Clone, Default)]
pub struct Place;

pub async fn run(_: Place, hub: Sender, _: String) {
    let why = "Phones can't connect to Battlecruiser on Windows yet.".into();
    let access = Input::Phone(AtDoor::Access(Access::Blocked { why }));
    let _ = hub.send(access.into()).await;
}

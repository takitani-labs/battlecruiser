use super::{Answered, CallFailed, Store, Waiting};
use bc_proto::{Call, MAX_QUEUED, Picture, PictureId};
use smol::channel::{Sender, bounded};

/// How much of what the daemon lets wait may be pictures. The largest one fits, and all else has as much.
const ROOM: u64 = MAX_QUEUED as u64 / 2;

pub(super) struct Wanted {
    id: PictureId,
    small: bool,
    /// In base64. A small version has less, but whether there is one is not known before.
    bytes: u64,
    tell: Sender<Answered>,
}

impl Store {
    /// Like `call`, but it waits until there is room for the answer.
    pub(crate) fn picture(
        &mut self,
        picture: Picture,
        small: bool,
    ) -> impl Future<Output = Answered> + Send + use<> {
        let (tell, answer) = bounded(1);
        if self.send.is_some() {
            let wanted = Wanted {
                id: picture.id,
                small,
                bytes: picture.bytes.div_ceil(3).saturating_mul(4),
                tell,
            };
            // Somebody looks at that one alone, whatever a list still wants.
            match small {
                true => self.wanted.push_back(wanted),
                false => self.wanted.push_front(wanted),
            }
            self.ask_for_pictures();
        }
        async move { answer.recv().await.unwrap_or(Err(CallFailed::Offline)) }
    }

    pub(super) fn ask_for_pictures(&mut self) {
        // The daemon also answers whoever no longer waits.
        let mut coming = (self.waiting.values())
            .map(|waiting| match waiting {
                Waiting::Picture(bytes, _) => *bytes,
                _ => 0,
            })
            .fold(0, u64::saturating_add);
        while let Some(next) = self.wanted.pop_front_if(|next| {
            let all = coming.saturating_add(next.bytes);
            next.tell.is_closed() || coming == 0 || all <= ROOM
        }) {
            if next.tell.is_closed() {
                continue;
            }
            coming = coming.saturating_add(next.bytes);
            let Wanted { id, small, .. } = next;
            let waiting = Waiting::Picture(next.bytes, next.tell);
            self.ask(Call::Picture { id, small }, waiting);
        }
    }
}

#[cfg(test)]
mod tests;

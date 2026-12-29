//! Nobody listens here. The words are always the same ones, and come a moment after the microphone went off.

use crate::{World, error, lock};
use bc_proto::*;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread::{self, sleep};
use std::time::Duration;

#[derive(Default)]
pub struct Voice {
    dictation: Dictation,
    /// There is no program that writes anything down.
    pub mute: bool,
    /// Who waits for the words.
    hears: Option<(Sender<Vec<u8>>, u64)>,
}

impl Voice {
    pub fn choose(&mut self, dictation: Dictation) {
        self.dictation = dictation;
    }

    pub fn found(&self) -> Reply {
        let found = [Scribe::Voxtype, Scribe::Superwhisper];
        Reply::Dictation {
            dictation: self.dictation.clone(),
            found: found.into_iter().filter(|_| !self.mute).collect(),
        }
    }

    fn writes(&self) -> Result<(), CallError> {
        let own = self.dictation.scribe == Some(Scribe::Command);
        if self.mute && !own {
            let why = "Nothing writes down what you say yet.";
            return Err(error(ErrorCode::NotFound, why));
        }
        Ok(())
    }
}

pub fn call(world: &Arc<Mutex<World>>, send: &Sender<Vec<u8>>, id: u64, call: Call) {
    let after = |millis: u64, to: Sender<Vec<u8>>, id, result: Result<Reply, CallError>| {
        thread::spawn(move || {
            sleep(Duration::from_millis(millis));
            let _ = to.send(encode(&ServerMsg::Reply { id, result }));
        });
    };
    let words = || Reply::Heard {
        text: "Look at the tests of the importer first.".into(),
        translated: None,
    };
    let voice = &mut lock(world).voice;
    let writes = voice.writes();
    match call {
        Call::Listen => after(400, send.clone(), id, writes.map(|()| Reply::Done)),
        Call::Hear => voice.hears = Some((send.clone(), id)),
        Call::WriteDown { .. } => after(1500, send.clone(), id, writes.map(|()| words())),
        Call::StopListening { keep } => {
            if let Some((to, hears)) = voice.hears.take() {
                let gone = || error(ErrorCode::Gone, "No longer available.");
                after(1500, to, hears, keep.then(words).ok_or_else(gone));
            }
            after(0, send.clone(), id, Ok(Reply::Done));
        }
        _ => {}
    }
}

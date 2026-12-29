//! Nobody listens here. The words are always the same ones, and come a moment after the microphone went off.

use crate::error;
use bc_proto::*;
use std::sync::mpsc::{self, RecvTimeoutError, Sender, TryRecvError};
use std::thread::{self, sleep};
use std::time::Duration;

#[derive(Default)]
pub struct Voice {
    dictation: Dictation,
    /// There is no program that writes anything down.
    pub mute: bool,
    listening: Option<Listening>,
}

struct Listening {
    client: thread::ThreadId,
    hears: Option<(Sender<Vec<u8>>, u64)>,
    _stop: Sender<()>,
}

fn gone() -> CallError {
    error(ErrorCode::Gone, "No longer available.")
}

impl Voice {
    pub fn stop(&mut self, client: thread::ThreadId) -> Option<(Sender<Vec<u8>>, u64)> {
        self.listening.take_if(|l| l.client == client)?.hears
    }

    pub fn off(&mut self) {
        if let Some((to, id)) = self.listening.take().and_then(|l| l.hears) {
            let _ = to.send(encode(&ServerMsg::Reply {
                id,
                result: Err(gone()),
            }));
        }
    }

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

pub fn call(voice: &mut Voice, send: &Sender<Vec<u8>>, id: u64, call: Call) {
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
    let writes = voice.writes();
    match call {
        Call::Listen if voice.listening.is_some() => {
            let busy = error(ErrorCode::Busy, "Another window has the microphone.");
            after(0, send.clone(), id, Err(busy));
        }
        Call::Listen if writes.is_err() => {
            after(400, send.clone(), id, writes.map(|()| Reply::Done))
        }
        Call::Listen => {
            let (stop, stopped) = mpsc::channel();
            voice.listening = Some(Listening {
                client: thread::current().id(),
                hears: None,
                _stop: stop,
            });
            let meter = voice.dictation.scribe != Some(Scribe::Voxtype);
            let to = send.clone();
            thread::spawn(move || {
                if stopped.recv_timeout(Duration::from_millis(400))
                    != Err(RecvTimeoutError::Timeout)
                {
                    let result = Err(gone());
                    let _ = to.send(encode(&ServerMsg::Reply { id, result }));
                    return;
                }
                let result = Ok(Reply::Done);
                if to.send(encode(&ServerMsg::Reply { id, result })).is_err() || !meter {
                    return;
                }
                let speech = [
                    0, 32, 96, 165, 132, 70, 118, 208, 152, 61, 0, 0, 42, 156, 201, 114, 50, 0, 0,
                    0,
                ];
                for level in speech.into_iter().cycle() {
                    let msg = ServerMsg::SoundLevel { listen: id, level };
                    if stopped.recv_timeout(Duration::from_millis(80))
                        != Err(RecvTimeoutError::Timeout)
                        || stopped.try_recv() != Err(TryRecvError::Empty)
                        || to.send(encode(&msg)).is_err()
                    {
                        break;
                    }
                }
            });
        }
        Call::Hear => {
            if let Some(listening) = &mut voice.listening
                && listening.client == thread::current().id()
            {
                listening.hears = Some((send.clone(), id));
            } else {
                after(0, send.clone(), id, Err(gone()));
            }
        }
        Call::WriteDown { .. } => after(1500, send.clone(), id, writes.map(|()| words())),
        Call::StopListening { keep } => {
            if let Some((to, hears)) = voice.stop(thread::current().id()) {
                after(1500, to, hears, keep.then(words).ok_or_else(gone));
            }
            after(0, send.clone(), id, Ok(Reply::Done));
        }
        _ => {}
    }
}

#[test]
fn cancelling_while_starting_refuses_the_listen_call() {
    let mut voice = Voice::default();
    let (send, replies) = mpsc::channel();
    call(&mut voice, &send, 42, Call::Listen);
    voice.stop(thread::current().id());
    drop(send);
    assert_eq!(
        replies.recv_timeout(Duration::from_secs(2)).unwrap(),
        encode(&ServerMsg::Reply {
            id: 42,
            result: Err(gone())
        })
    );
    assert!(replies.recv().is_err());
}

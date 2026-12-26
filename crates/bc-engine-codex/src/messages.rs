use bc_engine::{Cx, Event};
use bc_proto::RequestId;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The messages that Codex has, or is about to have, but that are not yet in the conversation.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Messages {
    all: Vec<Message>,
    /// The turn that ended last. That it took a message can be said after its end.
    over: String,
}

#[derive(Serialize, Deserialize)]
struct Message {
    call: u64,
    /// `None` for the answer to a question, which goes in as a message too.
    request: Option<RequestId>,
    turn: Option<String>,
}

impl Message {
    fn unread(self, cx: &mut Cx) {
        cx.events.extend(self.request.map(Event::Unread));
    }
}

impl Messages {
    pub fn sent(&mut self, call: u64, request: Option<RequestId>) {
        self.all.push(Message {
            call,
            request,
            turn: None,
        });
    }

    pub fn any(&self) -> bool {
        !self.all.is_empty()
    }

    pub fn only(&self, call: u64) -> bool {
        matches!(self.all.as_slice(), [one] if one.call == call)
    }

    /// Whether there is one of which it is not known which turn has it.
    pub fn unplaced(&self) -> bool {
        self.all.iter().any(|m| m.turn.is_none())
    }

    pub fn accepted(&mut self, call: u64, turn: Option<&str>, cx: &mut Cx) {
        let Some(at) = self.all.iter().position(|m| m.call == call) else {
            return;
        };
        match turn {
            Some(turn) if turn != self.over => {
                if let Some(message) = self.all.get_mut(at) {
                    message.turn = Some(turn.into());
                }
            }
            _ => self.all.remove(at).unread(cx),
        }
    }

    pub fn read(&mut self, client: &Value, cx: &mut Cx) {
        let id: Option<RequestId> = client.as_str().and_then(|id| id.parse().ok());
        if let Some(at) = self.all.iter().position(|m| m.request == id) {
            let message = self.all.remove(at);
            cx.events.extend(message.request.map(Event::Read));
        }
    }

    pub fn ended(&mut self, turn: &str, cx: &mut Cx) {
        self.over = turn.into();
        let of_turn = |m: &mut Message| m.turn.as_deref() == Some(turn);
        for message in self.all.extract_if(.., of_turn) {
            message.unread(cx);
        }
    }
}

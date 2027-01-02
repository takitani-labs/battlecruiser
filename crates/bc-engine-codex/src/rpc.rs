use bc_engine::Cx;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;

/// What a request of ours is for. Only those whose answer matters are kept.
#[derive(Serialize, Deserialize)]
pub(crate) enum Sent {
    Initialize,
    AddEnvironment,
    EnvironmentInfo,
    Models,
    Thread,
    Message,
    /// Which files the skills in the messages that wait are in.
    Skills,
    /// Which commands still run in this thread.
    Commands(String),
}

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Rpc {
    last: u64,
    sent: HashMap<u64, Sent>,
}

impl Rpc {
    pub fn call(&mut self, method: &str, params: Value, cx: &mut Cx) -> u64 {
        self.last = self.last.saturating_add(1);
        let mut line = json!({"id":self.last,"method":method});
        // Passing it through json! would copy every picture again.
        line["params"] = params;
        cx.lines.push(line.to_string());
        self.last
    }

    pub fn ask(&mut self, sent: Sent, method: &str, params: Value, cx: &mut Cx) -> u64 {
        let id = self.call(method, params, cx);
        self.sent.insert(id, sent);
        id
    }

    pub fn answered(&mut self, id: u64) -> Option<Sent> {
        self.sent.remove(&id)
    }
}

/// To a request of the server's.
pub(crate) fn answer(id: &Value, result: Value, cx: &mut Cx) {
    cx.lines.push(json!({"id":id,"result":result}).to_string());
}

pub(crate) fn refuse(id: &Value, cx: &mut Cx) {
    let error = json!({"code":-32601,"message":"This client does not support the request."});
    cx.lines.push(json!({"id":id,"error":error}).to_string());
}

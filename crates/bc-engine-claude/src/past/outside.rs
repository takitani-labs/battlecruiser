use super::replay::Replay;
use crate::{string, tools::on_model};
use bc_engine::{Cx, Reader, frame, rows::Paths};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The session of a Claude that somebody else runs, as the file that it writes.
#[derive(Serialize, Deserialize)]
pub(crate) struct Transcript {
    replay: Replay,
    model: String,
}

impl Transcript {
    pub(crate) fn question(&self) -> Option<bc_engine::Key> {
        self.replay.question()
    }

    pub fn new(paths: Paths) -> Self {
        Self {
            replay: Replay::new(paths),
            model: String::new(),
        }
    }

    pub(crate) fn interactive(&mut self, row: Value, cx: &mut Cx) {
        self.replay.row(row, false);
        self.tell(cx);
    }

    pub(crate) fn settle(&mut self, cx: &mut Cx) {
        self.replay.close();
        self.tell(cx);
    }

    fn tell(&mut self, cx: &mut Cx) {
        let told = std::mem::take(&mut self.replay.out);
        cx.events.extend(told.into_iter().map(|(_, event)| event));
    }
}

impl Reader for Transcript {
    fn line(&mut self, line: &[u8], cx: &mut Cx) {
        let Some(row) = frame(line).filter(|row| row["isSidechain"] != true) else {
            return;
        };
        let model = string(&row["message"], "model");
        if !model.is_empty() && model != "<synthetic>" {
            self.model = on_model("", model);
        }
        self.replay.row(row, false);
        self.tell(cx);
    }

    fn end(&mut self, cx: &mut Cx) {
        self.replay.over();
        self.tell(cx);
    }

    fn model(&self) -> String {
        self.model.clone()
    }

    fn save(&self) -> serde_json::Result<Value> {
        serde_json::to_value(self)
    }
}

use crate::{list, nonempty, string};
use bc_engine::Cx;
use bc_proto::Answer;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// A request that waits for the person's answer.
#[derive(Serialize, Deserialize)]
pub(crate) struct Permission {
    id: Value,
    /// The kind and the id of each.
    options: Vec<(String, Value)>,
    /// The call that it is about.
    pub call: String,
}

impl Permission {
    /// None when it leaves no choice.
    pub fn read(id: &Value, params: &Value) -> Option<Self> {
        let options: Vec<_> = list(&params["options"])
            .iter()
            .filter(|option| nonempty(&option["optionId"]).is_some())
            .map(|option| (string(option, "kind").into(), option["optionId"].clone()))
            .collect();
        (!options.is_empty()).then(|| Self {
            id: id.clone(),
            options,
            call: string(&params["toolCall"], "toolCallId").into(),
        })
    }

    /// Without an answer the turn was stopped.
    pub fn answer(self, answer: Option<Answer>, cx: &mut Cx) {
        let kinds = match answer {
            Some(Answer::Allow) => ["allow_once", "allow_always"],
            Some(_) => ["reject_once", "reject_always"],
            None => ["", ""],
        };
        let option = kinds
            .iter()
            .find_map(|kind| self.options.iter().find(|(k, _)| k == kind));
        let outcome = match option {
            Some((_, id)) => json!({"outcome":"selected","optionId":id}),
            None => json!({"outcome":"cancelled"}),
        };
        cx.lines
            .push(json!({"jsonrpc":"2.0","id":self.id,"result":{"outcome":outcome}}).to_string());
    }
}

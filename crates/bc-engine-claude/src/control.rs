use crate::{list, nonempty, questions, string, tools};
use bc_engine::{
    Command, Cx, Event,
    rows::{Paths, file_label, pretty},
};
use bc_proto::{Answer, Ask, Model, RequestId, ToolKind};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const DEFAULT: &str = "default";

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Control {
    next: u64,
    pending: HashSet<RequestId>,
    asks: HashMap<String, Open>,
    pub external_login: bool,
    /// What the account sets for single models, by the full name of each.
    #[serde(default)]
    efforts: HashMap<String, String>,
    /// Configured models for a custom endpoint (`ANTHROPIC_BASE_URL`), default first.
    #[serde(default)]
    custom_models: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct Open {
    questions: bool,
    input: Value,
}

impl Control {
    pub fn new(efforts: HashMap<String, String>, custom_models: Vec<String>) -> Self {
        Self {
            efforts,
            custom_models,
            ..Self::default()
        }
    }

    pub fn open(&mut self, cx: &mut Cx) {
        self.send(json!({"subtype":"initialize"}), cx);
    }

    fn send(&mut self, request: Value, cx: &mut Cx) {
        self.next += 1;
        let id = self.next.to_string();
        cx.lines
            .push(json!({"type":"control_request","request_id":id,"request":request}).to_string());
    }

    pub fn command(&mut self, command: Command, cx: &mut Cx) {
        match command {
            Command::Message {
                request,
                history,
                text,
                pictures,
            } => {
                self.pending.insert(request);
                let content = bc_engine::prompt_blocks(history, text, pictures, |picture| {
                    let mut block = json!({"type":"image","source":{
                        "type":"base64","media_type":picture.media_type
                    }});
                    block["source"]["data"] = Value::String(picture.base64);
                    block
                });
                // Passing content through json! would copy every picture again.
                let mut line = json!({
                    "type":"user", "uuid":request, "parent_tool_use_id":null,
                    "message":{"role":"user"}
                });
                line["message"]["content"] = content;
                cx.lines.push(line.to_string());
            }
            Command::TakeBack(id) => self.send(
                json!({"subtype":"cancel_async_message","message_uuid":id}),
                cx,
            ),
            Command::Interrupt => {
                self.send(json!({"subtype":"interrupt","cancel_queued":true}), cx)
            }
            Command::Answer { ask, answer } => {
                if let Some(open) = self.asks.remove(&ask) {
                    let body = open.answer(answer);
                    cx.lines.push(
                        json!({"type":"control_response","response":{
                            "subtype":"success","request_id":ask,"response":body
                        }})
                        .to_string(),
                    );
                }
            }
        }
    }

    pub fn started(&mut self, id: RequestId) -> bool {
        self.pending.remove(&id)
    }

    pub fn unread(&mut self, id: RequestId, cx: &mut Cx) {
        if self.pending.remove(&id) {
            cx.events.push(Event::Unread(id));
        }
    }

    /// The answer to each kind of request has a shape of its own.
    pub fn response(&mut self, body: &Value, cx: &mut Cx) {
        if body["account"].is_object() {
            self.external_login = ["tokenSource", "apiKeySource"].iter().any(|key| {
                let source = string(&body["account"], key);
                source.starts_with("CLAUDE_")
                    || source.starts_with("ANTHROPIC_")
                    || source.to_ascii_lowercase().contains("helper")
                    || matches!(source, "env" | "environment")
            });
        }
        if let Some(models) = body["models"].as_array() {
            let shown = if !self.custom_models.is_empty() {
                let fallback = models
                    .iter()
                    .find(|model| model["value"] == DEFAULT)
                    .or_else(|| models.first());
                self.custom_models
                    .iter()
                    .map(|id| {
                        let entry = models
                            .iter()
                            .find(|value| {
                                nonempty(&value["resolvedModel"])
                                    .is_some_and(|r| strip_context(r) == id)
                            })
                            .or(fallback);
                        let efforts = entry
                            .into_iter()
                            .flat_map(|v| list(&v["supportedEffortLevels"]).iter())
                            .filter_map(nonempty);
                        let mut model = with_efforts(id, id, efforts);
                        model.effort = self.efforts.get(id).cloned();
                        model
                    })
                    .collect()
            } else {
                let resolved = |model: &Value| nonempty(&model["resolvedModel"]).map(str::to_owned);
                let default = models.iter().find(|model| model["value"] == DEFAULT);
                let default = default.and_then(resolved);
                let mut shown: Vec<_> = models
                    .iter()
                    .filter_map(|value| {
                        let (resolved, mut model) = (resolved(value), model(value)?);
                        model.effort = resolved.as_ref().and_then(|r| self.efforts.get(r)).cloned();
                        Some((default.is_none() || resolved != default, model))
                    })
                    .collect();
                // The default comes first.
                shown.sort_by_key(|(other, _)| *other);
                shown.into_iter().map(|(_, model)| model).collect()
            };
            cx.events.push(Event::Models(shown));
        }
        for id in list(&body["cancelled"]).iter().filter_map(uuid) {
            self.unread(id, cx);
        }
        if body["cancelled"] == true
            && let Some(id) = uuid(&body["message_uuid"])
        {
            self.unread(id, cx);
        }
    }

    pub fn request(&mut self, frame: &Value, paths: &Paths, cx: &mut Cx) {
        let Some(ask) = nonempty(&frame["request_id"]) else {
            return;
        };
        let request = &frame["request"];
        if !request.is_object() {
            return;
        }
        let input = &request["input"];
        let name = string(request, "tool_name");
        if request["subtype"] != "can_use_tool" || name.is_empty() || !input.is_object() {
            cx.lines.push(
                json!({"type":"control_response","response":{
                    "subtype":"error","request_id":ask,"error":"Unsupported control request."
                }})
                .to_string(),
            );
            return;
        }
        if self.asks.contains_key(ask) {
            return;
        }
        let questions = name == "AskUserQuestion";
        let what = if questions {
            Ask::Questions(questions::parse(input))
        } else {
            let tool = tools::row(name, input, paths);
            let (title, subject) = match tool.kind {
                ToolKind::Command => ("Run a command".into(), string(input, "command").into()),
                ToolKind::Edit => {
                    let path = tools::file_path(input);
                    (file_label("Edit", path), path.into())
                }
                _ => (format!("Use {}", tool.label), pretty(input)),
            };
            let reason =
                nonempty(&request["decision_reason"]).unwrap_or(string(request, "description"));
            Ask::Approval {
                title,
                subject,
                reason: reason.into(),
            }
        };
        self.asks.insert(
            ask.into(),
            Open {
                questions,
                input: input.clone(),
            },
        );
        cx.events.push(Event::Asked {
            ask: ask.into(),
            what,
        });
    }

    pub fn withdraw(&mut self, frame: &Value, cx: &mut Cx) {
        if let Some(id) = nonempty(&frame["request_id"])
            && self.asks.remove(id).is_some()
        {
            cx.events.push(Event::AskWithdrawn(id.into()));
        }
    }
}

impl Open {
    fn answer(mut self, answer: Answer) -> Value {
        match (self.questions, answer) {
            (false, Answer::Allow) => {}
            (true, Answer::Choices(choices)) => {
                let answers = list(&self.input["questions"])
                    .iter()
                    .zip(choices)
                    .map(|(q, labels)| {
                        (
                            string(q, "question").to_owned(),
                            Value::String(labels.join(", ")),
                        )
                    })
                    .collect();
                if let Some(object) = self.input.as_object_mut() {
                    object.insert("answers".into(), Value::Object(answers));
                }
            }
            (questions, _) => {
                let message = if questions {
                    "The user chose not to answer."
                } else {
                    "The user denied this."
                };
                return json!({"behavior":"deny","message":message});
            }
        }
        json!({"behavior":"allow","updatedInput":self.input})
    }
}

pub(crate) fn uuid(value: &Value) -> Option<RequestId> {
    value.as_str()?.parse().ok()
}

fn strip_context(model: &str) -> &str {
    model.split('[').next().unwrap_or(model)
}

fn model(value: &Value) -> Option<Model> {
    let id = nonempty(&value["value"])?;
    if id == DEFAULT {
        return None;
    }
    let display = nonempty(&value["displayName"])?;
    let description = string(value, "description");
    let name = description
        .split(" · ")
        .next()
        .filter(|s| s.starts_with(display))
        .unwrap_or(display);
    let efforts = list(&value["supportedEffortLevels"])
        .iter()
        .filter_map(nonempty);
    Some(with_efforts(id, name, efforts))
}

pub(crate) fn with_efforts<'a>(
    id: &str,
    name: &str,
    efforts: impl Iterator<Item = &'a str>,
) -> Model {
    let efforts: Vec<_> = efforts.map(str::to_owned).collect();
    Model {
        id: id.into(),
        name: name.into(),
        // Claude says it only about the model of a session. It is so for those that have this effort.
        ultracode: efforts.iter().any(|effort| effort == "xhigh"),
        efforts,
        efforts_later: false,
        effort: None,
    }
}

use crate::{list, nonempty};
use bc_proto::Model;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// What some call the effort that nobody chose.
const DEFAULT: &str = "default";

/// What a session can be set to.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) enum Setting {
    Mode(String),
    Model(String),
    Effort(String),
    /// Back to it. An agent can go on with what an old conversation was set to.
    DefaultModel(String),
    DefaultEffort,
    /// The same with an agent that has no word for it, only this effort.
    OwnEffort(String),
}

/// What it offers. The efforts are those of the model that it runs on now.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Offer {
    models: Choice,
    efforts: Choice,
    /// The effort that the model has by itself. An old conversation does not say it.
    #[serde(default)]
    own: Option<String>,
    /// Per-model efforts advertised in `models.availableModels[*]._meta`, when the agent sends them.
    #[serde(default)]
    model_efforts: BTreeMap<String, KnownEfforts>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct KnownEfforts {
    pub efforts: Vec<String>,
    #[serde(default)]
    pub own: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct Choice {
    /// The option that sets it. Models without one have a method of their own.
    option: Option<String>,
    current: String,
    /// Ids and names.
    values: Vec<(String, String)>,
}

impl Choice {
    fn new(option: Option<&Value>, current: &Value, values: &Value, id: &str) -> Self {
        Self {
            option: option.and_then(nonempty).map(str::to_owned),
            current: nonempty(current).unwrap_or_default().into(),
            values: list(values)
                .iter()
                // They can come in groups.
                .flat_map(|value| match list(&value["options"]) {
                    [] => std::slice::from_ref(value),
                    group => group,
                })
                .filter_map(|value| {
                    let id = nonempty(&value[id])?;
                    let name = nonempty(&value["name"]).unwrap_or(id);
                    Some((id.into(), name.into()))
                })
                .collect(),
        }
    }

    fn set(&self, value: &str) -> Option<Option<(&'static str, Value)>> {
        if self.current == value {
            return Some(None);
        }
        if self.values.iter().all(|(id, _)| id != value) {
            return None;
        }
        Some(Some(match &self.option {
            Some(option) => (
                "session/set_config_option",
                json!({"configId":option,"value":value}),
            ),
            None => ("session/set_model", json!({"modelId":value})),
        }))
    }
}

impl Offer {
    pub fn read(session: &Value) -> Self {
        let option = |category: &str| {
            list(&session["configOptions"])
                .iter()
                .find(|option| option["category"] == category)
                .map(|o| Choice::new(Some(&o["id"]), &o["currentValue"], &o["options"], "value"))
        };
        let mut model_efforts = BTreeMap::new();
        for item in list(&session["models"]["availableModels"]) {
            let Some(id) = nonempty(&item["modelId"]) else {
                continue;
            };
            let meta = &item["_meta"];
            if meta["supportsReasoningEffort"] == false {
                model_efforts.insert(id.to_owned(), KnownEfforts::default());
                continue;
            }
            let advertised = list(&meta["reasoningEfforts"]);
            if advertised.is_empty() {
                continue;
            }
            let mut efforts = Vec::new();
            let mut default_own = None;
            for entry in advertised {
                let Some(value) = nonempty(&entry["value"]).or_else(|| nonempty(&entry["id"]))
                else {
                    continue;
                };
                if value == DEFAULT {
                    continue;
                }
                if entry["default"] == true && default_own.is_none() {
                    default_own = Some(value.to_owned());
                }
                if !efforts.iter().any(|e| e == value) {
                    efforts.push(value.to_owned());
                }
            }
            let own = default_own
                .or_else(|| {
                    nonempty(&meta["reasoningEffort"])
                        .filter(|e| *e != DEFAULT)
                        .map(str::to_owned)
                })
                .filter(|e| efforts.iter().any(|item| item == e));
            model_efforts.insert(id.to_owned(), KnownEfforts { efforts, own });
        }
        Self {
            models: option("model").unwrap_or_else(|| {
                let models = &session["models"];
                let current = &models["currentModelId"];
                Choice::new(None, current, &models["availableModels"], "modelId")
            }),
            efforts: option("thought_level").unwrap_or_default(),
            own: None,
            model_efforts,
        }
    }

    /// In a new conversation nobody has set anything yet.
    pub fn is_new(&mut self) {
        let now = Some(&self.efforts.current);
        self.own = now.filter(|id| !id.is_empty() && *id != DEFAULT).cloned();
    }

    /// Fills per-model efforts from a local catalog where ACP itself omits `thought_level`.
    pub fn with_known_efforts(&mut self, known: &BTreeMap<String, KnownEfforts>) {
        for (id, entry) in known {
            self.model_efforts
                .entry(id.clone())
                .or_insert_with(|| entry.clone());
        }
    }

    /// The one it runs on.
    pub fn model(&self) -> Option<Model> {
        let mut models = self.models.values.iter();
        let (id, name) = models.find(|(id, _)| *id == self.models.current)?;
        let mut efforts: Vec<_> = self
            .efforts
            .values
            .iter()
            .map(|(id, _)| id.clone())
            // No choice says the same.
            .filter(|id| id != DEFAULT)
            .collect();
        let mut effort = self.own.clone();
        if efforts.is_empty()
            && let Some(known) = self.model_efforts.get(id)
        {
            efforts.clone_from(&known.efforts);
            if effort.is_none() {
                effort.clone_from(&known.own);
            }
        }
        Some(Model {
            id: id.clone(),
            name: name.clone(),
            efforts,
            efforts_later: false,
            effort,
            ultracode: false,
        })
    }

    /// The one it runs on comes first. The agent can have `efforts` for the others.
    pub fn models(&self, efforts: bool, effort_config: bool) -> Vec<Model> {
        let global_override = self.own.as_deref().is_some_and(|own| {
            self.model_efforts
                .get(&self.models.current)
                .and_then(|current| current.own.as_deref())
                .is_none_or(|default| default != own)
        });
        let others = self.models.values.iter();
        let others = others.filter(|(id, _)| *id != self.models.current);
        let others = others.map(|(id, name)| {
            if (efforts || effort_config)
                && let Some(known) = self.model_efforts.get(id)
            {
                let effort = if global_override
                    && self
                        .own
                        .as_deref()
                        .is_some_and(|own| known.efforts.iter().any(|e| e == own))
                {
                    None
                } else {
                    known.own.clone()
                };
                return Model {
                    id: id.clone(),
                    name: name.clone(),
                    efforts: known.efforts.clone(),
                    efforts_later: false,
                    effort,
                    ultracode: false,
                };
            }
            Model {
                id: id.clone(),
                name: name.clone(),
                efforts: Vec::new(),
                efforts_later: efforts,
                effort: None,
                ultracode: false,
            }
        });
        self.model().into_iter().chain(others).collect()
    }

    /// The request for it, or none when it is so already. An error says what is not offered.
    pub fn request(&self, setting: &Setting) -> Result<Option<(&'static str, Value)>, String> {
        match setting {
            Setting::Mode(id) => Ok(Some(("session/set_mode", json!({"modeId":id})))),
            Setting::Model(id) => (self.models.set(id)).ok_or(format!("no model \"{id}\" here")),
            Setting::Effort(id) => {
                (self.efforts.set(id)).ok_or(format!("no effort \"{id}\" for this model"))
            }
            Setting::DefaultModel(id) => Ok(self.models.set(id).flatten()),
            Setting::DefaultEffort => Ok(self.efforts.set(DEFAULT).flatten()),
            Setting::OwnEffort(id) => Ok(self.efforts.set(id).flatten()),
        }
    }

    /// The agent answered a request. What it offers can depend on the model, and is said anew then.
    pub fn answered(
        &mut self,
        answer: &Value,
        setting: &Setting,
        catalog_efforts: &BTreeMap<String, KnownEfforts>,
    ) -> Option<Model> {
        if !answer["configOptions"].is_array() {
            return None;
        }
        let own = self.own.take();
        *self = Self::read(answer);
        self.with_known_efforts(catalog_efforts);
        match setting {
            // The efforts are set after the model, so this is still its own.
            Setting::Model(_) if own.is_some() => self.is_new(),
            _ => self.own = own,
        }
        self.model()
    }
}

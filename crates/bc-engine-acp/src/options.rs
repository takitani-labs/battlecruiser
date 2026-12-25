use crate::{list, nonempty};
use bc_proto::Model;
use serde_json::{Value, json};

/// What some call the effort that nobody chose.
const DEFAULT: &str = "default";

/// What a session can be set to.
#[derive(Clone)]
pub(crate) enum Setting {
    Mode(&'static str),
    Model(String),
    Effort(String),
    /// Back to it. An agent can go on with what an old conversation was set to.
    DefaultModel(String),
    DefaultEffort,
}

/// What it offers. The efforts are those of the model that it runs on now.
#[derive(Default)]
pub(crate) struct Offer {
    models: Choice,
    efforts: Choice,
}

#[derive(Default)]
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
        Self {
            models: option("model").unwrap_or_else(|| {
                let models = &session["models"];
                let current = &models["currentModelId"];
                Choice::new(None, current, &models["availableModels"], "modelId")
            }),
            efforts: option("thought_level").unwrap_or_default(),
        }
    }

    /// The one it runs on comes first.
    pub fn models(&self) -> Vec<Model> {
        let model = |(id, name): &(String, String)| Model {
            id: id.clone(),
            name: name.clone(),
            efforts: Vec::new(),
        };
        let (mut models, others): (Vec<_>, Vec<_>) = (self.models.values.iter().map(model))
            .partition(|model| model.id == self.models.current);
        // Those of the others are not known here.
        for model in &mut models {
            let efforts = self.efforts.values.iter().map(|(id, _)| id.clone());
            // No choice says the same.
            model.efforts = efforts.filter(|id| id != DEFAULT).collect();
        }
        models.extend(others);
        models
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
        }
    }

    /// The agent answered a request. What it offers can depend on the model.
    pub fn answered(&mut self, answer: &Value) {
        if answer["configOptions"].is_array() {
            *self = Self::read(answer);
        }
    }
}

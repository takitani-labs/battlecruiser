//! Vendor settings and cached model lists on disk. Only safe fields are read; tokens and keys are ignored.

use crate::{launch::words, list, nonempty};
use bc_proto::Model;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::SystemTime;

const DEFAULT: &str = "default";

pub(crate) fn settings(agent: &str, home: &Path) -> (Option<String>, Option<String>) {
    match agent {
        "kimi" => kimi_settings(&kimi_config(home)),
        "grok" => grok_settings(&grok_config(home)),
        "muse" => {
            let settings = muse_settings(home);
            (settings.model, settings.effort)
        }
        "gemini" => (gemini_model(home), None),
        "opencode" => opencode_settings(home),
        _ => (None, None),
    }
}

pub(crate) fn models(agent: &str, home: &Path) -> Vec<Model> {
    match agent {
        "kimi" => kimi_models(home),
        "grok" => grok_models(home),
        "muse" => muse_models(home),
        _ => vec![],
    }
}

fn trim_nonempty(text: &str) -> Option<String> {
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn toml_text(value: Option<&toml::Value>) -> Option<String> {
    trim_nonempty(value?.as_str()?)
}

fn toml_bool(value: Option<&toml::Value>) -> Option<bool> {
    value?.as_bool()
}

fn toml_strings(value: Option<&toml::Value>) -> Vec<String> {
    let Some(items) = value.and_then(toml::Value::as_array) else {
        return vec![];
    };
    let mut out = Vec::new();
    for item in items {
        let Some(text) = item.as_str().and_then(trim_nonempty) else {
            continue;
        };
        if !out.contains(&text) {
            out.push(text);
        }
    }
    out
}

fn put_first(models: &mut [Model], first: Option<&str>) {
    let Some(first) = first else {
        return;
    };
    models.sort_by_key(|m| m.id != first);
}

fn effective_own(
    efforts: &[String],
    own: Option<String>,
    account_effort: Option<&str>,
) -> Option<String> {
    if account_effort.is_some_and(|e| efforts.iter().any(|item| item == e)) {
        return None;
    }
    own.filter(|e| efforts.iter().any(|item| item == e))
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct KimiConfig {
    default_model: Option<toml::Value>,
    default_thinking: Option<toml::Value>,
    thinking: Option<KimiThinking>,
    models: BTreeMap<String, KimiModel>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct KimiThinking {
    enabled: Option<toml::Value>,
    effort: Option<toml::Value>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct KimiModel {
    model: Option<toml::Value>,
    display_name: Option<toml::Value>,
    support_efforts: Option<toml::Value>,
    default_effort: Option<toml::Value>,
    capabilities: Option<toml::Value>,
}

fn kimi_config(home: &Path) -> KimiConfig {
    let Some(text) = words(&home.join("config.toml")) else {
        return KimiConfig::default();
    };
    toml::from_str(&text).unwrap_or_default()
}

fn kimi_settings(config: &KimiConfig) -> (Option<String>, Option<String>) {
    let model = toml_text(config.default_model.as_ref());
    let effort = match config.thinking.as_ref() {
        Some(thinking) if toml_bool(thinking.enabled.as_ref()) == Some(false) => Some("off".into()),
        Some(thinking) => toml_text(thinking.effort.as_ref()),
        None if toml_bool(config.default_thinking.as_ref()) == Some(false) => Some("off".into()),
        None => None,
    };
    (model, effort)
}

fn kimi_models(home: &Path) -> Vec<Model> {
    let config = kimi_config(home);
    let (default_model, account_effort) = kimi_settings(&config);
    let mut models = Vec::new();
    for (id, entry) in &config.models {
        let Some(id) = trim_nonempty(id) else {
            continue;
        };
        let name = toml_text(entry.display_name.as_ref())
            .or_else(|| toml_text(entry.model.as_ref()))
            .unwrap_or_else(|| id.clone());
        let efforts: Vec<_> = toml_strings(entry.support_efforts.as_ref())
            .into_iter()
            .filter(|e| e != DEFAULT)
            .collect();
        let capabilities = toml_strings(entry.capabilities.as_ref());
        let thinks = capabilities
            .iter()
            .any(|cap| cap == "thinking" || cap == "always_thinking");
        let efforts_later = efforts.is_empty() && thinks;
        let own = toml_text(entry.default_effort.as_ref()).filter(|e| e != DEFAULT);
        let effort = effective_own(&efforts, own, account_effort.as_deref());
        models.push(Model {
            id,
            name,
            efforts,
            efforts_later,
            effort,
            ultracode: false,
        });
    }
    put_first(&mut models, default_model.as_deref());
    models
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct GrokConfig {
    models: Option<GrokModelsConfig>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct GrokModelsConfig {
    default: Option<toml::Value>,
    default_reasoning_effort: Option<toml::Value>,
}

fn grok_config(home: &Path) -> GrokConfig {
    let Some(text) = words(&home.join("config.toml")) else {
        return GrokConfig::default();
    };
    toml::from_str(&text).unwrap_or_default()
}

fn grok_settings(config: &GrokConfig) -> (Option<String>, Option<String>) {
    let Some(models) = config.models.as_ref() else {
        return (None, None);
    };
    (
        toml_text(models.default.as_ref()),
        toml_text(models.default_reasoning_effort.as_ref()),
    )
}

fn grok_models(home: &Path) -> Vec<Model> {
    let Some(text) = words(&home.join("models_cache.json")) else {
        return vec![];
    };
    let Ok(cache) = serde_json::from_str::<Value>(&text) else {
        return vec![];
    };
    let Some(entries) = cache["models"].as_object() else {
        return vec![];
    };
    let (default_model, account_effort) = grok_settings(&grok_config(home));
    let mut models = Vec::new();
    for (key, entry) in entries {
        let info = &entry["info"];
        if !info.is_object() || info["hidden"] == true || info["supported_in_api"] == false {
            continue;
        }
        let Some(id) = nonempty(&info["id"])
            .map(str::to_owned)
            .or_else(|| trim_nonempty(key))
        else {
            continue;
        };
        if models.iter().any(|m: &Model| m.id == id) {
            continue;
        }
        let name = nonempty(&info["name"])
            .map(str::to_owned)
            .unwrap_or_else(|| id.clone());
        let (efforts, own) = if info["supports_reasoning_effort"] == false {
            (vec![], None)
        } else {
            let mut efforts = Vec::new();
            let mut default_own = None;
            for item in list(&info["reasoning_efforts"]) {
                let Some(value) = nonempty(&item["value"]).or_else(|| nonempty(&item["id"])) else {
                    continue;
                };
                if value == DEFAULT {
                    continue;
                }
                if item["default"] == true && default_own.is_none() {
                    default_own = Some(value.to_owned());
                }
                if !efforts.iter().any(|e| e == value) {
                    efforts.push(value.to_owned());
                }
            }
            let own = default_own.or_else(|| {
                nonempty(&info["reasoning_effort"])
                    .filter(|e| *e != DEFAULT)
                    .map(str::to_owned)
            });
            (efforts, own)
        };
        let effort = effective_own(&efforts, own, account_effort.as_deref());
        models.push(Model {
            id,
            name,
            efforts,
            efforts_later: false,
            effort,
            ultracode: false,
        });
    }
    put_first(&mut models, default_model.as_deref());
    models
}

#[derive(Default)]
struct MuseSettings {
    model: Option<String>,
    provider: Option<String>,
    effort: Option<String>,
    model_efforts: BTreeMap<String, String>,
}

fn muse_settings(home: &Path) -> MuseSettings {
    let Some(text) = words(&home.join("settings.json")) else {
        return MuseSettings::default();
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return MuseSettings::default();
    };
    let model_efforts = value["model_reasoning_efforts"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(model, effort)| {
            let model = trim_nonempty(model)?;
            let effort = nonempty(effort).filter(|e| *e != DEFAULT)?;
            Some((model, effort.to_owned()))
        })
        .collect();
    MuseSettings {
        model: nonempty(&value["model"]).map(str::to_owned),
        provider: nonempty(&value["provider"]).map(str::to_owned),
        effort: nonempty(&value["reasoning_effort"])
            .filter(|e| *e != DEFAULT)
            .map(str::to_owned),
        model_efforts,
    }
}

fn muse_models(home: &Path) -> Vec<Model> {
    let settings = muse_settings(home);
    let catalog_dir = home.join("../../.local/share/muse/model-catalog");
    let Ok(entries) = fs::read_dir(&catalog_dir) else {
        return vec![];
    };
    let mut best: Option<((bool, SystemTime, String), Value)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let Some(text) = words(&path) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        if !value["rows"].is_array() {
            continue;
        }
        let matches = settings
            .provider
            .as_deref()
            .is_some_and(|provider| nonempty(&value["provider_id"]) == Some(provider));
        let mtime = path
            .metadata()
            .and_then(|meta| meta.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let name = entry.file_name().to_string_lossy().into_owned();
        let rank = (matches, mtime, name);
        if best.as_ref().is_none_or(|(prev, _)| rank > *prev) {
            best = Some((rank, value));
        }
    }
    let Some((_, catalog)) = best else {
        return vec![];
    };
    let mut rows = Vec::new();
    let mut current = None;
    let mut default = None;
    for row in list(&catalog["rows"]) {
        if row["visibility"] != "visible" {
            continue;
        }
        let Some(id) = nonempty(&row["model_id"]).map(str::to_owned) else {
            continue;
        };
        if rows.iter().any(|(_, m): &(i64, Model)| m.id == id) {
            continue;
        }
        let name = nonempty(&row["display_label"])
            .map(str::to_owned)
            .unwrap_or_else(|| id.clone());
        let order = row["display_order"].as_i64().unwrap_or(i64::MAX);
        if row["is_current"] == true && current.is_none() {
            current = Some(id.clone());
        }
        if row["is_default"] == true && default.is_none() {
            default = Some(id.clone());
        }
        let mut efforts = Vec::new();
        for variant in list(&row["reasoning_effort_variants"]) {
            let Some(tier) = nonempty(&variant["tier"]).filter(|e| *e != DEFAULT) else {
                continue;
            };
            if !efforts.iter().any(|e| e == tier) {
                efforts.push(tier.to_owned());
            }
        }
        let effort = settings
            .model_efforts
            .get(&id)
            .filter(|e| efforts.iter().any(|item| item == *e))
            .filter(|e| settings.effort.as_deref() != Some(e.as_str()))
            .cloned();
        rows.push((
            order,
            Model {
                id,
                name,
                efforts,
                efforts_later: false,
                effort,
                ultracode: false,
            },
        ));
    }
    rows.sort_by_key(|(order, _)| *order);
    let mut models: Vec<_> = rows.into_iter().map(|(_, m)| m).collect();
    let first = settings
        .model
        .as_deref()
        .filter(|id| models.iter().any(|m| m.id == *id))
        .or(current.as_deref())
        .or(default.as_deref());
    put_first(&mut models, first);
    models
}

fn gemini_model(home: &Path) -> Option<String> {
    let text = words(&home.join("settings.json"))?;
    let value: Value = serde_json::from_str(&text).ok()?;
    nonempty(&value["model"]["name"])
        .or_else(|| nonempty(&value["model"]))
        .map(str::to_owned)
}

fn opencode_settings(home: &Path) -> (Option<String>, Option<String>) {
    let folder = home.join("../../../.config/opencode");
    let (mut model, mut effort) = (None, None);
    // OpenCode lets opencode.jsonc override opencode.json.
    for file in ["opencode.jsonc", "opencode.json"] {
        let Some(text) = words(&folder.join(file)) else {
            continue;
        };
        let clean = strip_jsonc(&text);
        let Ok(value) = serde_json::from_str::<Value>(&clean) else {
            continue;
        };
        if model.is_none() {
            model = nonempty(&value["agent"]["build"]["model"])
                .or_else(|| nonempty(&value["model"]))
                .map(str::to_owned);
        }
        if effort.is_none() {
            effort = nonempty(&value["agent"]["build"]["variant"])
                .or_else(|| nonempty(&value["variant"]))
                .filter(|v| *v != DEFAULT)
                .map(str::to_owned);
        }
        if model.is_some() && effort.is_some() {
            break;
        }
    }
    (model, effort)
}

/// Removes `//` and `/* */` comments and trailing commas outside string literals.
fn strip_jsonc(input: &str) -> String {
    let mut no_comments = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    let mut in_string = false;
    let mut escaped = false;
    while let Some(c) = chars.next() {
        if in_string {
            no_comments.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        if c == '"' {
            in_string = true;
            no_comments.push(c);
        } else if c == '/' && chars.peek() == Some(&'/') {
            chars.next();
            for ch in chars.by_ref() {
                if ch == '\n' {
                    no_comments.push('\n');
                    break;
                }
            }
        } else if c == '/' && chars.peek() == Some(&'*') {
            chars.next();
            let mut prev = '\0';
            for ch in chars.by_ref() {
                if prev == '*' && ch == '/' {
                    break;
                }
                prev = ch;
            }
        } else {
            no_comments.push(c);
        }
    }

    let mut out = String::with_capacity(no_comments.len());
    let mut chars = no_comments.chars().peekable();
    let mut in_string = false;
    let mut escaped = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        if c == '"' {
            in_string = true;
            out.push(c);
        } else if c == ',' {
            let mut look = chars.clone();
            let trailing = loop {
                match look.next() {
                    Some(ch) if ch.is_whitespace() => continue,
                    Some('}' | ']') => break true,
                    _ => break false,
                }
            };
            if !trailing {
                out.push(c);
            }
        } else {
            out.push(c);
        }
    }
    out
}

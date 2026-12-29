//! What a message can begin with after a `/`, in the order of Claude's own menu.

use crate::{list, nonempty, string};
use bc_engine::Lookup;
use bc_proto::{Millis, SlashCommand};
use serde::Deserialize;
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const DAY: f64 = 24. * 60. * 60. * 1000.;

/// The rest of the file can hold tokens.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Used {
    skill_usage: Value,
}

/// How often and when the person last used each. Claude writes it down.
pub(crate) fn used(home: &Path, person: Option<&Path>) -> Used {
    let folder = person.filter(|p| home == p.join(".claude")).unwrap_or(home);
    fs::read(folder.join(".claude.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub(crate) fn now() -> Millis {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |d| d.as_millis() as Millis)
}

impl Used {
    /// A use counts half after a week, and never less than a tenth.
    fn score(&self, name: &str, now: Millis) -> f64 {
        let used = &self.skill_usage[name];
        let count = used["usageCount"].as_f64().unwrap_or_default();
        let last = used["lastUsedAt"].as_f64().unwrap_or_default();
        let days = (now as f64 - last).max(0.) / DAY;
        count * 0.5_f64.powf(days / 7.).max(0.1)
    }
}

/// Those never used keep Claude's order.
pub(crate) fn read(line: &[u8], used: &Used, now: Millis) -> Lookup {
    let Ok(line) = serde_json::from_slice::<Value>(line) else {
        return Lookup::Ignore;
    };
    if line["type"] != "control_response" {
        return Lookup::Ignore;
    }
    let Some(commands) = line["response"]["response"]["commands"].as_array() else {
        return Lookup::Failed;
    };
    let commands = commands.iter();
    let mut commands: Vec<_> = commands
        .filter_map(|value| {
            let name = nonempty(&value["name"]).filter(|name| !name.starts_with("__"))?;
            let description =
                nonempty(&value["menuDescription"]).unwrap_or(string(value, "description"));
            let command = SlashCommand {
                name: format!("/{name}"),
                description: description.split_whitespace().collect::<Vec<_>>().join(" "),
                aliases: list(&value["aliases"])
                    .iter()
                    .filter_map(|alias| Some(nonempty(alias)?.to_owned()))
                    .collect(),
            };
            Some((used.score(name, now), command))
        })
        .collect();
    commands.sort_by(|(a, _), (b, _)| b.total_cmp(a));
    Lookup::Ready(commands.into_iter().map(|(_, command)| command).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_was_used_often_and_lately_comes_first() {
        let now = 100 * DAY as Millis;
        let day = |n: i64| now - n * DAY as Millis;
        let used: Used = serde_json::from_value(json!({
            "oauthAccount": {"token": "secret"},
            "skillUsage": {
                "old": {"usageCount": 20, "lastUsedAt": day(90)},
                "lately": {"usageCount": 5, "lastUsedAt": day(1)},
                "week": {"usageCount": 6, "lastUsedAt": day(7)},
                "broken": "?"
            }
        }))
        .unwrap();
        let command = |name: &str| json!({"name": name, "description": "Says\n  what."});
        let mut commands: Vec<_> = ["zero", "week", "broken", "old", "__own", "lately"]
            .map(command)
            .into();
        commands[0]["aliases"] = json!(["none"]);
        commands[0]["menuDescription"] = json!("Short.");
        let line = json!({"type": "control_response", "response": {
            "subtype": "success", "response": {"commands": commands}
        }});
        let read = |line: Value| read(line.to_string().as_bytes(), &used, now);
        let Lookup::Ready(found) = read(line) else {
            panic!()
        };
        let names: Vec<_> = found.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["/lately", "/week", "/old", "/zero", "/broken"]);
        assert_eq!(found[0].description, "Says what.");
        assert_eq!(found[3].description, "Short.");
        assert_eq!(found[3].aliases, ["none"]);
        assert_eq!(read(json!({"type": "system"})), Lookup::Ignore);
        let refused = json!({"type": "control_response", "response": {"subtype": "error"}});
        assert_eq!(read(refused), Lookup::Failed);
    }

    #[test]
    fn the_default_account_has_its_file_beside_its_folder() {
        let person = tempfile::tempdir().unwrap();
        let write = |folder: &str, count: i64| {
            let folder = person.path().join(folder);
            fs::create_dir_all(&folder).unwrap();
            let text = json!({"skillUsage": {"a": {"usageCount": count, "lastUsedAt": 0}}});
            fs::write(folder.join(".claude.json"), text.to_string()).unwrap();
        };
        write("", 1);
        write(".claude", 2);
        write("work", 3);
        let count = |home: &str| used(&person.path().join(home), Some(person.path())).score("a", 0);
        assert_eq!(
            (count(".claude"), count("work"), count("none")),
            (1., 3., 0.)
        );
    }
}

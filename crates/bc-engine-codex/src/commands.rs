//! Listing skills asks app-server for metadata. It opens no thread.
use crate::{list, nonempty, protocol::hello};
use bc_engine::{Launch, Lookup, Question, string};
use bc_proto::SlashCommand;
use serde_json::{Value, json};
use std::collections::HashSet;

pub(super) fn question(launch: Launch) -> Question {
    let ask = json!({"id":1,"method":"initialize","params":hello()}).to_string();
    let params = of(&launch.cwd.to_string_lossy());
    let list = json!({"id":2,"method":"skills/list","params":params}).to_string();
    let mut list = Some(list);
    Question {
        launch,
        ask,
        answer: Box::new(move |line| {
            let Ok(frame) = serde_json::from_slice::<Value>(line) else {
                return Lookup::Ignore;
            };
            match frame["id"].as_u64() {
                Some(1) if list.is_some() && frame["result"].is_object() => {
                    let mut lines = vec![json!({"method":"initialized"}).to_string()];
                    lines.extend(list.take());
                    Lookup::Send(lines)
                }
                Some(1) if list.is_some() => Lookup::Failed,
                Some(2) if list.is_none() => skills(&frame["result"]),
                _ => Lookup::Ignore,
            }
        }),
    }
}

/// The parameters of "skills/list".
pub(crate) fn of(cwd: &str) -> Value {
    json!({"cwds":[cwd]})
}

/// The skills that a `$name` can mean. Codex lists every copy of a skill, the one of the project first.
fn usable(skills: &[Value]) -> impl Iterator<Item = (&str, &Value)> {
    let mut seen = HashSet::new();
    let enabled = skills.iter().filter(|skill| skill["enabled"] != false);
    enabled
        .filter_map(|skill| Some((nonempty(&skill["name"])?, skill)))
        .filter(move |(name, _)| seen.insert(*name))
}

/// What the person wrote is the last block. An earlier one tells of another conversation.
fn mentioned(input: &Value) -> HashSet<&str> {
    let text = list(input).last().map_or("", |block| string(block, "text"));
    let part = |c: char| c.is_ascii_alphanumeric() || "_-:".contains(c);
    let names = text.split('$').skip(1);
    names
        .filter_map(|rest| rest.split(|c| !part(c)).next())
        .filter(|name| !name.is_empty())
        .collect()
}

pub(crate) fn mentions(input: &Value) -> bool {
    !mentioned(input).is_empty()
}

/// Codex ignores a `$name` that several skills have, unless the message says which file it means.
pub(crate) fn attach(input: &mut Value, result: &Value) {
    let names = mentioned(input);
    let files = usable(list(&result["data"][0]["skills"]))
        .filter(|(name, _)| names.contains(name))
        .filter_map(|(name, skill)| {
            let path = nonempty(&skill["path"])?;
            Some(json!({"type":"skill","name":name,"path":path}))
        })
        .collect::<Vec<_>>();
    if let Some(blocks) = input.as_array_mut() {
        blocks.extend(files);
    }
}

fn skills(result: &Value) -> Lookup {
    let Some(entry) = result["data"].as_array().and_then(|data| data.first()) else {
        return Lookup::Failed;
    };
    let Some(skills) = entry["skills"].as_array() else {
        return Lookup::Failed;
    };
    if skills.is_empty()
        && entry["errors"]
            .as_array()
            .is_some_and(|errors| !errors.is_empty())
    {
        return Lookup::Failed;
    }
    let commands = usable(skills).map(|(name, skill)| {
        let interface = &skill["interface"];
        let description =
            nonempty(&interface["shortDescription"]).unwrap_or(string(skill, "description"));
        SlashCommand {
            name: format!("${name}"),
            description: description.split_whitespace().collect::<Vec<_>>().join(" "),
            aliases: nonempty(&interface["displayName"])
                .map(str::to_owned)
                .into_iter()
                .collect(),
        }
    });
    Lookup::Ready(commands.collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enabled_skills_use_their_own_spelling() {
        let list = json!({"data":[{"skills":[
            {"name":"private","enabled":false},
            {"name":"check","enabled":true,"interface":{"displayName":"Review","shortDescription":"Read\nthe diff"}},
            {"name":"publish","description":"Ship it"}
        ]}]});
        let Lookup::Ready(commands) = skills(&list) else {
            panic!()
        };
        assert_eq!(commands.len(), 2);
        assert_eq!(commands[0].name, "$check");
        assert_eq!(commands[0].description, "Read the diff");
        assert_eq!(commands[0].aliases, ["Review"]);
        assert_eq!(commands[1].description, "Ship it");
        assert_eq!(skills(&Value::Null), Lookup::Failed);
    }

    #[test]
    fn a_skill_with_several_copies_is_told_once_and_goes_along_with_the_first() {
        let copies = json!({"data":[{"skills":[
            {"name":"lint","enabled":false,"path":"/off/lint/SKILL.md"},
            {"name":"lint","enabled":true,"path":"/project/lint/SKILL.md","description":"Of the project"},
            {"name":"lint","enabled":true,"path":"/home/lint/SKILL.md","description":"Of the person"},
            {"name":"lint-all","enabled":true,"path":"/home/lint-all/SKILL.md"}
        ]}]});
        let Lookup::Ready(commands) = skills(&copies) else {
            panic!()
        };
        let names = commands.iter().map(|c| c.name.as_str());
        assert_eq!(names.collect::<Vec<_>>(), ["$lint", "$lint-all"]);
        assert_eq!(commands[0].description, "Of the project");

        let attached = |text: &str| {
            let mut input = json!([{"type":"text","text":"$lint-all"},{"type":"text","text":text}]);
            attach(&mut input, &copies);
            let added = list(&input).iter().skip(2);
            added
                .map(|block| {
                    assert_eq!(block["type"], "skill");
                    string(block, "path").to_owned()
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            attached("Run $lint, then $lint."),
            ["/project/lint/SKILL.md"]
        );
        assert_eq!(attached("$lint-all"), ["/home/lint-all/SKILL.md"]);
        assert!(attached("lint for $5, $ and $HOME").is_empty());
    }
}

//! Listing skills asks app-server for metadata. It opens no thread.
use crate::{nonempty, protocol::hello};
use bc_engine::{Launch, Lookup, Question, string};
use bc_proto::SlashCommand;
use serde_json::{Value, json};

pub(super) fn question(launch: Launch) -> Question {
    let ask = json!({"id":1,"method":"initialize","params":hello()}).to_string();
    let list =
        json!({"id":2,"method":"skills/list","params":{"cwds":[launch.cwd.to_string_lossy()]}})
            .to_string();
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
    let commands = skills
        .iter()
        .filter(|skill| skill["enabled"] != false)
        .filter_map(|skill| {
            let name = nonempty(&skill["name"])?;
            let interface = &skill["interface"];
            let description =
                nonempty(&interface["shortDescription"]).unwrap_or(string(skill, "description"));
            Some(SlashCommand {
                name: format!("${name}"),
                description: description.split_whitespace().collect::<Vec<_>>().join(" "),
                aliases: nonempty(&interface["displayName"])
                    .map(str::to_owned)
                    .into_iter()
                    .collect(),
            })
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
}

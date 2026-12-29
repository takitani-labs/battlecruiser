use crate::{
    nonempty,
    protocol::{VERSION, initialize},
    string,
};
use bc_engine::{Launch, Lookup, Question};
use bc_proto::SlashCommand;
use serde_json::{Value, json};

pub(crate) fn advertised(update: &Value) -> Option<Vec<SlashCommand>> {
    if update["sessionUpdate"] != "available_commands_update" {
        return None;
    }
    let all = update["availableCommands"].as_array()?;
    let commands = all.iter().filter_map(|command| {
        let name = nonempty(&command["name"])?.trim_start_matches('/');
        if name.is_empty() {
            return None;
        }
        Some(SlashCommand {
            name: format!("/{name}"),
            description: string(command, "description")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
            aliases: vec![],
        })
    });
    Some(commands.collect())
}

// Before the first message the agent needs a session to announce its commands.
pub(crate) fn question(launch: Launch) -> Question {
    let ask =
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":initialize()}).to_string();
    let open = json!({"jsonrpc":"2.0","id":2,"method":"session/new",
        "params":{"cwd":launch.cwd.to_string_lossy(),"mcpServers":[]}})
    .to_string();
    let mut open = Some(open);
    let mut session = None;
    let mut early = None;
    Question {
        launch,
        ask,
        answer: Box::new(move |line| {
            let Ok(frame) = serde_json::from_slice::<Value>(line) else {
                return Lookup::Ignore;
            };
            if frame["method"] == "session/update" {
                let params = &frame["params"];
                if let Some(id) = nonempty(&params["sessionId"])
                    && let Some(commands) = advertised(&params["update"])
                {
                    if session.as_deref() == Some(id) {
                        return Lookup::Ready(commands);
                    }
                    // Some agents announce the commands before the reply to session/new.
                    if session.is_none() && open.is_none() {
                        early = Some((id.to_owned(), commands));
                    }
                }
                return Lookup::Ignore;
            }
            if frame.get("method").is_some() {
                return Lookup::Ignore;
            }
            match frame["id"].as_u64() {
                Some(1) if open.is_some() => {
                    if frame["result"]["protocolVersion"] != VERSION {
                        return Lookup::Failed;
                    }
                    Lookup::Send(open.take().into_iter().collect())
                }
                Some(2) if open.is_none() && session.is_none() => {
                    let Some(id) = nonempty(&frame["result"]["sessionId"]) else {
                        return Lookup::Failed;
                    };
                    if let Some((_, commands)) = early.take().filter(|(own, _)| own == id) {
                        return Lookup::Ready(commands);
                    }
                    session = Some(id.to_owned());
                    Lookup::Optional
                }
                _ => Lookup::Ignore,
            }
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn announcements_can_come_before_or_after_the_session_id() {
        for early in [true, false] {
            let mut ask = question(Launch {
                program: "stand-in".into(),
                args: vec![],
                cwd: "/repo".into(),
                env: vec![],
            });
            let mut read = |frame: Value| (ask.answer)(frame.to_string().as_bytes());
            let Lookup::Send(lines) = read(json!({"id":1,"result":{"protocolVersion":1}})) else {
                panic!()
            };
            let open: Value = serde_json::from_str(&lines[0]).unwrap();
            assert_eq!(open["method"], "session/new");
            assert_eq!(open["params"]["cwd"], "/repo");
            let session = json!({"id":2,"result":{"sessionId":"x"}});
            let news = |id| {
                json!({"method":"session/update","params":{"sessionId":id,
                "update":{"sessionUpdate":"available_commands_update","availableCommands":[
                    {"name":"test","description":"Run checks"},{"name":"/help"},{}]}}})
            };
            let answer = if early {
                assert_eq!(read(news("x")), Lookup::Ignore);
                read(session)
            } else {
                assert_eq!(read(session), Lookup::Optional);
                assert_eq!(read(news("y")), Lookup::Ignore);
                read(news("x"))
            };
            let Lookup::Ready(list) = answer else {
                panic!()
            };
            assert_eq!(list.len(), 2);
            assert_eq!(list[0].name, "/test");
            assert_eq!(list[0].description, "Run checks");
            assert_eq!(list[1].name, "/help");
        }
    }
}

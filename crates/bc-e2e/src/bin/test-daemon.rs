use bc_daemon::phone::Place;
use bc_engine::*;
use bc_proto::{
    Ask, Choice, Content, Failure, Format, Outcome, Question, RequestId, Sort, Status, Tool,
    ToolKind,
};
use serde_json::Value;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

struct Test;

impl Engine for Test {
    fn name(&self) -> &'static str {
        "test"
    }
    fn title(&self) -> &'static str {
        "Test"
    }
    fn shares(&self) -> bool {
        true
    }
    fn mode(&self) -> bc_proto::Mode {
        bc_engine::mode_in_words("all", "all")
    }
    fn accounts(&self, person: &Path) -> Vec<Found> {
        ["a", "b"]
            .into_iter()
            .filter_map(|name| {
                let home = person.join(name);
                home.is_dir().then(|| Found {
                    name: name.into(),
                    home,
                })
            })
            .collect()
    }

    fn session(&self, spec: Spec) -> Result<Session, Failure> {
        if let Ok(gate) = std::fs::File::open(spec.home.join("gate")) {
            let _ = std::fs::write(spec.home.join("preparing"), "");
            let _ = gate.lock();
        }
        if spec.model.as_deref() == Some("missing") {
            return Err(Failure::NoProgram {
                path: "fake".into(),
            });
        }
        let program = spec
            .env
            .iter()
            .find(|(k, _)| k == "TEST_AGENT")
            .map(|(_, v)| v.into())
            .unwrap_or_default();
        let launch = Launch {
            program,
            args: vec![
                spec.home.join("script").into_os_string(),
                spec.resume.unwrap_or_default().into(),
            ],
            cwd: spec.cwd,
            env: vec![("ONLY".into(), "test-secret".into())],
        };
        Ok(Session {
            launch,
            protocol: Box::<Script>::default(),
        })
    }

    fn brief(&self, spec: BriefSpec) -> Result<Option<Session>, Failure> {
        let script = spec.home.join("brief_script");
        if !script.is_file() {
            return Ok(None);
        }
        let program = spec
            .env
            .iter()
            .find(|(k, _)| k == "TEST_AGENT")
            .map(|(_, v)| v.into())
            .unwrap_or_default();
        let launch = Launch {
            program,
            args: vec![script.into_os_string(), String::new().into()],
            cwd: spec.cwd,
            env: vec![("ONLY".into(), "test-secret".into())],
        };
        Ok(Some(Session {
            launch,
            protocol: Box::<Script>::default(),
        }))
    }

    fn restore(&self, saved: Value) -> serde_json::Result<Box<dyn Protocol>> {
        let (waiting, key, text) = serde_json::from_value(saved)?;
        Ok(Box::new(Script { waiting, key, text }))
    }
}

#[derive(Default)]
struct Script {
    waiting: VecDeque<RequestId>,
    key: u64,
    text: String,
}

impl Protocol for Script {
    fn open(&mut self, _: &mut Cx) {}
    fn save(&self) -> serde_json::Result<Value> {
        serde_json::to_value((&self.waiting, self.key, &self.text))
    }
    fn command(&mut self, command: Command, cx: &mut Cx) {
        cx.lines.push(match command {
            Command::Message {
                request,
                history,
                text,
                pictures,
            } => {
                self.waiting.push_back(request);
                // The line scripts check the prompt. The vendor tests check the extra text block.
                let history = history.filter(|text| text != bc_proto::DEFAULT_AGENT_HINT);
                let pictures = pictures
                    .iter()
                    .map(|p| format!("{} {}, ", p.media_type, p.base64));
                history.into_iter().chain(pictures).chain([text]).collect()
            }
            Command::Interrupt => "interrupt".into(),
            Command::Answer { .. } => "answer".into(),
            Command::TakeBack(_) => "back".into(),
        });
    }
    fn line(&mut self, line: &[u8], cx: &mut Cx) {
        let s = serde_json::from_slice::<String>(line)
            .unwrap_or_else(|_| String::from_utf8_lossy(line).into_owned());
        let event = match s.as_str() {
            "panic" => panic!("Test protocol failed"),
            "begin" => Event::TurnStarted { by_agent: false },
            "wake" => Event::TurnStarted { by_agent: true },
            "session" => Event::Session("conversation".into()),
            "ask" => Event::Asked {
                ask: "question".into(),
                what: Ask::Questions(vec![]),
            },
            "choose" => Event::Asked {
                ask: "choice".into(),
                what: Ask::Questions(vec![Question {
                    header: "Database".into(),
                    text: "Which one?".into(),
                    multi: false,
                    choices_only: false,
                    choices: ["SQLite", "Postgres"]
                        .map(|label| Choice {
                            label: label.into(),
                            text: String::new(),
                            preview: None,
                        })
                        .into(),
                }]),
            },
            "read" => match self.waiting.pop_front() {
                Some(id) => Event::Read(id),
                None => return,
            },
            "done" => Event::TurnEnded(Outcome::Completed),
            look if look.starts_with("look ") => {
                self.key = self.key.saturating_add(1);
                looked(Key(self.key), look)
            }
            one if one.starts_with("call ") => command(one, Status::Running),
            one if one.starts_with("over ") => command(one, Status::Done),
            one if one.starts_with("edit ") => edit(one),
            one if one.starts_with("left ") => Event::LeftRunning {
                key: Key(command_key(one)),
                sort: Sort::Command,
            },
            "text" | "finish" => {
                let status = if s == "text" {
                    self.key = self.key.saturating_add(1);
                    self.text.clear();
                    Status::Running
                } else {
                    Status::Done
                };
                Event::Item {
                    key: Key(self.key),
                    parent: None,
                    content: Content::Text(self.text.clone()),
                    status,
                    parts: None,
                }
            }
            _ => {
                self.text.push_str(&s);
                Event::Append {
                    key: Key(self.key),
                    text: s,
                }
            }
        };
        cx.events.push(event);
    }
}

/// Such as "call 1|Look around|ls -l".
fn command(line: &str, status: Status) -> Event {
    let mut words = line.split('|').skip(1).map(str::to_owned);
    let mut word = || words.next().unwrap_or_default();
    Event::Item {
        key: Key(command_key(line)),
        parent: None,
        status,
        content: Content::Tool(Tool {
            name: "Bash".into(),
            kind: ToolKind::Command,
            label: word(),
            detail: word(),
            note: String::new(),
            changed: None,
            outside: None,
        }),
        parts: None,
    }
}

/// Such as "edit 1|file.rs|/its/folder".
fn edit(line: &str) -> Event {
    let mut event = command(line, Status::Done);
    if let Event::Item {
        content: Content::Tool(tool),
        ..
    } = &mut event
    {
        tool.name = "Edit".into();
        tool.kind = ToolKind::Edit;
    }
    event
}

fn command_key(line: &str) -> u64 {
    let number = line.split([' ', '|']).nth(1).and_then(|n| n.parse().ok());
    1000 + number.unwrap_or(0_u64)
}

/// A call with these in its result: "text:word", "named:/path" or the type of a picture and its bytes.
fn looked(key: Key, line: &str) -> Event {
    let mut parts = vec![];
    for one in line.split(' ').skip(1) {
        match one.split_once(':').unwrap_or_default() {
            ("text", text) => rows::add(&mut parts, Format::Plain, text.into()),
            ("named", path) => rows::add_picture(&mut parts, NewPicture::Named(path.into())),
            (media_type, base64) => rows::add_picture(
                &mut parts,
                NewPicture::Sent {
                    base64: base64.into(),
                    media_type: media_type.into(),
                    file: None,
                    original: None,
                },
            ),
        }
    }
    let call = Tool {
        name: "Look".into(),
        kind: ToolKind::Read,
        label: "Look at it".into(),
        detail: String::new(),
        note: String::new(),
        changed: None,
        outside: None,
    };
    Event::Item {
        key,
        parent: None,
        content: Content::Tool(call),
        status: Status::Done,
        parts: Some(parts),
    }
}

fn main() -> anyhow::Result<()> {
    let vendors = ["BATTLECRUISER_CLAUDE", "BATTLECRUISER_CODEX"];
    let mut engines: Vec<Box<dyn Engine>> = vec![];
    if vendors.iter().all(|v| std::env::var_os(v).is_none()) {
        engines.push(Box::new(Test));
    }
    engines.push(Box::new(bc_engine_claude::Claude));
    engines.push(Box::new(bc_engine_codex::Codex));
    engines.extend(bc_engine_acp::engines());
    let tailscale = std::env::var_os("TEST_TAILSCALE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/dev/null/tailscaled.sock"));
    let phones = Place {
        address: Some(([127, 0, 0, 1], 0).into()),
        tailscale,
    };
    let releases = std::env::var("TEST_RELEASES")
        .ok()
        .map(|address| bc_daemon::releases::Place {
            address,
            first: std::time::Duration::ZERO,
        });
    bc_daemon::main_with(engines, phones, releases)
}

use super::{Store, bytes};
use bc_engine::{Listing, Past, frame, list, millis, nonempty, small_json};
use serde_json::Value;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;
use std::thread;

type ReadState = fn(&Path, &Value, Option<&str>) -> io::Result<Option<Past>>;

impl Store {
    pub(super) fn files(self, folder: &Path, only: Option<&str>, result: &mut Listing) {
        let (name, read): (_, ReadState) = match self {
            Self::Kimi => ("state.json", kimi),
            Self::Grok => ("summary.json", grok),
            _ => return,
        };
        let mut files = vec![];
        for project in result.entries(folder) {
            if !project.is_dir() {
                continue;
            }
            for session in result.entries(&project) {
                if matches!(self, Self::Kimi)
                    && only.is_some_and(|id| session.file_name() != Some(id.as_ref()))
                {
                    continue;
                }
                if session.is_dir() {
                    files.push(session.join(name));
                }
            }
        }
        let workers = thread::available_parallelism().map_or(1, |n| n.get().min(8));
        let part = files.len().div_ceil(workers).max(1);
        thread::scope(|scope| {
            let parts: Vec<_> = files
                .chunks(part)
                .map(|files| {
                    scope.spawn(move || {
                        let mut part = Listing::default();
                        for file in files {
                            let Some(folder) = file.parent() else {
                                continue;
                            };
                            match small_json(file).and_then(|state| read(folder, &state, only)) {
                                Ok(session) => part.sessions.extend(session),
                                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                                Err(e) => part.failed(file, e),
                            }
                        }
                        part
                    })
                })
                .collect();
            for part in parts {
                let part = part
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
                result.sessions.extend(part.sessions);
                result.errors.extend(part.errors);
            }
        });
    }
}

fn first(
    path: &Path,
    limit: u64,
    prompt: fn(&Value) -> Option<String>,
) -> io::Result<Option<String>> {
    let file = match File::open(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        result => result?,
    };
    for line in BufReader::new(file.take(limit)).split(b'\n') {
        if let Some(text) = frame(&line?)
            .as_ref()
            .and_then(prompt)
            .filter(|s| !s.trim().is_empty())
        {
            return Ok(Some(text));
        }
    }
    Ok(None)
}

fn kimi(folder: &Path, state: &Value, _: Option<&str>) -> io::Result<Option<Past>> {
    let invalid = io::ErrorKind::InvalidData;
    let id = folder.file_name().and_then(|s| s.to_str()).ok_or(invalid)?;
    let cwd = nonempty(&state["cwd"])
        .or_else(|| nonempty(&state["workDir"]))
        .ok_or(invalid)?;
    let updated = &state["updatedAt"];
    let last = updated
        .as_i64()
        .or_else(|| millis(updated.as_str()?))
        .ok_or(invalid)?;
    let file = folder.join("agents/main/wire.jsonl");
    let title = nonempty(&state["title"]).or_else(|| nonempty(&state["lastPrompt"]));
    let person = title.is_some();
    let title = match title {
        Some(text) => text.into(),
        None => {
            let Some(text) = first(&file, 1 << 20, |line| {
                if line["type"] != "turn.prompt" || line["origin"]["kind"] != "user" {
                    return None;
                }
                Some(
                    list(&line["input"])
                        .iter()
                        .filter_map(|chunk| nonempty(&chunk["text"]))
                        .collect::<Vec<_>>()
                        .join(" "),
                )
            })?
            else {
                return Ok(None);
            };
            text
        }
    };
    Ok(Some(Past {
        id: id.into(),
        title,
        folder: Some(cwd.into()),
        last,
        bytes: bytes(&file),
        person,
        running: false,
        homes: vec![],
    }))
}

fn grok(folder: &Path, state: &Value, only: Option<&str>) -> io::Result<Option<Past>> {
    let invalid = io::ErrorKind::InvalidData;
    let id = nonempty(&state["info"]["id"]).ok_or(invalid)?;
    let kind = &state["session_kind"];
    if kind == "subagent" || only.is_some_and(|only| only != id) {
        return Ok(None);
    }
    let cwd = nonempty(&state["info"]["cwd"]).ok_or(invalid)?;
    let last = ["last_active_at", "updated_at"]
        .iter()
        .find_map(|field| millis(state[field].as_str()?))
        .ok_or(invalid)?;
    let file = folder.join("updates.jsonl");
    let title =
        match nonempty(&state["generated_title"]).or_else(|| nonempty(&state["session_summary"])) {
            Some(text) => text.into(),
            None => {
                let Some(text) = first(&file, u64::MAX, |line| {
                    let update = &line["params"]["update"];
                    if update["sessionUpdate"] != "user_message_chunk"
                        || update.pointer(crate::agents::GROK_HIDDEN) == Some(&Value::Bool(true))
                    {
                        return None;
                    }
                    nonempty(&update["content"]["text"]).map(str::to_owned)
                })?
                else {
                    return Ok(None);
                };
                text
            }
        };
    Ok(Some(Past {
        id: id.into(),
        title,
        folder: Some(cwd.into()),
        last,
        bytes: bytes(&file),
        person: kind != "headless",
        running: false,
        homes: vec![],
    }))
}

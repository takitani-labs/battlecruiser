use super::{Store, bytes};
use bc_engine::{Listing, Past, frame, in_parallel, list, millis, nonempty, small_json, string};
use serde_json::Value;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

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
        let read = |file: &PathBuf| {
            let folder = file.parent()?;
            let session = small_json(file).and_then(|state| read(folder, &state, only));
            Some(session.map_err(|e| (file.clone(), e)))
        };
        for session in in_parallel(&files, read).into_iter().flatten() {
            match session {
                Ok(session) => result.sessions.extend(session),
                Err((_, e)) if e.kind() == io::ErrorKind::NotFound => {}
                Err((file, e)) => result.failed(&file, e),
            }
        }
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

/// Those of Gemini: a folder for each project, which has the path of the project in a file.
pub(super) fn chats(folder: &Path, only: Option<&str>, result: &mut Listing) {
    let mut files = vec![];
    for project in result.entries(folder) {
        let chats = project.join("chats");
        if !chats.is_dir() {
            continue;
        }
        let root = match fs::read_to_string(project.join(".project_root")) {
            Ok(root) => root.trim().to_owned(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            Err(e) => {
                result.failed(&project, e);
                continue;
            }
        };
        // What its subagents did is in folders.
        let chats = result.entries(&chats).into_iter();
        let chats = chats.filter(|path| path.extension().is_some_and(|e| e == "jsonl"));
        files.extend(chats.map(|path| (path, root.clone())));
    }
    let read =
        |(path, root): &(PathBuf, String)| gemini(path, root, only).map_err(|e| (path.clone(), e));
    for session in in_parallel(&files, read) {
        match session {
            Ok(session) => result.sessions.extend(session),
            Err((_, e)) if e.kind() == io::ErrorKind::NotFound => {}
            Err((path, e)) => result.failed(&path, e),
        }
    }
}

fn gemini(path: &Path, root: &str, only: Option<&str>) -> io::Result<Option<Past>> {
    let file = File::open(path)?;
    let about = file.metadata()?;
    let mut lines = BufReader::new(file).split(b'\n');
    let Some(head) = lines.next().transpose()? else {
        return Ok(None);
    };
    let head = frame(&head).ok_or(io::ErrorKind::InvalidData)?;
    let id = nonempty(&head["sessionId"]).ok_or(io::ErrorKind::InvalidData)?;
    let kind = nonempty(&head["kind"]).unwrap_or("main");
    if kind != "main" || only.is_some_and(|only| only != id) {
        return Ok(None);
    }
    // Every start of Gemini makes a file, also when nobody says anything.
    let mut said = None;
    for line in lines {
        let line = frame(&line?).unwrap_or_default();
        let set = list(&line["$set"]["messages"]).iter();
        said = set.chain([&line]).find_map(typed);
        if said.is_some() {
            break;
        }
    }
    let Some(title) = said else { return Ok(None) };
    let written = about.modified()?.duration_since(UNIX_EPOCH);
    Ok(Some(Past {
        id: id.into(),
        title,
        folder: Some(root).filter(|root| !root.is_empty()).map(Into::into),
        last: written.map_or(0, |last| last.as_millis() as i64),
        bytes: about.len(),
        person: true,
        running: false,
        homes: vec![],
        git_commit: None,
        git_origin: None,
        file: Some(path.to_path_buf()),
    }))
}

/// What the person wrote, if this message of Gemini is that.
pub(crate) fn typed(message: &Value) -> Option<String> {
    if message["type"] != "user" {
        return None;
    }
    let content = &message["content"];
    let parts = list(content).iter().map(|part| string(part, "text"));
    let text = content
        .as_str()
        .map_or_else(|| parts.collect(), str::to_owned);
    let own = crate::agents::GEMINI_OWN;
    (!text.trim().is_empty() && !own.iter().any(|own| text.starts_with(own))).then_some(text)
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
        git_commit: None,
        git_origin: None,
        file: Some(file),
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
        git_commit: None,
        git_origin: None,
        file: Some(file),
    }))
}

use super::{
    INVALID, Journal, Source, antigravity::Steps, lines::Lines, opencode::Messages, same, valid,
};
use crate::{nonempty, past::Store};
use bc_engine::{Program, database, entries, frame, small_json, system};
use rusqlite::OptionalExtension as _;
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Default)]
pub(super) struct Search {
    locks: Option<SystemTime>,
    chats: Option<PathBuf>,
    checked: Option<SystemTime>,
    projects: Option<SystemTime>,
    registry: Option<SystemTime>,
    session: Option<PathBuf>,
    miss: Option<(Instant, u32)>,
}

fn missing<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn changed(path: &Path, checked: &mut Option<SystemTime>) -> io::Result<bool> {
    let Some(meta) = missing(path.metadata())? else {
        return Ok(false);
    };
    let now = meta.modified()?;
    Ok(checked.replace(now) != Some(now))
}

fn recent_lock(path: &Path) -> bool {
    path.metadata()
        .and_then(|m| m.modified())
        .is_ok_and(|time| time.elapsed().is_ok_and(|age| age < Duration::from_secs(3)))
}

fn under(path: &Path, root: &Path) -> io::Result<PathBuf> {
    let path = system::real(path)?;
    if !path.starts_with(system::real(root)?) {
        return Err(INVALID.into());
    }
    Ok(path)
}

fn grok_project(path: &Path) -> io::Result<String> {
    use std::fmt::Write as _;
    let mut escaped = String::new();
    for byte in path.to_str().ok_or(INVALID)?.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            escaped.push(char::from(byte));
        } else {
            write!(escaped, "%{byte:02X}").map_err(io::Error::other)?;
        }
    }
    Ok(escaped)
}

impl Search {
    pub(super) fn final_poll(&mut self) {
        self.miss = None;
    }

    fn gemini(
        &mut self,
        root: &Path,
        registry: &Path,
        cwd: &Path,
        id: &str,
    ) -> io::Result<Option<PathBuf>> {
        if self.chats.is_none() {
            if changed(registry, &mut self.registry)?
                && let Ok(index) = small_json(registry)
                && let Some(folder) = nonempty(&index["projects"][cwd.to_str().ok_or(INVALID)?])
                && Path::new(folder).file_name() == Some(folder.as_ref())
            {
                self.chats = Some(root.join(folder).join("chats"));
            }
            if self.chats.is_none() && changed(root, &mut self.projects)? {
                for project in entries(root) {
                    let Some(path) = crate::launch::words(&project.join(".project_root")) else {
                        continue;
                    };
                    if same(Path::new(path.trim()), cwd)
                        && self.chats.replace(project.join("chats")).is_some()
                    {
                        return Err(INVALID.into());
                    }
                }
            }
        }
        let Some(chats) = &self.chats else {
            return Ok(None);
        };
        if !changed(chats, &mut self.checked)? {
            return Ok(None);
        }
        if let Some(project) = chats.parent()
            && let Some(root) = crate::launch::words(&project.join(".project_root"))
            && !same(Path::new(root.trim()), cwd)
        {
            return Err(INVALID.into());
        }
        let mut found = None;
        for path in entries(chats) {
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if !name.ends_with(".jsonl")
                || name != "session.jsonl" && !name.contains(id.get(..8).ok_or(INVALID)?)
            {
                continue;
            }
            if path.is_symlink() || chats.is_symlink() {
                return Err(INVALID.into());
            }
            let path = under(&path, root)?;
            let mut head = vec![];
            BufReader::new(system::regular(&path)?.take(64 << 10)).read_until(b'\n', &mut head)?;
            let Some(head) = frame(&head) else {
                self.checked = None;
                continue;
            };
            if head["sessionId"] == id
                && nonempty(&head["kind"]).unwrap_or("main") == "main"
                && found.replace(path).is_some()
            {
                return Err(INVALID.into());
            }
        }
        Ok(found)
    }

    fn session(
        &mut self,
        root: &Path,
        id: &str,
        direct: Option<&Path>,
    ) -> io::Result<Option<PathBuf>> {
        if let Some(path) = &self.session {
            return Ok(Some(path.clone()));
        }
        if let Some(cwd) = direct {
            let folder = root.join(grok_project(cwd)?).join(id);
            if folder.is_dir() {
                self.session = Some(under(&folder, root)?);
                return Ok(self.session.clone());
            }
            if !changed(root, &mut self.projects)? {
                return Ok(None);
            }
        } else if let Some((when, attempts)) = self.miss {
            if when.elapsed() < Duration::from_secs(1 << attempts) {
                return Ok(None);
            }
            if attempts >= 3 {
                return Err(INVALID.into());
            }
        }
        // A relocated session remains in the old project. Only probe the exact ID.
        for project in entries(root) {
            let folder = project.join(id);
            if folder.is_dir() && self.session.replace(under(&folder, root)?).is_some() {
                return Err(INVALID.into());
            }
        }
        if self.session.is_none() {
            self.miss = Some((Instant::now(), self.miss.map_or(0, |(_, n)| n + 1)));
        }
        Ok(self.session.clone())
    }
}

fn lock_id<'a>(store: Store, path: &'a Path, root: &Path) -> Option<&'a str> {
    let id = match store {
        Store::Muse if path.parent()? == root.join("session-admission-locks") => path
            .file_name()?
            .to_str()?
            .strip_prefix("session-v1-")?
            .strip_suffix(".lock")?,
        Store::Muse
            if path.starts_with(root.join("sessions")) && path.ends_with("session.jsonl") =>
        {
            path.parent()?.file_name()?.to_str()?
        }
        // ListConversations opens historical databases for writing. Only the presence
        // lock identifies the conversation the terminal owns.
        Store::Antigravity if path.parent()? == root.join("presence") => {
            path.file_name()?.to_str()?.strip_suffix(".lock")?
        }
        Store::Kimi
            if path.starts_with(root.join("sessions"))
                && path.ends_with("agents/main/wire.jsonl") =>
        {
            path.ancestors().nth(3)?.file_name()?.to_str()?
        }
        _ => return None,
    };
    valid(store, id).then_some(id)
}

fn muse(root: &Path, id: &str) -> io::Result<Option<(String, String, i64)>> {
    let Some(db) = missing(database::open(&root.join("session-index.db")))? else {
        return Ok(None);
    };
    db.query_row(
        "SELECT workspace_root, session_log_path, created_at_us
         FROM sessions WHERE session_id=?1 AND session_stream_id=?1 AND msp_kind='root'
         AND msp_parent_session_id IS NULL AND msp_spawned_by_parent_session_id IS NULL",
        [id],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        },
    )
    .optional()
    .map_err(io::Error::other)
}

impl Journal {
    fn folder(&self) -> PathBuf {
        self.data
            .clone()
            .unwrap_or_else(|| self.agent.store.folder(&self.home))
    }

    // Look through one launcher, never through a running agent's process tree.
    fn pids(&self, pid: i32) -> Vec<i32> {
        let mut pids = vec![pid];
        let agent = self.agent;
        let vendor = |p: &Program| {
            p.name() == agent.program || agent.renamed.is_some_and(|s| p.name().starts_with(s))
        };
        if Program::running(pid).is_some_and(|p| vendor(&p) && !p.is_script()) {
            return pids;
        }
        pids.extend(system::children(pid).into_iter().filter(|child| {
            Program::running(*child).is_some_and(|p| {
                vendor(&p)
                    && !p
                        .args()
                        .iter()
                        .any(|a| a == "acp" || agent.once.contains(&a.as_str()))
            })
        }));
        pids
    }

    pub(super) fn check_owner(&mut self, pid: i32, last: bool) -> io::Result<()> {
        let store = self.agent.store;
        if !matches!(store, Store::Kimi | Store::Antigravity | Store::Muse) || last {
            return Ok(());
        }
        let Some(started) = system::started(pid) else {
            return if self.owner.is_some() && self.launcher.is_some_and(|(known, _)| known == pid) {
                Ok(())
            } else {
                Err(INVALID.into())
            };
        };
        let launcher = (pid, started);
        if self.launcher.is_some_and(|known| known != launcher) {
            return Err(INVALID.into());
        }
        self.launcher = Some(launcher);
        let mut checked = self.search.locks;
        let found = self.owned(pid, self.id.as_deref(), &mut checked)?;
        self.search.locks = checked;
        match found {
            None if self.owner.is_none() => Ok(()),
            // Kimi drops its lock after loading a session and after every turn. The owner is
            // still alive and has not claimed another session. Keep checking the same log.
            None if matches!(store, Store::Kimi) && self.source.is_some() => Ok(()),
            Some((id, owner)) if self.id.as_ref().is_none_or(|old| *old == id) => {
                self.owner = Some(owner);
                self.id = Some(id);
                Ok(())
            }
            _ => Err(INVALID.into()),
        }
    }

    /// Older windows disconnected an idle Kimi before its first prompt. Only recover
    /// that case on reload, with the same process, session and unread position.
    pub fn reconnect_kimi(&mut self, pid: i32) -> Option<&str> {
        if !matches!(self.agent.store, Store::Kimi)
            || self.identified
            || self.owner.is_none()
            || self.launcher != Some((pid, system::started(pid)?))
        {
            return None;
        }
        self.check_owner(pid, false).ok()?;
        let Source::Lines(lines) = self.source.as_ref()? else {
            return None;
        };
        lines.checked().ok()?;
        self.id.as_deref()
    }

    pub fn starting_antigravity(&self) -> bool {
        matches!(self.agent.store, Store::Antigravity) && self.id.is_none()
    }

    /// The old daemon stopped following after a single failed read. Resume at
    /// its exact position only if the same process still owns the same database.
    pub fn reconnect_antigravity(&mut self, pid: i32) -> Option<&str> {
        if !matches!(self.agent.store, Store::Antigravity)
            || !self.identified
            || self.owner.is_none()
            || self.launcher? != (pid, system::started(pid)?)
        {
            return None;
        }
        self.check_owner(pid, false).ok()?;
        let Source::Antigravity(steps) = self.source.as_ref()? else {
            return None;
        };
        let id = self.id.as_deref()?;
        steps.snapshot(id).ok()?;
        Some(id)
    }

    fn unclaimed(&self, pid: i32) -> bool {
        matches!(self.agent.store, Store::Antigravity)
            && !self.identified
            && self.source.is_none()
            && self.launcher.is_some_and(|(launcher, started)| {
                launcher == pid && system::started(pid) == Some(started)
            })
            && matches!(self.owned(pid, None, &mut None), Ok(None))
    }

    pub fn empty_antigravity_start(&self, pid: i32) -> bool {
        self.id.is_none() && self.owner.is_none() && self.unclaimed(pid)
    }

    /// A previous build could detach a new terminal while it was listing history.
    /// The caller must also check that the terminal has received no input.
    pub fn retry_antigravity_start(&mut self, pid: i32) -> bool {
        if !self.unclaimed(pid) {
            return false;
        }
        // The old reader could have picked one historical database before failing.
        if let Some(id) = &self.id {
            let path = self.folder().join("conversations").join(format!("{id}.db"));
            if !matches!(recent(&path, self.started), Ok(false)) {
                return false;
            }
        }
        self.id = None;
        self.owner = None;
        true
    }

    /// After detachment, only claim a different root still owned by this PTY's process.
    pub fn switched(&self, pid: i32) -> Option<String> {
        let old = self.id.as_deref()?;
        if self.launcher? != (pid, system::started(pid)?) {
            return None;
        }
        let (id, _) = self.owned(pid, None, &mut None).ok()??;
        if id == old {
            return None;
        }
        let root = self.folder();
        match self.agent.store {
            Store::Kimi => {
                let project = match &self.source {
                    Some(Source::Lines(lines)) => lines.path.ancestors().nth(4)?,
                    _ => self.search.session.as_ref()?.parent()?,
                };
                let path = under(&project.join(&id).join("state.json"), &root).ok()?;
                let state = small_json(&path).ok()?;
                if state["id"] != id || state["agents"]["main"]["type"] != "main" {
                    return None;
                }
            }
            Store::Muse => {
                muse(&root, &id).ok()??;
            }
            Store::Antigravity if Steps::root(&root, &id).ok()? => {}
            _ => return None,
        }
        Some(id)
    }

    fn owned(
        &self,
        pid: i32,
        current: Option<&str>,
        checked: &mut Option<SystemTime>,
    ) -> io::Result<Option<(String, (i32, u64))>> {
        let store = self.agent.store;
        let root = if matches!(store, Store::Muse) {
            self.folder()
        } else {
            self.home.clone()
        };
        let Some(root) = missing(system::real(&root))? else {
            return Ok(None);
        };
        let pids = if let Some((owner, started)) = self.owner {
            if system::started(owner) != Some(started) {
                return Err(INVALID.into());
            }
            vec![owner]
        } else {
            self.pids(pid)
        };
        let started: Vec<_> = pids.iter().map(|p| (*p, system::started(*p))).collect();
        let mut candidates = Vec::new();
        let mut locks = false;
        if matches!(store, Store::Kimi) {
            let dir = root.join("locks/sessions");
            if let Some(id) = current {
                let path = dir.join(format!("{id}.lock"));
                let current_lock = match missing(small_json(&path)) {
                    Err(e) if e.kind() == io::ErrorKind::UnexpectedEof && recent_lock(&path) => {
                        return Err(io::ErrorKind::WouldBlock.into());
                    }
                    other => other?,
                };
                if let Some(lock) = current_lock {
                    let holder = lock["pid"]
                        .as_i64()
                        .and_then(|n| i32::try_from(n).ok())
                        .ok_or(INVALID)?;
                    if !pids.contains(&holder)
                        || lock["startedAt"].as_i64().is_none_or(|t| t < self.started)
                    {
                        return Err(INVALID.into());
                    }
                    candidates.push((id.to_owned(), holder));
                    locks = true;
                }
            }
            // A different lock can change hands in place while our own lock is absent.
            if changed(&dir, checked)? || !locks && self.owner.is_some() {
                for path in entries(&dir) {
                    let Some(id) = path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .filter(|s| valid(store, s))
                    else {
                        continue;
                    };
                    if path.extension().is_none_or(|e| e != "lock") {
                        continue;
                    }
                    let Ok(lock) = small_json(&path) else {
                        // Finishing a partial lock in place leaves the directory mtime unchanged.
                        if recent_lock(&path) {
                            *checked = None;
                        }
                        continue;
                    };
                    if let Some(holder) = lock["pid"].as_i64().and_then(|n| i32::try_from(n).ok())
                        && pids.contains(&holder)
                        && lock["startedAt"]
                            .as_i64()
                            .is_some_and(|t| t >= self.started)
                    {
                        candidates.push((id.to_owned(), holder));
                    }
                }
            }
        }
        if !locks {
            for pid in pids {
                for (file, identity) in
                    system::writers(pid, |file| lock_id(store, file, &root).is_some())
                {
                    if let Some(id) = lock_id(store, &file, &root)
                        && system::identity(&file, &file.metadata()?) == Some(identity)
                    {
                        candidates.push((id.into(), pid));
                    }
                }
            }
        }
        candidates.sort_unstable();
        candidates.dedup();
        match candidates.as_slice() {
            [] => Ok(None),
            [(id, pid)] => {
                let time = system::started(*pid).ok_or(INVALID)?;
                if !started.contains(&(*pid, Some(time))) {
                    return Err(INVALID.into());
                }
                Ok(Some((id.clone(), (*pid, time))))
            }
            _ => Err(INVALID.into()),
        }
    }

    pub(super) fn locate(&mut self, id: &str, resume: bool) -> io::Result<Option<Source>> {
        let store = self.agent.store;
        let root = self.folder();
        let cwd = &self.reader.paths.cwd;
        let found = match store {
            Store::OpenCode => {
                return Messages::open(root.join("opencode.db"), id, cwd, resume)
                    .map(|m| m.map(Source::OpenCode));
            }
            Store::Antigravity => {
                return Steps::open(&root, id, cwd, resume, self.started)
                    .map(|s| s.map(Source::Antigravity));
            }
            Store::Muse => {
                let Some((folder, path, created)) = muse(&root, id)? else {
                    return Ok(None);
                };
                let path = PathBuf::from(path);
                if !path.ends_with(Path::new(id).join("session.jsonl"))
                    || !resume && (created / 1000 < self.started || !same(Path::new(&folder), cwd))
                {
                    return Err(INVALID.into());
                }
                self.verified = !resume;
                if !resume && !path.try_exists()? {
                    return Ok(None);
                }
                under(&path, &root.join("sessions"))?
            }
            Store::Gemini => {
                let Some(path) =
                    self.search
                        .gemini(&root, &self.home.join("projects.json"), cwd, id)?
                else {
                    return Ok(None);
                };
                path
            }
            Store::Kimi | Store::Grok => {
                let kimi = matches!(store, Store::Kimi);
                if kimi
                    && resume
                    && let Some(lock) = missing(small_json(
                        &self.home.join(format!("locks/sessions/{id}.lock")),
                    ))?
                    && lock["pid"]
                        .as_i64()
                        .and_then(|n| i32::try_from(n).ok())
                        .and_then(system::started)
                        .is_some()
                {
                    return Err(INVALID.into());
                }
                let direct = (!resume && !kimi).then_some(cwd.as_path());
                let Some(folder) = self.search.session(&root, id, direct)? else {
                    return Ok(None);
                };
                if folder.file_name() != Some(id.as_ref()) {
                    return Err(INVALID.into());
                }
                let state = folder.join(if kimi { "state.json" } else { "summary.json" });
                let Some(state) = missing(small_json(&state))? else {
                    return Ok(None);
                };
                let path = if kimi {
                    if state["id"] != id
                        || state["agents"]["main"]["type"] != "main"
                        || !resume
                            && (state["createdAt"].as_i64().is_none_or(|t| t < self.started)
                                || !nonempty(&state["cwd"])
                                    .is_some_and(|dir| same(Path::new(dir), cwd)))
                    {
                        return Err(INVALID.into());
                    }
                    folder.join("agents/main/wire.jsonl")
                } else {
                    if state["info"]["id"] != id
                        || state["session_kind"] == "subagent"
                        || !resume
                            && !nonempty(&state["info"]["cwd"])
                                .is_some_and(|dir| same(Path::new(dir), cwd))
                    {
                        return Err(INVALID.into());
                    }
                    folder.join("updates.jsonl")
                };
                self.verified = !resume;
                path
            }
        };
        if !resume && !found.try_exists()? {
            return Ok(None);
        }
        let path = under(&found, &root)?;
        let suffix = match store {
            Store::Kimi => Some("agents/main/wire.jsonl"),
            Store::Muse => Some("session.jsonl"),
            Store::Grok => Some("updates.jsonl"),
            _ => None,
        };
        if suffix.is_some_and(|suffix| !path.ends_with(Path::new(id).join(suffix))) {
            return Err(INVALID.into());
        }
        Lines::open(path, resume).map(|log| Some(Source::Lines(log)))
    }
}

pub(super) fn recent(path: &Path, start: i64) -> io::Result<bool> {
    let created = path
        .metadata()?
        .created()?
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?;
    Ok(created.as_millis() as i64 >= start)
}

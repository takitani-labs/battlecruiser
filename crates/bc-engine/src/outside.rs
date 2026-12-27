//! An agent that a command of another agent started. It does not talk to the daemon, but it writes its session down.

use crate::{Cx, var};
use bc_proto::Millis;
use serde::Deserialize;
use serde_json::Value;
use std::borrow::Cow;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt as _;
use std::path::{Path, PathBuf};
use std::{fs, io};

/// A program that runs. Only what somebody asks for is read, and nothing of it once the program is over.
pub struct Program {
    pub pid: i32,
    /// With the name that it was started by.
    words: Vec<String>,
}

impl Program {
    pub fn running(pid: i32) -> Option<Self> {
        let line = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
        let line = line.strip_suffix(b"\0").unwrap_or(&line);
        let words = line.split(|byte| *byte == 0);
        let words: Vec<_> = words
            .map(|word| String::from_utf8_lossy(word).into_owned())
            .collect();
        (!words[0].is_empty()).then_some(Self { pid, words })
    }

    /// Where its own name stands. An interpreter comes before the script that it runs.
    fn at(&self) -> usize {
        let interpreters = ["node", "bun", "deno", "python", "python3", "sh", "bash"];
        if !interpreters.contains(&name(&self.words[0])) {
            return 0;
        }
        let script = self.words.iter().skip(1).position(|w| !w.starts_with('-'));
        script.map_or(0, |at| at + 1)
    }

    pub fn name(&self) -> &str {
        name(&self.words[self.at()])
    }

    /// Which can be there only to start the program that it is named after.
    pub fn is_script(&self) -> bool {
        self.at() > 0
    }

    pub fn args(&self) -> &[String] {
        &self.words[self.at() + 1..]
    }

    /// Everything that it was started with, in one text.
    pub fn line(&self) -> String {
        self.words.join(" ")
    }

    pub fn var(&self, name: &str) -> Option<PathBuf> {
        let all = fs::read(format!("/proc/{}/environ", self.pid)).ok()?;
        let all = all.split(|byte| *byte == 0).filter_map(|set| {
            let at = set.iter().position(|byte| *byte == b'=')?;
            let text = |bytes: &[u8]| OsString::from_vec(bytes.to_vec());
            Some((text(&set[..at]), text(&set[at + 1..])))
        });
        var(&all.collect::<Vec<_>>(), name).map(PathBuf::from)
    }

    pub fn cwd(&self) -> Option<PathBuf> {
        fs::read_link(format!("/proc/{}/cwd", self.pid)).ok()
    }

    /// What it has open that has a path.
    pub fn files(&self) -> Vec<PathBuf> {
        let open = fs::read_dir(format!("/proc/{}/fd", self.pid));
        let open = open.into_iter().flatten().flatten();
        let mut files: Vec<_> = open
            .filter_map(|entry| fs::read_link(entry.path()).ok())
            .filter(|path| path.is_absolute())
            .collect();
        files.sort_unstable();
        files.dedup();
        files
    }

    /// In ticks since the machine started. A later program with the same number has another one.
    pub fn started(pid: i32) -> Option<u64> {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let (_, after) = stat.rsplit_once(')')?;
        let mut fields = after.split_whitespace();
        // It is over, and only its parent has not asked how that ended.
        if matches!(fields.next()?, "Z" | "X") {
            return None;
        }
        fields.nth(18)?.parse().ok()
    }
}

fn name(path: &str) -> &str {
    let name = Path::new(path).file_name().and_then(|name| name.to_str());
    name.unwrap_or(path)
}

/// The session file of such an agent as events: `TurnStarted`, `TurnEnded` and what is about items. The first `User`
/// item is what it was asked.
pub trait Reader: Send {
    /// One line of the file, without the line end. It can be anything.
    fn line(&mut self, line: &[u8], cx: &mut Cx);
    /// Nothing comes any more. What ran ends here, and the turn too.
    fn end(&mut self, cx: &mut Cx);
    /// What it runs on, such as "Haiku 5.5". Empty as long as nothing said so.
    fn model(&self) -> String;
    /// All of its state, for `Engine::read_on` in the daemon that takes over.
    fn save(&self) -> serde_json::Result<Value>;
}

/// When a line of such a file was written, if it says that.
pub fn written(line: &[u8]) -> Option<Millis> {
    #[derive(Deserialize)]
    struct Head<'a> {
        #[serde(borrow)]
        timestamp: Cow<'a, str>,
    }
    let head: Head = serde_json::from_slice(line).ok()?;
    millis(&head.timestamp)
}

/// Such as `2026-12-27T13:30:05.123Z`.
pub fn millis(time: &str) -> Option<Millis> {
    let time = chrono::DateTime::parse_from_rfc3339(time).ok()?;
    Some(time.timestamp_millis().max(0))
}

/// The files in a folder. Without one there are none.
pub fn entries(folder: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries.map(|entry| entry.path())
}

/// A small file that somebody else writes.
pub fn small_json(path: &Path) -> io::Result<Value> {
    const MOST: u64 = 4 * 1024 * 1024;
    let file = fs::metadata(path)?;
    if !file.is_file() || file.len() > MOST {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    #[test]
    fn a_program_is_known_by_its_name_also_behind_an_interpreter() {
        let program = |words: &[&str]| Program {
            pid: 0,
            words: words.iter().map(|w| (*w).into()).collect(),
        };
        for (words, name, args) in [
            (&["/usr/bin/codex", "exec", "x"][..], "codex", 2),
            (&["node", "/opt/bin/codex", "exec"], "codex", 1),
            (&["node", "--no-warnings", "/a/grok", "-p", "x"], "grok", 2),
            (&["/bin/bash", "-c", "codex exec"], "codex exec", 0),
            (&["bash"], "bash", 0),
            (&["node", "--version"], "node", 1),
        ] {
            let program = program(words);
            assert_eq!((program.name(), program.args().len()), (name, args));
        }
    }

    #[test]
    fn a_line_says_when_it_was_written() {
        let line = br#"{"a":{"timestamp":1},"timestamp":"1970-01-01T00:00:01.500Z","b":[]}"#;
        assert_eq!(written(line), Some(1500));
        for line in [
            &b"{}"[..],
            b"no",
            br#"{"timestamp":"then"}"#,
            br#"{"timestamp":1}"#,
        ] {
            assert_eq!(written(line), None);
        }
    }

    #[test]
    fn a_running_program_tells_its_words_variables_and_files() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("open");
        let mut child = Command::new("sleep")
            .arg("60")
            .env("AT", "/here")
            .env("NOTHING", "")
            .stdin(Stdio::null())
            .stdout(fs::File::create(&file).unwrap())
            .spawn()
            .unwrap();
        let pid = child.id() as i32;
        // Its words come a moment after it started. Before that it can have those of this program.
        let program = loop {
            let program = Program::running(pid);
            if let Some(program) = program.filter(|program| program.name() == "sleep") {
                break program;
            }
            std::thread::yield_now();
        };
        assert_eq!(program.args(), ["60"]);
        assert_eq!(program.var("AT"), Some("/here".into()));
        assert_eq!((program.var("NOTHING"), program.var("NONE")), (None, None));
        assert!(program.files().contains(&file));
        assert_eq!(program.cwd(), std::env::current_dir().ok());
        assert!(Program::started(pid).is_some());
        child.kill().unwrap();
        // Nobody has asked yet how it ended.
        while Program::started(pid).is_some() {
            std::thread::yield_now();
        }
        assert!(Program::running(pid).is_none());
        child.wait().unwrap();
        assert!(Program::running(pid).is_none());
    }
}

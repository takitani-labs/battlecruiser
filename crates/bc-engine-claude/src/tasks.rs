use bc_engine::{Env, string, system, var};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

/// Where a program writes that Claude started, by the names that its frames give. Claude itself names the file only when
/// the program is over or runs on without it. A name that is wrong is of no file.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Tasks {
    /// Claude's folder for everything that is temporary.
    root: Option<PathBuf>,
    project: Option<String>,
    #[serde(default)]
    session: Option<String>,
    /// It keeps the project and the session that it had when it first needed a file in there.
    #[serde(default)]
    pub used: bool,
}

impl Tasks {
    pub fn new(env: &Env) -> Self {
        // On a Mac, Claude does not go by the folder that the system gives to each person.
        let (set, folder) = if cfg!(target_os = "macos") {
            (&[][..], "/private/tmp")
        } else if cfg!(windows) {
            (&["TEMP", "TMP"][..], "")
        } else {
            (&["TMPDIR", "TMP", "TEMP"][..], "/tmp")
        };
        let set = set.iter().find_map(|name| var(env, name));
        let folder = set.map_or_else(|| folder.into(), PathBuf::from);
        let root = folder.join(match cfg!(windows) {
            true => "claude".into(),
            false => format!("claude-{}", system::uid()),
        });
        Self {
            root: root.is_absolute().then_some(root),
            project: None,
            session: None,
            used: false,
        }
    }

    pub fn works_in(&mut self, folder: &str, session: Option<&str>) {
        if !self.used || self.session.is_none() {
            self.project = project(folder);
            self.session = session.map(str::to_owned).or(self.session.take());
        }
    }

    pub fn file(&self, frame: &Value) -> Option<String> {
        let session = self.session.as_deref();
        let session = session.unwrap_or(string(frame, "session_id"));
        let task = string(frame, "task_id");
        if !is_name(session) || !is_name(task) {
            return None;
        }
        let folder = self.root.as_ref()?.join(self.project.as_ref()?);
        let file = folder.join(format!("{session}/tasks/{task}.output"));
        file.into_os_string().into_string().ok()
    }
}

fn is_name(id: &str) -> bool {
    let is_part = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    !id.is_empty() && id.bytes().all(is_part)
}

/// The name of the folder for a project. A longer one ends in a sum that only Claude knows.
fn project(cwd: &str) -> Option<String> {
    let mut name = String::new();
    for c in cwd.chars() {
        match c {
            c if c.is_ascii_alphanumeric() => name.push(c),
            // Claude counts as JavaScript does.
            c => name.extend(std::iter::repeat_n('-', c.len_utf16())),
        }
    }
    (!name.is_empty() && name.len() <= 200).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tasks(env: &[(&str, &str)], cwd: &str) -> Tasks {
        let own = cfg!(windows).then_some(&("TEMP", r"C:\Temp"));
        let env = own.into_iter().chain(env);
        let env = env.map(|(k, v)| (k.into(), v.into())).collect();
        let mut tasks = Tasks::new(&env);
        tasks.works_in(cwd, None);
        tasks
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_file_has_the_names_that_the_frames_gave() {
        let uid = system::uid();
        let frame = json!({"session_id":"5dbb-1","task_id":"b_7"});
        for (env, cwd, folder) in [
            (vec![], "/home/me/a.b_c", "/tmp/claude-U/-home-me-a-b-c"),
            (
                vec![("TMPDIR", "/var/x/")],
                "/ação🍪",
                "/var/x/claude-U/-a--o--",
            ),
            (vec![("TMP", "/x"), ("TEMP", "/y")], "/", "/x/claude-U/-"),
        ] {
            let folder = folder.replace("claude-U", &format!("claude-{uid}"));
            let file = tasks(&env, cwd).file(&frame).unwrap();
            assert_eq!(file, format!("{folder}/5dbb-1/tasks/b_7.output"));
        }
    }

    #[test]
    fn no_name_leads_out_of_the_folder() {
        let here = tasks(&[], "/home/me");
        for (session, task) in [
            ("..", "b1"),
            ("5dbb", "../../../../etc/passwd"),
            ("5dbb", "/etc/passwd"),
            ("5dbb", "a\0b"),
            ("5dbb", ""),
            ("", "b1"),
        ] {
            let frame = json!({"session_id":session,"task_id":task});
            assert_eq!(here.file(&frame), None, "{session} {task}");
        }
        assert_eq!(here.file(&json!({"task_id":7})), None);
        let frame = json!({"session_id":"5dbb","task_id":"b1"});
        assert!(tasks(&[], &"/a".repeat(100)).file(&frame).is_some());
        assert_eq!(tasks(&[], &"/a".repeat(101)).file(&frame), None);
        if cfg!(target_os = "linux") {
            assert_eq!(tasks(&[("TMPDIR", "tmp")], "/home/me").file(&frame), None);
        }
        assert_eq!(Tasks::new(&vec![]).file(&frame), None);
    }
}

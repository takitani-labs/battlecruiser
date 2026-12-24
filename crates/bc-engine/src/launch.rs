//! What starting an agent has in common for all of them.

use bc_proto::Failure;
use std::env::split_paths;
use std::ffi::{OsStr, OsString};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

pub type Env = Vec<(OsString, OsString)>;

/// `None` also when it is set to nothing.
pub fn var<'a>(env: &'a [(OsString, OsString)], name: &str) -> Option<&'a OsStr> {
    let mut set = env.iter().filter(|(k, v)| k == name && !v.is_empty());
    set.next().map(|(_, v)| v.as_os_str())
}

/// The program `name`. The variable `own` decides when it is set. Else it is the first there is of: `first`, files
/// under the person's home, `PATH`, and the folders of common installers, which the `PATH` of a desktop session lacks.
pub fn find_program(
    name: &str,
    own: &str,
    first: &[&str],
    env: &[(OsString, OsString)],
) -> Result<PathBuf, Failure> {
    let person = var(env, "HOME").map(Path::new);
    let under = |place: &&str| person.map(|p| p.join(place));
    let candidates: Vec<PathBuf> = match var(env, own) {
        Some(program) => vec![program.into()],
        None => {
            let path = var(env, "PATH").into_iter().flat_map(split_paths);
            let installers = [
                ".local/bin",
                ".npm-global/bin",
                ".local/share/mise/shims",
                ".bun/bin",
            ];
            let installers = installers.iter().filter_map(under);
            let folders = path.chain(installers);
            let first = first.iter().filter_map(under);
            first.chain(folders.map(|dir| dir.join(name))).collect()
        }
    };
    let runs = |p: &&PathBuf| {
        let file = p.metadata();
        file.is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if let Some(program) = candidates.iter().find(runs) {
        return Ok(program.clone());
    }
    let path = candidates
        .first()
        .map_or(name.into(), |p| p.to_string_lossy());
    Err(Failure::NoProgram {
        path: path.into_owned(),
    })
}

/// The daemon's environment for an agent: without what starts with one of `own`, the vendor's prefixes, and without
/// what the agent session leaves behind that the daemon may have been started from.
pub fn clean(mut env: Env, own: &[&str]) -> Env {
    let session = [
        "BATTLECRUISER",
        "CLAUDECODE",
        "CLAUDE_CODE",
        "CODEX_COMPANION",
    ];
    let prefixes: Vec<_> = own.iter().chain(&session).map(|p| p.as_bytes()).collect();
    env.retain(|(name, _)| {
        let name = name.as_encoded_bytes();
        !prefixes.iter().any(|prefix| name.starts_with(prefix))
            && !matches!(
                name,
                b"AI_AGENT" | b"NODE_OPTIONS" | b"DEBUG" | b"ELECTRON_RUN_AS_NODE"
            )
    });
    env
}

/// A command line that signs in to an account: `var` set to its home, then `command`.
pub fn sign_in(var: &str, home: &Path, person: Option<&Path>, command: &str) -> String {
    let relative = person.and_then(|p| home.strip_prefix(p).ok());
    let name = relative.unwrap_or(home).to_string_lossy();
    let prefix = if relative.is_some() {
        if name.is_empty() { "~" } else { "~/" }
    } else {
        ""
    };
    let quoted = if name
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || b"/._-".contains(&c))
    {
        name.into_owned()
    } else {
        format!("'{}'", name.replace('\'', "'\\''"))
    };
    format!("{var}={prefix}{quoted} {command}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{File, Permissions, create_dir_all, set_permissions};

    fn env(all: &[(&str, &str)]) -> Env {
        all.iter().map(|(k, v)| (k.into(), v.into())).collect()
    }

    #[test]
    fn a_program_is_found_where_installers_put_it() {
        let home = tempfile::tempdir().unwrap();
        let at = |place: &str| home.path().join(place);
        let install = |place: &str, mode| {
            create_dir_all(at(place).parent().unwrap()).unwrap();
            File::create(at(place)).unwrap();
            set_permissions(at(place), Permissions::from_mode(mode)).unwrap();
        };
        let person = home.path().to_str().unwrap();
        let path = format!("{person}/none:{person}/bin");
        let mut env = env(&[("HOME", person), ("PATH", &path), ("BC_AGENT", "")]);
        let find = |env: &Env| find_program("bc-agent", "BC_AGENT", &[".agent/bin/bc-agent"], env);
        let missing = at(".agent/bin/bc-agent").display().to_string();
        assert_eq!(find(&env), Err(Failure::NoProgram { path: missing }));
        // Each one goes before the ones above it.
        for place in [
            ".local/share/mise/shims/bc-agent",
            ".npm-global/bin/bc-agent",
            "bin/bc-agent",
            ".agent/bin/bc-agent",
        ] {
            install(place, 0o755);
            assert_eq!(find(&env), Ok(at(place)));
        }
        install(".agent/bin/bc-agent", 0o644);
        assert_eq!(find(&env), Ok(at("bin/bc-agent")));
        env[2].1 = at("own").into();
        let path = at("own").display().to_string();
        assert_eq!(find(&env), Err(Failure::NoProgram { path }));
        install("own", 0o755);
        assert_eq!(find(&env), Ok(at("own")));
        let nothing = find_program("bc-agent", "BC_AGENT", &[], &[]);
        let path = "bc-agent".into();
        assert_eq!(nothing, Err(Failure::NoProgram { path }));
    }

    #[test]
    fn an_agent_gets_no_trace_of_the_session_around_the_daemon() {
        let all = env(&[
            ("PATH", "/bin"),
            ("VENDOR_TOKEN", "x"),
            ("CLAUDECODE", "1"),
            ("CLAUDE_CODE_ENTRYPOINT", "cli"),
            ("BATTLECRUISER_HOME", "/tmp"),
            ("NODE_OPTIONS", "--inspect"),
            ("DEBUG", "*"),
            ("DEBUG_COLORS", "1"),
            ("OTHER", "y"),
        ]);
        let kept = env(&[("PATH", "/bin"), ("DEBUG_COLORS", "1"), ("OTHER", "y")]);
        assert_eq!(clean(all, &["VENDOR"]), kept);
    }

    #[test]
    fn a_sign_in_command_can_be_pasted_into_a_shell() {
        let person = Some(Path::new("/home/me"));
        let command = |home| sign_in("A_HOME", Path::new(home), person, "agent login");
        assert_eq!(command("/home/me/.a/x"), "A_HOME=~/.a/x agent login");
        assert_eq!(command("/home/me"), "A_HOME=~ agent login");
        assert_eq!(
            command("/srv/it's a"),
            "A_HOME='/srv/it'\\''s a' agent login"
        );
    }
}

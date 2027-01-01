//! What starting an agent has in common for all of them.

use crate::system;
use bc_proto::Failure;
use std::env::split_paths;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

pub type Env = Vec<(OsString, OsString)>;

/// `None` also when it is set to nothing.
pub fn var<'a>(env: &'a [(OsString, OsString)], name: &str) -> Option<&'a OsStr> {
    // Windows has `Path` for what the others call `PATH`.
    let is = |k: &OsStr| k == name || cfg!(windows) && k.eq_ignore_ascii_case(name);
    let mut set = env.iter().filter(|(k, v)| is(k) && !v.is_empty());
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
                // Where npm puts them on Windows.
                "AppData/Roaming/npm",
            ];
            let installers = installers.iter().filter_map(under);
            let mut folders: Vec<PathBuf> = path.chain(installers).collect();
            // mise has a shim for each program that it ever installed. One without a version set only says so and ends.
            folders.sort_by_key(|dir| dir.ends_with("mise/shims"));
            let first = first.iter().filter_map(under);
            let names = system::names(name);
            let all = first.chain(folders.iter().map(|dir| dir.join(name)));
            // Each of them with what the names of programs end with here.
            let all = all.flat_map(|file| {
                let own = file.file_name().and_then(OsStr::to_str).map(system::names);
                let own = own.unwrap_or_else(|| names.clone());
                own.into_iter().map(move |name| file.with_file_name(name))
            });
            all.collect()
        }
    };
    let runs = |p: &&PathBuf| p.metadata().is_ok_and(|file| system::is_program(&file));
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

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use std::fs::{File, Permissions, create_dir_all, set_permissions};
    use std::os::unix::fs::PermissionsExt as _;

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
        // The `PATH` of a desktop session can have the shims, and have them first.
        let path = format!("{person}/.local/share/mise/shims:{person}/none:{person}/bin");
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
        let command =
            |home| system::sign_in("A_HOME", Some(Path::new(home)), person, "agent login");
        assert_eq!(command("/home/me/.a/x"), "A_HOME=~/.a/x agent login");
        assert_eq!(command("/home/me"), "A_HOME=~ agent login");
        assert_eq!(
            command("/srv/it's a"),
            "A_HOME='/srv/it'\\''s a' agent login"
        );
    }
}

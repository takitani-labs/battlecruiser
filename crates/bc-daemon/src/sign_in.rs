//! Signing in to an account with the agent's own command, which opens the browser and waits for the person there.

use crate::core::error;
use crate::hub::Engines;
use crate::system::{self, Other};
use bc_engine::Spec;
use bc_engine::system::{children, words};
use bc_proto::{Account, CallError, ErrorCode, Failure, Reply};
use rustix::process::{Pid, Signal, kill_process};
use std::fs::File;
use std::io::{self, Read as _, Seek as _, SeekFrom};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::{Child, Command};
use tokio::sync::oneshot;
use tokio::time::{sleep, timeout};

/// Nobody comes back to the page after that.
const LONGEST: Duration = Duration::from_secs(20 * 60);
/// From the request to end until it has to.
pub const GRACE: Duration = Duration::from_secs(1);

fn failed(message: impl Into<String>) -> CallError {
    CallError {
        code: ErrorCode::Internal,
        message: message.into(),
    }
}

/// `Gone` when nobody holds the other end of `stop` any more.
pub async fn run(
    engines: Engines,
    account: Account,
    stop: oneshot::Receiver<()>,
) -> Result<Reply, CallError> {
    let started = tokio::task::spawn_blocking(move || start(&engines, account)).await;
    let (mut child, said) = started.unwrap_or_else(|_| Err(error(ErrorCode::Internal)))?;
    let ended = tokio::select! {
        ended = child.wait() => ended,
        _ = stop => {
            end(&mut child).await;
            return Err(error(ErrorCode::Gone));
        }
        () = sleep(LONGEST) => {
            end(&mut child).await;
            return Err(failed("Nobody finished it in the browser."));
        }
    };
    match ended {
        Ok(status) if status.success() => Ok(Reply::Done),
        Ok(status) => {
            Err(failed(last_words(said).unwrap_or_else(|| {
                format!("The program ended with {status}.")
            })))
        }
        Err(error) => Err(failed(error.to_string())),
    }
}

/// With the program and the variables that a session of this account has, so that it can be no other account.
fn start(engines: &Engines, account: Account) -> Result<(Child, File), CallError> {
    let engine = engines.iter().find(|e| e.name() == account.engine);
    let (engine, args) = engine
        .and_then(|engine| Some((engine, engine.sign_in()?)))
        .ok_or_else(|| error(ErrorCode::NotFound))?;
    let person = std::env::var_os("HOME").map(PathBuf::from);
    let session = engine.session(Spec {
        cwd: person.unwrap_or_else(|| "/".into()),
        home: account.home.into(),
        resume: None,
        copy_of: None,
        model: None,
        effort: None,
        ultracode: false,
        first_model: None,
        own_effort: None,
        env: std::env::vars_os().collect(),
    });
    let launch = session
        .map_err(|failure| match failure {
            Failure::NoProgram { path } => failed(format!("There is nothing to run at {path}.")),
            _ => error(ErrorCode::Internal),
        })?
        .launch;
    let spawn = || {
        // A browser that this starts can keep it for as long as it runs. The end of a pipe would never come then, and
        // to write to a closed one would end the browser.
        let said = system::nameless("sign-in")?;
        let child = Command::new(&launch.program)
            .args(args)
            .current_dir(&launch.cwd)
            .env_clear()
            .envs(launch.env.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::null())
            .stdout(said.try_clone()?)
            .stderr(said.try_clone()?)
            .process_group(0)
            .spawn()?;
        io::Result::Ok((child, said))
    };
    spawn().map_err(|error| failed(format!("{}: {error}", launch.program.display())))
}

/// Not the whole group: a browser that it started stays.
async fn end(child: &mut Child) {
    let mut real = None;
    if let Some(pid) = child.id().and_then(|pid| Pid::from_raw(pid as i32)) {
        real = behind_launcher(pid.as_raw_nonzero().get());
        let _ = kill_process(pid, Signal::TERM);
    }
    if timeout(GRACE, child.wait()).await.is_err() {
        let _ = child.kill().await;
    }
    if let Some(real) = real {
        real.signal(libc::SIGTERM);
    }
}

/// A launcher can end without the program that it started, which has the same arguments after its name.
fn behind_launcher(launcher: i32) -> Option<Other> {
    let own = words(launcher)?;
    children(launcher).into_iter().find_map(|child| {
        let found = Other::find(child)?;
        let words = words(child)?;
        (words.len() > 1 && own.ends_with(&words[1..])).then_some(found)
    })
}

fn last_words(mut said: File) -> Option<String> {
    let length = said.metadata().ok()?.len();
    said.seek(SeekFrom::Start(length.saturating_sub(2048)))
        .ok()?;
    let mut end = vec![];
    said.take(2048).read_to_end(&mut end).ok()?;
    last_line(&end)
}

pub(crate) fn last_line(end: &[u8]) -> Option<String> {
    let end = bc_engine::plain_output(&String::from_utf8_lossy(end));
    let line = end.lines().map(str::trim).rfind(|line| !line.is_empty())?;
    Some(line.chars().take(300).collect())
}

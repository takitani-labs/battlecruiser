//! Asks an agent of its own what a message can begin with after a `/`, so that it works before the thread has one.

use crate::brief::{spawn, write_lines};
use crate::hub::Engines;
use bc_engine::{BriefSpec, Lookup, Question};
use bc_proto::{Account, CallError, ErrorCode, Reply, SlashCommand};
use std::io;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt as _, BufReader};
use tokio::time::{Instant, timeout, timeout_at};

// Scrolling through projects must not start a process for each of them at once.
static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

const LONGEST: Duration = Duration::from_secs(20);

pub async fn run(engines: Engines, account: Account, folder: String) -> Result<Reply, CallError> {
    let _slot = SLOTS.try_acquire().map_err(|_| CallError {
        code: ErrorCode::Busy,
        message: "Still loading other command lists. Try again in a moment.".into(),
    })?;
    let agent = account.agent.clone();
    let question = tokio::task::spawn_blocking(move || {
        let engine = engines.iter().find(|e| e.name() == account.engine)?;
        let spec = BriefSpec {
            home: account.home.into(),
            cwd: folder.into(),
            model: None,
            env: std::env::vars_os().collect(),
        };
        engine.commands(spec).transpose()
    });
    let answer = match question.await {
        Ok(None) => return Ok(Reply::Commands(vec![])),
        Ok(Some(Ok(question))) => timeout(LONGEST, ask(question)).await,
        _ => Ok(Err(io::ErrorKind::NotFound.into())),
    };
    match answer {
        Ok(Ok(commands)) => Ok(Reply::Commands(commands)),
        _ => Err(CallError {
            code: ErrorCode::Internal,
            message: format!("{agent} did not say which commands it has."),
        }),
    }
}

async fn ask(mut question: Question) -> io::Result<Vec<SlashCommand>> {
    let (mut child, _tree) = spawn(&question.launch)?;
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(io::ErrorKind::BrokenPipe.into());
    };
    write_lines(&mut stdin, &[question.ask]).await?;
    let mut lines = BufReader::new(stdout);
    let mut line = Vec::new();
    let mut optional = None;
    loop {
        line.clear();
        let next = lines.read_until(b'\n', &mut line);
        let count = match optional {
            Some(end) => match timeout_at(end, next).await {
                Ok(result) => result?,
                Err(_) => return Ok(vec![]),
            },
            None => next.await?,
        };
        if count == 0 {
            return optional
                .map(|_| vec![])
                .ok_or_else(|| io::ErrorKind::UnexpectedEof.into());
        }
        match (question.answer)(&line) {
            Lookup::Ignore => {}
            Lookup::Send(lines) => write_lines(&mut stdin, &lines).await?,
            Lookup::Optional => optional = Some(Instant::now() + Duration::from_secs(2)),
            Lookup::Failed => return Err(io::ErrorKind::InvalidData.into()),
            Lookup::Ready(commands) => {
                drop(stdin);
                let _ = timeout(Duration::from_secs(2), child.wait()).await;
                return Ok(commands);
            }
        }
    }
}

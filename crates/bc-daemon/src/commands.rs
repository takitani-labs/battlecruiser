//! Asks an agent of its own what a message can begin with after a `/`, so that it works before the thread has one.

use crate::brief::{spawn, write_lines};
use crate::hub::Engines;
use bc_engine::{BriefSpec, Question};
use bc_proto::{Account, CallError, ErrorCode, Reply, SlashCommand};
use std::io;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt as _, BufReader};
use tokio::time::timeout;

const LONGEST: Duration = Duration::from_secs(20);

pub async fn run(engines: Engines, account: Account, folder: String) -> Result<Reply, CallError> {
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

async fn ask(question: Question) -> io::Result<Vec<SlashCommand>> {
    let (mut child, _tree) = spawn(&question.launch)?;
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(io::ErrorKind::BrokenPipe.into());
    };
    write_lines(&mut stdin, &[question.ask]).await?;
    let mut lines = BufReader::new(stdout);
    let mut line = Vec::new();
    while lines.read_until(b'\n', &mut line).await? > 0 {
        if let Some(commands) = (question.answer)(&line) {
            // It ends by itself when nobody can ask anything more.
            drop(stdin);
            let _ = timeout(Duration::from_secs(2), child.wait()).await;
            return Ok(commands);
        }
        line.clear();
    }
    Err(io::ErrorKind::UnexpectedEof.into())
}

use super::{
    Agent, Child, ChildStderr, ChildStdin, ChildStdout, Launch, Line, Lines, MAX_LINE, spawn,
};
use crate::{hub, sign_in};
use bc_engine::{Event, Teller, Told};
use bc_proto::Millis;
use std::{cell::Cell, io, process::ExitStatus, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::time::{Instant, sleep_until, timeout_at};

pub(crate) fn start(
    launch: Launch,
    teller: Box<dyn Teller>,
    stop: watch::Receiver<bool>,
) -> io::Result<Told> {
    Ok(Box::new(Reader::new(
        launch,
        teller,
        stop,
        Duration::from_secs(60),
        Duration::from_secs(2),
        MAX_LINE,
    )?))
}

struct Reader {
    rt: Handle,
    child: Child,
    guard: Option<Agent>,
    input: Option<ChildStdin>,
    output: Lines<ChildStdout>,
    error: ChildStderr,
    tail: Vec<u8>,
    teller: Box<dyn Teller>,
    lines: Vec<String>,
    pending: std::vec::IntoIter<(Millis, Event)>,
    stop: watch::Receiver<bool>,
    quiet: Duration,
    grace: Duration,
    until: Option<Instant>,
    done: bool,
}

impl Reader {
    fn new(
        launch: Launch,
        mut teller: Box<dyn Teller>,
        stop: watch::Receiver<bool>,
        quiet: Duration,
        grace: Duration,
        limit: usize,
    ) -> io::Result<Self> {
        let rt = Handle::current();
        let lines = teller.open();
        let mut child = spawn(&launch)
            .map_err(|e| io::Error::other(format!("{}: {e}", launch.program.display())))?;
        let missing = || io::Error::other("The agent has no pipes.");
        let guard = Some(Agent::new(child.id().ok_or_else(missing)? as i32));
        let input = child.stdin.take();
        let output = Lines::new(vec![], child.stdout.take().ok_or_else(missing)?, limit);
        let error = child.stderr.take().ok_or_else(missing)?;
        Ok(Self {
            rt,
            child,
            guard,
            input,
            output,
            error,
            tail: vec![],
            teller,
            lines,
            pending: Default::default(),
            stop,
            quiet,
            grace,
            until: None,
            done: false,
        })
    }

    async fn read(&mut self) -> io::Result<()> {
        let activity = Cell::new(Instant::now());
        let stderr = drain(&mut self.error, &mut self.tail, &activity);
        tokio::pin!(stderr);
        let mut closed = false;
        // Time in which nobody read does not count.
        let over = self.until.is_some();
        let mut deadline = activity.get() + if over { self.grace } else { self.quiet };
        self.until = over.then_some(deadline);
        while self.pending.len() == 0 && !self.done {
            let next = {
                let line = async {
                    if let Some(input) = &mut self.input {
                        for mut line in self.lines.drain(..) {
                            line.push('\n');
                            if let Err(e) = input.write_all(line.as_bytes()).await {
                                if e.kind() != io::ErrorKind::BrokenPipe {
                                    return Err(e);
                                }
                                break;
                            }
                        }
                    }
                    self.output
                        .read(|| activity.set(Instant::now()), true)
                        .await
                };
                tokio::pin!(line);
                loop {
                    tokio::select! {
                        biased;
                        _ = sleep_until(deadline) => {
                            if self.until.is_some() {
                                return Ok(());
                            }
                            deadline = activity.get() + self.quiet;
                            if deadline <= Instant::now() {
                                return Err(io::Error::new(
                                    io::ErrorKind::TimedOut,
                                    format!("The agent said nothing for {} seconds.", self.quiet.as_secs()),
                                ));
                            }
                        }
                        status = self.child.wait(), if self.until.is_none() => {
                            status?;
                            deadline = Instant::now() + self.grace;
                            self.until = Some(deadline);
                        }
                        () = &mut stderr, if !closed => closed = true,
                        result = &mut line => break result?,
                    }
                }
            };

            match next {
                Line::Text => {}
                Line::Oversize(_) => {
                    return Err(io::Error::other(
                        "The agent wrote a line that was too long.",
                    ));
                }
                Line::Eof => return Ok(()),
            }
            let batch = self.teller.line(&self.output.buf, hub::now())?;
            self.lines = batch.lines;
            self.pending = batch.events.into_iter();
            self.done = batch.done;
        }
        Ok(())
    }

    /// Reads what comes next, or how the agent ended without an answer.
    async fn advance(&mut self) -> io::Result<()> {
        self.read().await?;
        if self.done || self.pending.len() > 0 {
            return Ok(());
        }
        let status = match self.end().await {
            Some(status) => status.map(Some),
            None => self.child.try_wait(),
        };
        let why = sign_in::last_line(&self.tail).unwrap_or_else(|| match status {
            Ok(Some(status)) => format!("The agent ended before answering ({status})."),
            Err(e) => e.to_string(),
            Ok(None) => "The agent closed its output before answering.".into(),
        });
        Err(io::Error::other(why))
    }

    /// Nobody asks it for anything more. Nothing if it is still there after some time.
    async fn end(&mut self) -> Option<io::Result<ExitStatus>> {
        if let Some(guard) = &mut self.guard {
            guard.find_commands();
        }
        self.input = None;
        let activity = Cell::new(Instant::now());
        let wait = async {
            let output =
                async { while !matches!(self.output.next().await, Ok(Line::Eof) | Err(_)) {} };
            let (_, _, status) = tokio::join!(
                output,
                drain(&mut self.error, &mut self.tail, &activity),
                self.child.wait()
            );
            status
        };
        let until = self.until.unwrap_or_else(|| Instant::now() + self.grace);
        timeout_at(until, wait).await.ok()
    }

    /// What it still does then can matter to the agent. When somebody stops the daemon, nobody waits for that.
    fn finish(&mut self) {
        let mut stop = self.stop.clone();
        self.rt.clone().block_on(async {
            tokio::select! {
                biased;
                _ = stop.wait_for(|stop| *stop) => {}
                _ = self.end() => {}
            }
        });
    }

    fn reap(&mut self) {
        if self.guard.take().is_some() {
            self.input = None;
            let _ = self.rt.block_on(self.child.wait());
        }
    }
}

async fn drain(stderr: &mut ChildStderr, tail: &mut Vec<u8>, activity: &Cell<Instant>) {
    let mut buf = [0; 8192];
    while let Ok(n) = stderr.read(&mut buf).await {
        if n == 0 {
            break;
        }
        activity.set(Instant::now());
        tail.extend_from_slice(&buf[..n]);
        tail.drain(..tail.len().saturating_sub(2048));
    }
}

impl Iterator for Reader {
    type Item = io::Result<(Millis, Event)>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.pending.len() == 0 && !self.done {
            let mut stop = self.stop.clone();
            let result = self.rt.clone().block_on(async {
                tokio::select! {
                    biased;
                    _ = stop.wait_for(|stop| *stop) => Err(io::ErrorKind::Interrupted.into()),
                    result = self.advance() => result,
                }
            });
            if let Err(error) = result {
                self.reap();
                self.done = true;
                self.pending = Default::default();
                return Some(Err(error));
            }
        }
        self.pending.next().map(Ok)
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        if self.done && self.guard.is_some() {
            self.finish();
        }
        self.reap();
    }
}

#[cfg(test)]
mod tests;

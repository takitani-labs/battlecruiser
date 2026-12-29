//! What a person says, written down by a program of theirs. There is no model in here.
//!
//! Voxtype listens by itself, because it has its model ready. To get a file it would load the model again, which takes
//! seconds. The others get a file, and so does Voxtype when the words come from a phone.

#[cfg(test)]
mod tests;

use crate::core::{Client, Input, Token, error};
use crate::hub;
use crate::sign_in::last_line;
use base64::{Engine as _, prelude::BASE64_STANDARD};
use bc_engine::{Env, find_program};
use bc_proto::{CallError, Dictation, ErrorCode, Reply, SAMPLE_RATE, Scribe};
use futures_util::{FutureExt as _, future::BoxFuture};
use serde_json::Value;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, BufReader, Lines};
use tokio::process::{ChildStdout, Command};
use tokio::runtime::Handle;
use tokio::sync::{Mutex, mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, sleep_until, timeout};

/// Then the microphone goes off by itself, and what was said is written down. Voxtype has a limit of its own.
const LONGEST: Duration = Duration::from_secs(10 * 60);
/// From the last word to the text.
const SLOWEST: Duration = Duration::from_secs(2 * 60);
/// Until the microphone is on.
const START: Duration = Duration::from_secs(5);
/// Superwhisper says nothing by itself.
const AGAIN: Duration = Duration::from_millis(200);
/// A microphone that is on is never this quiet, of 32,768. One that is muted gives zeros, and a model makes words up
/// for them.
const SILENCE: u16 = 16;
const LEVEL_INTERVAL: Duration = Duration::from_millis(80);

type Answer<T> = Result<T, CallError>;
/// `()` ends the recording. When the other end is gone, so is what was said.
type Stop = mpsc::UnboundedReceiver<()>;
type On = Option<oneshot::Sender<Answer<Reply>>>;

fn fault(message: impl Into<String>) -> CallError {
    CallError {
        code: ErrorCode::Internal,
        message: message.into(),
    }
}

fn busy(message: &str) -> CallError {
    CallError {
        code: ErrorCode::Busy,
        message: message.into(),
    }
}

fn said(text: String) -> Reply {
    let translated = None;
    Reply::Heard { text, translated }
}

#[derive(Debug)]
pub enum Wish {
    Listen(Dictation),
    Hear,
    Stop { keep: bool },
    WriteDown(Dictation, String),
    Found(Dictation),
}

struct Listening {
    client: Client,
    /// `None` when it was dropped.
    stop: Option<mpsc::UnboundedSender<()>>,
    heard: Option<oneshot::Receiver<Answer<String>>>,
    task: JoinHandle<()>,
}

pub struct Microphone {
    rt: Handle,
    programs: Programs,
    listening: Option<Listening>,
}

impl Microphone {
    pub fn new(rt: Handle, env: Env, scratch: PathBuf, hub: hub::Sender) -> Self {
        let programs = Programs {
            hub,
            env: env.into(),
            scratch: scratch.into(),
            one: Arc::default(),
        };
        Self {
            rt,
            programs,
            listening: None,
        }
    }

    pub fn call(&mut self, token: Token, wish: Wish) -> BoxFuture<'static, Answer<Reply>> {
        let programs = self.programs.clone();
        match wish {
            Wish::Listen(dictation) => match self.listen(token, dictation) {
                Ok(on) => async { on.await.unwrap_or(Err(error(ErrorCode::Gone))) }.boxed(),
                Err(error) => async { Err(error) }.boxed(),
            },
            Wish::Hear => {
                let heard = self.of(token.0).and_then(|l| l.heard.take());
                async {
                    let gone = Err(error(ErrorCode::Gone));
                    match heard {
                        Some(heard) => heard.await.unwrap_or(gone).map(said),
                        None => gone.map(said),
                    }
                }
                .boxed()
            }
            Wish::Stop { keep } => {
                match self.of(token.0) {
                    Some(Listening {
                        stop: Some(stop), ..
                    }) if keep => drop(stop.send(())),
                    Some(listening) if !keep => listening.stop = None,
                    _ => {}
                }
                async { Ok(Reply::Done) }.boxed()
            }
            Wish::WriteDown(dictation, samples) => async move {
                let scribe = programs.scribe(&dictation)?;
                let samples = BASE64_STANDARD.decode(samples);
                let samples = samples.map_err(|_| fault("This is not a recording."))?;
                let text = programs.write_down(scribe, &dictation.command, samples);
                text.await.and_then(words).map(said)
            }
            .boxed(),
            Wish::Found(dictation) => {
                let found = programs.found();
                async { Ok(Reply::Dictation { dictation, found }) }.boxed()
            }
        }
    }

    fn of(&mut self, client: Client) -> Option<&mut Listening> {
        self.listening.as_mut().filter(|l| l.client == client)
    }

    /// The answer comes when the microphone is on.
    fn listen(
        &mut self,
        token: Token,
        dictation: Dictation,
    ) -> Answer<oneshot::Receiver<Answer<Reply>>> {
        let taken = |l: &Listening| l.stop.is_some() && !l.task.is_finished();
        if self.listening.as_ref().is_some_and(taken) {
            return Err(busy("Another window has the microphone."));
        }
        let programs = self.programs.clone();
        let scribe = programs.scribe(&dictation)?;
        let before = self.leave();
        let (on, is_on) = oneshot::channel();
        let (say, heard) = oneshot::channel();
        let (stop, stopped) = mpsc::unbounded_channel();
        let task = self.rt.spawn(async move {
            if let Some(before) = before {
                let _ = before.await;
            }
            let mut on = Some(on);
            let said = match scribe {
                Scribe::Voxtype => programs.voxtype_listens(&mut on, stopped).await,
                _ => {
                    let command = &dictation.command;
                    programs
                        .listen(token, scribe, command, &mut on, stopped)
                        .await
                }
            };
            let said = said.and_then(words);
            match on {
                // The microphone never was on.
                Some(on) => drop(on.send(said.map(|_| Reply::Done))),
                None => drop(say.send(said)),
            }
        });
        self.listening = Some(Listening {
            client: token.0,
            stop: Some(stop),
            heard: Some(heard),
            task,
        });
        Ok(is_on)
    }

    pub fn gone(&mut self, client: Client) {
        if let Some(listening) = self.of(client) {
            listening.stop = None;
        }
    }

    /// Whoever listens gets `Gone`. The microphone is off when the task ends.
    pub fn leave(&mut self) -> Option<JoinHandle<()>> {
        self.listening.take().map(|l| l.task)
    }
}

fn words(text: String) -> Answer<String> {
    match text.trim() {
        "" => Err(fault("No words were heard.")),
        text => Ok(text.into()),
    }
}

fn amplitude(sample: &[u8; 2]) -> u16 {
    i16::from_le_bytes(*sample).unsigned_abs()
}

fn loudness(bytes: &[u8]) -> u8 {
    let (samples, _) = bytes.as_chunks::<2>();
    let mut peak = 0;
    let mut energy = 0u64;
    for value in samples.iter().map(amplitude) {
        peak = peak.max(value);
        energy += u64::from(value).pow(2);
    }
    if peak < SILENCE {
        return 0;
    }
    let rms = (energy as f64 / samples.len() as f64).sqrt();
    // Seven doublings from room noise (-48 dB) to half scale (-6 dB).
    let fraction = (rms / 128.0).log2() / 7.0;
    1 + (254.0 * fraction.clamp(0.0, 1.0)).round() as u8
}

/// The header says how to read the samples and how many there are.
fn wav(samples: &[u8]) -> Vec<u8> {
    let bytes = samples.len() as u32;
    let mut file = Vec::with_capacity(44 + samples.len());
    file.extend_from_slice(b"RIFF");
    file.extend_from_slice(&(36 + bytes).to_le_bytes());
    file.extend_from_slice(b"WAVEfmt ");
    file.extend_from_slice(&16u32.to_le_bytes());
    // Plain samples, one channel.
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    file.extend_from_slice(&(2 * SAMPLE_RATE).to_le_bytes());
    file.extend_from_slice(&2u16.to_le_bytes());
    file.extend_from_slice(&16u16.to_le_bytes());
    file.extend_from_slice(b"data");
    file.extend_from_slice(&bytes.to_le_bytes());
    file.extend_from_slice(samples);
    file
}

#[derive(Clone)]
struct Programs {
    hub: hub::Sender,
    env: Arc<[(std::ffi::OsString, std::ffi::OsString)]>,
    scratch: Arc<Path>,
    /// A model can fill the memory of a graphics card, so files are written down one after the other.
    one: Arc<Mutex<()>>,
}

impl Programs {
    fn find(&self, name: &str) -> Answer<PathBuf> {
        let found = find_program(name, "", &[], &self.env);
        found.map_err(|_| fault(format!("{name} is not installed.")))
    }

    fn found(&self) -> Vec<Scribe> {
        let known = [
            (Scribe::Voxtype, "voxtype"),
            (Scribe::Superwhisper, "superwhisper"),
        ];
        let known = known.into_iter();
        known
            .filter(|(_, name)| self.find(name).is_ok())
            .map(|(scribe, _)| scribe)
            .collect()
    }

    fn scribe(&self, dictation: &Dictation) -> Answer<Scribe> {
        let chosen = match dictation.scribe {
            Some(Scribe::Command) if dictation.command.trim().is_empty() => None,
            Some(scribe) => Some(scribe),
            None => self.found().first().copied(),
        };
        chosen.ok_or_else(|| CallError {
            code: ErrorCode::NotFound,
            message:
                "Nothing writes down what you say yet. Choose a program in Settings, Dictation."
                    .into(),
        })
    }

    fn command<S: AsRef<OsStr>>(&self, name: &str, args: &[S]) -> Answer<Command> {
        let mut command = Command::new(self.find(name)?);
        command
            .args(args)
            .env_clear()
            .envs(self.env.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::null())
            .kill_on_drop(true);
        Ok(command)
    }

    async fn run<S: AsRef<OsStr>>(&self, name: &str, args: &[S]) -> Answer<String> {
        printed(name, self.command(name, args)?).await
    }

    fn folder(&self) -> Answer<TempDir> {
        let made = tempfile::Builder::new()
            .prefix("said-")
            .tempdir_in(&self.scratch);
        made.map_err(failed)
    }

    async fn voxtype_listens(&self, on: &mut On, stop: Stop) -> Answer<String> {
        let folder = self.folder()?;
        let file = folder.path().join("text");
        let mut follow = self.command("voxtype", &["status", "--follow"])?;
        let mut follow = follow.stdout(Stdio::piped()).spawn().map_err(failed)?;
        let out = follow.stdout.take().ok_or_else(|| fault("No output."))?;
        let mut states = BufReader::new(out).lines();
        match timeout(START, states.next_line()).await {
            Ok(Ok(Some(state))) if state == "idle" => {}
            Ok(Ok(Some(state))) if state != "stopped" => {
                return Err(busy("Voxtype is busy with another recording."));
            }
            _ => {
                let why = "Voxtype is not running. Start it with: voxtype daemon";
                return Err(fault(why));
            }
        }
        let mut to = std::ffi::OsString::from("--file=");
        to.push(&file);
        let start = [OsStr::new("record"), OsStr::new("start"), &to];
        self.run("voxtype", &start).await?;
        let written = self.voxtype_writes(&mut states, on, stop).await;
        if written.is_err() {
            let _ = self.run("voxtype", &["record", "cancel"]).await;
        }
        written?;
        // Without words there is no file.
        Ok(fs::read_to_string(file).unwrap_or_default())
    }

    /// Until the text is on disk. Voxtype can also end the recording by itself, and says nothing then but its state.
    async fn voxtype_writes(
        &self,
        states: &mut Lines<BufReader<ChildStdout>>,
        on: &mut On,
        mut stop: Stop,
    ) -> Answer<()> {
        match timeout(START, states.next_line()).await {
            Ok(Ok(Some(state))) if state != "idle" && state != "stopped" => {}
            _ => {
                let why = "Voxtype did not turn on the microphone. \"voxtype doctor\" can say why.";
                return Err(fault(why));
            }
        }
        if let Some(on) = on.take() {
            let _ = on.send(Ok(Reply::Done));
        }
        let slow = sleep(Duration::MAX);
        tokio::pin!(slow);
        let mut ending = false;
        loop {
            tokio::select! {
                word = stop.recv() => match word {
                    None => return Err(error(ErrorCode::Gone)),
                    Some(()) if ending => {}
                    Some(()) => {
                        ending = true;
                        slow.as_mut().reset(Instant::now() + SLOWEST);
                        self.run("voxtype", &["record", "stop"]).await?;
                    }
                },
                state = states.next_line() => match state {
                    Ok(Some(state)) if state == "idle" => return Ok(()),
                    Ok(Some(state)) if state != "stopped" => {}
                    _ => return Err(fault("Voxtype ended before it wrote anything down.")),
                },
                () = &mut slow, if ending => return Err(too_slow()),
            }
        }
    }

    async fn listen(
        &self,
        token: Token,
        scribe: Scribe,
        command: &str,
        on: &mut On,
        mut stop: Stop,
    ) -> Answer<String> {
        let samples = self.record(token, on, &mut stop).await?;
        let text = self.write_down(scribe, command, samples);
        tokio::pin!(text);
        loop {
            tokio::select! {
                text = &mut text => return text,
                word = stop.recv() => if word.is_none() {
                    return Err(error(ErrorCode::Gone));
                },
            }
        }
    }

    async fn record(&self, token: Token, on: &mut On, stop: &mut Stop) -> Answer<Vec<u8>> {
        let rate = SAMPLE_RATE.to_string();
        let args = ["--raw", "--rate", &rate, "--channels", "1", "--format"];
        let mut recorder = self.command("pw-record", &args)?;
        let recorder = recorder.args(["s16", "-"]);
        let recorder = recorder.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut recorder = recorder.spawn().map_err(failed)?;
        let out = recorder.stdout.take().ok_or_else(|| fault("No output."))?;
        if let Some(samples) = self.read_samples(token, out, on, stop).await? {
            return Ok(samples);
        }
        let ended = recorder.wait_with_output().await.map_err(failed)?;
        let why = last_line(&ended.stderr);
        Err(fault(
            why.unwrap_or_else(|| "pw-record ended by itself.".into()),
        ))
    }

    /// None means the recorder closed its pipe. Its stderr says why.
    async fn read_samples(
        &self,
        token: Token,
        mut out: impl tokio::io::AsyncRead + Unpin,
        on: &mut On,
        stop: &mut Stop,
    ) -> Answer<Option<Vec<u8>>> {
        let mut samples = Vec::with_capacity(4096);
        let begun = Instant::now();
        let mut next = begun;
        let mut metered = 0;
        loop {
            tokio::select! {
                biased;
                word = stop.recv() => {
                    return word.map(|()| Some(samples)).ok_or_else(|| error(ErrorCode::Gone));
                }
                () = sleep_until(begun + START), if on.is_some() => {
                    return Err(fault("The microphone gives no sound. Is one connected?"));
                }
                () = sleep_until(begun + LONGEST) => return Ok(Some(samples)),
                read = out.read_buf(&mut samples) => match read {
                    Ok(0) | Err(_) => return Ok(None),
                    Ok(_) => {
                        if samples.len() >= 2 && let Some(on) = on.take() {
                            let _ = on.send(Ok(Reply::Done));
                        }
                        let now = Instant::now();
                        let end = samples.len() / 2 * 2;
                        if now >= next && end > metered {
                            let level = loudness(&samples[metered..end]);
                            let _ = self.hub.try_send(Input::SoundLevel(token, level).into());
                            metered = end;
                            next = now + LEVEL_INTERVAL;
                        }
                    }
                },
            }
        }
    }

    async fn write_down(
        &self,
        scribe: Scribe,
        command: &str,
        mut samples: Vec<u8>,
    ) -> Answer<String> {
        samples.truncate(samples.len() / 2 * 2);
        if !samples
            .as_chunks::<2>()
            .0
            .iter()
            .map(amplitude)
            .any(|v| v >= SILENCE)
        {
            let why = "There was only silence. The microphone may be muted.";
            return Err(fault(why));
        }
        let _one = self.one.lock().await;
        let folder = self.folder()?;
        let file = folder.path().join("said.wav");
        fs::write(&file, wav(&samples)).map_err(failed)?;
        let file = file.as_os_str();
        let text = async {
            match scribe {
                Scribe::Voxtype => self.voxtype(file).await,
                Scribe::Superwhisper => self.superwhisper(file).await,
                Scribe::Command => {
                    let mut sh = self.command("sh", &["-c", command])?;
                    sh.env("AUDIO", file);
                    printed("The command", sh).await
                }
            }
        };
        timeout(SLOWEST, text).await.unwrap_or(Err(too_slow()))
    }

    async fn voxtype(&self, file: &OsStr) -> Answer<String> {
        let args = [OsStr::new("--quiet"), OsStr::new("transcribe"), file];
        let said = self.run("voxtype", &args).await?;
        // Also when it is to be quiet, it first tells what it does. When nobody speaks, nothing comes after that.
        if !said.starts_with("Loading audio") {
            return Ok(said);
        }
        let text = said.split_once("\n\n");
        Ok(text.map_or(String::new(), |(_, text)| text.into()))
    }

    async fn superwhisper(&self, file: &OsStr) -> Answer<String> {
        let ask = async |args: &[&OsStr]| {
            let said = self.run("superwhisper", args).await?;
            serde_json::from_str::<Value>(&said)
                .map_err(|_| fault("Superwhisper gave an answer that nobody can read."))
        };
        let given = ask(&[OsStr::new("transcribe"), file]).await?;
        let id = given["session_id"].as_i64();
        loop {
            sleep(AGAIN).await;
            let status = ask(&[OsStr::new("status")]).await?;
            let last = &status["last"];
            let now = last["session_id"].as_i64();
            if now == id {
                return match last["error"].as_str() {
                    Some(why) => Err(fault(why)),
                    None => Ok(last["text"].as_str().unwrap_or_default().into()),
                };
            }
            if now > id {
                return Err(fault("Superwhisper went on to another recording."));
            }
        }
    }
}

fn failed(error: io::Error) -> CallError {
    fault(error.to_string())
}

fn too_slow() -> CallError {
    fault("Writing it down took too long.")
}

/// What it says, or why it failed. Superwhisper tells that in JSON.
async fn printed(name: &str, mut command: Command) -> Answer<String> {
    let out = command.output().await.map_err(failed)?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let why = last_line(&out.stderr).or_else(|| last_line(&out.stdout));
    let why = why.map(|why| match serde_json::from_str::<Value>(&why) {
        Ok(Value::Object(told)) => match told.get("error") {
            Some(Value::String(error)) => error.clone(),
            _ => why,
        },
        _ => why,
    });
    let why = why.unwrap_or_else(|| format!("{name} ended with {}.", out.status));
    Err(fault(why))
}

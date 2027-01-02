//! `battlecruiserd agents`: how the agent of one thread opens others and talks to them. It is a client like the window.

use anyhow::{Context as _, Result, bail, ensure};
use bc_proto::home::{self, THREAD_VAR};
use bc_proto::{
    Account, AccountId, Answer, Approach, AskId, Call, ClientMsg, Config, Lineup, PROTO, Prompt,
    RequestId, Seat, SkillSetup, Thread, ThreadId, encode, slug,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{self, BufRead as _, BufReader, Read as _, Write as _};
use std::path::Path;

const GUIDE: &str = include_str!("agents.md");

pub fn main(args: &[OsString]) -> Result<()> {
    let args: Vec<_> = args.iter().map(|arg| arg.to_string_lossy()).collect();
    let args: Vec<_> = args.iter().map(|arg| &**arg).collect();
    let said = match args.as_slice() {
        [] | ["help" | "--help" | "-h"] => GUIDE.to_owned(),
        [command, rest @ ..] => {
            let (_, socket) = crate::paths()?;
            let options = Options::read(rest)?;
            let own = std::env::var(THREAD_VAR)
                .ok()
                .and_then(|id| id.parse().ok());
            let own = own.context("This works only for the agent of a Battlecruiser thread")?;
            let mut daemon = Daemon::connect(&socket, own)?;
            let mut said = match *command {
                "skill" => daemon.skill(options.words)?,
                _ => daemon.run(command, options)?.to_string(),
            };
            said.push('\n');
            said
        }
    };
    io::stdout().write_all(said.as_bytes())?;
    Ok(())
}

#[derive(Default, Debug, PartialEq)]
struct Options<'a> {
    model: Option<String>,
    effort: Option<String>,
    except: Vec<i64>,
    wait: bool,
    words: &'a [&'a str],
}

impl<'a> Options<'a> {
    /// A prompt can begin with a dash, so they end where the first other word is.
    fn read(mut args: &'a [&'a str]) -> Result<Self> {
        let mut options = Self::default();
        loop {
            args = match args {
                ["--wait", rest @ ..] => {
                    options.wait = true;
                    rest
                }
                ["--model", model, rest @ ..] => {
                    options.model = Some((*model).into());
                    rest
                }
                ["--effort", effort, rest @ ..] => {
                    options.effort = Some((*effort).into());
                    rest
                }
                ["--except", id, rest @ ..] => {
                    let id = id.parse().context("That is no id of an account")?;
                    options.except.push(id);
                    rest
                }
                [unknown, ..] if unknown.starts_with("--") => bail!("Unknown option {unknown}"),
                words => {
                    options.words = words;
                    return Ok(options);
                }
            }
        }
    }
}

struct Daemon {
    stream: BufReader<home::Stream>,
    own: i64,
    calls: u64,
    accounts: Value,
    skills: Vec<SkillSetup>,
    threads: BTreeMap<i64, Value>,
}

/// An agent may have reported a more restrictive mode than the default saved in SQLite.
#[cfg(unix)]
pub(crate) fn check_access(socket: &Path, id: ThreadId) -> Result<()> {
    let mut daemon = Daemon::hello(socket, id.0)?;
    let view = daemon.open(id.0)?;
    let live: bc_proto::Live = serde_json::from_value(view["live"].clone())?;
    ensure!(
        live.mode.is_none_or(|mode| mode.full),
        "The running agent reported restricted permissions"
    );
    Ok(())
}

impl Daemon {
    fn hello(socket: &Path, own: i64) -> Result<Self> {
        let stream = home::connect(socket).context("Can't reach the daemon")?;
        let mut daemon = Self {
            stream: BufReader::new(stream),
            own,
            calls: 0,
            accounts: Value::Null,
            skills: vec![],
            threads: BTreeMap::new(),
        };
        daemon.send(&ClientMsg::Hello {
            proto: PROTO,
            build: String::new(),
        })?;
        ensure!(
            daemon.next()?.get("welcome").is_some(),
            "Another build of the daemon runs. The person has to reload Battlecruiser"
        );
        Ok(daemon)
    }

    fn connect(socket: &Path, own: i64) -> Result<Self> {
        let mut daemon = Self::hello(socket, own)?;
        let mut shell = daemon.call(Call::Watch)?["shell"].take();
        let is_off = |off: &Value| {
            off.as_array()
                .is_some_and(|off| off.contains(&json!("agents")))
        };
        ensure!(
            !is_off(&shell["off"]),
            "The person turned this off in the settings of Battlecruiser"
        );
        daemon.accounts = shell["accounts"].take();
        daemon.skills = serde_json::from_value(shell["skills"].take())?;
        if let Value::Array(threads) = shell["threads"].take() {
            threads.into_iter().for_each(|thread| daemon.know(thread));
        }
        ensure!(
            daemon
                .threads
                .get(&own)
                .is_some_and(|t| t["closed"].is_null()),
            "The calling thread is no longer open"
        );
        Ok(daemon)
    }

    fn send(&mut self, message: &ClientMsg) -> Result<()> {
        Ok(self.stream.get_mut().write_all(&encode(message))?)
    }

    fn know(&mut self, thread: Value) {
        if let Some(id) = thread["id"].as_i64() {
            self.threads.insert(id, thread);
        }
    }

    fn next(&mut self) -> Result<Value> {
        let mut line = vec![];
        self.stream.read_until(b'\n', &mut line)?;
        ensure!(
            !line.is_empty(),
            "The daemon ended the connection. The threads go on: run this again with wait"
        );
        let mut message: Value = serde_json::from_slice(&line)?;
        if let Some(thread) = message.get_mut("thread") {
            let thread = thread.take();
            self.know(thread);
        }
        Ok(message)
    }

    fn call(&mut self, call: Call) -> Result<Value> {
        self.calls += 1;
        let id = self.calls;
        self.send(&ClientMsg::Call { id, call })?;
        loop {
            let mut message = self.next()?;
            let Some(reply) = message.get_mut("reply").filter(|r| r["id"] == id) else {
                continue;
            };
            let result = &mut reply["result"];
            if let Some(error) = result.get("Err") {
                bail!(
                    "{}",
                    error["message"].as_str().unwrap_or("The daemon refused")
                );
            }
            return Ok(result["Ok"].take());
        }
    }

    fn run(&mut self, command: &str, options: Options) -> Result<Value> {
        match (command, options.words) {
            ("accounts", []) => Ok(self.used().map(shown).collect()),
            ("list", []) => {
                let project =
                    &self.threads.get(&self.own).context("This thread is gone")?["project"];
                let threads = self.threads.values();
                let open = threads.filter(|t| t["closed"].is_null() && t["project"] == *project);
                Ok(open.map(|t| self.about(t)).collect())
            }
            ("start", [who, prompt @ ..]) => {
                let (account, model, effort) = match self.stage(who, &options.except)? {
                    Some((account, seat)) => (account, seat.model, seat.effort),
                    None => (self.account(who)?, None, None),
                };
                let config = Config {
                    account,
                    model: options.model.or(model),
                    effort: options.effort.or(effort),
                    teleport: None,
                    ultracode: false,
                    mode: None,
                };
                let call = Call::StartFor {
                    request: RequestId::new_v4(),
                    by: ThreadId(self.own),
                    config,
                    prompt: self.prompt(prompt)?,
                };
                let id = self.call(call)?["thread"].as_i64();
                self.sent(
                    id.context("The daemon opened no thread")?,
                    options.wait,
                    None,
                )
            }
            ("prompt", [thread, prompt @ ..]) => {
                let id = self.thread(thread)?;
                let account = self.threads[&id]["config"]["account"].as_i64();
                let request = RequestId::new_v4();
                let call = Call::Send {
                    by: Some(ThreadId(self.own)),
                    request,
                    thread: ThreadId(id),
                    account: AccountId(account.context("The thread has no account")?),
                    was: Prompt::default(),
                    prompt: self.prompt(prompt)?,
                };
                self.call(call)?;
                self.sent(id, options.wait, Some(request))
            }
            ("answer", [thread, ask, words @ ..]) => {
                let id = self.thread(thread)?;
                let answer = match words {
                    [] => bail!("There is no answer"),
                    ["allow"] => Answer::Allow,
                    ["deny"] => Answer::Deny,
                    words => Answer::Choices(words.iter().map(|w| vec![(*w).into()]).collect()),
                };
                self.call(Call::AnswerFor {
                    by: ThreadId(self.own),
                    thread: ThreadId(id),
                    ask: AskId(ask.parse().context("That is no id of an ask")?),
                    answer,
                })?;
                self.sent(id, options.wait, None)
            }
            ("wait", [thread]) => {
                let id = self.thread(thread)?;
                self.sent(id, true, None)
            }
            ("read", [thread]) => {
                let id = self.thread(thread)?;
                let transcript = self.open(id)?;
                Ok(self.answer(id, &transcript))
            }
            ("stop", [thread]) => {
                let thread = ThreadId(self.thread(thread)?);
                self.call(Call::Stop {
                    thread,
                    force: false,
                })
            }
            ("close", [thread]) => {
                let thread = ThreadId(self.thread(thread)?);
                self.call(Call::CloseThread {
                    thread,
                    stop: false,
                })
            }
            _ => bail!(
                "Unknown command or wrong arguments. Run agents without any to see how they go"
            ),
        }
    }

    /// The skill and the line-up that somebody named, or else those of this thread.
    fn lineup(&self, skill: &str, lineup: &str) -> Result<(&SkillSetup, &Lineup)> {
        let on = self.skills.iter().filter(|s| s.on);
        let setup = on.clone().find(|s| s.skill.id() == skill);
        let setup = setup.with_context(|| {
            let known: Vec<_> = on.map(|s| s.skill.id()).collect();
            format!("The skill {skill} is not switched on in Battlecruiser. On are: {known:?}")
        })?;
        let found = if lineup.is_empty() {
            let own = &self.threads.get(&self.own).context("This thread is gone")?["approach"];
            match serde_json::from_value(own.clone()) {
                Ok(Approach::With(of, id)) if of == setup.skill => setup.lineup(id),
                _ => setup.lineups.first(),
            }
        } else {
            setup.named(lineup)
        };
        let found = found.with_context(|| {
            let known: Vec<_> = setup.lineups.iter().map(|l| slug(&l.name)).collect();
            format!("There is no line-up {lineup}. There are: {known:?}")
        })?;
        Ok((setup, found))
    }

    fn skill(&self, words: &[&str]) -> Result<String> {
        let (skill, lineup) = match words {
            [skill, lineup @ ..] => (*skill, lineup.join(" ")),
            [] => bail!("Which skill? Run agents without any words to see how this goes"),
        };
        let accounts: Vec<Account> = serde_json::from_value(self.accounts.clone())?;
        let (setup, lineup) = self.lineup(skill, &lineup)?;
        Ok(setup.guide(lineup, &accounts))
    }

    /// Who does `skill:line-up:stage` now.
    fn stage(&self, name: &str, except: &[i64]) -> Result<Option<(AccountId, Seat)>> {
        let parts: Vec<_> = name.split(':').collect();
        let (skill, lineup, stage) = match parts[..] {
            [skill, lineup, stage] => (skill, lineup, stage),
            [skill, stage] => (skill, "", stage),
            _ => return Ok(None),
        };
        if !self.skills.iter().any(|s| s.skill.id() == skill) {
            return Ok(None);
        }
        let (_, lineup) = self.lineup(skill, lineup)?;
        let seat = lineup.seats.get(stage).with_context(|| {
            let known: Vec<_> = lineup.seats.keys().collect();
            format!("{} has no stage {stage}. It has: {known:?}", lineup.name)
        })?;
        let accounts: Vec<Account> = serde_json::from_value(self.accounts.clone())?;
        let threads = self.threads.values().cloned();
        let threads: Vec<Thread> = threads
            .filter_map(|thread| serde_json::from_value(thread).ok())
            .collect();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_millis() as i64;
        let who = seat.who(&accounts);
        let turns = seat.turns(&accounts, &threads, now);
        ensure!(
            !turns.is_empty(),
            "No account in use has {who}. The person can change {stage} of {} in the settings of Battlecruiser, under Skills",
            lineup.name
        );
        let mut turns = turns.into_iter().filter(|a| !except.contains(&a.id.0));
        let next = turns
            .next()
            .with_context(|| format!("No other account has {who}"))?;
        if let Some(until) = next.limited_until.filter(|until| *until > now) {
            bail!(
                "Every account for {who} is at its limit. The first one is free again in {} minutes",
                (until - now) / 60_000 + 1
            );
        }
        Ok(Some((next.id, seat.clone())))
    }

    fn used(&self) -> impl Iterator<Item = &Value> {
        let accounts = self.accounts.as_array().into_iter().flatten();
        accounts.filter(|a| a["used"] == true && a["present"] == true)
    }

    /// Of several that an agent has, the first that is not at its limit.
    fn account(&self, wanted: &str) -> Result<AccountId> {
        let is = |value: &Value| {
            let word = value
                .as_str()
                .is_some_and(|word| word.eq_ignore_ascii_case(wanted));
            word || value.as_i64().is_some_and(|id| id.to_string() == wanted)
        };
        let exact = self.used().find(|a| is(&a["id"]) || is(&a["name"]));
        let of_agent = || {
            let all = self.used().filter(|a| is(&a["engine"]) || is(&a["agent"]));
            all.min_by_key(|a| !a["limited_until"].is_null())
        };
        let id = exact.or_else(of_agent).and_then(|a| a["id"].as_i64());
        let id = id.with_context(|| {
            let known: Value = self.used().map(shown).collect();
            format!("There is no account {wanted}. These are in use: {known}")
        })?;
        Ok(AccountId(id))
    }

    fn thread(&self, id: &str) -> Result<i64> {
        let known = id.parse().ok().filter(|id| self.threads.contains_key(id));
        let id = known.with_context(|| format!("There is no thread {id}"))?;
        ensure!(id != self.own, "That is your own thread");
        let target = &self.threads[&id];
        ensure!(
            target["project"] == self.threads[&self.own]["project"],
            "That thread is in another project"
        );
        ensure!(target["closed"].is_null(), "That thread is closed");
        Ok(id)
    }

    /// The other agent, and the person who reads its thread, can tell who wrote it.
    fn prompt(&self, words: &[&str]) -> Result<Prompt> {
        let mut text = words.join(" ");
        if text == "-" {
            text.clear();
            io::stdin().read_to_string(&mut text)?;
        }
        let text = text.trim();
        ensure!(!text.is_empty(), "There is no prompt");
        let own = self.threads.get(&self.own);
        let title = own.and_then(|t| t["title"].as_str()).unwrap_or_default();
        Ok(format!("{text}\n\n(Sent by the agent of the thread \"{title}\")").into())
    }

    fn sent(&mut self, id: i64, wait: bool, request: Option<RequestId>) -> Result<Value> {
        let thread = self
            .threads
            .get(&id)
            .context("The thread did not appear in the sidebar")?;
        if !wait {
            return Ok(self.about(thread));
        }
        let request = request.map(|id| id.to_string());
        loop {
            while self.threads[&id]["state"] == "working" {
                self.next()?;
            }
            // A message that came at the very end of a turn begins the next one.
            let transcript = self.open(id)?;
            let mut pending = transcript["live"]["pending"]
                .as_array()
                .into_iter()
                .flatten();
            if let Some(request) = &request
                && pending
                    .clone()
                    .any(|p| p["request"] == *request && p["state"] != "waiting")
            {
                bail!("The agent did not confirm receipt. Check the thread before sending again.");
            }
            let waits = pending.any(|p| p["state"] == "waiting");
            if self.threads[&id]["state"] == "working" {
                continue;
            }
            let asks = ["approval", "question"]
                .contains(&self.threads[&id]["state"].as_str().unwrap_or_default());
            if !waits || asks {
                return Ok(self.answer(id, &transcript));
            }
            self.next()?;
        }
    }

    fn open(&mut self, id: i64) -> Result<Value> {
        let call = Call::Open {
            thread: ThreadId(id),
        };
        Ok(self.call(call)?["opened"].take())
    }

    fn about(&self, thread: &Value) -> Value {
        let account = &thread["config"]["account"];
        let mut accounts = self.accounts.as_array().into_iter().flatten();
        let account = accounts.find(|a| a["id"] == *account);
        json!({
            "thread": thread["id"],
            "title": thread["title"],
            "agent": account.map(|a| &a["agent"]),
            "account": account.map(|a| &a["name"]),
            "account_id": thread["config"]["account"],
            "model": thread["config"]["model"],
            "effort": thread["config"]["effort"],
            "state": thread["state"],
        })
    }

    fn answer(&self, id: i64, transcript: &Value) -> Value {
        let mut about = self.about(&self.threads[&id]);
        let asks = &transcript["live"]["asks"];
        if asks.as_array().is_some_and(|asks| !asks.is_empty()) {
            about["asks"] = asks.clone();
        }
        about["answer"] = last_words(&transcript["page"]).into();
        let turn = transcript["page"]["turns"]
            .as_array()
            .and_then(|t| t.last());
        if let Some(end) = turn.map(|turn| &turn["end"]).filter(|end| !end.is_null()) {
            about["outcome"] = end["outcome"].clone();
        }
        about
    }
}

fn shown(account: &Value) -> Value {
    let models = account["models"].as_array().into_iter().flatten();
    json!({
        "id": account["id"],
        "name": account["name"],
        "agent": account["agent"],
        "engine": account["engine"],
        "models": models.map(|m| &m["id"]).collect::<Vec<_>>(),
        "limited_until": account["limited_until"],
    })
}

/// What the agent said in its last turn after everything it did there.
fn last_words(page: &Value) -> String {
    let turn = page["turns"].as_array().and_then(|turns| turns.last());
    let turn = turn.map_or(&Value::Null, |turn| &turn["id"]);
    let mut words = vec![];
    let items = page["items"].as_array().into_iter().flatten();
    for item in items.filter(|item| item["turn"] == *turn) {
        let content = &item["content"];
        if let Some(text) = content["text"].as_str() {
            words.push(text);
        } else if content.get("tool").or(content.get("user")).is_some() {
            words.clear();
        }
    }
    words.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_end_at_the_first_word() {
        let args = [
            "--wait",
            "--model",
            "m",
            "codex",
            "--wait",
            "is a word here",
        ];
        let options = Options::read(&args).unwrap();
        let expected = Options {
            model: Some("m".into()),
            effort: None,
            except: vec![],
            wait: true,
            words: &args[3..],
        };
        assert_eq!(options, expected);
        assert!(Options::read(&["--mode", "x"]).is_err());
    }

    #[test]
    fn the_answer_is_what_was_said_after_the_last_call() {
        let item = |turn, content| json!({"turn": turn, "content": content});
        let page = json!({"turns": [{"id": 1}, {"id": 2}], "items": [
            item(1, json!({"text": "old"})),
            item(2, json!({"user": {"text": "q"}})),
            item(2, json!({"text": "I will look."})),
            item(2, json!({"tool": {}})),
            item(2, json!({"thinking": "hm"})),
            item(2, json!({"text": "One."})),
            item(2, json!({"text": "Two."})),
        ]});
        assert_eq!(last_words(&page), "One.\n\nTwo.");
        assert_eq!(last_words(&json!({"turns": [], "items": []})), "");
    }
}

//! `battlecruiserd links`: add, list or sync links in the daemon's inbox from the command line.

use anyhow::{Context as _, Result, bail, ensure};
use bc_proto::{Call, ClientMsg, LinkSource, PROTO, encode, home};
use serde_json::Value;
use std::ffi::OsString;
use std::io::{self, BufRead as _, BufReader, Write as _};
use std::path::Path;

const HELP: &str = "Usage: battlecruiserd links <add|list|sync>

  add <url> [--note <text>] [--title <text>]  Save a link to the inbox
  list [--archived] [--json]                  List saved links
  sync                                        Sync bookmarks using the configured source";

pub fn main(args: &[OsString]) -> Result<()> {
    let args: Vec<_> = args.iter().map(|a| a.to_string_lossy()).collect();
    let args: Vec<&str> = args.iter().map(|s| &**s).collect();
    match args.as_slice() {
        [] | ["help" | "--help" | "-h"] => {
            writeln!(io::stdout(), "{HELP}")?;
            return Ok(());
        }
        [cmd, rest @ ..] => {
            let (_, socket) = crate::paths()?;
            let mut client = Client::connect(&socket)?;
            match *cmd {
                "add" => {
                    let mut url = None;
                    let mut note = None;
                    let mut title = None;
                    let mut i = 0;
                    while i < rest.len() {
                        match rest[i] {
                            "--note" => {
                                i += 1;
                                note = Some(
                                    rest.get(i).context("--note requires a value")?.to_string(),
                                );
                            }
                            "--title" => {
                                i += 1;
                                title = Some(
                                    rest.get(i).context("--title requires a value")?.to_string(),
                                );
                            }
                            other if other.starts_with("--") => bail!("Unknown option {other}"),
                            other if url.is_none() => url = Some(other.to_owned()),
                            other => bail!("Unexpected argument {other}"),
                        }
                        i += 1;
                    }
                    let url = url.context("Usage: battlecruiserd links add <url> [--note ...]")?;
                    let saved = client.call(Call::SaveLink {
                        url,
                        title,
                        note,
                        source: LinkSource::Manual,
                        project: None,
                    })?;
                    let id = saved["link"]["id"].as_i64().unwrap_or(0);
                    let saved_url = saved["link"]["url"].as_str().unwrap_or("");
                    writeln!(io::stdout(), "Saved link #{id}: {saved_url}")?;
                }
                "list" => {
                    let mut show_archived = false;
                    let mut as_json = false;
                    for arg in rest {
                        match *arg {
                            "--archived" => show_archived = true,
                            "--json" => as_json = true,
                            other => bail!("Unknown option {other}"),
                        }
                    }
                    let reply = client.call(Call::Links)?;
                    let list = reply["links"]["list"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default();
                    let filtered: Vec<_> = list
                        .into_iter()
                        .filter(|item| {
                            show_archived || !item["archived"].as_bool().unwrap_or(false)
                        })
                        .collect();
                    if as_json {
                        writeln!(io::stdout(), "{}", serde_json::to_string_pretty(&filtered)?)?;
                    } else {
                        for item in filtered {
                            let id = item["id"].as_i64().unwrap_or(0);
                            let title = item["title"].as_str().unwrap_or("");
                            let url = item["url"].as_str().unwrap_or("");
                            let label = if title.is_empty() { url } else { title };
                            writeln!(io::stdout(), "#{id}  {label}  ({url})")?;
                        }
                    }
                }
                "sync" => {
                    ensure!(rest.is_empty(), "Usage: battlecruiserd links sync");
                    client.call(Call::SyncLinks)?;
                    writeln!(io::stdout(), "Bookmark sync started.")?;
                }
                other => bail!("Unknown subcommand {other}\n\n{HELP}"),
            }
        }
    }
    Ok(())
}

struct Client {
    stream: BufReader<home::Stream>,
    calls: u64,
}

impl Client {
    fn connect(socket: &Path) -> Result<Self> {
        let stream = home::connect(socket).context("Can't reach the daemon")?;
        let mut client = Self {
            stream: BufReader::new(stream),
            calls: 0,
        };
        client.send(&ClientMsg::Hello {
            proto: PROTO,
            build: String::new(),
        })?;
        ensure!(
            client.next()?.get("welcome").is_some(),
            "Another build of the daemon runs. Reload Battlecruiser first."
        );
        Ok(client)
    }

    fn send(&mut self, msg: &ClientMsg) -> Result<()> {
        self.stream.get_mut().write_all(&encode(msg))?;
        Ok(())
    }

    fn next(&mut self) -> Result<Value> {
        let mut line = String::new();
        let n = self.stream.read_line(&mut line)?;
        ensure!(n > 0, "The daemon closed the connection");
        Ok(serde_json::from_str(&line)?)
    }

    fn call(&mut self, call: Call) -> Result<Value> {
        self.calls += 1;
        let id = self.calls;
        self.send(&ClientMsg::Call { id, call })?;
        loop {
            let mut msg = self.next()?;
            let Some(reply) = msg.get_mut("reply") else {
                continue;
            };
            if reply["id"].as_u64() != Some(id) {
                continue;
            }
            if let Some(err) = reply["result"].get("Err") {
                let message = err["message"].as_str().unwrap_or("Request failed");
                bail!("{message}");
            }
            return Ok(reply["result"]["Ok"].take());
        }
    }
}

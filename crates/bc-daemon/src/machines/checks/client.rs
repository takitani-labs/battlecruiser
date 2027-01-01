use super::{
    Entry, MAX_HEADER, Probe, Reading, Request, allowed, code, decode, encode, files, snapshot,
};
use crate::worktree::{Git, make};
use anyhow::{Context as _, Result, bail, ensure};
use bc_proto::machines::{Host, Load, Machines, Preference};
use bc_proto::{Call, ClientMsg, PROTO, ServerMsg, ThreadId, home};
use futures_util::{StreamExt as _, stream};
use serde::{Serialize, de::DeserializeOwned};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write as _};
use std::os::fd::AsFd as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::time::{Instant, timeout, timeout_at};

const FRESH: Duration = Duration::from_secs(5);
const PROBE_WAIT: Duration = Duration::from_secs(4);

struct Connection {
    machine: String,
    ssh: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Connection {
    fn open(host: &Host, probe: bool) -> Result<Self> {
        let mut ssh = Command::new("ssh")
            .args([
                "-T",
                "-o",
                "BatchMode=yes",
                "-o",
                "ConnectTimeout=10",
                "-o",
                "StrictHostKeyChecking=yes",
                "-o",
                "ForwardAgent=no",
                "-o",
                "ControlMaster=no",
                "-o",
                "ControlPath=none",
                "-o",
                "ForkAfterAuthentication=no",
                "-o",
                "ClearAllForwardings=yes",
                "--",
                &host.ssh,
                if probe {
                    "battlecruiserd receive-check --probe"
                } else {
                    "battlecruiserd receive-check"
                },
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .context("Cannot start SSH")?;
        let input = ssh.stdin.take().context("Missing SSH stdin")?;
        let output = BufReader::new(ssh.stdout.take().context("Missing SSH stdout")?);
        Ok(Self {
            machine: host.name.clone(),
            ssh,
            input,
            output,
        })
    }

    async fn ask<T: DeserializeOwned>(&mut self, value: &impl Serialize, limit: u64) -> Result<T> {
        let mut bytes = encode(value)?;
        self.input.write_all(&bytes).await?;
        bytes.clear();
        (&mut self.output)
            .take(limit)
            .read_until(b'\n', &mut bytes)
            .await?;
        decode(bytes)
    }

    async fn probe(&mut self, probe: &Probe, deadline: Instant) -> Result<Load> {
        match timeout_at(deadline, self.ask(probe, 1024))
            .await
            .context("SSH check timed out.")?
            .context("No load reading. Check SSH and update battlecruiserd.")?
        {
            Reading::Load(load) => Ok(load),
            Reading::Missing => bail!("command unavailable"),
            Reading::Docker(error) => bail!(error.message()),
        }
    }

    async fn run(
        mut self,
        root: &Path,
        request: &Request,
        caller: Option<(PathBuf, ThreadId)>,
    ) -> Result<i32> {
        let wanted: BTreeSet<String> = self.ask(request, MAX_HEADER).await?;
        if let Some((socket, thread)) = caller {
            // The runtime ends with this command, closing the reporting socket even on failure.
            tokio::spawn(report(socket, thread, self.machine));
        }
        for name in wanted {
            let entry = request
                .files
                .get(&name)
                .context("Unexpected file request")?;
            let (data, exec) = files::read(root, &name)?.context("File disappeared during sync")?;
            ensure!(
                *entry == Entry::new(&data, exec),
                "File changed during sync: {name:?}"
            );
            self.input.write_all(&data).await?;
        }
        // EOF cancels the remote process group. Keep stdin open while streaming the command's output.
        let mut stdout = File::from(io::stdout().as_fd().try_clone_to_owned()?);
        let mut buffer = [0; 32768];
        loop {
            let n = self.output.read(&mut buffer).await?;
            if n == 0 {
                break;
            }
            stdout.write_all(&buffer[..n])?;
        }
        drop(self.input);
        Ok(code(self.ssh.wait().await?))
    }
}

// A handover drops client sockets. Only the notice can be sent again, never the command.
async fn report(socket: PathBuf, thread: ThreadId, machine: String) -> io::Result<()> {
    let hello = bc_proto::encode(&ClientMsg::Hello {
        proto: PROTO,
        build: String::new(),
    });
    let notice = bc_proto::encode(&ClientMsg::Call {
        id: 1,
        call: Call::CheckOn { thread, machine },
    });
    loop {
        let mut stream = BufReader::new(tokio::net::UnixStream::connect(&socket).await?);
        stream.get_mut().write_all(&hello).await?;
        let mut line = String::new();
        stream.read_line(&mut line).await?;
        if !matches!(
            serde_json::from_str::<ServerMsg>(&line),
            Ok(ServerMsg::Welcome { .. })
        ) {
            return Ok(());
        }
        stream.get_mut().write_all(&notice).await?;
        tokio::io::copy(&mut stream, &mut tokio::io::sink()).await?;
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

pub(super) struct Candidates<'a> {
    local: Preference,
    pub(super) hosts: Vec<(&'a Host, Preference)>,
    project: &'a str,
}

pub(super) fn mapped<'a>(machines: &'a Machines, path: &Path) -> Option<Candidates<'a>> {
    let key = machines
        .hosts
        .iter()
        .flat_map(|h| h.projects.keys())
        .find(|key| Path::new(key) == path)?;
    let hosts = machines
        .hosts
        .iter()
        .enumerate()
        .filter_map(|(i, host)| {
            let preference = machines.preference(i + 1, Some(key));
            (host.enabled && host.projects.contains_key(key) && preference != Preference::Manual)
                .then_some((host, preference))
        })
        .collect();
    Some(Candidates {
        project: key,
        local: machines.preference(0, Some(key)),
        hosts,
    })
}

fn candidates<'a>(machines: &'a Machines, root: &Path) -> Result<Candidates<'a>> {
    let found = if let Some(here) = mapped(machines, root) {
        Some(here)
    } else {
        let repository = make::repository(&Git::new(), root).map_err(anyhow::Error::msg)?;
        mapped(machines, &repository)
    };
    found.filter(|c| !c.hosts.is_empty()).context(
        "No automatic destination for this project. Map it to an enabled machine in Settings > Machines and choose a preference other than Manual."
    )
}

fn program(request: &Request) -> Result<Option<String>> {
    let name = request.args.first().context("Missing command")?;
    let path = Path::new(name);
    if !name.contains('/') || path.is_absolute() {
        return Ok(Some(name.clone()));
    }
    // A relative executable will arrive with the working files.
    let script = path.strip_prefix(".").unwrap_or(path);
    ensure!(
        request
            .files
            .iter()
            .any(|(file, entry)| entry.executable && Path::new(file) == script),
        "Relative command must be an executable file in the working copy"
    );
    Ok(None)
}

pub(in crate::machines) fn test_docker(name: &str) -> Result<()> {
    let machines = Machines::read(&home::home().context("Missing Battlecruiser home")?)?;
    let host = machines
        .hosts
        .iter()
        .find(|h| h.enabled && h.name == name)
        .context("Choose an enabled machine.")?;
    tokio::runtime::Handle::current().block_on(async {
        let mut connection = Connection::open(host, true)?;
        let probe = Probe {
            proto: PROTO,
            program: None,
            docker: true,
        };
        connection
            .probe(&probe, Instant::now() + Duration::from_secs(12))
            .await?;
        Ok(())
    })
}

async fn sample(
    (host, preference): (&Host, Preference),
    probe: &Probe,
    deadline: Instant,
) -> Result<(f64, Connection)> {
    ensure!(Instant::now() < deadline, "timed out");
    let mut connection = Connection::open(host, true)?;
    let score = connection
        .probe(probe, deadline)
        .await?
        .score(preference)
        .context("insufficient CPU or memory")?;
    Ok((score, connection))
}

async fn choose(
    candidates: Candidates<'_>,
    compare_local: bool,
    docker: bool,
    request: &Request,
) -> Result<Option<Connection>> {
    let Candidates {
        local,
        mut hosts,
        project,
    } = candidates;
    if docker {
        hosts.retain(|(host, _)| host.docker_for(project));
    }
    let probe = &Probe {
        proto: request.proto,
        program: program(request)?,
        docker,
    };
    let here = (compare_local
        && local != Preference::Manual
        && probe.program.as_deref().is_none_or(super::installed))
    .then(|| {
        tokio::task::spawn_blocking(move || {
            if docker {
                super::docker_ready()?;
            }
            Ok::<_, super::DockerError>(
                super::load::sample()
                    .ok()
                    .and_then(|load| load.score(local))
                    .unwrap_or(0.),
            )
        })
    });
    let deadline = Instant::now() + PROBE_WAIT;
    let mut samples = stream::iter(hosts.iter().enumerate())
        .map(|(index, &host)| async move { (index, sample(host, probe, deadline).await) })
        .buffer_unordered(16);
    let mut ready = vec![];
    let mut errors = vec![];
    if docker && hosts.is_empty() {
        errors.push("Enable Docker for this repository in Settings > Machines.".to_owned());
    }
    while let Some((index, result)) = samples.next().await {
        let name = &hosts[index].0.name;
        match result {
            Ok((score, connection)) => ready.push((score, index, Instant::now(), connection)),
            Err(e) => errors.push(format!("{name}: {e}")),
        }
    }
    let local_score = match here {
        Some(task) => match task.await? {
            Ok(score) => Some(score),
            Err(e) => {
                errors.push(format!("This computer: {}", e.message()));
                None
            }
        },
        None => None,
    };
    ready.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    for (score, index, sampled, mut connection) in ready {
        if local_score.is_some_and(|here| here >= score) {
            return Ok(None);
        }
        let name = &hosts[index].0.name;
        if sampled.elapsed() >= FRESH {
            errors.push(format!("{name}: stale load reading"));
            continue;
        }
        let reserve = connection.ask::<bool>(&request.key, 64);
        match timeout(Duration::from_secs(2), reserve).await {
            Ok(Ok(true)) => {
                eprintln!("Running on {name}");
                return Ok(Some(connection));
            }
            Ok(Ok(false)) => errors.push(format!("{name}: build directory busy or unavailable")),
            _ => errors.push(format!("{name}: could not reserve the build directory")),
        }
    }
    if local_score.is_some() {
        return Ok(None);
    }
    bail!(
        "No remote machine available for this check. {}",
        errors.join(", ")
    )
}

pub fn send(args: &[OsString]) -> Result<i32> {
    let args = args
        .iter()
        .map(|a| a.to_str().context("Expected UTF-8 arguments"))
        .collect::<Result<Vec<_>>>()?;
    let (name, args) = match args.as_slice() {
        ["--host", name, rest @ ..] => (Some(*name), rest),
        ["--auto", rest @ ..] => (None, rest),
        _ => bail!(crate::USAGE),
    };
    let (docker, command) = match args {
        ["--docker", "--", command @ ..] if name.is_none_or(|n| n == "auto") => (true, command),
        ["--", command @ ..] => (false, command),
        _ => bail!(crate::USAGE),
    };
    ensure!(command.first().is_some_and(|s| !s.is_empty()), crate::USAGE);
    let docker = docker
        || matches!(
            Path::new(command[0]).file_name().and_then(|s| s.to_str()),
            Some("docker" | "docker-compose")
        );
    let (home, thread) = allowed()?;
    let machines = Machines::read(&home)?;
    let root = Git::new()
        .root(&std::env::current_dir()?)
        .map_err(anyhow::Error::msg)?
        .context("Run in a Git working tree")?;
    enum Target<'a> {
        Named(&'a Host),
        Auto(Candidates<'a>),
    }
    let target = if let Some(name) = name.filter(|n| *n != "auto") {
        let host = machines
            .hosts
            .iter()
            .find(|h| h.name == name)
            .context("Unknown machine")?;
        ensure!(host.enabled, "The configured machine is disabled");
        Target::Named(host)
    } else {
        if name.is_none() {
            ensure!(
                machines.auto_checks,
                "Auto builds and tests is off in Settings > Machines. Run the command directly to keep it local."
            );
            ensure!(
                root == std::env::current_dir()?,
                "Run --auto at the Git root so paths match on every machine"
            );
        }
        Target::Auto(candidates(&machines, &root)?)
    };
    let request = snapshot(&root, command.iter().map(|s| s.to_string()).collect())?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let connection = match target {
                Target::Named(host) => Connection::open(host, false)?,
                Target::Auto(candidates) => {
                    match choose(candidates, name.is_none(), docker, &request).await? {
                        Some(connection) => connection,
                        None => {
                            eprintln!("Running on this computer");
                            return Err(std::process::Command::new(command[0])
                                .args(&command[1..])
                                .exec()
                                .into());
                        }
                    }
                }
            };
            connection
                .run(&root, &request, thread.map(|id| (home::socket(&home), id)))
                .await
        })
}

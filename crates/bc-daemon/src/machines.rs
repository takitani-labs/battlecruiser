pub mod checks;
mod files;
mod load;
pub mod teleport;

use crate::core::{Input, Token};
use crate::worktree::{Git, Head, Worktree, make};
use anyhow::{Context as _, Result, anyhow, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use bc_proto::machines::{Edit, Transfer};
use bc_proto::{AccountId, CallError, Config, ErrorCode, ProjectId, Reply, ThreadId};
use std::path::Path;

pub enum Job {
    Load,
    TestDocker(String),
    Export(Box<Export>),
    Import(ProjectId, String, AccountId, Box<Transfer>),
}

pub struct Export {
    pub id: ThreadId,
    pub last: i64,
    pub config: Config,
    pub cwd: String,
    pub data: Transfer,
}

pub struct Prepared {
    pub project: ProjectId,
    pub account: AccountId,
    pub tree: Worktree,
    pub data: Box<Transfer>,
    pub committed: bool,
    cleanup: Option<tokio::runtime::Handle>,
}

impl Drop for Prepared {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        let repo = std::mem::take(&mut self.tree.repository);
        let path = std::mem::take(&mut self.tree.path);
        let undo = move || make::undo(&Git::new(), Path::new(&repo), Path::new(&path));
        if let Some(rt) = &self.cleanup {
            rt.spawn_blocking(undo);
        } else {
            undo();
        }
    }
}

pub fn refused(message: impl ToString) -> CallError {
    CallError {
        code: ErrorCode::Denied,
        message: message.to_string(),
    }
}

impl Job {
    pub fn run(self, token: Token) -> Input {
        let result = match self {
            Self::Load => {
                load::sample().map(|sample| Input::Answer(token, Ok(Reply::MachineLoad(sample))))
            }
            Self::TestDocker(name) => {
                checks::test_docker(&name).map(|()| Input::Answer(token, Ok(Reply::Done)))
            }
            Self::Export(mut job) => {
                export(Path::new(&job.cwd), &mut job.data).map(|()| Input::Exported(token, job))
            }
            Self::Import(project, path, account, transfer) => {
                prepare(project, Path::new(&path), account, transfer)
                    .map(|p| Input::Prepared(token, Box::new(p)))
            }
        };
        result.unwrap_or_else(|err| Input::Answer(token, Err(refused(format!("{err:#}")))))
    }
}

fn repository(git: &Git, path: &Path) -> Result<()> {
    let root = git.root(path).map_err(anyhow::Error::msg)?;
    ensure!(
        root.as_deref() == Some(path),
        "Only Git project roots can be continued on another machine"
    );
    Ok(())
}

fn check_messages(transfer: &Transfer) -> Result<()> {
    ensure!(
        !transfer.messages.is_empty() && transfer.messages.len() <= 10_000,
        "Invalid number of messages"
    );
    files::check_text(transfer.title.as_bytes())?;
    let mut bytes = 0;
    for message in &transfer.messages {
        bytes += message.text.len();
        ensure!(bytes <= 4 * 1024 * 1024, "Conversation exceeds 4 MiB");
        files::check_text(message.text.as_bytes())?;
    }
    Ok(())
}

fn export(root: &Path, transfer: &mut Transfer) -> Result<()> {
    let git = Git::new();
    repository(&git, root)?;
    let private = files::private_roots(root)?;
    check_messages(transfer)?;
    let head = || {
        make::commit(&git, root, "HEAD")
            .map_err(anyhow::Error::msg)?
            .context("Commit the base before continuing")
    };
    transfer.base = head()?;
    let entries = git
        .get(root, &[&"ls-files", &"-v", &"-z"])
        .map_err(anyhow::Error::msg)?;
    ensure!(
        entries
            .split(|b| *b == 0)
            .all(|row| row.is_empty() || row.starts_with(b"H ")),
        "Resolve conflicts and unhide assume-unchanged or skip-worktree files before continuing"
    );
    let status = git.status(root, "all").map_err(anyhow::Error::msg)?;
    let mut bytes = 0;
    for row in status.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let name = std::str::from_utf8(row.get(3..).context("Invalid Git status")?)?;
        ensure!(
            files::source(name)
                && !private.iter().any(|p| Path::new(name).starts_with(p))
                && !row[..2].contains(&b'U')
                && !matches!(&row[..2], b"AA" | b"DD"),
            "Private path, conflict or nested checkout: {name:?}"
        );
        // A staged deletion can leave an ignored replacement. Only a separate ?? row can add it back.
        if row[..2].contains(&b'D') {
            transfer.changes.entry(name.into()).or_insert(None);
            ensure!(
                transfer.changes.len() <= files::MAX_FILES,
                "Too many changed files"
            );
            continue;
        }
        let change = if let Some((data, executable)) = files::read(root, name)? {
            bytes += data.len();
            ensure!(bytes <= 16 * 1024 * 1024, "Changes exceed 16 MiB");
            files::check_text(&data)?;
            Some(Edit {
                data: STANDARD.encode(data),
                executable,
            })
        } else {
            anyhow::bail!("File disappeared during export: {name:?}");
        };
        ensure!(
            transfer.changes.len() < files::MAX_FILES,
            "Too many changed files"
        );
        transfer.changes.insert(name.into(), change);
    }
    // Git status alone cannot tell whether an already dirty file was edited again.
    for (name, change) in &transfer.changes {
        let Some(edit) = change else { continue };
        let (bytes, exec) = files::read(root, name)?.context("File disappeared during export")?;
        ensure!(
            exec == edit.executable && STANDARD.encode(bytes) == edit.data,
            "File changed during export: {name:?}"
        );
    }
    ensure!(
        transfer.base == head()?
            && status == git.status(root, "all").map_err(anyhow::Error::msg)?,
        "Working tree changed during export"
    );
    ensure!(
        serde_json::to_vec(&transfer)?.len() < bc_proto::MAX_CALL_BYTES - 1024,
        "Transfer exceeds the protocol limit"
    );
    Ok(())
}

fn prepare(
    project: ProjectId,
    root: &Path,
    account: AccountId,
    mut data: Box<Transfer>,
) -> Result<Prepared> {
    let git = Git::new();
    repository(&git, root)?;
    check_messages(&data)?;

    ensure!(
        matches!(data.base.len(), 40 | 64) && data.base.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid base commit"
    );
    ensure!(
        make::commit(&git, root, &data.base)
            .map_err(anyhow::Error::msg)?
            .as_ref()
            == Some(&data.base),
        "Missing base {}. Push it and fetch it on the destination first.",
        data.base
    );
    ensure!(
        data.changes.len() <= files::MAX_FILES,
        "Too many file changes"
    );
    let repo = make::repository(&git, root).map_err(anyhow::Error::msg)?;
    let path = make::place(&repo).join(format!("continue-{}", bc_proto::RequestId::new_v4()));
    let tree = Worktree {
        repository: repo.to_str().context("Non-UTF-8 Git path")?.into(),
        path: path.to_str().context("Non-UTF-8 worktree path")?.into(),
        base: data.base.clone(),
        base_branch: None,
        head: Head::Commit(data.base.clone()),
        removed: false,
    };
    make::claim(&path)?;
    let changes = std::mem::take(&mut data.changes);
    let mut result = Prepared {
        project,
        account,
        tree,
        data,
        committed: false,
        cleanup: None,
    };
    make::add(&git, &repo, &path, &result.tree.base).map_err(anyhow::Error::msg)?;
    files::distinct(
        &path,
        changes
            .iter()
            .filter(|(_, edit)| edit.is_some())
            .map(|(name, _)| name.as_str()),
    )?;
    let mut bytes = 0;
    // On a case-insensitive filesystem a case-only rename must remove the old spelling first.
    for (name, edit) in &changes {
        if edit.is_none() {
            files::put(&path, name, None)?;
            files::prune(&path, name)?;
        }
    }
    for (name, edit) in changes {
        if let Some(edit) = edit {
            ensure!(
                edit.data.len() <= files::MAX_FILE.div_ceil(3) * 4,
                "File exceeds 8 MiB"
            );
            let data = STANDARD
                .decode(edit.data)
                .map_err(|_| anyhow!("Invalid file encoding"))?;
            bytes += data.len();
            ensure!(bytes <= 16 * 1024 * 1024, "Changes exceed 16 MiB");
            files::check_text(&data)?;
            files::put(&path, &name, Some((&data, edit.executable)))?;
        }
    }
    // The worker can roll back its own errors. After handoff the hub may drop this inside a transaction.
    result.cleanup = tokio::runtime::Handle::try_current().ok();
    Ok(result)
}

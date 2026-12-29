//! Thread 4: what agents left running, in every state, and what it prints for whoever follows it.

use super::*;
use crate::{lock, thread};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PAGES: ThreadId = ThreadId(4);
const BEAT: Duration = Duration::from_millis(200);
/// What the daemon sends of a file.
const ROOM: usize = 192 * 1024;

/// A program that still prints. One without a pace has no file that can be read.
#[derive(Default)]
pub struct Program {
    text: String,
    before: u64,
    lines: usize,
    /// How many beats there are between two times that it prints, and how many lines it prints then.
    pace: (usize, usize),
}

/// What became of the output of a call.
enum Left {
    Prints(Program),
    /// It runs, and its file cannot be read.
    Gone,
    Kept {
        text: String,
        before: u64,
    },
    Lost,
    Never,
}

fn file(id: ItemId) -> String {
    format!("/tmp/agent-1000/pages/tasks/b{}.output", id.0)
}

pub(super) fn write(pen: &mut Pen<'_>) {
    pen.turn("Rebuild the pages of 2024, have them reviewed, and tell me when it is done.");
    let (command, monitor) = (Sort::Command, Sort::Monitor);
    let lines = |n: usize| (0..n).map(line).collect::<String>();
    let log = Program {
        text: lines(3000),
        before: 3_221_225_472,
        lines: 3000,
        pace: (1, 40),
    };
    pen.left(
        "Read the log of the web server",
        "ssh pages.example.com tail -f /var/log/pages/access.log",
        command.clone(),
        Left::Prints(log),
    );
    let text = "Compiling the templates\nerror: guides/limits.md:41: no such page: guides/quota.md\n\
                make: *** [pages] Error 2\n";
    let kept = |text: &str| Left::Kept {
        text: text.into(),
        before: 0,
    };
    let id = pen.left(
        "Rebuild the 2024 pages",
        "make pages YEAR=2024",
        command.clone(),
        kept(text),
    );
    pen.ended(id, Status::Failed, "exit 2", 34 * SECOND);
    let id = pen.left(
        "Copy the pictures",
        "rsync -a --info=progress2 pictures/ pages.example.com:pictures/",
        command.clone(),
        Left::Kept {
            text: lines(3000),
            before: 41_943_040,
        },
    );
    pen.ended(id, Status::Done, "", 6 * MINUTE);
    let id = pen.left(
        "Wait for the port",
        "until nc -z localhost 8080; do sleep 1; done",
        command.clone(),
        kept(""),
    );
    pen.ended(id, Status::Done, "", 12 * SECOND);
    let id = pen.left(
        "Serve the pages",
        "python3 -m http.server 8080",
        command.clone(),
        Left::Lost,
    );
    pen.ended(id, Status::Stopped, "", 3 * MINUTE);
    let id = pen.left(
        "Rebuild the search index",
        "index-pages",
        Sort::Other("MCP call".into()),
        Left::Never,
    );
    pen.ended(id, Status::Done, "", 48 * SECOND);
    pen.left(
        "Render the pictures again",
        "render-pictures",
        Sort::Other("MCP call".into()),
        Left::Never,
    );
    pen.left(
        "Watch the disk",
        "./disk.sh --every 10",
        command.clone(),
        Left::Gone,
    );
    pen.agent(
        "Check the links",
        "Explore · Haiku 5.5",
        Status::Running,
        |pen| {
            for n in 1..=41 {
                pen.read(&format!("page_{n}.html"), 60);
            }
            let first = Program {
                text: "Asking 41 sites\n".into(),
                before: 0,
                lines: 0,
                pace: (15, 1),
            };
            pen.left(
                "Ask every site for its links",
                "./links.sh --all",
                Sort::Command,
                Left::Prints(first),
            );
        },
    );
    let errors = Program {
        text: String::new(),
        before: 0,
        lines: 0,
        pace: (60, 1),
    };
    pen.left(
        "Errors of the build",
        "tail -f build.log | grep --line-buffered error",
        monitor,
        Left::Prints(errors),
    );
    let review = Program {
        text: "Reading 212 pages\n".into(),
        before: 0,
        lines: 0,
        pace: (5, 1),
    };
    pen.left(
        "Review the pages",
        "cat <<'EOF' | ./review.sh --all --strict\nRead every page of 2024.\nSay which of them name an old version.\nEOF",
        command,
        Left::Prints(review),
    );
    pen.text("The build failed at first and runs again. A reviewer reads the pages meanwhile. It takes about 15 minutes.");
    pen.end(Outcome::Completed);
    let name = |s: &Subagent| {
        s.work
            .as_ref()
            .map_or(s.title.clone(), |w| w.command.clone())
    };
    let runs = pen.subagents.iter().filter(|s| s.status == Status::Running);
    pen.live.background = runs.map(name).collect();
}

fn line(n: usize) -> String {
    let page = ["start", "limits", "retries", "accounts", "worktrees"][n % 5];
    match n % 7 {
        3 => format!(
            "page {n}: guides/{page}.html names version 1.{} in its second paragraph\n",
            n % 10
        ),
        _ => format!("page {n}: guides/{page}.html is right\n"),
    }
}

impl Pen<'_> {
    fn left(&mut self, label: &str, command: &str, sort: Sort, output: Left) -> ItemId {
        let first = command.lines().next().unwrap_or_default();
        let name = match sort {
            Sort::Monitor => "Monitor",
            Sort::Command => "Bash",
            Sort::Other(_) => "mcp__pages__index",
        };
        let kind = match sort {
            Sort::Other(_) => ToolKind::Other,
            _ => ToolKind::Command,
        };
        self.at += SECOND;
        let call = tool(name, kind, label, first, "background");
        let bodies = [(Format::Command, command.to_owned())];
        self.call(call, Status::Running, 0, &bodies);
        let at = self.at;
        let id = ItemId(self.world.last_id);
        let mut part = Part {
            format: Format::Output,
            before: 0,
            bytes: 0,
            total: 0,
            file: Some(file(id)),
            picture: None,
        };
        let mut line = String::new();
        match output {
            Left::Never => part.file = None,
            Left::Lost => {}
            Left::Gone => {
                self.world.programs.insert(id, Program::default());
            }
            Left::Prints(program) => drop(self.world.programs.insert(id, program)),
            Left::Kept { text, before } => {
                (part.before, part.bytes) = (before, text.len() as u64);
                part.total = before + part.bytes;
                line = text.lines().last().unwrap_or_default().into();
                self.world.bodies.entry(id).or_default().push(text);
            }
        }
        if let Some(item) = self.page.items.last_mut() {
            item.parts.push(part);
        }
        self.subagents.push(Subagent {
            id,
            work: Some(Work {
                sort: sort.clone(),
                command: first.into(),
                note: String::new(),
            }),
            parent: None,
            account: Some(self.account),
            engine: None,
            opened: None,
            title: label.into(),
            sort: sort.name().into(),
            status: Status::Running,
            at,
            ended: None,
            calls: 0,
            line,
        });
        self.shown_alone();
        id
    }

    fn ended(&mut self, id: ItemId, status: Status, note: &str, took: Millis) {
        let item = self.page.items.iter_mut().find(|item| item.id == id);
        let entry = self.subagents.iter_mut().find(|entry| entry.id == id);
        if let (Some(item), Some(entry)) = (item, entry) {
            item.status = status;
            item.ended = Some(item.at + took);
            (entry.status, entry.ended) = (status, item.ended);
            if let Content::Tool(tool) = &mut item.content {
                tool.note = note.into();
            }
            if let Some(work) = &mut entry.work {
                work.note = note.into();
            }
        }
        self.shown_alone();
    }

    /// The last call is all there is in its entry.
    fn shown_alone(&mut self) {
        if let Some(item) = self.page.items.last() {
            let page = Page {
                items: vec![Item {
                    turn: None,
                    ..item.clone()
                }],
                ..Page::default()
            };
            let inside = Transcript {
                page,
                ..Transcript::default()
            };
            self.world.transcripts.insert(ThreadId(item.id.0), inside);
        }
    }
}

/// Why there is nothing of an output.
pub fn no_body(world: &World, id: ItemId) -> Option<CallError> {
    let item = world.transcripts.get(&ThreadId(id.0))?.page.items.first()?;
    let (_, part) = (0..)
        .zip(&item.parts)
        .find(|(_, p)| p.format == Format::Output)?;
    let message = match &part.file {
        Some(file) => format!("The output is lost. It was in {file}"),
        None if item.status == Status::Running => {
            "The agent gives no output while this runs.".into()
        }
        None => "The agent gave no output.".into(),
    };
    Some(crate::error(ErrorCode::NotFound, &message))
}

/// The programs print, and who follows one hears of it. With `ends` the reviewer is done after 40 seconds.
pub fn go_on(world: &Arc<Mutex<World>>, ends: bool) {
    for beat in 1..=usize::MAX {
        std::thread::sleep(BEAT);
        let mut world = lock(world);
        for program in world.programs.values_mut() {
            let (pause, lines) = program.pace;
            if beat.is_multiple_of(pause) {
                for _ in 0..lines {
                    program.text.push_str(&line(program.lines));
                    program.lines += 1;
                }
            }
            if let Some(cut) = program.text.len().checked_sub(ROOM + ROOM / 4) {
                let cut = program.text[cut..]
                    .find('\n')
                    .map_or(0, |end| cut + end + 1);
                program.text.drain(..cut);
                program.before += cut as u64;
            }
        }
        world.tell_followers();
        if ends && beat == 200 {
            world.end_program();
        }
    }
}

impl World {
    pub fn follow(&mut self, client: thread::ThreadId, of: Follow) {
        if let Some(client) = self.clients.get_mut(&client) {
            client.follows.insert(of, None);
        }
        self.tell_followers();
    }

    fn tell_followers(&mut self) {
        for client in self.clients.values_mut() {
            for (of, sent) in &mut client.follows {
                let Some(program) = self.programs.get(&of.item) else {
                    continue;
                };
                let now = match of.whole {
                    true => (program.before, program.text.clone()),
                    false => (0, program.text.lines().last().unwrap_or_default().into()),
                };
                if sent.as_ref() == Some(&now) {
                    continue;
                }
                let goes_on = |sent: &&(u64, String)| sent.0 == now.0 && now.1.starts_with(&sent.1);
                let keep = sent.as_ref().filter(goes_on).map_or(0, |sent| sent.1.len());
                let news = Printed {
                    of: *of,
                    before: now.0,
                    keep: keep as u64,
                    text: now.1[keep..].into(),
                    gone: program.pace.0 == 0,
                };
                let _ = client.send.send(encode(&ServerMsg::Printed(news)));
                *sent = Some(now);
            }
        }
    }

    /// The last one that began is over.
    fn end_program(&mut self) {
        let Some(id) = self.programs.keys().copied().max() else {
            return;
        };
        let Some(program) = self.programs.remove(&id) else {
            return;
        };
        let (at, bytes) = (now(), program.text.len() as u64);
        let last = program.text.lines().last().unwrap_or_default().to_owned();
        for thread in [PAGES, ThreadId(id.0)] {
            self.change(thread, |t| {
                if let Some(item) = t.page.items.iter_mut().find(|item| item.id == id) {
                    (item.status, item.ended) = (Status::Done, Some(at));
                    if let Content::Tool(tool) = &mut item.content {
                        tool.note.clear();
                    }
                    if let Some(part) = item.parts.last_mut() {
                        (part.bytes, part.total) = (bytes, bytes);
                    }
                }
            });
        }
        self.bodies.entry(id).or_default().push(program.text);
        let all = self.transcripts.get(&PAGES).map(|t| &t.subagents);
        if let Some(mut entry) = all.and_then(|all| Subagent::find(all, id)).cloned() {
            (entry.status, entry.ended, entry.line) = (Status::Done, Some(at), last);
            let news = Subagents {
                thread: PAGES,
                changed: vec![entry],
                removed: vec![],
            };
            if let Some(t) = self.transcripts.get_mut(&PAGES) {
                news.clone().apply(&mut t.subagents);
            }
            self.tell(ServerMsg::Subagents(news), Some(PAGES));
        }
    }
}

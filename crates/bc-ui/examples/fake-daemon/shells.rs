//! Shells that only look like it. What they print is made up, and written with the escape sequences for colours.

use crate::{World, error, lock};
use bc_proto::terminal::*;
use bc_proto::{CallError, ErrorCode, Feature, Reply, ServerMsg, ThreadId, encode};
use std::collections::HashMap;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread::{sleep, spawn};
use std::time::Duration;

const GONE: ThreadId = ThreadId(4);
const PROMPT: &str = "\x1b[1;34m~/work/widget\x1b[0m \x1b[32mmaster\x1b[0m \x1b[35m❯\x1b[0m ";

const FILES: &str = "\x1b[1;34massets\x1b[0m      \x1b[1;34mcrates\x1b[0m      \x1b[1;36mlatest\x1b[0m      \x1b[1;32mbuild.sh\x1b[0m
\x1b[30;42mshared\x1b[0m      \x1b[1;31mnotes.tar.gz\x1b[0m  \x1b[1;35mlogo.png\x1b[0m    README.md
Cargo.lock  Cargo.toml  relatório.md  日本語.txt  cafe\u{301}.txt";

const GRAPH: &str = "\x1b[33m*\x1b[0m   \x1b[33m4f1c2ab\x1b[0m\x1b[33m (\x1b[1;36mHEAD -> \x1b[1;32mmaster\x1b[33m)\x1b[0m Merge branch 'retry'
\x1b[31m|\x1b[32m\\\x1b[0m
\x1b[31m|\x1b[0m \x1b[32m*\x1b[0m \x1b[33m9d07e31\x1b[0m\x1b[33m (\x1b[1;32mretry\x1b[33m)\x1b[0m Wait longer after each failure
\x1b[31m|\x1b[0m \x1b[32m*\x1b[0m \x1b[33m51be0c4\x1b[0m Count the attempts
\x1b[31m*\x1b[0m \x1b[32m|\x1b[0m \x1b[33me2a94d8\x1b[0m Say which file is missing
\x1b[32m|\x1b[31m/\x1b[0m
\x1b[33m*\x1b[0m \x1b[33mb7730fe\x1b[0m\x1b[33m (\x1b[1;33mtag: v1.2\x1b[33m)\x1b[0m Release 1.2";

const TABLE: &str = "┌──────────┬───────┐  ╔═══════╗  ╭───────╮  ┏━━━┳━━━┓
│ \x1b[1mCrate\x1b[0m    │ \x1b[1mTests\x1b[0m │  ║ double║  │ round │  ┃ a ┃ b ┃
├──────────┼───────┤  ╠═══════╣  │       │  ┣━━━╋━━━┫
│ parser   │ \x1b[32m   84\x1b[0m │  ║       ║  │       │  ┃ c ┃ d ┃
│ socket   │ \x1b[31m  2/9\x1b[0m │  ╚═══════╝  ╰───────╯  ┗━━━┻━━━┛
└──────────┴───────┘  ▁▂▃▄▅▆▇█  ░▒▓█  ▖▗▘▝▙▚▛▜▞▟  ▏▎▍▌▋▊▉█";

const STYLES: &str = "\x1b[1mbold\x1b[0m \x1b[2mdim\x1b[0m \x1b[3mitalic\x1b[0m \x1b[4munderline\x1b[0m \x1b[4:3;58;5;1mwavy\x1b[0m \x1b[9mstrike\x1b[0m \x1b[7minverse\x1b[0m \x1b[8mhidden\x1b[0m \x1b[1;3;4;33mall of it\x1b[0m
ação, órgão, naïve, 日本語, 한국어, 👍 ✓ → λ";

const CODE: &str = "\x1b[2m  1 \x1b[0m\x1b[3;38;5;244m//! Tries again.\x1b[0m
\x1b[2m  2 \x1b[0m
\x1b[2m  3 \x1b[0m\x1b[38;2;198;120;221mpub fn\x1b[0m \x1b[38;2;97;175;239mretry\x1b[0m(times: \x1b[38;2;229;192;123mu32\x1b[0m) -> \x1b[38;2;229;192;123mDuration\x1b[0m {
\x1b[2m  4 \x1b[0m    \x1b[38;2;198;120;221mlet\x1b[0m wait = \x1b[38;2;209;154;102m100\x1b[0m << times.min(\x1b[38;2;209;154;102m6\x1b[0m);
\x1b[2m  5 \x1b[0m    \x1b[38;2;229;192;123mDuration\x1b[0m::from_millis(wait)
\x1b[2m  6 \x1b[0m}";

#[derive(Default)]
pub struct Shell {
    size: Size,
    lines: Vec<Row>,
    typed: String,
    /// The rows of a program that covers the lines.
    cover: Option<Vec<Row>>,
    edits: bool,
    floods: bool,
    ended: bool,
    kept: bool,
    shown: Screen,
    /// Who waits for something new.
    next: Option<(Sender<Vec<u8>>, u64)>,
}

pub fn some() -> HashMap<ThreadId, Shell> {
    let mut shell = Shell::default();
    for i in 0..3000 {
        let text = format!(
            "\x1b[2m12:{:02}:{:02}\x1b[0m \x1b[32mok\x1b[0m   step {i} of 3000",
            i / 60 % 60,
            i % 60
        );
        shell.lines.extend(rows(&text));
    }
    for (command, prints) in [
        ("ls --color", FILES),
        ("git log --graph --color --oneline", GRAPH),
    ] {
        shell
            .lines
            .extend(rows(&format!("{PROMPT}{command}\n{prints}")));
    }
    shell.size = Size {
        columns: 80,
        rows: 24,
    };
    let mut editor = Shell {
        size: shell.size,
        ..Shell::default()
    };
    editor.enter("vim");
    HashMap::from([(ThreadId(1), shell), (ThreadId(2), editor)])
}

/// As a terminal would show it. Of the escape sequences it knows those for style.
fn rows(text: &str) -> Vec<Row> {
    let mut style = Style::default();
    let mut rows = vec![];
    for line in text.lines() {
        let mut row = Row::default();
        let mut rest = line.chars();
        while let Some(c) = rest.next() {
            if c == '\x1b' {
                let codes: String = rest.by_ref().skip(1).take_while(|c| *c != 'm').collect();
                style = styled(style, &codes);
                continue;
            }
            let mark = ('\u{300}'..'\u{370}').contains(&c);
            let wide = c >= '\u{1100}' && !('\u{2000}'..'\u{2e80}').contains(&c);
            match row.runs.last_mut() {
                Some(run) if mark => {
                    // It takes the last letter out of its run.
                    let letter = run.text.pop().unwrap_or(' ');
                    let (style, wide) = (run.style, run.wide);
                    run.columns -= 1;
                    let text = [letter, c].iter().collect();
                    row.runs.push(Run {
                        text,
                        columns: 1,
                        wide,
                        style,
                    });
                    row.runs.push(Run {
                        text: String::new(),
                        columns: 0,
                        wide,
                        style,
                    });
                }
                Some(run) if run.style == style && run.wide == wide => {
                    run.text.push(c);
                    run.columns += 1 + u16::from(wide);
                }
                _ => row.runs.push(Run {
                    text: c.into(),
                    columns: 1 + u16::from(wide),
                    wide,
                    style,
                }),
            }
        }
        row.runs.retain(|run| run.columns > 0);
        rows.push(row);
    }
    rows
}

fn styled(mut style: Style, codes: &str) -> Style {
    let mut codes = codes.split(';');
    while let Some(code) = codes.next() {
        let mut color = || {
            let mut next = || codes.next()?.parse().ok();
            match next()? {
                2 => Some(Color::Rgb(next()?, next()?, next()?)),
                _ => Some(Color::Palette(next()?)),
            }
        };
        let line = |wavy| Some(Underline { wavy, color: None });
        match code.parse::<u8>().unwrap_or(0) {
            1 => style.bold = true,
            2 => style.dim = true,
            3 => style.italic = true,
            4 => style.underline = line(false),
            7 => style.inverse = true,
            8 => style.hidden = true,
            9 => style.strike = true,
            n @ 30..=37 => style.fore = Some(Color::Palette(n - 30)),
            n @ 40..=47 => style.back = Some(Color::Palette(n - 40)),
            38 => style.fore = color(),
            48 => style.back = color(),
            58 => {
                let color = color();
                style.underline = style.underline.map(|line| Underline { color, ..line });
            }
            _ if code == "4:3" => style.underline = line(true),
            _ => style = Style::default(),
        }
    }
    style
}

impl Shell {
    pub fn runs(&self) -> bool {
        self.edits || self.floods
    }

    fn screen(&self) -> Screen {
        let rows = usize::from(self.size.rows);
        let prompt = match self.ended {
            true => vec![Row::default()],
            false => self::rows(&format!("{PROMPT}{}", self.typed)),
        };
        let all = [&self.lines[..], &prompt].concat();
        let top = all.len().saturating_sub(rows);
        let mut shown = match &self.cover {
            _ if self.edits => editor(self.size),
            Some(cover) => cover.clone(),
            None => all[top..].to_vec(),
        };
        let row = shown.len().min(rows).saturating_sub(1);
        let column = shown
            .get(row)
            .map_or(0, |row| row.runs.iter().map(|run| run.columns).sum());
        shown.resize(rows, Row::default());
        let cursor = match self.edits {
            true => Cursor {
                row: 3,
                column: 12,
                shape: Shape::Block,
            },
            false => Cursor {
                row: row as u16,
                column,
                shape: Shape::Block,
            },
        };
        let frame = Frame {
            size: self.size,
            dialog: None,
            top: top as u64,
            oldest: if self.runs() { top as u64 } else { 0 },
            cursor: (!self.floods).then_some(cursor),
            alternate: self.runs(),
            mouse: false,
            ended: self.ended,
        };
        Screen { frame, rows: shown }
    }

    fn stop(&mut self) {
        (self.cover, self.edits, self.floods) = (None, false, false);
    }

    fn enter(&mut self, command: &str) {
        self.lines.extend(rows(&format!("{PROMPT}{command}")));
        self.typed.clear();
        match command {
            "" => {}
            "exit" => self.ended = true,
            "flood" => self.floods = true,
            "colors" => self
                .lines
                .extend(rows(&format!("{}\n{STYLES}\n{TABLE}", colors()))),
            "vim" => self.edits = true,
            _ => self.lines.extend(rows(
                "This is no real shell. Try colors, vim, flood or exit.",
            )),
        }
    }

    fn input(&mut self, input: Input) {
        match input {
            Input::Text(text) | Input::Paste(text) if !self.runs() => self.typed += &text,
            Input::Key {
                key: Key::Enter, ..
            } if !self.runs() => {
                let command = std::mem::take(&mut self.typed);
                self.enter(command.trim());
            }
            Input::Key {
                key: Key::Backspace,
                ..
            } => drop(self.typed.pop()),
            Input::Key {
                key: Key::Char('c'),
                ..
            } => self.stop(),
            _ => {}
        }
    }

    /// Sends what is new to who waits for it.
    fn tell(&mut self) {
        let screen = self.screen();
        if let Some(update) = screen.since(&self.shown)
            && let Some((send, id)) = self.next.take()
        {
            self.shown = screen;
            let result = Ok(Reply::Terminal(update));
            let _ = send.send(encode(&ServerMsg::Reply { id, result }));
        }
    }
}

fn editor(size: Size) -> Vec<Row> {
    let mut all = rows(CODE);
    let rest = usize::from(size.rows).max(all.len() + 2) - 2;
    all.resize_with(rest, || rows("\x1b[34m~\x1b[0m").remove(0));
    let left = " NORMAL  src/retry.rs";
    let width = usize::from(size.columns).saturating_sub(left.len());
    let line = format!("\x1b[7m{left}{:>width$}\x1b[0m\n:set number", "4,9  All ");
    all.extend(rows(&line));
    all
}

/// All 256, and some in between.
fn colors() -> String {
    let mut text = String::new();
    for n in 0..=255 {
        text += &format!(
            "\x1b[48;5;{n}m{:>4}",
            if n < 16 { n.to_string() } else { String::new() }
        );
        if n % 16 == 15 {
            text += "\x1b[0m\n";
        }
    }
    for n in 0..8 {
        text += &format!(
            "\x1b[{}m color {n}  \x1b[1mbold\x1b[0m \x1b[2;{0}mdim\x1b[0m \x1b[7;{0}minverse\x1b[0m\n",
            30 + n
        );
    }
    let shade = |n: u32| format!("\x1b[48;2;{};{};{}m ", 255 - 3 * n, 80 + n, 3 * n);
    text + &(0..64).map(shade).collect::<String>() + "\x1b[0m"
}

/// Every cell in its own colour, and a fifth of the characters wide.
fn picture(size: Size, frame: u32) -> Vec<Row> {
    let row = |y: u16| {
        let mut runs = vec![];
        let mut column = 0;
        while column + 2 <= size.columns {
            let n = frame + u32::from(y) * 31 + u32::from(column);
            let wide = n.is_multiple_of(5);
            let c = char::from_u32(if wide {
                0x4e00 + n % 300
            } else {
                0x21 + n % 94
            });
            let rgb = |n: u32| Color::Rgb((n * 7) as u8, (n * 13) as u8, (n * 29) as u8);
            let style = Style {
                fore: Some(rgb(n)),
                back: Some(rgb(n + 90)),
                bold: n.is_multiple_of(7),
                ..Style::default()
            };
            let columns = 1 + u16::from(wide);
            runs.push(Run {
                text: c.unwrap_or(' ').into(),
                columns,
                wide,
                style,
            });
            column += columns;
        }
        Row {
            runs,
            continues: false,
        }
    };
    (0..size.rows).map(row).collect()
}

fn flood(world: &Arc<Mutex<World>>, thread: ThreadId) {
    for frame in 0.. {
        sleep(Duration::from_micros(16_667));
        let mut world = lock(world);
        let Some(shell) = world.shells.get_mut(&thread).filter(|shell| shell.floods) else {
            return;
        };
        shell.cover = Some(picture(shell.size, frame));
        shell.tell();
    }
}

impl World {
    pub fn end_shells(&mut self, stop: bool) -> Result<(), CallError> {
        let open: Vec<_> = self
            .shells
            .iter()
            .filter_map(|(&id, shell)| (!shell.ended).then_some(id))
            .collect();
        if !stop && !open.is_empty() {
            let why = match open.len() {
                1 => "1 thread has an open shell, which would end with all that runs in it.".into(),
                n => format!(
                    "{n} threads have open shells, which would end with all that runs in them."
                ),
            };
            return Err(error(ErrorCode::Busy, &why));
        }
        for thread in open {
            if let Some(shell) = self.shells.get_mut(&thread) {
                shell.stop();
                shell.ended = true;
                shell.kept = true;
                shell
                    .lines
                    .extend(rows(&format!("{PROMPT}{}", shell.typed)));
                shell.typed.clear();
                shell.tell();
                self.tell(
                    ServerMsg::Program {
                        thread,
                        runs: false,
                    },
                    None,
                );
            }
        }
        Ok(())
    }
}

pub fn call(
    world: &Arc<Mutex<World>>,
    send: &Sender<Vec<u8>>,
    id: u64,
    thread: ThreadId,
    call: Call,
) {
    let mut state = lock(world);
    let reply = |result: Result<Reply, CallError>| {
        let _ = send.send(encode(&ServerMsg::Reply { id, result }));
    };
    if state.off.contains(&Feature::Terminal) && !matches!(call, Call::Next | Call::Close) {
        return reply(Err(error(ErrorCode::Gone, "Terminal is turned off.")));
    }
    let shells = &mut state.shells;
    let starts = matches!(call, Call::Open(_));
    if matches!(call, Call::Open(_) | Call::Show(_))
        && let Some(shell) = shells.get_mut(&thread).filter(|shell| shell.kept)
    {
        shell.kept = false;
        shell.ended = false;
        shell.lines.extend(rows(
            "This is a new shell. Above is what the one before it showed.",
        ));
    } else if starts && thread != GONE && shells.get(&thread).is_none_or(|shell| shell.ended) {
        shells.insert(thread, Shell::default());
    }
    let Some(shell) = shells.get_mut(&thread) else {
        return reply(Err(match starts {
            true => error(ErrorCode::NotFound, "The folder is gone: /tmp/site"),
            false => error(ErrorCode::Gone, "No shell runs in this thread."),
        }));
    };
    let ran = shell.runs();
    let flooded = shell.floods;
    let result = match call {
        Call::Show(_) if shell.ended => Err(error(ErrorCode::Gone, "The shell ended.")),
        Call::Open(size) | Call::Show(size) => {
            shell.size = size;
            shell.next = None;
            shell.shown = shell.screen();
            let update = shell.shown.since(&Screen::default());
            update
                .map(Reply::Terminal)
                .ok_or_else(|| error(ErrorCode::Gone, "It shows nothing."))
        }
        Call::Next => {
            shell.next = Some((send.clone(), id));
            return shell.tell();
        }
        Call::Lines { from, to } => {
            let top = shell.screen().frame.top;
            let from = from.min(top);
            let to = to.clamp(from, top.min(from + MAX_LINES));
            let rows = shell.lines[from as usize..to as usize].to_vec();
            Ok(Reply::Lines(Lines { from, rows }))
        }
        Call::Input(input) => {
            shell.input(input);
            Ok(Reply::Done)
        }
        Call::Submit(_) | Call::Restart(_) | Call::DialogKey { .. } => {
            Err(error(ErrorCode::Denied, "This terminal runs a shell."))
        }
        Call::Resize(size) => {
            shell.size = size;
            Ok(Reply::Done)
        }
        Call::Colors(_) => Ok(Reply::Done),
        Call::Close => {
            shell.next = None;
            Ok(Reply::Done)
        }
        Call::End => {
            shell.stop();
            shell.ended = true;
            Ok(Reply::Done)
        }
    };
    reply(result);
    shell.tell();
    let (runs, floods) = (shell.runs(), shell.floods && !flooded);
    if runs != ran {
        state.tell(ServerMsg::Program { thread, runs }, None);
    }
    if floods {
        let world = world.clone();
        spawn(move || flood(&world, thread));
    }
}

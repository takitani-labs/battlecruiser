//! The shell of a thread. The daemon runs it and the emulator, and a client draws a `Screen`: it never sees an escape
//! sequence and never makes one.

use serde::{Deserialize, Serialize};

/// In one answer. More than this could be too long for the socket.
pub const MAX_LINES: u64 = 500;

/// The CLI owns the dialog and its answer. Only the terminal has the choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptKind {
    Permission,
    Question,
    Auth,
}

/// Each thread has one shell at most, and all clients share it. The comment names what a successful call gets. `Gone`
/// says that there is no shell, that the client has not opened this one, or that the terminal is turned off.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Call {
    /// `Terminal`, about an empty `Screen`. Starts the person's shell in the folder of the thread, unless it runs
    /// already: then that one takes the size.
    Open(Size),
    /// The same, but `Gone` when no shell runs. If one did when the daemon stopped, a new one starts under what that one
    /// showed.
    Show(Size),
    /// `Terminal`: what is different from what the client has, once something is. While output floods, that is every
    /// 8 ms. The client asks again when it has dealt with that. It gets the newest state then, not all in between.
    /// `Gone` for the first when it asks twice.
    Next,
    /// `Lines`: what the scrollback has of `from..to`, and `MAX_LINES` at most. The client asks for the rest when it has
    /// those.
    Lines { from: u64, to: u64 },
    /// `Done`, or `Busy` when the program does not read what it was sent before.
    Input(Input),
    /// One key pressed in the Hybrid card. Only available with the matching frame.
    DialogKey { dialog: crate::RequestId, key: Key },
    /// `Done`. One message from the Hybrid composer, in an attached agent terminal only.
    Submit(crate::Prompt),
    /// `Done`. Reopen the idle agent with these settings, keeping its saved session.
    Restart(Box<crate::Config>),
    /// `Done`. For all clients.
    Resize(Size),
    /// `Done`. For programs that ask, as some choose their own by them. The last client that says it counts.
    Colors(Colors),
    /// `Done`. The shell stays.
    Close,
    /// `Done`. Ends the shell and what it runs, as closing the window of a terminal does.
    End,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Size {
    pub columns: u16,
    pub rows: u16,
}

pub const AGENT_SIZE: Size = Size {
    columns: 100,
    rows: 30,
};

/// Red, green and blue of what a program gives no colour.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Colors {
    pub text: [u8; 3],
    pub ground: [u8; 3],
}

/// What the person did. The daemon turns it into what the program expects.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Input {
    /// Typed, as the layout or the input method made it.
    Text(String),
    Key {
        key: Key,
        #[serde(default)]
        mods: Mods,
    },
    /// From the clipboard. Of its control characters only line breaks and tabs reach the program.
    Paste(String),
    /// The wheel over that cell of the screen. A program that asked for the mouse gets that many turns of it, and moves
    /// several lines for each. Another full-screen program gets arrows. Elsewhere the wheel moves through the scrollback,
    /// which is up to the client.
    Wheel {
        up: bool,
        lines: u16,
        column: u16,
        row: u16,
    },
    /// Whether keys go there. Only a program that asked for it hears this.
    Focus(bool),
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Key {
    /// With `ctrl` or `alt`. Without them `Text` does the same.
    Char(char),
    Enter,
    Tab,
    Backspace,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    /// 1 to 12.
    F(u8),
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(default)]
pub struct Mods {
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
}

/// A terminal as a client holds it. Applying every `Update` in order gives what `Call::Open` would return.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Screen {
    pub frame: Frame,
    /// One for each row of `frame.size`, from the top.
    pub rows: Vec<Row>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Update {
    pub frame: Frame,
    /// The rows that changed, by their place on the screen.
    pub rows: Vec<(u16, Row)>,
}

/// All of a screen but its rows.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Frame {
    pub size: Size,
    /// An old card must never send Enter or Escape to the next prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dialog: Option<crate::RequestId>,
    /// The number of the first row. A line keeps its number while it moves up, and in the scrollback no other line ever
    /// has the same. All lines get new numbers when the daemon cannot tell which is which: after a new size, or when a
    /// program clears the scrollback.
    pub top: u64,
    /// `oldest..top` is the scrollback. What is there does not change any more.
    pub oldest: u64,
    /// `None` when the program hides it.
    pub cursor: Option<Cursor>,
    /// A full-screen program covers the lines, and its rows borrow their numbers. It has no scrollback, and the wheel is
    /// its own.
    pub alternate: bool,
    /// The program asked for the mouse, so the wheel is its own. A client keeps clicks and drags to itself.
    pub mouse: bool,
    /// The shell is gone. This is the last of it, and `Call::Open` starts a new one.
    pub ended: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    pub row: u16,
    pub column: u16,
    pub shape: Shape,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    Block,
    Underline,
    Beam,
}

/// Lines of the scrollback. The first one has the number `from`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Lines {
    pub from: u64,
    pub rows: Vec<Row>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Default, Hash)]
pub struct Row {
    /// From the first column on, without a gap. What is right of the last one is blank.
    pub runs: Vec<Run>,
    /// It goes on with the row above, which had no more room. Copied text has no line break there.
    #[serde(default, skip_serializing_if = "is_default")]
    pub continues: bool,
}

/// Text in one style. A character with combining marks is a run of its own. In every other run each character takes one
/// column, or two if it is `wide`. A tab takes one too, and the blanks from there to the next multiple of 8 belong to it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Hash)]
pub struct Run {
    pub text: String,
    /// All columns it takes.
    pub columns: u16,
    #[serde(default, skip_serializing_if = "is_default")]
    pub wide: bool,
    #[serde(default, skip_serializing_if = "is_default")]
    pub style: Style,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
#[serde(default)]
pub struct Style {
    /// `None` is the client's own colour, here and for `back`.
    #[serde(skip_serializing_if = "is_default")]
    pub fore: Option<Color>,
    #[serde(skip_serializing_if = "is_default")]
    pub back: Option<Color>,
    #[serde(skip_serializing_if = "is_default")]
    pub bold: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub dim: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub italic: bool,
    /// Drawn with `fore` and `back` exchanged.
    #[serde(skip_serializing_if = "is_default")]
    pub inverse: bool,
    /// Takes its place but is not drawn, for example a password.
    #[serde(skip_serializing_if = "is_default")]
    pub hidden: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub strike: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub underline: Option<Underline>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Underline {
    pub wavy: bool,
    /// `None` is the colour of the text.
    pub color: Option<Color>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Color {
    /// One of xterm's 256. The first 16 belong to the client's theme.
    Palette(u8),
    Rgb(u8, u8, u8),
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

impl Screen {
    pub fn apply(&mut self, update: Update) {
        let mut old = std::mem::take(&mut self.rows);
        let kept = (0..update.frame.size.rows).map(|row| {
            let at = self.frame.place(&update.frame, row);
            let row = at.and_then(|at| old.get_mut(at));
            row.map(std::mem::take).unwrap_or_default()
        });
        self.rows = kept.collect();
        for (at, row) in update.rows {
            if let Some(old) = self.rows.get_mut(usize::from(at)) {
                *old = row;
            }
        }
        self.frame = update.frame;
    }

    /// What makes `old` into this one. `None` if that is nothing.
    pub fn since(&self, old: &Self) -> Option<Update> {
        let rows = self.rows.iter().enumerate();
        let rows = rows.map(|(at, row)| (at as u16, row));
        let before = |at| old.rows.get(old.frame.place(&self.frame, at)?);
        let changed = rows.filter(|(at, row)| before(*at).unwrap_or(&BLANK) != *row);
        let update = Update {
            frame: self.frame,
            rows: changed.map(|(at, row)| (at, row.clone())).collect(),
        };
        (update.frame != old.frame || !update.rows.is_empty()).then_some(update)
    }
}

impl Frame {
    /// Which row here has the line that is in this row of the other one.
    fn place(&self, other: &Self, row: u16) -> Option<usize> {
        let line = other.top.checked_add(u64::from(row))?;
        usize::try_from(line.checked_sub(self.top)?).ok()
    }
}

const BLANK: Row = Row {
    runs: vec![],
    continues: false,
};

#[cfg(test)]
mod tests;

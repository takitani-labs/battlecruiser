use alacritty_terminal::term::TermMode;
use bc_proto::terminal::{Input, Key, Mods};

/// What xterm sends for it.
pub fn bytes(input: Input, mode: TermMode) -> Vec<u8> {
    let application = mode.contains(TermMode::APP_CURSOR);
    match input {
        Input::Text(text) => text.into_bytes(),
        Input::Key { key, mods } => press(key, mods, application).into_bytes(),
        Input::Paste(text) => paste(&text, mode.contains(TermMode::BRACKETED_PASTE)).into_bytes(),
        Input::Wheel {
            up,
            lines,
            column,
            row,
        } if mode.intersects(TermMode::MOUSE_MODE) => {
            turn(up, column, row, mode).repeat(lines.into())
        }
        Input::Wheel { up, lines, .. }
            if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) =>
        {
            let key = if up { Key::Up } else { Key::Down };
            let arrow = press(key, Mods::default(), application);
            arrow.repeat(lines.into()).into_bytes()
        }
        Input::Focus(on) if mode.contains(TermMode::FOCUS_IN_OUT) => {
            if on { b"\x1b[I" } else { b"\x1b[O" }.to_vec()
        }
        Input::Wheel { .. } | Input::Focus(_) => vec![],
    }
}

/// The wheel is two buttons of the mouse. They are pressed and never released.
fn turn(up: bool, column: u16, row: u16, mode: TermMode) -> Vec<u8> {
    let button = if up { 64 } else { 65 };
    let [column, row] = [column, row].map(|at| at.saturating_add(1));
    if mode.contains(TermMode::SGR_MOUSE) {
        return format!("\x1b[<{button};{column};{row}M").into_bytes();
    }
    // One byte for each, which goes no further.
    let byte = |n: u16| 32 + n.min(223) as u8;
    vec![0x1b, b'[', b'M', byte(button), byte(column), byte(row)]
}

fn press(key: Key, mods: Mods, application: bool) -> String {
    let code = 1 + u8::from(mods.shift) + 2 * u8::from(mods.alt) + 4 * u8::from(mods.ctrl);
    let letter = |last: char, application: bool| match (code, application) {
        (1, true) => format!("\x1bO{last}"),
        (1, false) => format!("\x1b[{last}"),
        _ => format!("\x1b[1;{code}{last}"),
    };
    let number = |n: u8| match code {
        1 => format!("\x1b[{n}~"),
        _ => format!("\x1b[{n};{code}~"),
    };
    let plain = |text: &str| format!("{}{text}", if mods.alt { "\x1b" } else { "" });
    match key {
        Key::Char(c) if mods.ctrl => plain(control(c).encode_utf8(&mut [0; 4])),
        Key::Char(c) if mods.shift => plain(&c.to_uppercase().to_string()),
        Key::Char(c) => plain(c.encode_utf8(&mut [0; 4])),
        Key::Enter => plain("\r"),
        Key::Tab if mods.shift => "\x1b[Z".into(),
        Key::Tab => plain("\t"),
        Key::Backspace => plain(if mods.ctrl { "\x08" } else { "\x7f" }),
        Key::Escape => plain("\x1b"),
        Key::Up => letter('A', application),
        Key::Down => letter('B', application),
        Key::Right => letter('C', application),
        Key::Left => letter('D', application),
        Key::Home => letter('H', application),
        Key::End => letter('F', application),
        Key::Insert => number(2),
        Key::Delete => number(3),
        Key::PageUp => number(5),
        Key::PageDown => number(6),
        Key::F(n @ 1..=4) => letter((b'O' + n).into(), true),
        Key::F(5) => number(15),
        Key::F(n @ 6..=10) => number(n + 11),
        Key::F(n @ 11..=12) => number(n + 12),
        Key::F(_) => String::new(),
    }
}

/// The character that a key makes together with Ctrl.
fn control(c: char) -> char {
    match c {
        ' ' | '@'..='~' => (c as u8 & 0x1f).into(),
        '2' => '\0',
        '3'..='7' => (c as u8 - b'3' + 0x1b).into(),
        '8' | '?' => '\x7f',
        '/' => '\x1f',
        _ => c,
    }
}

/// Without an escape the text cannot end the paste, and without control characters it cannot press keys.
pub(super) fn paste(text: &str, bracketed: bool) -> String {
    let text = text.replace("\r\n", "\n");
    let harmless = |c: &char| !c.is_control() || matches!(c, '\n' | '\r' | '\t');
    let text = text.chars().filter(harmless);
    if bracketed {
        let text: String = text.collect();
        format!("\x1b[200~{text}\x1b[201~")
    } else {
        // Enter.
        text.map(|c| if c == '\n' { '\r' } else { c }).collect()
    }
}

#[cfg(test)]
mod tests;

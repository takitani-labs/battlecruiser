use super::*;
use bc_proto::terminal::Key::*;

const NONE: Mods = Mods {
    shift: false,
    alt: false,
    ctrl: false,
};
const SHIFT: Mods = Mods {
    shift: true,
    ..NONE
};
const ALT: Mods = Mods { alt: true, ..NONE };
const CTRL: Mods = Mods { ctrl: true, ..NONE };
const ALL: Mods = Mods {
    shift: true,
    alt: true,
    ctrl: true,
};

fn send(input: Input, mode: TermMode) -> String {
    String::from_utf8(bytes(input, mode)).unwrap()
}

#[test]
fn keys_are_what_xterm_sends() {
    // The key, what it sends, and what it sends to a program that asked for application cursor keys.
    let table: &[(Key, Mods, &str, &str)] = &[
        (Up, NONE, "\x1b[A", "\x1bOA"),
        (Down, NONE, "\x1b[B", "\x1bOB"),
        (Right, NONE, "\x1b[C", "\x1bOC"),
        (Left, NONE, "\x1b[D", "\x1bOD"),
        (Home, NONE, "\x1b[H", "\x1bOH"),
        (End, NONE, "\x1b[F", "\x1bOF"),
        (Up, SHIFT, "\x1b[1;2A", "\x1b[1;2A"),
        (Down, ALT, "\x1b[1;3B", "\x1b[1;3B"),
        (Right, CTRL, "\x1b[1;5C", "\x1b[1;5C"),
        (Left, CTRL, "\x1b[1;5D", "\x1b[1;5D"),
        (Left, ALL, "\x1b[1;8D", "\x1b[1;8D"),
        (Home, SHIFT, "\x1b[1;2H", "\x1b[1;2H"),
        (End, CTRL, "\x1b[1;5F", "\x1b[1;5F"),
        (Insert, NONE, "\x1b[2~", "\x1b[2~"),
        (Delete, NONE, "\x1b[3~", "\x1b[3~"),
        (PageUp, NONE, "\x1b[5~", "\x1b[5~"),
        (PageDown, NONE, "\x1b[6~", "\x1b[6~"),
        (Insert, ALT, "\x1b[2;3~", "\x1b[2;3~"),
        (Delete, CTRL, "\x1b[3;5~", "\x1b[3;5~"),
        (PageUp, SHIFT, "\x1b[5;2~", "\x1b[5;2~"),
        (PageDown, CTRL, "\x1b[6;5~", "\x1b[6;5~"),
        (F(1), NONE, "\x1bOP", "\x1bOP"),
        (F(2), NONE, "\x1bOQ", "\x1bOQ"),
        (F(3), NONE, "\x1bOR", "\x1bOR"),
        (F(4), NONE, "\x1bOS", "\x1bOS"),
        (F(5), NONE, "\x1b[15~", "\x1b[15~"),
        (F(6), NONE, "\x1b[17~", "\x1b[17~"),
        (F(7), NONE, "\x1b[18~", "\x1b[18~"),
        (F(8), NONE, "\x1b[19~", "\x1b[19~"),
        (F(9), NONE, "\x1b[20~", "\x1b[20~"),
        (F(10), NONE, "\x1b[21~", "\x1b[21~"),
        (F(11), NONE, "\x1b[23~", "\x1b[23~"),
        (F(12), NONE, "\x1b[24~", "\x1b[24~"),
        (F(1), SHIFT, "\x1b[1;2P", "\x1b[1;2P"),
        (F(4), CTRL, "\x1b[1;5S", "\x1b[1;5S"),
        (F(5), SHIFT, "\x1b[15;2~", "\x1b[15;2~"),
        (F(12), ALL, "\x1b[24;8~", "\x1b[24;8~"),
        (Enter, NONE, "\r", "\r"),
        (Enter, ALT, "\x1b\r", "\x1b\r"),
        (Tab, NONE, "\t", "\t"),
        (Tab, SHIFT, "\x1b[Z", "\x1b[Z"),
        (Backspace, NONE, "\x7f", "\x7f"),
        (Backspace, ALT, "\x1b\x7f", "\x1b\x7f"),
        (Backspace, CTRL, "\x08", "\x08"),
        (Escape, NONE, "\x1b", "\x1b"),
        (Escape, ALT, "\x1b\x1b", "\x1b\x1b"),
        (Char('b'), NONE, "b", "b"),
        (Char('b'), SHIFT, "B", "B"),
        (Char('é'), SHIFT, "É", "É"),
        (Char('b'), ALT, "\x1bb", "\x1bb"),
        (Char('B'), ALT, "\x1bB", "\x1bB"),
        (Char('.'), ALT, "\x1b.", "\x1b."),
        (Char('b'), ALL, "\x1b\x02", "\x1b\x02"),
        (Char(' '), CTRL, "\0", "\0"),
        (Char('@'), CTRL, "\0", "\0"),
        (Char('['), CTRL, "\x1b", "\x1b"),
        (Char('\\'), CTRL, "\x1c", "\x1c"),
        (Char(']'), CTRL, "\x1d", "\x1d"),
        (Char('^'), CTRL, "\x1e", "\x1e"),
        (Char('_'), CTRL, "\x1f", "\x1f"),
        (Char('/'), CTRL, "\x1f", "\x1f"),
        (Char('?'), CTRL, "\x7f", "\x7f"),
        (Char('2'), CTRL, "\0", "\0"),
        (Char('3'), CTRL, "\x1b", "\x1b"),
        (Char('7'), CTRL, "\x1f", "\x1f"),
        (Char('8'), CTRL, "\x7f", "\x7f"),
        (Char('9'), CTRL, "9", "9"),
        (Char('é'), CTRL, "é", "é"),
        (F(0), NONE, "", ""),
        (F(13), NONE, "", ""),
        (F(255), ALL, "", ""),
    ];
    for &(key, mods, normal, application) in table {
        let input = Input::Key { key, mods };
        let sent = send(input.clone(), TermMode::default());
        assert_eq!(sent, normal, "{key:?} {mods:?}");
        assert_eq!(send(input, TermMode::APP_CURSOR), application, "{key:?}");
    }
    for (letter, code) in ('a'..='z').zip(1u8..) {
        for (key, mods) in [(letter, CTRL), (letter.to_ascii_uppercase(), CTRL)] {
            let key = Char(key);
            assert_eq!(bytes(Input::Key { key, mods }, TermMode::NONE), [code]);
        }
    }
}

#[test]
fn a_paste_cannot_leave_its_brackets_or_press_keys() {
    let paste = |text: &str, mode| send(Input::Paste(text.into()), mode);
    let on = TermMode::BRACKETED_PASTE;
    assert_eq!(paste("a\tb\r\nç\n", on), "\x1b[200~a\tb\nç\n\x1b[201~");
    assert_eq!(paste("a\tb\r\nç\n", TermMode::NONE), "a\tb\rç\r");
    for end in [
        "\x1b[201~",
        "\x1b[20\x1b[201~1~",
        "\x1b\x1b[201~[201~",
        "\u{9b}201~",
        "\x03\x04\x1b\x7f\0",
    ] {
        let sent = paste(&format!("ls{end}\nrm"), on);
        let inner = sent.strip_prefix("\x1b[200~").unwrap();
        let inner = inner.strip_suffix("\x1b[201~").unwrap();
        assert!(!inner.contains(|c: char| c.is_control() && c != '\n'));
        assert!(!paste(end, TermMode::NONE).contains(char::is_control));
    }
}

/// Three lines or turns over the tenth column of the fourth row.
fn turned(up: bool) -> Input {
    Input::Wheel {
        up,
        lines: 3,
        column: 9,
        row: 3,
    }
}

#[test]
fn the_wheel_moves_a_full_screen_program_only() {
    let wheel = |up, mode| send(turned(up), mode);
    let full = TermMode::default() | TermMode::ALT_SCREEN;
    assert_eq!(wheel(true, full), "\x1b[A\x1b[A\x1b[A");
    assert_eq!(
        wheel(false, full | TermMode::APP_CURSOR),
        "\x1bOB\x1bOB\x1bOB"
    );
    assert_eq!(wheel(true, TermMode::default()), "");
    // Less asks for this when it wants to be left alone.
    assert_eq!(wheel(true, full - TermMode::ALTERNATE_SCROLL), "");
}

#[test]
fn a_program_that_asked_for_the_mouse_has_the_wheel_as_that() {
    let full = TermMode::default() | TermMode::ALT_SCREEN | TermMode::APP_CURSOR;
    for asked in [
        TermMode::MOUSE_REPORT_CLICK,
        TermMode::MOUSE_DRAG,
        TermMode::MOUSE_MOTION,
    ] {
        for mode in [full | asked, TermMode::NONE | asked] {
            let wheel = |up| send(turned(up), mode | TermMode::SGR_MOUSE);
            assert_eq!(wheel(true), "\x1b[<64;10;4M".repeat(3));
            assert_eq!(wheel(false), "\x1b[<65;10;4M".repeat(3));
            assert_eq!(send(turned(true), mode), "\x1b[M`*$".repeat(3));
            assert_eq!(send(turned(false), mode), "\x1b[Ma*$".repeat(3));
        }
    }
    let far = Input::Wheel {
        up: true,
        lines: 1,
        column: u16::MAX,
        row: 222,
    };
    let sent = bytes(far.clone(), TermMode::MOUSE_DRAG);
    assert_eq!(sent, b"\x1b[M`\xff\xff");
    let sent = send(far, TermMode::MOUSE_DRAG | TermMode::SGR_MOUSE);
    assert_eq!(sent, "\x1b[<64;65535;223M");
}

#[test]
fn only_a_program_that_asked_hears_of_the_focus() {
    let asked = TermMode::default() | TermMode::FOCUS_IN_OUT;
    let focus = |on, mode| send(Input::Focus(on), mode);
    assert_eq!(focus(true, asked), "\x1b[I");
    assert_eq!(focus(false, asked), "\x1b[O");
    assert_eq!(focus(true, TermMode::default()), "");
    assert_eq!(focus(false, TermMode::default()), "");
}

#[test]
fn text_arrives_as_it_is() {
    assert_eq!(
        send(Input::Text("olá 你好".into()), TermMode::NONE),
        "olá 你好"
    );
}

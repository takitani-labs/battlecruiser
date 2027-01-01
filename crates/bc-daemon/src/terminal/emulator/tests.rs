use super::*;
use alacritty_terminal::index::Column;
use std::collections::HashMap;

fn emulator(columns: u16, rows: u16) -> Emulator {
    Emulator::new(fit(Size { columns, rows }))
}

fn text(row: &Row) -> String {
    row.runs.iter().map(|run| run.text.as_str()).collect()
}

fn texts(rows: &[Row]) -> Vec<String> {
    rows.iter().map(text).collect()
}

#[test]
fn program_status_is_bounded_and_separate_from_screen_text() {
    let mut e = emulator(80, 2);
    let mut seen = vec![];
    let mut report = |status: &[u8]| seen.push(status.to_vec());
    let bytes = b"text\x1b]7501;one\x1b\\\x1b]7501;two\x07\x1b]7501;cancel\x18\x1b]0;title\x07";
    for chunk in bytes.chunks(1) {
        assert!(e.feed_with_status(chunk, &mut report).is_empty());
    }
    e.feed_with_status(b"\x1b]7501;", &mut report);
    e.feed_with_status(&[b'x'; 100_000], &mut report);
    assert!(e.aside.len() <= STATUS_LIMIT + 1);
    e.feed_with_status(b"\x07!", &mut report);
    assert_eq!(seen, [b"one", b"two"]);
    assert_eq!(text(&e.screen().rows[0]), "text!");
}

/// All of it, in as many answers as that takes.
fn scrollback(emulator: &Emulator) -> Lines {
    let mut all = emulator.lines(0, u64::MAX);
    loop {
        let next = all.from + all.rows.len() as u64;
        let more = emulator.lines(next, u64::MAX).rows;
        if more.is_empty() {
            return all;
        }
        all.rows.extend(more);
    }
}

/// A small generator of numbers, the same ones on every machine.
struct Dice(u64);

impl Dice {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }

    fn one<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())]
    }
}

/// A piece of what a program could print.
fn piece(dice: &mut Dice) -> Vec<u8> {
    let words = [
        "a",
        "word ",
        "\t",
        "日本",
        "e\u{301}",
        "👍🏽",
        "━━",
        "   ",
        "x\u{200d}y",
        "が\u{3099}",
    ];
    let (n, m) = (dice.below(30), dice.below(30));
    let finals = b"ABCDEFGHJKLMPSTXZ@`adefr";
    match dice.below(22) {
        0..=4 => dice.one(&words).into(),
        5 => dice.one(&words).repeat(n).into(),
        6..=8 => "\r\n".into(),
        9 => "\n".repeat(n).into(),
        10 => format!("\x1b[{n}m").into(),
        11 => format!("\x1b[38;5;{};48;2;{n};{m};7m", n * m % 256).into(),
        12 => format!("\x1b[4:{};58;5;{m}m", n % 6).into(),
        13 => format!("\x1b[{n};{m}r").into(),
        14 => format!("\x1b[{n};{m}H").into(),
        15 | 16 => format!("\x1b[{n}{}", char::from(dice.one(finals))).into(),
        17 => dice
            .one(&[
                "\x1b[?1049h",
                "\x1b[?1049l",
                "\x1b[?1049l",
                "\x1bc",
                "\x1b[3J",
            ])
            .into(),
        18 => dice
            .one(&[
                "\x1b[?7l",
                "\x1b[?7h",
                "\x1b[4h",
                "\x1b[4l",
                "\x1b[?25l",
                "\x1b[?25h",
                "\x1b[?6h",
                "\x1b[?6l",
                "\x1b7",
                "\x1b8",
                "\x1bM",
                "\x1bD",
                "\x1b[2J",
                "\x1b#8",
            ])
            .into(),
        19 => format!("\x1b[{} q", n % 7).into(),
        20 => dice
            .one(&["\x1b[?2026h", "\x1b[?2026l", "\x1b[?2026l"])
            .into(),
        _ => (0..n).map(|_| dice.below(256) as u8).collect(),
    }
}

/// What the cells say, without asking `row`.
fn check_columns(emulator: &Emulator, rows: &[Row]) {
    let grid = emulator.term.grid();
    for (line, row) in rows.iter().enumerate() {
        let cells = &grid[Line(line as i32)];
        let mut column = 0;
        for run in &row.runs {
            let each = 1 + usize::from(run.wide);
            assert_eq!(usize::from(run.columns) % each, 0);
            let mut chars = run.text.chars();
            if usize::from(run.columns) == each {
                chars = chars.as_str()[..chars.next().unwrap().len_utf8()].chars();
            }
            assert!(!run.text.is_empty());
            for c in chars {
                let cell = &cells[Column(column)];
                assert!(
                    cell.c == c || c == ' ',
                    "{c:?} at {column}, not {:?}",
                    cell.c
                );
                assert!(!run.wide || cell.flags.contains(Flags::WIDE_CHAR));
                column += each;
            }
        }
        assert!(column <= grid.columns());
        let rest = (column..grid.columns()).map(|column| &cells[Column(column)]);
        for cell in rest {
            // Half of a wide character is nothing.
            let blank = matches!(cell.c, ' ' | '\t') || cell.flags.contains(Flags::WIDE_CHAR);
            assert!(blank, "{:?} is missing", cell.c);
        }
    }
}

/// `apply` and `since` over a connection.
fn send(from: &Screen, to: &mut Screen) {
    if let Some(update) = from.since(to) {
        let line = bc_proto::encode(&update);
        to.apply(serde_json::from_slice(&line).unwrap());
    }
}

#[test]
fn updates_add_up_to_the_screen_and_a_number_stays_with_its_line() {
    // In the last two a cleared line is used again and gets to the place of the one it was.
    for seed in (1..=400_u64).chain([1_339, 21_201]) {
        let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let size = |dice: &mut Dice| Size {
            columns: 2 + dice.below(40) as u16,
            rows: 1 + dice.below(12) as u16,
        };
        let mut emulator = Emulator::new(size(&mut dice));
        let mut clients = vec![Screen::default(); 3];
        let mut lines = HashMap::<u64, Row>::new();
        for _ in 0..60 {
            let mut output = vec![];
            for _ in 0..dice.below(12) {
                output.extend(piece(&mut dice));
            }
            if dice.below(12) == 0 {
                emulator.resize(size(&mut dice));
            }
            emulator.feed(&output);
            let screen = emulator.screen();
            assert_eq!(screen.rows.len(), usize::from(screen.frame.size.rows));
            check_columns(&emulator, &screen.rows);
            let client = dice.below(clients.len());
            send(&screen, &mut clients[client]);
            assert_eq!(clients[client], screen, "seed {seed}");
            assert_eq!(screen.since(&screen), None);

            let Frame { oldest, top, .. } = screen.frame;
            let scrollback = scrollback(&emulator);
            assert_eq!(scrollback.from, oldest);
            assert_eq!(scrollback.rows.len() as u64, top - oldest);
            for (number, row) in (oldest..).zip(scrollback.rows) {
                let known = lines.entry(number).or_insert_with(|| row.clone());
                // The place that a wide character left free becomes a blank when that is overwritten.
                let blank = text(&row) == text(known) + " ";
                assert!(
                    *known == row || blank,
                    "line {number}, seed {seed}: {known:?} {row:?}"
                );
            }
        }
        let mut fresh = Screen::default();
        send(&emulator.screen(), &mut fresh);
        for mut client in clients {
            send(&emulator.screen(), &mut client);
            assert_eq!(client, fresh);
        }
    }
}

#[test]
fn lines_keep_their_numbers_through_a_flood() {
    let mut dice = Dice(7);
    let mut emulator = emulator(20, 10);
    let output: String = (0..20_000).map(|n| format!("line {n}\r\n")).collect();
    let mut rest = output.as_bytes();
    while !rest.is_empty() {
        let n = (1 + dice.below(5_000)).min(rest.len());
        emulator.feed(&rest[..n]);
        rest = &rest[n..];
        let Frame { oldest, top, .. } = emulator.frame();
        assert_eq!(top - oldest, top.min(5_000));
    }
    let Frame { oldest, top, .. } = emulator.frame();
    assert_eq!((oldest, top), (14_991, 19_991));
    let some = emulator.lines(15_000, 15_003);
    assert_eq!(some.from, 15_000);
    assert_eq!(
        texts(&some.rows),
        ["line 15000", "line 15001", "line 15002"]
    );
    assert_eq!(emulator.lines(0, 14_993).rows.len(), 2);
    let most = emulator.lines(0, u64::MAX);
    assert_eq!((most.from, most.rows.len() as u64), (oldest, MAX_LINES));
    assert_eq!(emulator.lines(19_990, 30_000).rows.len(), 1);
    for (from, to) in [(0, 0), (30_000, 40_000), (15_002, 15_000), (u64::MAX, 0)] {
        assert!(emulator.lines(from, to).rows.is_empty());
    }
    let memory = emulator.term.grid().total_lines();
    assert!(memory <= ROOM + 10, "{memory} lines");
    // Every byte of a full read is a line.
    emulator.feed(&b"\n".repeat(65_536));
    assert_eq!(emulator.frame().top, 19_991 + 65_536);
}

#[test]
fn lines_get_new_numbers_when_it_is_not_certain_which_they_were() {
    let printed = |emulator: &mut Emulator, name: &str, n: usize| {
        let lines: String = (0..n).map(|n| format!("{name} {n}\r\n")).collect();
        emulator.feed(lines.as_bytes());
    };
    // Each forgets the lines and goes on with others before we look again.
    for clear in ["\x1b[H\x1b[2J\x1b[3J", "\x1bc"] {
        let mut emulator = emulator(20, 5);
        printed(&mut emulator, "before", 30);
        let before = emulator.frame();
        let after: String = (0..60).map(|n| format!("after {n}\r\n")).collect();
        emulator.feed(format!("{clear}{after}").as_bytes());
        let now = emulator.frame();
        assert!(now.oldest >= before.top + 5, "{now:?}");
        assert_eq!(text(&emulator.lines(0, u64::MAX).rows[0]), "after 0");
    }
    // Far more lines than bytes.
    let mut many = emulator(20, 50);
    printed(&mut many, "before", 60);
    let before = many.frame();
    many.feed("\x1b[50S".repeat(170).as_bytes());
    assert!(many.frame().oldest >= before.top + 50);

    let mut emulator = emulator(20, 5);
    printed(&mut emulator, "before", 30);
    let before = emulator.frame();
    emulator.resize(Size {
        columns: 21,
        rows: 5,
    });
    assert!(emulator.frame().oldest >= before.top + 5);
    // A full-screen program hides the lines, which are there again after it.
    printed(&mut emulator, "again", 30);
    let before = emulator.frame();
    emulator.feed(b"\x1b[?1049h\x1b[Hfull");
    let during = emulator.frame();
    assert!(during.alternate && during.oldest == during.top);
    assert!(emulator.lines(0, u64::MAX).rows.is_empty());
    emulator.feed(b"\x1b[?1049l");
    assert_eq!(emulator.frame(), before);
}

#[test]
fn wide_characters_and_marks_keep_their_columns() {
    let mut emulator = emulator(12, 3);
    emulator.feed("ab日本c\u{301}de\u{301}\u{302} が\u{3099}z".as_bytes());
    let run = |text: &str, columns, wide| Run {
        text: text.into(),
        columns,
        wide,
        style: Style::default(),
    };
    let screen = emulator.screen();
    assert_eq!(
        screen.rows[0].runs,
        [
            run("ab", 2, false),
            run("日本", 4, true),
            run("c\u{301}", 1, false),
            run("d", 1, false),
            run("e\u{301}\u{302}", 1, false),
            run(" ", 1, false),
            run("が\u{3099}", 2, true),
        ]
    );
    assert_eq!(screen.rows[1].runs, [run("z", 1, false)]);
    assert!(screen.rows[1].continues);
    // Half of one that is overwritten is blank.
    emulator.feed(b"\x1b[H\x1b[3Cx");
    assert!(text(&emulator.screen().rows[0]).starts_with("ab x本"));
    // A character can have any number of marks. A row does not become as long.
    emulator.feed(b"\x1b[2;1H");
    emulator.feed("\u{301}".repeat(100_000).as_bytes());
    let longest = emulator
        .screen()
        .rows
        .iter()
        .map(|row| text(row).len())
        .max();
    assert!(longest < Some(100));
    let marks = emulator.term.grid()[Line(1)][..]
        .iter()
        .map(|cell| cell.zerowidth().unwrap_or_default().len());
    assert_eq!(marks.max(), Some(MAX_MARKS));
    // Also on a wide one at the end of a row, which keeps its colour.
    emulator.feed("\x1b[3;11H\x1b[4;58;5;9m日".as_bytes());
    emulator.feed("\u{301}".repeat(1_000).as_bytes());
    let cell = &emulator.term.grid()[Line(2)][Column(10)];
    assert_eq!(cell.zerowidth().map(<[char]>::len), Some(MAX_MARKS));
    assert_eq!(cell.underline_color(), Some(ansi::Color::Indexed(9)));
}

#[test]
fn a_tab_is_one_with_the_blanks_after_it() {
    let mut emulator = emulator(20, 3);
    emulator.feed(b"\tcc -o x\r\nab\tc\t\r\n\t \t");
    let rows = texts(&emulator.screen().rows);
    assert_eq!(rows, ["\t       cc -o x", "ab\t     c", ""]);
    assert_eq!(emulator.screen().rows[0].runs[0].columns, 15);
}

#[test]
fn a_row_says_that_it_continues_the_one_above() {
    let mut emulator = emulator(5, 3);
    emulator.feed("one two  t\r\n日本日\r\n\r\nend".as_bytes());
    let mut rows = emulator.lines(0, u64::MAX).rows;
    rows.extend(emulator.screen().rows);
    let rows: Vec<_> = rows.iter().map(|row| (text(row), row.continues)).collect();
    let expected = [
        ("one t", false),
        ("wo  t", true),
        ("日本", false),
        ("日", true),
        ("", false),
        ("end", false),
    ];
    assert!(
        rows.iter()
            .map(|(text, on)| (text.as_str(), *on))
            .eq(expected),
        "{rows:?}"
    );
}

#[test]
fn the_oldest_line_says_so_too() {
    let mut emulator = emulator(5, 3);
    emulator.feed("one two\r\n".repeat(4_000).as_bytes());
    for _ in 0..4 {
        let oldest = &emulator.lines(0, u64::MAX).rows[0];
        assert_eq!(oldest.continues, text(oldest) == "wo");
        emulator.feed(b"\n");
    }
}

#[test]
fn styles_and_colours() {
    let mut emulator = emulator(40, 2);
    let styled = |emulator: &mut Emulator, codes: &str| {
        emulator.feed(format!("\x1b[H\x1b[0;{codes}mx").as_bytes());
        emulator.screen().rows[0].runs[0].style
    };
    let plain = Style::default();
    let palette = |n| Some(Color::Palette(n));
    let line = |wavy, color| Some(Underline { wavy, color });
    for (codes, style) in [
        ("0", plain),
        (
            "1",
            Style {
                bold: true,
                ..plain
            },
        ),
        ("2", Style { dim: true, ..plain }),
        (
            "3",
            Style {
                italic: true,
                ..plain
            },
        ),
        (
            "7",
            Style {
                inverse: true,
                ..plain
            },
        ),
        (
            "8",
            Style {
                hidden: true,
                ..plain
            },
        ),
        (
            "9",
            Style {
                strike: true,
                ..plain
            },
        ),
        (
            "4",
            Style {
                underline: line(false, None),
                ..plain
            },
        ),
        (
            "4:3;58:5:9",
            Style {
                underline: line(true, palette(9)),
                ..plain
            },
        ),
        (
            "31;42",
            Style {
                fore: palette(1),
                back: palette(2),
                ..plain
            },
        ),
        (
            "91;102",
            Style {
                fore: palette(9),
                back: palette(10),
                ..plain
            },
        ),
        (
            "38;5;200",
            Style {
                fore: palette(200),
                ..plain
            },
        ),
        (
            "48;2;1;2;3",
            Style {
                back: Some(Color::Rgb(1, 2, 3)),
                ..plain
            },
        ),
    ] {
        assert_eq!(styled(&mut emulator, codes), style, "{codes}");
    }
    // A coloured blank is not nothing.
    let mut emulator = Emulator::new(emulator.size());
    emulator.feed(b"\x1b[44m \x1b[0m  \x1b[4m \x1b[0m   ");
    let columns = emulator.screen().rows[0]
        .runs
        .iter()
        .map(|run| run.columns)
        .sum::<u16>();
    assert_eq!(columns, 4);
}

#[test]
fn the_cursor_is_where_and_what_the_program_wants() {
    let mut emulator = emulator(10, 4);
    let cursor = |row, column, shape| Some(Cursor { row, column, shape });
    assert_eq!(emulator.frame().cursor, cursor(0, 0, Shape::Block));
    emulator.feed(b"\x1b[5 q\x1b[3;4H");
    assert_eq!(emulator.frame().cursor, cursor(2, 3, Shape::Beam));
    emulator.feed(b"\x1b[4 q0123456789");
    assert_eq!(emulator.frame().cursor, cursor(3, 3, Shape::Underline));
    emulator.feed(b"\x1b[?25l");
    assert_eq!(emulator.frame().cursor, None);
}

#[test]
fn a_program_gets_its_answers_and_nothing_else() {
    let emulator = &mut emulator(80, 24);
    let mut answer = |asked: &str| String::from_utf8(emulator.feed(asked.as_bytes())).unwrap();
    assert_eq!(answer("\x1b[6n"), "\x1b[1;1R");
    assert_eq!(answer("\x1b[c"), "\x1b[?6c");
    assert_eq!(answer("\x1b[18t"), "\x1b[8;24;80t");
    // A colour that no window has told, the clipboard, the title, the keyboard protocol of kitty.
    for asked in [
        "\x1b]11;?\x07",
        "\x1b]52;c;?\x07",
        "\x1b]52;c;aGk=\x07",
        "\x1b[21t",
        "\x1b[>1u\x1b[?u",
    ] {
        assert_eq!(answer(asked), "", "{asked:?}");
    }
}

#[test]
fn a_program_can_ask_for_the_colours_of_text_and_ground() {
    let mut emulator = emulator(80, 24);
    emulator.colors(Colors {
        text: [0x10, 0x20, 0x30],
        ground: [0xf0, 0xe0, 0xd0],
    });
    let text = "\x1b]10;rgb:1010/2020/3030";
    let ground = "\x1b]11;rgb:f0f0/e0e0/d0d0";
    for (asked, answer) in [
        ("\x1b]10;?\x07", format!("{text}\x07")),
        ("\x1b]11;?\x1b\\", format!("{ground}\x1b\\")),
        // The answer to a question that every terminal knows comes after it.
        ("\x1b]11;?\x07\x1b[c", format!("{ground}\x07\x1b[?6c")),
        // It gets the colours, but cannot change them.
        ("\x1b]11;#ffffff\x07\x1b]11;?\x07", format!("{ground}\x07")),
        (
            "\x1b]11;?\x18\x1b]12;?\x07\x1b]11;?;?\x07\x1b]4;1;?\x07",
            "".into(),
        ),
        ("\x1b]2;10;?\x07\x1b]\x07\x1b]110;?\x07", "".into()),
    ] {
        for cut in 0..=asked.len() {
            let (one, two) = asked.as_bytes().split_at(cut);
            let answers = [emulator.feed(one), emulator.feed(two)].concat();
            assert_eq!(
                String::from_utf8(answers).unwrap(),
                answer,
                "{asked:?}, {cut}"
            );
        }
    }
}

#[test]
fn output_that_is_held_shows_at_once_or_after_its_time() {
    let mut emulator = emulator(20, 2);
    emulator.feed(b"\x1b[?2026hone");
    assert_eq!(texts(&emulator.screen().rows), ["", ""]);
    assert!(emulator.held_until().is_some());
    assert_eq!(emulator.feed(b"\x1b[6n"), b"");
    // The program waits for this one.
    assert_eq!(emulator.release(), b"\x1b[1;4R");
    assert_eq!(texts(&emulator.screen().rows), ["one", ""]);
    assert_eq!(emulator.held_until(), None);
    emulator.feed(b"\x1b[?2026h two\x1b[?2026l three");
    assert_eq!(texts(&emulator.screen().rows), ["one two three", ""]);
}

#[test]
fn text_can_come_in_any_pieces() {
    let line = "déjà vu, 日本語 👍🏽 e\u{301}\x1b[31mà\x1b[m\r\n".repeat(200);
    let mut whole = emulator(60, 5);
    whole.feed(line.as_bytes());
    assert!(text(&whole.screen().rows[0]).starts_with("déjà vu, 日本語"));
    for size in 1..12 {
        let mut pieces = emulator(60, 5);
        for piece in line.as_bytes().chunks(size) {
            pieces.feed(piece);
        }
        assert_eq!(pieces.screen(), whole.screen());
        assert_eq!(pieces.lines(0, 999), whole.lines(0, 999));
    }
    // What is no text is shown as that, and does not hold up what follows.
    whole.feed(b"\x1b[2J\x1b[H\xf0\x9f\xffa\xe3b\xc3");
    assert_eq!(text(&whole.screen().rows[0]), "\u{fffd}\u{fffd}a\u{fffd}b");
    whole.feed(b"c");
    assert_eq!(
        text(&whole.screen().rows[0]),
        "\u{fffd}\u{fffd}a\u{fffd}b\u{fffd}c"
    );
}

#[test]
fn what_is_not_for_the_screen_is_left_out() {
    let asides = [
        "\x1b]0;a title\x07",
        "\x1b]2;um título\x1b\\",
        "\x1b]8;;http://localhost\x1b\\",
        "\x1b]52;c;aGk=\x18",
        "\x1b]4;1;#102030\x1a",
        "\x1b\x1b]11;#405060\x07",
        "\x1b\r\x7f\u{80}]0;x\x07",
        "\x1b]0;x\x1b[31m",
        "\x1b ]0;x\x07",
        "\x1b[3]0;x\x07",
        "\x1b]",
    ];
    // The screen is the same as that of a terminal which gets everything, and in one piece.
    for seed in 1..=300 {
        let mut dice = Dice(seed);
        let (mut all, mut ours) = (vec![], emulator(30, 8));
        for _ in 0..60 {
            let next = match dice.below(3) {
                0 => dice.one(&asides).into(),
                _ => piece(&mut dice),
            };
            all.extend(&next);
            let cut = dice.below(next.len() + 1);
            ours.feed(&next[..cut]);
            ours.feed(&next[cut..]);
        }
        let mut theirs = Term::new(Config::default(), &Area(ours.size()), Answers::default());
        let mut parser: Processor = Processor::new();
        parser.advance(&mut theirs, &all);
        parser.stop_sync(&mut theirs);
        // Ends a character that has only begun.
        ours.feed(b"\x18");
        ours.release();
        parser.advance(&mut theirs, b"\x18");
        let shown = |term: &Term<Answers>| {
            let cells = term.grid().display_iter();
            let cells = cells.map(|cell| (cell.c, cell.fg, cell.bg, cell.flags));
            (cells.collect::<Vec<_>>(), term.grid().cursor.point)
        };
        assert_eq!(shown(&ours.term), shown(&theirs), "seed {seed}");
    }
}

#[test]
fn any_size_can_be_asked_for() {
    for side in [0, 1, 2, 999, 1_000, 1_001, u16::MAX] {
        let size = |columns, rows| Size { columns, rows };
        for size in [size(side, 24), size(80, side)] {
            let mut emulator = Emulator::new(fit(size));
            emulator.feed("日本 and more\r\n".repeat(30).as_bytes());
            emulator.resize(self::Size {
                columns: 80,
                rows: 24,
            });
            emulator.resize(fit(size));
            assert_eq!(emulator.size(), fit(size));
            assert_eq!(emulator.screen().rows.len(), usize::from(fit(size).rows));
        }
    }
}

/// To another process and back.
fn handed(emulator: Emulator) -> Emulator {
    let kept = serde_json::to_vec(&emulator.leave()).unwrap();
    Emulator::take(serde_json::from_slice(&kept).unwrap())
}

#[test]
fn another_process_goes_on_with_the_same_screen() {
    for seed in 1..=400_u64 {
        let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let size = fit(Size {
            columns: 2 + dice.below(40) as u16,
            rows: 1 + dice.below(12) as u16,
        });
        let [mut stays, mut goes] = [(); 2].map(|()| Emulator::new(size));
        for _ in 0..30 {
            let mut output = vec![];
            for _ in 0..dice.below(12) {
                let next = piece(&mut dice);
                // What only the next characters show does not go along: a saved cursor, where the origin is, a place
                // that a wide character left free and that others are pushed into.
                let hidden =
                    ["\x1b7", "\x1b8", "\x1b[?6h", "\x1b[?6l", "\x1b[4h"].map(str::as_bytes);
                let below = |region: &str| {
                    let first = region.trim_start_matches("\x1b[").split(';').next();
                    first.and_then(|first| first.parse().ok()) > Some(size.rows)
                };
                let next = match std::str::from_utf8(&next) {
                    Ok(text) if text.ends_with('r') && below(text) => vec![],
                    Ok(_) => next,
                    Err(_) => vec![],
                };
                if !hidden.contains(&&next[..]) {
                    output.extend(next);
                }
            }
            for emulator in [&mut stays, &mut goes] {
                emulator.feed(&output);
                emulator.release();
            }
            let all = |emulator: &Emulator| {
                let (mut screen, lines) = (emulator.screen(), scrollback(emulator));
                // Blanks count when the line goes on, and below the last row nothing says that.
                screen.rows.iter_mut().for_each(|row| trim(&mut row.runs));
                (screen, lines)
            };
            let was = all(&goes);
            goes = handed(goes);
            let mut now = all(&goes);
            if now.0.frame.alternate {
                assert!(now.0.frame.top >= was.0.frame.top);
                (now.0.frame.top, now.0.frame.oldest) = (was.0.frame.top, was.0.frame.oldest);
                now.1.from = was.1.from;
            }
            assert_eq!(now, was, "seed {seed}");
            // Lines can get new numbers. Of some blanks nobody could see what they are until something else changes.
            let looks = |emulator: &Emulator| {
                let mut screen = emulator.screen();
                screen.frame.top -= std::mem::take(&mut screen.frame.oldest);
                for row in &mut screen.rows {
                    row.continues = false;
                    row.runs.retain(|run| !run.text.trim().is_empty());
                    for run in &mut row.runs {
                        run.text = run.text.replace('\t', " ").trim_end().into();
                        run.columns = 0;
                        // It can be set before there is a line.
                        let line = run.style.underline.as_mut();
                        line.into_iter().for_each(|line| line.color = None);
                    }
                }
                screen
            };
            let (one, other) = (looks(&stays), looks(&goes));
            assert_eq!(one.frame.cursor, other.frame.cursor, "seed {seed}");
            assert_eq!(texts(&one.rows), texts(&other.rows), "seed {seed}");
            assert_eq!(one, other, "seed {seed}");
            assert_eq!(stays.mode(), goes.mode(), "seed {seed}");
        }
        // Whatever it was, a new shell can start under it.
        let size = fit(Size {
            columns: 2 + dice.below(40) as u16,
            rows: 1 + dice.below(12) as u16,
        });
        let kept = serde_json::to_vec(&goes.leave()).unwrap();
        let mut next = Emulator::under(serde_json::from_slice(&kept).unwrap(), size);
        let new = Emulator::new(size);
        assert_eq!((next.size(), next.mode()), (size, new.mode()));
        next.feed(b"\x1b[Hne");
        assert_eq!(texts(&next.screen().rows)[0].get(..2), Some("ne"));
    }
}

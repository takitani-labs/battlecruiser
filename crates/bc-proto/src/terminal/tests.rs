use super::*;
use serde_json::{from_value, json, to_value};

/// A screen of `rows` rows after `printed` lines. Every seventh line continues.
fn screen(printed: u64, rows: u16) -> Screen {
    let top = printed.saturating_sub(rows.into());
    let line = |number: u64| Row {
        runs: vec![Run {
            text: format!("line {number}"),
            columns: 4 + number.to_string().len() as u16,
            wide: false,
            style: Style::default(),
        }],
        continues: number.is_multiple_of(7),
    };
    let rows = (top..top + u64::from(rows)).map(|n| if n < printed { line(n) } else { BLANK });
    let rows: Vec<_> = rows.collect();
    Screen {
        frame: Frame {
            size: Size {
                columns: 80,
                rows: rows.len() as u16,
            },
            top,
            ..Frame::default()
        },
        rows,
    }
}

#[test]
fn an_update_makes_the_old_screen_into_the_new_one() {
    let sizes = [0, 1, 24, 60];
    let printed = [0, 3, 23, 24, 25, 40, 100, 5_000];
    let screens = sizes.map(|rows| printed.map(|n| screen(n, rows)));
    for old in screens.iter().flatten() {
        for new in screens.iter().flatten() {
            let mut folded = old.clone();
            match new.since(old) {
                Some(update) => folded.apply(update),
                None => assert_eq!(old, new),
            }
            assert_eq!(folded, *new);
        }
    }
}

#[test]
fn a_line_that_only_moved_is_not_sent_again() {
    let changed = |old: &Screen, new: &Screen| {
        let update = new.since(old).unwrap();
        update.rows.iter().map(|(at, _)| *at).collect::<Vec<_>>()
    };
    assert_eq!(changed(&screen(100, 24), &screen(103, 24)), [21, 22, 23]);
    assert_eq!(changed(&screen(100, 24), &screen(100, 26)), [0, 1]);
    // Blank rows are not worth a word.
    assert_eq!(changed(&Screen::default(), &screen(2, 1_000)), [0, 1]);

    let old = screen(100, 24);
    let mut new = old.clone();
    new.frame.cursor = Some(Cursor {
        row: 1,
        column: 2,
        shape: Shape::Beam,
    });
    assert_eq!(changed(&old, &new), [0; 0]);
    assert_eq!(new.since(&new), None);
}

#[test]
fn an_update_that_makes_no_sense_does_no_harm() {
    let mut held = screen(100, 24);
    for (top, rows) in [(u64::MAX, 24), (0, u16::MAX), (99, 0), (u64::MAX - 3, 9)] {
        let mut frame = held.frame;
        frame.top = top;
        frame.size.rows = rows;
        held.apply(Update {
            frame,
            rows: vec![(u16::MAX, BLANK), (0, BLANK)],
        });
        assert_eq!(held.rows.len(), usize::from(rows));
        assert_eq!(held.since(&held), None);
    }
}

#[test]
fn what_goes_over_the_socket_is_short() {
    let plain = Run {
        text: "ok".into(),
        columns: 2,
        wide: false,
        style: Style::default(),
    };
    let row = Row {
        runs: vec![
            plain.clone(),
            Run {
                style: Style {
                    fore: Some(Color::Palette(1)),
                    back: Some(Color::Rgb(1, 2, 3)),
                    bold: true,
                    ..Style::default()
                },
                ..plain
            },
        ],
        continues: false,
    };
    let sent = json!({"runs": [
        {"text": "ok", "columns": 2},
        {"text": "ok", "columns": 2, "style":
            {"fore": {"palette": 1}, "back": {"rgb": [1, 2, 3]}, "bold": true}},
    ]});
    assert_eq!(to_value(&row).unwrap(), sent);
    assert_eq!(from_value::<Row>(sent).unwrap(), row);

    let key = |key, mods| Call::Input(Input::Key { key, mods });
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    for (call, sent) in [
        (
            key(Key::Char('c'), ctrl),
            json!({"input": {"key": {"key": {"char": "c"}, "mods": {"ctrl": true}}}}),
        ),
        (
            key(Key::PageUp, Mods::default()),
            json!({"input": {"key": {"key": "page_up"}}}),
        ),
        (Call::Next, json!("next")),
    ] {
        assert_eq!(from_value::<Call>(sent).unwrap(), call);
    }
}

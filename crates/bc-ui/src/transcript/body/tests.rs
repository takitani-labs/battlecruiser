use super::*;

fn text_rows(kind: Format, source: &str) -> Vec<Line> {
    super::text_rows(kind, source, Language::Plain)
}

#[test]
fn widths_count_tabs_and_wide_characters_after_the_diff_sign() {
    let line = "123\t界\te\u{301}\t界界";
    let diff = Body::new(Format::Diff, format!("@@ -1 +1 @@\n+{line}"));
    assert_eq!(diff.columns, 16);
    assert_eq!(Body::new(Format::Output, line.into()).columns, 16);
    let doc = Document::parse(&format!("```\n{line}\n```"), Checkpoint::default());
    assert!(matches!(
        doc.rows[0].shape,
        super::super::document::Shape::Code { columns: 16, .. }
    ));
}

#[test]
fn preview_retains_the_output_tail_and_every_other_head() {
    let source: String = (1..=4312).map(|i| format!("line {i}\n")).collect();
    for kind in [
        Format::Output,
        Format::Plain,
        Format::Command,
        Format::Source { from: 2 },
        Format::Diff,
        Format::Markdown,
    ] {
        let body = Body::new(kind, source.clone());
        assert_eq!(body.lines, 4312);
        let (start, visible) = body.visible(kind, false);
        if kind == Format::Markdown {
            assert!(
                matches!(visible.last().unwrap().as_ref(), Content::Markdown(s) if s.text.text.ends_with("line 40"))
            );
        } else {
            assert_eq!(visible.len(), 40);
            assert_eq!(start, if kind == Format::Output { 4272 } else { 0 });
            assert_eq!(body.visible(kind, true).1.len(), 4312);
        }
    }
}

#[test]
fn diff_hunks_numbers_and_utf8_changes() {
    let rows = text_rows(
        Format::Diff,
        "@@ -13,2 +16,3 @@ f\n same\n-café!\n+capô!\n+added\n@@ -9 +2 @@\n x",
    );
    assert_eq!((rows[1].old, rows[1].new), (Some(13), Some(16)));
    assert_eq!((rows[2].old, rows[2].new), (Some(14), None));
    assert_eq!((rows[3].old, rows[3].new), (None, Some(17)));
    assert_eq!(&rows[2].text[rows[2].change.clone().unwrap()], "fé");
    assert_eq!(&rows[3].text[rows[3].change.clone().unwrap()], "pô");
    assert_eq!((rows[6].old, rows[6].new), (Some(9), Some(2)));
    assert_eq!(
        text_rows(Format::Source { from: 999 }, "a\nb")[1].new,
        Some(1000)
    );
    let named = text_rows(Format::Diff, "a.rs (new)\n@@ -0,0 +1 @@\n+a");
    let kinds: Vec<_> = named.iter().map(|line| (line.kind, line.sign)).collect();
    let diff = |sign| (Format::Diff, sign);
    assert_eq!(kinds, [(Format::Plain, None), diff(None), diff(Some('+'))]);
    let _ = text_rows(
        Format::Diff,
        "@@ -18446744073709551615 +1 @@\n-a\n-b\n+b\n@@ junk\n-",
    );
}

#[test]
fn a_change_without_a_place_has_signs_and_no_numbers() {
    let source = "@@\n-one\n+two\n@@\n same\n+three";
    let rows = text_rows(Format::Diff, source);
    let signs: Vec<_> = rows.iter().map(|line| line.sign).collect();
    let (old, new, same) = (Some('-'), Some('+'), Some(' '));
    assert_eq!(signs, [None, old, new, None, same, new]);
    assert!(rows.iter().all(|line| line.kind == Format::Diff));
    assert!(rows.iter().all(|line| (line.old, line.new) == (None, None)));
    assert_eq!(rows[1].change, Some(1..4));

    let numbers = |kind, source: &str| Body::new(kind, source.into()).numbers;
    assert!(!numbers(Format::Diff, source));
    assert!(numbers(Format::Diff, "@@ -1 +1 @@\n-one\n+two"));
    assert!(numbers(Format::Source { from: 1 }, "one"));
}

#[test]
fn names_the_file_and_how_much_was_cut() {
    let mut part = Part {
        format: Format::Output,
        before: 0,
        bytes: 262144,
        total: 1_258_291,
        file: Some("log".into()),
        picture: None,
    };
    assert_eq!(
        below(&part).unwrap(),
        "Cut here: 256 KB of 1.2 MB are kept. The whole text is in log."
    );
    assert!(above(&part, 0).is_none() && !is_tail(&part));
    part.before = part.total - part.bytes;
    assert!(below(&part).is_none() && is_tail(&part));
    assert_eq!(
        above(&part, part.before).unwrap(),
        "Cut here: 973 KB came before this. The whole text is in log."
    );
    part.file = None;
    assert!(below(&part).is_none() && is_tail(&part));
    let above = above(&part, part.before).unwrap();
    assert_eq!(above, "Cut here: 973 KB came before this.");
    part.total = u64::MAX;
    part.before = u64::MAX;
    assert!(below(&part).is_none());
}

#[test]
fn a_line_keeps_its_number_when_others_above_it_go() {
    let source = |lines: Range<usize>| lines.map(|n| format!("line {n}\n")).collect::<String>();
    let numbers = |body: &Body| (body.first, body.first + body.lines);
    let first = Body::tail(source(0..3000), 0);
    let after = |old: &Body, lines: Range<usize>, before: u64| {
        let mut new = Body::tail(source(lines), before);
        new.go_on_from(old);
        new
    };
    let grown = after(&first, 0..3100, 0);
    assert_eq!(numbers(&grown), (0, 3100));
    let cut = after(&grown, 700..3400, 5593);
    assert_eq!(numbers(&cut), (700, 3400));
    // Its end is far from what was there, so nothing of that is left.
    let far = after(&cut, 90_000..90_010, 900_000);
    assert_eq!(numbers(&far), (3400, 3410));
    // The program wrote its file anew.
    let mut new = Body::tail("\u{e4}".repeat(2000), 0);
    new.go_on_from(&far);
    assert_eq!(numbers(&new), (3410, 3411));
    let mut none = Body::tail(String::new(), 7);
    none.go_on_from(&new);
    assert_eq!(none.lines, 0);
}

#[test]
fn a_carriage_return_is_told_only_of_lines_that_were_added_or_removed() {
    let source = "@@ -1,3 +1,4 @@\r\n same\r\n-one\r\n+one\n+two\r\n+\r\n+cut\r";
    let plain = source.replace("\r\n", "\n");
    for kind in [
        Format::Diff,
        Format::Output,
        Format::Plain,
        Format::Command,
        Format::Source { from: 7 },
    ] {
        let mut rows = text_rows(kind, source);
        let returns: Vec<_> = rows.iter().map(|line| line.returns).collect();
        let diff = kind == Format::Diff;
        let expected = [false, false, diff, false, diff, diff, false];
        assert_eq!(returns, expected, "{kind:?}");
        // Without that they are the lines that they are without any.
        rows.iter_mut().for_each(|line| line.returns = false);
        assert_eq!(rows, text_rows(kind, &plain), "{kind:?}");
        assert_eq!(rows[6].text, "+cut\r");
    }
    let columns = |source: &str| Body::new(Format::Diff, source.into()).columns;
    assert_eq!(columns("@@ -1 +1 @@\n+one two three\n"), 13);
    assert_eq!(columns("@@ -1 +1 @@\n+one two three\r\n"), 14);
}

fn tokens(line: &Line) -> Vec<(&str, crate::code::Token)> {
    line.tokens
        .iter()
        .map(|s| (&line.text[s.range()], s.token))
        .collect()
}

#[test]
fn a_cut_command_is_read_as_one_line() {
    use crate::code::Token::{Call, Option as Flag, Text};
    let source = format!("git commit -m \"{}\" && git push", "界".repeat(800));
    let rows = text_rows(Format::Command, &source);
    assert_eq!(rows.len(), 2);
    assert!(rows[1].continued);
    let start = tokens(&rows[0]);
    assert_eq!(start[0..2], [("git", Call), ("-m", Flag)]);
    assert_eq!(start[2].1, Text);
    let rest = tokens(&rows[1]);
    assert_eq!(rest[0].1, Text);
    assert_eq!(rest[2], ("git", Call));
    assert_eq!(
        format!("{}{}", start[2].0, rest[0].0),
        format!("\"{}\"", "界".repeat(800))
    );
}

#[test]
fn source_uses_the_file_language_but_output_stays_plain() {
    use crate::code::Token::{Call, Word};
    let source = "fn hello() {}";
    for kind in [Format::Source { from: 8 }, Format::Output, Format::Plain] {
        let lines = super::text_rows(kind, source, Language::Rust);
        if matches!(kind, Format::Source { .. }) {
            assert_eq!(tokens(&lines[0]), [("fn", Word), ("hello", Call)]);
        } else {
            assert!(lines[0].tokens.is_empty());
        }
        assert!(text_rows(kind, source)[0].tokens.is_empty());
    }
}

#[test]
fn each_diff_side_has_its_own_comments_and_hunks() {
    use crate::code::Token::{Comment, Word};
    let source = "@@\n-/*\n+let a\n let b\n-let c\n+/*\n let d\n-*/\n+let e\n@@\n-let f\n+let g";
    let rows = super::text_rows(Format::Diff, source, Language::Rust);
    for i in [2, 3, 10, 11] {
        assert_eq!(tokens(&rows[i]), [("let", Word)]);
    }
    for i in [1, 4, 5, 6, 7, 8] {
        assert_eq!(tokens(&rows[i]), [(&rows[i].text[1..], Comment)]);
    }
    for name in ["src/a.rs", "src/a.rs (new)", "src/my a,b.rs (new)"] {
        let rows = text_rows(Format::Diff, &format!("{name}\n@@\n+let foo"));
        assert!(rows[0].tokens.is_empty() && rows[1].tokens.is_empty());
        assert_eq!(tokens(&rows[2]), [("let", Word)]);
    }
    assert!(
        text_rows(Format::Diff, "a.txt\n@@\n+let x")[2]
            .tokens
            .is_empty()
    );
}

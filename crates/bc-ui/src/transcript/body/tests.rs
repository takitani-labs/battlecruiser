use super::*;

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
        bytes: 262144,
        total: 1_258_291,
        file: Some("log".into()),
    };
    assert_eq!(
        hint(&part).unwrap(),
        "Cut here: 256 KB of 1.2 MB are kept. The whole text is in log."
    );
    part.total = part.bytes;
    assert_eq!(hint(&part).unwrap(), "Its output is in log.");
    part.format = Format::Diff;
    assert!(hint(&part).is_none());
}

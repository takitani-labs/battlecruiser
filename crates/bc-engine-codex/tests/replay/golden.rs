use super::{Mode, Step, fixtures, replay};
use bc_engine::{Event, Key, NewPicture};
use bc_proto::Content;
use serde_json::Value;
use std::fmt::Write;
use std::fs;
use std::path::Path;

fn sent(line: &str) -> String {
    let mut sent: Value = serde_json::from_str(line).unwrap();
    let input = sent.pointer_mut("/params/input");
    for block in input.and_then(Value::as_array_mut).into_iter().flatten() {
        if let Some(url) = block["url"].as_str() {
            let (kind, data) = url.split_once(',').unwrap();
            block["url"] = format!("{kind},… ({} bytes)", data.len()).into();
        }
    }
    sent.to_string()
}

/// Without what the picture holds.
fn short(mut picture: NewPicture) -> NewPicture {
    if let NewPicture::Sent { base64, .. } = &mut picture {
        *base64 = format!("… ({} bytes)", base64.len());
    }
    picture
}

fn show(event: Event) -> String {
    let mut out = String::new();
    match event {
        Event::Models(models) => {
            out.push_str("Models");
            for m in models {
                write!(out, " {} {:?} [{}]", m.id, m.name, m.efforts.join(" ")).unwrap();
            }
        }
        Event::Item {
            key,
            parent,
            status,
            content,
            parts,
        } => {
            write!(out, "#{}", key.0).unwrap();
            if let Some(p) = parent {
                write!(out, " in #{}", p.0).unwrap();
            }
            write!(out, " {status:?} ").unwrap();
            match content {
                Content::Tool(t) => {
                    let words = (t.label, t.detail, t.note);
                    write!(out, "{} {:?} {words:?}", t.name, t.kind).unwrap();
                    if let Some(c) = t.changed {
                        write!(out, " +{} -{}", c.added, c.removed).unwrap();
                    }
                }
                other => write!(out, "{other:?}").unwrap(),
            }
            if parts.is_some() {
                out.push_str(" |");
            }
            for p in parts.into_iter().flatten() {
                if let Some(picture) = p.picture {
                    write!(out, " {:?}", short(picture)).unwrap();
                    continue;
                }
                assert!(p.total.is_none() && p.file.is_none());
                write!(out, " {:?} {:?}", p.format, p.text).unwrap();
            }
        }
        other => write!(out, "{other:?}").unwrap(),
    }
    out
}

pub fn listing(steps: Vec<Step>) -> String {
    let mut out = vec![];
    // Where a text is cut into pieces is chance.
    let mut append: Option<(Key, String)> = None;
    for step in steps {
        let lines = step
            .lines
            .iter()
            .map(|line| Err(format!("> {}", sent(line))));
        for next in lines.chain(step.events.into_iter().map(Ok)) {
            match (next, &mut append) {
                (Ok(Event::Append { key, text }), Some((last, body))) if *last == key => {
                    body.push_str(&text);
                }
                (next, _) => {
                    let done = append.take();
                    out.extend(done.map(|(key, text)| format!("+{} {text:?}", key.0)));
                    match next {
                        Ok(Event::Append { key, text }) => append = Some((key, text)),
                        Ok(event) => out.push(show(event)),
                        Err(line) => out.push(line),
                    }
                }
            }
        }
    }
    assert!(append.is_none());
    out.join("\n") + "\n"
}

pub fn compare(name: &str, actual: &str) {
    let path = Path::new("tests/golden").join(format!("{name}.txt"));
    if std::env::var("UPDATE_GOLDEN").as_deref() == Ok("1") {
        fs::write(&path, actual).unwrap();
    }
    let expected = fs::read_to_string(&path).unwrap();
    assert_eq!(actual, expected, "{name}");
}

#[test]
fn golden() {
    for name in fixtures() {
        compare(&name, &listing(replay(&name, &Mode::Normal)));
    }
}

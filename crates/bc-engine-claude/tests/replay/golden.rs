use super::{Mode, Step, fixtures, replay};
use bc_engine::{Event, Key, NewPicture};
use bc_proto::{Content, Format};
use serde_json::Value;
use std::fmt::Write;
use std::fs;
use std::path::Path;

/// Where Claude writes for the person who runs the tests. The recordings are of another one.
fn root() -> String {
    let folder = if cfg!(target_os = "macos") {
        "/private/tmp"
    } else {
        "/tmp"
    };
    format!("{folder}/claude-{}/", bc_engine::system::uid())
}

fn preview(text: &str) -> String {
    if text.len() <= 1200 {
        return text.into();
    }
    format!(
        "{}… ({} bytes)",
        text.chars().take(120).collect::<String>(),
        text.len()
    )
}

/// Without what the picture holds.
fn short(mut picture: NewPicture) -> NewPicture {
    if let NewPicture::Sent { base64, .. } = &mut picture {
        *base64 = format!("… ({} bytes)", base64.len());
    }
    picture
}

fn listing(steps: Vec<Step>) -> String {
    let mut out = String::new();
    let mut append: Option<(Key, String)> = None;
    let flush = |out: &mut String, append: &mut Option<(Key, String)>| {
        if let Some((key, text)) = append.take() {
            writeln!(out, "+{} {text:?}", key.0).unwrap();
        }
    };
    for step in steps {
        for line in step.lines {
            flush(&mut out, &mut append);
            let mut sent: Value = serde_json::from_str(&line).unwrap();
            if sent["type"] == "user" {
                for block in sent["message"]["content"].as_array_mut().unwrap() {
                    if block["type"] == "image" {
                        let data = &mut block["source"]["data"];
                        *data =
                            Value::String(format!("… ({} bytes)", data.as_str().unwrap().len()));
                    } else {
                        let text = &mut block["text"];
                        *text = Value::String(preview(text.as_str().unwrap()));
                    }
                }
            }
            writeln!(out, "> {sent}").unwrap();
        }
        for event in step.events {
            if let Event::Append { key, text } = event {
                if let Some((last, body)) = &mut append
                    && *last == key
                {
                    body.push_str(&text);
                } else {
                    flush(&mut out, &mut append);
                    append = Some((key, text));
                }
                continue;
            }
            flush(&mut out, &mut append);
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
                            write!(
                                out,
                                "{} {:?} {:?} {:?} {:?}",
                                t.name, t.kind, t.label, t.detail, t.note
                            )
                            .unwrap();
                            if let Some(c) = t.changed {
                                write!(out, " +{} -{}", c.added, c.removed).unwrap();
                            }
                        }
                        other => write!(out, "{other:?}").unwrap(),
                    }
                    if let Some(parts) = parts {
                        out.push_str(" |");
                        for p in parts {
                            if let Some(picture) = p.picture {
                                write!(out, " {:?}", short(picture)).unwrap();
                                continue;
                            }
                            let body = if p.format == Format::Output && p.file.is_some() {
                                let stdout = &step.frame["tool_use_result"]["stdout"];
                                assert!(p.text.is_empty() || *stdout == p.text);
                                preview(&p.text)
                            } else {
                                p.text
                            };
                            write!(out, " {:?} {body:?}", p.format).unwrap();
                            if let Some(file) = p.file {
                                let file = file.replace(&root(), "/tmp/claude-1000/");
                                write!(out, " file={file:?}").unwrap();
                            }
                            if let Some(n) = p.total {
                                write!(out, " total={n}").unwrap();
                            }
                        }
                    }
                }
                other => write!(out, "{other:?}").unwrap(),
            }
            out.push('\n');
        }
    }
    flush(&mut out, &mut append);
    out
}

#[test]
fn golden() {
    for name in fixtures() {
        let actual = listing(replay(&name, Mode::Normal));
        let path = Path::new("tests/golden").join(format!("{name}.txt"));
        if std::env::var("UPDATE_GOLDEN").as_deref() == Ok("1") {
            fs::write(&path, &actual).unwrap();
        }
        let expected = fs::read_to_string(&path).unwrap();
        assert_eq!(actual, expected, "{name}");
    }
}

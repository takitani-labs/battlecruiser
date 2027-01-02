use super::keys;
use crate::core::{check_message, interactive::busy};
use crate::pictures::Pictures;
use bc_engine::Event;
use bc_proto::{CallError, Content, Prompt, tag};
use serde::{Deserialize, Serialize};

/// A CLI records picture references and optional context. Restore only a matching record.
#[derive(Serialize, Deserialize)]
pub(super) struct Attached {
    echo: String,
    prompt: Prompt,
}

impl Attached {
    pub(super) fn has_pictures(&self) -> bool {
        !self.prompt.pictures.is_empty()
    }

    /// Of a message without pictures.
    pub(super) fn words(echo: &str, prompt: Prompt) -> Self {
        Self {
            echo: echo.into(),
            prompt,
        }
    }

    /// What the person wrote, when the agent got more than that.
    pub(super) fn of(self, prompt: Prompt) -> Self {
        Self { prompt, ..self }
    }

    /// Several can wait for an agent that works. One that it records in other words stays as it recorded it.
    pub(super) fn restore_words(pending: &mut Vec<Self>, event: &mut Event) {
        if let Event::Item {
            parent: None,
            content: Content::User(prompt),
            ..
        } = event
            && let Some(at) = (pending.iter()).position(|p| p.echo.trim() == prompt.text.trim())
        {
            *prompt = pending.remove(at).prompt;
        }
    }

    pub(super) fn prepare(
        prompt: Prompt,
        pictures: &Pictures,
        codex: bool,
        bracketed: bool,
        hint: Option<&str>,
    ) -> Result<(Self, Vec<u8>), CallError> {
        check_message(&prompt)?;
        if codex && !bracketed {
            return Err(busy("Wait for Codex to enable image paste in Terminal."));
        }
        let mut text = if prompt.pictures.is_empty() {
            &prompt.text[..]
        } else {
            prompt.text.trim_start()
        };
        let mut input = Vec::new();
        let mut echo = String::new();
        for (i, picture) in prompt.pictures.iter().enumerate() {
            let path = pictures.for_terminal(*picture)?;
            let path = if path.contains(char::is_whitespace) || path.contains('\'') {
                format!("\"{path}\"")
            } else {
                path
            };
            let marker = tag(i);
            if let Some(rest) = text.strip_prefix(&marker) {
                text = rest.trim_start();
            }
            echo.push_str(&marker);
            echo.push(' ');
            if codex {
                // Codex replaces a paste containing just one path with a numbered image.
                input.extend(keys::paste(&path, true).as_bytes());
            } else {
                // Claude resolves @ references at submit time. A separate path paste races Enter.
                echo.push('@');
                echo.push_str(&path);
                echo.push(' ');
            }
        }
        let start = if codex { echo.len() } else { 0 };
        if let Some(hint) = hint {
            echo.push_str(hint);
            echo.push_str("\n\n");
        }
        echo.push_str(text);
        let paste = &echo[start..];
        if !paste.is_empty() {
            if codex && start > 0 {
                // If Codex keeps a path as text, it must not run into the next word.
                input.extend(keys::paste(&format!(" {paste}"), bracketed).as_bytes());
            } else {
                input.extend(keys::paste(paste, bracketed).as_bytes());
            }
        }
        Ok((Self { echo, prompt }, input))
    }

    pub(super) fn restore(pending: &mut Option<Self>, event: &mut Event) {
        if let Event::Item {
            parent: None,
            content: Content::User(prompt),
            ..
        } = event
            && let Some(sent) = pending.take()
            && sent.matches(&prompt.text)
        {
            *prompt = sent.prompt;
        }
    }

    fn matches(&self, text: &str) -> bool {
        if text.trim() == self.echo.trim() {
            return true;
        }
        if self.prompt.pictures.is_empty() {
            return false;
        }
        let mut tags = String::new();
        for i in 0..self.prompt.pictures.len() {
            tags.push_str(&tag(i));
            tags.push(' ');
        }
        let Some(rest) = self.echo.strip_prefix(&tags) else {
            return false;
        };
        text.trim_start()
            .strip_prefix(&tags)
            .and_then(|after| after.strip_prefix(' '))
            .is_some_and(|after| after.trim_end() == rest.trim_end())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bc_engine::Key;
    use bc_proto::Status;
    use std::fs;

    fn user(text: &str) -> Event {
        Event::Item {
            key: Key(1),
            parent: None,
            status: Status::Done,
            content: Content::User(text.into()),
            parts: None,
        }
    }

    #[test]
    fn codex_gets_one_paste_per_file_and_keeps_the_original_prompt_across_reload() {
        let dir = tempfile::tempdir().unwrap();
        let pictures = Pictures::new(dir.path().join("with spaces"));
        let a = pictures.keep("iVBORw0KGgo=", None, 1, 1).unwrap();
        let b = pictures.keep("/9j/AA==", None, 2, 2).unwrap();
        let prompt = Prompt {
            text: "[Image #1] [Image #2] compare".into(),
            pictures: vec![a, b],
        };
        assert!(Attached::prepare(prompt.clone(), &pictures, true, false, None).is_err());
        let (sent, input) = Attached::prepare(prompt.clone(), &pictures, true, true, None).unwrap();
        let base = dir.path().join("with spaces");
        let png = base.join(format!("{}.png", a.id));
        let jpg = base.join(format!("{}.jpeg", b.id));
        assert_eq!(
            input,
            format!(
                "\x1b[200~\"{}\"\x1b[201~\x1b[200~\"{}\"\x1b[201~\x1b[200~ compare\x1b[201~",
                png.display(),
                jpg.display()
            )
            .as_bytes()
        );
        assert!(sent.matches("[Image #1] [Image #2]  compare"));
        assert!(!sent.matches("[Image #1] [Image #2]  changed"));
        assert!(!sent.matches("[Image #1] compare"));
        assert!(!sent.matches("[Image #2] [Image #1] compare"));
        let mut pending =
            serde_json::from_value(serde_json::to_value(Some(sent)).unwrap()).unwrap();
        let mut event = user(&prompt.text);
        Attached::restore(&mut pending, &mut event);
        assert!(pending.is_none());
        assert!(matches!(event, Event::Item { content: Content::User(p), .. } if p == prompt));
        fs::write(&png, "edited").unwrap();
        assert_eq!(pictures.data(a.id, false, true).unwrap(), "iVBORw0KGgo=");
    }

    #[test]
    fn several_messages_get_back_the_words_of_the_person_and_others_stay() {
        let wait = ["one", "two"].map(|text| {
            let echo = format!("{text}\n\n(More for the agent)");
            Attached::words(&echo, text.into())
        });
        let mut pending = Vec::from(wait);
        let mut heard = |text: &str| {
            let mut event = user(text);
            Attached::restore_words(&mut pending, &mut event);
            let Event::Item {
                content: Content::User(prompt),
                ..
            } = event
            else {
                panic!()
            };
            (prompt.text, pending.len())
        };
        assert_eq!(heard("three"), ("three".into(), 2));
        assert_eq!(heard("two\n\n(More for the agent)\n"), ("two".into(), 1));
        assert_eq!(heard("one\n\n(More for the agent)"), ("one".into(), 0));
        assert_eq!(heard("one"), ("one".into(), 0));
    }

    #[test]
    fn a_picture_without_text_still_has_a_path_and_never_attaches_to_another_message() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("with spaces");
        let pictures = Pictures::new(base.clone());
        let picture = pictures.keep("iVBORw0KGgo=", None, 1, 1).unwrap();
        let prompt = Prompt {
            text: String::new(),
            pictures: vec![picture],
        };
        let (sent, input) =
            Attached::prepare(prompt.clone(), &pictures, false, false, None).unwrap();
        let path = base.join(format!("{}.png", picture.id));
        assert_eq!(
            input,
            format!("[Image #1] @\"{}\" ", path.display()).as_bytes()
        );
        let mut other = user("different");
        let mut pending = Some(sent);
        Attached::restore(&mut pending, &mut other);
        assert!(
            matches!(other, Event::Item { content: Content::User(p), .. } if p == Prompt::from("different"))
        );
        assert!(pending.is_none());
        fs::write(base.join(picture.id.to_string()), b"changed!").unwrap();
        assert!(Attached::prepare(prompt, &pictures, false, true, None).is_err());
    }
}

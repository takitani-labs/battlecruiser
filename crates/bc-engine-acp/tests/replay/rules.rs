use bc_engine::{Event, Key};
use bc_proto::{Content, Status};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// What holds for the events of a conversation, whatever the agent sends.
#[derive(Default)]
pub struct Rules {
    pub open: bool,
    pub read: usize,
    /// What the agent said.
    pub shown: String,
    pub streams: HashMap<Key, String>,
    /// The texts that ended. More can come after the turn.
    texts: HashMap<Key, String>,
    pub running: HashSet<Key>,
    pub telling: bool,
    background: usize,
    last: u64,
}

impl Rules {
    pub fn check(&mut self, event: Event) {
        match event {
            Event::TurnStarted { .. } => {
                assert!(!self.open);
                self.open = true;
            }
            Event::Read(_) => {
                assert!(self.open);
                self.read += 1;
            }
            Event::TurnEnded(_) => {
                // An agent that cannot open the conversation begins no turn.
                assert!(self.open || self.read == 0);
                if !self.telling {
                    assert_eq!(self.running.len(), self.background);
                } else {
                    assert!(self.streams.is_empty());
                }
                self.open = false;
            }
            Event::Background(calls) => self.background = calls.len(),
            Event::Item {
                key,
                parent,
                status,
                content,
                ..
            } => {
                assert_eq!(parent, None);
                if key.0 > self.last {
                    assert_eq!(key.0, self.last + 1);
                    self.last = key.0;
                }
                if status == Status::Running {
                    // Only a call that is there already runs on.
                    assert!(self.open || self.running.contains(&key));
                    self.running.insert(key);
                } else {
                    self.running.remove(&key);
                }
                self.said(key, status, content);
            }
            Event::Append { key, text } => self.streams.get_mut(&key).unwrap().push_str(&text),
            Event::Removed(key) => {
                assert!(key.0 <= self.last);
                self.running.remove(&key);
            }
            _ => {}
        }
    }

    fn said(&mut self, key: Key, status: Status, content: Content) {
        match content {
            Content::Text(text) | Content::Thinking(text) if status == Status::Running => {
                assert!(!text.trim().is_empty());
                assert!(self.streams.insert(key, text).is_none());
            }
            Content::Text(text) => {
                let before = match self.streams.remove(&key) {
                    Some(stream) => {
                        assert_eq!(stream, text);
                        String::new()
                    }
                    None => self.texts.remove(&key).unwrap_or_default(),
                };
                self.shown.push_str(text.strip_prefix(&before).unwrap());
                self.texts.insert(key, text);
            }
            Content::Thinking(text) => assert_eq!(self.streams.remove(&key), Some(text)),
            _ => {}
        }
    }
}

/// Puts `odd` in the place of the value that comes `at` in reading order.
pub fn spoil(value: &mut Value, at: &mut usize, odd: &Value) {
    if *at == 0 {
        value.clone_from(odd);
    }
    *at = at.wrapping_sub(1);
    match value {
        Value::Array(values) => values.iter_mut().for_each(|v| spoil(v, at, odd)),
        Value::Object(fields) => fields.values_mut().for_each(|v| spoil(v, at, odd)),
        _ => {}
    }
}

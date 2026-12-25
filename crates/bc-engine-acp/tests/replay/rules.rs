use bc_engine::{Event, Key};
use bc_proto::{Content, Notice, Status};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// What holds for the events of a conversation, whatever the agent sends.
#[derive(Default)]
pub struct Rules {
    pub open: bool,
    pub read: usize,
    pub ended: usize,
    /// What the agent said.
    pub shown: String,
    pub streams: HashMap<Key, String>,
    running: HashSet<Key>,
    last: u64,
}

impl Rules {
    pub fn check(&mut self, event: Event) {
        match event {
            Event::TurnStarted { by_agent } => {
                assert!(!self.open && !by_agent);
                self.open = true;
            }
            Event::Read(_) => {
                assert!(self.open);
                self.read += 1;
            }
            Event::TurnEnded(_) => {
                // An agent that cannot open the conversation begins no turn.
                assert!(self.open || self.read == 0);
                assert!(self.running.is_empty());
                self.ended += usize::from(self.open);
                self.open = false;
            }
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
                    assert!(self.open);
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
                assert_eq!(self.streams.remove(&key).as_ref(), Some(&text));
                self.shown.push_str(&text);
            }
            Content::Thinking(text) => assert_eq!(self.streams.remove(&key), Some(text)),
            Content::Notice(Notice::Said {
                warning: false,
                text,
            }) => self.shown.push_str(&text),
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

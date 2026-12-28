#![cfg(test)]

mod common;
#[path = "common/talk.rs"]
mod talk;

use bc_engine::{Command, Event, Image, Key};
use bc_proto::{
    Answer, Ask, Content, Failure, Mode, Model, Notice, Outcome, RequestId, Sort, Status,
};
use serde_json::{Value, json};
use talk::Talk;

impl Talk {
    fn refuse(&mut self, error: Value) -> Vec<Event> {
        self.says(json!({"jsonrpc":"2.0","id":self.id,"error":error}))
    }

    fn written(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.lines)
    }
}

fn read(n: u128) -> Vec<Event> {
    let request = RequestId::from_u128(n);
    vec![Event::TurnStarted { by_agent: false }, Event::Read(request)]
}

fn unread(n: u128) -> Event {
    Event::Unread(RequestId::from_u128(n))
}

fn ended(failure: Failure) -> Event {
    Event::TurnEnded(Outcome::Failed(failure))
}

fn agent(message: &str) -> Failure {
    let message = message.into();
    Failure::Agent { message }
}

fn said(key: u64, warning: bool, text: &str) -> Event {
    Event::Item {
        key: Key(key),
        parent: None,
        status: Status::Done,
        content: Content::Notice(Notice::Said {
            warning,
            text: text.into(),
        }),
        parts: None,
    }
}

/// The rows among the events: the number of each, its state, and its words.
fn rows(events: &[Event]) -> Vec<(u64, Status, String)> {
    let row = |event: &Event| match event {
        Event::Item {
            key,
            status,
            content: Content::Tool(tool),
            ..
        } => {
            let words = [&*tool.label, &*tool.detail, &*tool.note];
            let words: Vec<_> = words.into_iter().filter(|w| !w.is_empty()).collect();
            Some((key.0, *status, words.join(" | ")))
        }
        _ => None,
    };
    events.iter().filter_map(row).collect()
}

fn row(key: u64, status: Status, words: &str) -> (u64, Status, String) {
    (key, status, words.into())
}

/// Nothing here was recorded: the frames are what the protocol allows.
mod from_the_protocol {
    mod asks;
    mod opening;
    mod own;
    mod stops;
    mod turns;
}

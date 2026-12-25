//! Every agent that speaks the Agent Client Protocol. The protocol is the same for all of them, and what differs is
//! data in `agents`.

mod agents;
mod calls;
mod diff;
mod failure;
mod launch;
mod line;
mod options;
mod permission;
mod protocol;
mod tools;
mod words;

use bc_engine::{Engine, Key};
use serde_json::Value;

/// One engine for each agent, in the order to show them.
pub fn engines() -> Vec<Box<dyn Engine>> {
    let engine = |agent| Box::new(launch::Acp(agent)) as Box<dyn Engine>;
    agents::ALL.iter().map(engine).collect()
}

fn string<'a>(value: &'a Value, field: &str) -> &'a str {
    value[field].as_str().unwrap_or_default()
}

fn nonempty(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.trim().is_empty())
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn allocate(last: &mut u64) -> Key {
    *last = last.saturating_add(1);
    Key(*last)
}

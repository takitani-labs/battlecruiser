//! Every agent that speaks the Agent Client Protocol. The protocol is the same for all of them, and what differs is
//! data in `agents`.

mod agents;
mod calls;
mod catalog;
mod commands;
mod diff;
mod failure;
mod interactive;
mod launch;
mod options;
mod past;
mod permission;
mod protocol;
mod tools;
mod words;

use bc_engine::{Engine, list, nonempty, string};
pub use interactive::{Journal, interactive};

/// One engine for each agent, in the order to show them.
pub fn engines() -> Vec<Box<dyn Engine>> {
    let engine = |agent| Box::new(launch::Acp(agent)) as Box<dyn Engine>;
    agents::ALL.iter().map(engine).collect()
}

#[path = "../../../bc-engine/tests/common/handed.rs"]
mod handed;

use bc_engine::{Protocol, Spec};
use handed::Handed;
use serde_json::Value;

/// `open` is the first line of a recording: the agent, and what the session was opened with.
pub fn wire(open: &Value) -> Box<dyn Protocol> {
    wire_of(open, "/home/me")
}

pub fn wire_of(open: &Value, person: &str) -> Box<dyn Protocol> {
    let name = open["agent"].as_str().unwrap();
    let given = |key: &str| open[key].as_str().map(str::to_owned);
    let own = format!("BATTLECRUISER_{}", name.to_uppercase());
    let mut engines = bc_engine_acp::engines().into_iter();
    let engine = engines.find(|engine| engine.name() == name).unwrap();
    let session = engine.session(Spec {
        mode: None,
        home: format!("{person}/.agent").into(),
        cwd: format!("{person}/project").into(),
        resume: given("resume"),
        copy_of: given("copy_of"),
        model: given("model"),
        effort: given("effort"),
        first_model: given("first_model"),
        env: vec![
            ("HOME".into(), person.into()),
            (
                own.into(),
                std::env::current_exe().unwrap().into_os_string(),
            ),
        ],
        ultracode: false,
        own_effort: given("own_effort"),
    });
    Handed::each_step(engine, session.ok().unwrap().protocol)
}

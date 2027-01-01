#[path = "../../../bc-engine/tests/common/handed.rs"]
mod handed;

use bc_engine::{Cx, Engine, Protocol, Spec};
use bc_engine_codex::Codex;
use handed::Handed;
use std::path::Path;

pub fn spec(person: &Path) -> Spec {
    Spec {
        mode: None,
        home: person.join(".codex-profiles/personal"),
        cwd: "/home/me/demo".into(),
        resume: None,
        copy_of: None,
        model: None,
        effort: None,
        first_model: None,
        env: vec![
            ("HOME".into(), person.into()),
            (
                "BATTLECRUISER_CODEX".into(),
                std::env::current_exe().unwrap().into_os_string(),
            ),
        ],
        ultracode: false,
        own_effort: None,
    }
}

pub fn wire(spec: Spec) -> Box<dyn Protocol> {
    Handed::each_step(Box::new(Codex), Codex.session(spec).unwrap().protocol)
}

/// A session with a conversation called "main" that has no turn.
#[allow(dead_code, reason = "not every test file starts there")]
pub fn opened(spec: Spec) -> Box<dyn Protocol> {
    let mut wire = wire(spec);
    let mut cx = Cx::default();
    wire.open(&mut cx);
    wire.line(br#"{"id":1,"result":{}}"#, &mut cx);
    wire.line(br#"{"id":3,"result":{"thread":{"id":"main"}}}"#, &mut cx);
    assert_eq!(cx.events, []);
    wire
}

#[allow(dead_code, reason = "not every test file needs two")]
pub fn copy(spec: &Spec) -> Spec {
    Spec {
        mode: spec.mode.clone(),
        home: spec.home.clone(),
        cwd: spec.cwd.clone(),
        resume: spec.resume.clone(),
        copy_of: None,
        model: spec.model.clone(),
        effort: spec.effort.clone(),
        first_model: spec.first_model.clone(),
        env: spec.env.clone(),
        ultracode: false,
        own_effort: None,
    }
}

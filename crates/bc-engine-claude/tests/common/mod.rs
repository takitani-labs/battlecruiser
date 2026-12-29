#[path = "../../../bc-engine/tests/common/handed.rs"]
mod handed;

use bc_engine::{Engine, Protocol, Spec};
use bc_engine_claude::Claude;
use handed::Handed;

pub fn wire() -> Box<dyn Protocol> {
    wire_in(None)
}

pub fn wire_in(mode: Option<&str>) -> Box<dyn Protocol> {
    let session = Claude
        .session(Spec {
            mode: mode.map(str::to_owned),
            home: "/home/dev/.claude-profiles/work".into(),
            cwd: "/home/dev/demo".into(),
            resume: None,
            copy_of: None,
            model: None,
            effort: None,
            first_model: None,
            env: vec![
                ("HOME".into(), "/home/dev".into()),
                (
                    "BATTLECRUISER_CLAUDE".into(),
                    std::env::current_exe().unwrap().into_os_string(),
                ),
            ],
            ultracode: false,
            own_effort: None,
        })
        .unwrap();
    Handed::each_step(Box::new(Claude), session.protocol)
}

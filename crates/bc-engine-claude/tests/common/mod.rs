use bc_engine::{Engine, Protocol, Spec};
use bc_engine_claude::Claude;

pub fn wire() -> Box<dyn Protocol> {
    Claude
        .session(Spec {
            home: "/home/dev/.claude-profiles/work".into(),
            cwd: "/home/dev/demo".into(),
            resume: None,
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
        })
        .unwrap()
        .protocol
}

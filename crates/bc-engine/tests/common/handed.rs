use bc_engine::{Command, Cx, Engine, Protocol};
use serde_json::Value;

/// Longer than any recording. What a test makes to be large would take minutes.
const STEPS: usize = 500;

/// A session that a new daemon takes over after every step. So each recording also says that nothing is lost by that.
pub struct Handed {
    engine: Box<dyn Engine>,
    wire: Box<dyn Protocol>,
    steps: usize,
}

impl Handed {
    pub fn each_step(engine: Box<dyn Engine>, wire: Box<dyn Protocol>) -> Box<dyn Protocol> {
        Box::new(Self {
            engine,
            wire,
            steps: 0,
        })
    }

    fn hand_over(&mut self) {
        self.steps += 1;
        if self.steps > STEPS {
            return;
        }
        let saved = self.wire.save().unwrap().to_string();
        let saved = serde_json::from_str(&saved).unwrap();
        self.wire = self.engine.restore(saved).unwrap();
    }
}

impl Protocol for Handed {
    fn open(&mut self, cx: &mut Cx) {
        self.wire.open(cx);
        self.hand_over();
    }

    fn line(&mut self, line: &[u8], cx: &mut Cx) {
        self.wire.line(line, cx);
        self.hand_over();
    }

    fn command(&mut self, command: Command, cx: &mut Cx) {
        self.wire.command(command, cx);
        self.hand_over();
    }

    fn save(&self) -> serde_json::Result<Value> {
        self.wire.save()
    }
}

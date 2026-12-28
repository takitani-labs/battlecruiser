use super::IDLE_MS;
use crate::format::now;
use bc_proto::Millis;
use smol::channel::Sender;
use std::thread::sleep;
use std::time::Duration;

const IDLE: Duration = Duration::from_millis(IDLE_MS as u64);
/// A Mac does not say when somebody is back.
const LOOK: Duration = Duration::from_secs(2);

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceSecondsSinceLastEventType(source: i32, event: u32) -> f64;
}

/// Since the last input for any program.
fn quiet() -> Duration {
    const SESSION: i32 = 0;
    const ANY_INPUT: u32 = u32::MAX;
    let seconds = unsafe { CGEventSourceSecondsSinceLastEventType(SESSION, ANY_INPUT) };
    Duration::try_from_secs_f64(seconds).unwrap_or_default()
}

pub fn run(tx: Sender<Option<Millis>>) {
    let mut told = None;
    while !tx.is_closed() {
        let quiet = quiet();
        let away = quiet >= IDLE;
        if told != Some(away) {
            let since = away.then(|| now().saturating_sub(quiet.as_millis() as Millis));
            if tx.send_blocking(since).is_err() {
                return;
            }
            told = Some(away);
        }
        sleep(if away { LOOK } else { IDLE - quiet });
    }
}

use super::IDLE_MS;
use crate::format::now;
use bc_proto::Millis;
use smol::channel::Sender;
use std::thread::sleep;
use std::time::Duration;

const IDLE: Duration = Duration::from_millis(IDLE_MS as u64);
/// Neither a Mac nor Windows says when somebody is back.
const LOOK: Duration = Duration::from_secs(2);

/// Since the last input for any program.
#[cfg(target_os = "macos")]
fn quiet() -> Duration {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(source: i32, event: u32) -> f64;
    }
    const SESSION: i32 = 0;
    const ANY_INPUT: u32 = u32::MAX;
    let seconds = unsafe { CGEventSourceSecondsSinceLastEventType(SESSION, ANY_INPUT) };
    Duration::try_from_secs_f64(seconds).unwrap_or_default()
}

#[cfg(windows)]
fn quiet() -> Duration {
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut last = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    if unsafe { GetLastInputInfo(&mut last) } == 0 {
        return Duration::ZERO;
    }
    // Both start over after 49 days.
    let quiet = unsafe { GetTickCount() }.wrapping_sub(last.dwTime);
    Duration::from_millis(quiet.into())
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

//! What the person says, from a window and from a phone. The programs are stand-ins: the daemon of a test has no `PATH`,
//! so it cannot turn on a real microphone.

use super::phone::{Site, home as with_phone};
use super::*;
use base64::{Engine as _, prelude::BASE64_STANDARD};
use bc_proto::Scribe;

/// `$HOME/said` says when the recording is on, ended or dropped.
const VOXTYPE: &str = r#"#!/bin/sh
said() { echo "$1" >> "$HOME/said"; }
case "$1 $2" in
"status --follow")
    echo idle
    last=idle
    left=2000
    while [ $((left -= 1)) -gt 0 ]; do
        now=idle
        [ -e "$HOME/on" ] && now=recording
        [ "$now" = "$last" ] || echo "$now"
        last=$now
        /bin/sleep 0.01
    done ;;
"record start") echo "${3#--file=}" > "$HOME/file"; : > "$HOME/on"; said on ;;
"record stop") read -r file < "$HOME/file"; echo "Look here." > "$file"; /bin/rm "$HOME/on"; said ended ;;
"record cancel") /bin/rm "$HOME/on"; said dropped ;;
"--quiet transcribe") set -- $(/bin/ls -l "$3"); echo "$5 bytes" ;;
esac
"#;

fn install(home: &Home) {
    let path = home.path(".local/bin/voxtype");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, VOXTYPE).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn said(home: &Home, expected: &str) {
    until(WAIT, || {
        let said = fs::read_to_string(home.path("said")).unwrap_or_default();
        (said == expected).then_some(())
    });
}

#[test]
fn a_window_gets_the_words_and_another_one_can_go_on() {
    let mut home = Home::new("");
    install(&home);
    let mut window = home.start();
    let Reply::Dictation { found, .. } = window.call(Call::Dictation) else {
        panic!()
    };
    assert_eq!(found, [Scribe::Voxtype]);
    window.call(Call::Listen);
    window.request(Call::Hear);
    // Its answer waits, and that of another call does not wait for it.
    window.request(Call::StopListening { keep: true });
    let mut replies = vec![];
    while replies.len() < 2 {
        if let ServerMsg::Reply { result, .. } = window.message() {
            replies.push(result.unwrap());
        }
    }
    assert_eq!(replies, [Reply::Done, Reply::Heard("Look here.".into())]);
    said(&home, "on\nended\n");
    // A window that goes away does not leave the microphone on.
    window.call(Call::Listen);
    drop(window);
    said(&home, "on\nended\non\ndropped\n");
    let mut next = home.window();
    next.call(Call::Listen);
    next.call(Call::StopListening { keep: false });
    home.stop(false);
}

#[test]
fn the_microphone_is_off_when_the_daemon_ends() {
    let mut home = Home::new("");
    install(&home);
    let mut window = home.start();
    window.call(Call::Listen);
    home.stop(true);
    assert_eq!(home.read("said"), "on\ndropped\n");
}

#[test]
fn a_phone_sends_the_longest_recording() {
    let mut home = with_phone("");
    install(&home);
    let mut window = home.start();
    let site = Site::open(&mut window);
    let pass = site.pair(&mut window);
    let mut phone = site.talk(&pass);
    phone.call(Call::Watch);
    let samples = BASE64_STANDARD.encode([7u8, 7].repeat(3_000_000));
    let heard = phone.call(Call::WriteDown { samples });
    assert_eq!(heard, Reply::Heard("6000044 bytes".into()));
    let denied = phone.result(Call::Listen).unwrap_err();
    assert_eq!(denied.code, ErrorCode::Denied);
    window.call(Call::Switch {
        feature: Feature::Dictation,
        on: false,
        stop: false,
    });
    assert_eq!(phone.message(), ServerMsg::Off([Feature::Dictation].into()));
    let samples = String::new();
    let denied = phone.result(Call::WriteDown { samples }).unwrap_err();
    assert_eq!(denied.code, ErrorCode::Denied);
    home.stop(false);
}

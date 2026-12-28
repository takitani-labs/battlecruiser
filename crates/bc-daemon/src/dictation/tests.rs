use super::*;
use std::fs::{File, OpenOptions};
use std::io::Write as _;
use tempfile::tempdir;

const VOXTYPE: &str = r#"
echo "$1 $2" >> "$HOME/calls"
case "$1 $2" in
"status --follow") echo idle; exec /bin/cat "$HOME/states" ;;
"record start") echo "${3#--file=}" > "$HOME/file"; echo recording > "$HOME/states" ;;
"record stop") echo transcribing > "$HOME/states"
    read -r file < "$HOME/file"; echo " Hello there. " > "$file"
    echo idle > "$HOME/states" ;;
esac"#;
const RECORDER: &str = r#"/bin/cat "$HOME/sound"; echo on >> "$HOME/calls"; exec /bin/sleep 1000"#;
const SOUND: [u8; 6] = [0, 0, 0, 1, 7, 0];
const KEEP: Wish = Wish::Stop { keep: true };
const DROP: Wish = Wish::Stop { keep: false };

/// `PATH` has nothing but fakes. A real program would turn on the microphone of whoever runs the tests.
struct Desk {
    home: TempDir,
    /// Open, so that nobody waits for the other end.
    states: File,
    microphone: Microphone,
}

impl Desk {
    fn new(programs: &[(&str, &str)]) -> Self {
        let home = tempdir().unwrap();
        let at = |name: &str| home.path().join(name);
        for folder in ["bin", "scratch"] {
            fs::create_dir(at(folder)).unwrap();
        }
        std::os::unix::fs::symlink("/bin/sh", at("bin/sh")).unwrap();
        for (name, script) in programs {
            // This process never has the program open for writing. A fork of another test would keep it open.
            let write = r#"printf '#!/bin/sh\n%s\n' "$1" > "$0"; chmod +x "$0""#;
            let mut install = std::process::Command::new("sh");
            install.args(["-c", write]).arg(at("bin").join(name));
            assert!(install.arg(script).status().unwrap().success());
        }
        fs::write(at("sound"), SOUND).unwrap();
        let states = at("states");
        let mode = rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR;
        rustix::fs::mkfifoat(rustix::fs::CWD, &states, mode).unwrap();
        let states = OpenOptions::new().read(true).write(true).open(states);
        let env = vec![
            ("HOME".into(), home.path().into()),
            ("PATH".into(), at("bin").into()),
        ];
        let microphone = Microphone::new(Handle::current(), env, at("scratch"));
        Self {
            home,
            states: states.unwrap(),
            microphone,
        }
    }

    async fn ask(&mut self, wish: Wish) -> Answer<Reply> {
        self.microphone.call(1, wish).await
    }

    async fn listen(&mut self) -> Answer<Reply> {
        self.ask(Wish::Listen(Dictation::default())).await
    }

    async fn write_down(&mut self, dictation: Dictation, samples: &[u8]) -> Answer<Reply> {
        let samples = BASE64_STANDARD.encode(samples);
        self.ask(Wish::WriteDown(dictation, samples)).await
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.home.path().join(name)).unwrap_or_default()
    }

    fn left(&self) -> usize {
        fs::read_dir(self.home.path().join("scratch"))
            .unwrap()
            .count()
    }
}

fn by(scribe: Scribe) -> Dictation {
    Dictation {
        scribe: Some(scribe),
        command: String::new(),
    }
}

fn command(command: &str) -> Dictation {
    Dictation {
        scribe: Some(Scribe::Command),
        command: command.into(),
    }
}

fn heard(text: &str) -> Answer<Reply> {
    Ok(Reply::Heard(text.into()))
}

fn why<T: std::fmt::Debug>(answer: Answer<T>) -> String {
    answer.unwrap_err().message
}

fn code<T: std::fmt::Debug>(answer: Answer<T>) -> ErrorCode {
    answer.unwrap_err().code
}

#[tokio::test]
async fn voxtype_listens_by_itself_and_the_text_comes_back() {
    let mut desk = Desk::new(&[("voxtype", VOXTYPE)]);
    for _ in 0..2 {
        assert_eq!(desk.listen().await, Ok(Reply::Done));
        let hears = desk.microphone.call(1, Wish::Hear);
        assert_eq!(desk.ask(KEEP).await, Ok(Reply::Done));
        assert_eq!(hears.await, heard("Hello there."));
        assert_eq!(code(desk.ask(Wish::Hear).await), ErrorCode::Gone);
    }
    let calls = "status --follow\nrecord start\nrecord stop\n";
    assert_eq!(desk.read("calls"), calls.repeat(2));
    assert_eq!(desk.left(), 0);
}

#[tokio::test]
async fn text_comes_back_when_voxtype_ends_the_recording() {
    let mut desk = Desk::new(&[("voxtype", VOXTYPE)]);
    assert_eq!(desk.listen().await, Ok(Reply::Done));
    fs::write(desk.read("file").trim(), "Too long").unwrap();
    desk.states.write_all(b"transcribing\nidle\n").unwrap();
    assert_eq!(desk.ask(Wish::Hear).await, heard("Too long"));
    // Without words there is no file.
    assert_eq!(desk.listen().await, Ok(Reply::Done));
    desk.states.write_all(b"transcribing\nidle\n").unwrap();
    assert_eq!(why(desk.ask(Wish::Hear).await), "No words were heard.");
}

#[tokio::test]
async fn what_was_said_is_gone_with_the_window_or_when_nobody_wants_it() {
    let mut desk = Desk::new(&[("voxtype", VOXTYPE)]);
    for end in 0..3 {
        assert_eq!(desk.listen().await, Ok(Reply::Done));
        let hears = desk.microphone.call(1, Wish::Hear);
        match end {
            0 => drop(desk.ask(DROP).await),
            1 => desk.microphone.gone(1),
            _ => desk.microphone.leave().unwrap().await.unwrap(),
        }
        // The next one waits until the microphone is off.
        assert_eq!(desk.listen().await, Ok(Reply::Done));
        assert_eq!(code(hears.await), ErrorCode::Gone);
        let calls = desk.read("calls");
        assert!(calls.contains("record start\nrecord cancel\nstatus --follow\nrecord start\n"));
        assert!(!calls.contains("stop"));
        desk.microphone.leave().unwrap().await.unwrap();
        fs::remove_file(desk.home.path().join("calls")).unwrap();
    }
    assert_eq!(desk.left(), 0);
}

#[tokio::test]
async fn one_window_listens_and_no_other_hears_or_ends_it() {
    let mut desk = Desk::new(&[("voxtype", VOXTYPE)]);
    assert_eq!(desk.listen().await, Ok(Reply::Done));
    let listen = Wish::Listen(Dictation::default());
    let other = desk.microphone.call(2, listen).await;
    assert_eq!(code(other), ErrorCode::Busy);
    assert_eq!(code(desk.listen().await), ErrorCode::Busy);
    let hears = desk.microphone.call(2, Wish::Hear).await;
    assert_eq!(code(hears), ErrorCode::Gone);
    for wish in [KEEP, DROP] {
        assert_eq!(desk.microphone.call(2, wish).await, Ok(Reply::Done));
    }
    desk.microphone.gone(2);
    assert_eq!(desk.ask(KEEP).await, Ok(Reply::Done));
    assert_eq!(desk.ask(Wish::Hear).await, heard("Hello there."));
}

#[tokio::test]
async fn voxtype_that_does_not_listen_is_an_error() {
    for (script, says) in [
        ("echo stopped", "voxtype daemon"),
        ("echo recording; exec /bin/sleep 1000", "busy"),
        ("exit 1", "voxtype daemon"),
        // It says that it began, also when it did not.
        (
            r#"[ "$1" = record ] || { echo idle; echo idle; exec /bin/sleep 1000; }"#,
            "microphone",
        ),
        (
            r#"[ "$1" = status ] && echo idle && exec /bin/sleep 1000; echo "No." >&2; exit 1"#,
            "No.",
        ),
    ] {
        let mut desk = Desk::new(&[("voxtype", script)]);
        let why = why(desk.listen().await);
        assert!(why.contains(says), "{why}");
        assert_eq!(code(desk.ask(Wish::Hear).await), ErrorCode::Gone);
    }
}

#[tokio::test]
async fn a_command_gets_the_recording_as_a_file() {
    let mut desk = Desk::new(&[("pw-record", RECORDER)]);
    let copy = command(r#"/bin/cp "$AUDIO" "$HOME/said.wav"; echo; echo " Two words ""#);
    for from_phone in [false, true] {
        let said = if from_phone {
            desk.write_down(copy.clone(), &SOUND).await
        } else {
            let on = desk.ask(Wish::Listen(copy.clone())).await;
            assert_eq!(on, Ok(Reply::Done));
            desk.ask(KEEP).await.unwrap();
            desk.ask(Wish::Hear).await
        };
        assert_eq!(said, heard("Two words"));
        let file = desk.home.path().join("said.wav");
        let written = fs::read(&file).unwrap();
        let header = b"RIFF\x2a\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data\x06\0\0\0";
        assert_eq!(written, [&header[..], &SOUND].concat());
        fs::remove_file(file).unwrap();
        assert_eq!(desk.left(), 0);
    }
}

#[tokio::test]
async fn silence_is_not_written_down() {
    let mut desk = Desk::new(&[("pw-record", RECORDER)]);
    let sound = desk.home.path().join("sound");
    fs::write(sound, [0, 0, 15, 0, 241, 255]).unwrap();
    let made_up = command(r#"echo ran >> "$HOME/calls"; echo you"#);
    let on = desk.ask(Wish::Listen(made_up.clone())).await;
    assert_eq!(on, Ok(Reply::Done));
    desk.ask(KEEP).await.unwrap();
    assert!(why(desk.ask(Wish::Hear).await).contains("silence"));
    for silence in [&[][..], &[9], &[0; 32]] {
        let said = desk.write_down(made_up.clone(), silence).await;
        assert!(why(said).contains("silence"));
    }
    assert!(!desk.read("calls").contains("ran"));
    let said = desk.write_down(made_up, &[0, 128]).await;
    assert_eq!(said, heard("you"));
}

#[tokio::test]
async fn a_recorder_or_a_program_that_fails_says_why() {
    let failing = r#"echo; echo "No such device" >&2; exit 1"#;
    let mut desk = Desk::new(&[("pw-record", failing)]);
    let listen = desk.ask(Wish::Listen(command("echo you"))).await;
    // It gave a byte first, which is no sound yet.
    let said = match listen {
        Ok(_) => desk.ask(Wish::Hear).await,
        failed => failed,
    };
    assert_eq!(why(said), "No such device");
    for (run, says) in [
        ("echo one; echo 'two\nthree' >&2; exit 1", "three"),
        ("exit 3", "The command ended with exit status: 3."),
        ("true", "No words were heard."),
    ] {
        let said = desk.write_down(command(run), &SOUND).await;
        assert_eq!(why(said), says);
    }
    let unread = Wish::WriteDown(command("echo you"), "?".into());
    assert_eq!(why(desk.ask(unread).await), "This is not a recording.");
    let listen = desk.ask(Wish::Listen(by(Scribe::Voxtype))).await;
    assert_eq!(why(listen), "voxtype is not installed.");
}

#[tokio::test(start_paused = true)]
async fn a_microphone_without_sound_is_given_up() {
    let mut desk = Desk::new(&[("pw-record", "exec /bin/sleep 1000")]);
    let on = desk.ask(Wish::Listen(command("echo you"))).await;
    assert!(why(on).contains("no sound"));
}

#[tokio::test]
async fn voxtype_reads_a_file_and_what_it_tells_first_is_left_out() {
    let script = r#"[ "$1 $2" = "--quiet transcribe" ] || exit 1
echo "Loading audio file: $3"; echo "Processing 6 samples..."; echo; echo "One."; echo; echo "Two.""#;
    let mut desk = Desk::new(&[("voxtype", script)]);
    let said = desk.write_down(Dictation::default(), &SOUND).await;
    assert_eq!(said, heard("One.\n\nTwo."));

    let script =
        r#"echo "Loading audio file: $3"; echo "No speech detected, skipping transcription.""#;
    let mut desk = Desk::new(&[("voxtype", script)]);
    let said = desk.write_down(Dictation::default(), &SOUND).await;
    assert_eq!(why(said), "No words were heard.");
}

#[tokio::test]
async fn superwhisper_is_asked_until_it_has_the_text() {
    let script = |last: &str| {
        format!(
            r#"[ "$1" = transcribe ] && echo '{{"ok":true,"session_id":7}}' && exit
[ -e "$HOME/asked" ] || {{ echo > "$HOME/asked"; echo '{{"last":{{"session_id":6,"text":"Old"}}}}'; exit; }}
echo '{{"last":{last}}}'"#
        )
    };
    for (last, says) in [
        (r#"{"session_id":7,"text":"New","error":null}"#, Ok("New")),
        (
            r#"{"session_id":7,"text":"","error":null}"#,
            Err("No words were heard."),
        ),
        (
            r#"{"session_id":7,"text":"","error":"Offline"}"#,
            Err("Offline"),
        ),
        (
            r#"{"session_id":8,"text":"Other"}"#,
            Err("Superwhisper went on to another recording."),
        ),
    ] {
        let mut desk = Desk::new(&[("superwhisper", &script(last))]);
        let said = desk.write_down(Dictation::default(), &SOUND).await;
        match says {
            Ok(text) => assert_eq!(said, heard(text)),
            Err(says) => assert_eq!(why(said), says),
        }
    }
    let refuses = r#"echo '{"error":"File not found"}'; exit 1"#;
    let mut desk = Desk::new(&[("superwhisper", refuses)]);
    let said = desk.write_down(Dictation::default(), &SOUND).await;
    assert_eq!(why(said), "File not found");
}

#[tokio::test]
async fn without_a_choice_the_first_that_is_installed_writes() {
    let mut desk = Desk::new(&[]);
    for dictation in [Dictation::default(), command("  ")] {
        let listen = desk.ask(Wish::Listen(dictation.clone())).await;
        assert_eq!(code(listen), ErrorCode::NotFound);
        let said = desk.write_down(dictation.clone(), &SOUND).await;
        assert_eq!(code(said), ErrorCode::NotFound);
        let found = vec![];
        let nothing = Reply::Dictation {
            dictation: dictation.clone(),
            found,
        };
        assert_eq!(desk.ask(Wish::Found(dictation)).await, Ok(nothing));
    }
    let mut desk = Desk::new(&[("superwhisper", ""), ("voxtype", "echo; echo; echo Vox")]);
    let dictation = Dictation::default();
    let found = vec![Scribe::Voxtype, Scribe::Superwhisper];
    let both = Reply::Dictation {
        dictation: dictation.clone(),
        found,
    };
    let answer = desk.ask(Wish::Found(dictation.clone())).await;
    assert_eq!(answer, Ok(both));
    assert_eq!(desk.write_down(dictation, &SOUND).await, heard("Vox"));
}

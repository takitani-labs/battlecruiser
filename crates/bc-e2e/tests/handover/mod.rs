/// Only Linux tells who has a file open and who looked at it.
#[cfg(target_os = "linux")]
mod output;
mod pictures;

use crate::support::*;
use crate::terminal::{Terminal, shells_in};
use crate::{preparing, text};
use bc_proto::*;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

mod past;

fn daemon() -> &'static Path {
    Path::new(DAEMON)
}

#[test]
fn a_reloaded_daemon_passes_account_defaults_to_claude() -> anyhow::Result<()> {
    use crate::claude::{WORK, accounts, launch, shell};

    let mut home = accounts("tools", "tools");
    let mut w = launch(&mut home);
    for choice in [
        DefaultChoice::Model(Some("sonnet".into())),
        DefaultChoice::Effort {
            model: "sonnet".into(),
            effort: Some("high".into()),
        },
    ] {
        assert_eq!(
            w.call(Call::SetDefault {
                account: AccountId(1),
                choice
            }),
            Reply::Done
        );
    }
    let mut w = home.hand_over(daemon(), daemon());
    w.start(&home);
    w.ended();
    let args: serde_json::Value = serde_json::from_str(&home.read(&format!("{WORK}/launch.json")))?;
    let args = args["args"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("missing launch arguments"))?;
    assert!(args.windows(2).any(|pair| pair == ["--model", "sonnet"]));
    assert!(args.windows(2).any(|pair| pair == ["--effort", "high"]));
    assert_eq!(shell(&mut w).threads[0].config, config(1));
    assert_eq!(home.read(&format!("{WORK}/settings.json")), "{}");
    home.stop(true);
    Ok(())
}

#[test]
fn an_agent_goes_on_in_the_next_daemon_in_the_middle_of_a_turn() {
    let mut home = Home::new(
        "child own-group\nin m1\nout begin\nout read\nout text\nout olá\ngate next\nout  mundo\n\
         in m2\nout read\nout finish\nout done\ngate again\nout wake\nout done\neof",
    );
    let mut w = home.start();
    w.start(&home);
    let mut t = w.open(T);
    w.fold(&mut t, |t| text(t) == "olá");
    w.call(send(2, 1));
    let before = w.open(T);
    assert_eq!(before.live.pending.len(), 1);
    let (agent, child) = (home.agent_pid("pid-a"), home.agent_pid("child"));

    let next = home.path("next");
    home.build(&next);
    for program in [&next, daemon(), &next] {
        let mut w = home.hand_over(program, program);
        assert_eq!(w.open(T), before);
    }
    let mut w = home.window_of(&next);
    let mut t = w.open(T);
    home.gate("next");
    w.fold(&mut t, |t| t.live.activity == Activity::Resting);
    let mut said = t.page.items.iter().filter_map(|item| match &item.content {
        Content::Text(text) => Some(text.as_str()),
        _ => None,
    });
    assert_eq!((said.next(), said.next()), (Some("olá mundo"), None));
    assert_eq!((t.page.turns.len(), t.live.pending.len()), (1, 0));

    // At rest it stays too.
    let mut w = home.hand_over(daemon(), daemon());
    assert_eq!(w.open(T), t);
    home.gate("again");
    w.fold(&mut t, |t| {
        t.page
            .turns
            .iter()
            .filter(|turn| turn.end.is_some())
            .count()
            == 2
    });
    assert!(!gone(agent) && !gone(child));
    home.stop(true);
    until(WAIT, || (gone(agent) && gone(child)).then_some(()));
    let order = "start a\ninput\ninput\neof\nend a\n";
    assert_eq!(home.read("project/order"), order);
}

#[test]
fn a_signal_ends_the_next_daemon_as_it_does_the_first() {
    let mut home = Home::new("in m1\nout begin\nout read\nout done\neof");
    let mut w = home.start();
    w.start(&home);
    w.ended();
    let agent = home.agent_pid("pid-a");
    for _ in 0..2 {
        drop(home.hand_over(daemon(), daemon()));
    }
    assert_eq!(unsafe { libc::kill(home.pid() as i32, libc::SIGTERM) }, 0);
    home.wait();
    until(WAIT, || gone(agent).then_some(()));
}

#[test]
fn what_an_agent_has_not_read_comes_from_the_next_daemon() {
    let long = "x".repeat(1024 * 1024);
    let mut home = Home::new(&format!(
        "in m1\nout begin\nout read\ngate drain\nin {long}\nin m3\nout read\nout read\nout done\neof"
    ));
    let mut w = home.start();
    w.start(&home);
    let mut t = w.open(T);
    w.fold(&mut t, |t| t.live.pending.is_empty());
    w.call(Call::Send {
        by: None,
        request: RequestId::from_u128(2),
        thread: T,
        account: AccountId(1),
        was: Prompt::default(),
        prompt: long.into(),
    });
    w.call(send(3, 1));
    home.hand_over(daemon(), daemon());
    let mut w = home.hand_over(daemon(), daemon());
    home.gate("drain");
    assert_eq!(w.ended().page.items.len(), 3);
    home.stop(true);
}

#[test]
fn an_agent_that_only_starts_goes_on_too() {
    let (mut home, mut w, gate) = preparing("in m1\nout begin\nout read\nout done\neof");
    let program = DAEMON.to_owned();
    let mut next = home.greet(ClientMsg::HandOver { program });
    assert_eq!(next.message(), ServerMsg::Stopping);
    assert_eq!(w.result(send(2, 1)).unwrap_err().code, ErrorCode::Stopping);
    gate.unlock().unwrap();
    next.eof();
    let t = home.window().ended();
    assert_eq!(
        t.page.turns[0].end.as_ref().unwrap().outcome,
        Outcome::Completed
    );
    assert_eq!(home.read("log").matches("Starting agent").count(), 1);
    home.stop(true);
}

#[test]
fn the_daemon_goes_on_itself_when_the_next_one_cannot() {
    let mut home = Home::new(
        "in m1\nout begin\nout read\nout text\nout a\ngate go\nout b\nout finish\nout done\neof",
    );
    let program = home.path("daemon");
    fs::copy(DAEMON, &program).unwrap();
    let mut w = home.spawn(home.program(&program));
    w.start(&home);
    let mut t = w.open(T);
    w.fold(&mut t, |t| text(t) == "a");
    for other in ["/bin/false", "/no/such/daemon", "/"] {
        let mut w = home.hand_over(Path::new(other), &program);
        assert_eq!(w.open(T), t);
        let log = home.read("log");
        assert!(log.contains(&format!("{other} can't take over: ")), "{log}");
    }
    home.gate("go");
    let mut w = home.window_of(&program);
    assert_eq!(text(&w.ended()), "ab");
    home.stop(true);
}

#[test]
fn an_agent_that_ends_in_between_has_ended_in_the_next_daemon() {
    let mut home = Home::new("in m1\nout begin\nout read\nerr reason\ngate go\nexit 3");
    let mut w = home.start();
    w.start(&home);
    let mut t = w.open(T);
    w.fold(&mut t, |t| t.live.pending.is_empty());
    let mut w = home.hand_over(daemon(), daemon());
    home.gate("go");
    let outcome = w.ended().page.turns.remove(0).end.unwrap().outcome;
    let exited = Failure::Exited {
        code: Some(3),
        signal: None,
        error: "reason\n".into(),
    };
    assert_eq!(outcome, Outcome::Failed(exited));
    home.stop(true);
}

#[test]
fn a_daemon_says_when_it_does_not_fit_the_window_that_asks() {
    let home = Home::new("");
    for (theirs, fits) in [(PROTO, true), (PROTO - 1, false), (PROTO + 1, false)] {
        let mut look = home.program(Path::new(DAEMON));
        let said = look.args(["upgrades", &theirs.to_string()]).output();
        let said = said.unwrap();
        assert_eq!(said.status.success(), fits);
        assert!(said.stdout.is_empty());
        let log = home.read("log");
        let refused = log.contains(&format!("the window {theirs}"));
        assert_eq!(refused, !fits, "{log}");
    }
}

/// The agent begins the second turn by itself.
const TWO_TURNS: &str = "in m1\nout begin\nout read\ngate end\nout done\ngate again\nout wake\nout done\n\
                         in m2\nout begin\nout read\nout done\neof";

/// A daemon at work whose program is another one by now, as after a build.
fn replaced(with: impl FnOnce(&Home, &Path)) -> (Home, Window, PathBuf) {
    let mut home = Home::new(TWO_TURNS);
    let program = home.path("daemon");
    fs::copy(DAEMON, &program).unwrap();
    let mut w = home.spawn(shells_in(home.program(&program)));
    w.start(&home);
    fs::rename(&program, home.path("old")).unwrap();
    with(&home, &program);
    (home, w, program)
}

#[test]
fn the_daemon_becomes_the_build_at_its_place_while_no_window_is_open() {
    let (mut home, mut w, program) = replaced(Home::build);
    let agent = home.agent_pid("pid-a");
    home.gate("end");
    w.ended();
    // Whoever has a window open loads it from there.
    w.call(Call::Watch);
    drop(w);
    home.gate("again");
    home.went_on();
    let mut w = home.window_of(&program);
    let t = w.open(T);
    assert_eq!(t.page.turns.iter().filter(|t| t.end.is_some()).count(), 2);
    w.call(send(2, 1));
    assert_eq!(w.ended().page.turns.len(), 3);
    assert!(!gone(agent));
    let log = home.read("log");
    assert_eq!(log.matches("Starting agent").count(), 1, "{log}");
    assert_eq!(log.matches("Going on as").count(), 1, "{log}");
    home.stop(true);
}

#[test]
fn a_build_does_not_come_by_itself_when_it_should_not() {
    // It does not work, it would upgrade the data, or something runs in a shell.
    for (says, code, runs) in [("", 1, false), ("/state.v1.bak", 0, false), ("", 0, true)] {
        let (mut home, w, _) = replaced(|home, place| {
            let asked = home.path("asked");
            let script = format!(
                "#!/bin/sh\necho \"$1\" >> {}\nprintf '%s' '{says}'\nexit {code}\n",
                asked.display()
            );
            fs::write(place, script).unwrap();
            fs::set_permissions(place, fs::Permissions::from_mode(0o700)).unwrap();
        });
        let build = home::build_of(&home.path("old")).unwrap();
        let mut terminal = Terminal::of(w);
        if runs {
            terminal.number("front", "sh -c 'echo front=$$; exec head -n1'");
        }
        drop(terminal);
        for (gate, so_far) in [("end", "upgrades\n"), ("again", "upgrades\nupgrades\n")] {
            home.gate(gate);
            let asked = || fs::read_to_string(home.path("asked")).ok();
            let asked = until(WAIT, || asked().filter(|a| a.len() >= so_far.len()));
            assert_eq!(asked, so_far);
        }
        let hello = ClientMsg::Hello {
            proto: PROTO,
            build: "test".into(),
        };
        let welcome = ServerMsg::Welcome {
            proto: PROTO,
            build,
        };
        assert_eq!(home.greet(hello).message(), welcome);
        let refused = || home.read("log").matches("can't take over: exit").count();
        until(WAIT, || (refused() == 2 * code).then_some(()));
        assert!(!home.read("log").contains("Going on as"));
        home.stop(!runs);
    }
}

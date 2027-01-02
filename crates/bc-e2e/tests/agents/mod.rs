use crate::support::*;
use bc_proto::*;
use serde_json::{Value, json};
use std::fs;
use std::process::Output;

const FROM: &str = "(Sent by the agent of the thread \"m1\")";

/// What the agent of `T` runs.
fn agents(home: &Home, args: &[&str]) -> Output {
    let mut cmd = home.program(DAEMON.as_ref());
    cmd.env(home::THREAD_VAR, "1").arg("agents").args(args);
    cmd.output().unwrap()
}

fn said(home: &Home, args: &[&str]) -> Value {
    let out = agents(home, args);
    assert!(out.status.success(), "{args:?}: {}", home.read("log"));
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn auto_reports_the_selected_host_and_marks_it_as_last_even_on_failure() {
    use std::os::unix::fs::PermissionsExt as _;

    let mut home = Home::new("in m1\nout begin\nout read\nout done\neof");
    crate::worktree::commit(&home);
    let mut w = home.start();
    w.call(Call::Watch);
    w.start(&home);
    w.ended();
    let path = home.path("project").canonicalize().unwrap();
    home.write(
        "state/machines.json",
        &json!({"hosts":[
            {"name":"small","ssh":"box1","projects":{(path.to_str().unwrap()):"/repo"}},
            {"name":"builder","ssh":"box2","projects":{(path.to_str().unwrap()):"/repo"}}
        ]})
        .to_string(),
    );
    home.write(
        "ssh",
        r#"#!/bin/sh
set -eu
while [ "$1" != "--" ]; do shift; done
unset BATTLECRUISER_THREAD
export BATTLECRUISER_HOME="$HOME/$2"
IFS= read -r probe
cpus=4
if [ "$2" = box2 ]; then cpus=16; fi
echo "{\"busy\":0,\"cpus\":$cpus,\"available\":1000,\"total\":2000}"
IFS= read -r key || exit 0
echo true
exec "$DAEMON" receive-check
"#,
    );
    fs::set_permissions(home.path("ssh"), fs::Permissions::from_mode(0o700)).unwrap();
    let mut check = home.command()
        .env(home::THREAD_VAR, "1")
        .env("DAEMON", DAEMON)
        .env("PATH", format!("{}:/usr/bin:/bin", home.path("").display()))
        .current_dir(path)
        .args(["run", "--host", "auto", "--", "sh", "-c",
            r#"for i in $(seq 1 200); do test -e "$HOME/finish" && exit 23; sleep 0.05; done; exit 1"#])
        .spawn().unwrap();
    let mut next = || loop {
        if let ServerMsg::RemoteChecks(checks) = w.message() {
            break checks;
        }
    };
    assert_eq!(
        next(),
        [(T, RemoteCheck::Running(["builder".into()].into()))].into()
    );
    home.write("finish", "");
    assert_eq!(check.wait().unwrap().code(), Some(23));
    assert_eq!(next(), [(T, RemoteCheck::Last("builder".into()))].into());
    home.stop(true);
}

#[test]
fn the_saved_hint_survives_restarts_and_stays_out_of_the_transcript() {
    let mut home = Home::new("in Ask before sending.\nin m1\nout begin\nout read\nout done\neof");
    let mut w = home.start();
    let hint = AgentHint {
        enabled: true,
        text: "Ask before sending.\n".into(),
    };
    assert_eq!(
        w.call(Call::SetAgentHint(hint.clone())),
        Reply::AgentHint(hint.clone())
    );
    home.stop(true);
    let mut w = home.start();
    assert_eq!(w.call(Call::AgentHint), Reply::AgentHint(hint));
    w.start(&home);
    let t = w.ended();
    assert_eq!(t.page.items[0].content, Content::User("m1".into()));
    home.stop(true);
}

#[test]
fn an_agent_opens_another_in_its_worktree_and_reads_its_answer() {
    let ask =
        "\"$BATTLECRUISERD\" agents start --wait b look here > answer-new && mv answer-new answer";
    let mut home = Home::new(&format!(
        "in m1\nout begin\nout read\nrun {ask}\ngate answer\nout done\neof"
    ));
    crate::worktree::commit(&home);
    home.write(
        "b/script",
        &format!(
            "in look here\nin \nin {FROM}\nrun env > env-new && mv env-new env\ngate env\nout begin\nout read\nout text\nout One.\nout finish\nout done\neof"
        ),
    );
    let mut w = home.start();
    let project = w.project(&home);
    let call = Call::Start {
        request: RequestId::from_u128(1),
        project,
        config: config(1),
        was: Prompt::default(),
        prompt: "m1".into(),
        worktree: true,
        approach: None,
    };
    assert_eq!(w.call(call), Reply::Thread(T));
    w.ended();
    let answer: Value = serde_json::from_str(&home.read("project--worktrees/m1/answer")).unwrap();
    assert_eq!(answer["answer"], "One.");
    assert_eq!(answer["state"], "idle");
    assert_eq!(answer["outcome"], "completed");
    assert_eq!(answer["account"], "b");
    let env = home.read("project--worktrees/m1/env");
    assert!(!env.contains("BATTLECRUISERD"), "{env}");
    let Reply::Shell(shell) = w.call(Call::Watch) else {
        panic!()
    };
    let [one, two] = shell.threads.as_slice() else {
        panic!()
    };
    assert_eq!(one.worktree, two.worktree);
    assert!(one.worktree.is_some());
    home.stop(true);
}

#[test]
fn messages_answers_and_refusals() {
    let mut home = Home::new("in m1\nout begin\nout read\nout done\neof");
    let turn = |n: u8, gate: &str| {
        format!(
            "in q{n}\nin \nin {FROM}\nout begin\nout read\n{gate}out text\nout a{n}\nout finish\nout done\n"
        )
    };
    let script = format!(
        "{}{}eof",
        turn(1, "gate go\nout choose\nin answer\n"),
        turn(2, "")
    );
    home.write("b/script", &script);
    let mut w = home.start();
    w.start(&home);
    w.ended();

    let accounts = said(&home, &["accounts"]);
    assert_eq!([&accounts[0]["name"], &accounts[1]["name"]], ["a", "b"]);
    let started = said(&home, &["start", "B", "q1"]);
    assert_eq!(started["state"], "working");
    let id = started["thread"].to_string();
    assert_eq!(said(&home, &["read", &id])["answer"], "");
    assert_eq!(said(&home, &["list"]).as_array().unwrap().len(), 2);
    home.gate("go");
    let asks = said(&home, &["wait", &id]);
    assert_eq!(asks["state"], "question");
    assert_eq!(asks["asks"][0]["ask"]["questions"][0]["text"], "Which one?");
    let ask = asks["asks"][0]["id"].to_string();
    let answered = said(&home, &["answer", "--wait", &id, &ask, "SQLite"]);
    assert_eq!(answered["answer"], "a1");
    assert_eq!(
        said(&home, &["prompt", "--wait", &id, "q2"])["answer"],
        "a2"
    );
    assert_eq!(said(&home, &["close", &id]), json!("done"));
    assert_eq!(said(&home, &["list"]).as_array().unwrap().len(), 1);

    let guide = agents(&home, &[]);
    assert!(
        String::from_utf8(guide.stdout)
            .unwrap()
            .contains("agents start")
    );
    for (args, why) in [
        (&["start", "nobody", "q"][..], "There is no account nobody"),
        (&["start", "b"], "There is no prompt"),
        (&["prompt", "1", "q"], "That is your own thread"),
        (&["wait", "77"], "There is no thread 77"),
        (&["prompt", &id, "again"], "That thread is closed"),
        (&["dance"], "Unknown command"),
    ] {
        fs::write(home.path("log"), "").unwrap();
        assert!(!agents(&home, args).status.success());
        let log = home.read("log");
        assert!(log.contains(why), "{args:?}: {log}");
    }
    let off = Call::Switch {
        feature: Feature::Agents,
        on: false,
        stop: false,
    };
    assert_eq!(w.call(off), Reply::Done);
    assert!(!agents(&home, &["list"]).status.success());
    home.stop(true);
}

#[test]
fn a_skill_says_how_to_work_and_who_does_each_stage() {
    let mut home = Home::new(
        "in Do this with Yamato, a skill of Battlecruiser. Run \"$BATTLECRUISERD\" agents skill yamato standard and follow what it prints.\nin \nin m1\nout begin\nout read\nout done\neof",
    );
    let from = FROM.replace("m1", "/yamato m1");
    home.write(
        "b/script",
        &format!("in q1\nin \nin {from}\nout begin\nout read\nout text\nout a1\nout finish\nout done\neof"),
    );
    let mut w = home.start();
    let project = w.project(&home);
    let Reply::Shell(shell) = w.call(Call::Watch) else {
        panic!()
    };
    let engine = shell.accounts[0].engine.clone();
    let mut setup = Skill::Yamato.usual();
    for seat in setup.lineups[0].seats.values_mut() {
        *seat = Seat {
            engine: engine.clone(),
            model: None,
            effort: None,
            account: None,
        };
    }
    setup.lineups[0].seats.remove("review");
    let refused = |home: &Home, args: &[&str], why: &str| {
        fs::write(home.path("log"), "").unwrap();
        assert!(!agents(home, args).status.success());
        let log = home.read("log");
        assert!(log.contains(why), "{args:?}: {log}");
    };
    setup.on = true;
    assert_eq!(w.call(Call::SetSkill(setup.clone())), Reply::Done);
    let call = Call::Start {
        request: RequestId::from_u128(1),
        project,
        config: config(1),
        was: Prompt::default(),
        prompt: "/yamato m1".into(),
        worktree: false,
        approach: None,
    };
    assert_eq!(w.call(call), Reply::Thread(T));
    let t = w.ended();
    assert_eq!(t.page.items[0].content, Content::User("/yamato m1".into()));

    let guide = String::from_utf8(agents(&home, &["skill", "yamato"]).stdout).unwrap();
    assert!(guide.contains("start yamato:standard:STAGE"), "{guide}");
    assert!(guide.contains("## exec") && !guide.contains("## review"));
    for (args, why) in [
        (&["skill", "zergling"][..], "zergling is not switched on"),
        (&["skill", "yamato", "other"], "There is no line-up other"),
        (&["start", "yamato:review", "q"], "has no stage review"),
        (
            &[
                "start",
                "--except",
                "1",
                "--except",
                "2",
                "yamato:exec",
                "q",
            ],
            "No other account has",
        ),
    ] {
        refused(&home, args, why);
    }
    let args = ["start", "--wait", "--except", "1", "yamato:exec", "q1"];
    let stage = said(&home, &args);
    assert_eq!(stage["answer"], "a1");
    assert_eq!(
        (&stage["account"], &stage["account_id"]),
        (&json!("b"), &json!(2))
    );

    setup.on = false;
    assert_eq!(w.call(Call::SetSkill(setup)), Reply::Done);
    refused(&home, &["skill", "yamato"], "yamato is not switched on");
    refused(&home, &["start", "yamato:exec", "q"], "not switched on");
    home.stop(true);
}

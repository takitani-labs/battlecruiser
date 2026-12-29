use super::*;

#[test]
fn commands_are_known_before_a_thread_has_an_agent() {
    let mut home = accounts("signed_out", "resume_other_account");
    home.write(
        &format!("{WORK}/.claude.json"),
        r#"{"skillUsage":{"review":{"usageCount":3,"lastUsedAt":0}}}"#,
    );
    let mut w = launch(&mut home);
    let account = shell(&mut w).accounts[0].id;
    let path = home.path("project").display().to_string();
    let Reply::Project(project) = w.call(Call::AddProject { path }) else {
        panic!()
    };
    let place = Place::NewIn(project);
    let Reply::Commands(commands) = w.call(Call::Commands { account, place }) else {
        panic!()
    };
    let names: Vec<_> = commands.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names[0], "/review", "{names:?}");
    assert!(names.contains(&"/compact"));
    let launch: Value = serde_json::from_str(&home.read(&format!("{WORK}/launch.json"))).unwrap();
    assert_eq!(launch["cwd"], home.path("project").to_str().unwrap());
    // It was told nothing that costs a turn.
    assert_eq!(told(&home, WORK), Vec::<Value>::new());
    home.stop(true);
}

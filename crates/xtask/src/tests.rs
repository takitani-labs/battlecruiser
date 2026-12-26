use super::*;

#[test]
fn resident_memory_comes_from_the_exact_rollup_field() {
    let rollup = "55c0-7ffd ---p 00000000 00:00 0  [rollup]\nPss: 400 kB\nRss:   1280 kB\nPrivate_Dirty: 200 kB\n";
    assert_eq!(rss_mb(rollup), Some(1.25));
    assert!(rss(std::process::id()).unwrap() > 0.);
    for bad in [
        "",
        "Pss: 10 kB",
        "Rss: bogus kB",
        "Rss: -1 kB",
        "Rss: 7 MB",
        "Rss: 0 kB",
    ] {
        assert_eq!(rss_mb(bad), None);
    }
}

#[test]
fn the_defaults_are_those_of_the_budgets() {
    let options = Options::parse(std::iter::empty()).unwrap();
    assert_eq!((options.runs(), options.idle_seconds()), (20, 10));
    let script = options.script();
    for step in [
        "idle:10000",
        "scroll:120:300:300:-240",
        "scroll:120:300:300:240",
        "scroll:600:300:300:160",
        "scroll:1300:300:300:160",
    ] {
        assert!(
            script.split(',').any(|s| s == step),
            "{step} is not in {script}"
        );
    }
    assert!(options.daemon == Daemon::Real);
    let quick = Options::parse(
        ["--quick", "--daemon", "fake"]
            .map(String::from)
            .into_iter(),
    )
    .unwrap();
    assert_eq!((quick.runs(), quick.idle_seconds()), (3, 3));
    assert!(quick.daemon == Daemon::Fake);
    for args in [["--runs", "0"], ["--daemon", "typo"], ["--typo", "5"]] {
        assert!(Options::parse(args.into_iter().map(String::from)).is_err());
    }
}

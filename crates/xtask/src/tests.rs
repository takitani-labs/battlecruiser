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
fn the_default_is_twenty_launches_with_the_real_daemon() {
    let options = Options::parse(std::iter::empty()).unwrap();
    assert_eq!(options.runs, 20);
    assert!(options.daemon == Daemon::Real);
    for args in [["--runs", "0"], ["--daemon", "typo"], ["--typo", "5"]] {
        assert!(Options::parse(args.into_iter().map(String::from)).is_err());
    }
}

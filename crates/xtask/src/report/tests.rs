use super::*;

const LOG: &str = r#"{"step":"key","draws":1,"p50_ms":1.2,"p95_ms":1.2,"max_ms":1.2}
{"step":"idle","draws":0,"p50_ms":null,"p95_ms":null,"max_ms":null}
{"step":"scroll","draws":198,"p50_ms":1.5,"p95_ms":3.1,"max_ms":8.0}
{"step":"scroll","draws":200,"p50_ms":1.5,"p95_ms":3.2,"max_ms":4.0}
{"step":"load","thread":10,"items":10002,"threads":1000}
{"step":"scroll","draws":300,"p50_ms":1.5,"p95_ms":3.3,"max_ms":5.0}
{"step":"send","draws":180,"p50_ms":1.5,"p95_ms":3.4,"max_ms":6.0}
{"step":"paste","ms":40.5}
{"step":"key","draws":2,"p50_ms":1.2,"p95_ms":1.2,"max_ms":1.2}
{"step":"scroll","draws":301,"p50_ms":1.5,"p95_ms":3.7,"max_ms":7.0}"#;

fn launch(software: bool, first_frame_ms: f64, window_mb: f64, daemon_mb: f64) -> Launch {
    Launch {
        gpu: Gpu {
            adapter: "test".into(),
            software,
        },
        first_frame_ms,
        window_mb,
        daemon_mb,
    }
}

fn report(software: bool, log: &str) -> Result<Report> {
    Report::new(
        Daemon::Fake,
        launch(software, 600., 300., 30.),
        &[launch(software, 100., 100., 10.)],
        Some(Draws::parse(log, 10)?),
        None,
    )
}

#[test]
fn median_averages_the_two_middle_samples() {
    assert_eq!(median(vec![]), None);
    assert_eq!(median(vec![3.]), Some(3.));
    assert_eq!(median(vec![1000., 6., 2., 8., 4.]), Some(6.));
    assert_eq!(median(vec![1000., 6., 2., 8.]), Some(7.));
}

#[test]
fn each_sample_counts_both_processes_before_taking_the_median() {
    let samples = [
        launch(false, 90., 100., 70.),
        launch(false, 100., 120., 40.),
        launch(false, 800., 130., 5.),
    ];
    let cold = launch(false, 800., 100., 50.);
    let r = Report::new(Daemon::Real, cold, &samples, None, None).unwrap();
    assert_eq!(r.first_frame_ms, 100.);
    assert_eq!(r.total_mb, 160.);
    assert_eq!(r.failures().len(), 1);
    assert!(r.failures()[0].contains("idle memory"));
}

#[test]
fn frame_lists_keep_both_directions_and_require_the_whole_workload() {
    let draws = Draws::parse(LOG, 10).unwrap();
    let timings = draws.frames.map(|(step, f)| (step, f.draws, f.p95_ms));
    assert_eq!(
        timings,
        [
            ("sidebar_down", 198, Some(3.1)),
            ("sidebar_up", 200, Some(3.2)),
            ("thread", 300, Some(3.3)),
            ("stream", 180, Some(3.4)),
            ("pictures", 301, Some(3.7)),
            ("idle", 0, None)
        ]
    );
    for bad in [
        LOG.replace("10002", "106"),
        LOG.replace("1000}", "40}"),
        LOG.replace("send", "scroll"),
        LOG.replace("3.4", "-1"),
        LOG.replace("3.4", "null"),
        LOG.replace("3.4", "8"),
        LOG.replace("180", "0"),
        LOG.replace("40.5", "null"),
        LOG.replace("paste", "send"),
        format!("{LOG}\n{{}}"),
        "no frames".into(),
    ] {
        assert!(report(false, &bad).is_err(), "{bad}");
    }
}

#[test]
fn only_software_skips_the_draw_limit() {
    assert!(report(false, LOG).unwrap().failures().is_empty());
    let slow = LOG.replace("3.1", "5.6").replace("3.4", "5.9");
    let failures = report(false, &slow).unwrap().failures();
    assert_eq!(failures.len(), 2);
    assert!(failures[0].contains("sidebar down"));
    assert!(failures[1].contains("stream"));
    assert!(report(true, &slow).unwrap().failures().is_empty());
}

#[test]
fn both_renderers_gate_launch_memory_and_idle() {
    let busy = LOG.replace(
        r#""draws":0,"p50_ms":null,"p95_ms":null,"max_ms":null"#,
        r#""draws":1,"p50_ms":1,"p95_ms":1,"max_ms":1"#,
    );
    for (software, launch, rss) in [(false, 200., 150.), (true, 400., 230.)] {
        let mut r = report(software, &busy).unwrap();
        r.first_frame_ms = launch - 0.01;
        r.total_mb = rss - 0.01;
        assert_eq!(r.failures().len(), 1);
        assert!(r.failures()[0].contains("idle draws"));
        r.first_frame_ms = launch;
        r.total_mb = rss;
        assert_eq!(r.failures().len(), 3);
    }
}

#[test]
fn a_paste_has_a_limit_on_both_renderers() {
    for (software, limit) in [(false, 100.), (true, 1000.)] {
        let mut r = report(software, LOG).unwrap();
        r.draws.as_mut().unwrap().paste_ms = limit;
        let failures = r.failures();
        assert_eq!(failures.len(), 1);
        assert!(failures[0].contains("pasted picture"));
    }
}

#[test]
fn only_idle_can_have_no_draws() {
    for (step, name) in [
        (0, "key"),
        (2, "sidebar down"),
        (3, "sidebar up"),
        (5, "thread"),
        (6, "send"),
        (9, "pictures"),
    ] {
        let mut lines: Vec<_> = LOG.lines().map(str::to_owned).collect();
        let mut empty: serde_json::Value = serde_json::from_str(&lines[1]).unwrap();
        let original: serde_json::Value = serde_json::from_str(&lines[step]).unwrap();
        empty["step"] = original["step"].clone();
        lines[step] = empty.to_string();
        let error = report(true, &lines.join("\n")).err().unwrap();
        assert!(error.to_string().contains(name), "{error}");
    }
}

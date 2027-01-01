use super::*;
use crate::links::enrich::Enriched;
use crate::links::sync::ImportedLink;

#[test]
fn saving_enriching_syncing_and_attaching_links_flows_end_to_end() {
    let mut c = empty();
    c.ok(Call::Watch);

    // Save an X tweet from the phone with a note and project.
    let out = c.call_as(
        1,
        Call::SaveLink {
            url: "https://x.com/alice/status/12345?s=20".into(),
            title: None,
            note: Some("check for battlecruiser".into()),
            source: LinkSource::Phone,
            project: Some(P),
        },
    );
    assert!(out.iter().any(|o| matches!(o, Out::WriteLinkFile(_))));
    assert!(out.iter().any(|o| matches!(o, Out::EnrichLink { .. })));
    assert!(
        out.iter()
            .any(|o| matches!(o, Out::Send(_, msg) if matches!(**msg, ServerMsg::LinksInbox(1))))
    );

    let Reply::Link(saved) = reply(out, 1).unwrap() else {
        panic!();
    };
    assert_eq!(saved.canonical, "x:status:12345");
    assert_eq!(saved.url, "https://x.com/alice/status/12345");
    assert_eq!(saved.note, "check for battlecruiser");
    assert_eq!(saved.project, Some(P));
    assert!(!saved.enriched);

    // Enrichment arrives and pushes updated SavedLink.
    let out = c.apply(Input::LinkEnriched {
        id: saved.id,
        enriched: Some(Enriched {
            title: "@alice: Great Rust trick".into(),
            author: "Alice (@alice)".into(),
            body: "Use zero-copy parsing".into(),
            expanded_urls: vec!["https://github.com/alice/zero".into()],
            ..Enriched::default()
        }),
        content_saved: true,
        force_triage: false,
    });
    assert!(out.iter().any(|o| matches!(
        o,
        Out::WriteLinkFile(l) if l.enriched && l.content_saved && l.author == "Alice (@alice)"
    )));
    assert!(
        out.iter()
            .any(|o| matches!(o, Out::Send(_, msg) if matches!(**msg, ServerMsg::Link(ref l) if l.title == "@alice: Great Rust trick")))
    );

    // Sync settings default to Browser (Chrome) and can switch to Command.
    let Reply::LinkSyncSettings {
        config: sync_cfg, ..
    } = c.ok(Call::LinkSyncSettings)
    else {
        panic!();
    };
    assert_eq!(sync_cfg.source, LinkSyncSource::Browser);
    assert_eq!(sync_cfg.interval_minutes, 0);

    let custom = LinkSyncConfig {
        source: LinkSyncSource::Command,
        command: "x-bookmarks --jsonl".into(),
        interval_minutes: 15,
        max_items: 80,
        save_content: true,
        mirror_to_project: true,
        triage_account: Some(A),
        triage_model: String::new(),
        triage_auto: true,
    };
    let out = c.call_as(2, Call::ConfigureLinkSync(custom.clone()));
    assert!(
        out.iter()
            .any(|o| matches!(o, Out::LinkSyncTimer(Some(15))))
    );
    assert!(
        out.iter()
            .any(|o| matches!(o, Out::SyncProjectMirror { .. }))
    );
    assert_eq!(reply(out, 2), Ok(Reply::Done));

    // Trigger sync -> emits Out::SyncLinks with the configured source.
    let out = c.call_as(3, Call::SyncLinks);
    assert!(
        out.iter()
            .any(|o| matches!(o, Out::SyncLinks(cfg) if *cfg == custom))
    );

    // Sync returns 1 duplicate (same tweet ID) and 1 new bookmark.
    let out = c.apply(Input::LinksSynced(Ok(vec![
        ImportedLink {
            url: "https://twitter.com/alice/status/12345".into(),
            title: String::new(),
            author: "@alice".into(),
            body: "Use zero-copy parsing".into(),
            expanded_urls: vec![],
            note: String::new(),
            created_at: Some(50),
            needs_enrich: false,
        },
        ImportedLink {
            url: "https://x.com/bob/status/99999".into(),
            title: "@bob: GPUI tip".into(),
            author: "@bob".into(),
            body: "Cache uniform_list rows".into(),
            expanded_urls: vec![],
            note: String::new(),
            created_at: Some(60),
            needs_enrich: false,
        },
    ])));
    assert!(
        out.iter()
            .any(|o| matches!(o, Out::Send(_, msg) if matches!(**msg, ServerMsg::LinkSync(ref s) if !s.syncing && s.last_added == 1)))
    );
    assert!(
        out.iter()
            .any(|o| matches!(o, Out::Send(_, msg) if matches!(**msg, ServerMsg::LinksInbox(2))))
    );

    // Sending a prompt containing `[Link #1 ...]` records thread usage automatically.
    let Reply::Thread(thread_id) = c.ok(Call::Start {
        request: req(1),
        project: P,
        config: config(A),
        was: Prompt::default(),
        prompt: format!(
            "Investigate [Link #{} @alice: Great Rust trick]",
            saved.id.0
        )
        .into(),
        worktree: false,
        approach: None,
    }) else {
        panic!();
    };
    let Reply::Links { list, .. } = c.ok(Call::Links) else {
        panic!();
    };
    let used = list.iter().find(|l| l.id == saved.id).unwrap();
    assert_eq!(used.used_in, vec![thread_id]);

    // Turning off Feature::Links stops background sync and refuses Call::Links.
    let out = c.call_as(
        4,
        Call::Switch {
            feature: Feature::Links,
            on: false,
            stop: false,
        },
    );
    assert!(out.iter().any(|o| matches!(o, Out::StopLinkSync)));
    let err = reply(c.call_as(5, Call::Links), 5).unwrap_err();
    assert_eq!(err.code, ErrorCode::Denied);
}

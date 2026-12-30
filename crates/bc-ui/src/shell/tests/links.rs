use super::*;
use bc_proto::{LinkId, LinkSource, LinkSyncStatus, SavedLink};

fn sample_link(id: i64, title: &str, body: &str, archived: bool) -> SavedLink {
    SavedLink {
        id: LinkId(id),
        url: format!("https://x.com/user/status/{}", 1000 + id),
        canonical: format!("x:status:{}", 1000 + id),
        source: if id % 2 == 0 {
            LinkSource::Bookmarks
        } else {
            LinkSource::Phone
        },
        title: title.into(),
        author: "@user".into(),
        body: body.into(),
        expanded_urls: vec!["https://github.com/org/repo".into()],
        note: String::new(),
        project: None,
        summary: String::new(),
        noise: false,
        noise_reason: String::new(),
        content_saved: false,
        triaged: false,
        archived,
        enriched: true,
        created_at: id * 1000,
        updated_at: id * 1000,
        used_in: vec![],
    }
}

#[gpui::test]
fn links_inbox_opens_from_sidebar_filters_thousands_and_attaches(cx: &mut TestAppContext) {
    let mut data = snapshot(1);
    data.links_inbox = 2500;
    let (app, cx) = setup(cx, data);
    assert!(cx.debug_bounds("links inbox").is_some());

    // Open links inbox via shortcut.
    key(cx, "ctrl-l");
    assert!(cx.debug_bounds("links view").is_some());
    let (id, call) = app.call();
    assert_eq!(call, Call::Links);

    // Feed 2,500 links to exercise virtualized rendering and filtering at scale.
    let mut list: Vec<SavedLink> = (1..=2500)
        .map(|i| {
            sample_link(
                i,
                &format!("@dev: Interesting rust finding #{i}"),
                "Deep dive on performance",
                false,
            )
        })
        .collect();
    list.push(sample_link(
        2501,
        "@special: Unique GPUI investigation",
        "Check virtualized rows",
        false,
    ));
    app.reply(
        id,
        Reply::Links {
            list,
            status: LinkSyncStatus::default(),
        },
        cx,
    );

    // Filter down to the unique item and press Enter to attach to the open thread.
    cx.simulate_input("Unique GPUI");
    cx.run_until_parked();
    key(cx, "enter");
    let (id, call) = app.call();
    assert_eq!(
        call,
        Call::AttachLink {
            id: LinkId(2501),
            thread: None
        }
    );
    app.reply(
        id,
        Reply::LinkMark("[Link #2501 @special: Unique GPUI investigation]".into()),
        cx,
    );

    // Inbox closes and the mark is inserted into the thread's composer.
    assert!(cx.debug_bounds("links view").is_none());
    focused(cx, context::COMPOSER);
    let draft = cx.update(|w, cx| focused_field(w, cx).unwrap().read(cx).value().to_string());
    assert!(
        draft.contains("[Link #2501 @special: Unique GPUI investigation]"),
        "{draft}"
    );
}

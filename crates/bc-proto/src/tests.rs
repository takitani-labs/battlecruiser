use super::*;

#[test]
fn a_match_with_a_wrong_border_can_overlap_the_next_one() {
    assert!(Prompt::from("xa a a").contains(&"a a".into()));
    assert!(Prompt::from("日é é é!").contains(&"é é".into()));
    assert!(!Prompt::from("日é é日").contains(&"é é".into()));
}

#[test]
fn searching_repeated_words_takes_less_than_a_second() {
    use std::time::{Duration, Instant};

    for word in ["a", "a "] {
        let text = Prompt::from(word.repeat(1024 * 1024 / word.len()));
        let half = Prompt::from(&text.text[..text.text.len() / 2]);
        let start = Instant::now();
        assert_eq!(text.contains(&half), word == "a ");
        assert!(start.elapsed() < Duration::from_secs(1));
    }
}

fn text(id: i64, turn: i64, status: Status, text: &str) -> Item {
    Item {
        id: ItemId(id),
        turn: Some(TurnId(turn)),
        at: 0,
        ended: (status != Status::Running).then_some(1),
        status,
        content: Content::Text(text.into()),
        parts: vec![],
    }
}

fn change(items: Vec<Item>) -> Change {
    Change {
        thread: ThreadId(1),
        turns: vec![],
        items,
        removed: vec![],
        live: None,
    }
}

fn append(item: i64, at: u64, text: &str) -> Append {
    Append {
        thread: ThreadId(1),
        item: ItemId(item),
        at,
        text: text.into(),
    }
}

#[test]
fn a_streamed_text_ends_as_the_final_one() {
    let mut t = Transcript::default();
    t.apply(change(vec![text(5, 4, Status::Running, "")]));
    assert_eq!(t.append(&append(5, 0, "olá")), Ok(()));
    assert_eq!(t.append(&append(5, 4, " mundo")), Ok(()));
    assert_eq!(t.page.items, [text(5, 4, Status::Running, "olá mundo")]);
    t.apply(change(vec![text(5, 4, Status::Done, "olá, mundo")]));
    assert_eq!(t.page.items, [text(5, 4, Status::Done, "olá, mundo")]);
}

#[test]
fn text_that_does_not_continue_is_refused() {
    let mut t = Transcript::default();
    t.apply(change(vec![text(5, 4, Status::Running, "olá")]));
    assert_eq!(t.append(&append(5, 3, "!")), Err(OutOfStep));
    assert_eq!(t.append(&append(6, 0, "!")), Err(OutOfStep));
    assert_eq!(t.page.items, [text(5, 4, Status::Running, "olá")]);
}

#[test]
fn a_change_to_a_turn_that_is_not_loaded_is_not_shown() {
    let newest = Page {
        items: vec![text(50, 49, Status::Done, "new")],
        more: Some(50),
        ..Page::default()
    };
    let mut t = Transcript {
        page: newest,
        ..Transcript::default()
    };
    t.apply(change(vec![text(7, 4, Status::Done, "old")]));
    assert_eq!(t.page.items.len(), 1);
    t.prepend(Page {
        items: vec![text(7, 4, Status::Done, "old")],
        ..Page::default()
    });
    t.apply(change(vec![text(6, 4, Status::Done, "older")]));
    assert_eq!(
        t.page.items.iter().map(|i| i.id.0).collect::<Vec<_>>(),
        [6, 7, 50]
    );
}

#[test]
fn a_turn_that_is_there_changes_also_when_its_first_items_are_not_loaded() {
    let turn = |id, end| Turn {
        id: TurnId(id),
        account: Some(AccountId(1)),
        by_agent: false,
        at: 0,
        end,
    };
    let mut t = Transcript::default();
    t.page.turns.push(turn(4, None));
    t.page.items.push(text(50, 4, Status::Done, "new"));
    t.page.more = Some(50);
    let end = Some(End {
        at: 9,
        outcome: Outcome::Stopped,
    });
    t.apply(Change {
        turns: vec![turn(3, end.clone()), turn(4, end.clone())],
        ..change(vec![text(4, 4, Status::Done, "asked")])
    });
    assert_eq!(t.page.turns, [turn(4, end)]);
    assert_eq!(t.page.items.len(), 1);
}

#[test]
fn an_append_before_a_partial_page_can_wait_for_that_page() {
    let mut t = Transcript::default();
    t.page.items.push(text(50, 49, Status::Running, "new"));
    t.page.more = Some(50);
    assert_eq!(t.append(&append(7, 9, "old")), Ok(()));
    assert_eq!(t.append(&append(50, 0, "bad offset")), Err(OutOfStep));
    assert_eq!(t.append(&append(51, 0, "unknown")), Err(OutOfStep));
    assert_eq!(t.page.items, [text(50, 49, Status::Running, "new")]);
    t.page.more = None;
    assert_eq!(t.append(&append(7, 9, "old")), Err(OutOfStep));
}

#[test]
fn removed_items_go() {
    let mut t = Transcript::default();
    t.apply(change(vec![
        text(5, 4, Status::Running, "a"),
        text(6, 4, Status::Running, "b"),
    ]));
    t.apply(Change {
        removed: vec![ItemId(5), ItemId(99)],
        ..change(vec![])
    });
    assert_eq!(t.page.items, [text(6, 4, Status::Running, "b")]);
}

fn subagent(id: i64, calls: u32) -> Subagent {
    Subagent {
        id: ItemId(id),
        work: None,
        parent: (id > 5).then_some(ItemId(5)),
        account: None,
        engine: None,
        opened: None,
        title: "check the links".into(),
        sort: "Explore".into(),
        status: Status::Running,
        at: 1,
        ended: None,
        calls,
        line: "Edit importer.rs".into(),
    }
}

#[test]
fn entries_of_the_list_replace_each_other_and_go() {
    let mut t = Transcript::default();
    let mut push = |changed, removed| {
        let news = Subagents {
            thread: ThreadId(1),
            changed,
            removed,
        };
        news.apply(&mut t.subagents);
        t.subagents.clone()
    };
    push(vec![subagent(9, 0), subagent(5, 1)], vec![]);
    let all = push(vec![subagent(7, 0), subagent(9, 4)], vec![]);
    assert_eq!(all, [subagent(5, 1), subagent(7, 0), subagent(9, 4)]);
    let left = push(vec![subagent(5, 2)], vec![ItemId(9), ItemId(7), ItemId(99)]);
    assert_eq!(left, [subagent(5, 2)]);
    assert_eq!(left[0].thread(), ThreadId(5));
    let mut delegated = left[0].clone();
    delegated.opened = Some(ThreadId(42));
    assert_eq!(delegated.thread(), ThreadId(42));
}

#[test]
fn threads_that_need_the_person_come_first() {
    let thread = |id, state, returned| Thread {
        id: ThreadId(id),
        project: ProjectId(1),
        title: String::new(),
        config: Config {
            mode: None,
            account: AccountId(1),
            model: None,
            effort: None,
            teleport: None,
            ultracode: false,
        },
        state,
        since: 0,
        returned,
        unseen: false,
        worktree: None,
        elsewhere: None,
        closed: None,
        snoozed: None,
        highlights: vec![],
        highlights_more: 0,
        suggestion: None,
        opened_by: None,
        approach: Default::default(),
    };
    let snoozed = |id, at| Thread {
        snoozed: Some(at),
        ..thread(id, State::Idle, 80)
    };
    let closed = |id, at| Thread {
        closed: Some(at),
        ..thread(id, State::Idle, 90)
    };
    assert!(thread(1, State::Idle, 30).is_open());
    assert!(!snoozed(8, 40).is_open());
    assert!(!closed(6, 50).is_open());
    let mut threads = [
        closed(6, 50),
        closed(7, 60),
        snoozed(8, 40),
        snoozed(9, 70),
        thread(1, State::Idle, 30),
        thread(2, State::Question, 10),
        thread(3, State::Working, 40),
        thread(4, State::Approval, 20),
        thread(5, State::Idle, 30),
    ];
    threads.sort_by_key(Thread::order);
    assert_eq!(threads.map(|t| t.id.0), [4, 2, 3, 5, 1, 9, 8, 7, 6]);
}

/// Two versions have to understand each other here, so these are the bytes and not only a round trip.
#[test]
fn the_handshake_keeps_its_shape() {
    let line = |msg: Vec<u8>| String::from_utf8(msg).unwrap();
    let hello = encode(&ClientMsg::Hello {
        proto: 1,
        build: "b".into(),
    });
    assert_eq!(line(hello), "{\"hello\":{\"proto\":1,\"build\":\"b\"}}\n");
    let stop = encode(&ClientMsg::Stop { if_idle: true });
    assert_eq!(line(stop), "{\"stop\":{\"if_idle\":true}}\n");
    let welcome = encode(&ServerMsg::Welcome {
        proto: 1,
        build: "b".into(),
    });
    assert_eq!(
        line(welcome),
        "{\"welcome\":{\"proto\":1,\"build\":\"b\"}}\n"
    );
    let refused = encode(&ServerMsg::Refused {
        proto: 1,
        build: "b".into(),
        running: 2,
    });
    assert_eq!(
        line(refused),
        "{\"refused\":{\"proto\":1,\"build\":\"b\",\"running\":2}}\n"
    );
    assert_eq!(line(encode(&ServerMsg::Stopping)), "\"stopping\"\n");
}

#[test]
fn sound_levels_survive_the_wire() {
    for level in [0, 1, 128, 255] {
        let msg = ServerMsg::SoundLevel { listen: 42, level };
        assert_eq!(
            serde_json::from_slice::<ServerMsg>(&encode(&msg)).unwrap(),
            msg
        );
    }
}

#[test]
fn a_reply_survives_the_wire() {
    for result in [
        Ok(Reply::Opened(Transcript {
            page: Page {
                items: vec![text(5, 4, Status::Done, "a\nb")],
                ..Page::default()
            },
            subagents: vec![subagent(3, 7)],
            ..Transcript::default()
        })),
        Err(CallError {
            code: ErrorCode::OtherAccount,
            message: "no".into(),
        }),
    ] {
        let msg = ServerMsg::Reply { id: 7, result };
        let line = encode(&msg);
        assert_eq!(line.iter().filter(|b| **b == b'\n').count(), 1);
        assert_eq!(serde_json::from_slice::<ServerMsg>(&line).unwrap(), msg);
    }
}

#[test]
fn picture_ids_are_exactly_64_lowercase_hex_digits() {
    let id = PictureId(std::array::from_fn(|i| i as u8));
    let hex = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
    assert_eq!(id.to_string(), hex);
    assert_eq!(
        serde_json::from_slice::<PictureId>(&encode(&id)).unwrap(),
        id
    );
    for bad in [
        hex[..63].into(),
        format!("{hex}0"),
        "../".into(),
        format!("../{}", &hex[3..]),
        "é".repeat(32),
        hex.to_uppercase(),
        "g".repeat(64),
    ] {
        assert!(
            serde_json::from_slice::<PictureId>(&encode(&bad)).is_err(),
            "{bad}"
        );
    }
    assert!(serde_json::from_str::<PictureId>("123").is_err());
}

#[test]
fn a_send_and_a_text_only_prompt_keep_their_wire_format() {
    assert_eq!(
        encode(&Prompt::from("hi")),
        b"{\"text\":\"hi\",\"pictures\":[]}\n"
    );
    let message = ClientMsg::Call {
        id: 7,
        call: Call::Send {
            by: None,
            request: RequestId::from_u128(1),
            thread: ThreadId(2),
            account: AccountId(3),
            was: Prompt::default(),
            prompt: Prompt {
                text: "look".into(),
                pictures: vec![Picture {
                    id: PictureId([0xab; 32]),
                    width: 4,
                    height: 5,
                    bytes: 6,
                }],
            },
        },
    };
    let line = concat!(
        r#"{"call":{"id":7,"call":{"send":{"request":"00000000-0000-0000-0000-000000000001","#,
        r#""thread":2,"account":3,"was":{"text":"","pictures":[]},"prompt":{"text":"look","#,
        r#""pictures":[{"id":"abababababababababababababababababababababababababababababababab","#,
        r#""width":4,"height":5,"bytes":6}]}}}}}"#,
        "\n"
    );
    assert_eq!(encode(&message), line.as_bytes());
    assert_eq!(serde_json::from_str::<ClientMsg>(line).unwrap(), message);
}

#[test]
fn account_choices_survive_storage_and_the_wire() {
    assert_eq!(PROTO, 55);
    let old = serde_json::json!({
        "id": 4, "name":"work", "engine":"claude", "home":"/work",
        "present":true, "models":[]
    });
    let mut account: Account = serde_json::from_value(old).unwrap();
    assert_eq!(account.defaults, Defaults::default());
    assert!(
        serde_json::to_value(&account)
            .unwrap()
            .get("defaults")
            .is_none()
    );
    assert!(account.in_use());
    account.present = false;
    assert!(!account.in_use());
    account.present = true;
    for used in [None, Some(false), Some(true)] {
        account.used = used;
        let stored = serde_json::to_value(&account).unwrap();
        assert_eq!(stored.get("used"), Some(&serde_json::json!(used)));
        let back: Account = serde_json::from_value(stored).unwrap();
        assert_eq!(back.used, used);
        assert_eq!(back.in_use(), used == Some(true));
    }
    account.defaults = Defaults {
        model: Some("opus".into()),
        efforts: [
            ("opus".into(), "high".into()),
            ("sonnet".into(), "low".into()),
        ]
        .into(),
    };
    let stored = serde_json::to_value(&account).unwrap();
    assert_eq!(
        stored["defaults"],
        serde_json::json!({
            "model":"opus", "efforts":{"opus":"high","sonnet":"low"}
        })
    );
    assert_eq!(serde_json::from_value::<Account>(stored).unwrap(), account);
    for choice in [
        DefaultChoice::Model(Some("opus".into())),
        DefaultChoice::Model(None),
        DefaultChoice::Effort {
            model: "opus".into(),
            effort: Some("high".into()),
        },
        DefaultChoice::Effort {
            model: "opus".into(),
            effort: None,
        },
    ] {
        assert_eq!(
            serde_json::from_slice::<DefaultChoice>(&encode(&choice)).unwrap(),
            choice
        );
        let call = Call::SetDefault {
            account: account.id,
            choice,
        };
        assert_eq!(
            serde_json::from_slice::<Call>(&encode(&call)).unwrap(),
            call
        );
    }
    for call in [
        Call::Choose {
            accounts: vec![(account.id, false)],
            search: true,
        },
        Call::LookForAccounts,
        Call::SignIn {
            account: AccountId(4),
        },
        Call::Sent {
            place: Place::NewIn(ProjectId(4)),
            after: Some((2, 9)),
        },
    ] {
        assert_eq!(
            serde_json::from_slice::<Call>(&encode(&call)).unwrap(),
            call
        );
    }
    let msg = ServerMsg::Search(false);
    assert_eq!(
        serde_json::from_slice::<ServerMsg>(&encode(&msg)).unwrap(),
        msg
    );
}

#[test]
fn defaults_round_trip_with_either_field_missing() {
    for value in [
        serde_json::json!({"model": "opus"}),
        serde_json::json!({"efforts": {"opus": "high"}}),
    ] {
        let defaults: Defaults = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(defaults).unwrap(), value);
    }
}

#[test]
fn account_defaults_follow_the_chosen_model_and_its_available_efforts() {
    let mut a: Account = serde_json::from_value(serde_json::json!({
        "id": 4, "name":"work", "engine":"test", "home":"/work", "present":true,
        "model":"b", "effort":"low", "models":[
            {"id":"a", "name":"A", "efforts":["medium","high"], "effort":"medium"},
            {"id":"b", "name":"B", "efforts":["low","high"]}
        ],
        "defaults":{"model":"a","efforts":{"a":"high","b":"high"}}
    }))
    .unwrap();
    assert_eq!(a.default_model_override(), Some("a"));
    assert_eq!(a.default_model_id(), Some("a"));
    assert_eq!(a.default_model_name(), Some("A"));
    assert_eq!(a.effective_model(None), a.models.first());
    assert_eq!(a.effective_model(Some("b")), a.models.get(1));
    assert_eq!(a.effective_model(Some("gone")), None);
    assert_eq!(a.default_effort_override(Some("gone")), None);
    assert_eq!(a.effective_default_effort(None), Some("high"));
    a.defaults.efforts.insert("a".into(), "obsolete".into());
    assert_eq!(a.default_effort_override(None), None);
    assert_eq!(a.effective_default_effort(None), Some("medium"));
    a.defaults.model = Some("gone".into());
    assert_eq!(a.default_model_override(), None);
    assert_eq!(a.default_model_name(), Some("B"));
    assert_eq!(a.effective_model(None), a.models.get(1));
    assert_eq!(a.default_effort_override(None), Some("high"));
    a.defaults.efforts.remove("b");
    assert_eq!(a.effective_default_effort(None), Some("low"));
    a.model = Some("alias".into());
    a.defaults.efforts.insert("a".into(), "high".into());
    assert_eq!(a.default_model_name(), Some("alias"));
    assert_eq!(a.default_model_id(), Some("alias"));
    assert_eq!(a.default_effort_model_id(None), Some("alias"));
    assert_eq!(a.default_effort_model_id(Some("a")), Some("a"));
    assert_eq!(a.effective_model(None), a.models.first());
    assert_eq!(a.default_effort_override(Some("a")), Some("high"));
    assert_eq!(a.default_effort_override(None), None);
    a.defaults.efforts.insert("alias".into(), "high".into());
    assert_eq!(a.default_effort_override(None), None);
    assert_eq!(a.effective_default_effort(None), Some("medium"));
    a.defaults.efforts.clear();
    a.model = None;
    assert_eq!(a.default_model_id(), Some("a"));
    assert_eq!(a.default_model_name(), Some("A"));
    a.models[0].effort = None;
    assert_eq!(a.effective_default_effort(None), None);
}

#[test]
fn overrides_work_before_the_agent_reports_its_models() {
    let mut a: Account = serde_json::from_value(serde_json::json!({
        "id": 4, "name":"work", "engine":"test", "home":"/work", "present":true,
        "models":[], "model":"a", "defaults":{"model":"b","efforts":{"a":"low","b":"high"}}
    }))
    .unwrap();
    assert_eq!(a.default_model_name(), Some("b"));
    assert_eq!(a.default_model_override(), Some("b"));
    assert_eq!(a.effective_model(None), None);
    assert_eq!(a.effective_default_effort(None), Some("high"));
    assert_eq!(a.effective_default_effort(Some("a")), Some("low"));
    assert_eq!(a.default_effort_override(None), Some("high"));
    assert_eq!(a.default_effort_override(Some("a")), Some("low"));
    a.defaults.model = None;
    assert_eq!(a.default_effort_override(None), Some("low"));
    assert_eq!(a.effective_default_effort(None), Some("low"));
}

#[test]
fn composer_suggestions_on_the_wire() {
    for call in [
        Call::QuickReplies { project: None },
        Call::QuickReplies {
            project: Some(ProjectId(3)),
        },
    ]
    .into_iter()
    .chain(
        [
            QuickReplyAction::Pin,
            QuickReplyAction::Unpin,
            QuickReplyAction::Hide,
        ]
        .map(|action| Call::QuickReply {
            norm: "go".into(),
            action,
        }),
    ) {
        assert_eq!(
            serde_json::from_slice::<Call>(&encode(&call)).unwrap(),
            call
        );
    }
    for msg in [
        ServerMsg::QuickRepliesChanged,
        ServerMsg::Reply {
            id: 2,
            result: Ok(Reply::QuickReplies(vec![QuickReply {
                norm: "go".into(),
                text: "Go!".into(),
                pinned: true,
            }])),
        },
    ] {
        assert_eq!(
            serde_json::from_slice::<ServerMsg>(&encode(&msg)).unwrap(),
            msg
        );
    }
    let suggestion = Suggestion {
        turn: TurnId(8),
        text: "Run the tests".into(),
    };
    assert_eq!(
        serde_json::from_slice::<Suggestion>(&encode(&suggestion)).unwrap(),
        suggestion
    );
}

#[test]
fn every_feature_is_in_settings() {
    let error = serde_json::from_str::<Feature>(r#""unknown""#)
        .unwrap_err()
        .to_string();
    let mut names: BTreeSet<_> = error.split('`').skip(3).step_by(2).collect();
    assert_eq!(names.len(), Feature::ALL.len());
    for &feature in Feature::ALL {
        assert!(names.remove(serde_json::to_value(feature).unwrap().as_str().unwrap()));
    }
}

#[test]
fn switches_on_the_wire() {
    for &feature in Feature::ALL {
        for stop in [false, true] {
            let call = Call::Switch {
                feature,
                on: false,
                stop,
            };
            assert_eq!(
                serde_json::from_slice::<Call>(&encode(&call)).unwrap(),
                call
            );
        }
    }
    let off = BTreeSet::from_iter(Feature::ALL.iter().copied());
    for msg in [
        ServerMsg::Off(off.clone()),
        ServerMsg::Reply {
            id: 1,
            result: Ok(Reply::Shell(Shell {
                off,
                ..Shell::default()
            })),
        },
    ] {
        assert_eq!(
            serde_json::from_slice::<ServerMsg>(&encode(&msg)).unwrap(),
            msg
        );
    }
}

#[test]
fn a_tag_follows_its_picture() {
    let text = "a [Image #1] b [Image #3], [Image #2]\n[Image #9]";
    let found: Vec<_> = tags(text).map(|(range, n)| (&text[range], n)).collect();
    let all = [
        ("[Image #1]", 0),
        ("[Image #3]", 2),
        ("[Image #2]", 1),
        ("[Image #9]", 8),
    ];
    assert_eq!(found, all);
    assert!(all.iter().all(|(text, n)| tag(*n) == *text));
    for (places, then) in [
        ([Some(0), Some(1), Some(2)], text),
        (
            [Some(2), Some(0), Some(1)],
            "a [Image #3] b [Image #2], [Image #1]\n[Image #9]",
        ),
        (
            [None, Some(0), Some(0)],
            "a b [Image #1], [Image #1]\n[Image #9]",
        ),
        ([Some(0), None, None], "a [Image #1] b , \n[Image #9]"),
    ] {
        assert_eq!(retag(text, &places), then);
    }
    assert_eq!(retag("[Image #1] a", &[None]), "a");
    assert_eq!(retag("a[Image #1] b", &[None]), "a b");
}

#[test]
fn what_only_looks_like_a_tag_is_text() {
    for text in [
        "[Image #0]",
        "[Image #]",
        "[Image #+1]",
        "[Image #1",
        "[Image 1]",
        "[Image #1a]",
    ] {
        assert_eq!(tags(text).count(), 0, "{text}");
        assert_eq!(retag(text, &[None, None]), text);
    }
    assert_eq!(tags(&format!("[Image #{}]", "9".repeat(40))).count(), 0);
    let start = std::time::Instant::now();
    assert_eq!(tags(&"[Image #".repeat(60_000)).count(), 0);
    assert!(start.elapsed().as_secs() < 1);
}

#[test]
fn tabs_on_the_wire() {
    for call in [Call::Tabs, Call::KeepTab { id: "a".into() }] {
        assert_eq!(
            serde_json::from_slice::<Call>(&encode(&call)).unwrap(),
            call
        );
    }
    for reply in [
        Reply::Tabs {
            list: vec![BrowserTab {
                id: "a".into(),
                title: "Olá".into(),
                address: "https://a".into(),
            }],
            unsure: 1,
        },
        Reply::Tab("[Tab #12 Olá]".into()),
    ] {
        assert_eq!(
            serde_json::from_slice::<Reply>(&encode(&reply)).unwrap(),
            reply
        );
    }
}

#[test]
fn a_tab_mark_fits_on_one_line() {
    assert_eq!(
        tab_mark(12, " \t [Olá]\0\u{7}\n  ok ", "", true),
        "[Tab #12 (Olá) ok (selection)]"
    );
    let title = "🦀".repeat(40);
    assert_eq!(tab_mark(1, &title, "", false), format!("[Tab #1 {title}]"));
    assert_eq!(
        tab_mark(2, &format!("{title}é"), "", false),
        format!("[Tab #2 {title}…]")
    );
    assert_eq!(tab_mark(3, "", "https://a:8080/b", false), "[Tab #3 a]");
    assert_eq!(
        tab_mark(4, "\n ", "about:blank", false),
        "[Tab #4 about:blank]"
    );
}

#[test]
fn only_complete_marks_count() {
    let text = "ú [Tab #12 Olá][Tab #2 b (selection)]!";
    let found: Vec<_> = tab_marks(text)
        .map(|(range, n, t)| (&text[range], n, t))
        .collect();
    assert_eq!(
        found,
        [
            ("[Tab #12 Olá]", 12, "Olá"),
            ("[Tab #2 b (selection)]", 2, "b (selection)")
        ]
    );
    for s in [
        "[Tab #1]",
        "[Tab #1 ]",
        "[Tab # a]",
        "[Tab #+1 b]",
        "[Tab #1a b]",
        "[Tab #1 a[b]",
        "[Tab #1 a\nb]",
        "[Tab #1 a\rb]",
        "[Tab #1 a",
        "[Tab #18446744073709551616 a]",
    ] {
        assert_eq!(tab_marks(s).count(), 0, "{s}");
    }
}

#[test]
fn words_keep_tab_titles_and_drop_picture_tags() {
    let mut prompt = Prompt::from("[Tab #12 Weekly report] what changed?");
    assert_eq!(prompt.words(), "Weekly report what changed?");
    prompt.pictures.push(Picture {
        id: PictureId([0; 32]),
        width: 1,
        height: 1,
        bytes: 1,
    });
    prompt.text = "[Image #1] question".into();
    assert_eq!(prompt.words(), "question");
    prompt.text = "[Tab #3 a] [Image #1] [Tab #1 b]".into();
    assert_eq!(prompt.words(), "a b");
}

#[test]
fn translation_debug_hides_command() {
    let t = Translation {
        translator: Some(Translator::Command),
        ollama_url: String::new(),
        model: "gemma4:e4b".into(),
        command: "my-translator --flag hidden-value".into(),
        target: String::new(),
        on_dictation: true,
        on_send: false,
        keep_alive: true,
    };
    let shown = format!("{t:?}");
    assert!(!shown.contains("hidden-value"));
    assert_eq!(t.effective_url(), DEFAULT_OLLAMA_URL);
    assert_eq!(t.effective_target(), DEFAULT_TARGET);
}

#[test]
fn prompts_on_the_wire() {
    let thread = ThreadId(2);
    let id = ItemId(7);
    let prompt = Prompt::from("draft");
    for (call, shape) in [
        (
            Call::KeepUnsent {
                place: Place::Thread(thread),
                prompt: prompt.clone(),
            },
            r#"{"keep_unsent":{"place":{"thread":2},"prompt":{"text":"draft","pictures":[]}}}"#,
        ),
        (
            Call::Prompts {
                thread,
                before: Some(id),
            },
            r#"{"prompts":{"thread":2,"before":7}}"#,
        ),
        (
            Call::DeleteUnsent { thread, id },
            r#"{"delete_unsent":{"thread":2,"id":7}}"#,
        ),
    ] {
        assert_eq!(serde_json::to_string(&call).unwrap(), shape);
        assert_eq!(serde_json::from_str::<Call>(shape).unwrap(), call);
    }
    let entry = PromptEntry {
        id,
        at: 13,
        unsent: true,
        prompt,
    };
    let page = Reply::Prompts(Prompts {
        pending: vec![],
        entries: vec![entry.clone()],
        more: Some(id),
    });
    let shape = r#"{"prompts":{"entries":[{"id":7,"at":13,"unsent":true,"prompt":{"text":"draft","pictures":[]}}],"more":7}}"#;
    assert_eq!(serde_json::to_string(&page).unwrap(), shape);
    assert_eq!(serde_json::from_str::<Reply>(shape).unwrap(), page);
    let push = ServerMsg::Unsent(Unsent {
        thread,
        added: Some(entry),
        removed: vec![ItemId(4)],
    });
    let shape = r#"{"unsent":{"thread":2,"added":{"id":7,"at":13,"unsent":true,"prompt":{"text":"draft","pictures":[]}},"removed":[4]}}"#;
    assert_eq!(serde_json::to_string(&push).unwrap(), shape);
    assert_eq!(serde_json::from_str::<ServerMsg>(shape).unwrap(), push);
}

#[test]
fn links_on_the_wire_and_marks() {
    assert_eq!(
        link_mark(12, " \t [Olá]\0\u{7}\n  ok ", ""),
        "[Link #12 (Olá) ok]"
    );
    let title = "🦀".repeat(40);
    assert_eq!(link_mark(1, &title, ""), format!("[Link #1 {title}]"));
    assert_eq!(
        link_mark(2, &format!("{title}é"), ""),
        format!("[Link #2 {title}…]")
    );
    let text = "check [Link #12 @user: cool][Tab #2 tab]!";
    let found: Vec<_> = link_marks(text)
        .map(|(range, n, t)| (&text[range], n, t))
        .collect();
    assert_eq!(found, [("[Link #12 @user: cool]", 12, "@user: cool")]);
    let prompt = Prompt::from("see [Link #12 @user: cool] and [Tab #2 b]");
    assert_eq!(prompt.words(), "see @user: cool and b");

    let cfg = LinkSyncConfig {
        source: LinkSyncSource::Command,
        command: "x-bookmarks --token secret-abc".into(),
        interval_minutes: 15,
        max_items: 100,
        save_content: true,
        mirror_to_project: true,
        triage_account: Some(AccountId(2)),
        triage_model: "claude-haiku".into(),
        triage_auto: true,
    };
    let shown = format!("{cfg:?}");
    assert!(!shown.contains("secret-abc"));
    assert_eq!(
        serde_json::from_slice::<LinkSyncConfig>(&encode(&cfg)).unwrap(),
        cfg
    );
    let old_cfg: LinkSyncConfig = serde_json::from_str(r#"{"source":"browser"}"#).unwrap();
    assert!(!old_cfg.save_content);
    assert!(!old_cfg.mirror_to_project);
    assert_eq!(old_cfg.triage_account, None);
    assert!(old_cfg.triage_auto);
    let triage = Call::TriageLink {
        id: Some(LinkId(3)),
    };
    assert_eq!(
        serde_json::from_slice::<Call>(&encode(&triage)).unwrap(),
        triage
    );
}

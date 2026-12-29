use super::*;
use bc_proto::{Subagent, Subagents};

fn entry(line: &str) -> Subagent {
    Subagent {
        id: ITEM,
        work: None,
        parent: None,
        account: None,
        engine: None,
        opened: None,
        title: "Fill the forms".into(),
        sort: "skill".into(),
        status: Status::Running,
        at: 0,
        ended: None,
        calls: 1,
        line: line.into(),
    }
}

fn news(changed: Vec<Subagent>, removed: Vec<ItemId>) -> ServerMsg {
    ServerMsg::Subagents(Subagents {
        thread: THREAD,
        changed,
        removed,
    })
}

impl Fixture {
    fn kinds(&self, cx: &VisualTestContext) -> Vec<Key> {
        self.view
            .read_with(cx, |v, _| v.rows.iter().map(|r| r.key).collect())
    }

    /// What the row of the subagent says it does.
    fn does(&self, cx: &VisualTestContext) -> Option<String> {
        let find = |row: &Row| match &row.kind {
            Kind::Call { inside, .. } => Some(inside.as_ref()?.line.clone()),
            _ => None,
        };
        self.view.read_with(cx, |v, _| v.rows.iter().find_map(find))
    }
}

#[gpui::test]
fn a_call_with_something_in_it_opens_elsewhere(cx: &mut TestAppContext) {
    let mut t = data("");
    t.page.items[0] = call();
    let (f, cx) = setup(cx, t.clone());
    let height = |cx: &VisualTestContext| {
        let list = f.view.read_with(cx, |v, _| v.list.clone());
        list.bounds_for_item(0).unwrap().size.height
    };
    let low = height(cx);
    cx.simulate_keystrokes("home enter");
    f.body(0, "ls", cx);
    assert!(f.kinds(cx).len() > 1);
    // It has begun to do things, so what it holds closes.
    f.push(news(vec![entry("Read a form")], vec![]), cx);
    assert_eq!(f.kinds(cx), [Key::Call(ITEM)]);
    assert!(height(cx) > low);
    assert_eq!(f.does(cx).as_deref(), Some("Read a form"));
    cx.simulate_keystrokes("enter");
    assert_eq!(f.events.try_recv().unwrap(), "subagent 11");
    assert_eq!(f.kinds(cx), [Key::Call(ITEM)]);
    f.push(news(vec![entry("Write a form")], vec![]), cx);
    assert_eq!(f.does(cx).as_deref(), Some("Write a form"));
    // The daemon was away. The list comes with the conversation again.
    t.subagents = vec![entry("Read it again")];
    f.reset(t, cx);
    assert_eq!(f.does(cx).as_deref(), Some("Read it again"));
    assert!(f.sent.is_empty());
}

#[gpui::test]
fn a_call_that_was_open_can_be_one_when_the_daemon_is_back(cx: &mut TestAppContext) {
    let mut t = data("");
    t.page.items[0] = call();
    let (f, cx) = setup(cx, t.clone());
    cx.simulate_keystrokes("home enter");
    f.body(0, "ls", cx);
    assert!(f.kinds(cx).len() > 1);
    t.subagents = vec![entry("Read a form")];
    f.reset(t, cx);
    assert_eq!(f.kinds(cx), [Key::Call(ITEM)]);
}

#[gpui::test]
fn those_that_run_stay_in_sight_while_the_agent_goes_on(cx: &mut TestAppContext) {
    let mut t = data("");
    let one = |id: i64, status| {
        let mut item = Item {
            id: ItemId(id),
            status,
            ..call()
        };
        if let Content::Tool(tool) = &mut item.content {
            tool.kind = ToolKind::Agent;
        }
        item
    };
    t.page.items = vec![
        one(11, Status::Running),
        one(12, Status::Done),
        one(13, Status::Done),
        Item {
            id: ItemId(14),
            ..item(Content::Text("Meanwhile.".into()))
        },
    ];
    t.subagents = vec![entry("Read a form")];
    let (f, cx) = setup(cx, t);
    let rows = [
        Key::Group(ITEM),
        Key::Call(ITEM),
        Key::Answer(ItemId(14), 0),
    ];
    assert_eq!(f.kinds(cx), rows);
}

#[gpui::test]
fn older_pages_of_a_subagent_belong_to_its_one_turn(cx: &mut TestAppContext) {
    let done = |id: i64, content| Item {
        id: ItemId(id),
        status: Status::Done,
        ended: Some(2),
        ..item(content)
    };
    let step = |id| done(id, call().content);
    for (mut t, keys) in [
        (data(""), "home"),
        (ended(""), "home"),
        (ended(""), "home enter"),
    ] {
        t.page.items = (300..500).map(step).collect();
        t.page
            .items
            .push(done(500, Content::Text("All is well.".into())));
        t.page.more = Some(300);
        let mut items = vec![done(11, Content::User("Look at this.".into()))];
        items.extend((12..300).map(step));
        let when = format!("{:?}, {keys}", t.page.turns[0].end);
        let mut app = cx.clone();
        let (f, cx) = setup(&mut app, t);
        cx.simulate_keystrokes(keys);
        let (id, _) = next_call(&f.sent);
        let page = Page {
            items,
            ..Page::default()
        };
        f.store
            .update(cx, |s, cx| s.reply(id, Ok(Reply::Older(page)), cx));
        cx.run_until_parked();
        f.view
            .update_in(cx, |v, window, cx| v.assert_like_new(&when, window, cx));
    }
}

#[gpui::test]
fn older_calls_do_not_hide_the_one_that_somebody_reads(cx: &mut TestAppContext) {
    let step = |id| Item {
        id: ItemId(id),
        status: Status::Done,
        ended: Some(2),
        ..item(call().content)
    };
    let mut t = data("");
    let text = Item {
        id: ItemId(302),
        ..item(Content::Text("All is well.".into()))
    };
    t.page.items = vec![step(300), step(301), text];
    t.page.more = Some(300);
    let (f, cx) = setup(cx, t);
    cx.simulate_keystrokes("home enter");
    let read = [300, 301].map(|id| Key::Call(ItemId(id)));
    let (id, _) = next_call(&f.sent);
    let page = Page {
        items: vec![step(298), step(299)],
        ..Page::default()
    };
    f.store
        .update(cx, |s, cx| s.reply(id, Ok(Reply::Older(page)), cx));
    cx.run_until_parked();
    // Four in a row make one line, which stays unfolded.
    let kinds = f.kinds(cx);
    assert_eq!(kinds[0], Key::Group(ItemId(298)));
    assert!(read.iter().all(|key| kinds.contains(key)), "{kinds:?}");
}

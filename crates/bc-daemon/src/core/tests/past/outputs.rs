use super::*;
use crate::output::Tail;

fn large(key: u64) -> Event {
    Event::Item {
        key: Key(key),
        parent: None,
        status: Status::Done,
        content: call(ToolKind::Command),
        parts: Some(vec![NewPart {
            format: Format::Output,
            text: "start".into(),
            total: Some(40_000),
            file: Some("/home/me/tool-results/x.txt".into()),
            picture: None,
        }]),
    }
}

fn heard(out: &[Out]) -> Vec<String> {
    let sent = out.iter().filter_map(|o| match o {
        Out::Send(to, m) => Some(format!("{to:?} {m:?}")),
        _ => None,
    });
    sent.collect()
}

fn reads(out: &[Out]) -> Vec<ItemId> {
    let all = out.iter().filter_map(|o| match o {
        Out::Read(item, _) => Some(*item),
        _ => None,
    });
    all.collect()
}

#[test]
fn nobody_hears_of_half_a_thread_and_its_outputs_are_read_when_it_is_there() {
    let mut c = started();
    c.ok(Call::Watch);
    let session = "old".to_owned();
    c.call_as(
        1,
        Call::Continue {
            engine: "test".into(),
            session,
            folder: None,
            title: None,
        },
    );
    c.hear("old", found(&["/one"]));
    let out = c.hear("old", told(vec![(10, begin()), (11, large(1))]));
    assert!(reads(&out).is_empty() && heard(&out).is_empty());
    let out = c.hear("old", News::Over(Ok(())));
    let read = reads(&out);
    assert_eq!(read.len(), 1);
    let tail = Tail {
        text: "x".repeat(40_000),
        ..Tail::default()
    };
    let out = c.apply(Input::Read(read[0], Some(tail)));
    assert!(heard(&out).is_empty(), "{:#?}", heard(&out));
}

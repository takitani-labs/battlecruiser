use super::*;
use bc_proto::ItemId;

fn one(id: i64, parent: i64, status: Status) -> Subagent {
    Subagent {
        id: ItemId(id),
        work: None,
        parent: (parent > 0).then_some(ItemId(parent)),
        account: None,
        engine: None,
        opened: None,
        title: format!("Number {id}"),
        sort: "Explore".into(),
        status,
        at: id,
        ended: None,
        calls: 0,
        line: String::new(),
    }
}

/// The ids, each after as many dots as it is deep.
fn drawn(all: &[Subagent], shown: impl Fn(&Subagent) -> bool) -> Vec<String> {
    let lines = lines(all, |s| s.work.is_none(), shown);
    let line = |l: &Line| format!("{}{}", ".".repeat(l.depth), all[l.at].id.0);
    lines.iter().map(line).collect()
}

const DONE: Status = Status::Done;
const RUNS: Status = Status::Running;

#[test]
fn those_that_run_come_first_in_the_order_they_began() {
    let all = [
        one(1, 0, DONE),
        one(2, 0, RUNS),
        one(3, 0, Status::Failed),
        one(4, 0, RUNS),
        one(5, 0, Status::Stopped),
    ];
    assert_eq!(drawn(&all, |_| true), ["2", "4", "5", "3", "1"]);
}

#[test]
fn nested_ones_stay_with_the_one_that_started_them() {
    let all = [
        one(1, 0, DONE),
        one(2, 1, DONE),
        one(3, 0, DONE),
        one(4, 2, RUNS),
        one(5, 1, RUNS),
        one(6, 0, RUNS),
        one(7, 2, DONE),
        one(8, 3, DONE),
    ];
    // The first one ended, and what it started still runs.
    let whole = ["1", ".2", "..4", "..7", ".5", "6", "3", ".8"];
    assert_eq!(drawn(&all, |_| true), whole);
}

#[test]
fn hidden_ones_leave_no_gap() {
    let all = [
        one(1, 0, DONE),
        one(2, 1, DONE),
        one(3, 2, DONE),
        one(4, 3, DONE),
    ];
    assert_eq!(drawn(&all, |s| s.id.0 % 2 == 0), ["2", ".4"]);
    assert!(drawn(&all, |_| false).is_empty());
}

#[test]
fn every_one_has_a_line_whatever_its_parent_is() {
    // One that is not there, itself, and two that name each other.
    let all = [
        one(1, 9, DONE),
        one(2, 2, DONE),
        one(3, 4, DONE),
        one(4, 3, DONE),
    ];
    assert_eq!(drawn(&all, |_| true), ["3", ".4", "2", "1"]);
    let deep: Vec<_> = (1..=100_000).map(|id| one(id, id - 1, DONE)).collect();
    assert_eq!(lines(&deep, |_| true, |_| true).len(), deep.len());
}

#[test]
fn what_is_in_another_list_counts_for_nothing() {
    let all = [
        one(1, 0, DONE),
        one(2, 1, RUNS),
        one(3, 1, DONE),
        one(4, 0, RUNS),
        one(5, 2, DONE),
        one(6, 0, RUNS),
    ];
    let drawn = |odd: bool| {
        let lines = lines(&all, |s| (s.id.0 % 2 == 1) == odd, |_| true);
        let line = |l: &Line| (all[l.at].id.0, l.depth);
        lines.iter().map(line).collect::<Vec<_>>()
    };
    // The first one is over, though what it left behind runs.
    assert_eq!(drawn(true), [(5, 0), (1, 0), (3, 1)]);
    assert_eq!(drawn(false), [(2, 0), (4, 0), (6, 0)]);
}

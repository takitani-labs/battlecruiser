use super::*;

fn seen(t: &Transcript) -> Vec<(&str, Vec<(u32, u32)>)> {
    let size = |look: &Look| look.kept.as_ref().map(|p| (p.width, p.height)).unwrap();
    let albums = t.albums.iter();
    let seen = albums.map(|a| {
        let sizes = a.looks.iter().map(size).collect();
        (a.call.as_deref().unwrap(), sizes)
    });
    seen.collect()
}

#[test]
fn the_pictures_of_a_recorded_session_are_kept_whichever_call_they_came_from() {
    let (mut home, mut w) = start("pictures");
    w.listed(4);
    w.call(send(2, 1));
    let t = w.listed(7);
    let (m1, m2, m3) = ((40, 30), (32, 24), (24, 24));
    assert_eq!(
        seen(&t),
        [
            ("Read m1.png", vec![m1]),
            ("Read m2.jpg", vec![m2]),
            ("Read large.png", vec![(2576, 1387)]),
            ("Print contents of shot.txt", vec![m1]),
            ("camera: photograph", vec![m1]),
            ("camera: photograph_all", vec![m1, m2, m3]),
            ("camera: photograph_only", vec![m3]),
        ]
    );
    let original = t.albums[2].looks[0].original.unwrap();
    assert_eq!((original.width, original.height), (2600, 1400));
    let turns: Vec<_> = t
        .albums
        .iter()
        .map(|a| a.turn.as_ref().unwrap().id)
        .collect();
    assert_eq!(turns[..4], [t.page.turns[0].id; 4]);
    assert_eq!(turns[4..], [t.page.turns[1].id; 3]);
    home.stop(true);
}

#[test]
fn the_pictures_of_a_recorded_subagent_are_in_its_transcript_and_in_the_list_of_the_thread() {
    let (mut home, mut w) = start("pictures_subagent");
    let t = w.listed(2);
    let size = vec![(40, 30)];
    assert_eq!(
        seen(&t),
        [("Read m1.png", size.clone()), ("camera: photograph", size)]
    );
    let [subagent] = &t.subagents[..] else {
        panic!("{:?}", t.subagents)
    };
    assert!(t.albums.iter().all(|a| a.subagent == Some(subagent.id)));
    let own = w.open(subagent.thread());
    let looks = |item: &Item| item.parts.iter().find_map(|part| part.picture.clone());
    let own: Vec<_> = own.page.items.iter().filter_map(looks).collect();
    let all: Vec<_> = t.albums.iter().map(|a| a.looks[0].clone()).collect();
    assert_eq!(own, all);
    home.stop(true);
}

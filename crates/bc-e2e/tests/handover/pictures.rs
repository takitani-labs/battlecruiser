//! What agents looked at, when a daemon makes way for the next one.

use super::*;
use crate::pictures::PNG;
use crate::pictures::looked::{SMALL, ids, jpeg, looks, read};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use std::collections::BTreeSet;

fn files(home: &Home) -> BTreeSet<String> {
    let all = fs::read_dir(home.path("state/pictures"))
        .into_iter()
        .flatten();
    all.map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect()
}

#[test]
fn a_picture_of_which_half_is_here_is_whole_in_the_next_daemon() {
    let file = BASE64_STANDARD.encode(jpeg(1, 1_000_000));
    let (half, rest) = file.split_at(700_000);
    let mut home = Home::new("");
    let shot = home.path("shot.jpg");
    fs::write(&shot, jpeg(2, 5000)).unwrap();
    home.write(
        "a/script",
        &format!(
            "in m1\nout begin\nout read\nout look image/png:{PNG} named:{}\n\
             half look text:before image/jpeg:{half}\ntouch half\ngate next\nraw {rest} image/png:{PNG}\n\
             out look image/png:{PNG}\nout done\neof",
            shot.display()
        ),
    );
    let mut w = home.start();
    w.start(&home);
    let mut before = w.open(T);
    w.fold(&mut before, |t| t.albums.len() == 1);
    let [png, named] = ids(&before)[..] else {
        panic!("{:?}", before.albums)
    };
    let small = SMALL.to_owned();
    assert_eq!(w.call(Call::KeepSmall { id: png, small }), Reply::Done);
    until(WAIT, || home.path("project/half").exists().then_some(()));
    // It was read when the agent named it, and is not looked for again.
    fs::remove_file(shot).unwrap();
    for _ in 0..2 {
        // What a daemon was writing when it ended.
        home.write("state/pictures/part", "half");
        let mut w = home.hand_over(daemon(), daemon());
        assert_eq!(w.open(T), before);
        assert_eq!(read(&mut w, png, true), Ok(Reply::Data(SMALL.into())));
        let kept = [
            format!("{png}.seen"),
            format!("{png}.small"),
            format!("{named}.seen"),
        ];
        assert_eq!(files(&home), kept.into());
    }
    home.gate("next");
    let mut w = home.window();
    let t = w.listed(3);
    assert_eq!(t.albums[0], before.albums[0]);
    let [.., large, again, last] = ids(&t)[..] else {
        panic!("{:?}", t.albums)
    };
    assert_eq!((again, last), (png, png));
    assert_eq!(read(&mut w, large, false), Ok(Reply::Data(file)));
    assert_eq!(files(&home).len(), 4);
    home.stop(true);
}

#[test]
fn a_reload_while_pictures_are_written_loses_none_and_has_none_twice() {
    let all: Vec<_> = (0..20)
        .map(|n| BASE64_STANDARD.encode(jpeg(n, 400_000)))
        .collect();
    let look = |files: &[String]| {
        let files = files.iter().map(|file| format!(" image/jpeg:{file}"));
        format!("out look{}\n", files.collect::<String>())
    };
    let script = [
        "in m1\nout begin\nout read\ngate go\n",
        &look(&all),
        &look(&all[18..]),
        "gate end\nout done\neof",
    ];
    for after in [0, 1, 9, 19] {
        let mut home = Home::new(&script.concat());
        let mut w = home.start();
        w.start(&home);
        w.open(T);
        home.gate("go");
        until(WAIT, || (files(&home).len() >= after).then_some(()));
        home.hand_over(daemon(), daemon());
        let mut w = home.hand_over(daemon(), daemon());
        home.gate("end");
        let t = w.listed(2);
        // The numbers of the rows go on too: the second call did not write over the first.
        let expected = all.iter().chain(&all[18..]);
        let kept = ids(&t);
        assert_eq!((looks(&t).len(), kept.len()), (22, 22));
        for (id, file) in kept.iter().zip(expected) {
            assert_eq!(read(&mut w, *id, false), Ok(Reply::Data(file.clone())));
        }
        let names = kept.iter().map(|id| format!("{id}.seen"));
        assert_eq!(files(&home), names.collect());
        assert_eq!(home.read("log").matches("Starting agent").count(), 1);
        home.stop(true);
    }
}

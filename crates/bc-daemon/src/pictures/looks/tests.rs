use super::*;
use bc_engine::Key;
use bc_proto::{Content, ErrorCode, Status};
use std::fs::File;
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;

/// The start of a file of this kind that says it is so large. Nothing more of it is needed here.
fn png(width: u32, height: u32) -> Vec<u8> {
    let start = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
    [&start[..], &width.to_be_bytes(), &height.to_be_bytes()].concat()
}

fn sent(file: &[u8], media_type: &str) -> NewPicture {
    NewPicture::Sent {
        base64: BASE64_STANDARD.encode(file),
        media_type: media_type.into(),
        file: None,
        original: None,
    }
}

struct Store {
    home: tempfile::TempDir,
    pictures: Pictures,
}

impl Store {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let pictures = Pictures::new(home.path().join("pictures"));
        Self { home, pictures }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.home.path().join(name)
    }

    fn why(&self, new: NewPicture) -> String {
        self.pictures.look(new).kept.unwrap_err()
    }

    fn files(&self) -> Vec<String> {
        let all = fs::read_dir(self.path("pictures")).into_iter().flatten();
        let mut all: Vec<_> = all
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .collect();
        all.sort();
        all
    }

    /// What became of the parts of one item.
    fn taken(&self, add: impl FnOnce(&mut Vec<NewPart>)) -> Vec<NewPart> {
        let mut parts = vec![];
        add(&mut parts);
        let mut events = [Event::Item {
            key: Key(1),
            parent: None,
            status: Status::Done,
            content: Content::Text(String::new()),
            parts: Some(parts),
        }];
        assert_eq!(
            any(&events),
            self::parts(&events[0])
                .unwrap()
                .iter()
                .any(|p| p.picture.is_some())
        );
        self.pictures.take_in(&mut events);
        let [
            Event::Item {
                parts: Some(parts), ..
            },
        ] = events
        else {
            panic!()
        };
        parts
    }
}

#[test]
fn pictures_stay_in_their_order_among_the_texts() {
    let store = Store::new();
    let parts = store.taken(|parts| {
        rows::add(parts, Format::Plain, "before".into());
        rows::add_picture(parts, sent(&png(1280, 800), "image/png"));
        rows::add(parts, Format::Plain, "between".into());
        // Neither what it is said to be nor its name counts.
        rows::add_picture(parts, sent(b"GIF89a\x10\0\x20\0", "text/plain"));
    });
    let sizes: Vec<_> = parts
        .iter()
        .map(|part| match &part.picture {
            None => (part.text.as_str(), 0, 0, 0),
            Some(NewPicture::Kept(look)) => {
                let picture = look.kept.as_ref().unwrap();
                (
                    part.text.as_str(),
                    picture.width,
                    picture.height,
                    picture.bytes,
                )
            }
            Some(_) => panic!(),
        })
        .collect();
    assert_eq!(
        sizes,
        [
            ("before", 0, 0, 0),
            ("", 1280, 800, 24),
            ("between", 0, 0, 0),
            ("", 16, 32, 10)
        ]
    );
}

#[test]
fn one_picture_that_was_looked_at_fifty_times_is_one_file() {
    let store = Store::new();
    let look = || store.pictures.look(sent(&png(9, 9), "image/png"));
    let first = look();
    assert!((1..50).all(|_| look() == first));
    let id = first.kept.unwrap().id;
    assert_eq!(store.files(), [format!("{id}.seen")]);
}

#[test]
fn a_result_keeps_so_many_pictures_and_says_how_many_it_left_out() {
    let store = Store::new();
    for (more, words) in [
        (0, None),
        (
            1,
            Some("1 more picture was left out: 20 of one result are kept."),
        ),
        (
            1300,
            Some("1300 more pictures were left out: 20 of one result are kept."),
        ),
    ] {
        let parts = store.taken(|parts| {
            for n in 0..MAX_PICTURES + more {
                rows::add_picture(parts, sent(&png(n as u32 + 1, 1), "image/png"));
            }
            rows::add(parts, Format::Plain, "the end".into());
        });
        let pictures = parts.iter().take_while(|part| part.picture.is_some());
        assert_eq!(pictures.count(), MAX_PICTURES);
        let texts: Vec<_> = parts[MAX_PICTURES..].iter().map(|p| &*p.text).collect();
        assert_eq!(
            texts,
            ["the end"].into_iter().chain(words).collect::<Vec<_>>()
        );
    }
    assert_eq!(store.files().len(), MAX_PICTURES);
}

#[test]
fn what_cannot_be_shown_is_not_kept_and_says_what_came() {
    let store = Store::new();
    let svg = [b"<svg>".as_slice(), &[b' '; 12 * 1024]].concat();
    let mut large = png(1, 1);
    large.resize(MAX_PICTURE_BYTES + 1, 0);
    let raw = |base64: &str| NewPicture::Sent {
        base64: base64.into(),
        media_type: "image/png".into(),
        file: None,
        original: None,
    };
    let kind = "A picture of a kind that cannot be shown";
    let larger = "The picture has more than 20 MB, which is the most that is kept.";
    for (new, words) in [
        (
            sent(&svg, "image/svg+xml"),
            format!("{kind} (image/svg+xml, 12 KB)."),
        ),
        (sent(b"x", ""), format!("{kind} (1 byte).")),
        (
            sent(b"PNG", "image/png\nand more"),
            format!("{kind} (image/png, 3 bytes)."),
        ),
        (
            sent(&[7; 1_500_000], "a/b"),
            format!("{kind} (a/b, 1.4 MB)."),
        ),
        (raw(""), "The picture is empty.".into()),
        (raw("iVBORw0KGg"), "The picture arrived damaged.".into()),
        (raw("not base64"), "The picture arrived damaged.".into()),
        (
            raw("iVBOR\u{1f34a}w0KGgo="),
            "The picture arrived damaged.".into(),
        ),
        (sent(&large, "image/png"), larger.into()),
        // Not even decoded.
        (raw(&"!".repeat(30_000_000)), larger.into()),
    ] {
        assert_eq!(store.why(new), words);
    }
    let long = store.why(sent(b"x", &"é".repeat(5000)));
    assert!(long.chars().count() < 300, "{long}");
    assert_eq!(store.files(), [""; 0]);
}

#[test]
fn a_picture_is_kept_as_it_came_whatever_is_wrong_in_it() {
    let store = Store::new();
    // Cut off, 30,000 pixels long, and one that would have 16 exabytes. Only a window finds out, and says so.
    for (file, size) in [
        (png(1, 1)[..8].to_vec(), (0, 0)),
        (png(30_000, 12), (30_000, 12)),
        (png(u32::MAX, u32::MAX), (u32::MAX, u32::MAX)),
    ] {
        let kept = store.pictures.look(sent(&file, "image/png")).kept.unwrap();
        assert_eq!((kept.width, kept.height), size);
        let data = store.pictures.data(kept.id, false, false).unwrap();
        assert_eq!(BASE64_STANDARD.decode(data).unwrap(), file);
    }
}

#[test]
fn a_file_that_is_only_named_is_read_once() {
    let store = Store::new();
    let path = store.path("shot.png");
    let link = store.path("latest");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    for file in [&path, &link] {
        fs::write(&path, png(40, 30)).unwrap();
        let look = store.pictures.look(NewPicture::Named(file.clone()));
        assert_eq!(look.file.as_deref(), file.to_str());
        let kept = look.kept.clone().unwrap();
        assert_eq!((kept.width, kept.height), (40, 30));
        fs::remove_file(&path).unwrap();
        // It has what it needs, and does not look again.
        assert_eq!(store.pictures.look(NewPicture::Kept(look.clone())), look);
        assert!(store.pictures.data(kept.id, false, false).is_ok());
    }
}

#[test]
fn a_name_is_no_longer_than_a_path_and_holds_no_file() {
    let store = Store::new();
    let name = |file: &str| {
        let mut new = sent(&png(3, 4), "");
        if let NewPicture::Sent { file: name, .. } = &mut new {
            *name = Some(file.into());
        }
        let look = store.pictures.look(new);
        assert!(look.kept.is_ok());
        look.file
    };
    let longest = format!("/{}", "x".repeat(4095));
    for file in ["/tmp/a.png", "https://example.com/a.png", &longest] {
        assert_eq!(name(file).as_deref(), Some(file));
    }
    let whole = format!("data:image/png;base64,{}", "A".repeat(1_000_000));
    for file in ["data:image/png;base64,AAAA", &whole, &format!("{longest}x")] {
        assert_eq!(name(file), None);
    }
    let look = store.pictures.look(NewPicture::Named(whole.into()));
    assert!(look.kept.is_err() && look.file.is_none());
}

#[test]
fn only_a_file_is_opened_whatever_an_agent_names() {
    let store = Store::new();
    let _socket = UnixListener::bind(store.path("socket")).unwrap();
    let pipe = std::ffi::CString::new(store.path("pipe").to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
    fs::write(store.path("notes.png"), "my notes").unwrap();
    fs::write(store.path("empty.png"), "").unwrap();
    // It says that it has a terabyte, and has nothing.
    let sparse = File::create(store.path("sparse.png")).unwrap();
    sparse.set_len(1 << 40).unwrap();
    let (gone, no_file) = ("The file is no longer there.", "This is not a file.");
    for (path, words) in [
        (store.path("missing.png"), gone),
        (store.path("notes.png/x.png"), gone),
        (store.home.path().into(), no_file),
        (store.path("socket"), no_file),
        (store.path("pipe"), no_file),
        ("/dev/zero".into(), no_file),
        (
            store.path("notes.png"),
            "A picture of a kind that cannot be shown (8 bytes).",
        ),
        (store.path("empty.png"), "The picture is empty."),
        (
            store.path("sparse.png"),
            "The picture has more than 20 MB, which is the most that is kept.",
        ),
    ] {
        assert_eq!(
            store.why(NewPicture::Named(path.clone())),
            words,
            "{path:?}"
        );
    }
    // This one says that it has nothing, and has something.
    if cfg!(target_os = "linux") {
        let words = store.why(NewPicture::Named("/proc/self/status".into()));
        assert!(words.starts_with("A picture of a kind"), "{words}");
    }
    let secret = store.path("secret.png");
    fs::write(&secret, png(1, 1)).unwrap();
    fs::set_permissions(&secret, fs::Permissions::from_mode(0o0)).unwrap();
    if unsafe { libc::geteuid() } != 0 {
        let words = store.why(NewPicture::Named(secret));
        assert!(words.starts_with("The file can't be read: Permission denied"));
    }
    assert_eq!(store.files(), [""; 0]);
}

#[test]
fn a_phone_reads_what_a_person_sent_and_not_what_an_agent_looked_at() {
    let store = Store::new();
    let file = png(3, 4);
    let base64 = BASE64_STANDARD.encode(&file);
    let id = store.pictures.look(sent(&file, "")).kept.unwrap().id;
    store.pictures.keep_small(id, &base64).unwrap();
    for small in [false, true] {
        assert_eq!(store.pictures.data(id, small, false).unwrap(), base64);
        let refused = store.pictures.data(id, small, true).unwrap_err();
        assert_eq!(refused.code, ErrorCode::NotFound);
    }
    store.pictures.keep(&base64, None, 3, 4).unwrap();
    for small in [false, true] {
        assert_eq!(store.pictures.data(id, small, true).unwrap(), base64);
    }
}

#[test]
fn a_picture_that_a_person_sends_and_an_agent_looks_at_is_one_file() {
    let store = Store::new();
    let file = png(3, 4);
    let base64 = BASE64_STANDARD.encode(&file);
    let id = digest(&file);
    let look = || store.pictures.look(sent(&file, "")).kept.unwrap().id;
    assert_eq!((look(), store.files()), (id, vec![format!("{id}.seen")]));
    store.pictures.keep(&base64, None, 3, 4).unwrap();
    assert_eq!(store.files(), [id.to_string()]);
    assert_eq!((look(), store.files()), (id, vec![id.to_string()]));
    assert_eq!(store.pictures.data(id, false, false).unwrap(), base64);
}

#[test]
fn a_small_version_comes_later_and_once() {
    let store = Store::new();
    let id = store
        .pictures
        .look(sent(&png(900, 900), ""))
        .kept
        .unwrap()
        .id;
    let [first, second] = [7, 8].map(|side| BASE64_STANDARD.encode(png(side, side)));
    let error = store.pictures.keep_small(id, "AAAA").unwrap_err();
    assert_eq!(error.code, ErrorCode::NotAPicture);
    for small in [&first, &second] {
        store.pictures.keep_small(id, small).unwrap();
        assert_eq!(store.pictures.data(id, true, false).unwrap(), first);
    }
    let other = digest(b"nobody has it");
    let error = store.pictures.keep_small(other, &first).unwrap_err();
    assert_eq!(error.code, ErrorCode::NotFound);
    assert_eq!(store.files().len(), 2);
}

#[test]
fn a_file_that_is_gone_or_was_changed_is_no_longer_there() {
    let store = Store::new();
    let file = png(900, 900);
    let id = store.pictures.look(sent(&file, "")).kept.unwrap().id;
    let path = store.pictures.seen(id);
    let small = BASE64_STANDARD.encode(png(9, 9));
    store.pictures.keep_small(id, &small).unwrap();
    fs::write(&path, png(1, 1)).unwrap();
    let gone = |small| {
        let error = store.pictures.data(id, small, false).unwrap_err();
        assert_eq!(error.message, "This picture is no longer there.");
    };
    gone(false);
    fs::remove_file(&path).unwrap();
    gone(false);
    gone(true);
    // An agent looks at it again.
    store.pictures.look(sent(&file, "")).kept.unwrap();
    assert!(store.pictures.data(id, false, false).is_ok());
    assert_eq!(store.pictures.data(id, true, false).unwrap(), small);
}

#[test]
fn a_changed_file_is_not_given_out_as_the_version_for_lists() {
    let store = Store::new();
    let (seen, sent_by) = (png(3, 4), png(5, 6));
    let seen = store.pictures.look(sent(&seen, "")).kept.unwrap().id;
    let person = BASE64_STANDARD.encode(sent_by);
    let person = store.pictures.keep(&person, None, 5, 6).unwrap().id;
    for (id, path) in [
        (seen, store.pictures.seen(seen)),
        (person, store.pictures.path(person, false)),
    ] {
        assert!(store.pictures.data(id, true, false).is_ok());
        fs::write(path, png(7, 8)).unwrap();
        let error = store.pictures.data(id, true, false).unwrap_err();
        assert_eq!(error.message, "This picture is no longer there.");
    }
}

#[test]
fn one_that_cannot_be_written_says_so_and_leaves_nothing() {
    let store = Store::new();
    let file = png(5, 5);
    let path = store.pictures.seen(digest(&file));
    fs::create_dir_all(&path).unwrap();
    let words = store.why(sent(&file, "image/png"));
    assert!(
        words.starts_with("The picture could not be stored: "),
        "{words}"
    );
    assert_eq!(store.files().len(), 1, "only what was in the way");
}

#[test]
fn who_brings_many_waits_at_the_end_and_only_for_its_own_files() {
    let store = Store::new();
    let (many, other) = (store.pictures.for_many(), store.pictures.for_many());
    // Whoever writes a picture is alone with all the others.
    assert!(std::sync::Arc::ptr_eq(
        &store.pictures.writing,
        &many.writing
    ));
    let (one, two) = (png(1, 1), png(2, 2));
    let look = |pictures: &Pictures, file: &[u8]| pictures.look(sent(file, "image/png")).kept;
    let there = look(&other, &one).unwrap();
    // Also for one that somebody else wrote and may not have waited for yet.
    let kept = [&one, &two, &one].map(|file| look(&many, file).unwrap());
    assert_eq!(kept[0], there);
    let waits = |pictures: &Pictures| {
        let later = pictures.later.as_ref().unwrap().lock().unwrap();
        let mut later = later.clone();
        later.sort();
        later.dedup();
        later
    };
    let mut files = vec![many.seen(kept[0].id), many.seen(kept[1].id)];
    files.sort();
    assert_eq!(waits(&many), files);
    many.settle().unwrap();
    assert_eq!(waits(&many), Vec::<PathBuf>::new());
    assert_eq!(store.files().len(), 2);
    // A person sent one meanwhile, so it has the other name now.
    look(&many, &two).unwrap();
    let sent = BASE64_STANDARD.encode(&two);
    store.pictures.keep(&sent, None, 2, 2).unwrap();
    many.settle().unwrap();
    // Whoever waits for each picture has nothing left to wait for.
    assert!(store.pictures.later.is_none());
    store.pictures.settle().unwrap();
    // The version for lists is waited for like the picture.
    many.keep_small(kept[0].id, &BASE64_STANDARD.encode(png(1, 1)))
        .unwrap();
    assert_eq!(waits(&many), [many.path(kept[0].id, true)]);
    many.settle().unwrap();
}

#[test]
fn where_nothing_could_be_written_there_is_nothing_to_wait_for() {
    let home = tempfile::tempdir().unwrap();
    // A file is where the folder would be.
    fs::write(home.path().join("in the way"), "").unwrap();
    let many = Pictures::new(home.path().join("in the way/pictures")).for_many();
    let why = many.look(sent(&png(3, 3), "image/png")).kept.unwrap_err();
    assert!(
        why.starts_with("The picture could not be stored: "),
        "{why}"
    );
    many.settle().unwrap();
}

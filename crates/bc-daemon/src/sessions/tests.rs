use super::*;
use bc_engine::{Engine, Key, Past, Session as Agent, Spec};
use bc_proto::{Defaults, Failure};
use std::cell::RefCell;
use std::io;
use std::sync::Arc;

const LONG: usize = 700 * 1024;

/// Two long sessions, of which the second breaks off. The third breaks off after one event.
/// The fourth is larger than any disk. In the fifth nobody said anything.
struct Old(PathBuf);

fn account(name: &str, present: bool) -> Account {
    Account {
        modes: vec![],
        id: bc_proto::AccountId(1),
        engine: "old".into(),
        agent: "Old".into(),
        shares: false,
        signs_in: true,
        name: name.into(),
        home: format!("/{name}"),
        present,
        used: Some(true),
        models: vec![],
        model: None,
        effort: None,
        defaults: Defaults::default(),
        limited_until: None,
        mode: None,
        quota: None,
    }
}

impl Engine for Old {
    fn name(&self) -> &'static str {
        "old"
    }

    fn title(&self) -> &'static str {
        "Old"
    }

    fn shares(&self) -> bool {
        false
    }

    fn mode(&self) -> bc_proto::Mode {
        bc_engine::mode_in_words("all", "all")
    }

    fn accounts(&self, _: &Path) -> Vec<bc_engine::Found> {
        vec![]
    }

    fn past(&self, homes: &[PathBuf]) -> Option<bc_engine::Listing> {
        let past = ["1", "2", "3", "4", "5"].map(|id| Past {
            id: id.into(),
            title: String::new(),
            folder: Some(self.0.clone()),
            last: 0,
            bytes: if id == "4" { u64::MAX } else { 5 << 20 },
            person: true,
            running: false,
            homes: vec![
                match id {
                    "1" | "2" => "/one",
                    "3" => "/two",
                    _ => "/three",
                }
                .into(),
            ],
            git_commit: None,
            git_origin: None,
            file: None,
        });
        let there = |past: &Past| homes.contains(&past.homes[0]);
        Some(bc_engine::Listing {
            sessions: past.into_iter().filter(there).collect(),
            errors: vec![],
        })
    }

    fn tell(
        &self,
        homes: &[PathBuf],
        _: &[(std::ffi::OsString, std::ffi::OsString)],
        id: &str,
        _: Option<&Path>,
    ) -> io::Result<Option<(Past, Telling)>> {
        let Some(past) = self
            .past(homes)
            .unwrap()
            .sessions
            .into_iter()
            .find(|past| past.id == id)
        else {
            return Ok(None);
        };
        let sizes = match id {
            "3" => vec![1],
            "5" => vec![],
            _ => std::iter::repeat_n(1, 5000).chain([LONG; 10]).collect(),
        };
        let text = |(at, size)| {
            let text = "x".repeat(size);
            (at, Event::Append { key: Key(1), text })
        };
        let broken = matches!(id, "2" | "3").then(|| Err(io::ErrorKind::UnexpectedEof.into()));
        let told = (0..).zip(sizes).map(text).map(Ok).chain(broken);
        Ok(Some((past, Telling::File(Box::new(told)))))
    }

    fn session(&self, _: Spec) -> Result<Agent, Failure> {
        Err(Failure::NoSession)
    }

    fn restore(&self, _: serde_json::Value) -> serde_json::Result<Box<dyn bc_engine::Protocol>> {
        Err(serde::de::Error::custom("nothing runs"))
    }
}

fn engines(folder: &Path) -> Engines {
    Arc::new(vec![Box::new(Old(folder.into()))])
}

/// What it says in the end, if it says that.
fn read(
    engines: &Engines,
    pictures: &Pictures,
    accounts: &[Account],
    stop: watch::Receiver<bool>,
    id: &Which,
    database: &Path,
    tell: impl Fn(News),
) -> Option<Result<(), CallError>> {
    let over = RefCell::new(None);
    let tell = |news| match news {
        News::Over(result) => *over.borrow_mut() = Some(result),
        news => tell(news),
    };
    super::read(
        engines,
        pictures,
        accounts,
        stop,
        id,
        None,
        &[],
        database,
        tell,
    );
    over.into_inner()
}

/// How many events and bytes came at once, while somebody had room for `room` more, and whether that was all.
fn parts(id: &str, room: usize) -> (Vec<(usize, usize)>, Option<bool>) {
    let folder = tempfile::tempdir().unwrap();
    let engines = engines(folder.path());
    let pictures = Pictures::new(folder.path().join("pictures"));
    let accounts = [account("one", true)];
    let parts = RefCell::new(vec![]);
    let over = read(
        &engines,
        &pictures,
        &accounts,
        watch::channel(false).1,
        &("old".into(), id.into()),
        folder.path(),
        |news| {
            if let News::Found(_, more) = news {
                more.send(()).unwrap();
            } else if let News::Told(part, more) = news {
                let bytes = part.iter().map(|(_, event)| size(event)).sum();
                parts.borrow_mut().push((part.len(), bytes));
                if parts.borrow().len() <= room {
                    more.send(()).unwrap();
                }
            }
        },
    );
    (parts.into_inner(), over.map(|over| over.is_ok()))
}

#[test]
fn a_long_conversation_comes_in_small_parts() {
    let (parts, over) = parts("1", usize::MAX);
    assert_eq!(over, Some(true));
    let events: usize = parts.iter().map(|part| part.0).sum();
    let bytes: usize = parts.iter().map(|part| part.1).sum();
    assert_eq!((events, bytes), (5010, 5000 + 10 * LONG));
    for (events, bytes) in parts {
        assert!(events <= EVENTS && bytes < BYTES + LONG);
    }
}

#[test]
fn no_part_comes_before_there_is_room_and_none_when_nobody_wants_more() {
    let (parts, over) = parts("1", 3);
    assert_eq!((parts.len(), over), (4, None));
}

#[test]
fn a_refused_session_sends_neither_a_part_nor_an_error() {
    let folder = tempfile::tempdir().unwrap();
    let engines = engines(folder.path());
    let pictures = Pictures::new(folder.path().join("pictures"));
    let accounts = [account("one", true), account("two", true)];
    for id in ["1", "3"] {
        let over = read(
            &engines,
            &pictures,
            &accounts,
            watch::channel(false).1,
            &("old".into(), id.into()),
            folder.path(),
            |news| assert!(matches!(news, News::Found(..))),
        );
        assert_eq!(over, None);
    }
}

#[test]
fn what_was_stored_is_in_the_database_and_not_only_in_its_log() {
    let folder = tempfile::tempdir().unwrap();
    let database = folder.path().join("state.db");
    let db = db::open(&database).unwrap();
    db.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
    db.execute_batch("CREATE TABLE parts(bytes BLOB)").unwrap();
    let engines = engines(folder.path());
    let pictures = Pictures::new(folder.path().join("pictures"));
    let accounts = [account("one", true)];
    let sizes = RefCell::new(vec![]);
    let over = read(
        &engines,
        &pictures,
        &accounts,
        watch::channel(false).1,
        &("old".into(), "1".into()),
        &database,
        |news| {
            if let News::Found(_, more) = news {
                more.send(()).unwrap();
            } else if let News::Told(part, more) = news {
                sizes.borrow_mut().push(database.metadata().unwrap().len());
                let bytes: usize = part.iter().map(|(_, event)| size(event)).sum();
                db.execute("INSERT INTO parts VALUES(zeroblob(?))", [bytes as i64])
                    .unwrap();
                more.send(()).unwrap();
            }
        },
    );
    assert_eq!(over, Some(Ok(())));
    let sizes = sizes.into_inner();
    assert!(
        sizes.first() < sizes.last(),
        "it does not all wait for the end"
    );
    // Without the log.
    let copy = folder.path().join("copy.db");
    std::fs::copy(&database, &copy).unwrap();
    let copy = rusqlite::Connection::open(copy).unwrap();
    let parts: u32 = copy
        .query_row("SELECT count(*) FROM parts", [], |r| r.get(0))
        .unwrap();
    assert_eq!(parts as usize, sizes.len());
}

#[test]
fn a_conversation_that_breaks_off_is_an_error() {
    assert_eq!(parts("2", usize::MAX).1, Some(false));
}

#[test]
fn what_does_not_fit_on_the_disk_or_says_nothing_is_refused_before_anything_is_written() {
    let folder = tempfile::tempdir().unwrap();
    let engines = engines(folder.path());
    let pictures = Pictures::new(folder.path().join("pictures"));
    let accounts = [account("three", true)];
    for (id, why) in [
        ("4", "The disk is almost full."),
        ("5", "Nobody said anything in this session."),
    ] {
        let over = read(
            &engines,
            &pictures,
            &accounts,
            watch::channel(false).1,
            &("old".into(), id.into()),
            folder.path(),
            |_| panic!(),
        );
        let error = over.unwrap().unwrap_err();
        assert!(error.message.starts_with(why), "{}", error.message);
    }
}

#[test]
fn only_these_accounts_are_asked_and_one_of_them_has_to_be_there() {
    let folder = tempfile::tempdir().unwrap();
    let scratch = folder.path().join("scratch");
    let engines = engines(folder.path());
    let listed = |accounts: &[Account], taken: &[&str]| -> Vec<_> {
        let taken = taken
            .iter()
            .map(|id| ("old".into(), id.to_string()))
            .collect();
        let list = list(&engines, accounts, &taken, &[], &[], &scratch)
            .sessions
            .into_iter();
        list.map(|session| (session.id, session.blocked)).collect()
    };
    let found = |id: &str, blocked| (id.to_owned(), blocked);
    let gone = Some(Blocked::NoAccount);
    let [one, two] = [account("one", true), account("two", false)];
    assert_eq!(listed(&[], &[]), []);
    assert_eq!(
        listed(std::slice::from_ref(&one), &["1"]),
        [found("2", None)]
    );
    let other = Account {
        engine: "new".into(),
        ..account("two", true)
    };
    assert_eq!(listed(&[one.clone(), other], &["1", "2"]), []);
    assert_eq!(
        listed(&[one, two], &["1"]),
        [found("2", None), found("3", gone)]
    );
    // Who picks it all the same hears the same as for one that nobody has.
    let pictures = Pictures::new(folder.path().join("pictures"));
    let accounts = [account("one", true)];
    let error = read(
        &engines,
        &pictures,
        &accounts,
        watch::channel(false).1,
        &("old".into(), "3".into()),
        folder.path(),
        |_| panic!(),
    );
    let error = error.unwrap().unwrap_err();
    assert_eq!(error.code, ErrorCode::NotFound);
    folder.close().unwrap();
    assert_eq!(
        listed(&[account("two", false)], &[]),
        [found("3", Some(Blocked::NoFolder))]
    );
}

#[test]
fn a_relocating_engine_recovers_a_renamed_folder_automatically() {
    struct Reloc {
        gone: PathBuf,
        sha: String,
        relocates: bool,
    }
    impl Engine for Reloc {
        fn name(&self) -> &'static str {
            if self.relocates { "reloc" } else { "fixed" }
        }
        fn title(&self) -> &'static str {
            "Reloc"
        }
        fn shares(&self) -> bool {
            false
        }
        fn mode(&self) -> bc_proto::Mode {
            bc_engine::mode_in_words("all", "all")
        }
        fn accounts(&self, _: &Path) -> Vec<bc_engine::Found> {
            vec![]
        }
        fn relocates(&self) -> bool {
            self.relocates
        }
        fn past(&self, _: &[PathBuf]) -> Option<bc_engine::Listing> {
            Some(bc_engine::Listing {
                sessions: vec![Past {
                    id: "s1".into(),
                    title: "Renamed".into(),
                    folder: Some(self.gone.clone()),
                    last: 100,
                    bytes: 10,
                    person: true,
                    running: false,
                    homes: vec!["/one".into()],
                    git_commit: Some(self.sha.clone()),
                    git_origin: None,
                    file: None,
                }],
                errors: vec![],
            })
        }
        fn tell(
            &self,
            homes: &[PathBuf],
            _: &[(std::ffi::OsString, std::ffi::OsString)],
            id: &str,
            _: Option<&Path>,
        ) -> io::Result<Option<(Past, Telling)>> {
            let past = self
                .past(homes)
                .unwrap()
                .sessions
                .into_iter()
                .find(|p| p.id == id);
            let Some(past) = past else { return Ok(None) };
            let told = std::iter::once(Ok((
                1,
                Event::Append {
                    key: Key(1),
                    text: "hi".into(),
                },
            )));
            Ok(Some((past, Telling::File(Box::new(told)))))
        }
        fn session(&self, _: Spec) -> Result<Agent, Failure> {
            Err(Failure::NoSession)
        }
        fn restore(
            &self,
            _: serde_json::Value,
        ) -> serde_json::Result<Box<dyn bc_engine::Protocol>> {
            Err(serde::de::Error::custom("none"))
        }
    }

    let root = tempfile::tempdir().unwrap();
    let repos = root.path().join("repos");
    let old = repos.join("harbor");
    std::fs::create_dir_all(&old).unwrap();
    let run = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(&old)
            .args(args)
            .env("GIT_AUTHOR_NAME", "T")
            .env("GIT_AUTHOR_EMAIL", "t@e")
            .env("GIT_COMMITTER_NAME", "T")
            .env("GIT_COMMITTER_EMAIL", "t@e")
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    run(&["init", "-b", "master"]);
    std::fs::write(old.join("a.txt"), "1\n").unwrap();
    run(&["add", "."]);
    run(&["commit", "-m", "init"]);
    let sha = run(&["rev-parse", "HEAD"]);
    let new = repos.join("lighthouse");
    std::fs::rename(&old, &new).unwrap();
    let real_new = bc_engine::system::real(&new).unwrap();

    let engines: Engines = Arc::new(vec![
        Box::new(Reloc {
            gone: old.clone(),
            sha: sha.clone(),
            relocates: true,
        }),
        Box::new(Reloc {
            gone: old.clone(),
            sha,
            relocates: false,
        }),
    ]);
    let mut a_reloc = account("one", true);
    a_reloc.engine = "reloc".into();
    let mut a_fixed = account("one", true);
    a_fixed.engine = "fixed".into();
    let accounts = [a_reloc, a_fixed];
    let listed = list(
        &engines,
        &accounts,
        &HashSet::new(),
        &[],
        &[],
        &root.path().join("scratch"),
    );
    let reloc = listed
        .sessions
        .iter()
        .find(|s| s.engine == "reloc")
        .unwrap();
    assert_eq!(reloc.blocked, None);
    assert_eq!(reloc.folder, bc_engine::system::text(&real_new));
    assert_eq!(
        reloc.moved_from.as_deref(),
        Some(bc_engine::system::text(&old).as_str())
    );
    let fixed = listed
        .sessions
        .iter()
        .find(|s| s.engine == "fixed")
        .unwrap();
    assert_eq!(fixed.blocked, Some(Blocked::NoFolder));
    assert_eq!(fixed.moved_from, None);

    // Continuing even without passing `folder` still resolves automatically via `resolve_one`.
    let pictures = Pictures::new(root.path().join("pictures"));
    let found_folder = RefCell::new(None);
    let over = read(
        &engines,
        &pictures,
        &accounts,
        watch::channel(false).1,
        &("reloc".into(), "s1".into()),
        root.path(),
        |news| match news {
            News::Found(found, more) => {
                *found_folder.borrow_mut() = Some(found.folder.0);
                more.send(()).unwrap();
            }
            News::Told(_, more) => more.send(()).unwrap(),
            News::Over(_) => {}
        },
    );
    assert_eq!(over, Some(Ok(())));
    assert_eq!(
        found_folder.into_inner().as_deref(),
        Some(bc_engine::system::text(&real_new).as_str())
    );
}

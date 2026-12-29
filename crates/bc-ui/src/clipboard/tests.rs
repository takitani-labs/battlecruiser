use super::*;
use gpui::{ClipboardItem, Image, ImageFormat, TestAppContext};
use std::fs;
use std::fs::File;
use std::io::Write as _;

/// What a paste takes when a program holds these. Each is read only when it is asked for.
fn picked(held: &[(&str, &str)]) -> (Pasted, Vec<String>) {
    let types: Vec<_> = held.iter().map(|(kind, _)| kind.to_string()).collect();
    let asked = std::cell::RefCell::new(vec![]);
    let pasted = pick(&types, |kind| {
        asked.borrow_mut().push(kind.to_string());
        let (pipe, mut writer) = io::pipe()?;
        let held = held.iter().find(|(name, _)| *name == kind);
        let bytes = held.ok_or(io::ErrorKind::NotFound)?.1.to_string();
        std::thread::spawn(move || writer.write_all(bytes.as_bytes()));
        Ok(pipe)
    });
    (pasted, asked.into_inner())
}

#[test]
fn what_the_types_say() {
    // The kind that is sent, or none for the text.
    for (held, picture) in [
        (&[("image/png", "p")][..], Some("image/png")),
        // Chrome's "Copy image"
        (
            &[
                ("text/x-moz-url", "https://example.com"),
                ("text/html", "<img>"),
                ("image/png", "p"),
                ("chromium/x-internal-source-rfh-token", "x"),
            ],
            Some("image/png"),
        ),
        (
            &[("image/tiff", "p"), ("image/jpeg", "p"), ("image/png", "p")],
            Some("image/png"),
        ),
        (
            &[("image/tiff", "p"), ("image/bmp", "p"), ("image/jpeg", "p")],
            Some("image/jpeg"),
        ),
        (&[("image/x-MS-bmp", "p")], Some("image/x-MS-bmp")),
        // Cells of a sheet
        (
            &[
                ("text/html", "<td>"),
                ("image/png", "p"),
                ("text/plain;charset=utf-8", "a\tb"),
            ],
            None,
        ),
        (
            &[("text/plain;charset=UTF-8", "a b"), ("image/webp", "p")],
            None,
        ),
        // An empty cell
        (
            &[("image/png", "p"), ("text/rtf", "{}"), ("text/plain", "\n")],
            Some("image/png"),
        ),
        // A name that GPUI does not know
        (&[("image/png", "p"), ("text/plain", "a b")], None),
        // A picture from a page, with its address in every form
        (
            &[
                ("text/uri-list", "https://example.com/a.png"),
                ("text/plain", "https://example.com/a.png"),
                ("image/png", "p"),
            ],
            Some("image/png"),
        ),
        (&[("text/plain", ""), ("image/png", "p")], Some("image/png")),
        (&[("image/avif", "p"), ("text/plain", "a b")], None),
        (&[("TEXT", "a b"), ("UTF8_STRING", "a b")], None),
        // A folder and a text file
        (
            &[
                ("text/uri-list", "file:///a\r\nfile:///b.txt"),
                ("text/plain;charset=utf-8", "a b"),
            ],
            None,
        ),
    ] {
        match (picked(held), picture) {
            ((Pasted::Pictures(mut sources), asked), Some(kind)) => {
                assert_eq!(asked.last().map(String::as_str), Some(kind));
                assert_eq!(sources.len(), 1);
                assert_eq!(sources.remove(0).read().unwrap(), b"p");
            }
            ((Pasted::Text(text), asked), None) => {
                assert_eq!(text.replace('\t', " "), "a b");
                assert!(!asked.iter().any(|kind| kind.starts_with("image/")));
            }
            _ => panic!("{held:?}"),
        }
    }
}

#[test]
fn nothing_to_paste_has_a_reason() {
    for (held, reason) in [
        (&[][..], NOTHING),
        (&[("text/html", "<b>")], NOTHING),
        (&[("text/plain", "")], NOTHING),
        (&[("image/svg+xml", "<svg/>")], "image/svg+xml"),
        (&[("image/avif", "p"), ("text/plain", "")], "image/avif"),
    ] {
        let (Pasted::Nothing(why), _) = picked(held) else {
            panic!("{held:?}");
        };
        assert!(why.contains(reason), "{why}");
    }
    let types = ["text/plain".to_string()];
    for (error, reason) in [
        (io::ErrorKind::TimedOut, "The program that holds the text"),
        (io::ErrorKind::BrokenPipe, "The text could not be read"),
    ] {
        let Pasted::Nothing(why) = pick(&types, |_| Err(error.into())) else {
            panic!("{error:?}");
        };
        assert!(why.starts_with(reason), "{why}");
    }
}

#[test]
fn files_of_a_file_manager() {
    let list = |count: usize| "file:///a/one.png\r\n".repeat(count);
    let held = |list: String| {
        let types = [
            "text/uri-list",
            "x-special/gnome-copied-files",
            "text/plain;charset=utf-8",
        ];
        picked(&types.map(|kind| (kind, list.as_str())))
    };
    let (Pasted::Pictures(files), asked) = held(list(MAX_PICTURES)) else {
        panic!("no files");
    };
    assert_eq!(files.len(), MAX_PICTURES);
    assert_eq!(asked, ["text/uri-list"]);
    let (Pasted::Nothing(why), _) = held(list(40_000)) else {
        panic!("too many files");
    };
    assert_eq!(why, "A message can hold 20 pictures. These are 40000.");
}

#[test]
fn a_silent_program_holds_the_window_up_for_a_moment_only() {
    let start = Instant::now();
    let (pipe, _writer) = io::pipe().unwrap();
    let mut types = vec!["text/uri-list".to_string(), "text/plain".into()];
    let Pasted::Nothing(why) = pick(&types, |_| pipe.try_clone()) else {
        panic!("there is no text");
    };
    assert!(why.contains("does not answer"));
    assert!(start.elapsed() < SOON * 3 / 2);
    // Its picture is waited for in the background.
    types.push("image/png".into());
    let start = Instant::now();
    let pasted = pick(&types, |_| pipe.try_clone());
    assert!(matches!(pasted, Pasted::Pictures(sources) if sources.len() == 1));
    assert!(start.elapsed() < SOON * 3 / 2);
}

#[test]
fn a_program_may_work_before_it_writes() {
    let (pipe, mut writer) = io::pipe().unwrap();
    let late = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        writer.write_all(b"late")
    });
    assert_eq!(drain(pipe, 4, Instant::now() + SOON * 10).unwrap(), b"late");
    late.join().unwrap().unwrap();
    let (pipe, mut writer) = io::pipe().unwrap();
    writer.write_all(b"halt").unwrap();
    let error = drain(pipe, 4, Instant::now() + SOON / 10).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
}

#[test]
fn an_address_only_names_the_picture() {
    for (text, names) in [
        ("", true),
        (" \n", true),
        ("https://example.com/a.png", true),
        (" file:///tmp/a.png\n", true),
        ("https://example.com/a.png and more", false),
        ("a\tb\n1\t2", false),
        ("httpsomething", false),
    ] {
        assert_eq!(names_picture(text, &[]), names, "{text:?}");
    }
    let sheet = ["text/html".to_string(), "text/rtf".into()];
    assert!(!names_picture("https://example.com/issue/42", &sheet));
    assert!(names_picture("https://example.com/a.png", &sheet[..1]));
}

#[test]
fn files_only_when_all_are_pictures() {
    let paths = |list: &str| pictures(list.as_bytes());
    let some = |paths: &[&str]| Some(paths.iter().map(PathBuf::from).collect::<Vec<_>>());
    assert_eq!(
        paths(
            "# from a file manager\r\nfile:///a/one.png\r\nfile://localhost/a/Two%20%C3%A9.JPG\r\n"
        ),
        some(&["/a/one.png", "/a/Two é.JPG"])
    );
    assert_eq!(
        paths("file:///a/50%.png\nfile:///a/100%25.gif"),
        some(&["/a/50%.png", "/a/100%.gif"])
    );
    // Unsupported pictures also need an error with their file name.
    assert_eq!(paths("file:///a/drawing.svg"), some(&["/a/drawing.svg"]));
    for other in [
        "",
        "# nothing\n",
        "file:///a/folder",
        "file:///a/one.png\nfile:///a/notes.txt",
        "https://example.com/one.png",
        "file://server/share/one.png",
        "one.png",
    ] {
        assert_eq!(paths(other), None, "{other:?}");
    }
}

#[test]
fn a_file_is_read_whole_or_not_at_all() {
    let folder = tempfile::tempdir().unwrap();
    let path = |name: &str| folder.path().join(name);
    let read = |name: &str| Source::File(path(name)).read();
    fs::write(path("a.png"), "bytes").unwrap();
    assert_eq!(read("a.png").unwrap(), b"bytes");
    fs::write(path("empty.png"), "").unwrap();
    assert!(read("empty.png").unwrap_err().contains("empty"));
    File::create(path("large.png"))
        .unwrap()
        .set_len(MAX_FILE as u64 + 1)
        .unwrap();
    assert!(read("large.png").unwrap_err().contains("too large"));
    fs::create_dir(path("folder.png")).unwrap();
    std::process::Command::new("mkfifo")
        .arg(path("pipe.png"))
        .status()
        .unwrap();
    for name in ["folder.png", "pipe.png", "gone.png"] {
        assert!(read(name).unwrap_err().contains("could not be read"));
    }
}

#[gpui::test]
fn without_the_desktop_it_asks_gpui(cx: &mut TestAppContext) {
    cx.update(|cx| {
        assert!(matches!(paste(cx), Pasted::Nothing(_)));
        cx.write_to_clipboard(ClipboardItem::new_string("word".into()));
        assert!(matches!(paste(cx), Pasted::Text(text) if text == "word"));
        cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
        assert!(matches!(paste(cx), Pasted::Nothing(_)));
        let image = Image::from_bytes(ImageFormat::Png, vec![1, 2, 3]);
        let entry = |text: &str| {
            let mut item = ClipboardItem::new_image(&image);
            let text = ClipboardItem::new_string(text.into());
            item.entries.extend(text.entries);
            item
        };
        for (item, picture) in [
            (ClipboardItem::new_image(&image), true),
            (entry("https://example.com/a.png"), true),
            (entry("a real sentence"), false),
        ] {
            cx.write_to_clipboard(item);
            match paste(cx) {
                Pasted::Pictures(mut sources) => {
                    assert!(picture);
                    assert_eq!(sources.len(), 1);
                    assert_eq!(sources.remove(0).read().unwrap(), [1, 2, 3]);
                }
                Pasted::Text(text) => assert!(!picture && text == "a real sentence"),
                Pasted::Nothing(why) => panic!("{why}"),
            }
        }
    });
}

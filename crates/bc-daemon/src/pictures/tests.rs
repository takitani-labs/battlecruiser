use super::*;
use std::os::unix::fs::MetadataExt as _;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
const JPEG: &[u8] = b"\xff\xd8\xff";
const GIF: &[u8] = b"GIF89a";
const WEBP: &[u8] = b"RIFF1234WEBP";

fn store() -> (tempfile::TempDir, Pictures) {
    let home = tempfile::tempdir().unwrap();
    let pictures = Pictures::new(home.path().join("pictures"));
    (home, pictures)
}

#[test]
fn headers_determine_the_type_and_the_original_bytes_go_to_the_agent() {
    let (_home, store) = store();
    let mut kept = vec![];
    let mut expected = vec![];
    for (bytes, media_type) in [
        (WEBP, "image/webp"),
        (PNG, "image/png"),
        (GIF, "image/gif"),
        (b"GIF87a", "image/gif"),
        (JPEG, "image/jpeg"),
    ] {
        let base64 = BASE64_STANDARD.encode(bytes);
        let picture = store.keep(&base64, None, 17, 42).unwrap();
        assert_eq!(
            picture,
            Picture {
                id: PictureId(Sha256::digest(bytes).into()),
                width: 17,
                height: 42,
                bytes: bytes.len() as u64,
            }
        );
        assert_eq!(store.data(picture.id, false, false).unwrap(), base64);
        assert_eq!(store.data(picture.id, true, false).unwrap(), base64);
        kept.push(picture);
        expected.push(Image { media_type, base64 });
    }
    assert_eq!(store.images(&kept).unwrap(), expected);
}

#[test]
fn both_versions_must_be_pictures_before_anything_is_written() {
    let (home, store) = store();
    let good = BASE64_STANDARD.encode(PNG);
    let mut large = PNG.to_vec();
    large.resize(MAX_PICTURE_BYTES + 1, 0);
    for bad in [
        String::new(),
        "!!".into(),
        BASE64_STANDARD.encode(b"not a picture"),
        BASE64_STANDARD.encode(b"RIFF1234WAVE"),
        BASE64_STANDARD.encode(b"GIF8xx"),
        BASE64_STANDARD.encode(&PNG[..7]),
        BASE64_STANDARD.encode(large),
    ] {
        for result in [
            store.keep(&bad, None, 1, 2),
            store.keep(&good, Some(&bad), 1, 2),
        ] {
            let error = result.unwrap_err();
            assert_eq!(error.code, ErrorCode::NotAPicture);
            assert!(
                error.message.ends_with('.') && error.message.contains(' '),
                "{error:?}"
            );
        }
        assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
    }
}

#[test]
fn a_crash_left_a_partial_file() {
    let (_home, store) = store();
    let data = BASE64_STANDARD.encode(PNG);
    let small = BASE64_STANDARD.encode(JPEG);
    let id = PictureId(Sha256::digest(PNG).into());
    let original = store.path(id, false);
    let preview = store.path(id, true);
    let part = store.dir.join("part");
    fs::create_dir(&store.dir).unwrap();
    fs::write(&part, b"incomplete").unwrap();
    fs::set_permissions(&part, fs::Permissions::from_mode(0o666)).unwrap();
    assert_eq!(store.keep(&data, Some(&small), 2, 3).unwrap().id, id);
    assert_eq!(store.data(id, false, false).unwrap(), data);
    assert_eq!(store.data(id, true, false).unwrap(), small);
    assert_eq!(fs::read_dir(&store.dir).unwrap().count(), 2);
    for path in [original, preview] {
        assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o600);
    }
    assert_eq!(store.dir.metadata().unwrap().mode() & 0o777, 0o700);
    fs::write(&part, b"incomplete").unwrap();
    let store = Pictures::new(store.dir);
    assert!(!part.exists());
    assert_eq!(store.data(id, false, false).unwrap(), data);
}

#[test]
fn concurrent_writers_share_one_immutable_file() {
    let (_home, store) = store();
    let data = BASE64_STANDARD.encode(PNG);
    let small = BASE64_STANDARD.encode(GIF);
    let keep = || store.keep(&data, Some(&small), 17, 42).unwrap();
    let start = std::sync::Barrier::new(12);
    let picture = std::thread::scope(|scope| {
        let writers: Vec<_> = (0..12)
            .map(|_| {
                scope.spawn(|| {
                    start.wait();
                    keep()
                })
            })
            .collect();
        let mut results = writers.into_iter().map(|w| w.join().unwrap());
        let first = results.next().unwrap();
        assert!(results.all(|p| p == first));
        first
    });
    assert_eq!(store.dir.metadata().unwrap().mode() & 0o777, 0o700);
    for small in [false, true] {
        let path = store.path(picture.id, small);
        let file = File::open(&path).unwrap();
        file.set_modified(std::time::UNIX_EPOCH).unwrap();
        assert_eq!(keep(), picture);
        let saved = path.metadata().unwrap();
        assert_eq!(saved.ino(), file.metadata().unwrap().ino());
        assert_eq!(saved.modified().unwrap(), std::time::UNIX_EPOCH);
        assert_eq!(saved.mode() & 0o777, 0o600);
    }
    assert_eq!(fs::read_dir(&store.dir).unwrap().count(), 2);
}

#[test]
fn only_a_missing_preview_falls_back_to_the_original() {
    let (_home, store) = store();
    let data = BASE64_STANDARD.encode(PNG);
    let id = store.keep(&data, None, 1, 2).unwrap().id;
    let preview = store.path(id, true);
    fs::create_dir(&preview).unwrap();
    assert_eq!(
        store.data(id, true, false).unwrap_err().code,
        ErrorCode::Internal
    );
    fs::remove_dir(preview).unwrap();
    let original = store.path(id, false);
    fs::remove_file(&original).unwrap();
    for small in [false, true] {
        assert_eq!(
            store.data(id, small, false).unwrap_err().code,
            ErrorCode::NotFound
        );
    }
    fs::create_dir(original).unwrap();
    assert_eq!(
        store.data(id, false, false).unwrap_err().code,
        ErrorCode::Internal
    );
    assert_eq!(
        store.keep(&data, None, 1, 2).unwrap_err().code,
        ErrorCode::Internal
    );
}

#[test]
fn adding_a_preview_later_preserves_the_original() {
    let (_home, store) = store();
    let data = BASE64_STANDARD.encode(PNG);
    let small = BASE64_STANDARD.encode(JPEG);
    let first = store.keep(&data, None, 1, 2).unwrap();
    let path = store.path(first.id, false);
    let original = File::open(&path).unwrap();
    let next = store.keep(&data, Some(&small), 3, 4).unwrap();
    assert_eq!(
        next,
        Picture {
            width: 3,
            height: 4,
            ..first
        }
    );
    assert_eq!(
        original.metadata().unwrap().ino(),
        path.metadata().unwrap().ino()
    );
    assert_eq!(store.data(first.id, true, false).unwrap(), small);
    assert_eq!(store.data(first.id, false, false).unwrap(), data);
}

#[test]
fn a_changed_file_cannot_go_to_the_agent_and_a_new_paste_repairs_it() {
    let (_home, store) = store();
    let data = BASE64_STANDARD.encode([PNG, b"extra"].concat());
    let first = store.keep(&data, None, 1, 2).unwrap();
    for other in [PNG.to_vec(), [PNG, b"other"].concat()] {
        fs::write(store.path(first.id, false), other).unwrap();
        assert_eq!(
            store.images(&[first]).unwrap_err().kind(),
            ErrorKind::InvalidData
        );
        assert_eq!(store.keep(&data, None, 1, 2).unwrap(), first);
        assert_eq!(store.images(&[first]).unwrap()[0].base64, data);
    }
}

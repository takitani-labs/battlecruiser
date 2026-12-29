//! What the threads name, and the window can open.

use crate::{error, not_found};
use bc_proto::{CallError, ErrorCode, FileKind, Reply};
use std::path::Path;

const RETRY: &str = "# Retry of the importer

The importer asks a server that can say no. It answers `429` when it had enough, and tells in `Retry-After` how long to
wait. This is what the importer does then.

## Goals

1. An attempt counts, whatever the answer was.
2. The wait is never longer than **90 seconds**.
3. Whoever reads the log can tell why it waited.

| Answer | Counts | Waits |
|---|:-:|--:|
| 200 | yes | 0 s |
| 429 with `Retry-After` | yes | as long as it says, up to 90 s |
| 429 without it | yes | 2, 4, 8 s and so on |
| 500 | yes | 1 s |

> The budget is for one page, and not for one run.

```python
def wait(answer, attempt):
    asked = answer.headers.get(\"Retry-After\")
    return min(90, seconds(asked) if asked else 2 ** attempt)
```

## What is left

- [x] Read the date in `Retry-After`
- [x] Count the attempt before the status code
- [ ] Say it in the log, see [the notes for later](later.md)
- [ ] Try it against the [real server](https://example.org/status), see missing.md
";

const LATER: &str = "# For later

The log has a line for each attempt, and none for the wait. It should read like this:

    waited 12 s for page 7, attempt 3 of 8

This belongs to [the retry](retry.md#goals).
";

fn sample(path: &str) -> Option<(String, FileKind)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let (relative, kind) = match path.rsplit('/').next()? {
        "code.rs" => ("src/code.rs", FileKind::Text),
        "LICENSE" => ("../../LICENSE", FileKind::Text),
        "app.html" => ("../bc-daemon/src/phone/page/app.html", FileKind::Page),
        "icon.png" => ("assets/logo/icon.png", FileKind::Media),
        "Inter-Regular.ttf" => ("assets/fonts/Inter-Regular.ttf", FileKind::Other),
        _ if path == "src/" => ("src", FileKind::Folder),
        _ => return None,
    };
    let path = root.join(relative).canonicalize().ok()?;
    Some((path.to_str()?.into(), kind))
}

pub fn find(path: &str, beside: Option<&str>) -> Result<Reply, CallError> {
    if let Some((path, kind)) = sample(path) {
        return Ok(Reply::Found { path, kind });
    }
    match read(path, beside)? {
        Reply::File { path, .. } => Ok(Reply::Found {
            path,
            kind: FileKind::Text,
        }),
        _ => Err(not_found("file")),
    }
}

pub fn read(path: &str, beside: Option<&str>) -> Result<Reply, CallError> {
    if let Some((path, FileKind::Text | FileKind::Page)) = sample(path) {
        let text = std::fs::read_to_string(&path).map_err(|_| not_found("file"))?;
        return Ok(Reply::File { path, text });
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    let text = match name {
        "retry.md" => RETRY.to_string(),
        "later.md" => LATER.to_string(),
        "long.md" => format!("{RETRY}\n").repeat(400),
        _ if beside.is_some() => {
            let why = format!("There is no {path} in /home/me/shop.");
            return Err(error(ErrorCode::NotFound, &why));
        }
        _ => return Err(not_found("file")),
    };
    Ok(Reply::File {
        path: format!("/home/me/shop/docs/{name}"),
        text,
    })
}

#[test]
fn every_sample_leads_to_a_real_path() {
    for (name, expected) in [
        ("src/", FileKind::Folder),
        ("src/code.rs", FileKind::Text),
        ("../../LICENSE", FileKind::Text),
        ("phone/page/app.html", FileKind::Page),
        ("assets/logo/icon.png", FileKind::Media),
        ("assets/fonts/Inter-Regular.ttf", FileKind::Other),
    ] {
        let Reply::Found { path, kind } = find(name, None).unwrap() else {
            panic!()
        };
        assert_eq!(kind, expected);
        assert!(Path::new(&path).is_absolute());
        if matches!(kind, FileKind::Text | FileKind::Page) {
            assert!(matches!(read(&path, None), Ok(Reply::File { text, .. }) if !text.is_empty()));
        }
    }
    assert!(find("assets/missing.pdf", None).is_err());
}

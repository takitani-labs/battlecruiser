//! What the threads name, and the window can open.

use crate::{error, not_found};
use bc_proto::{CallError, ErrorCode, Reply};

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

pub fn read(path: &str, beside: Option<&str>) -> Result<Reply, CallError> {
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

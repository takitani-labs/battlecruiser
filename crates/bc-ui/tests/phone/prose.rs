use super::transcript::links::Link;
use super::transcript::markdown::{Block, Rich, Style, parse};
use super::*;

const SCRAPS: &[&str] = &[
    "one",
    "two three",
    "*",
    "**",
    "_",
    "__",
    "~~",
    "~",
    "`",
    "``",
    " ",
    "  ",
    "\\",
    "[",
    "]",
    "(",
    ")",
    "![",
    "](",
    "](https://a.example)",
    "](http://b.example/x_(y) \"title\")",
    "](<c d>)",
    "][ref]",
    "[ref]",
    "<",
    ">",
    "&amp;",
    "&#65;",
    "&",
    "https://d.example/a_b",
    "http://e.example.",
    "<https://f.example>",
    "<b>",
    "</b>",
    "<i class=\"x\">",
    "\u{e9}",
    "\u{1f600}",
    ".",
    "!",
    "word",
    "a_b_c",
    "2 * 3 * 4",
    "**bold**",
    "*it*",
    "`code`",
    "|",
    "\\*",
    "\\|",
    ":",
    "-",
    "javascript:alert(1)",
    "](javascript:alert(1))",
    "](mailto:me@example.org)",
    "'",
    "\"",
];

const STARTS: &[&str] = &[
    "", "", "", "", "", "", "- ", "* ", "+ ", "1. ", "2) ", "7. ", "> ", ">", "# ", "### ", "    ",
    "  ", "   ", "- [ ] ", "- [x] ", "1. - ", "> - ", "- > ", "    - ", "  - ", "   > ",
];

const LINES: &[&str] = &[
    "",
    "",
    "",
    "---",
    "===",
    "***",
    "- - -",
    "```",
    "```rust",
    "~~~",
    "````",
    "| a | b |",
    "|---|:-:|",
    "a | b",
    "--- | ---",
    "| 1 | 2 | 3 |",
    "| `x \\| y` |",
    "[ref]: https://r.example/ \"Ref\"",
    "[ref]: <https://s.example>",
    "<div>",
    "</div>",
    "<!-- note -->",
    "<details>",
    "#",
    "-",
    "1.",
    "    code",
];

fn document(dice: &mut Dice) -> String {
    let mut out = String::new();
    for _ in 0..1 + dice.roll(9) {
        for _ in 0..[0, 0, 0, 1, 2][dice.roll(5) as usize] {
            out.push_str(dice.pick(&["> ", "  ", "   ", "- ", "1. "]));
        }
        if dice.roll(3) == 0 {
            out.push_str(dice.pick(LINES));
        } else {
            out.push_str(dice.pick(STARTS));
            for _ in 0..1 + dice.roll(6) {
                out.push_str(dice.pick(SCRAPS));
            }
        }
        out.push_str(dice.pick(&["\n", "\n", "\n", "\n", "\n\n", "  \n", "\r\n"]));
    }
    out
}

fn runs(rich: &Rich) -> Value {
    let mut out = vec![];
    let mut push = |text: &str, style: &Style| {
        if text.is_empty() {
            return;
        }
        let mut run = json!({ "text": text });
        for (key, on) in [
            ("bold", style.bold),
            ("italic", style.italic),
            ("strike", style.strike),
            ("code", style.code),
        ] {
            if on {
                run[key] = true.into();
            }
        }
        if let Some(Link::Web(address)) = &style.link {
            run["link"] = address.as_str().into();
        }
        out.push(run);
    };
    let mut at = 0;
    for (range, style) in &rich.spans {
        push(&rich.text[at..range.start], &Style::default());
        push(&rich.text[range.clone()], style);
        at = range.end;
    }
    push(&rich.text[at..], &Style::default());
    out.into()
}

fn tree(blocks: &[Block]) -> Vec<Value> {
    let tree = |block: &Block| match block {
        Block::Paragraph(rich) => json!({ "kind": "paragraph", "runs": runs(rich) }),
        Block::Heading(level, rich) => {
            json!({ "kind": "heading", "level": level, "runs": runs(rich) })
        }
        Block::Quote(blocks) => json!({ "kind": "quote", "blocks": tree(blocks) }),
        Block::List(start, items) => {
            json!({ "kind": "list", "start": start, "blocks": tree(items) })
        }
        Block::Item(task, blocks) => {
            json!({ "kind": "item", "task": task, "blocks": tree(blocks) })
        }
        Block::Code(text, _) => json!({ "kind": "code", "text": text }),
        Block::Table(align, rows) => {
            let align: Vec<_> = align
                .iter()
                .map(|a| format!("{a:?}").to_lowercase())
                .collect();
            let rows: Vec<Vec<_>> = rows
                .iter()
                .map(|row| row.iter().map(runs).collect())
                .collect();
            json!({ "kind": "table", "align": align, "rows": rows })
        }
        Block::Rule => json!({ "kind": "rule" }),
    };
    blocks.iter().map(tree).collect()
}

pub fn markdown() -> Value {
    let mut dice = Dice(
        std::env::var("SEED")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(41),
    );
    let count = std::env::var("COUNT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(600);
    let mut sources = vec![
        include_str!("sample.md").to_string(),
        "https://e`code` and `cat https://f/x`end".into(),
        "`curl 'https://a.example/x'` [https://a.example/x] fetch('https://a.example/x').then(f)"
            .into(),
        "`https://a.example/x\u{85}z` https://a.example/x\u{feff}z https://a.example/x\u{85}z"
            .into(),
        "https://a.example/x_(y) https://a.example/?ids[]=1 http://[::1] https://a.example/it's"
            .into(),
        "(see https://a.example/x). https://a.example/x]suffix[".into(),
    ];
    sources.extend((0..count).map(|_| document(&mut dice)));
    let all = sources.iter().map(|source| {
        let blocks: Vec<_> = parse(source).into_iter().map(|(_, block)| block).collect();
        json!({ "source": source, "blocks": tree(&blocks) })
    });
    all.collect()
}

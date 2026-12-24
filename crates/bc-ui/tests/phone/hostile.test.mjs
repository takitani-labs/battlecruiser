// What an agent writes can be anything. It must not take the page down, and nothing of it may lead somewhere else.

import assert from "node:assert/strict";
import { test } from "node:test";
import { grow, lead, parse } from "../../../bc-daemon/src/phone/page/markdown.js";
import { piece, protect, visible } from "../../../bc-daemon/src/phone/page/rows.js";

const fill = (text, size) => text.repeat(Math.ceil(size / text.length));

// Time of the processor, because a busy machine makes everything take longer.
function cost(text) {
  const start = process.cpuUsage();
  parse(text);
  const { user } = process.cpuUsage(start);
  return user / 1000;
}

test("time grows with the length and not faster", () => {
  const pieces = "> |- |* |1. |[|![|](|[a](|[a](b|[a](<b|*|_|**a|*a |a* |*a_b|~~a |~|`|`a``b```c|<|<a |<a b='|<!--|&|&#|\\|http://|https://a(|)|[a]: b\n|[a]:|[a|[a]|[a][|#|a\n=|a\n- b\n|- a\n  - b\n|\t|\n|> a\n|```\n|-\n|a  \n|*a **b _c __d |a**b*c***d|<x@y.|- [ ] ".split("|");
  for (const piece of [...pieces, "|", "|a", "| a\n", "|a|b\n|-|-\n", '[a](b "']) {
    const times = [];
    // Six times the length is 36 times the square of it. What else goes on in the process does not go on three times.
    const good = () => {
      const [short, long] = [10_000, 60_000].map((size) => cost(fill(piece, size)));
      times.push([short, long]);
      return long < 100 || long < short * 18;
    };
    assert(good() || good() || good(), `${JSON.stringify(piece)}: ${JSON.stringify(times)}`);
  }
});

const depth = (blocks) => 1 + Math.max(0, ...blocks.map((block) => (block.blocks ? depth(block.blocks) : 0)));

test("what is nested deep ends as text", () => {
  for (const text of [`${"> ".repeat(10_000)}x`, `${"- ".repeat(10_000)}x`, `${"1. ".repeat(10_000)}x`]) {
    const blocks = parse(text);
    assert(depth(blocks) < 70);
    let last = blocks;
    while (last[0].blocks) last = last[0].blocks;
    assert(last[0].runs[0].text.endsWith("x"));
  }
  const all = `${"**a ".repeat(10_000)}${"[".repeat(10_000)}x${"](https://a.example)".repeat(10_000)}`;
  assert(parse(all)[0].runs.some(({ text }) => text.includes("x")));
});

test("a line of 5 MB is cut, and the page says how much is left", () => {
  const line = "x".repeat(5_000_000);
  const [part, left] = piece(line, 1000);
  assert.equal(part.length, 200_000);
  assert.equal(left, "4,800,000 characters");
  assert.equal(parse(part)[0].runs[0].text.length, 200_000);
  assert.equal(parse(line)[0].runs[0].text.length, 5_000_000);
});

test("pieces of a text", () => {
  const lines = Array.from({ length: 100 }, (_, i) => `line ${i}`).join("\n");
  assert.deepEqual(piece(lines, 2), ["line 0\nline 1", "98 more lines"].map((s) => s.replace(" more", "")));
  assert.deepEqual(piece(lines, 2, true), ["line 98\nline 99", "98 lines"]);
  assert.deepEqual(piece(`${lines}\n`, 2, true), ["line 98\nline 99\n", "98 lines"]);
  for (const text of ["", "a", "a\n", "a\nb", lines]) {
    assert.deepEqual(piece(text, 100), [text, ""]);
    assert.deepEqual(piece(text, 100, true), [text, ""]);
    assert.deepEqual(piece(text, Infinity), [text, ""]);
  }
});

test("links lead only to the web, and show where", () => {
  for (const to of ["javascript:alert(1)", "JaVaScRiPt:alert(1)", " javascript:alert(1)", "data:text/html,x", "file:///etc", "//evil.example", "/pair", "mailto:me@example.org", "https:", "vbscript:x", "blob:https://a.example/1"])
    assert.equal(lead("text", to), null, to);
  const host = (text, link) => lead(text, link).host;
  assert.equal(host("https://a.example/x", "https://a.example/x"), "");
  assert.equal(host("docs", "https://a.example/x"), "a.example");
  assert.equal(host("https://bank.example", "https://evil.example"), "evil.example");
  assert.equal(host("https://bank.example@evil.example/", "https://bank.example@evil.example/"), "evil.example");
  assert.equal(host("https://b\u0430nk.example/", "https://b\u0430nk.example/"), "xn--bnk-6cd.example");
  assert.equal(lead("x", "http:evil.example").href, "http://evil.example/");
  const links = (text) => parse(text).flatMap(({ runs }) => runs).filter(({ link }) => link).map(({ link }) => link);
  assert.deepEqual(links("[a](java\nscript:x) [b](java&#9;script:x) [c](&#106;avascript:x) <javascript:x> [d](x) [e](<javascript:x>)"), []);
});

test("a text that grows reads the same as all of it at once", () => {
  const lines = ["# a", "", "para", "| a | b |", "|---|---|", "| 1 | 2 |", "- x", "  - y", "===", "```", "code", "> q", "    in", "**b", "c**", "1. z", "<div>", "---", "\t"];
  let seed = 5;
  const next = (n) => (seed = (seed * 48271) % 2147483647) % n;
  for (let round = 0; round < 400; round++) {
    let [text, shown] = ["", {}];
    for (let i = 0; i < 14; i++) {
      text += lines[next(lines.length)] + ["\n", "\n", "\n\n", ""][next(4)];
      shown = grow(shown, text);
      assert.deepEqual(shown.blocks, parse(text), JSON.stringify(text));
    }
  }
  const before = grow({}, "[a]\n\n1\n\n2\n\n3");
  assert(grow(before, "[a]\n\n1\n\n2\n\n3\n\n[a]: https://a.example").blocks[0].runs[0].link);
});

test("what an approval shows is what runs", () => {
  assert.equal(visible("rm \u202e-rf\u200b \u00a0x\n\ty\r"), "rm \\u{202e}-rf\\u{200b} \\u{a0}x\n\ty\\u{d}");
  assert.equal(visible("caf\u00e9 \u{1f600}\ufe0f"), "caf\u00e9 \u{1f600}\ufe0f");
});

test("nothing folds under the eyes of who reads it", () => {
  const rows = [{ key: "w10" }, { key: "g12" }, { key: "g55" }, { key: "a60" }];
  const open = new Set();
  assert(protect(new Set(["c12", "c13"]), rows, open, false));
  assert.deepEqual([...open], ["g12", "g55"]);
  assert(!protect(new Set(["c12", "c13"]), rows, new Set(), true));
  assert(protect(new Set(["c12", "c13"]), rows, new Set(["c13"]), true));
  assert(!protect(new Set(), rows, new Set(), false));
});

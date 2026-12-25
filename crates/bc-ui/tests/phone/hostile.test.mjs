// What an agent writes can be anything. It must not take the page down, and nothing of it may lead somewhere else.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { grow, lead, parse } from "../../../bc-daemon/src/phone/page/markdown.js";
import { piece, protect, visible } from "../../../bc-daemon/src/phone/page/rows.js";

const style = readFileSync(new URL("../../../bc-daemon/src/phone/page/style.css", import.meta.url), "utf8");
const fill = (text, size) => text.repeat(Math.ceil(size / text.length));

// Time of the processor, because a busy machine makes everything take longer.
function cost(f) {
  const start = process.cpuUsage();
  f();
  const { user } = process.cpuUsage(start);
  return user / 1000;
}

// `make(size)` returns what to measure. Six times the length is 36 times the square of it. What else goes on in the
// process does not go on three times.
function grows(make, sizes, what) {
  const times = [];
  const good = () => {
    const [short, long] = sizes.map((size) => cost(make(size)));
    times.push([short, long]);
    return long < 100 || long < short * 18;
  };
  assert(good() || good() || good(), `${JSON.stringify(what)}: ${JSON.stringify(times)}`);
}

test("time grows with the length and not faster", () => {
  const pieces = "> |- |* |1. |[|![|](|[a](|[a](b|[a](<b|*|_|**a|*a |a* |*a_b|~~a |~|`|`a``b```c|<|<a |<a b='|<!--|&|&#|\\|http://|https://a(|)|[a]: b\n|[a]:|[a|[a]|[a][|#|a\n=|a\n- b\n|- a\n  - b\n|\t|\n|> a\n|```\n|-\n|a  \n|*a **b _c __d |a**b*c***d|<x@y.|- [ ] ".split("|");
  for (const piece of [...pieces, "|", "|a", "| a\n", "|a|b\n|-|-\n", '[a](b "']) {
    const make = (size) => {
      const text = fill(piece, size);
      return () => parse(text);
    };
    grows(make, [10_000, 60_000], piece);
  }
});

test("so does the time for one more letter of an answer", () => {
  for (const piece of [`${"1".repeat(199)}\n`, "\n", "\r", "\r\n", " \n", "\u2028", "1", " ", "[", "[\n", "[\r", "[a]:", "> ", "- a\n", "a\n\n"]) {
    const make = (size) => {
      const text = fill(piece, size);
      const shown = grow({}, text);
      return () => grow(shown, `${text}x`);
    };
    grows(make, [20_000, 120_000], piece);
  }
});

test("a line of any length is read", () => {
  for (const piece of ["1", " "]) assert.equal(grow({}, `a\n${fill(piece, 6_000_000)}`).keep, 0);
});

test("an address of any length costs no more than the text around it", () => {
  const links = (text) => parse(text).flatMap(({ runs }) => runs ?? []).filter(({ link }) => link).length;
  const long = (length) => `https://a.example/${"x".repeat(length - 18)}`;
  for (const text of [(to) => `[a]: ${to}\n\n[a]`, (to) => `[a](${to})`, (to) => `<${to}>`, (to) => `see ${to}`, (to) => `**${to}**`, (to) => `<div>\n${to}`]) {
    assert.equal(links(text(long(1999))), 1, text("").slice(0, 20));
    assert.equal(links(text(long(2000))), 0, text("").slice(0, 20));
  }
  const text = `[a]: ${long(100_000)}\n\n${"[a] ".repeat(25_000)}`;
  const before = process.memoryUsage().heapUsed;
  const blocks = parse(text);
  assert.equal(blocks[0].runs.length, 49_999);
  assert(process.memoryUsage().heapUsed - before < 100_000_000);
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
  // Text that runs from right to left does not reach the host next to it.
  assert.match(style, /^a, small \{ unicode-bidi: isolate; \}$/m);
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
  for (const front of ["", "- ", "> ", "\u3000", "\ufeff", "\f"])
    assert(grow(before, `[a]\n\n1\n\n2\n\n3\n\n${front}[a]: https://a.example`).blocks[0].runs[0].link, JSON.stringify(front));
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

// What the window's code says, against what the page's code says.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import * as format from "../../../bc-daemon/src/phone/page/format.js";
import { parse } from "../../../bc-daemon/src/phone/page/markdown.js";
import * as model from "../../../bc-daemon/src/phone/page/model.js";
import { hint, rows } from "../../../bc-daemon/src/phone/page/rows.js";

const vectors = JSON.parse(readFileSync(process.env.VECTORS, "utf8"));

test("numbers and times", () => {
  for (const { n, ...said } of vectors.numbers.sizes) {
    const { took, running, age, count, counted, tokens, bytes } = format;
    const page = { took: took(n), running: running(n), age: age(n), count: count(n), counted: counted(n, "file") };
    assert.deepEqual({ ...page, tokens: tokens(n), bytes: bytes(n) }, said, String(n));
  }
  for (const [at, end, active, time] of vectors.numbers.calls) assert.equal(format.callTime(at, end, 9000, active), time);
  for (const { at, now, clock } of vectors.numbers.clocks) assert.equal(format.clock(at, now), clock);
});

test("names to filter by", () => {
  for (const [name, folded] of vectors.numbers.names) assert.equal(model.fold(name), folded);
  assert(model.matches("fix  imp", "fix the importer"));
  assert(!model.matches("fix exp", "fix the importer"));
  assert(model.matches("", "anything"));
});

test("the order of the threads", () => {
  for (const { threads, ids } of vectors.threads) assert.deepEqual(model.order(threads).map(({ id }) => id), ids);
});

test("the names of the accounts", () => {
  for (const { accounts, labels } of vectors.accounts) {
    const name = model.names(new Map(accounts.map((one) => [one.id, one])));
    assert.deepEqual(accounts.map(({ id }) => name(id)), labels);
    assert.equal(name(99), "");
  }
});

test("what pushes make of a transcript", () => {
  let [appended, refused] = [0, 0];
  for (const { start, steps } of vectors.transcripts) {
    for (const { step, in_step, then } of steps) {
      let took = true;
      if (step.change) model.apply(start, step.change);
      else if (step.append) took = model.append(start, step.append);
      else model.prepend(start, step.older);
      assert.equal(took, in_step);
      assert.deepEqual(start.page, then);
      if (step.append) took ? appended++ : refused++;
    }
  }
  assert(appended > 50 && refused > 50);
});

test("the rows of a transcript", () => {
  const seen = new Set();
  for (const { transcript, now, open, rows: said } of vectors.rows) {
    const account = (id) => [{ name: "personal", agent: "Claude" }, { name: "Codex client", agent: "Codex" }, { name: "client", agent: "Claude" }][id - 1];
    const page = rows(transcript, { now, open: new Set(open), account }).map((row) => {
      const { key, kind } = row;
      seen.add(kind);
      switch (kind) {
        case "message":
          return { key, kind, pending: row.pending ?? null };
        case "fold":
          return { key, kind, text: row.label, detail: row.detail, failed: row.failed ?? 0 };
        case "footer":
          return { key, kind, at: row.at, account: row.account };
        case "divider":
          return { key, kind, text: row.text };
        case "said":
          return { key, kind, text: row.text, warning: row.warning ?? false };
        case "failure":
          return { key, kind, text: [row.title, row.text, ...(row.detail ? [row.detail] : [])].join("\n") };
        default:
          return { key, kind };
      }
    });
    assert.deepEqual(page, said);
  }
  assert.equal(seen.size, 8);
});

test("what is below a part", () => {
  for (const { part, hint: said } of vectors.hints) assert.equal(hint(part), said);
});

const KEYS = ["bold", "italic", "strike", "code", "link"];

// Two runs of one style are one, and nothing is drawn for a paragraph or a cell without text.
function runs(list) {
  const out = [];
  for (let { text, ...style } of list) {
    // The window keeps the indent of a line within code that runs over several.
    if (style.code) text = text.replace(/\s+/g, " ").trim();
    const last = out.at(-1);
    if (last && KEYS.every((key) => (last[key] ?? null) === (style[key] ?? null))) last.text += text;
    else if (text) out.push(Object.fromEntries([["text", text], ...KEYS.filter((k) => style[k]).map((k) => [k, style[k]])]));
  }
  return out;
}

function plain(blocks) {
  return blocks.flatMap((block) => {
    const { kind } = block;
    switch (kind) {
      case "paragraph": {
        // The window keeps the end of the last line of a block of HTML.
        const all = runs(block.runs);
        if (all.length) all.at(-1).text = all.at(-1).text.replace(/\n$/, "");
        const some = all.filter(({ text }) => text);
        return some.length ? [{ kind, runs: some }] : [];
      }
      case "heading":
        return [{ kind, level: block.level, runs: runs(block.runs) }];
      case "quote":
        return [{ kind, blocks: plain(block.blocks) }];
      case "list":
        return [{ kind, start: block.start, blocks: plain(block.blocks) }];
      case "item":
        return [{ kind, task: block.task, blocks: plain(block.blocks) }];
      case "table": {
        const rows = block.rows.map((row) => {
          const cells = row.map(runs);
          while (cells.length && !cells.at(-1).length) cells.pop();
          return cells;
        });
        return [{ kind, align: block.align, rows }];
      }
      case "code":
        return [{ kind, text: block.text }];
      default:
        return [{ kind }];
    }
  });
}

test("Markdown", () => {
  const wrong = [];
  for (const { source, blocks } of vectors.markdown) {
    try {
      assert.deepEqual(plain(parse(source)), plain(blocks));
    } catch (error) {
      wrong.push({ source, message: error.message });
    }
  }
  wrong.sort((a, b) => a.source.length - b.source.length);
  if (process.env.SHOW) {
    console.log(`${wrong.length} of ${vectors.markdown.length} differ`);
    for (const { source, message } of wrong.slice(0, +process.env.SHOW)) console.log(`${"=".repeat(40)}\n${JSON.stringify(source)}\n${message}`);
  }
  assert.equal(wrong.length, 0, wrong[0] && `${JSON.stringify(wrong[0].source)}\n${wrong[0].message}`);
});

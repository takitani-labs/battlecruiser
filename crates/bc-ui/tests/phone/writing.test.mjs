// What a person typed is never lost and never sent twice, whatever happens to the connection.

import assert from "node:assert/strict";
import { test } from "node:test";
import { Storage } from "../../../bc-e2e/tests/phone/browser.mjs";
import { connect } from "../../../bc-daemon/src/phone/page/link.js";
import { merge, writing } from "../../../bc-daemon/src/phone/page/writing.js";

const prompt = (text, ...pictures) => ({ text, pictures: pictures.map((id) => ({ id })) });

test("a draft that changed in two places keeps both", () => {
  const cases = [
    ["", "", "news", "news"],
    ["a", "a", "b", "b"],
    ["a", "ab", "a", "ab"],
    ["a", "ab", "", "ab"],
    ["a", "ab", "ab", "ab"],
    ["a", "ab", "c", "c\n\nab"],
    ["", "mine", "theirs", "theirs\n\nmine"],
  ];
  for (const [was, mine, news, then] of cases) assert.equal(merge(prompt(was), prompt(mine), prompt(news)).text, then, `${was} ${mine} ${news}`);
  const ids = (was, mine, news) => merge(prompt("", ...was), prompt("", ...mine), prompt("", ...news)).pictures.map(({ id }) => id).join("");
  assert.equal(ids("ab", "b", "abc"), "bc");
  assert.equal(ids("a", "ax", "a"), "ax");
  assert.equal(ids("a", "ax", "xa"), "ax");
  assert.equal(ids("ab", "ab", ""), "");
});

// A daemon with drafts and messages, on a line that can break before or after a call arrives.
class Daemon {
  draft = prompt("");
  taken = new Map();
  back = new Set();
  line = "up";
  call = async (what) => {
    await null;
    if (this.line === "down" || this.line === "before") return null;
    const answer = this.answer(structuredClone(what));
    return this.line === "after" ? null : answer;
  };
  answer({ send, take_back, draft, save_draft }) {
    const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
    if (send) {
      if (send.account !== 1) return { Err: { code: "other_account", message: "This thread is using another account." } };
      if (!this.taken.has(send.request)) this.taken.set(send.request, send.prompt.text);
      if (same(this.draft, send.was)) this.draft = prompt("");
    }
    if (take_back) {
      if (this.back.has(take_back.request)) return { Err: { code: "gone", message: "No longer available." } };
      this.back.add(take_back.request);
    }
    if (draft) return { Ok: { draft: this.draft } };
    if (save_draft) {
      if (!same(this.draft, save_draft.was)) return { Ok: { draft: this.draft } };
      this.draft = save_draft.prompt;
    }
    return { Ok: "done" };
  }
}

const settle = async () => {
  for (let i = 0; i < 50; i++) await null;
};
let requests = 0;
const open = (daemon, store) => writing(store, daemon.call, () => `r${++requests}`, () => {});

for (const line of ["before", "after"])
  for (const reload of [false, true])
    test(`a message when the line breaks ${line} it arrives${reload ? ", and the page is closed" : ""}`, async () => {
      const [daemon, store] = [new Daemon(), new Storage()];
      let phone = open(daemon, store);
      phone.type(7, prompt("Hello"));
      await phone.save(7);
      assert.equal(daemon.draft.text, "Hello");
      daemon.line = line;
      phone.send(7, 1);
      await settle();
      assert.equal(phone.draft(7).mine.text, "");
      assert.equal(phone.waiting(7).length, 1);
      phone.type(7, prompt("And then"));
      if (reload) phone = open(daemon, store);
      daemon.line = "up";
      phone.resume();
      await phone.load(7);
      await settle();
      assert.deepEqual([...daemon.taken.values()], ["Hello"]);
      assert.equal(phone.waiting(7).length, 0);
      assert.equal(phone.draft(7).mine.text, "And then");
      assert.equal(daemon.draft.text, "And then");
      assert.deepEqual(Object.keys(store.data), []);
    });

test("a message that was sent again is on its way until its thread is here", async () => {
  const [daemon, store] = [new Daemon(), new Storage()];
  const phone = open(daemon, store);
  daemon.line = "after";
  phone.type(7, prompt("Hello"));
  phone.send(7, 1);
  await settle();
  daemon.line = "up";
  for (const lost of [true, false]) {
    let opened;
    const thread = new Promise((done) => (opened = done));
    phone.resume(() => thread);
    await settle();
    assert.equal(phone.waiting(7).length, 1);
    opened(lost);
    await settle();
    assert.equal(phone.waiting(7).length, +lost);
  }
  assert.equal(daemon.taken.size, 1);
  assert.equal(phone.draft(7).mine.text, "");
});

test("what the daemon refuses comes back, with the reason", async () => {
  const [daemon, store] = [new Daemon(), new Storage()];
  const phone = open(daemon, store);
  phone.type(7, prompt("Hello", "p"));
  phone.send(7, 2);
  phone.type(7, prompt("more"));
  await settle();
  assert.deepEqual(phone.draft(7).mine, prompt("Hello\n\nmore", "p"));
  assert.equal(phone.draft(7).why, "This thread is using another account.");
  assert.equal(phone.waiting(7).length, 0);
  assert.equal(daemon.draft.text, "Hello\n\nmore");
});

test("a message that is asked back is here again, also when the answer is lost", async () => {
  for (const line of ["up", "before", "after"]) {
    const [daemon, store] = [new Daemon(), new Storage()];
    const phone = open(daemon, store);
    daemon.line = line;
    phone.takeBack(7, { request: "r", prompt: prompt("Hello") });
    phone.takeBack(7, { request: "r", prompt: prompt("Hello") });
    await settle();
    daemon.line = "up";
    phone.resume();
    await settle();
    assert.equal(phone.draft(7).mine.text, "Hello", line);
    assert.equal(store.getItem("waiting"), null);
  }
  const daemon = new Daemon();
  daemon.back.add("r");
  const phone = open(daemon, new Storage());
  phone.takeBack(7, { request: "r", prompt: prompt("Read already") });
  await settle();
  assert.equal(phone.draft(7).mine.text, "");
});

test("a draft from another client arrives, and a full store does not stop anybody", async () => {
  const store = new Storage();
  store.setItem = () => {
    throw new Error("QuotaExceededError");
  };
  const phone = open(new Daemon(), store);
  await phone.load(7);
  phone.news({ place: { thread: 7 }, prompt: prompt("From the window") });
  assert.equal(phone.draft(7).mine.text, "From the window");
  phone.news({ place: { new_in: 1 }, prompt: prompt("x") });
  phone.type(7, prompt("\u00e9".repeat(600_000)));
  phone.send(7, 1);
  assert.equal(phone.draft(7).why, "This text is too long to send. Put it in a file and name the file.");
  assert.equal(phone.draft(7).mine.text.length, 600_000);
});

// The connection, with a clock that a test moves.
function line() {
  const it = { sockets: [], timers: new Map(), at: 1, heard: [], next: 1 };
  const open = () => {
    const socket = { readyState: 0, said: [], send: (text) => socket.said.push(JSON.parse(text)), close: () => (socket.readyState = 3) };
    it.sockets.push(socket);
    return socket;
  };
  globalThis.document = { hidden: false };
  globalThis.setTimeout = (f, ms) => {
    it.timers.set(it.next, { f, at: it.at + ms });
    return it.next++;
  };
  globalThis.clearTimeout = (timer) => it.timers.delete(timer);
  Date.now = () => it.at;
  it.pass = (ms) => {
    it.at += ms;
    for (const [id, { f, at }] of [...it.timers]) if (at <= it.at && it.timers.delete(id)) f();
  };
  it.up = () => {
    const socket = it.sockets.at(-1);
    socket.readyState = 1;
    socket.onopen();
    socket.onmessage({ data: '{"welcome":{"proto":4,"build":"b"}}' });
  };
  it.reply = (result) => {
    const socket = it.sockets.at(-1);
    socket.onmessage({ data: JSON.stringify({ reply: { id: socket.said.at(-1).call.id, result } }) });
  };
  const on = Object.fromEntries(["open", "lost", "failed", "push"].map((name) => [name, () => it.heard.push(name)]));
  return Object.assign(it, connect(open, { proto: 4, build: "b" }, on));
}

test("the connection comes back by itself, later each time", async () => {
  const it = line();
  assert.equal(await it.call("watch"), null);
  it.up();
  await settle();
  assert.deepEqual(it.sockets[0].said, [{ hello: { proto: 4, build: "b" } }]);
  assert.equal(it.timers.size, 0);
  const answer = it.call("watch");
  it.sockets[0].onclose();
  assert.equal(await answer, null);
  assert.deepEqual(it.heard, ["open", "push", "lost"]);
  for (const pause of [500, 1000, 2000, 4000, 8000, 8000]) {
    const count = it.sockets.length;
    it.pass(pause - 1);
    assert.equal(it.sockets.length, count);
    it.pass(1);
    assert.equal(it.sockets.length, count + 1);
    it.sockets.at(-1).onclose();
  }
  assert.equal(it.heard.at(-1), "failed");
});

test("who waits for an answer hears it before what came after it", async () => {
  const it = line();
  it.up();
  const waits = async () => {
    await it.call("watch");
    it.heard.push("answer");
  };
  waits();
  await settle();
  it.reply({ Ok: "done" });
  it.sockets[0].onmessage({ data: '{"account_gone":1}' });
  await settle();
  assert.deepEqual(it.heard, ["open", "push", "answer", "push"]);
});

test("nothing is tried while nobody looks, and at once when somebody does", async () => {
  const it = line();
  it.up();
  document.hidden = true;
  it.sockets[0].onclose();
  assert.equal(it.timers.size, 0);
  document.hidden = false;
  it.check();
  assert.equal(it.sockets.length, 2);
  // Nobody answers this one.
  it.pass(8000);
  it.pass(1000);
  assert.equal(it.sockets.length, 3);
});

test("a connection that died while the phone slept is found out", async () => {
  const it = line();
  it.up();
  it.check(30_000);
  assert.equal(it.timers.size, 0);
  it.check();
  it.reply({ Ok: "done" });
  await settle();
  assert.equal(it.timers.size, 0);
  it.pass(60_000);
  // The page asks again and again while an agent works.
  for (let i = 0; i < 3; i++) {
    it.check(30_000);
    assert.equal(it.heard.at(-1), "push");
    it.pass(1000);
  }
  assert.equal(it.heard.at(-1), "lost");
  it.pass(500);
  assert.equal(it.sockets.length, 2);
});

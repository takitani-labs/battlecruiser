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

test("what a text calls its pictures goes along with them", () => {
  const [a, b] = ["[Image #1]", "[Image #2]"];
  const cases = [
    // Another picture came in front.
    [["", "x"], [`${a} see`, "x"], ["", "yx"], [`${b} see`, "yx"]],
    [["", "x"], [`${a} mine`, "x"], [`${a} theirs`, "y"], [`${a} theirs\n\nmine`, "y"]],
    [["", ""], [`${a} mine`, "x"], [`${a} theirs`, "y"], [`${a} theirs\n\n${b} mine`, "yx"]],
    // The other one took the first one away.
    [[`${a} and ${b}`, "xy"], [`${a} and ${b}`, "xy"], [`and ${a}`, "y"], [`and ${a}`, "y"]],
    [[`${a} and ${b}`, "xy"], [`${a} and ${b}!`, "xy"], [`${a} and ${b}`, "y"], [`and ${a}!`, "y"]],
    // Nobody knows what this one is.
    [["", ""], [`${b} here`, "x"], ["", ""], [`${b} here`, "x"]],
  ];
  for (const [i, [was, mine, news, then]] of cases.entries()) {
    const [w, m, n, t] = [was, mine, news, then].map(([text, ids]) => prompt(text, ...ids));
    assert.deepEqual(merge(w, m, n), t, `case ${i}`);
  }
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
      if (this.back.has(send.request)) return { Err: { code: "gone", message: "This message was taken back." } };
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

test("quick replies require a successful draft load for this thread and connection", async () => {
  const daemon = new Daemon();
  const phone = open(daemon, new Storage());
  await phone.load(7);
  assert(phone.loaded(7));
  assert(!phone.loaded(8));
  phone.send(8, 1, "Go");
  phone.resume();
  assert(!phone.loaded(7));
  daemon.line = "down";
  await phone.load(7);
  assert(!phone.loaded(7));
  phone.send(7, 1, "Go");
  assert.deepEqual(phone.waiting(7), []);
  assert.deepEqual(phone.waiting(8), []);
});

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
      assert.deepEqual(Object.keys(store), []);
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

test("a message that somebody took back meanwhile is not sent again and comes back", async () => {
  const [daemon, store] = [new Daemon(), new Storage()];
  let phone = open(daemon, store);
  daemon.line = "after";
  phone.type(7, prompt("Hello", "p"));
  phone.send(7, 1);
  await settle();
  const [request] = daemon.taken.keys();
  daemon.taken.clear();
  daemon.back.add(request);
  phone = open(daemon, store);
  phone.type(7, prompt("And then"));
  daemon.line = "up";
  phone.resume();
  await settle();
  assert.equal(daemon.taken.size, 0);
  assert.equal(phone.waiting(7).length, 0);
  assert.deepEqual(phone.draft(7).mine, prompt("Hello\n\nAnd then", "p"));
  assert.equal(phone.draft(7).why, "This message was taken back.");
  assert.equal(daemon.draft.text, "Hello\n\nAnd then");
  // From here on it is another message.
  phone.send(7, 1);
  await settle();
  assert.deepEqual([...daemon.taken.values()], ["Hello\n\nAnd then"]);
});

test("two tabs keep the messages of each other, and send them in order", async () => {
  const [daemon, store] = [new Daemon(), new Storage()];
  const tabs = [open(daemon, store), open(daemon, store)];
  daemon.line = "down";
  let now = 1_800_000_000_000;
  const clock = Date.now;
  Date.now = () => now++;
  for (const [i, text] of ["one", "two", "three", "four"].entries()) {
    const [tab, thread] = [tabs[i % 2], 7 + (i % 2)];
    tab.type(thread, prompt(text));
    tab.send(thread, 1);
    await settle();
  }
  Date.now = clock;
  daemon.line = "up";
  const page = open(daemon, store);
  assert.equal(page.waiting(7).length + page.waiting(8).length, 4);
  page.resume();
  await settle();
  assert.deepEqual([...daemon.taken.values()], ["one", "two", "three", "four"]);
  for (const tab of tabs) tab.resume();
  await settle();
  assert.equal(daemon.taken.size, 4);
  assert.deepEqual(Object.keys(store), []);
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
    assert.deepEqual(Object.keys(store), []);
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
  on.failed = (code) => it.heard.push(code ? `failed ${code}` : "failed");
  return Object.assign(it, connect(open, () => ({ proto: 4, build: "b", secret: it.secret }), on));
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

test("each time it shows the secret of now, and hears that it is not the right one", async () => {
  const it = line();
  for (const secret of ["old", "new"]) {
    it.secret = secret;
    const socket = it.sockets.at(-1);
    socket.readyState = 1;
    socket.onopen();
    assert.equal(socket.said[0].hello.secret, secret);
    socket.onclose({ code: 4001 });
    assert.equal(it.heard.at(-1), "failed 4001");
    it.pass(1000);
  }
});

test("a large answer has time to arrive over a slow line that lives", async () => {
  const it = line();
  it.up();
  await settle();
  const body = it.call({ body: { item: 1, part: 0 } });
  const asked = it.sockets[0].said.at(-1).call.id;
  it.pass(30_000);
  it.check(30_000);
  it.pass(24_000);
  assert.equal(it.heard.at(-1), "push");
  // One that has arrived tells that the line lives, although there is more on its way.
  it.sockets[0].onmessage({ data: '{"account_gone":1}' });
  it.pass(20_000);
  it.sockets[0].onmessage({ data: JSON.stringify({ reply: { id: asked, result: { Ok: { body: "x" } } } }) });
  assert.deepEqual(await body, { Ok: { body: "x" } });
  assert.equal(it.sockets.length, 1);
  // A dead one is found out before the page looks again.
  it.call({ body: { item: 1, part: 0 } });
  it.pass(30_000);
  it.check(30_000);
  it.pass(25_000);
  assert.equal(it.heard.at(-1), "lost");
  // Who comes back to the page does not wait that long.
  it.pass(500);
  it.up();
  it.call({ body: { item: 1, part: 0 } });
  it.check();
  it.pass(3000);
  assert.equal(it.heard.at(-1), "lost");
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

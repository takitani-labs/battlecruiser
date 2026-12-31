// The page in a stand-in for a browser, with a daemon that says what a test wants.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { diff, markdown } from "../../../bc-daemon/src/phone/page/dom.js";
import { show, until } from "../../../bc-e2e/tests/phone/browser.mjs";

const page = "../../../bc-daemon/src/phone/page";
const [html, style] = ["app.html", "style.css"].map((name) => readFileSync(new URL(`${page}/${name}`, import.meta.url), "utf8"));

const account = { id: 1, name: "personal", agent: "Claude", models: [] };
const project = { id: 1, name: "importer", path: "/home/me/importer", config: null };
const threads = Array.from({ length: 5000 }, (_, i) => ({
  id: i + 1, project: 1, title: `Thread ${i + 1}`, state: "idle", since: 0, returned: i, unseen: false, config: { account: 1 },
}));
Object.assign(threads[6], { title: "Fix the importer", state: "question", unseen: false });

const live = { activity: "resting", pending: [], asks: [], background: [], sessions: [] };
const item = (id, turn, content, more) => ({ id, turn, at: id * 1000, ended: id * 1000, status: "done", parts: [], content, ...more });
const tool = (label, kind = "command", note = "") => ({ tool: { name: "Bash", kind, label, detail: "ls", note, changed: null } });
const turns = (from, count) => {
  const page = { turns: [], items: [], more: from > 1000 ? from : null };
  for (let id = from; id < from + count * 10; id += 10) {
    page.turns.push({ id, account: 1, by_agent: false, at: id * 1000, end: { at: id * 1000 + 5000, outcome: "completed" } });
    page.items.push(item(id + 1, id, { user: { text: `Message ${id}`, pictures: [] } }), item(id + 2, id, tool("Look")), item(id + 3, id, { text: `Answer **${id}**` }));
  }
  return page;
};

/** Waits for a moment, for what must not happen. */
const pause = (ms = 30) => new Promise((next) => setTimeout(next, ms));

// What the daemon was asked, and what it says.
const calls = [];
const sockets = [];
let drafts = { text: "", pictures: [] };
let transcript = { page: turns(2000, 20), live };
let mute = false;
// Delayed answers say what was there when the call was made.
const held = {};
let hello = null;
const ANSWERS = {
  watch: () => ({ shell: { accounts: [account], projects: [project], threads, off: [] } }),
  open: () => ({ opened: structuredClone(transcript) }),
  older: ({ before }) => ({ older: turns(before - 200, 20) }),
  draft: () => ({ draft: drafts }),
  body: () => ({ body: Array.from({ length: 500 }, (_, i) => `line ${i}`).join("\n") }),
  picture: () => ({ data: btoa("\x89PNG....") }),
};
class Socket {
  readyState = 0;
  constructor(url) {
    this.url = url;
    sockets.push(this);
    setTimeout(() => {
      this.readyState = 1;
      this.onopen();
    });
  }
  hear(message) {
    setTimeout(() => this.onmessage?.({ data: JSON.stringify(message) }));
  }
  send(text) {
    const { hello: said, call } = JSON.parse(text);
    if (said) hello = said;
    if (said) return mute !== true && this.hear({ welcome: { proto: hello.proto, build: hello.build } });
    const [what, value] = typeof call.call === "string" ? [call.call] : Object.entries(call.call)[0];
    calls.push([what, value]);
    // The name of a call: only the next one of these stays without an answer.
    if (mute === what) mute = false;
    else if (!mute) {
      const said = ANSWERS[what]?.(value) ?? "done";
      const answer = () => this.hear({ reply: { id: call.id, result: said.Err ? said : { Ok: said } } });
      if (held[what]) held[what].push(answer);
      else answer();
    }
  }
  close() {
    this.readyState = 3;
  }
}
const asked = (what) => calls.filter(([name]) => name === what).map(([, value]) => value);
const push = (message) => sockets.at(-1).hear(message);
const change = (more) => push({ change: { thread: 7, turns: [], items: [], removed: [], live: null, ...more } });

const policies = [];
const registered = [];
const trustedTypes = {
  createPolicy(name, rules) {
    policies.push(name);
    return { createScriptURL: (input) => ({ trusted: true, url: rules.createScriptURL(input) }) };
  },
};
const navigator = {
  mediaDevices: { async getUserMedia() { return { getTracks: () => [] }; } },
  serviceWorker: {
    register(url) {
      registered.push(url);
      return Promise.resolve();
    },
    addEventListener() {},
  },
};
const location = {
  origin: "https://desk.tail1234.ts.net:7447",
  host: "desk.tail1234.ts.net:7447",
  hash: "",
  reloads: 0,
  reload() { this.reloads++; },
  went: [],
  replace(to) { this.went.push(to); },
};
const document = show(html.replaceAll("{build}", "b1").replace("{proto}", "4"), {
  location,
  WebSocket: Socket,
  fetch: async () => ({ status: 200 }),
  trustedTypes,
  navigator,
  MediaRecorder: class {
    start() { this.state = "recording"; }
    stop() {
      this.state = "inactive";
      this.onstop();
    }
  },
  OfflineAudioContext: class {
    async decodeAudioData() { return { numberOfChannels: 1, getChannelData: () => [0] }; }
  },
});
const $ = (id) => document.getElementById(id);
localStorage.setItem("secret", "s1");
await import(`${page}/app.js`);
// What appears under a finger is not chosen by it, so a clock that a test moves tells how long a card is there.
let clock = 0;
performance.now = () => clock;

test("the list has what needs the person first, and says how much more there is", async () => {
  await until(() => $("threads").children.length);
  assert.equal($("offline").hidden, true);
  const [first, second] = $("threads").children;
  assert.match(first.textContent, /^importerQuestion.*Fix the importerpersonal$/);
  assert(first.find("span.question", "Question"));
  assert.match(second.textContent, /Thread 5000/);
  assert.match(second.className, /quiet/);
  assert.equal($("rest").textContent, "4,940 more");
  $("filter").enter("Thread 49");
  const some = threads.filter(({ title }) => title.includes("49")).length;
  assert.equal($("rest").textContent, `${some - 60} more`);
  $("filter").enter("nothing such");
  assert.equal($("rest").textContent, "No thread matches.");
  $("filter").enter("");
});

test("a closed thread is found by the filter only", async () => {
  const closes = async (closed) => {
    push({ thread: { ...threads[4998], closed } });
    await until(() => $("rest").textContent.includes("closed") === (closed !== null));
  };
  const snoozes = async (snoozed) => {
    push({ thread: { ...threads[4997], snoozed } });
    await until(() => $("rest").textContent.includes("snoozed") === (snoozed !== null));
  };
  const second = () => $("threads").children[2].textContent;
  assert.match(second(), /Thread 4999/);
  await closes(Date.now() - 180_000);
  assert.match(second(), /Thread 4998/);
  assert.equal($("rest").textContent, "4,939 more, 1 closed, which the filter finds");
  await snoozes(Date.now() - 240_000);
  assert.match(second(), /Thread 4997/);
  assert.equal($("rest").textContent, "4,938 more, 1 snoozed, 1 closed, which the filter finds");
  $("filter").enter("Thread 4998");
  assert.match($("threads").children[0].textContent, /Snoozed 4m.*Thread 4998/);
  assert.equal($("rest").textContent, "");
  $("filter").enter("Thread 4999");
  assert.match($("threads").children[0].textContent, /Closed 3m.*Thread 4999/);
  assert.equal($("rest").textContent, "");
  $("filter").enter("");
  await snoozes(null);
  await closes(null);
  assert.match(second(), /Thread 4999/);
});

test("more threads come as somebody scrolls down", () => {
  const list = $("threads").parentNode;
  const scroll = (scrollTop) => list.onscroll({ target: { scrollTop, scrollHeight: 6000, clientHeight: 800 } });
  assert.equal($("threads").children.length, 60);
  scroll(1000);
  assert.equal($("threads").children.length, 60);
  scroll(4000);
  assert.equal($("threads").children.length, 120);
  assert.equal($("rest").textContent, "4,880 more");
});

test("one tap opens a thread and one more answers it", async () => {
  const ask = { id: 9000, ask: { questions: [{ header: "Database", text: "Which one?", multi: false, choices: [{ label: "SQLite", text: "A file", preview: null }, { label: "Postgres", text: "", preview: null }] }] } };
  transcript.live = { ...live, asks: [ask], activity: "working" };
  $("threads").children[0].click();
  assert.equal(location.hash, "#7");
  const choice = await until(() => $("ask").find("button.choice", "Postgres"));
  choice.click();
  assert.equal(asked("answer").length, 0);
  clock += 400;
  choice.click();
  assert.deepEqual(asked("answer"), [{ thread: 7, ask: 9000, answer: { choices: [["Postgres"]] } }]);
  change({ live });
  await until(() => !$("ask").children.length);
});

test("several questions, own words, and an approval", async () => {
  const choices = ["One", "Two", "Three"].map((label) => ({ label, text: "", preview: null }));
  const questions = [{ header: "A", text: "", multi: true, choices }, { header: "B", text: "", multi: false, choices }];
  change({ live: { ...live, asks: [{ id: 9001, ask: { questions } }, { id: 9002, ask: { approval: { title: "Run a command", subject: "rm\u202e -rf x", reason: "" } } }] } });
  const press = async (what, text) => {
    const button = await until(() => $("ask").find(what, text), text);
    clock += 400;
    button.click();
  };
  await until(() => $("status").textContent.includes("is waiting for your answer"));
  await press("button.choice", "One");
  await press("button.choice", "Three");
  await until(() => $("ask").find("button.picked", "Three"));
  await press("button", "Next");
  await until(() => $("ask").find("small", "Question 2 of 2"));
  $("ask").find("textarea").enter("Neither");
  await press("button", "Answer");
  assert.deepEqual(asked("answer").at(-1).answer, { choices: [["One", "Three"], ["Neither"]] });
  assert($("ask").find("small", "1 more after this"));
  change({ live: { ...live, asks: [{ id: 9002, ask: { approval: { title: "Run a command", subject: "rm\u202e -rf x", reason: "" } } }] } });
  assert.equal((await until(() => $("ask").find("pre"))).textContent, "rm\\u{202e} -rf x");
  assert($("status").textContent.includes("is waiting for your approval"));
  await press("button", "Allow");
  assert.equal(asked("answer").at(-1).answer, "allow");
  change({ live: { ...live, asks: [{ id: 9003, ask: { questions: [] } }] } });
  await press("button", "Don't answer");
  assert.equal(asked("answer").at(-1).answer, "deny");
  change({ live });
  await until(() => !$("ask").children.length);
});

// The stand-in lays nothing out, so this adds up what the style says.
test("the buttons of a card are in sight on a small screen, however much is asked", async () => {
  const rule = (name) => style.match(new RegExp(`^${name} \\{ (.*) \\}$`, "m"))[1];
  const pixels = (name, what) => Number(rule(name).match(new RegExp(`(?:^| )${what}: (\\d+)`))[1]);
  const button = pixels("button, input, textarea", "min-height");
  const [above, below] = [2 * 8 + button + 1, 2 * 8 + button + 8 + 2 * (8 + 1) + button];
  for (const height of [844, 568]) {
    const card = Math.floor((height * pixels("#ask", "max-height")) / 100);
    assert(above + card + below <= height, `all of the card's frame is on a screen of ${height}`);
    assert(card >= 3 * button);
  }
  assert.match(rule("#ask"), /^max-height: \d+cqh; overflow: auto; /);
  // What sticks stays inside the box around it, which has to be the whole card. In a grid it would be a row.
  assert.match(rule("#ask > div"), /^display: flex; flex-direction: column; /);
  assert.match(rule("#ask \\.buttons"), /^position: sticky; bottom: \d+px; background: /);

  const choices = Array.from({ length: 9 }, (_, i) => ({ label: `Choice ${i}`, text: "In many words. ".repeat(20), preview: null }));
  const question = { header: "Database", text: "Which one?", multi: true, choices };
  const long = "x\n".repeat(500);
  for (const [id, ask] of [[9030, { questions: [question, question] }], [9031, { approval: { title: "Run", subject: long, reason: long } }]]) {
    change({ live: { ...live, asks: [{ id, ask }] } });
    await until(() => $("ask").children[0]?.key === id);
    assert.equal($("ask").children[0].lastChild.className, "buttons");
  }
  change({ live });
  await until(() => !$("ask").children.length);
});

test("a question that takes no other answer has no field", async () => {
  const choices = ["Yes", "No"].map((label) => ({ label, text: "", preview: null }));
  const ask = (id, more) => ({ id, ask: { questions: [{ header: "", text: "Go on?", multi: false, choices_only: false, choices, ...more }] } });
  const field = async (id, more) => {
    change({ live: { ...live, asks: [ask(id, more)] } });
    await until(() => $("ask").children[0]?.key === id);
    return $("ask").find("textarea")?.placeholder;
  };
  assert.equal(await field(9020, {}), "Something else");
  assert.equal(await field(9021, { choices: [] }), "Your answer");
  assert.equal(await field(9022, { choices_only: true }), undefined);
  assert($("ask").find("button.choice", "No") && $("ask").find("button", "Don't answer"));
  change({ live });
  await until(() => !$("ask").children.length);
});

test("why it waits before it tries again, also when nobody counts how often", async () => {
  const now = Date.now();
  for (const [retrying, said] of [
    [{ attempt: 3, of: 10, at: 0, why: "Claude's API is busy" }, "Retrying now, try 3 of 10: Claude's API is busy."],
    [{ attempt: 0, of: 0, at: 0, why: "waiting for network." }, "Retrying now: waiting for network."],
    [{ attempt: 0, of: 0, at: 0, why: " " }, "Retrying now."],
    [{ attempt: 3, of: 10, at: now + 3_600_000, why: "" }, /^Retrying in (3600|359\d)s, try 3 of 10\.$/],
  ]) {
    change({ live: { ...live, activity: { retrying } } });
    const line = await until(() => [$("status").find("span.working")?.textContent].find((text) => typeof said === "string" ? text === said : said.test(text)));
    assert(line);
  }
  change({ live });
  await until(() => !$("status").children.length);
});

test("who types an answer keeps the field when somebody else asks too", async () => {
  const one = { id: 9010, ask: { questions: [{ header: "A", text: "", multi: false, choices: [] }] } };
  change({ live: { ...live, asks: [one] } });
  const field = await until(() => $("ask").find("textarea"));
  field.enter("Neith");
  change({ live: { ...live, asks: [one, { ...one, id: 9011 }] } });
  await until(() => $("ask").find("small", "1 more after this"));
  assert.equal($("ask").find("textarea"), field);
  change({ live });
  await until(() => !$("ask").children.length);
});

test("an approval hides nothing", async () => {
  const approval = { title: "Read\u200b a file", subject: "x", reason: "safe\u202e" };
  change({ live: { ...live, asks: [{ id: 9012, ask: { approval } }] } });
  assert.equal((await until(() => $("ask").find("strong"))).textContent, "Read\\u{200b} a file");
  assert.equal($("ask").find("p").textContent, "safe\\u{202e}");
  change({ live });
  await until(() => !$("ask").children.length);
});

test("a thread follows its end, stays put when scrolled up, and loads what came before", async () => {
  const [talk, rows] = [$("talk"), $("rows")];
  await until(() => rows.children.length === 80);
  assert.match(rows.children[1].textContent, /Worked for 5.0s1 call/);
  assert.equal(talk.scrollTop, 80 * 50 - 500);
  change({ turns: [{ id: 3000, account: 1, by_agent: false, at: Date.now(), end: null }], items: [item(3001, 3000, { user: { text: "Go", pictures: [] } }), item(3002, 3000, { text: "Hel" }, { status: "running" })], live: { ...live, activity: "working" } });
  await until(() => rows.children.length === 82);
  assert.equal(talk.scrollTop, 82 * 50 - 500);
  assert.match($("status").textContent, /Working for 0s.*Stop/);
  assert($("status").find("span.working"));
  push({ append: { thread: 7, item: 3002, at: 3, text: "lo **you**" } });
  const last = await until(() => rows.find("strong", "you"));
  assert.equal(last.textContent, "you");

  talk.scrollTop = 1200;
  talk.onscroll();
  const seen = rows.children.find((el) => el.getBoundingClientRect().bottom > 0);
  const top = seen.getBoundingClientRect().top;
  assert.equal($("end").hidden, false);
  change({ items: [item(3003, 3000, { text: "More" })] });
  await until(() => rows.find("div.answer", "More"));
  assert.equal(seen.getBoundingClientRect().top, top);
  talk.scrollTop = 600;
  const mark = rows.children[12];
  talk.onscroll();
  await until(() => asked("older").length && rows.children.length > 160);
  assert.equal(mark.getBoundingClientRect().top, 0);
  assert.deepEqual(asked("older")[0], { thread: 7, before: 2000 });
  $("end").click();
  assert.equal(talk.scrollTop, talk.scrollHeight - 500);
  talk.onscroll();

  // A slow finger moves a little at a time, while the agent writes.
  for (let i = 1; i <= 3; i++) {
    talk.scrollTop -= 15;
    talk.onscroll();
    push({ append: { thread: 7, item: 3002, at: 12 + i, text: "." } });
    await until(() => rows.find("div.answer", `you${".".repeat(i)}`));
    assert.equal(talk.scrollTop, talk.scrollHeight - 500 - 15 * i);
  }
  talk.scrollTop += 10;
  talk.onscroll();
  await until(() => talk.scrollTop === talk.scrollHeight - 500);
  assert.equal($("end").hidden, true);
});

test("what counts goes on without taking anything away", async () => {
  const stop = $("status").find("button", "Stop");
  change({ items: [item(3003, 3000, tool("Build it"), { status: "running", at: Date.now(), parts: [{ format: "output", bytes: 1, total: 1, file: null }] })] });
  (await until(() => $("rows").find("button.call", "Build it"))).click();
  (await until(() => $("rows").find("button.more", "Show 460 lines"))).click();
  const before = $("status").textContent;
  await until(() => $("status").textContent !== before);
  assert.equal($("status").find("button", "Stop"), stop);
  assert($("rows").find("div.body", "line 200\n"));
  $("rows").find("button.open").click();
  stop.click();
  assert.deepEqual(asked("stop"), [{ thread: 7, force: false }]);
});

test("what counts does not connect again before its time", async () => {
  assert.match($("status").textContent, /^Working for \d+s/);
  const before = sockets.length;
  sockets.at(-1).onclose();
  await until(() => !$("offline").hidden);
  assert.equal(sockets.length, before);
  await until(() => $("offline").hidden);
  assert.equal(sockets.length, before + 1);
});

test("the heading says on which branch the thread works", async () => {
  const about = (worktree) => {
    push({ thread: { ...threads[6], worktree } });
    return worktree?.branch ? "importer, personal, fix-importer" : "importer, personal";
  };
  for (const worktree of [{ branch: "fix-importer" }, { branch: null }, null]) {
    const text = about(worktree);
    await until(() => $("about").textContent === text);
  }
});

test("a picture that the agent looked at is said in words, with its size", async () => {
  const looked = (picture) => ({ format: "plain", bytes: 0, total: 0, file: null, picture });
  const kept = { Ok: { id: "77".repeat(32), width: 1131, height: 658, bytes: 114688 } };
  const parts = [looked({ kept, file: "/tmp/shots/m1.png" }), looked({ kept: { Err: "The picture is empty." } })];
  const at = calls.length;
  change({ items: [item(3005, 3000, tool("Read m1.png", "read"), { parts })] });
  const row = await until(() => $("rows").find("button.call", "Read m1.png"));
  assert.match(row.textContent, /2 pictures/);
  row.click();
  await until(() => $("rows").find("div.body", "Picture m1.png, 1131 x 658, 112 KB"));
  assert($("rows").find("div.body", "Picture: The picture is empty."));
  await pause();
  assert(!calls.slice(at).some(([what]) => ["body", "picture"].includes(what)), "it asks for none of them");
});

test("a call opens into its body, with the end of what a program printed", async () => {
  const part = { format: "output", bytes: 5000, total: 9000, file: null };
  change({ items: [item(3004, 3000, tool("Test it"), { parts: [part] })] });
  (await until(() => $("rows").find("button.call", "Test it"))).click();
  const body = await until(() => $("rows").find("div.body", "line 499"));
  assert(!body.textContent.includes("line 459\n"));
  assert.match(body.textContent, /Cut here: 5 KB of 9 KB are kept./);
  body.find("button.more", "Show 460 lines more").click();
  assert.match(body.textContent, /line 100\n/);
  const end = { ...part, bytes: 5001, total: 9097, before: 4096 };
  change({ items: [item(3004, 3000, tool("Test it"), { parts: [end] })] });
  await until(() => body.textContent.startsWith("Cut here: 4 KB came before this."));
  $("rows").find("button.open", "Test it").click();
});

test("a call that is opened at the end is read from its start", async () => {
  const [talk, rows] = [$("talk"), $("rows")];
  // Nobody has opened it yet, so that its body is still on its way when it opens.
  const part = { format: "output", bytes: 5000, total: 5000, file: null };
  change({ items: [item(3007, 3000, tool("Read it"), { parts: [part] })] });
  const call = await until(() => rows.find("button.call", "Read it"));
  $("end").click();
  assert.equal(talk.scrollTop, talk.scrollHeight - 500);
  const top = talk.scrollTop;
  call.click();
  await until(() => rows.find("div.body", "line 499"));
  await pause();
  assert.equal(talk.scrollTop, top);
  assert.equal($("end").hidden, false);
  rows.find("button.open", "Read it").click();
  assert.equal($("end").hidden, true);
});

test("output that grows stays on the screen, and is asked for once at a time", async () => {
  const at = asked("body").length;
  const was = ANSWERS.body;
  let lines = 0;
  ANSWERS.body = () => ({ body: Array.from({ length: lines }, (_, i) => `out ${i}`).join("\n") });
  const grow = (n) => {
    lines = n;
    const parts = [{ format: "output", bytes: 10 * n, total: 10 * n, file: null }];
    change({ items: [item(3006, 3000, tool("Grow it", "command", `${n} lines`), { status: "running", parts })] });
    return until(() => $("rows").find("button.call", `${n} lines`));
  };
  (await grow(100)).click();
  (await until(() => $("rows").find("button.more", "Show 60 lines"))).click();
  held.body = [];
  for (let n = 101; n <= 140; n++) {
    await grow(n);
    assert($("rows").find("div.body", "out 0\nout 1\n"), String(n));
  }
  assert.equal(asked("body").length, at + 2);
  const waiting = held.body;
  delete held.body;
  for (const answer of waiting) answer();
  await until(() => $("rows").find("div.body", "out 139"));
  assert($("rows").find("div.body", "out 0\nout 1\n"), "what somebody asked to see stays too");
  await pause();
  assert(asked("body").length <= at + 3);
  $("rows").find("button.open", "Grow it").click();
  ANSWERS.body = was;
});

test("pictures come from the daemon", async () => {
  const picture = { id: "ab", width: 100, height: 50, bytes: 2000 };
  change({ items: [item(3005, null, { user: { text: "See", pictures: [picture] } })] });
  const img = await until(() => $("rows").find("img"));
  await until(() => img.src?.startsWith("data:image/png;base64,"));
  $("rows").find("button.picture").click();
  await until(() => $("large").open && $("large").find("img"));
  assert.deepEqual(asked("picture"), [{ id: "ab", small: true }, { id: "ab", small: false }]);
  // The large one is as heavy as the picture itself.
  $("large").click();
  assert.equal($("large").childNodes.length, 0);
  $("rows").find("button.picture").click();
  await until(() => $("large").find("img"));
  assert.equal(asked("picture").length, 3);
  $("large").click();
  // Somebody closes it before the picture is there.
  held.picture = [];
  $("rows").find("button.picture").click();
  await until(() => held.picture.length);
  $("large").click();
  held.picture[0]();
  delete held.picture;
  await pause();
  assert.equal($("large").childNodes.length, 0);
});

test("a preview that did not arrive is asked for again", async () => {
  const was = ANSWERS.picture;
  const see = (text) => change({ items: [item(3008, null, { user: { text, pictures: [{ id: "cd", width: 100, height: 50, bytes: 2000 }] } })] });
  const img = (text) => until(() => $("rows").children.find((row) => row.textContent.includes(text))?.find("img"));
  ANSWERS.picture = () => ({ Err: { code: "internal", message: "The disk did not answer." } });
  see("Not yet");
  await img("Not yet");
  await pause();
  ANSWERS.picture = was;
  see("Now it does");
  const second = await img("Now it does");
  await until(() => second.src?.startsWith("data:image/png;base64,"));
  assert.equal(asked("picture").filter(({ id }) => id === "cd").length, 2);
});

test("a draft with the line ends of Windows is written into the field once", async () => {
  push({ draft: { place: { thread: 7 }, prompt: { text: "a\r\nb", pictures: [] } } });
  await until(() => $("text").value === "a\nb");
  const { sets } = $("text");
  for (let i = 0; i < 5; i++) {
    push({ thread: { ...threads[6], title: `Title ${i}` } });
    await until(() => $("title").textContent === `Title ${i}`);
  }
  assert.equal($("text").sets, sets);
  push({ draft: { place: { thread: 7 }, prompt: { text: "", pictures: [] } } });
  await until(() => $("text").value === "");
});

test("a change shows where it is in the file only when somebody said so", () => {
  const lines = diff("a.rs to b.rs\n@@\n-one\n+two\n@@ -7 +7 @@\n\n same").map(({ className, textContent }) => [className, textContent]);
  assert.deepEqual(lines, [["", "a.rs to b.rs"], ["hunk", "\u2026"], ["del", "-one"], ["add", "+two"], ["hunk", "@@ -7 +7 @@"], ["", "\n"], ["", " same"]]);
});

test("an answer of any number of blocks is drawn", () => {
  const el = document.createElement("div");
  markdown(el, "#\n".repeat(200_000));
  assert.equal(el.childNodes.length, 200_000);
});

test("a kind that the page does not know is a quiet line, and all around it stays", async () => {
  const id = 2900;
  change({
    turns: [{ id, account: 1, by_agent: false, at: 1, end: { at: 5001, outcome: { put_aside: {} } } }],
    items: [
      item(id + 1, id, { image_made: { id: "x" } }),
      item(id + 2, id, "pause"),
      item(id + 3, id, { notice: { effort_changed: { from: "low" } } }),
      item(id + 4, id, { notice: "resting" }),
      item(id + 5, id, tool("Fly", "rocket")),
      item(id + 6, id, { text: "The rest" }),
    ],
    live: { ...live, asks: [{ id: 9013, ask: { plan: { text: "x" } } }], activity: "dreaming" },
  });
  const lines = ["image made", "pause", "effort changed", "resting"].map((what) => `Not shown on the phone: ${what}`);
  await until(() => $("rows").find("div.answer", "The rest"));
  for (const line of lines) assert.equal($("rows").find("small.divider", line).textContent, line);
  assert($("rows").find("button.call", "Ended after 5.0s") && !$("rows").find("button.call", "Thinking"));
  assert.match($("ask").textContent, /Not shown on the phone: plan.*Answer it on the computer/);
  assert(!$("ask").find("button"));
  assert(!$("rows").textContent.includes("undefined"));
  change({ live });
  await until(() => !$("ask").children.length);
});

test("only a turn that an account ran names one", async () => {
  const id = 2920;
  const turn = (id, account) => ({ id, account, by_agent: false, at: 0, end: { at: 5000, outcome: "completed" } });
  push({ account: { ...account, id: 2, name: "client" } });
  change({ turns: [turn(id, null), turn(id + 5, 1)], items: [item(id + 1, id, { text: "Before" }), item(id + 6, id + 5, { text: "After" })] });
  await until(() => $("rows").find("div.answer", "After"));
  const lines = $("rows").children.map(({ textContent }) => textContent);
  const below = (text) => lines[lines.indexOf(text) + 1].split(", ")[1];
  assert.deepEqual([below("Before"), below("After")], [undefined, "personal"]);
});

test("an unknown time leaves no date or separator before the account", async () => {
  const id = 2940;
  change({ turns: [{ id, account: 1, by_agent: false, at: 0, end: { at: 0, outcome: "completed" } }],
    items: [item(id + 1, id, tool("Untimed"), { at: 0, ended: 5000 }), item(id + 2, id, { text: "No clock" })] });
  await until(() => $("rows").find("div.answer", "No clock"));
  const lines = $("rows").children.map(({ textContent }) => textContent);
  assert.equal(lines[lines.indexOf("No clock") + 1], "personal");
  assert.match(lines[lines.indexOf("No clock") - 1], /^Worked(?! for)/);
});

test("a message goes out once, and is here until then", async () => {
  assert($("send").disabled, "there is nothing to send");
  $("text").enter("Hello\nyou");
  await until(() => !$("send").disabled);
  mute = true;
  $("write").onsubmit({ preventDefault() {} });
  assert.equal($("text").value, "Hello\nyou");
  await until(() => $("text").value === "" && $("rows").find("div.message", "On its way"));
  const [first] = asked("send");
  assert.match(first.request, /^[\da-f]{8}-[\da-f]{4}-4[\da-f]{3}-[89ab][\da-f]{3}-[\da-f]{12}$/);
  assert.deepEqual(first.prompt, { text: "Hello\nyou", pictures: [] });
  sockets.at(-1).onclose();
  await until(() => !$("offline").hidden);
  mute = false;
  await until(() => $("offline").hidden && asked("send").length === 2);
  assert.deepEqual(asked("send")[1], first);
  await until(() => !$("rows").find("div.message", "On its way"));
  assert.deepEqual(Object.keys(localStorage), ["secret"]);
});

test("reconnecting hides replies and the suggestion until the draft arrives", async () => {
  const chips = $("chips");
  const row = { ...threads[6], state: "idle", suggestion: { turn: 41, text: "Run tests" } };
  ANSWERS.quick_replies = () => ({ quick_replies: [{ norm: "go", text: "Go!" }] });
  change({ live });
  push({ thread: row });
  push("quick_replies_changed");
  await until(() => chips.children.length === 2);
  const [suggestion, reply] = chips.children;
  const before = asked("send").length;
  held.draft = [];
  sockets.at(-1).onclose();
  await until(() => held.draft.length && $("offline").hidden);
  change({ live });
  push({ thread: { ...row, title: "Reconnected" } });
  await until(() => $("title").textContent === "Reconnected");
  assert.equal(chips.children.length, 0);
  assert.equal($("text").placeholder, "Message Claude");
  suggestion.click();
  reply.click();
  assert.equal($("text").value, "");
  assert.equal(asked("send").length, before);
  held.draft[0]();
  delete held.draft;
  await until(() => chips.children.length === 2);
  delete ANSWERS.quick_replies;
  push({ thread: threads[6] });
  await until(() => !chips.children.length);
});

test("only the newest reply list is shown alongside a suggestion with the same number", async () => {
  const chips = $("chips");
  push({ thread: { ...threads[6], state: "idle", suggestion: { turn: 42, text: "Run tests" } } });
  held.quick_replies = [];
  for (const [i, text] of ["Old", "42"].entries()) {
    ANSWERS.quick_replies = () => ({ quick_replies: [{ norm: text, text }] });
    push("quick_replies_changed");
    await until(() => held.quick_replies.length === i + 1);
  }
  held.quick_replies[1]();
  await until(() => chips.children[1]?.textContent === "42");
  held.quick_replies[0]();
  delete held.quick_replies;
  await pause();
  assert.deepEqual(chips.children.map((el) => [el.key, el.textContent]), [["s:42", "Run tests"], ["r:42", "42"]]);
  delete ANSWERS.quick_replies;
  push({ thread: threads[6] });
  await until(() => !chips.children.length);
});

test("chips stay hidden while the microphone listens and the daemon transcribes", async () => {
  const chips = $("chips");
  const mic = $("mic");
  const before = asked("send").length;
  ANSWERS.quick_replies = () => ({ quick_replies: [{ norm: "go", text: "Go!" }] });
  push({ thread: { ...threads[6], state: "idle", suggestion: { turn: 43, text: "Run tests" } } });
  push("quick_replies_changed");
  await until(() => chips.children.length === 2 && chips.children[1].textContent === "Go!");
  const reply = chips.children[1];
  held.write_down = [];
  mic.click();
  await until(() => mic.ariaPressed === "true");
  assert.equal(chips.children.length, 0);
  assert.equal($("text").placeholder, "Message Claude");
  reply.click();
  await pause();
  assert.equal(asked("send").length, before);
  assert.equal(held.write_down.length, 0);
  mic.click();
  await until(() => held.write_down.length && $("voice").textContent.includes("Writing it down"));
  assert.equal(chips.children.length, 0);
  $("voice").find("button", "Cancel").click();
  held.write_down[0]();
  delete held.write_down;
  await until(() => chips.children.length === 2);
  delete ANSWERS.quick_replies;
  push({ thread: threads[6] });
  await until(() => !chips.children.length);
});

test("a suggestion fills the draft and a learned reply goes straight to the send queue", async () => {
  assert.deepEqual(asked("quick_replies").at(-1), { project: 1 });
  ANSWERS.quick_replies = () => ({ quick_replies: [{ norm: "go", text: "Go!", pinned: true }] });
  const row = { ...threads[6], state: "idle", suggestion: { turn: 2190, text: "Run the tests" } };
  change({ live });
  push({ thread: row });
  push("quick_replies_changed");
  const chips = $("chips");
  const field = $("text");
  field.focus = () => {};
  await until(() => chips.children.length === 2);
  assert.equal(field.placeholder, row.suggestion.text);
  const before = asked("send").length;
  chips.children[0].click();
  await until(() => !chips.children.length);
  assert.equal(field.value, row.suggestion.text);
  assert.equal(asked("send").length, before);
  field.enter("");
  await until(() => chips.children.length === 2);
  field.onkeydown({ key: "Escape", preventDefault() {} });
  await until(() => chips.children.length === 1);
  assert.equal(field.placeholder, "Message Claude");
  push({ off: ["quick_replies"] });
  await until(() => !chips.children.length);
  push({ off: ["next_prompt"] });
  push({ thread: { ...row, suggestion: { turn: 2191, text: "Go on" } } });
  await until(() => chips.children.length === 1);
  assert.equal(chips.children[0].textContent, "Go!");
  chips.children[0].click();
  assert.equal(asked("send").length, before + 1);
  assert.deepEqual(asked("send").at(-1).prompt, { text: "Go!", pictures: [] });
  push({ thread: threads[6] });
  push({ off: [] });
  delete ANSWERS.quick_replies;
  await until(() => !chips.children.length);
});

test("hostile text stays text", async () => {
  const text = '<img src=x onerror="alert(1)"> <script>alert(1)</script> [a](javascript:alert(1)) [b](data:text/html,x) [bank.example](https://evil.example/) ![p](https://evil.example/p.png)';
  change({ items: [item(3010, 3000, { text }), item(3011, 3000, tool(text)), item(3012, null, { user: { text, pictures: [] } })] });
  const answer = await until(() => $("rows").find("div.answer", "onerror"));
  const names = [...answer.all()].map((el) => el.name);
  assert(!names.includes("img") && !names.includes("script"));
  const links = [...$("rows").all()].filter((el) => el.name === "a");
  assert(links.length > 0 && links.every((a) => a.href.startsWith("https://evil.example/") && a.rel === "noreferrer" && a.target === "_blank"));
  assert.match(answer.textContent, /bank\.example evil\.example/);
});

test("what came before loads also when all of it fits on the screen", async () => {
  const [before, was] = [asked("older").length, transcript];
  transcript = { page: { turns: [], items: [item(2999, null, { text: "Alone" })], more: 2999 }, live };
  $("back").click();
  $("threads").children.at(-1).click();
  await until(() => $("rows").children.length > 40 && $("rows").find("div.answer", "Alone"));
  assert(asked("older").length > before);
  assert.equal($("talk").scrollTop, $("talk").scrollHeight - 500);
  transcript = was;
  $("back").click();
  $("threads").children[0].click();
  await until(() => $("rows").find("div.message", "Message 2190"));
});

test("a thread that is opened again while older turns are on their way still loads them", async () => {
  mute = "older";
  const [before, opened] = [asked("older").length, asked("open").length];
  $("talk").scrollTop = 0;
  $("talk").onscroll();
  await until(() => asked("older").length > before);
  const rows = $("rows").children.length;
  push({ append: { thread: 7, item: 2193, at: 1, text: "x" } });
  await until(() => $("rows").children.length > rows);
  assert.equal(asked("open").length, opened + 1);
  $("end").click();
  $("talk").onscroll();
});

test("the end of a turn is seen by who has it in front of them", async () => {
  change({ turns: [{ id: 3000, account: 1, by_agent: false, at: 0, end: { at: 1000, outcome: "completed" } }] });
  push({ thread: { ...threads[6], state: "idle", unseen: true } });
  await until(() => asked("seen").some(({ turn }) => turn === 3000));
  assert.deepEqual(asked("seen").at(-1), { thread: 7, turn: 3000 });
});

test("the end of a turn that a window saw first is seen here too, and that is said once", async () => {
  const said = () => asked("seen").filter(({ turn }) => turn === 3001);
  change({ turns: [{ id: 3001, account: 1, by_agent: false, at: 0, end: { at: 1000, outcome: "completed" } }] });
  push({ thread: { ...threads[6], state: "idle", unseen: false } });
  await until(() => said().length);
  push({ thread: { ...threads[6], state: "idle", unseen: false, since: 1 } });
  await new Promise((done) => setTimeout(done, 1200));
  assert.equal(said().length, 1);
});

test("the page makes room for the keyboard and none for two fingers", () => {
  const view = (more) => {
    Object.assign(visualViewport, more);
    visualViewport.onresize();
    return [document.body.style.height, document.body.style.top];
  };
  assert.deepEqual(view({ height: 400, offsetTop: 30, scale: 1 }), ["400px", "30px"]);
  assert.deepEqual(view({ height: 200, offsetTop: 90, scale: 2 }), ["400px", "30px"]);
  Object.assign(visualViewport, { height: 700, offsetTop: 10, scale: 1 });
  document.hidden = false;
  document.onvisibilitychange();
  assert.deepEqual([document.body.style.height, document.body.style.top], ["700px", "10px"]);
  assert.deepEqual(view({ height: 800, offsetTop: 0, scale: 1 }), ["800px", "0px"]);
});

test("the worker is registered with what the policy gives", () => {
  assert.deepEqual(policies, ["worker"]);
  assert.deepEqual(registered, [{ trusted: true, url: "/sw.js" }]);
  assert.equal($("bell").hidden, true);
});

test("the socket address follows the scheme", async () => {
  assert.equal(sockets[0].url, "wss://desk.tail1234.ts.net:7447/talk");
  const was = location.origin;
  location.origin = "http://127.0.0.1:8080";
  const before = sockets.length;
  sockets.at(-1).onclose();
  await until(() => sockets.length > before && sockets.at(-1).readyState === 1);
  assert.equal(sockets.at(-1).url, "ws://127.0.0.1:8080/talk");
  location.origin = was;
});

test("the install button comes with the event, asks once and goes", () => {
  assert.equal($("install").hidden, true);
  const make = () => ({ prevented: false, prompted: 0, preventDefault() { this.prevented = true; }, prompt() { this.prompted++; } });
  const first = make();
  window.onbeforeinstallprompt(first);
  assert.equal(first.prevented, true);
  assert.equal($("install").hidden, false);
  $("install").click();
  assert.equal($("install").hidden, true);
  assert.equal(first.prompted, 1);
  $("install").click();
  assert.equal(first.prompted, 1);
  const second = make();
  window.onbeforeinstallprompt(second);
  assert.equal($("install").hidden, false);
  $("install").click();
  assert.equal(second.prompted, 1);
  assert.equal($("install").hidden, true);
  const third = make();
  window.onbeforeinstallprompt(third);
  assert.equal($("install").hidden, false);
  window.onappinstalled();
  assert.equal($("install").hidden, true);
  $("install").click();
  assert.equal(third.prompted, 0);
});

test("the way back, and a new version", async () => {
  $("back").click();
  assert(!$("list").hidden);
  assert.deepEqual(asked("close").at(-1), { thread: 7 });
  push({ welcome: { proto: 4, build: "b2" } });
  await until(() => location.reloads === 1);
});

test("who has only the cookie pairs again", async () => {
  assert.deepEqual(hello, { proto: 4, build: "b1", secret: "s1" });
  const lose = async (code) => {
    const all = sockets.length;
    sockets.at(-1).onclose({ code });
    await until(() => sockets.length > all && sockets.at(-1).readyState === 1);
  };
  mute = true;
  // What another tab got meanwhile counts.
  localStorage.setItem("secret", "s2");
  await lose(1006);
  assert.equal(hello.secret, "s2");
  assert.deepEqual(location.went, []);
  // This one ends before the daemon said anything.
  await lose(1006);
  assert.deepEqual([location.went, localStorage.getItem("secret")], [[], "s2"]);
  await lose(4001);
  assert.deepEqual([location.went, localStorage.getItem("secret")], [["/pair"], null]);
});

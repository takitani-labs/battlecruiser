// The page in a stand-in for a browser, with a daemon that says what a test wants.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { show, until } from "../../../bc-e2e/tests/phone/browser.mjs";

const page = "../../../bc-daemon/src/phone/page";
const html = readFileSync(new URL(`${page}/app.html`, import.meta.url), "utf8");

const account = { id: 1, name: "personal", agent: "Claude", models: [] };
const project = { id: 1, name: "importer", path: "/home/me/importer", config: null };
const threads = Array.from({ length: 5000 }, (_, i) => ({
  id: i + 1, project: 1, title: `Thread ${i + 1}`, state: "idle", since: 0, returned: i, unseen: false, config: { account: 1 },
}));
Object.assign(threads[6], { title: "Fix the importer", state: "question", unseen: false });

const live = { activity: "resting", pending: [], asks: [], background: [] };
const item = (id, turn, content, more) => ({ id, turn, at: id * 1000, ended: id * 1000, status: "done", parts: [], content, ...more });
const tool = (label, kind = "command") => ({ tool: { name: "Bash", kind, label, detail: "ls", note: "", changed: null } });
const turns = (from, count) => {
  const page = { turns: [], items: [], more: from > 1000 };
  for (let id = from; id < from + count * 10; id += 10) {
    page.turns.push({ id, account: 1, by_agent: false, at: id * 1000, end: { at: id * 1000 + 5000, outcome: "completed" } });
    page.items.push(item(id + 1, id, { user: { text: `Message ${id}`, pictures: [] } }), item(id + 2, id, tool("Look")), item(id + 3, id, { text: `Answer **${id}**` }));
  }
  return page;
};

// What the daemon was asked, and what it says.
const calls = [];
const sockets = [];
let drafts = { text: "", pictures: [] };
let transcript = { page: turns(2000, 20), live };
let mute = false;
const ANSWERS = {
  watch: () => ({ shell: { accounts: [account], projects: [project], threads } }),
  open: () => ({ opened: structuredClone(transcript) }),
  older: ({ before }) => ({ older: turns(before - 200, 20) }),
  draft: () => ({ draft: drafts }),
  body: () => ({ body: Array.from({ length: 500 }, (_, i) => `line ${i}`).join("\n") }),
  picture: () => ({ data: btoa("\x89PNG....") }),
};
class Socket {
  readyState = 0;
  constructor() {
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
    const { hello, call } = JSON.parse(text);
    if (hello) return this.hear({ welcome: { proto: hello.proto, build: hello.build } });
    const [what, value] = typeof call.call === "string" ? [call.call] : Object.entries(call.call)[0];
    calls.push([what, value]);
    // The name of a call: only the next one of these stays without an answer.
    if (mute === what) mute = false;
    else if (!mute) this.hear({ reply: { id: call.id, result: { Ok: ANSWERS[what]?.(value) ?? "done" } } });
  }
  close() {
    this.readyState = 3;
  }
}
const asked = (what) => calls.filter(([name]) => name === what).map(([, value]) => value);
const push = (message) => sockets.at(-1).hear(message);
const change = (more) => push({ change: { thread: 7, turns: [], items: [], removed: [], live: null, ...more } });

const location = { hash: "", host: "100.64.0.1:7447", reloads: 0, reload() { this.reloads++; } };
const document = show(html.replaceAll("{build}", "b1").replace("{proto}", "4"), { location, WebSocket: Socket, fetch: async () => ({ status: 200 }) });
const $ = (id) => document.getElementById(id);
await import(`${page}/app.js`);
// What appears under a finger is not chosen by it, so a clock that a test moves tells how long a card is there.
let clock = 0;
performance.now = () => clock;

test("the list has what needs the person first, and says how much more there is", async () => {
  await until(() => $("threads").children.length);
  assert.equal($("offline").hidden, true);
  const [first, second] = $("threads").children;
  assert.match(first.textContent, /Fix the importer.*Question.*importerpersonal/);
  assert.match(second.textContent, /Thread 5000/);
  assert.equal($("rest").textContent, "4,940 more");
  $("filter").enter("Thread 49");
  const some = threads.filter(({ title }) => title.includes("49")).length;
  assert.equal($("rest").textContent, `${some - 60} more`);
  $("filter").enter("nothing such");
  assert.equal($("rest").textContent, "No thread matches.");
  $("filter").enter("");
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
  await press("button", "Allow");
  assert.equal(asked("answer").at(-1).answer, "allow");
  change({ live: { ...live, asks: [{ id: 9003, ask: { questions: [] } }] } });
  await press("button", "Don't answer");
  assert.equal(asked("answer").at(-1).answer, "deny");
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

test("a call opens into its body, with the end of what a program printed", async () => {
  const part = { format: "output", bytes: 5000, total: 9000, file: null };
  change({ items: [item(3004, 3000, tool("Test it"), { parts: [part] })] });
  (await until(() => $("rows").find("button.call", "Test it"))).click();
  const body = await until(() => $("rows").find("div.body", "line 499"));
  assert(!body.textContent.includes("line 459\n"));
  assert.match(body.textContent, /Cut here: 5 KB of 9 KB are kept./);
  body.find("button.more", "Show 460 lines more").click();
  assert.match(body.textContent, /line 100\n/);
});

test("pictures come from the daemon", async () => {
  const picture = { id: "ab", width: 100, height: 50, bytes: 2000 };
  change({ items: [item(3005, null, { user: { text: "See", pictures: [picture] } })] });
  const img = await until(() => $("rows").find("img"));
  await until(() => img.src?.startsWith("data:image/png;base64,"));
  $("rows").find("button.picture").click();
  await until(() => $("large").open && $("large").find("img"));
  assert.deepEqual(asked("picture"), [{ id: "ab", small: true }, { id: "ab", small: false }]);
});

test("a message goes out once, and is here until then", async () => {
  $("text").enter("Hello\nyou");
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
  assert.equal(localStorage.getItem("waiting"), null);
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
  transcript = { page: { turns: [], items: [item(2999, null, { text: "Alone" })], more: true }, live };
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
  await until(() => asked("seen").length);
  assert.deepEqual(asked("seen"), [{ thread: 7, turn: 3000 }]);
});

test("the page makes room for the keyboard and none for two fingers", () => {
  const view = (more) => {
    Object.assign(visualViewport, more);
    visualViewport.onresize();
    return [document.body.style.height, document.body.style.top];
  };
  assert.deepEqual(view({ height: 400, offsetTop: 30, scale: 1 }), ["400px", "30px"]);
  assert.deepEqual(view({ height: 200, offsetTop: 90, scale: 2 }), ["400px", "30px"]);
  assert.deepEqual(view({ height: 800, offsetTop: 0, scale: 1 }), ["800px", "0px"]);
});

test("the way back, and a new version", async () => {
  $("back").click();
  assert(!$("list").hidden);
  assert.deepEqual(asked("close").at(-1), { thread: 7 });
  push({ welcome: { proto: 4, build: "b2" } });
  await until(() => location.reloads === 1);
});

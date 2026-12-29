// The page itself against the real daemon, in a stand-in for a browser: `node page.mjs ORIGIN CODE UNTRANSLATED`. It
// pairs, answers, dictates words that nobody translates for the reason in UNTRANSLATED, and sends two messages over a line
// that breaks at the worst moments. It says "sent", sends one more between the lines that it hears, and ends when it is
// thrown out.

import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { createInterface } from "node:readline";
import vm from "node:vm";
import { show, until } from "./browser.mjs";

const [origin, code, untranslated] = process.argv.slice(2);
const { host } = new URL(origin);

// What a browser does about cookies and origins.
let cookie = "";
const web = globalThis.fetch;
const get = async (path, { method = "GET", body } = {}) => {
  const answer = await web(new URL(path, origin), { method, body, headers: { Cookie: cookie, ...(method === "POST" && { Origin: origin }) } });
  cookie = answer.headers.get("set-cookie")?.split(";")[0] ?? cookie;
  return answer;
};

// Node loads no modules over HTTP, so the files of a page are put into a folder.
const folder = mkdtempSync(join(tmpdir(), "phone-page-"));
process.on("exit", () => rmSync(folder, { recursive: true }));
async function files(html) {
  const queue = [...html.matchAll(/(?:href|src)="(\/[^"]+)"/g)].map(([, path]) => path);
  for (const path of queue) {
    const answer = await get(path);
    assert.equal(answer.status, 200, path);
    const text = await answer.text();
    const to = join(folder, path);
    mkdirSync(dirname(to), { recursive: true });
    writeFileSync(to, text);
    for (const [, name] of path.endsWith(".js") ? text.matchAll(/from "\.\/([^"]+)"/g) : [])
      if (!queue.includes(join(dirname(path), name))) queue.push(join(dirname(path), name));
  }
  writeFileSync(join(folder, "package.json"), '{"type":"module"}');
  return join(folder, queue.find((path) => path.endsWith(".js") && html.includes(`src="${path}"`)));
}

// A line that can break as a message leaves: before the daemon has it, or before the answer comes.
let cut = "";
class Line extends WebSocket {
  constructor(address) {
    super(address, { headers: { Cookie: cookie, Origin: origin } });
  }
  send(text) {
    if (!cut || !text.includes('"send"')) return super.send(text);
    if (cut === "after") super.send(text);
    cut = "";
    this.onmessage = null;
    super.close();
  }
}

const location = { origin, host, hash: `#${code}`, went: [], replace: (to) => location.went.push(to) };
const strange = await get("/");
assert.equal(strange.status, 401);
const pairing = await strange.text();
show(pairing, { location, fetch: get });
// It was paired before, and only the cookie is gone.
localStorage.setItem("secret", "from before");
await import(await files(pairing));
await until(() => location.went.length);
assert.deepEqual(location.went, ["/"]);
assert.equal(location.hash, "", "the code does not stay in the address");
const { localStorage: kept } = globalThis;
assert.match(kept.getItem("secret"), /^[\da-f]{64}$/);
assert(!cookie.includes(kept.getItem("secret")));

const inside = await get("/");
assert.equal(inside.status, 200);
const html = await inside.text();
// A microphone that hears a hundred samples.
class MediaRecorder {
  state = "inactive";
  start() {
    this.state = "recording";
  }
  stop() {
    this.state = "inactive";
    this.ondataavailable({ data: "sound" });
    this.onstop();
  }
}
class OfflineAudioContext {
  async decodeAudioData() {
    return { numberOfChannels: 1, getChannelData: () => new Float32Array(100).fill(0.5) };
  }
}
const mediaDevices = { getUserMedia: async () => ({ getTracks: () => [] }) };
Object.defineProperty(navigator, "mediaDevices", { value: mediaDevices });
const document = show(html, { location, fetch: get, WebSocket: Line, localStorage: kept, MediaRecorder, OfflineAudioContext });
const $ = (id) => document.getElementById(id);
await import(await files(html));

// Run the served service worker through a navigation, a push and a notification tap.
const workerReply = await get("/sw.js");
assert.equal(workerReply.status, 200);
const listeners = new Map();
const shown = [];
const opened = [];
const worker = {
  addEventListener: (name, fn) => listeners.set(name, fn),
  skipWaiting: () => Promise.resolve(),
  registration: {
    showNotification: (title, options) => {
      shown.push({ title, options });
      return Promise.resolve();
    },
  },
  clients: {
    claim: () => Promise.resolve(),
    matchAll: () => Promise.resolve([]),
    openWindow: (url) => {
      opened.push(url);
      return Promise.resolve({ ok: true });
    },
  },
  fetch: (request) => get(request.url),
  Response,
  MessageChannel,
  setTimeout,
  clearTimeout,
};
worker.self = worker;
vm.runInNewContext(await workerReply.text(), worker);
let navigated;
listeners.get("fetch")({
  request: { mode: "navigate", url: "/" },
  respondWith(promise) {
    navigated = promise;
  },
});
const pageReply = await navigated;
assert.equal(pageReply.status, 200);
assert.match(await pageReply.text(), /id="threads"/);
let pushed;
listeners.get("push")({
  data: { json: () => ({ thread: 1, title: "Question", text: "Done", at: 1000, quiet: false }) },
  waitUntil(promise) {
    pushed = promise;
  },
});
await pushed;
assert.equal(shown.length, 1);
assert.equal(shown[0].title, "Question");
assert.equal(shown[0].options.body, "Done");
assert.equal(shown[0].options.tag, "thread-1");
assert.equal(shown[0].options.icon, "/icon-192.png");
assert.equal(shown[0].options.badge, "/badge.png");
const tapped = { data: { thread: 1 }, closed: false, close() { this.closed = true; } };
let clicked;
listeners.get("notificationclick")({
  notification: tapped,
  waitUntil(promise) {
    clicked = promise;
  },
});
await clicked;
assert.deepEqual(opened, ["/#1"]);
assert.equal(tapped.closed, true);

const thread = await until(() => $("threads").children[0]);
assert.match(thread.textContent, /Question/);
thread.click();
const choice = await until(() => $("ask").find("button.choice", "Postgres"));
let clock = performance.now();
performance.now = () => (clock += 1000);
choice.click();
await until(() => $("rows").find("div.answer", "olá"));
assert(!$("ask").children.length);

$("mic").click();
await until(() => $("mic").ariaPressed === "true");
$("mic").click();
await until(() => $("text").value);
assert.equal($("text").value, "244 bytes ");
assert.equal($("why").textContent, `Not translated. ${untranslated}`);
$("text").enter("");
await until(() => !$("why").textContent);

for (const [when, text] of [["before", "from the phone"], ["after", "once more"]]) {
  $("text").enter(text);
  cut = when;
  $("write").onsubmit({ preventDefault() {} });
  await until(() => $("rows").find("div.message", "On its way"), `${when}: on its way`);
  const once = () => {
    assert.equal([...$("rows").children].filter((row) => row.textContent.includes(text)).length, 1, when);
    return true;
  };
  await until(() => once() && !$("offline").hidden, `${when}: offline`);
  await until(() => once() && $("offline").hidden && !$("rows").find("div.message", "On its way"), `${when}: there`);
  assert.equal($("text").value, "");
}
await until(() => $("rows").find("strong", "mundo"));
await until(() => !$("status").children.length);
console.log("sent");

const lines = createInterface({ input: process.stdin })[Symbol.asyncIterator]();
await lines.next();
document.hidden = true;
$("text").enter("drop the table");
cut = "after";
$("write").onsubmit({ preventDefault() {} });
await until(() => !cut);
await lines.next();
document.hidden = false;
document.onvisibilitychange();
await until(() => $("text").value === "drop the table");
assert.equal($("why").textContent, "This message was taken back.");
assert(!$("rows").textContent.includes("drop the table"));
console.log("it is here again");

await until(() => location.went.length === 2);
assert.deepEqual(location.went, ["/", "/pair#1"]);
process.exit();

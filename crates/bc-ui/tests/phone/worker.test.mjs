// The service worker in Node: leaves everything but navigations alone, passes on what the network says, and answers
// with its own page when the network fails or is silent for 8 s.

import assert from "node:assert/strict";
import { test } from "node:test";
import vm from "node:vm";
import { show } from "../../../bc-e2e/tests/phone/browser.mjs";

const listeners = new Map();
let skipped = 0;
let claimed = 0;
let fetched = [];
let answer = async () => new Response("ok", { status: 200 });
let shown = [];
let allClients = [];
let openWindowImpl = async () => null;
const callLog = [];

globalThis.self = {
  addEventListener(name, fn) {
    listeners.set(name, fn);
  },
  skipWaiting() {
    skipped++;
    return Promise.resolve();
  },
  registration: {
    showNotification(title, options) {
      shown.push({ title, options });
      return Promise.resolve();
    },
  },
  clients: {
    claim() {
      claimed++;
      return Promise.resolve();
    },
    matchAll(opts) {
      callLog.push(["matchAll", opts]);
      return Promise.resolve(allClients);
    },
    openWindow(url) {
      callLog.push(["openWindow", url]);
      return openWindowImpl(url);
    },
  },
};
globalThis.fetch = (request) => {
  fetched.push(request);
  return answer(request);
};

await import("../../../bc-daemon/src/phone/page/sw.js");

function dispatch(request) {
  let response = null;
  listeners.get("fetch")({
    request,
    respondWith(promise) {
      response = promise;
    },
  });
  return response;
}

test("takes over at once", () => {
  let waited = null;
  listeners.get("install")({});
  listeners.get("activate")({ waitUntil(p) { waited = p; } });
  assert.equal(skipped, 1);
  assert.equal(claimed, 1);
  assert.notEqual(waited, null);
});

test("leaves everything but navigations alone", () => {
  fetched = [];
  for (const mode of ["cors", "same-origin", "no-cors"]) {
    const response = dispatch({ mode, url: "https://desk.tail1234.ts.net:7447/b1/app.js" });
    assert.equal(response, null, mode);
  }
  assert.equal(fetched.length, 0);
});

test("passes on what the network says, including 401", async () => {
  for (const status of [200, 401]) {
    const expected = new Response(`body ${status}`, { status });
    answer = async () => expected;
    const request = { mode: "navigate", url: "https://desk.tail1234.ts.net:7447/" };
    const got = await dispatch(request);
    assert.equal(got, expected);
    assert.equal(got.status, status);
  }
});

test("shows its own page when the network fails", async () => {
  answer = async () => {
    throw new TypeError("offline");
  };
  const got = await dispatch({ mode: "navigate", url: "https://desk.tail1234.ts.net:7447/#7" });
  assert.equal(got.headers.get("content-type"), "text/html; charset=utf-8");
  const html = await got.text();
  assert(html.includes("There is no connection to the computer. Is Tailscale on?"));
  assert(html.includes("Try again"));
  for (const colour of ["#f8f8f8", "#08090d", "#191919", "#dde2f1", "min-height:44px", "box-sizing:border-box"]) {
    assert(html.includes(colour), colour);
  }

  // The inline script reloads on button click, when visible again, and when online, without touching the hash.
  const location = { hash: "#7", reloads: 0, reload() { this.reloads++; } };
  const serviceWorker = {};
  const document = show(html, { location, navigator: { serviceWorker } });
  const script = html.match(/<script>(.*)<\/script>/)[1];
  vm.runInThisContext(script);
  document.getElementById("go").click();
  assert.equal(location.reloads, 1);
  document.hidden = true;
  document.onvisibilitychange();
  assert.equal(location.reloads, 1);
  document.hidden = false;
  document.onvisibilitychange();
  assert.equal(location.reloads, 2);
  window.ononline();
  assert.equal(location.reloads, 3);
  assert.equal(location.hash, "#7");

  // A tap on a notification while this page is on the screen.
  serviceWorker.onmessage({ data: { showing: 9 } });
  assert.deepEqual([location.hash, location.reloads], ["#7", 3]);
  serviceWorker.onmessage({ data: { open: 9 } });
  assert.deepEqual([location.hash, location.reloads], ["#9", 4]);
  serviceWorker.onmessage({ data: { open: null } });
  assert.deepEqual([location.hash, location.reloads], ["", 5]);
});

test("shows its own page when the daemon is ending", async () => {
  answer = async () => new Response("Try again in a moment.", { status: 503 });
  const got = await dispatch({ mode: "navigate", url: "https://desk.tail1234.ts.net:7447/" });
  assert((await got.text()).includes('<button id="go"'));
});

test("shows its own page when the network is silent for 8 s", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  answer = () => new Promise(() => {});
  let done = null;
  const promise = dispatch({ mode: "navigate", url: "https://desk.tail1234.ts.net:7447/" }).then((r) => {
    done = r;
    return r;
  });
  t.mock.timers.tick(7999);
  await new Promise(setImmediate);
  assert.equal(done, null);
  t.mock.timers.tick(1);
  const got = await promise;
  assert((await got.text()).includes("There is no connection to the computer. Is Tailscale on?"));
});

async function dispatchPush(payload) {
  let promise;
  listeners.get("push")({
    data: { json: () => payload },
    waitUntil(p) {
      promise = p;
    },
  });
  await promise;
}

async function dispatchClick(notification) {
  let promise;
  listeners.get("notificationclick")({
    notification,
    waitUntil(p) {
      promise = p;
    },
  });
  await promise;
}

test("push shows loud, quiet, and first notifications with expected options", async () => {
  shown = [];
  allClients = [];

  await dispatchPush({ thread: 7, title: "Fix bug", text: "Done: fixed", at: 1000, quiet: false });
  assert.deepEqual(shown.at(-1), {
    title: "Fix bug",
    options: {
      body: "Done: fixed",
      icon: "/icon-192.png",
      badge: "/badge.png",
      timestamp: 1000,
      silent: false,
      data: { thread: 7 },
      tag: "thread-7",
      renotify: true,
    },
  });

  await dispatchPush({ thread: 7, title: "Fix bug", text: "Background: running", at: 2000, quiet: true });
  assert.deepEqual(shown.at(-1).options, {
    body: "Background: running",
    icon: "/icon-192.png",
    badge: "/badge.png",
    timestamp: 2000,
    silent: true,
    data: { thread: 7 },
    tag: "thread-7",
    renotify: false,
  });

  await dispatchPush({ thread: null, title: "Battlecruiser", text: "Notifications are on.", at: 3000, quiet: false });
  assert.deepEqual(shown.at(-1), {
    title: "Battlecruiser",
    options: {
      body: "Notifications are on.",
      icon: "/icon-192.png",
      badge: "/badge.png",
      timestamp: 3000,
      silent: false,
      data: { thread: null },
    },
  });
});

test("push is suppressed only when a visible page confirms it is showing that thread", async (t) => {
  // Visible page showing thread 7 -> nothing shown.
  shown = [];
  allClients = [
    {
      visibilityState: "visible",
      postMessage(msg, [port]) {
        assert.deepEqual(msg, { showing: 7 });
        port.postMessage(true);
      },
    },
  ];
  await dispatchPush({ thread: 7, title: "T", text: "Done", at: 1, quiet: false });
  assert.equal(shown.length, 0);

  // Hidden page -> shown without asking.
  let askedHidden = false;
  allClients = [
    {
      visibilityState: "hidden",
      postMessage() {
        askedHidden = true;
      },
    },
  ];
  await dispatchPush({ thread: 7, title: "T", text: "Done", at: 1, quiet: false });
  assert.equal(askedHidden, false);
  assert.equal(shown.length, 1);

  // Visible page showing another thread or disconnected -> answers false -> shown.
  shown = [];
  allClients = [
    {
      visibilityState: "visible",
      postMessage(_msg, [port]) {
        port.postMessage(false);
      },
    },
  ];
  await dispatchPush({ thread: 7, title: "T", text: "Done", at: 1, quiet: false });
  assert.equal(shown.length, 1);

  // Visible page that never answers -> shown after 1 s timeout.
  t.mock.timers.enable({ apis: ["setTimeout"] });
  shown = [];
  allClients = [
    {
      visibilityState: "visible",
      postMessage() {},
    },
  ];
  let finished = false;
  const waiting = dispatchPush({ thread: 7, title: "T", text: "Done", at: 1, quiet: false }).then(() => {
    finished = true;
  });
  await Promise.resolve();
  await Promise.resolve();
  t.mock.timers.tick(999);
  await Promise.resolve();
  assert.equal(finished, false);
  t.mock.timers.tick(1);
  await waiting;
  assert.equal(shown.length, 1);
  t.mock.timers.reset();
});

test("notificationclick routes to visible window, openWindow, or working fallback, closing only on success", async () => {
  const note = (thread) => ({ data: { thread }, closed: false, close() { this.closed = true; } });

  // 1) Visible window gets { open: thread } and focus, notification closes.
  const posted = [];
  let focused = 0;
  allClients = [
    { visibilityState: "hidden", postMessage() { throw new Error("hidden"); } },
    {
      visibilityState: "visible",
      postMessage(msg) { posted.push(msg); },
      focus() { focused++; return Promise.resolve(); },
    },
  ];
  callLog.length = 0;
  let n = note(7);
  await dispatchClick(n);
  assert.deepEqual(posted, [{ open: 7 }]);
  assert.equal(focused, 1);
  assert.equal(n.closed, true);
  assert(!callLog.some(([name]) => name === "openWindow"));

  // 2) No visible window -> openWindow("/#7") immediately after matchAll, closes.
  allClients = [];
  callLog.length = 0;
  openWindowImpl = async () => ({ ok: true });
  n = note(7);
  await dispatchClick(n);
  assert.deepEqual(callLog.map(([name]) => name), ["matchAll", "openWindow"]);
  assert.equal(callLog[1][1], "/#7");
  assert.equal(n.closed, true);

  // 3) No thread -> opens "/".
  callLog.length = 0;
  n = note(null);
  await dispatchClick(n);
  assert.equal(callLog[1][1], "/");
  assert.equal(n.closed, true);

  // 4) openWindow fails -> skips dead/broken leftovers, navigates and focuses the working one, closes.
  openWindowImpl = async () => { throw new Error("not allowed"); };
  const navigated = [];
  let goodFocused = 0;
  allClients = [
    { visibilityState: "hidden", navigate: async () => null },
    { visibilityState: "hidden", navigate: async () => { throw new Error("dead"); } },
    {
      visibilityState: "hidden",
      navigate: async (url) => ({
        focus: async () => { navigated.push(`bad:${url}`); throw new Error("no focus"); },
      }),
    },
    {
      visibilityState: "hidden",
      navigate: async (url) => ({
        focus: async () => { navigated.push(`good:${url}`); goodFocused++; },
      }),
    },
  ];
  n = note(9);
  await dispatchClick(n);
  assert.deepEqual(navigated, ["bad:/#9", "good:/#9"]);
  assert.equal(goodFocused, 1);
  assert.equal(n.closed, true);

  // 5) openWindow returns null and all leftovers fail -> notification stays open.
  openWindowImpl = async () => null;
  allClients = [{ visibilityState: "hidden", navigate: async () => null }];
  n = note(9);
  await dispatchClick(n);
  assert.equal(n.closed, false);
});

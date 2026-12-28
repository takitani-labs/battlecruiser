// Push notifications UI, subscription lifecycle, permission edge cases, and worker messaging in Node.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { show, until } from "../../../bc-e2e/tests/phone/browser.mjs";

const page = "../../../bc-daemon/src/phone/page";
const html = readFileSync(new URL(`${page}/app.html`, import.meta.url), "utf8");

const KEY_1 = "BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8";
const KEY_2 = "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
const ADDR_1 = { endpoint: "https://push.example/1", p256dh: KEY_2, auth: "BTBZMqHH6r4Tts7J_aSIgg" };
const ADDR_2 = { endpoint: "https://push.example/2", p256dh: KEY_2, auth: "BTBZMqHH6r4Tts7J_aSIgg" };

const account = { id: 1, name: "personal", agent: "Claude", models: [] };
const project = { id: 1, name: "importer", path: "/p", config: null };
const threads = [
	{ id: 7, project: 1, title: "Fix it", state: "idle", since: 0, returned: 10, unseen: false, config: { account: 1 } },
	{ id: 8, project: 1, title: "Other", state: "idle", since: 0, returned: 5, unseen: false, config: { account: 1 } },
];
const live = { activity: "resting", pending: [], asks: [], background: [], sessions: [] };

const calls = [];
const sockets = [];
let pushState = { key: KEY_1, wants: { asks: false, ends: false } };
let pushReadError = null;
let pushSetError = null;
let mutePushSet = false;
let holdRead = null;
let holdSet = null;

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
		const { hello, call } = JSON.parse(text);
		if (hello) return this.hear({ welcome: { proto: hello.proto, build: hello.build } });
		const [what, value] = typeof call.call === "string" ? [call.call] : Object.entries(call.call)[0];
		calls.push([what, value]);
		const reply = (result) => this.hear({ reply: { id: call.id, result } });
		if (what === "watch") return reply({ Ok: { shell: { accounts: [account], projects: [project], threads, off: [] } } });
		if (what === "open") return reply({ Ok: { opened: { page: { turns: [], items: [], more: null }, live } } });
		if (what === "draft") return reply({ Ok: { draft: { text: "", pictures: [], worktree: false } } });
		if (what === "push") {
			if (value.call === "read") {
				const finish = () =>
					reply(pushReadError ? { Err: pushReadError } : { Ok: { push: structuredClone(pushState) } });
				if (holdRead) holdRead.push(finish);
				else finish();
				return;
			}
			if (value.call?.set) {
				if (mutePushSet) return;
				const finish = () => {
					if (pushSetError) return reply({ Err: pushSetError });
					pushState.wants = { ...value.call.set.wants };
					reply({ Ok: "done" });
				};
				if (holdSet) holdSet.push(finish);
				else finish();
				return;
			}
		}
		reply({ Ok: "done" });
	}
	close() {
		this.readyState = 3;
	}
}

const trace = [];
let permission = "default";
let requestPermissionImpl = async () => {
	permission = "granted";
	return "granted";
};
let currentSub = null;
let subscribeImpl = async ({ applicationServerKey }) => {
	const sub = makeSub(ADDR_1, applicationServerKey);
	currentSub = sub;
	return sub;
};
let unsubscribeImpl = async () => {
	currentSub = null;
	return true;
};
let openNotifications = [];
let swMessageHandler = null;

function makeSub(addr, keyBytes) {
	return {
		endpoint: addr.endpoint,
		keyBytes,
		toJSON: () => ({ endpoint: addr.endpoint, keys: { p256dh: addr.p256dh, auth: addr.auth } }),
		unsubscribe: async () => {
			trace.push("unsubscribe");
			return unsubscribeImpl();
		},
	};
}

const registration = {
	pushManager: {
		async subscribe(options) {
			trace.push("subscribe");
			return subscribeImpl(options);
		},
		async getSubscription() {
			return currentSub;
		},
	},
	async getNotifications({ tag } = {}) {
		return openNotifications.filter((n) => !tag || n.tag === tag);
	},
};

const NotificationMock = {
	get permission() {
		return permission;
	},
	requestPermission() {
		// A browser asks nobody twice.
		if (permission !== "default") return Promise.resolve(permission);
		trace.push("requestPermission");
		return requestPermissionImpl();
	},
};

const navigatorMock = {
	serviceWorker: {
		register: () => Promise.resolve(registration),
		ready: Promise.resolve(registration),
		addEventListener(name, fn) {
			if (name === "message") swMessageHandler = fn;
		},
	},
};

const location = {
	origin: "https://desk.tail1234.ts.net:7447",
	host: "desk.tail1234.ts.net:7447",
	hash: "",
	reloads: 0,
	reload() {
		this.reloads++;
	},
	replace() {},
};

const document = show(html.replaceAll("{build}", "b1").replace("{proto}", "15"), {
	location,
	WebSocket: Socket,
	fetch: async () => ({ status: 200 }),
	PushManager: class {},
	Notification: NotificationMock,
	navigator: navigatorMock,
});
const $ = (id) => document.getElementById(id);
localStorage.setItem("secret", "s1");

await import(`${page}/app.js`);

async function reconnect() {
	const count = sockets.length;
	sockets.at(-1).onclose();
	await until(() => sockets.length > count && sockets.at(-1).readyState === 1);
}

const pushCalls = () => calls.filter(([name]) => name === "push").map(([, value]) => value.call);

test("bell appears once ready and daemon answered Read, and switches run permission -> subscribe -> Set in order", async () => {
	await until(() => !$("bell").hidden);
	assert.equal($("bellOff").set.hidden, false);
	assert.equal($("bell").ariaLabel, "Notifications are off");

	$("bell").click();
	assert.equal($("notify").open, true);
	assert.equal($("asks").ariaChecked, "false");
	assert.equal($("ends").ariaChecked, "false");

	// Pause permission prompt to verify synchronous call before await and disabled state while busy.
	let resolvePerm;
	let resolveSet;
	trace.length = 0;
	requestPermissionImpl = () =>
		new Promise((r) => {
			resolvePerm = r;
		});
	holdSet = [];
	const before = pushCalls().length;
	$("asks").click();
	// Synchronous before any await!
	assert.deepEqual(trace, ["requestPermission"]);
	assert.equal($("asks").disabled, true);
	assert.equal($("ends").disabled, true);
	assert.equal($("asks").ariaChecked, "false", "not confirmed yet");

	permission = "granted";
	resolvePerm("granted");
	await until(() => holdSet.length === 1);
	assert.deepEqual(trace, ["requestPermission", "subscribe"]);
	assert.equal($("asks").disabled, true);
	assert.equal($("asks").ariaChecked, "false");
	assert.equal(currentSub.keyBytes.length, 65);
	assert.equal(currentSub.keyBytes[0], 4);

	resolveSet = holdSet.pop();
	holdSet = null;
	resolveSet();
	await until(() => !$("asks").disabled);
	assert.equal($("asks").ariaChecked, "true");
	assert.equal($("ends").ariaChecked, "false");
	assert.equal($("bellOff").set.hidden, true);
	assert.equal($("bell").ariaLabel, "Notifications are on");
	assert.deepEqual(pushCalls().slice(before), [{ set: { wants: { asks: true, ends: false }, to: ADDR_1 } }]);
});

test("turning the last switch off unsubscribes and tells the daemon", async () => {
	trace.length = 0;
	const before = pushCalls().length;
	$("asks").click();
	await until(() => $("asks").ariaChecked === "false" && !$("asks").disabled);
	assert.deepEqual(trace, ["unsubscribe"]);
	assert.equal(currentSub, null);
	assert.equal($("bellOff").set.hidden, false);
	assert.equal($("bell").ariaLabel, "Notifications are off");
	assert.deepEqual(pushCalls().slice(before), [{ set: { wants: { asks: false, ends: false }, to: null } }]);
});

test("blocked notifications and failure of every step", async () => {
	const BLOCKED = "Notifications are blocked. Allow them for Battlecruiser in the settings of the phone, or for this page in those of the browser, then try again.";

	// Already denied before click.
	permission = "denied";
	trace.length = 0;
	$("asks").click();
	await until(() => $("notifyWhy").textContent === BLOCKED && !$("asks").disabled);
	assert.deepEqual(trace, []);
	assert.equal($("asks").ariaChecked, "false");

	// Prompt denied.
	permission = "default";
	requestPermissionImpl = async () => {
		permission = "denied";
		return "denied";
	};
	$("asks").click();
	await until(() => $("notifyWhy").textContent === BLOCKED && !$("asks").disabled);
	assert.equal($("asks").ariaChecked, "false");

	// Prompt dismissed ("default").
	permission = "default";
	requestPermissionImpl = async () => "default";
	$("asks").click();
	await until(() => $("notifyWhy").textContent.startsWith("The question was closed") && !$("asks").disabled);

	// Subscribe rejects.
	permission = "granted";
	const origSub = subscribeImpl;
	subscribeImpl = async () => {
		throw new Error("push service unreachable");
	};
	$("asks").click();
	await until(() => $("notifyWhy").textContent === "That did not work: push service unreachable" && !$("asks").disabled);
	assert.equal($("asks").ariaChecked, "false");
	subscribeImpl = origSub;

	// Set returns Err from daemon.
	pushSetError = { code: "internal", message: "This browser gave no address that works." };
	$("asks").click();
	await until(() => $("notifyWhy").textContent === "That did not work: This browser gave no address that works." && !$("asks").disabled);
	assert.equal($("asks").ariaChecked, "false");
	pushSetError = null;

	// Set gets no answer (socket lost while in flight).
	mutePushSet = true;
	$("asks").click();
	await until(() => $("asks").disabled);
	sockets.at(-1).onclose();
	await until(() => $("notifyWhy").textContent === "That did not work: there was no answer." && !$("asks").disabled);
	assert.equal($("asks").ariaChecked, "false");
	mutePushSet = false;
	await until(() => sockets.at(-1).readyState === 1 && !$("asks").disabled);

	// Enable cleanly, then fail unsubscribe.
	$("asks").click();
	await until(() => $("asks").ariaChecked === "true" && !$("asks").disabled);
	const origUnsub = unsubscribeImpl;
	unsubscribeImpl = async () => {
		throw new Error("cannot unsubscribe");
	};
	$("asks").click();
	await until(() => $("notifyWhy").textContent === "That did not work: cannot unsubscribe" && !$("asks").disabled);
	assert.equal($("asks").ariaChecked, "true");
	unsubscribeImpl = origUnsub;

	// Cleanly turn off.
	$("asks").click();
	await until(() => $("asks").ariaChecked === "false" && !$("asks").disabled);
});

test("InvalidStateError drops old subscription and subscribes again, and dead address heals on reconnect", async () => {
	permission = "granted";
	// Simulate an old subscription with a different key: first subscribe throws InvalidStateError.
	let first = true;
	currentSub = makeSub(ADDR_1, null);
	subscribeImpl = async ({ applicationServerKey }) => {
		if (first) {
			first = false;
			const error = new Error("different key");
			error.name = "InvalidStateError";
			throw error;
		}
		currentSub = makeSub(ADDR_2, applicationServerKey);
		return currentSub;
	};
	trace.length = 0;
	const before = pushCalls().length;
	$("ends").click();
	await until(() => $("ends").ariaChecked === "true" && !$("ends").disabled);
	assert.deepEqual(trace, ["subscribe", "unsubscribe", "subscribe"]);
	assert.deepEqual(pushCalls().slice(before), [{ set: { wants: { asks: false, ends: true }, to: ADDR_2 } }]);

	// Reconnect heals with a new key (and heals a dead address) silently via Read -> subscribe -> Set.
	pushState.key = KEY_2;
	first = true;
	const beforeHeal = pushCalls().length;
	trace.length = 0;
	await reconnect();
	await until(() => pushCalls().length >= beforeHeal + 2 && !$("asks").disabled);
	assert.deepEqual(pushCalls().slice(beforeHeal), ["read", { set: { wants: { asks: false, ends: true }, to: ADDR_2 } }]);
	assert.deepEqual(trace, ["subscribe", "unsubscribe", "subscribe"]);

	// Restore simple subscribe.
	subscribeImpl = async ({ applicationServerKey }) => {
		currentSub = makeSub(ADDR_1, applicationServerKey);
		return currentSub;
	};
});

test("an address that nobody delivers to any more is replaced, though the browser still has it", async () => {
	permission = "granted";
	pushState = { key: KEY_1, wants: { asks: false, ends: true }, lost: true };
	currentSub = makeSub(ADDR_1, null);
	const before = subscribeImpl;
	// As a browser does: what is there comes back as it is.
	subscribeImpl = async () => (currentSub ??= makeSub(ADDR_2, null));
	trace.length = 0;
	await reconnect();
	await until(() => trace.includes("subscribe") && !$("asks").disabled);
	assert.deepEqual(trace, ["unsubscribe", "subscribe"]);
	assert.deepEqual(pushCalls().at(-1), { set: { wants: { asks: false, ends: true }, to: ADDR_2 } });
	assert.equal($("bell").ariaLabel, "Notifications are on");
	pushState.lost = false;
	subscribeImpl = before;
});

test("wanted by daemon without browser permission shows crossed bell and off switches, and one click sets only that wish", async () => {
	pushState = { key: KEY_1, wants: { asks: true, ends: true } };
	permission = "default";
	await reconnect();
	await until(() => pushCalls().at(-1) === "read" && !$("asks").disabled);
	assert.equal($("bellOff").set.hidden, false);
	assert.equal($("bell").ariaLabel, "Notifications are off");

	// Opening the dialog reads permission anew and shows both switches off.
	$("bell").click();
	assert.equal($("asks").ariaChecked, "false");
	assert.equal($("ends").ariaChecked, "false");

	// Clicking the first asks permission, subscribes, and sends Set with ONLY { asks: true, ends: false }.
	trace.length = 0;
	requestPermissionImpl = async () => {
		permission = "granted";
		return "granted";
	};
	const before = pushCalls().length;
	$("asks").click();
	await until(() => $("asks").ariaChecked === "true" && !$("asks").disabled);
	assert.deepEqual(trace, ["requestPermission", "subscribe"]);
	assert.deepEqual(pushCalls().slice(before), [{ set: { wants: { asks: true, ends: false }, to: ADDR_1 } }]);
	assert.equal($("ends").ariaChecked, "false");
	assert.equal($("bellOff").set.hidden, true);
	assert.equal($("bell").ariaLabel, "Notifications are on");

	// Revoking permission in settings and returning to the page updates the bell immediately.
	permission = "denied";
	document.hidden = false;
	document.onvisibilitychange();
	assert.equal($("bellOff").set.hidden, false);
	assert.equal($("bell").ariaLabel, "Notifications are off");
	await until(() => !$("asks").disabled);
	// The browser threw the subscription away with the permission, so it takes a new one.
	permission = "granted";
	trace.length = 0;
	document.onvisibilitychange();
	await until(() => trace.length && !$("asks").disabled);
	assert.deepEqual(trace, ["subscribe"]);
	assert.deepEqual(pushCalls().at(-1), { set: { wants: { asks: true, ends: false }, to: ADDR_1 } });
	assert.equal($("bellOff").set.hidden, true);
	assert.equal($("bell").ariaLabel, "Notifications are on");
});

test("healing holds busy and Read arriving while switching does not overwrite it and resyncs afterwards", async () => {
	// 1) While healing subscribes, switches are disabled.
	permission = "granted";
	pushState = { key: KEY_1, wants: { asks: true, ends: false } };
	let releaseSub;
	subscribeImpl = () =>
		new Promise((resolve) => {
			releaseSub = () => {
				currentSub = makeSub(ADDR_1, null);
				resolve(currentSub);
			};
		});
	await reconnect();
	await until(() => releaseSub && $("asks").disabled && $("ends").disabled);
	releaseSub();
	await until(() => !$("asks").disabled);
	subscribeImpl = async () => {
		currentSub = makeSub(ADDR_1, null);
		return currentSub;
	};

	// 2) Nothing can be pressed while the page reads.
	holdRead = [];
	await reconnect();
	await until(() => holdRead.length === 1);
	assert.equal($("asks").disabled, true);
	const finishRead = holdRead.pop();
	holdRead = null;
	finishRead();
	await until(() => !$("asks").disabled);

	// 3) What is due while a switch works comes afterwards, and once.
	holdSet = [];
	const before = pushCalls().length;
	$("asks").click();
	await until(() => holdSet.length === 1);
	document.onvisibilitychange();
	document.onvisibilitychange();
	await new Promise((r) => setTimeout(r, 20));
	assert.equal($("asks").disabled, true);
	assert.deepEqual(pushCalls().slice(before), [{ set: { wants: { asks: false, ends: false }, to: null } }]);
	const finishSet = holdSet.pop();
	holdSet = null;
	finishSet();
	await until(() => pushCalls().length === before + 2 && !$("asks").disabled);
	assert.equal(pushCalls().at(-1), "read");
	assert.equal($("asks").ariaChecked, "false");

	// 4) A browser that cannot subscribe any more shows it.
	pushState = { key: KEY_1, wants: { asks: true, ends: false } };
	const works = subscribeImpl;
	subscribeImpl = async () => {
		throw new Error("push service unreachable");
	};
	await reconnect();
	await until(() => $("notifyWhy").textContent === "That did not work: push service unreachable" && !$("asks").disabled);
	assert.equal($("bell").hidden, false);
	assert.equal($("bell").ariaLabel, "Notifications are off");
	assert.equal($("asks").ariaChecked, "false");
	subscribeImpl = works;
	await reconnect();
	await until(() => $("bell").ariaLabel === "Notifications are on" && !$("asks").disabled);
	assert.equal($("notifyWhy").textContent, "");

	// 5) No answer hides nothing.
	holdRead = [];
	await reconnect();
	await until(() => holdRead.length === 1);
	holdRead = null;
	await reconnect();
	await until(() => !$("asks").disabled);
	assert.equal($("bell").hidden, false);
	$("notifyDone").click();
	assert.equal($("notify").open, false);
});

test("opening a thread and returning to it closes its notifications, and page answers worker showing/open", async () => {
	const makeNote = (tag) => ({ tag, closed: false, close() { this.closed = true; } });
	const n7a = makeNote("thread-7");
	const n7b = makeNote("thread-7");
	const n8 = makeNote("thread-8");
	openNotifications = [n7a, n7b, n8];

	// On the list: showing(7) is false.
	const askShowing = (thread) => {
		let replied;
		swMessageHandler({ data: { showing: thread }, ports: [{ postMessage: (v) => (replied = v) }] });
		return replied;
	};
	assert.equal(askShowing(7), false);

	// Worker asks page to open thread 7 while dialogs are open -> closes them, navigates there and closes thread-7 notifications only.
	$("large").showModal();
	$("notify").showModal();
	swMessageHandler({ data: { open: 7 } });
	await until(() => location.hash === "#7" && n7a.closed && n7b.closed);
	assert.equal($("large").open, false);
	assert.equal($("notify").open, false);
	assert.equal(n8.closed, false);

	// Even when already on thread 7, a tap closes dialogs on top of it.
	$("large").showModal();
	$("notify").showModal();
	swMessageHandler({ data: { open: 7 } });
	assert.equal($("large").open, false);
	assert.equal($("notify").open, false);

	// Visible, connected, thread 7 open -> true for 7, false for 8.
	assert.equal(askShowing(7), true);
	assert.equal(askShowing(8), false);

	// Hidden -> false.
	document.hidden = true;
	assert.equal(askShowing(7), false);

	// Returning to the page while thread 7 is open closes new notifications for thread 7.
	const n7c = makeNote("thread-7");
	openNotifications.push(n7c);
	document.hidden = false;
	document.onvisibilitychange();
	await until(() => n7c.closed);
	assert.equal(n8.closed, false);

	// Disconnected -> false.
	sockets.at(-1).onclose();
	await until(() => !$("offline").hidden);
	assert.equal(askShowing(7), false);
	await until(() => $("offline").hidden);
	assert.equal(askShowing(7), true);

	// Worker asks to open list (null) -> goes back to list.
	swMessageHandler({ data: { open: null } });
	await until(() => location.hash === "" && !$("list").hidden);
	assert.equal(askShowing(7), false);
});

test("bell hides when daemon refuses Read", async () => {
	pushReadError = { code: "denied", message: "Permission denied." };
	await reconnect();
	await until(() => $("bell").hidden === true);
	pushReadError = null;
});

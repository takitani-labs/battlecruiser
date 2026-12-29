// What the person says into the phone, with a stand-in for the microphone and for the program that writes it down.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { beforeEach, test } from "node:test";
import { show, until } from "../../../bc-e2e/tests/phone/browser.mjs";

const page = "../../../bc-daemon/src/phone/page";
const html = readFileSync(new URL(`${page}/app.html`, import.meta.url), "utf8");

const account = { id: 1, name: "personal", agent: "Claude", models: [] };
const project = { id: 1, name: "importer", path: "/p", config: null };
const thread = (id) => ({ id, project: 1, title: `Thread ${id}`, state: "idle", since: 0, returned: id, unseen: false, config: { account: 1 } });
const live = { activity: "resting", pending: [], asks: [], background: [], sessions: [] };

const calls = [];
const sockets = [];
let off = [];
// The answer to what was said. A function answers later.
const words = (text, translated = null) => ({ Ok: { heard: { text, translated } } });
let heard = words("two words");
let waits = null;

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
		const reply = (result) => this.hear({ reply: { id: call.id, result } });
		if (what === "watch") reply({ Ok: { shell: { accounts: [account], projects: [project], threads: [thread(7), thread(8)], off } } });
		else if (what === "open") reply({ Ok: { opened: { page: { turns: [], items: [], more: null }, live } } });
		else if (what === "draft") reply({ Ok: { draft: { text: "", pictures: [] } } });
		else if (what === "write_down" && waits) waits.push(() => reply(heard));
		else if (what === "write_down") reply(heard);
		else reply({ Ok: "done" });
	}
	close() {
		this.readyState = 3;
	}
}

// Two channels of what the decoder makes of the recording.
let sound = [[0, 0.5, -1], [0, 0.5, -1]];
let refuse = null;
let asks = null;
const microphones = [];
const locks = [];
const mediaDevices = {
	async getUserMedia(wants) {
		assert.deepEqual(wants, { audio: true });
		await asks;
		if (refuse) throw Object.assign(new Error("Refused"), { name: refuse });
		const track = { on: true, stop: () => (track.on = false) };
		microphones.push(track);
		return { getTracks: () => [track] };
	},
};
let recorder = null;
class MediaRecorder {
	mimeType = "audio/mp4";
	state = "inactive";
	constructor() {
		recorder = this;
	}
	start() {
		this.state = "recording";
	}
	stop() {
		assert.equal(this.state, "recording");
		this.state = "inactive";
		setTimeout(() => {
			this.ondataavailable({ data: "recorded" });
			this.onstop();
		});
	}
}
class OfflineAudioContext {
	constructor(...shape) {
		assert.deepEqual(shape, [1, 1, 16000]);
	}
	async decodeAudioData(buffer) {
		assert.equal(new TextDecoder().decode(buffer), "recorded");
		return { numberOfChannels: sound.length, getChannelData: (i) => Float32Array.from(sound[i]) };
	}
}

const location = { origin: "https://desk.tail1234.ts.net:7447", hash: "#7", reload() {}, replace() {} };
const document = show(html.replaceAll("{build}", "b1").replace("{proto}", "18"), {
	location,
	WebSocket: Socket,
	fetch: async () => ({ status: 200 }),
	navigator: {
		mediaDevices,
		wakeLock: {
			async request(what) {
				locks.push(what);
				return { release: () => locks.pop() };
			},
		},
	},
	MediaRecorder,
	OfflineAudioContext,
});
const $ = (id) => document.getElementById(id);
localStorage.setItem("secret", "s1");
await import(`${page}/app.js`);

const written = () => calls.filter(([what]) => what === "write_down").map(([, { samples }]) => samples);
const numbers = (samples) => [...new Int16Array(Uint8Array.from(atob(samples), (char) => char.charCodeAt()).buffer)];
const says = (text) => until(() => $("voice").textContent.includes(text), text);
const button = (name) => $("voice").find("button", name);
const listening = async () => {
	await until(() => !$("mic").disabled);
	$("mic").click();
	await says("Listening for 0s");
};
const go = (id) => {
	location.hash = `#${id}`;
	window.onpopstate();
};

beforeEach(async () => {
	[heard, waits, refuse, asks] = [words("two words"), null, null, null];
	await until(() => $("offline").hidden && !$("mic").hidden && !$("mic").disabled);
	calls.length = 0;
	$("text").enter("");
});

test("the phone records, the computer writes, and the person reads it before it goes out", async () => {
	$("text").enter("One.");
	await listening();
	assert.equal($("mic").ariaPressed, "true");
	assert.deepEqual([microphones.at(-1).on, locks.length], [true, 1]);
	waits = [];
	$("mic").click();
	await until(() => waits.length);
	await says("Writing it down");
	assert.deepEqual([microphones.at(-1).on, locks.length, $("mic").disabled], [false, 0, true]);
	assert.deepEqual(written().map(numbers), [[0, 16383, -32767]]);
	waits.pop()();
	await until(() => $("text").value === "One. two words ");
	assert.equal($("voice").children.length, 0);
	await until(() => calls.some(([what]) => what === "save_draft"));
	assert(!calls.some(([what]) => what === "send"));
	$("write").onsubmit({ preventDefault() {} });
	assert.equal(calls.at(-1)[1].prompt.text, "One. two words ");
});

test("send is for the microphone while it listens", async () => {
	$("text").enter("One.");
	await listening();
	$("write").onsubmit({ preventDefault() {} });
	await until(() => $("text").value === "One. two words ");
	assert(!calls.some(([what]) => what === "send"));
});

test("cancel forgets it, whenever that is", async () => {
	let open;
	asks = new Promise((next) => (open = next));
	const before = microphones.length;
	$("mic").click();
	await says("Waiting for the microphone");
	button("Cancel").click();
	open();
	await until(() => microphones.length > before && !microphones.at(-1).on);
	await listening();
	button("Cancel").click();
	await until(() => !microphones.at(-1).on);
	assert.deepEqual(written(), []);
	waits = [];
	await listening();
	$("mic").click();
	await until(() => waits.length);
	button("Cancel").click();
	waits.pop()();
	await until(() => !$("voice").children.length);
	await new Promise((next) => setTimeout(next, 30));
	assert.equal($("text").value, "");
	assert.equal(locks.length, 0);
});

test("the button to cancel stays under the finger while the seconds go on", async () => {
	await listening();
	const cancel = button("Cancel");
	await says("Listening for 1s");
	assert.equal(button("Cancel"), cancel);
	cancel.click();
});

test("what was said is kept when the connection goes, and goes out when it is back", async () => {
	waits = [];
	await listening();
	$("mic").click();
	await until(() => waits.length);
	waits = null;
	sockets.at(-1).onclose();
	await says("The connection was lost. What you said is still here.");
	await until(() => $("text").value === "two words ");
	const [first, second] = written();
	assert.equal(first, second);
});

test("a program that fails says why, and can try again", async () => {
	heard = { Err: { code: "internal", message: "voxtype is not installed." } };
	await listening();
	$("mic").click();
	await says("voxtype is not installed.");
	assert.equal($("mic").disabled, true);
	button("Try again").click();
	await until(() => written().length === 2);
	await says("voxtype is not installed.");
	heard = words("at last");
	button("Try again").click();
	await until(() => $("text").value === "at last ");
});

test("words that nobody translated come as they were said, with the reason until the next edit", async () => {
	const why = "Not translated. No answer from Ollama.";
	const failed = words("duas palavras", { Err: "No answer from Ollama." });
	const before = sound;
	sound = [new Float32Array(3_000_001).fill(0.25)];
	waits = [];
	await listening();
	$("mic").click();
	await until(() => waits.length);
	heard = failed;
	waits.pop()();
	await until(() => waits.length);
	heard = words("two words", { Ok: null });
	waits.pop()();
	await until(() => $("text").value === "duas palavras two words ");
	sound = before;
	assert.equal($("voice").children.length, 0);
	assert.equal($("why").textContent, why);
	await until(() => calls.some(([what]) => what === "save_draft"));
	assert.equal($("why").textContent, why);
	$("text").enter("duas palavras");
	await until(() => !$("why").textContent);
	await listening();
	heard = words("two words", { Ok: null });
	$("mic").click();
	await until(() => waits.length);
	waits.pop()();
	await until(() => $("text").value === "duas palavras two words ");
	assert.equal($("why").textContent, "");
});

test("a microphone that is blocked is explained, and the button asks again", async () => {
	refuse = "NotAllowedError";
	$("mic").click();
	await says("The microphone is blocked. Allow it");
	assert.equal($("mic").disabled, false);
	assert.equal(button("Try again"), undefined);
	refuse = "NotFoundError";
	$("mic").click();
	await says("No microphone was found.");
	button("Close").click();
	await until(() => !$("voice").children.length);
});

test("whoever goes to another thread is done with talking, and the words stay behind", async () => {
	waits = [];
	await listening();
	go(8);
	await until(() => waits.length);
	assert.equal($("voice").children.length, 0);
	waits.pop()();
	await until(() => calls.some(([what, value]) => what === "save_draft" && value.place.thread === 7));
	assert.equal($("text").value, "");
	go(7);
	await until(() => $("text").value === "two words ");
});

test("a long recording goes in parts that the daemon takes", async () => {
	const before = sound;
	sound = [new Float32Array(3_000_001).fill(0.25)];
	await listening();
	$("mic").click();
	await until(() => $("text").value === "two words two words ");
	sound = before;
	const sizes = written().map((samples) => samples.length);
	assert.deepEqual(sizes, [8_000_000, 4]);
	assert(sizes[0] + 200 < 8 * 1024 * 1024);
});

test("it leaves when the person turns it off, and what was listening ends", async () => {
	await listening();
	sockets.at(-1).hear({ off: ["dictation"] });
	await until(() => $("mic").hidden);
	await until(() => !microphones.at(-1).on);
	assert.equal($("voice").children.length, 0);
	assert.deepEqual(written(), []);
	off = ["dictation"];
	const count = sockets.length;
	sockets.at(-1).onclose();
	await until(() => sockets.length > count && $("offline").hidden);
	assert.equal($("mic").hidden, true);
	sockets.at(-1).hear({ off: [] });
	await until(() => !$("mic").hidden);
});

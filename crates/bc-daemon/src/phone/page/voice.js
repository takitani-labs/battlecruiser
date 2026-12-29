// What the person says. The phone records it, and a program on the computer writes it down.

import { fill, h } from "./dom.js";
import { running } from "./format.js";

const RATE = 16_000;
const LONGEST = 180_000;
// Of samples in one call. The daemon takes 8 MB, and base64 makes three bytes into four.
const MOST = 3_000_000;
const BLOCKED = "The microphone is blocked. Allow it for Battlecruiser in the settings of the phone, or for this page in those of the browser, then try again.";
const LOST = "The connection was lost. What you said is still here.";

/** One channel of 16-bit samples, whatever the browser recorded. */
async function samples(recording) {
	const sound = await new OfflineAudioContext(1, 1, RATE).decodeAudioData(await recording.arrayBuffer());
	const channels = Array.from({ length: sound.numberOfChannels }, (_, i) => sound.getChannelData(i));
	return Int16Array.from(channels[0], (_, at) => {
		const all = channels.reduce((sum, channel) => sum + channel[at], 0) / channels.length;
		return Math.max(-1, Math.min(1, all)) * 32_767;
	});
}

function base64(samples) {
	const bytes = new Uint8Array(samples.buffer, samples.byteOffset, samples.byteLength);
	let text = "";
	for (let at = 0; at < bytes.length; at += 8192) text += String.fromCharCode(...bytes.subarray(at, at + 8192));
	return btoa(text);
}

/** `wrote(thread, text, why)` has the text, and why it is not translated. `changed()` draws. */
export function voice($, call, wrote, changed) {
	const { mediaDevices } = navigator;
	const able = mediaDevices && window.MediaRecorder && window.OfflineAudioContext;
	let off = true;
	// What is said in each thread. Only one of them listens. It has `sound` once that is recorded.
	const all = new Map();
	const active = (thread) => {
		const one = all.get(thread);
		return !!one && one.is !== "failed";
	};

	const set = (thread, one, more) => {
		// It was dropped meanwhile.
		if (all.get(thread) !== one) return false;
		Object.assign(one, more);
		changed();
		return true;
	};
	const drop = (thread) => {
		const one = all.get(thread);
		all.delete(thread);
		one?.end?.();
		changed();
	};

	async function write(thread, one) {
		set(thread, one, { is: "writing", why: "", lost: false });
		const said = [];
		let fault;
		for (let at = 0; !at || at < one.sound.length; at += MOST) {
			const answer = await call({ write_down: { samples: base64(one.sound.subarray(at, at + MOST)) } });
			if (!answer?.Ok) return set(thread, one, { is: "failed", lost: !answer, why: answer?.Err.message ?? LOST });
			const { text, translated } = answer.Ok.heard;
			said.push(text);
			fault ??= translated?.Err;
		}
		if (!set(thread, one)) return;
		all.delete(thread);
		wrote(thread, said.join(" "), fault && `Not translated. ${fault}`);
	}

	async function listen(thread) {
		const one = { is: "starting", why: "" };
		all.set(thread, one);
		changed();
		try {
			const stream = await mediaDevices.getUserMedia({ audio: true });
			const recorder = new MediaRecorder(stream);
			const parts = [];
			let [timer, awake] = [0, null];
			// The end of the recording, whoever ends it: a finger, the limit, or the phone when somebody calls.
			const ended = new Promise((next) => (recorder.onstop = next));
			recorder.ondataavailable = ({ data }) => parts.push(data);
			one.end = () => recorder.state !== "inactive" && recorder.stop();
			recorder.start();
			if (set(thread, one, { is: "listening", since: Date.now() })) {
				timer = setTimeout(one.end, LONGEST);
				awake = navigator.wakeLock?.request("screen").catch(() => null);
			} else one.end();
			await ended;
			clearTimeout(timer);
			for (const track of stream.getTracks()) track.stop();
			awake?.then((lock) => lock?.release());
			if (!set(thread, one, { is: "writing" })) return;
			one.sound = await samples(new Blob(parts, { type: recorder.mimeType }));
			if (all.get(thread) === one) await write(thread, one);
		} catch (error) {
			const why = { NotAllowedError: BLOCKED, NotFoundError: "No microphone was found." }[error?.name];
			set(thread, one, { is: "failed", why: why ?? `That did not work: ${error?.message || error}` });
		}
	}

	return {
		active,
		/** What the person turned off on the computer. */
		off(features) {
			off = !able || features.includes("dictation");
			if (off) for (const thread of [...all.keys()]) drop(thread);
		},
		press(thread) {
			const one = all.get(thread);
			if (!one || (one.is === "failed" && !one.sound)) listen(thread);
			else if (one.is === "listening") one.end();
		},
		/** Whoever goes to another thread is done with talking. */
		leave(thread) {
			const one = all.get(thread);
			if (one?.is === "starting") drop(thread);
			else if (one?.is === "listening") one.end();
		},
		/** The words are not there yet, so nothing is sent. Whoever wants to send is done with talking. */
		busy(thread) {
			const one = all.get(thread);
			if (one?.is === "listening") one.end();
			return active(thread);
		},
		/** The connection is back. */
		resume() {
			for (const [thread, one] of all) if (one.lost) write(thread, one);
		},
		draw(thread, now) {
			const one = all.get(thread);
			const { is, why, sound, since } = one ?? {};
			$.mic.hidden = off;
			$.mic.ariaPressed = String(is === "listening");
			$.mic.ariaLabel = is === "listening" ? "Write it down" : "Dictate";
			$.mic.disabled = is === "starting" || is === "writing" || (is === "failed" && !!sound);
			const text = { starting: "Waiting for the microphone", listening: `Listening for ${running(now - since)}`, writing: "Writing it down", failed: why }[is];
			const rows = [
				{ key: 0, text, failed: is === "failed" },
				is === "failed" && sound && { key: 1, name: "Try again", onclick: () => write(thread, one) },
				{ key: 2, name: is === "failed" ? "Close" : "Cancel", onclick: () => drop(thread) },
			];
			// A button that is made again under a finger is not pressed.
			fill($.voice, one ? rows.filter(Boolean) : [], ({ text, failed, name, onclick }, old) => {
				if (!name) return h(failed ? "span.fault" : "span.mark.working", text);
				const button = old ?? h("button");
				button.textContent = name;
				button.onclick = onclick;
				return button;
			});
			return is === "listening" ? text : "";
		},
	};
}

// Notifications: what the phone wants to hear of, and where its browser takes them.

const BLOCKED = "Notifications are blocked. Allow them for Battlecruiser in the settings of the phone, or for this page in those of the browser, then try again.";
const CLOSED = "The question was closed without an answer. Switch it on again to see it once more.";

// `showing(thread)` says whether the person sees that thread right now, and `open(thread)` goes there.
export function notifications($, call, { showing, open }) {
	const { serviceWorker } = navigator;
	if (!serviceWorker || !window.PushManager || !window.Notification) return { sync() {}, clear() {} };
	const push = (what) => call({ push: { call: what } });
	let key = "";
	let wants = { asks: false, ends: false };
	let takes = false;
	let why = "";
	let [busy, again] = [false, false];

	// What the daemon would send is worth nothing when this browser does not take it.
	const on = (which) => wants[which] && takes && Notification.permission === "granted";

	function draw() {
		const any = on("asks") || on("ends");
		$.bell.hidden = !key;
		$.bell.ariaLabel = `Notifications are ${any ? "on" : "off"}`;
		$.bellOff.toggleAttribute("hidden", any);
		for (const which of ["asks", "ends"]) {
			$[which].ariaChecked = String(on(which));
			$[which].disabled = busy;
		}
		$.notifyWhy.textContent = why;
	}

	// One thing at a time, or the late end of one would undo the other.
	async function alone(work) {
		if (busy) {
			again = true;
			return;
		}
		busy = true;
		draw();
		try {
			await work();
		} catch (error) {
			why = `That did not work: ${error?.message || error}`;
		}
		busy = false;
		draw();
		if (again) {
			again = false;
			sync();
		}
	}

	async function unsubscribe() {
		const { pushManager } = await serviceWorker.ready;
		await (await pushManager.getSubscription())?.unsubscribe();
		takes = false;
	}

	async function subscribe() {
		takes = false;
		const { pushManager } = await serviceWorker.ready;
		const applicationServerKey = Uint8Array.from(atob(key.replace(/-/g, "+").replace(/_/g, "/")), (char) => char.charCodeAt());
		const ask = () => pushManager.subscribe({ userVisibleOnly: true, applicationServerKey });
		const it = await ask().catch(async (error) => {
			// The one that is there belongs to another key.
			if (error.name !== "InvalidStateError") throw error;
			await unsubscribe();
			return ask();
		});
		takes = true;
		why = "";
		return { endpoint: it.endpoint, ...it.toJSON().keys };
	}

	const sync = () =>
		alone(async () => {
			await serviceWorker.ready;
			const answer = await push("read");
			if (answer?.Err) key = "";
			if (!answer?.Ok) return;
			let lost;
			({ key, wants, lost } = answer.Ok.push);
			if (!(wants.asks || wants.ends) || Notification.permission !== "granted") return;
			// A browser gives the same address again as long as it has one, also when nobody delivers to it any more.
			if (lost) await unsubscribe();
			const saved = await push({ set: { wants, to: await subscribe() } });
			if (saved?.Err) {
				takes = false;
				throw new Error(saved.Err.message);
			}
			if (!saved && lost) takes = false;
		});

	const toggle = (which) =>
		alone(async () => {
			const next = { asks: on("asks"), ends: on("ends") };
			next[which] = !next[which];
			why = "";
			let to = null;
			if (next.asks || next.ends) {
				// Before anything is awaited: a browser asks only right after a touch.
				const permission = await Notification.requestPermission();
				if (permission !== "granted") {
					why = permission === "denied" ? BLOCKED : CLOSED;
					return;
				}
				to = await subscribe();
			} else await unsubscribe();
			const answer = await push({ set: { wants: next, to } });
			if (!answer?.Ok) throw new Error(answer ? answer.Err.message : "there was no answer.");
			wants = next;
		});

	$.bell.onclick = () => {
		draw();
		$.notify.showModal();
	};
	$.notify.onclose = () => {
		why = "";
	};
	$.notifyDone.onclick = () => $.notify.close();
	for (const which of ["asks", "ends"]) $[which].onclick = () => toggle(which);
	serviceWorker.addEventListener("message", ({ data, ports }) => {
		if (data.showing) ports[0].postMessage(showing(data.showing));
		else open(data.open);
	});

	return {
		sync,
		async clear(thread) {
			if (!thread || document.hidden) return;
			try {
				for (const one of await (await serviceWorker.ready).getNotifications({ tag: `thread-${thread}` })) one.close();
			} catch {}
		},
	};
}

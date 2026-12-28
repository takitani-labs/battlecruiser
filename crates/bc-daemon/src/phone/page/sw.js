// Passes navigations to the network, shows a page of its own offline, and handles push notifications. Stores nothing.

const WAIT = 8000;
const OFFLINE = [
	'<!doctype html><html lang="en"><title>Battlecruiser</title>',
	'<meta name="viewport" content="width=device-width, viewport-fit=cover">',
	'<meta name="theme-color" content="#f8f8f8" media="(prefers-color-scheme: light)">',
	'<meta name="theme-color" content="#08090d" media="(prefers-color-scheme: dark)">',
	"<style>:root{color-scheme:light dark}html,body{height:100%;margin:0}",
	"body{box-sizing:border-box;display:grid;place-content:center;justify-items:center;gap:16px;padding:24px;text-align:center;",
	"background:light-dark(#f8f8f8,#08090d);color:light-dark(#191919,#dde2f1);font:16px/1.5 system-ui}",
	"p{margin:0;max-width:28ch}",
	"button{min-height:44px;padding:8px 16px;border:1px solid light-dark(#808080,#7d8296);border-radius:8px;",
	"background:none;color:inherit;font:inherit;font-weight:500;touch-action:manipulation}",
	"button:active{background:light-dark(#e6e6e6,#252833)}</style>",
	"<p>There is no connection to the computer. Is Tailscale on?</p>",
	'<button id="go" type="button">Try again</button>',
	'<script>const go=()=>location.reload();document.getElementById("go").onclick=go;',
	"document.onvisibilitychange=()=>!document.hidden&&go();window.ononline=go;",
	"navigator.serviceWorker.onmessage=({data})=>{if('open' in data){if(data.open)location.hash='#'+data.open;else history.replaceState(null,'','/');go()}}</script>",
].join("");

self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (event) => event.waitUntil(self.clients.claim()));
self.addEventListener("fetch", (event) => {
	if (event.request.mode !== "navigate") return;
	event.respondWith(load(event.request));
});
self.addEventListener("push", (event) => event.waitUntil(notify(event.data)));
self.addEventListener("notificationclick", (event) => event.waitUntil(open(event.notification)));

async function load(request) {
	let timer;
	const slow = new Promise((_, fail) => {
		timer = setTimeout(() => fail(new Error("timeout")), WAIT);
	});
	const asked = fetch(request);
	asked.catch(() => {});
	try {
		const answer = await Promise.race([asked, slow]);
		// That is a daemon that is ending. In a moment nobody is there.
		if (answer.status !== 503) return answer;
	} catch {
	} finally {
		clearTimeout(timer);
	}
	return new Response(OFFLINE, { status: 503, headers: { "content-type": "text/html; charset=utf-8" } });
}

async function showing(thread) {
	if (!thread) return false;
	const all = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
	const visible = all.filter((client) => client.visibilityState === "visible");
	if (!visible.length) return false;
	return new Promise((done) => {
		let left = visible.length;
		let settled = false;
		const finish = (yes) => {
			if (settled) return;
			settled = true;
			clearTimeout(timer);
			done(yes);
		};
		const timer = setTimeout(() => finish(false), 1000);
		for (const client of visible) {
			const channel = new MessageChannel();
			channel.port1.onmessage = ({ data }) => {
				if (data === true) finish(true);
				else if (--left === 0) finish(false);
			};
			client.postMessage({ showing: thread }, [channel.port2]);
		}
	});
}

async function notify(payload) {
	let note;
	try {
		note = payload?.json();
	} catch {}
	if (!note) return;
	if (await showing(note.thread)) return;
	const options = {
		body: note.text,
		icon: "/icon-192.png",
		badge: "/badge.png",
		timestamp: note.at,
		silent: !!note.quiet,
		data: { thread: note.thread ?? null },
	};
	if (note.thread) {
		options.tag = `thread-${note.thread}`;
		options.renotify = !note.quiet;
	}
	await self.registration.showNotification(note.title || "Battlecruiser", options);
}

async function open(notification) {
	const thread = notification.data?.thread ?? null;
	const url = thread ? `/#${thread}` : "/";
	const all = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
	const visible = all.find((client) => client.visibilityState === "visible");
	if (visible) {
		visible.postMessage({ open: thread });
		try {
			await visible.focus();
		} catch {}
		notification.close();
		return;
	}
	try {
		if (await self.clients.openWindow(url)) {
			notification.close();
			return;
		}
	} catch {}
	for (const client of all) {
		try {
			const moved = await client.navigate(url);
			if (moved) {
				await moved.focus();
				notification.close();
				return;
			}
		} catch {}
	}
}

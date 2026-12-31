// The page: a list of threads, and one thread. It keeps nothing that the daemon could not give it again, but for what
// the person writes and what it shows to be let in.

import { begin, card } from "./ask.js";
import { diff, fill, h, markdown } from "./dom.js";
import { age, bytes, callTime, clock, count, counted } from "./format.js";
import { connect } from "./link.js";
import { append, apply, fold, label, matches, names, order, prepend, reopen } from "./model.js";
import { notifications } from "./notify.js";
import { described, hint, piece, pictures as looked, protect, rows, status } from "./rows.js";
import { voice } from "./voice.js";
import { writing } from "./writing.js";

const $ = Object.fromEntries([...document.querySelectorAll("[id]")].map((el) => [el.id, el]));
const { build, proto } = document.body.dataset;

const shell = { accounts: new Map(), projects: new Map(), threads: new Map() };
// The threads that were open lately, and what was asked for in them.
const held = new Map();
const bodies = new Map();
const pictures = new Map();
const asks = new Map();
const open = new Set();

let connected = false;
let here = 0;
let opening = false;
// The transcript that older turns are asked for.
let loading = null;
let following = true;
let shown = 60;
let trouble = "";
let off = [];
let replies = [];
let replySequence = 0;
let inboxCount = 0;
let savedLinks = [];
let showingLinks = false;
let linksLoaded = false;
const dismissed = new Map();

const link = connect(() => new WebSocket(`${location.origin.replace(/^http/, "ws")}/talk`), () => ({ proto: +proto, build, secret: localStorage.getItem("secret") }), {
	async open() {
		const answer = link.call("watch");
		let lost;
		write.resume(() => lost);
		lost = here && follow(here);
		const all = (await answer)?.Ok?.shell;
		if (!all) return;
		connected = true;
		off = all.off;
		inboxCount = all.links_inbox ?? 0;
		speech.off(off);
		speech.resume();
		for (const [name, map] of Object.entries(shell)) {
			map.clear();
			for (const one of all[name]) map.set(one.id, one);
		}
		if ($.share.open) fillShareProjects();
		flushSharedLinks();
		if (showingLinks) {
			if (off.includes("links")) go(0);
			else loadLinks();
		}
		quickReplies();
		notify.sync();
		later();
	},
	lost() {
		connected = false;
		later();
	},
	// 4001 is said to who does not show the right secret. Nobody can see why a WebSocket did not open at all, but the
	// page is not there either for who is not known any more.
	async failed(code) {
		this.lost();
		if (code === 4001) localStorage.removeItem("secret");
		else if ((await fetch("/").catch(() => null))?.status !== 401) return;
		location.replace(`/pair${location.hash}`);
	},
	push(what, value) {
		PUSH[what]?.(value);
		later();
	},
});

const write = writing(localStorage, link.call, () => crypto.randomUUID(), () => later());
const speech = voice(
	$,
	link.call,
	(thread, said, why) => {
		const { mine } = write.draft(thread);
		write.type(thread, { ...mine, text: `${mine.text}${/(^|\s)$/.test(mine.text) ? "" : " "}${said} ` }, why);
		write.save(thread);
	},
	() => later(),
);
const go = (id) => {
	$.large.close();
	$.notify.close();
	$.share.close();
	if (id) {
		if (id === here && !showingLinks) return;
		came = true;
		history.pushState(null, "", `#${id}`);
	} else if (here || showingLinks) history.replaceState(null, "", "/");
	route();
};
const notify = notifications($, link.call, {
	showing: (id) => !document.hidden && connected && here === id,
	open: go,
});

// The files of the page belong to one version of the daemon.
const reload = ({ build: now }) => {
	if (now === build || sessionStorage.build === now) return;
	sessionStorage.build = now;
	location.reload();
};
const put = (map) => (it) => shell[map].set(it.id, it);
const PUSH = {
	welcome: reload,
	refused: reload,
	account: put("accounts"),
	project: put("projects"),
	project_gone: (it) => shell.projects.delete(it),
	thread: put("threads"),
	draft: write.news,
	off(features) {
		const reload = off.includes("quick_replies") && !features.includes("quick_replies");
		off = features;
		speech.off(off);
		if (off.includes("next_prompt")) for (const thread of shell.threads.values()) delete thread.suggestion;
		if (off.includes("quick_replies")) replies = [];
		if (off.includes("links") && showingLinks) go(0);
		if (reload) quickReplies();
	},
	quick_replies_changed: quickReplies,
	links_inbox(n) {
		inboxCount = n;
	},
	link(item) {
		const i = savedLinks.findIndex((x) => x.id === item.id);
		if (i >= 0) savedLinks[i] = item;
		else savedLinks.unshift(item);
	},
	link_gone(id) {
		savedLinks = savedLinks.filter((x) => x.id !== id);
	},
	// While a thread is opened, its answer already has what comes before it.
	change: (it) => !opening && it.thread === here && apply(held.get(here), it),
	append: (it) => !opening && it.thread === here && (append(held.get(here), it) || follow(here)),
};

// Returns whether there was no answer.
async function follow(thread) {
	opening = true;
	const answer = await link.call({ open: { thread } });
	if (here !== thread) return;
	trouble = answer?.Err?.message;
	if (answer?.Ok) {
		opening = false;
		const all = reopen(held.get(thread), answer.Ok.opened);
		if (held.size > 8) held.clear();
		held.set(thread, all);
		write.load(thread);
	}
	later();
	return !answer;
}

async function quickReplies() {
	const sequence = ++replySequence;
	const thread = shell.threads.get(here);
	if (!thread || off.includes("quick_replies")) return;
	const answer = await link.call({ quick_replies: { project: thread.project } });
	if (sequence !== replySequence || here !== thread.id || off.includes("quick_replies")) return;
	replies = answer?.Ok?.quick_replies ?? [];
	later();
}

function route() {
	const linksOpen = location.hash === "#links" && !off.includes("links");
	const thread = linksOpen ? 0 : +location.hash.slice(1) || 0;
	if (thread === here && linksOpen === showingLinks) return;
	if (here) {
		link.call({ close: { thread: here } });
		speech.leave(here);
	}
	here = thread;
	showingLinks = linksOpen;
	replies = [];
	[$.list.hidden, $.thread.hidden, $.links.hidden] = [Boolean(here || showingLinks), !here, !showingLinks];
	[following, trouble] = [true, ""];
	fill($.rows, []);
	if (here) {
		follow(here);
		quickReplies();
		notify.clear(here);
	}
	if (showingLinks) loadLinks();
	draw();
}
let came = false;
$.back.onclick = () => {
	if (came) return history.back();
	history.replaceState(null, "", "/");
	route();
};
window.onpopstate = route;

// Drawing, at most once per frame and never while nobody looks.

let [frame, tick] = [0, 0];
function later() {
	if (!document.hidden) frame ||= requestAnimationFrame(draw);
}
function draw() {
	cancelAnimationFrame(frame);
	clearTimeout(tick);
	frame = 0;
	$.offline.hidden = connected;
	$.inbox.hidden = off.includes("links");
	$.inbox.textContent = inboxCount ? `Inbox (${inboxCount})` : "Inbox";
	const now = Date.now();
	const says = here ? drawThread(now) : showingLinks ? drawLinks(now) : drawList(now);
	const counts = /\ds\b/.test(says);
	// Without a connection it comes back by itself, after a while.
	if (counts && connected) link.check(30_000);
	tick = setTimeout(later, counts ? 1000 : 60_000);
}

const project = (id) => shell.projects.get(id)?.name ?? "";
const agent = (id) => shell.accounts.get(id)?.agent || "The agent";

function drawList(now) {
	const query = fold($.filter.value.trim());
	const account = names(shell.accounts);
	const threads = order(shell.threads.values());
	const wanted = query ? threads : threads.filter(({ closed, snoozed }) => !closed && !snoozed);
	const closed = query ? 0 : threads.filter((t) => t.closed).length;
	const snoozed = query ? 0 : threads.filter((t) => !t.closed && t.snoozed).length;
	const all = wanted
		.map((thread) => ({ thread, title: thread.title, project: project(thread.project), account: account(thread.config.account) }))
		.filter(({ title, project, account }) => !query || matches(query, fold(`${title} ${project} ${account}`)));
	const some = all.slice(0, shown).map(({ thread, ...row }) => ({ key: thread.id, ...row, ...label(thread, now) }));
	fill($.threads, some, ({ key, title, project, account, word, mark, time, bold }) =>
		h(`button.thread${bold ? ".bold" : word ? "" : ".quiet"}`, { onclick: () => go(key) }, h("small.project", project), h("small", word && h(`span.mark.${mark}`, word), time), h("span.title", title), h("small", account)));
	const left = all.length - some.length;
	const hidden = [snoozed && `${count(snoozed)} snoozed`, closed && `${count(closed)} closed`].filter(Boolean).join(", ");
	const rest = [left && `${count(left)} more`, hidden && `${hidden}, which the filter finds`].filter(Boolean).join(", ");
	$.rest.textContent = rest || (all.length || !connected ? "" : query ? "No thread matches." : "There is no thread yet.");
}
$.threads.parentNode.onscroll = ({ target }) => {
	if (shown >= shell.threads.size || target.scrollHeight - target.scrollTop > 3 * target.clientHeight) return;
	shown += 60;
	draw();
};
$.filter.oninput = () => {
	shown = 60;
	draw();
};

function drawThread(now) {
	const thread = shell.threads.get(here);
	const all = held.get(here);
	const account = thread?.config.account;
	const goes = all && status(all, agent(account), now);
	$.title.textContent = thread?.title;
	$.about.textContent = [thread?.closed ? "Closed" : thread?.snoozed ? "Snoozed" : null, project(thread?.project), names(shell.accounts)(account), (thread?.elsewhere ?? thread?.worktree)?.branch].filter(Boolean).join(", ");
	steady(() => {
		$.older.textContent = trouble || (all && !all.page.more ? "" : "Loading");
		if (all) drawRows(all, now);
	});
	const { text, detail, stop, mark } = goes ?? {};
	fill($.status, [{ key: 0, text, detail, mark }, { key: 1, stop }].slice(0, goes ? 1 + stop : 0), ({ stop, text, detail, mark }) =>
		stop ? h("button", "Stop", { onclick: () => link.call({ stop: { thread: here, force: false } }) }) : h("div", h(`span.mark.${mark}`, text), h("small", detail)));
	drawAsk(all?.live.asks ?? []);
	drawDraft(agent(account), thread);
	see(thread, all?.page.turns.at(-1));
	return [text, speech.draw(here, now)].join(" ");
}

const more = (left, onclick) => left && h("button.more", { onclick }, `Show ${left} more`);
const folds = (key) => () => {
	const opens = !open.delete(key);
	if (opens) open.add(key);
	following = false;
	draw();
	// What opened is still on its way, and whoever opened it reads it from its start.
	if (!opens) talk.onscroll();
};

const line = ({ key, open }, { label, detail }, last) =>
	h(open ? "button.call.open" : "button.call", { onclick: folds(key) }, h("span", label), h("small", detail), last);

const WAITS = { waiting: "Waiting to be read", not_sent: "Not sent", unsure: "May not have been sent", here: "On its way" };
const ROWS = {
	message({ key, prompt, pending, request }) {
		const [part, left] = piece(prompt.text.trimEnd(), open.has(key) || pending ? Infinity : 8);
		const back = () => write.takeBack(here, { request, prompt });
		return h(pending ? "div.message.pending" : "div.message", images(prompt.pictures), h("p", part), more(left, folds(key)),
			pending && h("small", WAITS[pending], pending !== "here" && h("button", "Take back", { onclick: back })));
	},
	answer({ key, item: { content } }, old = h("div.answer", h("div"), h("div"))) {
		const [part, left] = piece(content.text ?? content.thinking, open.has(key) ? Infinity : 1000);
		if (!content.text) old.className = "answer thinking";
		markdown(old.firstChild, part);
		old.lastChild.replaceChildren(more(left, folds(key)));
		return old;
	},
	fold: (row) => line(row, row, row.failed && h("em.fault", `${row.failed} failed`)),
	call(row) {
		const { id, content, status, parts } = row.item;
		const { note, changed } = content.tool;
		const seen = looked(row.item).length;
		const last = [h(status === "failed" ? "em.fault" : "em", note), seen > 0 && h("small", counted(seen, "picture")), changed && h("small", `+${changed.added} -${changed.removed}`), row.time && h("small", row.time)];
		return h("div", line(row, content.tool, last), row.open && parts.map((part, i) => body(id, part, i)));
	},
	footer({ at, account }) {
		const text = [clock(at, Date.now()), shell.accounts.size > 1 && account].filter(Boolean).join(", ");
		return h("small", { hidden: !text }, text);
	},
	divider: ({ text }) => h("small.divider", text),
	said: ({ text, warning }) => h(warning ? "p.said.warning" : "p.said", text),
	failure: ({ title, text, detail, mark }) => h("div.failure", h(`strong.mark.${mark}`, title), h("p", text), detail && h("pre", detail)),
};

function drawRows(all, now) {
	const name = names(shell.accounts);
	const view = { open, now, account: (id) => ({ name: name(id) || "Unknown account", agent: agent(id) }) };
	let next = rows(all, view);
	if (protect(new Set($.rows.held?.keys()), next, open, following)) next = rows(all, view);
	for (const row of next) {
		const { status, at, ended } = row.item ?? {};
		if (row.kind === "call") row.time = callTime(at, ended, now, status === "running" && !row.open);
	}
	for (const { request, prompt } of write.waiting(here))
		if (!all.live.pending.some((one) => one.request === request)) next.push({ key: `p${request}`, kind: "message", prompt, pending: "here" });
	fill($.rows, next, (row, old) => ROWS[row.kind](row, old));
}

const { talk } = $;
const end = () => following && (talk.scrollTop = talk.scrollHeight);

// Follows the end, or else keeps what is read where it is. Not every browser does that by itself.
function steady(change) {
	const top = (el) => el?.getBoundingClientRect().top ?? 0;
	const mark = [...$.rows.children].find((el) => el.getBoundingClientRect().bottom > top(talk));
	const before = top(mark);
	change();
	const now = $.rows.held?.get(mark?.key);
	if (now) talk.scrollTop += top(now.el) - before;
	end();
	$.end.hidden = following;
	earlier();
}
let last = 0;
talk.onscroll = () => {
	// Whoever pulls away from the end is let go at once.
	const [was, near] = [following, talk.scrollTop < last ? 2 : 40];
	last = talk.scrollTop;
	following = talk.scrollHeight - last - talk.clientHeight < near;
	$.end.hidden = following;
	earlier();
	if (following && !was) later();
};
$.end.onclick = () => {
	following = true;
	draw();
};
const sizes = new ResizeObserver(end);
sizes.observe(talk);
sizes.observe($.rows);

async function earlier() {
	const all = held.get(here);
	if (loading === all || opening || !all?.page.more || talk.scrollTop > 2 * talk.clientHeight) return;
	loading = all;
	const answer = await link.call({ older: { thread: here, before: all.page.more } });
	if (loading === all) loading = null;
	if (held.get(here) !== all || !answer?.Ok) return;
	prepend(all, answer.Ok.older);
	draw();
}

// A part of a call is asked for when somebody opens it, and again when it grew. What is here stays until more has come.
function body(item, part, i) {
	if (part.picture) return h("div.body", h("small", described(part.picture)));
	const key = `${item}.${i}`;
	const one = bodies.get(key) ?? { el: h("div.body"), lines: 40, bytes: -1 };
	if (bodies.size > 50) bodies.clear();
	bodies.set(key, one);
	one.part = part;
	const show = () => {
		const { el, text, part } = one;
		const { format } = part;
		const tail = format === "output";
		const [some, left] = piece(text, one.lines, tail);
		const button = more(left, () => {
			one.lines *= 10;
			steady(show);
		});
		const prose = format === "markdown";
		const pre = prose ? h("div.answer") : h("pre", format === "diff" ? diff(some) : some);
		if (prose) markdown(pre, some);
		const cut = hint(part);
		const said = cut && h("small", cut);
		el.replaceChildren(...[part.before && said, tail && button, pre, !tail && button, !part.before && said].filter(Boolean));
	};
	const ask = async () => {
		const { bytes } = one.part;
		if (one.asks || one.bytes === bytes) return;
		one.asks = true;
		const answer = await link.call({ body: { item, part: i } });
		one.asks = false;
		if (answer?.Ok) {
			Object.assign(one, { bytes, text: answer.Ok.body });
			steady(show);
			ask();
		} else if (one.bytes < 0) one.el.replaceChildren(h("small", answer?.Err.message ?? "There was no answer. Open it again."));
	};
	if (one.bytes >= 0) show();
	ask();
	return one.el;
}

async function picture(id, small) {
	const answer = await link.call({ picture: { id, small } });
	// A browser looks at the bytes to learn which kind of picture it is.
	return answer?.Ok && `data:image/png;base64,${answer.Ok.data}`;
}
// Only the small ones are kept.
function preview(id) {
	if (!pictures.has(id)) {
		pictures.set(id, picture(id, true));
		pictures.get(id).then((url) => url || pictures.delete(id));
	}
	return pictures.get(id);
}
const images = (all) =>
	all.map(({ id, width, height, bytes: size }) => {
		const img = h("img", { alt: "Picture", width, height });
		preview(id).then((url) => url && (img.src = url));
		const onclick = async () => {
			$.large.replaceChildren(`Loading ${bytes(size)}`);
			$.large.showModal();
			const src = await picture(id, false);
			if ($.large.open) $.large.replaceChildren(src ? h("img", { src, alt: "Picture" }) : "The picture did not arrive. Try again.");
		};
		return h("button.picture", { onclick }, img);
	});
$.large.onclick = () => $.large.close();
$.large.onclose = () => $.large.replaceChildren();

function drawAsk([ask, ...others]) {
	if (ask && !asks.has(ask.id)) asks.set(ask.id, begin(ask));
	const state = asks.get(ask?.id);
	const answer = async (what) => {
		Object.assign(state, { busy: true, why: "" });
		const said = await link.call({ answer: { thread: here, ask: ask.id, answer: what } });
		state.busy = false;
		if (!said) state.why = "The answer may not have arrived. Try again.";
		else if (said.Err && said.Err.code !== "gone") state.why = said.Err.message;
		later();
	};
	const at = ask && `${ask.id}.${state.at}`;
	if ($.ask.at !== at) [$.ask.at, $.ask.scrollTop] = [at, 0];
	// Two rows, because what is typed into a card would lose the keyboard when another one takes its place.
	fill($.ask, [ask && { key: ask.id, ...state }, others.length && { key: 0, others: others.length }].filter(Boolean), ({ others }) =>
		others ? h("small", `${others} more after this`) : card(ask, state, answer, later));
}

const grow = () => {
	$.text.style.height = "auto";
	$.text.style.height = `${$.text.scrollHeight + 2}px`;
	end();
};
let saving = 0;
function canReply(thread) {
	const all = held.get(here);
	const { mine } = write.draft(here);
	return connected && !opening && thread?.state === "idle" && all && !all.live.asks.length
		&& write.loaded(here) && !speech.active(here)
		&& !mine.text && !mine.pictures.length && !write.waiting(here).length;
}

function suggested(thread) {
	const one = thread?.suggestion;
	return one && !off.includes("next_prompt") && dismissed.get(here) !== one.turn && canReply(thread) ? one : null;
}

function drawDraft(agent, thread) {
	const { mine, why } = write.draft(here);
	// A field has only one kind of line end.
	if ($.text.value !== mine.text.replace(/\r\n?/g, "\n")) {
		$.text.value = mine.text;
		grow();
	}
	const suggestion = suggested(thread);
	$.text.placeholder = suggestion?.text ?? `Message ${agent}`;
	const chips = canReply(thread) && !off.includes("quick_replies") ? replies.map((r) => ({ key: `r:${r.norm}`, ...r })) : [];
	if (suggestion) chips.unshift({ key: `s:${suggestion.turn}`, ...suggestion });
	fill($.chips, chips, ({ text, turn, pinned }) => {
		const onclick = () => {
			const current = shell.threads.get(here);
			if (!canReply(current)) return;
			if (turn) {
				if (suggested(current)?.turn !== turn) return;
				$.text.value = text;
				$.text.oninput();
				$.text.focus();
			} else if (!off.includes("quick_replies")) {
				following = true;
				write.send(here, current.config.account, text);
			}
		};
		return h(turn ? "button.suggestion" : pinned ? "button.pinned" : "button", { onclick }, text);
	});
	$.why.textContent = why;
	$.send.disabled = !mine.text.trim() && !mine.pictures.length;
	fill($.kept, mine.pictures.map((one) => ({ key: one.id, ...one })), (one) => h("span", images([one])));
}
$.text.onkeydown = (event) => {
	const one = suggested(shell.threads.get(here));
	if (!one || event.isComposing || event.key !== "Escape") return;
	dismissed.set(here, one.turn);
	event.preventDefault();
	later();
};
$.text.oninput = () => {
	const thread = here;
	write.type(thread, { ...write.draft(thread).mine, text: $.text.value });
	grow();
	clearTimeout(saving);
	saving = setTimeout(() => write.save(thread), 500);
};
$.mic.onclick = () => speech.press(here);
$.write.onsubmit = (event) => {
	event.preventDefault();
	const thread = shell.threads.get(here);
	if (!thread || speech.busy(here)) return;
	following = true;
	write.send(here, thread.config.account);
};

// Who has the end of a turn in front of them for a second has seen it.
// The daemon hears of it also when a window was first, or it would still tell this phone.
let [seeing, seen] = [0, 0];
function see(thread, turn) {
	if (!thread || !turn?.end || !following || seeing === turn.id || (seen === turn.id && !thread.unseen)) return;
	seeing = turn.id;
	setTimeout(async () => {
		if (here === thread.id && following && !document.hidden && (await link.call({ seen: { thread: here, turn: turn.id } }))?.Ok) seen = turn.id;
		if (seeing === turn.id) seeing = 0;
	}, 1000);
}

// A phone that slept, changed its network or shows its keyboard.
document.onvisibilitychange = () => {
	clearTimeout(tick);
	if (document.hidden) return;
	fit();
	link.check();
	notify.sync();
	notify.clear(here);
	draw();
};
window.ononline = () => link.check();
document.onpointerdown = () => link.check(30_000);
const fit = () => {
	const { height, offsetTop, scale } = visualViewport;
	// Two fingers make the text larger and leave the page as it is.
	if (scale > 1.01) return;
	Object.assign(document.body.style, { height: `${height}px`, top: `${offsetTop}px` });
};
visualViewport.onresize = visualViewport.onscroll = fit;
let install = null;
window.onbeforeinstallprompt = (event) => {
	event.preventDefault();
	install = event;
	$.install.hidden = false;
};
window.onappinstalled = () => {
	install = null;
	$.install.hidden = true;
};
$.install.onclick = () => {
	const asked = install;
	window.onappinstalled();
	asked?.prompt();
};
const policy = window.trustedTypes?.createPolicy("worker", { createScriptURL: () => "/sw.js" });
navigator.serviceWorker?.register(policy?.createScriptURL("") ?? "/sw.js")?.catch(() => {});

const URL_RE = new RegExp("https?:" + "//[^\\s<>\"'\\x60]+", "i");
function readQueue() {
	try {
		return JSON.parse(localStorage.getItem("bc_link_queue") || "[]");
	} catch {
		return [];
	}
}
function writeQueue(items) {
	if (items.length) localStorage.setItem("bc_link_queue", JSON.stringify(items));
	else localStorage.removeItem("bc_link_queue");
}
async function flushSharedLinks() {
	const queue = readQueue();
	if (!queue.length || !connected) return;
	const rest = [];
	for (const item of queue) {
		const ans = await link.call({ save_link: item });
		if (!ans) rest.push(item);
	}
	writeQueue(rest);
}
function fillShareProjects() {
	const kept = $.shareProject.value;
	const list = [...shell.projects.values()].sort((a, b) => a.name.localeCompare(b.name));
	$.shareProject.replaceChildren(
		h("option", { value: "" }, "Inbox (no project)"),
		...list.map((p) => h("option", { value: String(p.id) }, p.name)),
	);
	if (kept && list.some((p) => String(p.id) === kept)) $.shareProject.value = kept;
}
function openShare(payload = {}) {
	const raw = payload.url || payload.text || "";
	const found = raw.match(URL_RE)?.[0]?.replace(/[.,;:!?)\]]+$/, "") || "";
	const extra = (payload.text || "").replace(found, "").trim();
	$.shareUrl.value = found || (payload.url || "").trim();
	$.shareNote.value = payload.note ?? extra;
	$.shareForm.dataset.title = (payload.title || "").trim();
	$.shareProject.value = "";
	fillShareProjects();
	$.shareWhy.textContent = "";
	if (!$.share.open) $.share.showModal();
	($.shareUrl.value ? $.shareNote : $.shareUrl).focus();
}
function checkIncomingShare() {
	const query = location.pathname === "/share" ? location.search : sessionStorage.share;
	if (!query) return;
	delete sessionStorage.share;
	if (location.pathname === "/share") history.replaceState(null, "", "/");
	const params = new URLSearchParams(query);
	openShare({
		url: params.get("url") || "",
		title: params.get("title") || "",
		text: params.get("text") || "",
	});
}
$.shareCancel.onclick = () => $.share.close();
$.shareForm.onsubmit = async (event) => {
	event.preventDefault();
	const url = $.shareUrl.value.trim();
	if (!url) return;
	const proj = +$.shareProject.value || undefined;
	const item = {
		url,
		title: $.shareForm.dataset.title || undefined,
		note: $.shareNote.value.trim() || undefined,
		source: "phone",
		project: proj,
	};
	$.shareSave.disabled = true;
	$.shareWhy.textContent = "";
	const ans = connected ? await link.call({ save_link: item }) : null;
	$.shareSave.disabled = false;
	if (ans?.Ok) {
		$.share.close();
		return;
	}
	if (ans?.Err) {
		$.shareWhy.textContent = ans.Err.message;
		return;
	}
	const queue = readQueue();
	queue.push(item);
	writeQueue(queue);
	$.share.close();
};
const webUrl = (raw) => {
	try {
		const u = new URL(raw);
		return u.protocol === "http:" || u.protocol === "https:" ? u : null;
	} catch {
		return null;
	}
};
async function loadLinks() {
	$.linksWhy.textContent = "";
	const ans = await link.call("links");
	if (ans?.Ok?.links) {
		savedLinks = ans.Ok.links.list;
		linksLoaded = true;
		later();
	} else if (ans?.Err) {
		$.linksWhy.textContent = ans.Err.message;
	}
}
function drawLinks(now) {
	const active = savedLinks.filter((x) => !x.archived);
	const query = fold($.linkFilter.value.trim());
	const shownLinks = query
		? active.filter((x) => matches(query, fold(`${x.title} ${x.author} ${x.summary || ""} ${x.body} ${x.note} ${project(x.project)} ${x.url}`)))
		: active;
	$.linkFilter.hidden = !active.length && !query;
	$.linksCount.textContent = query
		? `${count(shownLinks.length)} of ${count(active.length)}`
		: active.length ? counted(active.length, "link") : linksLoaded ? "Inbox empty" : "Loading";
	fill($.linksList, shownLinks.map((x) => ({
		key: x.id,
		url: x.url,
		title: x.title,
		author: x.author,
		body: x.body,
		note: x.note,
		summary: x.summary || "",
		projectName: x.project ? project(x.project) : "",
		noise: !!x.noise,
		saved: !!x.content_saved,
		source: x.source,
		used: x.used_in?.length || 0,
		when: x.created_at ? age(now - x.created_at) : "",
	})), (item) => {
		const parsed = webUrl(item.url);
		const host = parsed ? parsed.host.replace(/^www\./, "") : "";
		const shortUrl = parsed ? `${host}${parsed.pathname === "/" ? "" : parsed.pathname}` : item.url;
		const label = item.title || item.author || shortUrl;
		const src = item.source === "bookmarks" ? "X" : item.source === "phone" ? "Phone" : "Manual";
		const meta = [src, host, item.when].filter(Boolean).join(" \u00b7 ");
		const excerpt = item.body && item.body !== label ? item.body.slice(0, 220) : "";
		const archive = async () => {
			const ans = await link.call({ update_link: { id: item.key, archived: true } });
			if (ans?.Err) $.linksWhy.textContent = ans.Err.message;
			else if (!ans) $.linksWhy.textContent = "Not connected.";
			else $.linksWhy.textContent = "";
		};
		const titleEl = parsed
			? h("a.savedTitle", { href: parsed.href, target: "_blank", rel: "noreferrer" }, label)
			: h("strong.savedTitle", label);
		const urlEl = parsed
			? h("a.savedUrl", { href: parsed.href, target: "_blank", rel: "noreferrer" }, shortUrl)
			: h("span.savedUrl", shortUrl);
		const tags = [
			item.projectName && h("span.savedTag", item.projectName),
			item.saved && h("span.savedTag", "HTML+MD"),
			item.noise && h("span.savedTag.savedNoise", "Noise"),
		].filter(Boolean);
		return h("div.saved",
			h("div.savedHead", h("span", meta), item.used && h("span", counted(item.used, "thread"))),
			tags.length && h("div.savedTags", tags),
			titleEl,
			item.summary && h("div.savedSum", item.summary),
			item.note && h("div.savedNote", item.note),
			excerpt && h("p", excerpt),
			h("div.savedFoot", urlEl, h("button", { onclick: archive }, "Archive")),
		);
	});
	$.linksEmpty.textContent = shownLinks.length ? "" : query ? "No link matches." : linksLoaded ? "No links in the inbox yet.\nShare from X or tap + Add." : "";
	return "";
}
$.share.onclick = (e) => {
	if (e.target !== $.share) return;
	const r = $.share.getBoundingClientRect();
	if (e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom) $.share.close();
};
$.inbox.onclick = () => {
	if (showingLinks) return;
	came = true;
	history.pushState(null, "", "#links");
	route();
};
$.linksBack.onclick = $.back.onclick;
$.linkAdd.onclick = () => openShare();
$.linkFilter.oninput = () => draw();
checkIncomingShare();
fit();
route();
draw();

// A transcript as the rows that the window makes of it.

import { bytes, clock, count, counted, running, tokens, took } from "./format.js";
import { kind } from "./model.js";

const isCall = ({ content }) => content.tool && content.tool.kind !== "question";
const isEmpty = ({ content }) => (content.text ?? content.thinking)?.trim() === "";
const failures = (items) => items.filter(({ content, status }) => content.tool && status === "failed").length;

/** A kind that came after this page was written. */
export const unknown = (what) => `Not shown on the phone: ${kind(what)}`.replaceAll("_", " ");

// `view` has the keys that are `open`, `now`, and `account(id)`, which returns the name of an account and of its agent.
// A row with the same key is the same place on the screen.
export function rows({ page, live }, view) {
	const out = [];
	// Returns whether it is open.
	const add = (key, kind, more) => {
		const open = view.open.has(key);
		out.push({ key, kind, open, ...more });
		return open;
	};
	const items = [...page.items];
	const until = (ends) => {
		const at = items.findIndex(ends);
		return items.splice(0, at < 0 ? items.length : at);
	};
	let last, own;
	for (const turn of page.turns) {
		const gap = until(({ id }) => id >= turn.id);
		for (const item of gap) single(item, view, add);
		// Some agents do one piece of work by themselves in several turns, and the first names them.
		const goesOn = last?.by_agent && last.end?.outcome === "completed" && turn.at && last.end.at && turn.at - last.end.at < 60000 && ![...own, ...gap].some(({ content }) => content.user);
		own = until((item) => item.turn !== turn.id);
		whole((last = turn), goesOn, own, view, add, live.sessions);
	}
	for (const item of items) single(item, view, add);
	for (const { request, prompt, state } of live.pending) add(`p${request}`, "message", { prompt, pending: state, request });
	return out;
}

function single(item, view, add) {
	const { id, content } = item;
	const { user, text, thinking, tool, notice } = content;
	if (user) add(`m${id}`, "message", { prompt: user });
	else if (tool) add(`c${id}`, "call", { item });
	else if (notice?.said) add(`n${id}`, "said", notice.said);
	else if (notice) add(`n${id}`, "divider", { text: noted(notice, view) });
	else if ((text ?? thinking) === undefined) add(`n${id}`, "divider", { text: unknown(content) });
	else if (!isEmpty(item)) {
		const detail = (thinking ?? "").slice(0, 512).split(/\r?\n/)[0].replace(/^\*+|\*+$/g, "");
		if (text || add(`t${id}`, "fold", { label: "Thinking", detail })) add(`a${id}`, "answer", { item });
	}
}

function noted(notice, view) {
	const { switched, compacted } = notice;
	if (switched) return `Switched from ${view.account(switched.from).name} to ${view.account(switched.to).name}`;
	if (!compacted) return unknown(notice);
	const [from, to] = [compacted.before, compacted.after].map((n) => n !== null && tokens(n));
	const sizes = from && to ? `${from} to ${to}` : from ? `from ${from}` : to && `to ${to}`;
	return `Conversation compacted${sizes ? `, ${sizes} tokens` : ""}`;
}

const ENDED = { completed: "Worked for", stopped: "Stopped after", failed: "Failed after" };

function whole({ id, account, at, end, by_agent }, goesOn, all, view, add, sessions) {
	const outcome = end && kind(end.outcome);
	// A turn from before the thread names no account.
	const { name, agent } = account === null ? { name: "The agent", agent: "The agent" } : view.account(account);
	const items = all.filter((item) => !isEmpty(item));
	if (outcome === "stopped" && !items.length) return;
	if (by_agent) goesOn || add(`b${id}`, "divider", { text: `${agent} went on by itself` });
	else {
		let before = 0;
		let message = false;
		for (const { content } of items) {
			if (content.user) message = true;
			else if (!content.notice) break;
			before++;
		}
		if (message) for (const item of items.splice(0, before)) single(item, view, add);
	}

	const answers = items.filter(({ content }) => content.text);
	const answer = answers.at(-1);
	const elapsed = end && end.at && at ? end.at - at : null;
	let folded = false;
	if (end) {
		const completed = outcome === "completed";
		const calls = items.filter(({ content }) => content.tool);
		const work =
			answers.length > 1 ||
			(items.some(({ content }) => content.thinking) && !(completed && answer)) ||
			calls.some((item) => completed || (isCall(item) && item.status !== "running"));
		const verb = ENDED[outcome] ?? "Ended after";
		const label = elapsed === null ? verb.split(" ")[0] : `${verb} ${took(elapsed)}`;
		const seen = calls.flatMap(pictures).length;
		const detail = [calls.length && counted(calls.length, "call"), seen && counted(seen, "picture")].filter(Boolean).join(", ");
		if (work) folded = !add(`w${id}`, "fold", { label, detail, failed: failures(items) });
		else if (outcome === "stopped") add(`w${id}`, "said", { text: label });
	}

	for (let i = 0, to; i < items.length; i = to) {
		const item = items[i];
		for (to = i + 1; isCall(item) && to < items.length && isCall(items[to]); ) to++;
		if (!isCall(item)) {
			if (!folded || item === answer || !(item.content.text || item.content.thinking)) single(item, view, add);
			continue;
		}
		const group = items.slice(i, to);
		const many = !folded && group.length > 2 && (end || to < items.length);
		const about = { label: `Ran ${count(group.length)} calls`, detail: summary(group), failed: failures(group) };
		const closed = many && !add(`g${item.id}`, "fold", about);
		for (const call of group) {
			const shown = !folded && (!closed || call.status === "failed");
			if (shown || (call.status === "running" && (end || call.content.tool.kind === "agent"))) single(call, view, add);
		}
	}

	if (!end) return;
	if (answer || (outcome !== "failed" && (end.at || account !== null))) add(`e${id}`, "footer", { at: end.at, account: account === null ? null : name });
	if (outcome !== "failed") return;
	const { failed } = end.outcome;
	const other = sessions.find((id) => id !== account && view.account(id).agent === agent);
	const had = other ? view.account(other).name : "Another account";
	const say = FAILURES[kind(failed)] ?? (() => ["The turn failed", ""]);
	const [title, text, detail] = say(failed[kind(failed)], { name, agent, had, elapsed, told: all.some(({ content }) => !content.notice), now: view.now });
	add(`f${id}`, "failure", { title, text, detail, mark: failed.limit ? "limit" : "failed" });
}

const WORDS = { command: "command", read: "file", edit: "edit", search: "search", fetch: "page", agent: "agent", other: "other call" };

/** The pictures that came with the result of a call. */
export const pictures = ({ parts }) => parts.flatMap(({ picture }) => picture ?? []);

/** One of them in words, for they show in the window only. */
export function described({ kept: { Ok: one, Err: why }, file }) {
	const name = ["Picture", file?.split("/").at(-1)].filter(Boolean).join(" ");
	if (!one) return `${name}: ${why}`;
	const size = one.width && one.height ? `, ${one.width} x ${one.height}` : "";
	return `${name}${size}, ${bytes(one.bytes)}`;
}

function summary(group) {
	const seen = group.flatMap(pictures).length;
	const others = group.filter((item) => item.content.tool.kind !== "read" || !pictures(item).length);
	const kinds = Map.groupBy(others, ({ content }) => (content.tool.kind in WORDS ? content.tool.kind : "other"));
	const some = Object.keys(WORDS).filter((kind) => kinds.has(kind));
	const word = (kind) => counted(kinds.get(kind).length, WORDS[kind]).replace("searchs", "searches");
	return [...some.map((kind) => word(kind) + (kind === "read" ? " read" : "")), ...(seen ? [counted(seen, "picture")] : [])].join(", ");
}

// Why a turn failed: a title, what to do, and what a program said. `it` has who, when and for how long.
const FAILURES = {
	no_program: ({ path }, { agent }) => [
		`${agent} was not found`,
		`There is nothing to run at ${path}. Install ${agent}, then send your message again.`,
	],
	no_folder: ({ path }) => [`The folder ${path} is gone`, "You can read this thread. Put the folder back to go on."],
	signed_out: ({ command }, { name, agent, told }) => [
		`${name} is not signed in`,
		told ? `Run this in a terminal, then send Continue. ${agent} has your message already.` : "If you are online, run this in a terminal, then send your message again.",
		command,
	],
	limit({ name: limit, until }, { name, agent, now }) {
		let text = `${agent} did not say when it resets.`;
		if (until > now) text = `It resets at ${clock(until, now)}, in ${took(until - now)}.`;
		else if (until) text = `It reset at ${clock(until, now)}.`;
		return [`${name} reached its ${limit}`, text];
	},
	session_lost: (_, { agent }) => [
		`${agent} no longer has this conversation`,
		"Your next message starts a new one. It does not know what is above.",
	],
	no_session: (_, { name, had }) => [
		`${name} can't open this conversation`,
		`${had} had this conversation last. Choose that one to go on, or start a new thread.`,
	],
	exited({ code, signal, error }, { agent, elapsed }) {
		if (code === null && signal === null) return [`${agent} could not be started`, error];
		const [title, end] = code === null ? ["was killed", `got signal ${signal}`] : ["stopped unexpectedly", `ended with code ${code}`];
		return [`${agent} ${title}`, `The process ${end}${elapsed === null ? "" : ` after ${took(elapsed)}`}. Your next message starts it again.`, error];
	},
	daemon_stopped: (_, { agent }) => [
		`The daemon stopped while ${agent} was working`,
		"Your next message continues the conversation.",
	],
	agent: ({ message }, { agent }) => [`${agent} reported an error`, message],
};

/** What goes on right now, and whether it can be stopped. `null` when nothing does. */
export function status({ page, live }, agent, now) {
	const { activity, asks, pending, background } = live;
	const say = (text, detail = "", stop = true, mark = "working") => ({ text, detail, stop, mark });
	const what = kind(activity);
	if (what === "stopping") return say("Stopping", "", false);
	if (asks.length) {
		const [wanted, mark] = asks[0].ask.approval ? ["approval", "approval"] : ["answer", "question"];
		return say(`${agent} is waiting for your ${wanted}`, "", true, mark);
	}
	if (what === "retrying") {
		const { attempt, of, at, why } = activity.retrying;
		const when = at > now ? `in ${Math.ceil((at - now) / 1000)}s` : "now";
		const reason = why.trim().replace(/\.+$/, "");
		return say(`Retrying ${when}${of ? `, try ${attempt} of ${of}` : ""}${reason && `: ${reason}`}.`);
	}
	if (what === "compacting") return say("Compacting the conversation");
	if (what === "starting") return say(`${agent} is starting`);
	const turn = page.turns.at(-1);
	if (turn && !turn.end) {
		const waits = pending.some(({ state }) => state === "waiting") && `${agent} reads your message at its next step`;
		const call = page.items.findLast(({ id, status, content }) => id > turn.id && status === "running" && content.tool);
		return say(`Working for ${running(now - turn.at)}`, waits || call?.content.tool.label);
	}
	if (!background.length) return null;
	return say(`${count(background.length)} running in the background: ${background.join(", ")}`, "", false, "background");
}

/** What to say at the cut end of a part of a call, which is its start with a `before`, or where all of it is. */
export function hint(part) {
	if (part.total > part.bytes) {
		const cut = `Cut here: ${part.before ? `${bytes(part.before)} came before this` : `${bytes(part.bytes)} of ${bytes(part.total)} are kept`}.`;
		return part.file ? `${cut} The whole text is in ${part.file}.` : cut;
	}
	return part.format === "output" && part.file ? `Its output is in ${part.file}.` : null;
}

// The last one belongs to ordinary emoji.
const HIDDEN = /(?![ \n\t\ufe0f])[\p{Default_Ignorable_Code_Point}\p{White_Space}\p{Cc}\u2800\ufff0-\ufffb]/gu;

/** What a person allows must read as it runs. Some characters do not show, look like a space or turn the order around. */
export const visible = (text) => text.replace(HIDDEN, (c) => `\\u{${c.codePointAt(0).toString(16)}}`);

/** Opens what would fold under the eyes of somebody who reads it. `before` has the keys that were on the screen. */
export function protect(before, rows, open, following) {
	if (!before.size || (following && ![...before].some((key) => key[0] === "c" && open.has(key)))) return false;
	const first = Math.min(...[...before].filter((key) => key[0] !== "p").map((key) => key.slice(1)));
	const fresh = rows.filter(({ key }) => /^[gw]/.test(key) && !before.has(key) && key.slice(1) >= first);
	for (const { key } of fresh) open.add(key);
	return fresh.length > 0;
}

/** At most so many lines from one end, and how much is left out, in words. */
export function piece(text, lines, tail = false) {
	const most = lines * 200;
	let part = tail ? text.slice(-most) : text.slice(0, most);
	let at = tail ? part.length - part.endsWith("\n") : -1;
	for (let n = lines; n > 0 && (at = tail ? part.lastIndexOf("\n", at - 1) : part.indexOf("\n", at + 1)) >= 0; n--);
	if (at >= 0) part = tail ? part.slice(at + 1) : part.slice(0, at);
	const left = text.length - part.length;
	if (left <= 1) return [text, ""];
	const rest = tail ? text.slice(0, left) : text.slice(-left);
	const more = rest.split("\n").length - 1;
	return [part, more > 1 ? counted(more, "line") : `${count(left)} characters`];
}

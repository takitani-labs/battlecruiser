// What the daemon says about threads, folded the way `bc-proto` does it.

import { age, clock } from "./format.js";

/** The variant of a Rust enum: "idle", or the key of `{limited: ...}`. */
export const kind = (value) => (typeof value === "string" ? value : Object.keys(value ?? {})[0]);

// The lists are sorted by id, and what changes is near the end.
const find = (list, id) => list.findLastIndex((one) => one.id === id);

function put(list, value) {
	const at = list.findLastIndex(({ id }) => id <= value.id);
	const known = list[at]?.id === value.id;
	list.splice(known ? at : at + 1, known ? 1 : 0, value);
}

const floor = (page) => page.more ?? -Infinity;

export function apply(transcript, change) {
	const { page } = transcript;
	const from = floor(page);
	for (const turn of change.turns) if (turn.id >= from || find(page.turns, turn.id) >= 0) put(page.turns, turn);
	for (const item of change.items) if (item.id >= from) put(page.items, item);
	for (const id of change.removed) {
		const at = find(page.items, id);
		if (at >= 0) page.items.splice(at, 1);
	}
	if (change.live) transcript.live = change.live;
}

const encoder = new TextEncoder();

/** `false`: it does not continue what is here. Open the thread again. */
export function append(transcript, { item: id, at, text }) {
	const { page } = transcript;
	if (id < floor(page)) return true;
	const index = find(page.items, id);
	const item = page.items[index];
	const what = kind(item?.content);
	if (what !== "text" && what !== "thinking") return false;
	const before = item.content[what];
	if (encoder.encode(before).length !== at) return false;
	// Another object, so that whoever draws it sees that it changed.
	page.items[index] = { ...item, content: { [what]: before + text } };
	return true;
}

export function prepend({ page }, older) {
	page.turns.unshift(...older.turns);
	page.items.unshift(...older.items);
	page.more = older.more;
}

/** What a thread is after it was opened again: older turns that were here stay, if nothing is missing in between. */
export function reopen(before, fresh) {
	const from = floor(fresh.page);
	const last = Math.max(before?.page.turns.at(-1)?.id ?? 0, before?.page.items.at(-1)?.id ?? 0);
	if (last < from || from === -Infinity) return fresh;
	const old = (list) => list.filter(({ id }) => id < from);
	const [turns, items] = [old(before.page.turns), old(before.page.items)];
	if (!turns.length && !items.length) return fresh;
	prepend(fresh, { turns, items, more: before.page.more });
	return fresh;
}

const needsYou = ({ state }) => state === "approval" || state === "question";
const bucket = ({ closed, snoozed }) => (closed ? 2 : snoozed ? 1 : 0);
const tucked = ({ closed, snoozed }) => (closed ? closed : snoozed ? snoozed : 0);

/** Open threads first (what needs the person first, then latest to come back), then snoozed, then closed. */
export const order = (threads) =>
	[...threads].sort(
		(a, b) =>
			bucket(a) - bucket(b) ||
			tucked(b) - tucked(a) ||
			needsYou(b) - needsYou(a) ||
			b.returned - a.returned ||
			b.id - a.id,
	);

/** What to compare when somebody types some of a name: case and accents do not matter. */
export const fold = (text) =>
	text
		.toLowerCase()
		.normalize("NFD")
		.replace(/[\u0300-\u036f]/g, "")
		.replace(/[đøłı]/g, (c) => ({ đ: "d", ø: "o", ł: "l", ı: "i" })[c]);

/** Whether every word of `query` is somewhere in `text`. Both come from `fold`. */
export const matches = (query, text) => query.split(/\s+/).every((word) => text.includes(word));

/** What stands at the end of a thread in the list. `mark` is the sign and the colour of `word`. */
export function label({ state, unseen, since, returned, closed, snoozed }, now) {
	if (closed) return { word: "", time: `Closed ${age(now - closed)}` };
	const what = kind(state);
	const bold = unseen && ["failed", "background", "idle"].includes(what);
	const say = (word, mark, time = age(now - (what === "idle" ? returned : since))) => ({ word, mark, time, bold });
	if (what === "idle") {
		if (unseen) return say("Done", "done");
		return say("", undefined, snoozed ? `Snoozed ${age(now - snoozed)}` : undefined);
	}
	if (what !== "limited") return say(what[0].toUpperCase() + what.slice(1), what);
	const { until } = state.limited;
	if (until !== null && until <= now) return say("", "", "Limit over");
	return say("Limit", "limit", until === null ? "" : clock(until, now));
}

/** What people read where an account is named: its agent too when there is more than one, and never "default". */
export function names(accounts) {
	const several = new Set([...accounts.values()].map(({ agent }) => agent)).size > 1;
	return (id) => {
		const { name = "", agent } = accounts.get(id) ?? {};
		return name === "default" && agent ? agent : several && name ? `${agent} ${name}` : name;
	};
}

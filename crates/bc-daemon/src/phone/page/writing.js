// What the person writes: the draft of every thread, and the messages on their way. It outlives the connection and the
// page, and what other clients do to a draft is joined with what was typed here.

const NOTHING = { text: "", pictures: [] };
const LONGEST = 1024 * 1024;

const essence = ({ text, pictures }) => JSON.stringify([text, pictures.map(({ id }) => id)]);
const same = (a, b) => essence(a) === essence(b);
const without = (list, others) => list.filter(({ id }) => !others.some((other) => other.id === id));

/** The text of a prompt when its pictures are among `all`. It calls them by their place, and one that is gone by nothing. */
const retag = ({ text, pictures }, all) =>
	text.replace(/\[Image #(\d+)\]( ?)/g, (tag, number, space, at) => {
		const picture = pictures[number - 1];
		if (!picture) return tag;
		const place = all.findIndex(({ id }) => id === picture.id);
		if (place >= 0) return `[Image #${place + 1}]${space}`;
		return !at || /\s/.test(text[at - 1]) ? "" : space;
	});

/** One prompt after the other. */
const join = (a, b) => {
	const pictures = [...a.pictures, ...without(b.pictures, a.pictures)];
	const text = retag(b, pictures);
	return { text: a.text && text ? `${a.text}\n\n${text}` : a.text || text, pictures };
};

/** The daemon has `news` now, and here is `mine`. Both come from `was`. */
export function merge(was, mine, news) {
	const added = without(mine.pictures, was.pictures);
	const removed = without(was.pictures, mine.pictures);
	const pictures = [...without(news.pictures, [...removed, ...added]), ...added];
	const [here, there] = [mine, news].map((one) => retag(one, pictures));
	let text = here;
	if (mine.text === was.text) text = there;
	else if (news.text !== was.text && news.text !== mine.text) text = there && here ? `${there}\n\n${here}` : there || here;
	return { text, pictures };
}

/** `store` is `localStorage`, `call` is that of the connection, `id()` makes a request, `changed()` draws. */
export function writing(store, call, id, changed) {
	const load = (key) => JSON.parse(store.getItem(key));
	const keep = (key, value) => {
		try {
			if (value) store.setItem(key, JSON.stringify(value));
			else store.removeItem(key);
		} catch {
			// It is full. What is written stays in memory.
		}
	};

	// Of a draft, `mine` is on the screen, `was` is what the daemon had last, `next` is on its way there, and `why` tells
	// what went wrong.
	const drafts = new Map();
	const loaded = new Set();
	const draft = (thread) => {
		if (!drafts.has(thread)) drafts.set(thread, load(`draft${thread}`) ?? { mine: NOTHING, was: NOTHING, next: null, why: "" });
		return drafts.get(thread);
	};
	const put = (thread, more) => {
		const d = Object.assign(draft(thread), more);
		keep(`draft${thread}`, (d.next || !same(d.mine, d.was)) && d);
		changed();
	};
	const take = (thread, news) => {
		const { mine, was, next } = draft(thread);
		put(thread, { mine: next && same(next, news) ? mine : merge(was, mine, news), was: news, next: null });
	};

	const save = async (thread) => {
		const { mine, was, next } = draft(thread);
		if (next || same(mine, was) || mine.text.length > LONGEST || waiting.some((one) => one.thread === thread)) return;
		put(thread, { next: mine });
		const answer = await call({ save_draft: { place: { thread }, was, prompt: mine } });
		if (!answer || draft(thread).next !== mine) return;
		if (answer.Err) return put(thread, { next: null });
		take(thread, answer.Ok.draft ?? mine);
		save(thread);
	};

	// Messages, and messages that are asked back, that nobody said anything about yet. Each has a key of its own, so that
	// two tabs do not write over each other. The key tells which one was first.
	const keys = Object.keys(store).filter((key) => /^sent\d/.test(key));
	let waiting = keys.sort().map((key) => load(key)).filter(Boolean);
	// `lost()` says whether the connection ended before the daemon showed what it has now.
	const deliver = async (one, lost) => {
		const { thread, what, prompt, again } = one;
		const { send } = what;
		const answer = await call(what);
		if (!answer || answer.Err?.code === "stopping" || (await lost?.())) return;
		waiting = waiting.filter((other) => other !== one);
		const d = draft(thread);
		// Who asks a second time cannot know who has the message. It is better to have it twice than not at all.
		const mine = (send ? answer.Err : answer.Ok || again) ? join(prompt, d.mine) : d.mine;
		const was = send && answer.Ok && same(d.was, send.was) ? NOTHING : d.was;
		put(thread, { mine, was, why: (send && answer.Err?.message) || d.why });
		keep(one.key);
		save(thread);
	};
	const begin = (thread, what, prompt) => {
		const one = { key: `sent${Date.now()}.${id()}`, thread, what, prompt };
		waiting.push(one);
		keep(one.key, one);
		deliver(one);
	};

	return {
		draft,
		loaded: (thread) => loaded.has(thread),
		save,
		// The messages of a thread that are on their way.
		waiting: (thread) => waiting.filter((one) => one.thread === thread && one.what.send).map(({ what }) => what.send),
		type: (thread, mine, why = "") => put(thread, { mine, why }),
		// The draft of a thread that is open, now and when the connection is back.
		async load(thread) {
			loaded.delete(thread);
			const answer = await call({ draft: { place: { thread } } });
			if (!answer?.Ok) return;
			loaded.add(thread);
			take(thread, answer.Ok.draft);
			save(thread);
		},
		news({ place: { thread }, prompt }) {
			if (drafts.has(thread)) take(thread, prompt);
		},
		send(thread, account, reply) {
			const { mine: current, was, next } = draft(thread);
			if (reply && (!loaded.has(thread) || !same(current, NOTHING))) return;
			const mine = reply ? { text: reply, pictures: [] } : current;
			if (!mine.text.trim() && !mine.pictures.length) return;
			if (new TextEncoder().encode(mine.text).length > LONGEST)
				return put(thread, { why: "This text is too long to send. Put it in a file and name the file." });
			begin(thread, { send: { request: id(), thread, account, was: next ?? was, prompt: mine } }, mine);
			put(thread, { mine: NOTHING, why: "" });
		},
		takeBack(thread, { request, prompt }) {
			if (!waiting.some(({ what }) => what.take_back?.request === request)) begin(thread, { take_back: { thread, request } }, prompt);
		},
		// The connection is back: first what was on its way. The daemon knows a message that it already has.
		resume(lost) {
			loaded.clear();
			for (const one of waiting) deliver(Object.assign(one, { again: true }), lost);
		},
	};
}

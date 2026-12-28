// The connection to the daemon. It comes back by itself, and whoever calls learns whether there was an answer.

const PATIENCE = 8000;

// `open()` makes a socket, and `hello()` what to say first. `on` hears `open()`, `lost()`, `push(kind, value)` and
// `failed(code)`: the door stayed closed.
export function connect(open, hello, on) {
	let [socket, timer, pause, next, heard] = [null, null, 500, 1, 0];
	let calls = new Map();

	const say = (message) => socket.send(JSON.stringify(message));

	const wait = (ms, f) => {
		clearTimeout(timer);
		timer = setTimeout(f, ms);
	};

	const lose = (event) => {
		const [old, asked, silent] = [socket, calls, !heard];
		[socket, calls, heard] = [null, new Map(), 0];
		old.onopen = old.onmessage = old.onclose = null;
		old.close();
		clearTimeout(timer);
		if (!document.hidden) wait(pause, begin);
		pause = Math.min(pause * 2, PATIENCE);
		if (silent) on.failed(event?.code);
		else on.lost();
		for (const answer of asked.values()) answer(null);
	};

	const begin = () => {
		socket = open();
		socket.onopen = () => {
			say({ hello: hello() });
			on.open();
		};
		socket.onclose = lose;
		socket.onmessage = ({ data }) => {
			clearTimeout(timer);
			heard = Date.now();
			const message = JSON.parse(data);
			const [kind, value] = typeof message === "string" ? [message] : Object.entries(message)[0];
			// Several messages can come at once. Who waits for an answer goes on before what came after it is heard.
			if (kind === "reply") {
				calls.get(value.id)?.(value.result);
				calls.delete(value.id);
				pause = 500;
			} else queueMicrotask(() => on.push(kind, value));
		};
		wait(PATIENCE, lose);
	};

	/** `{ Ok }` or `{ Err }`, or `null` when the connection ended before the answer: it may have happened or not. */
	const call = (what) =>
		new Promise((answer) => {
			if (socket?.readyState !== 1) return answer(null);
			calls.set(next, answer);
			say({ call: { id: next++, call: what } });
		});

	/** A phone that slept does not learn that its connection is gone. */
	const check = (after = 0) => {
		if (!socket) return begin();
		if (!heard || Date.now() - heard < after) return;
		heard = Date.now();
		// A large answer may be on its way, and nobody hears of it before all of it is here. This ends before the next check.
		wait(after && calls.size ? 25_000 : 3000, lose);
		call({ close: { thread: 0 } });
	};

	begin();
	return { call, check };
}

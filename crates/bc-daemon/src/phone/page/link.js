// The connection to the daemon. It comes back by itself, and whoever calls learns whether there was an answer.

const PATIENCE = 8000;

// `open()` makes a socket. `on` hears `open()`, `lost()`, `push(kind, value)` and `failed()`: nobody answered the door.
export function connect(open, hello, on) {
	let [socket, timer, pause, next, heard] = [null, null, 500, 1, 0];
	let calls = new Map();

	const say = (message) => socket.send(JSON.stringify(message));

	const wait = (ms, f) => {
		clearTimeout(timer);
		timer = setTimeout(f, ms);
	};

	const lose = () => {
		const [old, asked, silent] = [socket, calls, !heard];
		[socket, calls, heard] = [null, new Map(), 0];
		old.onopen = old.onmessage = old.onclose = null;
		old.close();
		clearTimeout(timer);
		if (!document.hidden) wait(pause, begin);
		pause = Math.min(pause * 2, PATIENCE);
		if (silent) on.failed();
		else on.lost();
		for (const answer of asked.values()) answer(null);
	};

	const begin = () => {
		socket = open();
		socket.onopen = () => {
			say({ hello });
			on.open();
		};
		socket.onclose = lose;
		socket.onmessage = ({ data }) => {
			if (!heard) clearTimeout(timer);
			heard = Date.now();
			const [[kind, value]] = Object.entries(JSON.parse(data));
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
	const check = async (after = 0) => {
		if (!socket) return begin();
		if (!heard || Date.now() - heard < after) return;
		const asked = socket;
		heard = Date.now();
		wait(3000, () => asked === socket && lose());
		if (await call({ close: { thread: 0 } })) clearTimeout(timer);
	};

	begin();
	return { call, check };
}

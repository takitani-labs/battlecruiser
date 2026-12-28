// Markdown into a tree, as the window reads it: CommonMark with tables, strikethrough and tasks. HTML stays text.
// An agent wrote it, so every step takes time in proportion to its length.

const DEPTH = 32;
const QUOTE = /^ {0,3}> ?/;
const ITEM = /^ {0,3}(?:([-+*])|(\d{1,9})([.)]))(?: {1,4}(?=\S)| (?= )| ?$)/;
const TASK = /^ *\[([ x])\](?: |$)/i;
const RULE = /^ {0,3}([-*_])(?: *\1){2,} *$/;
const FENCE = /^( {0,3})(?:(`{3,})[^`]*|(~{3,}).*)$/;
const HEADING = /^ {0,3}(#{1,6})(?= |$)/;
const TAG = String.raw`<(?:\/[a-z][a-z\d-]*\s*|[a-z][a-z\d-]*(?:\s+[a-z_:][\w.:-]*(?:\s*=\s*(?:[^\s"'=<>\x60]+|'[^']*'|"[^"]*"))?)*\s*\/?)>`;
const HTML = [
	[/^ {0,3}<!--/, /-->/],
	[/^ {0,3}<\/?(?:center|details|div|h[1-6r]|li|ol|p|summary|table|t[dhr]|ul)(?: |\/?>|$)/i],
];
const ALONE = new RegExp(`^ {0,3}${TAG} *$`, "i");

const isBlank = (line) => !line.trim();

// Tabs in front of the text reach to the next multiple of four.
function spaces(line) {
	const [head] = /^(?:[\s>]|[-+*](?=\s)|\d+[.)](?=\s))*/.exec(line);
	if (!head.includes("\t")) return line;
	let out = "";
	for (const c of head) out += c === "\t" ? " ".repeat(4 - (out.length % 4)) : c;
	return out + line.slice(head.length);
}

/** Blocks with `at`, where their first line starts. */
export function parse(source) {
	const root = [];
	const refs = new Map();
	const later = [];
	// The quotes and items that go on, and the block that takes the next line.
	const open = [];
	let leaf = null;
	let [above, start] = [0, 0];

	const runs = (text) => {
		later.push([text, []]);
		return later.at(-1)[1];
	};
	const inside = () => open.at(-1)?.blocks ?? root;
	const add = (block) => {
		if (!open.length) block.at = start;
		inside().push(block);
		return block;
	};
	const begin = (kind, lines, more) => {
		leaf = { block: add({ kind }), lines, ...more };
	};

	const finish = () => {
		const { block, lines } = leaf ?? {};
		if (leaf?.html) addresses([{ parts: [lines.join("\n")] }], (block.runs = []));
		else if (block?.kind === "paragraph") {
			const text = define(lines.join("\n"), refs);
			block.runs = runs(text.trimEnd());
			if (isBlank(text)) {
				inside().pop();
				// The next item begins another list.
				if (inside().at(-1)?.mark) inside().at(-1).mark = null;
			}
		} else if (block?.kind === "code") {
			if (!leaf.fence) while (isBlank(lines.at(-1))) lines.pop();
			block.text = [...lines, ""].join("\n");
		}
		leaf = null;
	};
	const close = (depth) => {
		finish();
		open.length = depth;
	};

	const line = (whole) => {
		let rest = spaces(whole);
		let depth = 0;
		for (; depth < open.length; depth++) {
			const { kind, indent, blocks } = open[depth];
			const there = isBlank(rest) ? blocks.length : rest.search(/\S/) >= indent;
			const width = kind === "quote" ? QUOTE.exec(rest)?.[0].length : there && indent;
			if (!width) break;
			rest = rest.slice(width);
		}
		const all = depth === open.length;
		const blank = isBlank(rest);

		if (all && (leaf?.html || leaf?.block.kind === "code")) {
			const { fence, lines, html } = leaf;
			const end = rest.trim();
			if (fence) {
				if (!/^ {4}/.test(rest) && end.length >= fence.length && end === fence[0].repeat(end.length)) return finish();
				if (!depth) rest = whole;
				return lines.push(rest.slice(Math.min(leaf.indent, rest.search(/[^ ]|$/))));
			}
			if (html ? html[1] || !blank : blank || /^ {4}/.test(rest)) {
				lines.push(html ? rest : rest.slice(4));
				if (html?.[1]?.test(rest)) finish();
				return;
			}
			finish();
		}

		// A paragraph also goes on in a line that lacks the marks of its containers.
		let flows = leaf?.block.kind === "paragraph" && !leaf.html;
		for (let text = flows && all; ; text = flows = false) {
			if (isBlank(rest)) return close(depth);
			if (/^ {4}/.test(rest)) {
				if (flows) break;
				close(depth);
				return begin("code", [rest.slice(4)]);
			}
			const quote = depth < DEPTH && QUOTE.exec(rest);
			if (quote) {
				close(depth++);
				rest = rest.slice(quote[0].length);
				open.push(add({ kind: "quote", blocks: [] }));
				continue;
			}
			if (text && /^ {0,3}(?:=+|-+) *$/.test(rest)) {
				const title = define(leaf.lines.join("\n"), refs).trimEnd();
				if (title) {
					Object.assign(leaf.block, { kind: "heading", level: rest.includes("=") ? 1 : 2, runs: runs(title) });
					leaf = null;
					return;
				}
			}
			if (RULE.test(rest)) {
				close(depth);
				return add({ kind: "rule" });
			}
			const item = depth < DEPTH && ITEM.exec(rest);
			if (item && (!text || (item[1] || +item[2] === 1) && !isBlank(rest.slice(item[0].length)))) {
				const [{ length }, bullet, number, after] = item;
				close(depth++);
				rest = rest.slice(length);
				const task = TASK.exec(rest);
				if (task) rest = rest.slice(task[0].length);
				let list = inside().at(-1);
				if (!list?.mark || list.mark !== (bullet ?? after))
					list = add({ kind: "list", mark: bullet ?? after, start: bullet ? null : +number, blocks: [] });
				open.push({ kind: "item", task: task && task[1] !== " ", blocks: [], indent: length + !item[0].endsWith(" ") });
				list.blocks.push(open.at(-1));
				if (task && !isBlank(rest)) break;
				continue;
			}
			const heading = HEADING.exec(rest);
			if (heading) {
				close(depth);
				const title = rest.slice(heading[0].length).trim().replace(/(?:^| )#+$/, "");
				return add({ kind: "heading", level: heading[1].length, runs: runs(title.trimEnd()) });
			}
			const fence = FENCE.exec(rest);
			if (fence) {
				close(depth);
				return begin("code", [], { fence: fence[2] ?? fence[3], indent: fence[1].length });
			}
			const html = HTML.find(([first]) => first.test(rest)) ?? (!flows && ALONE.test(rest) && []);
			if (html) {
				close(depth);
				begin("paragraph", [rest], { html });
				if (html[1]?.test(rest)) finish();
				return;
			}
			const { block, lines } = leaf ?? {};
			if (block?.rows && depth === open.length) return block.rows.push(row(rest));
			// This line may make a table of the one above it.
			const align = text && columns(rest);
			const head = lines?.at(-1);
			if (!align || (lines.length > 1 && head[0] !== "|") || cells(head).length !== align.length) break;
			lines.pop();
			finish();
			leaf = { block: add({ kind: "table", align, rows: [] }) };
			leaf.block.at &&= above;
			return leaf.block.rows.push(row(head));
		}
		if (leaf?.block.kind !== "paragraph" || leaf.html) {
			close(depth);
			begin("paragraph", []);
		}
		leaf.lines.push(rest.trimStart());
	};
	const row = (text) => cells(text).slice(0, leaf.block.align.length).map(runs);

	const breaks = /\r\n|\r|\n/g;
	for (let after; start < source.length; [above, start] = [start, after]) {
		const end = breaks.exec(source);
		after = end ? breaks.lastIndex : source.length;
		line(source.slice(start, end ? end.index : after));
	}
	finish();
	for (const [text, out] of later) inline(text, refs, out);
	return root;
}

function columns(line) {
	if (!line.includes("|") || /[^ |:-]/.test(line)) return null;
	const all = cells(line);
	if (!all.every((cell) => /^:?-+:?$/.test(cell))) return null;
	return all.map((cell) => ["none", "left", "right", "center"][(cell[0] === ":") + 2 * cell.endsWith(":")]);
}

function cells(line) {
	const out = [""];
	for (const [part] of line.trim().replace(/^\|/, "").matchAll(/[^\\|]+|\\[^]?|\|/g)) {
		if (part === "|") out.push("");
		else out[out.length - 1] += part === "\\|" ? "|" : part;
	}
	if (!out.at(-1)) out.pop();
	return out.map((cell) => cell.trim());
}

const ESCAPE = String.raw`\\([!-\/:-@[-\x60{-~\n])`;
const ENTITY = String.raw`&(?:#(\d{1,7})|#x([\da-f]{1,6})|([a-z]\w{1,31}));`;
const TITLE = String.raw`(?:"(?:[^"\\]|\\[^])*"|'(?:[^'\\]|\\[^])*'|\((?:[^()\\]|\\[^])*\))`;
const ANGLE = String.raw`<((?:[^<>\n\\]|\\.)*)>`;
const LABEL = String.raw`\[((?:[^[\]\\]|\\[^]){1,999})\]`;

const NAMED = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'", nbsp: "\xa0" };
function entity(all, decimal, hex, name) {
	if (name) return NAMED[name] ?? all;
	const code = decimal ? +decimal : parseInt(hex, 16);
	return code && code < 0x110000 && (code < 0xd800 || code > 0xdfff) ? String.fromCodePoint(code) : "\ufffd";
}
const ESCAPES = new RegExp(`${ESCAPE}|${ENTITY}`, "gi");
const plain = (text) => text.replace(ESCAPES, (all, escaped, ...rest) => escaped ?? entity(all, ...rest));
// Many links can lead to one address, and each keeps a copy of it.
const address = (text) => (text.length < 2000 && /^(?:https?|mailto):./i.test(text) ? text : null);
const name = (label) => label.trim().replace(/\s+/g, " ").toLowerCase();

const match = (pattern, text, at) => {
	pattern.lastIndex = at;
	return pattern.exec(text);
};

const DEFINITION = new RegExp(`${LABEL}:[ \\t]*(?:\\n[ \\t]*)?(?:${ANGLE}|([^\\s<()]\\S*))(?:(?:[ \\t]*\\n[ \\t]*|[ \\t]+)${TITLE})?[ \\t]*(?:\\n|$)`, "y");

// Takes every `[label]: address "title"` from the front of a paragraph.
function define(text, refs) {
	let at = 0;
	for (let found; text[at] === "[" && (found = match(DEFINITION, text, at)); at = DEFINITION.lastIndex) {
		const key = name(found[1]);
		if (!refs.has(key)) refs.set(key, plain(found[2] ?? found[3]));
	}
	return text.slice(at);
}

const BEGIN = new RegExp(`\\(\\s*(?:${ANGLE})?`, "y");
const END = new RegExp(`(?:\\s+${TITLE})?\\s*\\)`, "y");

// The `(address "title")` that starts at `at`, and where it ends.
function target(text, at) {
	let to = match(BEGIN, text, at)[1];
	at = BEGIN.lastIndex;
	if (to === undefined) {
		const from = at;
		let depth = 0;
		for (; text[at] > " "; at++) {
			if (text[at] === "\\" && text[at + 1] > " ") at++;
			else if (text[at] === "(" && ++depth > DEPTH) return null;
			else if (text[at] === ")" && --depth < 0) break;
		}
		if (depth > 0) return null;
		to = text.slice(from, at);
	}
	return match(END, text, at) && { to: plain(to), end: END.lastIndex };
}

const TOKEN = new RegExp(
	`${ESCAPE}|(\`+)|(\\*+|_+|~+)|(!?\\[)|(\\])|<([a-z][a-z\\d+.-]{1,31}:[^\\s<>]*|[\\w.!#$%&'*+/=?^{|}~-]+@[a-z\\d][a-z\\d.-]*)>|${ENTITY}|${TAG}|[^\\\\\`*_~[\\]!<&\\n]+|[^]`,
	"iy",
);
const SECOND = new RegExp(LABEL, "y");
const STYLES = ["bold", "italic", "strike", "code", "link"];

// Fills `out` with runs: `text` in one style, of which only what applies is there.
function inline(text, refs, out) {
	// A mark reaches from after the text of its first node to before that of its last one.
	const nodes = [];
	const node = (text, more) => nodes.push({ text, begin: [], end: 0, ...more });
	const brackets = [];
	const marks = [];
	const unclosed = new Set();
	let linked = -1;

	for (let at = 0, end; at < text.length; at = end) {
		const [all, escaped, tick, mark, bracket, close, url, ...rest] = match(TOKEN, text, at);
		end = TOKEN.lastIndex;
		if (escaped) node(escaped);
		else if (tick) {
			const to = !unclosed.has(tick) && match(new RegExp(`(?<!\`)${tick}(?!\`)`, "g"), text, end);
			if (to) {
				const code = text.slice(end, to.index).replaceAll("\n", " ");
				node(/^ .* $/.test(code) && code.trim() ? code.slice(1, -1) : code, { code: true });
				end = to.index + tick.length;
			} else {
				unclosed.add(tick);
				node(tick);
			}
		} else if (mark) {
			const [c] = mark;
			const before = [...text.slice(Math.max(0, at - 2), at)].at(-1) ?? " ";
			const [after = " "] = text.slice(end, end + 2);
			const [signBefore, signAfter] = [before, after].map((c) => /\p{P}|\p{S}/u.test(c));
			const [gapBefore, gapAfter] = [before, after].map((c) => !c.trim());
			const left = !gapAfter && (!signAfter || gapBefore || signBefore);
			const right = !gapBefore && (!signBefore || gapAfter || signAfter);
			const free = c === "*" || mark === "~~";
			const opens = mark === "~~" ? !gapAfter : left && (free || !right || signBefore);
			node(mark);
			if (c !== "~" || mark.length < 3)
				marks.push({ node: nodes.at(-1), c, size: mark.length, opens, closes: right && (free || !left || signAfter) });
		} else if (bracket) {
			node(bracket);
			brackets.push({ node: nodes.at(-1), at, end, marks: marks.length });
		} else if (close) {
			const from = brackets.pop();
			const image = from?.node.text === "![";
			let link = null;
			if (image || from?.at > linked) {
				if (text[end] === "(") link = target(text, end);
				if (!link && refs.size) {
					const label = match(SECOND, text, end);
					const to = refs.get(name(label?.[1] ?? text.slice(from.end, Math.min(at, from.end + 1000))));
					if (to !== undefined) link = { to, end: label ? SECOND.lastIndex : end + 2 * text.startsWith("[]", end) };
				}
			}
			if (link) {
				pair(marks.splice(from.marks));
				from.node.text = "";
				from.node.begin.push({ link: address(link.to) });
				node("", { end: 1 });
				if (!image) linked = from.at;
				({ end } = link);
			} else node("]");
		} else if (url) node(url, { link: address(url) });
		else if (all === "\n") {
			const last = nodes.at(-1);
			if (last && !last.code) last.text = last.text.trimEnd();
			node("\n");
		} else node(all[0] === "&" && all[1] ? entity(all, ...rest) : all);
	}
	pair(marks);

	const styles = [{}];
	const all = [];
	for (const { text, begin, end, code, link } of nodes) {
		styles.length -= end;
		const style = styles.at(-1);
		if (text) {
			const own = { ...style, ...(code && { code }), ...(link !== undefined && { link }) };
			const last = all.at(-1);
			if (!code && last && STYLES.every((name) => last[name] === own[name])) last.parts.push(text);
			else all.push({ ...own, parts: [text] });
		}
		for (const mark of begin.reverse()) styles.push({ ...styles.at(-1), ...mark });
	}
	addresses(all, out);
}

// Finds who opens and who closes among `*`, `_` and `~`.
function pair(marks) {
	const open = [];
	// Below this there is nobody who could open for such a closer.
	const floors = new Map();
	for (const closer of marks) {
		const { c, size, node } = closer;
		const key = `${c}${closer.opens}${c === "~" ? size : size % 3}`;
		while (closer.closes && node.text) {
			const fits = (other) =>
				other.c === c && (c === "~" ? other.size === size : !(other.closes || closer.opens) || (other.size + size) % 3 || !(size % 3));
			const floor = floors.get(key) ?? 0;
			let at = open.length - 1;
			while (at >= floor && !fits(open[at])) at--;
			if (at < floor) {
				floors.set(key, open.length);
				break;
			}
			const first = open[at].node;
			open.length = at + 1;
			for (const [key, floor] of floors) floors.set(key, Math.min(floor, at));
			const used = Math.min(2, first.text.length, node.text.length);
			first.text = first.text.slice(used);
			node.text = node.text.slice(used);
			first.begin.push({ [c === "~" ? "strike" : used === 2 ? "bold" : "italic"]: true });
			node.end++;
			if (!first.text) open.pop();
		}
		if (closer.opens && node.text) open.push(closer);
	}
}

// Addresses that stand in the text lead there too.
function addresses(runs, out) {
	const free = ({ code, link }) => !code && !link;
	for (let i = 0; i < runs.length; ) {
		const some = [];
		do {
			const { parts, ...style } = runs[i];
			some.push({ ...style, text: parts.join("") });
		} while (free(runs[i++]) && i < runs.length && free(runs[i]));
		if (some[0].link) {
			out.push(some[0]);
			continue;
		}
		const cuts = [];
		const text = some.map((r) => r.text).join("");
		const web = /https?:\/\//g;
		for (let m; (m = web.exec(text)); ) {
			let end = web.lastIndex, round = 0, square = 0;
			for (; end < text.length; end++) {
				const c = text[end];
				if (/[\s\x85<>"`]/.test(c)) break;
				if (c === "(") round++;
				if (c === "[") square++;
				if ((c === ")" && !round--) || (c === "]" && !square--)) break;
			}
			web.lastIndex = end;
			while (".,;:!?'".includes(text[end - 1])) end--;
			const link = text.slice(m.index, end);
			if (!link.endsWith("://") && address(link)) cuts.push({ to: m.index }, { to: end, link });
		}
		cuts.push({ to: Infinity });
		let [at, next] = [0, 0];
		for (const { text, ...style } of some) {
			for (let from = 0; from < text.length; ) {
				while (cuts[next].to <= at) next++;
				const { to, link } = cuts[next];
				const part = text.slice(from, from + to - at);
				out.push({ ...style, text: part, ...(link && { link }) });
				from += part.length;
				at += part.length;
			}
		}
	}
}

// Goes over the end of no line, so that each is looked at once. No letter is in front of a definition.
const DEFINES = /(?:^|[\n\r])[^a-z[\n\r]*\[[^\]\n\r]*\]:/i;

/** Reads a text that grew. `keep` of the blocks that were `shown` stay, and the `fresh` ones follow. */
export function grow({ source = "", blocks = [] }, text) {
	// Only the last two can change, unless a definition far below turns earlier text into a link.
	const keep = text.startsWith(source) && !DEFINES.test(text) ? Math.max(0, blocks.length - 2) : 0;
	const from = keep && blocks[keep].at;
	const fresh = parse(text.slice(from)).map((block) => ({ ...block, at: block.at + from }));
	return { source: text, keep, fresh, blocks: [...blocks.slice(0, keep), ...fresh] };
}

/** Where a link leads: its address, and its host unless the text already is the address. `null`: nowhere. */
export function lead(text, link) {
	if (!/^https?:/i.test(link) || !URL.canParse(link)) return null;
	const { href, host } = new URL(link);
	return { href, host: text === link && text.split(/[/?#]+/)[1] === host ? "" : host };
}

// What the page is made of. Text only ever becomes a text node, and an address only the `href` of a link.

import { grow, lead } from "./markdown.js";

/** `h("button.more", { onclick }, "Show", el)`. What is empty or false is left out. */
export function h(what, ...rest) {
	const [name, ...classes] = what.split(".");
	const el = document.createElement(name);
	el.className = classes.join(" ");
	if (name === "button") el.type = "button";
	for (const part of rest.flat(3))
		if (part?.constructor === Object) Object.assign(el, part);
		else if (part) el.append(part);
	return el;
}

const equal = (a, b) => Object.keys({ ...a, ...b }).every((key) => a[key] === b[key]);

/** Makes `el` show `rows`. What did not change stays as it is, and `draw(row, old)` makes the rest. */
export function fill(el, rows, draw) {
	const held = el.held ?? new Map();
	el.held = new Map(rows.map((row) => [row.key, { row }]));
	for (const [key, { el: old }] of held) if (!el.held.has(key)) old.remove();
	let last = null;
	for (const [key, one] of el.held) {
		const old = held.get(key);
		one.el = old && equal(old.row, one.row) ? old.el : draw(one.row, old?.el);
		one.el.key = key;
		if (old && old.el !== one.el) old.el.replaceWith(one.el);
		const at = last ? last.nextSibling : el.firstChild;
		if (at !== one.el) el.insertBefore(one.el, at);
		last = one.el;
	}
}

const inline = (runs) =>
	runs.map((run, i) => {
		let el = run.text;
		for (const [style, name] of [["code", "code"], ["strike", "s"], ["italic", "em"], ["bold", "strong"]])
			if (run[style]) el = h(name, el);
		const to = run.link && lead(run.text, run.link);
		if (!to) return el;
		const host = runs[i + 1]?.link !== run.link && to.host;
		return [h("a", { href: to.href, target: "_blank", rel: "noreferrer noopener" }, el), host && h("small", ` ${host}`)];
	});

const DRAW = {
	paragraph: ({ runs }) => h("p", inline(runs)),
	heading: ({ level, runs }) => h(`h${level}`, inline(runs)),
	quote: ({ blocks }) => h("blockquote", blocks.map(draw)),
	list: ({ start, blocks }) => (start === null ? h("ul", blocks.map(draw)) : h("ol", { start }, blocks.map(draw))),
	item: ({ task, blocks }) => h(task === null ? "li" : "li.task", task !== null && (task ? "\u2611 " : "\u2610 "), blocks.map(draw)),
	code: ({ text }) => h("pre", text),
	rule: () => h("hr"),
	table: ({ align, rows }) =>
		h("div.wide", h("table", rows.map((row, i) => h("tr", row.map((runs, at) => h(`${i ? "td" : "th"}.${align[at]}`, inline(runs))))))),
};
const draw = (block) => DRAW[block.kind](block);

/** Shows Markdown in `el`, which may hold the start of it already. */
export function markdown(el, text) {
	el.shown = grow(el.shown ?? {}, text);
	while (el.childNodes.length > el.shown.keep) el.lastChild.remove();
	el.append(...el.shown.fresh.map(draw));
}

/** A diff with a colour for what came and what went. */
export function diff(text) {
	const parts = [];
	for (const line of text.split("\n")) {
		const name = { "+": ".add", "-": ".del", "@": ".hunk" }[line[0]] ?? "";
		if (parts.at(-1)?.name === name) parts.at(-1).lines.push(line);
		else parts.push({ name, lines: [line] });
	}
	return parts.map(({ name, lines }) => h(`div${name}`, lines.join("\n")));
}

/** The address of a picture that came in base64. A browser looks at the bytes to learn which kind of picture it is. */
export const picture = (data) => `data:image/png;base64,${data}`;

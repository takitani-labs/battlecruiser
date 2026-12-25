// What an agent asks, on a card: an approval, or questions one after the other.

import { h } from "./dom.js";
import { unknown, visible } from "./rows.js";

const picked = ({ multi }, { picks, own }) => (own.trim() ? [...(multi ? picks : []), own] : picks);

/** What the person did on the card of `ask` so far. */
export const begin = ({ id, ask }) => ({ at: 0, parts: ask.questions?.map((_, i) => ({ picks: [], own: sessionStorage[`${id}.${i}`] ?? "" })), since: performance.now(), turn: 0 });

/** `answer(what)` sends it, and `later()` draws the card again. */
export function card({ id, ask }, state, answer, later) {
	const { approval, questions } = ask;
	const button = (name, text, onclick, disabled = state.busy) =>
		h(name, { disabled }, text, {
			// The keyboard stays, so that nothing moves away from under the finger.
			onmousedown: (event) => event.preventDefault(),
			onclick() {
				// What appears under a finger was not chosen by it.
				if (performance.now() - state.since < 400) return;
				onclick();
				state.turn++;
				later();
			},
		});
	const below = state.why && h("p.fault", state.why);
	if (approval)
		return h("div", h("strong.mark.approval", visible(approval.title)), approval.reason && h("p", visible(approval.reason)), h("pre", visible(approval.subject)),
			h("div.buttons", button("button", "Deny", () => answer("deny")), button("button.primary", "Allow", () => answer("allow"))), below);

	if (!questions) return h("div", h("p", unknown(ask)), h("p", "Answer it on the computer."));
	const [question, part] = [questions[state.at], state.parts[state.at]];
	const decline = button("button", "Don't answer", () => answer("deny"));
	if (!question) return h("div", decline, below);
	const last = state.at === questions.length - 1;
	const go = (step) => {
		if (step > 0 && last) return answer({ choices: questions.map((one, i) => picked(one, state.parts[i])) });
		state.at += step;
		state.since = performance.now();
	};
	const choose = (label) => {
		const { picks } = part;
		if (question.multi) part.picks = picks.includes(label) ? picks.filter((one) => one !== label) : [...picks, label];
		else {
			Object.assign(part, { picks: [label], own: "" });
			go(1);
		}
	};
	const none = () => state.busy || !picked(question, part).length;
	const next = button("button.primary", last ? "Answer" : "Next", () => go(1), none());
	const own = h("textarea", { rows: 1, placeholder: question.choices.length ? "Something else" : "Your answer", value: part.own });
	own.oninput = () => {
		sessionStorage[`${id}.${state.at}`] = part.own = own.value;
		next.disabled = none();
	};
	return h("div", questions.length > 1 && h("small", `Question ${state.at + 1} of ${questions.length}`), h("strong.mark.question", question.header), h("p", question.text),
		question.choices.map(({ label, text, preview }) => [
			button(part.picks.includes(label) ? "button.choice.picked" : "button.choice", [h("span", label), h("small", text)], () => choose(label)),
			preview && h("details", h("summary", "Preview"), h("pre", preview)),
		]),
		!question.choices_only && own, h("div.buttons", decline, state.at > 0 && button("button", "Back", () => go(-1)), next), below);
}

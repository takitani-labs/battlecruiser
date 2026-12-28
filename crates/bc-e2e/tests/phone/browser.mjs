// As much of a browser as the page for a phone needs. A row is 50 high, and 100 more for each body that is open in it.
// The screen is 500 high, and whatever would read text as HTML throws.

const never = () => {
  throw new Error("text was about to become HTML");
};
const VOID = new Set(["meta", "link", "input", "img", "hr"]);

class Text {
  constructor(data) {
    this.data = String(data);
  }
  get textContent() {
    return this.data;
  }
}

class Element {
  constructor(name) {
    Object.assign(this, { name, childNodes: [], className: "", hidden: false, style: {}, dataset: {}, parentNode: null });
    if (name === "input" || name === "textarea") this.value = "";
    if (name === "textarea") {
      let held = "";
      const set = (text) => {
        this.sets = (this.sets ?? 0) + 1;
        held = text.replace(/\r\n?/g, "\n");
      };
      Object.defineProperty(this, "value", { get: () => held, set });
    }
  }
  get children() {
    return this.childNodes.filter((node) => node instanceof Element);
  }
  get firstChild() {
    return this.childNodes[0] ?? null;
  }
  get lastChild() {
    return this.childNodes.at(-1) ?? null;
  }
  get nextSibling() {
    const all = this.parentNode?.childNodes ?? [];
    return all[all.indexOf(this) + 1] ?? null;
  }
  get textContent() {
    return this.childNodes.map((node) => node.textContent).join("");
  }
  set textContent(text) {
    this.replaceChildren(...(text === "" || text === null || text === undefined ? [] : [text]));
  }
  append(...nodes) {
    for (const node of nodes) this.insertBefore(node, null);
  }
  insertBefore(node, before) {
    const child = node instanceof Element || node instanceof Text ? node : new Text(node);
    if (child === before) return;
    child.remove?.();
    const at = before ? this.childNodes.indexOf(before) : this.childNodes.length;
    if (at < 0) throw new Error("not a child");
    this.childNodes.splice(at, 0, child);
    child.parentNode = this;
  }
  replaceChildren(...nodes) {
    for (const node of this.childNodes) node.parentNode = null;
    this.childNodes = [];
    this.append(...nodes);
  }
  remove() {
    const all = this.parentNode?.childNodes;
    if (all) all.splice(all.indexOf(this), 1);
    this.parentNode = null;
  }
  replaceWith(node) {
    this.parentNode.insertBefore(node, this);
    this.remove();
  }
  toggleAttribute(name, on) {
    this.set = { ...this.set, [name]: on };
  }
  showModal() {
    this.open = true;
  }
  close() {
    if (!this.open) return;
    this.open = false;
    this.onclose?.();
  }
  click() {
    if (this.disabled) throw new Error("it cannot be pressed");
    this.onclick?.({ target: this });
  }
  enter(text) {
    this.value = text;
    this.oninput({ target: this });
  }
  *all() {
    yield this;
    for (const child of this.children) yield* child.all();
  }
  find(what, text = "") {
    const [name, ...classes] = what.split(".");
    for (const el of this.all()) {
      const own = el.className.split(" ");
      if ((!name || el.name === name) && classes.every((c) => own.includes(c)) && el.textContent.includes(text)) return el;
    }
    return undefined;
  }

  get list() {
    return [...this.all()].find((el) => el.id === "rows")?.children ?? [];
  }
  get clientHeight() {
    return 500;
  }
  get tall() {
    return 50 + 100 * this.children.filter((el) => el.className === "body" && el.childNodes.length).length;
  }
  get scrollHeight() {
    return Math.max(500, this.list.reduce((sum, row) => sum + row.tall, 0));
  }
  get scrollTop() {
    return Math.min(this.scrolled ?? 0, this.scrollHeight - 500);
  }
  set scrollTop(to) {
    this.scrolled = Math.max(0, Math.min(to, this.scrollHeight - 500));
  }
  getBoundingClientRect() {
    if (this.parentNode?.id !== "rows") return { top: 0, bottom: 500 };
    const rows = this.parentNode.children;
    const top = rows.slice(0, rows.indexOf(this)).reduce((sum, row) => sum + row.tall, -this.parentNode.parentNode.scrollTop);
    return { top, bottom: top + this.tall };
  }
}
for (const name of ["innerHTML", "outerHTML", "srcdoc"]) Object.defineProperty(Element.prototype, name, { get: never, set: never });
for (const name of ["insertAdjacentHTML", "setHTMLUnsafe", "write"]) Element.prototype[name] = never;

/** Reads a page of ours. */
export function read(html) {
  const document = new Element("html");
  let at = document;
  for (const [all, end, name, attributes, text] of html.matchAll(/<(\/?)([a-z][a-z\d]*)([^>]*)>|([^<]+)/g)) {
    if (text) {
      if (text.trim()) at.append(new Text(text.trim().replace("&lsaquo;", "\u2039")));
    } else if (end) at = at.parentNode;
    else {
      const el = new Element(name);
      for (const [, key, value] of attributes.matchAll(/([a-z-]+)(?:="([^"]*)")?/g)) {
        if (key === "class") el.className = value;
        else if (key.startsWith("data-")) el.dataset[key.slice(5)] = value;
        else el[key] = value ?? true;
      }
      at.append(el);
      if (!VOID.has(name)) at = el;
    }
    if (all.startsWith("<body")) document.body = at;
  }
  document.body ??= document;
  document.hidden = false;
  document.createElement = (name) => new Element(name);
  document.getElementById = (id) => [...document.all()].find((el) => el.id === id);
  document.querySelectorAll = () => [...document.all()].filter((el) => el.id);
  return document;
}

/** Its keys are those of the object, as in a browser. */
export class Storage {
  getItem(key) {
    return Object.hasOwn(this, key) ? this[key] : null;
  }
  setItem(key, value) {
    this[key] = String(value);
  }
  removeItem(key) {
    delete this[key];
  }
}

/** Makes this process look like a browser that shows `html`. `more` has `fetch`, `WebSocket` and `location`. */
export function show(html, more) {
  const document = read(html);
  const { location } = more;
  const all = {
    document,
    window: globalThis,
    localStorage: new Storage(),
    sessionStorage: {},
    visualViewport: { height: 800, offsetTop: 0 },
    history: {
      went: [],
      pushState(_, __, to) {
        this.went.push(location.hash);
        location.hash = to.startsWith("#") ? to : "";
      },
      replaceState(_, __, to) {
        location.hash = to.startsWith("#") ? to : "";
      },
      back() {
        location.hash = this.went.pop();
        globalThis.onpopstate();
      },
    },
    requestAnimationFrame: (f) => setTimeout(f, 0),
    cancelAnimationFrame: clearTimeout,
    ResizeObserver: class {
      observe() {}
    },
    ...more,
  };
  for (const [key, value] of Object.entries(all)) Object.defineProperty(globalThis, key, { value, configurable: true, writable: true });
  return document;
}

/** Waits until `f` returns something, and returns that. */
export async function until(f, what = String(f)) {
  const end = Date.now() + 10_000;
  for (;;) {
    const value = f();
    if (value) return value;
    if (Date.now() > end) throw new Error(`this never came: ${what}`);
    await new Promise((next) => setTimeout(next, 5));
  }
}

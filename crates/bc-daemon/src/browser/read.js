(measure) => {
  const visible = (e) => e.checkVisibility({ visibilityProperty: true });
  const inside = (root) =>
    [...root.querySelectorAll("iframe, frame")].filter(visible).map((f) => f.contentDocument).filter((d) => d?.body);
  const documents = (d) => [d, ...inside(d).flatMap(documents)];
  const words = (root) =>
    [root.innerText ?? "", ...inside(root).map((d) => words(d.body))].filter((t) => t.trim()).join("\n\n");
  if (measure) return document.readyState === "complete" && document.body ? words(document.body).length : 0;
  const read = (part, text, html) =>
    text.length + html.length > 20_000_000
      ? { large: true }
      : { part, title: document.title.toWellFormed(), address: location.href, text: text.toWellFormed(), html: html.toWellFormed() };
  for (const d of documents(document)) {
    const selection = d.getSelection();
    if (!selection || selection.isCollapsed || !selection.toString().trim()) continue;
    const box = d.createElement("div");
    for (let i = 0; i < selection.rangeCount; i++) box.append(selection.getRangeAt(i).cloneContents());
    return read("selection", selection.toString(), box.innerHTML);
  }
  const mains = [...document.querySelectorAll("main, [role=main], #main")].filter((e) => visible(e) && words(e));
  const outer = mains.filter((e) => !mains.some((o) => o !== e && o.contains(e)));
  const main = outer.length === 1 ? outer[0] : null;
  return read(main ? "main" : "page", document.body ? words(main ?? document.body) : "", document.documentElement.outerHTML);
}

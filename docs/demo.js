const T = JSON.parse(document.getElementById("words").textContent);
const KINDS = T.kinds, paper = document.getElementById("paper"), menu = document.getElementById("menu");
let picks = [], sel = 0;
const text = b => b.querySelector("[contenteditable]");
function make(kind, content = "") {
  const b = document.createElement("div");
  if (kind === "divider") b.append(document.createElement("hr"));
  else {
    const t = document.createElement("div");
    t.contentEditable = "true"; t.spellcheck = false; t.textContent = content;
    t.setAttribute("role", "textbox"); t.setAttribute("aria-label", T.line);
    b.append(t);
  }
  setKind(b, kind);
  return b;
}
function setKind(b, kind) {
  b.className = "b " + kind; b.dataset.kind = kind;
  b.querySelector("input")?.remove();
  if (kind === "todo") {
    const c = document.createElement("input"); c.type = "checkbox"; c.setAttribute("aria-label", T.check);
    c.onchange = () => b.classList.toggle("done", c.checked);
    b.prepend(c);
  }
  if (text(b)) text(b).dataset.hint = kind === "title" ? T.untitled : kind === "text" ? "" : (KINDS.find(k => k[0] === kind) || [])[2] || "";
}
function number() {
  let n = 0;
  for (const b of paper.children) { n = b.dataset.kind === "num" ? n + 1 : 0; b.dataset.n = n; }
}
function put(t, at) {
  t.focus();
  const r = document.createRange(), node = t.firstChild;
  if (node) r.setStart(node, Math.min(at, node.length)); else r.setStart(t, 0);
  r.collapse(true); const s = getSelection(); s.removeAllRanges(); s.addRange(r);
}
function caret(t) {
  const s = getSelection(); if (!s.rangeCount || !t.contains(s.anchorNode)) return 0;
  const r = document.createRange(); r.selectNodeContents(t); r.setEnd(s.anchorNode, s.anchorOffset); return r.toString().length;
}
function turn(b, kind, rest, at = 0) {
  if (kind === "divider") {
    const d = make("divider"), next = make("text", rest);
    b.replaceWith(d); d.after(next); put(text(next), at);
  } else { setKind(b, kind); text(b).textContent = rest; put(text(b), at); }
  number();
}
const MARKS = { "# ": "h1", "## ": "h2", "- ": "bullet", "* ": "bullet", "1. ": "num", "[] ": "todo", "\" ": "quote", "! ": "callout", "```": "code", "---": "divider" };
function showMenu(b, query) {
  picks = KINDS.filter(k => (k[2] + " " + k[3]).toLowerCase().split(" ").some(w => w.startsWith(query.toLowerCase())));
  sel = 0; menu.hidden = !picks.length; if (menu.hidden) return;
  menu.replaceChildren(...picks.map((k, n) => {
    const e = document.createElement("button"); e.type = "button"; e.tabIndex = -1; e.className = n ? "" : "on";
    for (const [tag, v] of [["i", k[1]], ["span", k[2]], ["small", k[4]]]) { const c = document.createElement(tag); c.textContent = v; e.append(c); }
    e.onpointerdown = ev => { ev.preventDefault(); choose(n); };
    return e;
  }));
  const box = menu.parentElement.getBoundingClientRect(), r = b.getBoundingClientRect();
  menu.style.top = r.bottom - box.top + 4 + "px"; menu.style.left = Math.min(r.left - box.left, box.width - 262) + "px";
  menu.current = b;
}
function choose(n) {
  const b = menu.current, t = text(b), s = t.textContent, at = s.slice(0, caret(t)).lastIndexOf("/");
  const before = s.slice(0, Math.max(at, 0)), kind = picks[n][0]; menu.hidden = true;
  if (!before.trim()) return turn(b, kind, "");
  t.textContent = before; const next = make("text"); b.after(next); turn(next, kind, "");
}
paper.addEventListener("input", e => {
  const b = e.target.closest(".b"); if (!b || e.isComposing) return;
  const t = text(b), kind = b.dataset.kind, at = caret(t), s = t.textContent;
  if (!s && t.firstChild) t.replaceChildren();
  if (t.children.length) { t.textContent = s; put(t, at); }
  if (kind === "text") {
    const mark = Object.keys(MARKS).find(m => s.slice(0, at).replace(/\u00a0/g, " ").startsWith(m));
    if (mark) { menu.hidden = true; return turn(b, MARKS[mark], s.slice(mark.length), at - mark.length); }
  }
  const slash = kind !== "code" && kind !== "title" && s.slice(0, at).match(/(?:^|\s)\/([^\s\/]*)$/);
  if (slash) showMenu(b, slash[1]); else menu.hidden = true;
});
paper.addEventListener("keydown", e => {
  const b = e.target.closest(".b"), t = b && text(b); if (!t || e.target !== t || e.isComposing) return;
  const at = caret(t), s = t.textContent, kind = b.dataset.kind;
  if (!menu.hidden) {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault(); sel = (sel + (e.key === "ArrowDown" ? 1 : -1) + picks.length) % picks.length;
      [...menu.children].forEach((c, n) => c.classList.toggle("on", n === sel)); return;
    }
    if (e.key === "Enter") { e.preventDefault(); return choose(sel); }
    if (e.key === "Escape") { menu.hidden = true; return; }
  }
  if (e.key === "Enter" && !e.shiftKey) {
    e.preventDefault();
    if (!s && kind !== "text" && kind !== "title") return turn(b, "text", "");
    const next = make(["bullet", "num", "todo"].includes(kind) ? kind : "text", s.slice(at));
    t.textContent = s.slice(0, at); b.after(next); number(); put(text(next), 0);
  } else if (e.key === "Backspace" && at === 0 && getSelection().isCollapsed && kind !== "title") {
    e.preventDefault();
    if (kind !== "text") return turn(b, "text", s);
    const p = b.previousElementSibling;
    if (p.dataset.kind === "divider") p.remove();
    else { const pt = text(p), n = pt.textContent.length; pt.textContent += s; b.remove(); put(pt, n); }
    number();
  } else if (e.key === "ArrowUp" && at === 0 || e.key === "ArrowDown" && at === s.length) {
    let n = b; do n = e.key === "ArrowUp" ? n.previousElementSibling : n.nextElementSibling; while (n && !text(n));
    if (n) { e.preventDefault(); put(text(n), e.key === "ArrowUp" ? 1e6 : 0); }
  }
});
paper.addEventListener("paste", e => { e.preventDefault(); document.execCommand("insertText", false, e.clipboardData.getData("text/plain").replace(/\s*\n\s*/g, " ")); });
paper.addEventListener("click", e => {
  if (e.target !== paper) return;
  let last = paper.lastElementChild;
  if (last.dataset.kind !== "text" || text(last).textContent) { last.after(make("text")); last = paper.lastElementChild; }
  put(text(last), 0);
});
paper.addEventListener("focusin", () => {
  const b = document.activeElement.closest(".b");
  for (const x of paper.querySelectorAll(".text > [contenteditable]")) x.dataset.hint = x.parentElement === b ? T.hint : "";
});
document.addEventListener("pointerdown", e => { if (!menu.contains(e.target)) menu.hidden = true; });
function reset() {
  menu.hidden = true;
  paper.replaceChildren(...T.start.map(([k, s]) => make(k, s))); number();
  text(paper.lastElementChild).dataset.hint = T.hint;
}
document.getElementById("reset").onclick = reset;
reset();

import { activeGroup, markTabDirty } from "./tabs";
import { openLiveUrl } from "./live";
import { showPromptBar } from "./prompt-bar";
import { LANG_NAMES, getLanguageFromPath } from "./lang";
import { indentUnit } from "@codemirror/language";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";

let left: HTMLElement;
let msgEl: HTMLElement;
let eol: HTMLElement;
let indent: HTMLElement;
let lang: HTMLElement;
let raf = 0;

function group() {
  return activeGroup();
}
function tab() {
  const g = group();
  return g?.tabs.find((t) => t.id === g.activeTabId) ?? null;
}
function setText(el: HTMLElement, text: string) {
  if (el.textContent !== text) el.textContent = text;
}

function update() {
  const g = group();
  const t = tab();
  if (!g || !t) {
    setText(left, "");
    setText(eol, "");
    setText(indent, "");
    setText(lang, "");
    return;
  }
  const st = g.view.state;
  const head = st.selection.main.head;
  const line = st.doc.lineAt(head);
  setText(left, `Line ${line.number}, Column ${head - line.from + 1}`);
  setText(eol, t.lineEnding === "\r\n" ? "CRLF" : "LF");
  const unit = st.facet(indentUnit);
  const ts = st.facet(EditorState.tabSize);
  setText(indent, unit === "\t" ? `Tab Size: ${ts}` : `Spaces: ${unit.length}`);
  const lg = getLanguageFromPath(t.path);
  setText(lang, LANG_NAMES[lg ?? ""] ?? "Plain Text");
}

export function notifyStatusbar() {
  if (raf) return;
  raf = requestAnimationFrame(() => {
    raf = 0;
    update();
  });
}

export function refreshStatusbar() {
  update();
}

export function setStatusMessage(text: string) {
  if (!msgEl) return;
  const t = text ?? "";
  if (msgEl.textContent !== t) msgEl.textContent = t;
}

export function goToLine() {
  const g = group();
  if (!g) return;
  const st = g.view.state;
  showPromptBar({
    label: "Go to Line:",
    validate: (v) => {
      const m = v.trim().match(/^(\d+)(?::(\d+))?$/);
      if (!m) return "Use line or line:column";
      const ln = parseInt(m[1], 10);
      if (ln < 1 || ln > st.doc.lines) return `Line 1-${st.doc.lines}`;
      if (m[2]) {
        const col = parseInt(m[2], 10);
        const l = st.doc.line(ln);
        if (col < 1 || col > l.length + 1) return `Column 1-${l.length + 1}`;
      }
      return null;
    },
    onSubmit: (v) => {
      const m = v.trim().match(/^(\d+)(?::(\d+))?$/)!;
      const ln = parseInt(m[1], 10);
      const l = st.doc.line(ln);
      const col = m[2] ? parseInt(m[2], 10) : 1;
      const pos = l.from + col - 1;
      g.view.dispatch({ selection: { anchor: pos }, effects: EditorView.scrollIntoView(pos, { y: "center" }) });
      g.view.focus();
    },
  });
}

export function initStatusbar() {
  const bar = document.getElementById("statusbar")!;
  const l = document.createElement("div");
  l.className = "status-group";
  left = document.createElement("button");
  left.className = "status-item clickable";
  left.addEventListener("click", goToLine);
  l.appendChild(left);
  msgEl = document.createElement("span");
  msgEl.className = "status-msg";
  l.appendChild(msgEl);

  const r = document.createElement("div");
  r.className = "status-group";
  eol = document.createElement("button");
  eol.className = "status-item clickable";
  eol.addEventListener("click", () => {
    const t = tab();
    if (!t) return;
    t.lineEnding = t.lineEnding === "\r\n" ? "\n" : "\r\n";
    markTabDirty(t);
    refreshStatusbar();
  });
  indent = document.createElement("span");
  indent.className = "status-item";
  lang = document.createElement("span");
  lang.className = "status-item";
  const live = document.createElement("button");
  live.id = "status-live";
  live.className = "status-item clickable";
  live.style.display = "none";
  live.addEventListener("click", openLiveUrl);
  r.appendChild(live);
  r.appendChild(eol);
  r.appendChild(indent);
  r.appendChild(lang);

  bar.appendChild(l);
  bar.appendChild(r);
  update();
}
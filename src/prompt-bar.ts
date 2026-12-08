import { invoke } from "@tauri-apps/api/core";
import type { EditorView, Panel, ViewUpdate } from "@codemirror/view";
import {
  SearchQuery,
  findNext,
  findPrevious,
  replaceNext,
  replaceAll,
  getSearchQuery,
  setSearchQuery,
  closeSearchPanel,
  openSearchPanel,
  searchPanelOpen,
} from "@codemirror/search";
import { activeGroup } from "./tabs";
import { setStatusMessage } from "./statusbar";
import { moveDown, moveUp, matchCase, wholeWord, regexIcon, replace as replaceIcon, replaceAll as replaceAllIcon, xIcon } from "./icons";

export const findNextCmd = findNext;
export const findPreviousCmd = findPrevious;
export const replaceNextCmd = replaceNext;
export const replaceAllCmd = replaceAll;

export interface PromptOptions {
  label: string;
  value?: string;
  selectStart?: number;
  selectEnd?: number;
  validate?: (value: string) => string | null | Promise<string | null>;
  onSubmit: (value: string) => void;
}

let currentCleanup: (() => void) | null = null;

export function closePromptBar() {
  if (currentCleanup) {
    currentCleanup();
    currentCleanup = null;
  }
}

export function showPromptBar(opts: PromptOptions) {
  closePromptBar();
  closeSearchBarIfOpen();

  const bar = document.createElement("div");
  bar.className = "prompt-bar";

  const label = document.createElement("span");
  label.className = "prompt-label";
  label.textContent = opts.label;

  const input = document.createElement("input");
  input.className = "prompt-input";
  input.value = opts.value ?? "";

  bar.appendChild(label);
  bar.appendChild(input);
  const slot = document.getElementById("prompt-slot");
  (slot ?? document.body).appendChild(bar);

  const start = opts.selectStart ?? 0;
  const end = opts.selectEnd ?? input.value.length;
  input.focus();
  input.setSelectionRange(start, end);
  // Re-apply after any focus() queued by the caller (e.g. menu focusEditor)
  // so the requested selection isn't collapsed.
  requestAnimationFrame(() => {
    if (document.contains(input)) {
      input.focus();
      input.setSelectionRange(start, end);
    }
  });

  const runValidate = async (): Promise<string | null> => {
    const err = (await opts.validate?.(input.value)) ?? null;
    setStatusMessage(err ?? "");
    return err;
  };
  void runValidate();
  input.addEventListener("input", () => void runValidate());

  const close = (refocus: boolean) => {
    bar.remove();
    setStatusMessage("");
    document.removeEventListener("keydown", onKey);
    if (currentCleanup === cleanup) currentCleanup = null;
    if (refocus) input.blur();
  };

  const onKey = (e: KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      close(true);
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (input.value === "") {
        close(true);
        return;
      }
      void (async () => {
        if (await runValidate()) return;
        const v = input.value;
        close(true);
        opts.onSubmit(v);
      })();
    }
  };

  const cleanup = () => {
    bar.remove();
    setStatusMessage("");
    document.removeEventListener("keydown", onKey);
  };
  currentCleanup = cleanup;
  document.addEventListener("keydown", onKey);
}

function joinPath(dir: string, name: string): string {
  const sep = dir.includes("\\") ? "\\" : "/";
  return dir.endsWith("\\") || dir.endsWith("/") ? dir + name : dir + sep + name;
}

function isInside(targetDir: string, path: string): boolean {
  const base = targetDir.endsWith("\\") || targetDir.endsWith("/") ? targetDir : targetDir + (targetDir.includes("\\") ? "\\" : "/");
  return path.startsWith(base);
}

export async function isValidName(name: string, targetDir: string): Promise<string | null> {
  if (!name) return "Name is empty";
  if (name === "." || name === "..") return "Invalid name";
  if (/[/\\:*?"<>|]/.test(name)) return "Invalid characters";
  const path = joinPath(targetDir, name);
  if (!isInside(targetDir, path)) return "Must stay inside folder";
  const exists = await invoke<boolean>("path_exists", { path });
  if (exists) return "Already exists";
  return null;
}

interface SearchPanelRefs {
  find: HTMLInputElement;
  repl: HTMLInputElement;
  count: HTMLElement;
  caseBtn: HTMLButtonElement;
  reBtn: HTMLButtonElement;
  wordBtn: HTMLButtonElement;
}

function searchButton(icon: string, name: string, onclick: () => void): HTMLButtonElement {
  const b = document.createElement("button");
  b.className = "icon-btn prompt-icon-btn";
  b.name = name;
  b.type = "button";
  b.title = name;
  b.setAttribute("aria-label", name);
  b.innerHTML = icon;
  b.addEventListener("click", (e) => {
    e.preventDefault();
    onclick();
  });
  return b;
}

function makeSearchQuery(refs: SearchPanelRefs): SearchQuery {
  return new SearchQuery({
    search: refs.find.value,
    caseSensitive: refs.caseBtn.classList.contains("active"),
    regexp: refs.reBtn.classList.contains("active"),
    wholeWord: refs.wordBtn.classList.contains("active"),
    replace: refs.repl.value,
  });
}

function commitSearch(view: EditorView, refs: SearchPanelRefs) {
  const query = makeSearchQuery(refs);
  const cur = getSearchQuery(view.state);
  if (!query.eq(cur)) view.dispatch({ effects: setSearchQuery.of(query) });
  updateSearchCount(view, refs);
}

function updateSearchCount(view: EditorView, refs: SearchPanelRefs) {
  const q = getSearchQuery(view.state);
  if (!q.valid) {
    refs.count.textContent = "0/0";
    return;
  }
  const ranges: { from: number; to: number }[] = [];
  const cursor = q.getCursor(view.state);
  let r: IteratorResult<{ from: number; to: number }>;
  while (!(r = cursor.next()).done) {
    ranges.push(r.value);
    if (ranges.length > 100000) break;
  }
  if (ranges.length === 0) {
    refs.count.textContent = "0/0";
    return;
  }
  const head = view.state.selection.main.head;
  let idx = ranges.findIndex((x) => x.from <= head && head <= x.to);
  if (idx < 0) {
    idx = ranges.findIndex((x) => x.from >= head);
    if (idx < 0) idx = ranges.length - 1;
  }
  refs.count.textContent = `${idx + 1}/${ranges.length}`;
}

export function createSearchPanel(view: EditorView): Panel {
  const dom = document.createElement("div");
  dom.className = "prompt-bar search-panel";

  const find = document.createElement("input");
  find.className = "prompt-input";
  find.type = "text";
  find.placeholder = "Find";
  find.setAttribute("aria-label", "Find");
  find.setAttribute("main-field", "true");

  const count = document.createElement("span");
  count.className = "search-count";
  count.textContent = "0/0";

  const refs: SearchPanelRefs = { find, repl: null as unknown as HTMLInputElement, count, caseBtn: null as unknown as HTMLButtonElement, reBtn: null as unknown as HTMLButtonElement, wordBtn: null as unknown as HTMLButtonElement };

  const caseBtn = searchButton(matchCase, "match case", () => {
    caseBtn.classList.toggle("active");
    commitSearch(view, refs);
  });
  const reBtn = searchButton(regexIcon, "regexp", () => {
    reBtn.classList.toggle("active");
    commitSearch(view, refs);
  });
  const wordBtn = searchButton(wholeWord, "by word", () => {
    wordBtn.classList.toggle("active");
    commitSearch(view, refs);
  });
  const prevBtn = searchButton(moveUp, "previous", () => {
    commitSearch(view, refs);
    findPrevious(view);
    updateSearchCount(view, refs);
  });
  const nextBtn = searchButton(moveDown, "next", () => {
    commitSearch(view, refs);
    findNext(view);
    updateSearchCount(view, refs);
  });

  const repl = document.createElement("input");
  repl.className = "prompt-input";
  repl.type = "text";
  repl.placeholder = "Replace";
  repl.setAttribute("aria-label", "Replace");

  const replaceBtn = searchButton(replaceIcon, "replace", () => {
    commitSearch(view, refs);
    replaceNext(view);
    updateSearchCount(view, refs);
  });
  const replaceAllBtn = searchButton(replaceAllIcon, "replace all", () => {
    commitSearch(view, refs);
    replaceAll(view);
    updateSearchCount(view, refs);
  });

  const closeBtn = searchButton(xIcon, "close", () => closeSearchPanel(view));
  closeBtn.setAttribute("title", "Close (Esc)");

  dom.append(caseBtn, reBtn, wordBtn, find, count, prevBtn, nextBtn, repl, replaceBtn, replaceAllBtn, closeBtn);

  refs.repl = repl;
  refs.caseBtn = caseBtn;
  refs.reBtn = reBtn;
  refs.wordBtn = wordBtn;

  const commitBound = () => commitSearch(view, refs);
  find.addEventListener("input", commitBound);
  repl.addEventListener("input", commitBound);
  find.addEventListener("change", commitBound);
  repl.addEventListener("change", commitBound);

  dom.addEventListener("keydown", (e: KeyboardEvent) => {
    if (e.key === "Enter") {
      const inFind = document.activeElement === find;
      const inRepl = document.activeElement === repl;
      e.preventDefault();
      commitSearch(view, refs);
      if (inFind) {
        if (e.shiftKey) findPrevious(view);
        else findNext(view);
      } else if (inRepl) {
        replaceNext(view);
      }
      updateSearchCount(view, refs);
    } else if (e.altKey && (e.key === "c" || e.key === "C")) {
      e.preventDefault();
      caseBtn.click();
    } else if (e.altKey && (e.key === "r" || e.key === "R")) {
      e.preventDefault();
      reBtn.click();
    } else if (e.altKey && (e.key === "w" || e.key === "W")) {
      e.preventDefault();
      wordBtn.click();
    }
  });

  const initial = getSearchQuery(view.state);
  find.value = initial.search;
  repl.value = initial.replace;
  caseBtn.classList.toggle("active", initial.caseSensitive);
  reBtn.classList.toggle("active", initial.regexp);
  wordBtn.classList.toggle("active", initial.wholeWord);
  updateSearchCount(view, refs);

  return {
    dom,
    top: true,
    mount() {
      find.focus();
      find.select();
    },
    update(update: ViewUpdate) {
      for (const tr of update.transactions) {
        for (const eff of tr.effects) {
          if (eff.is(setSearchQuery)) {
            const q = eff.value as SearchQuery;
            if (document.activeElement !== find) find.value = q.search;
            if (document.activeElement !== repl) repl.value = q.replace;
            caseBtn.classList.toggle("active", q.caseSensitive);
            reBtn.classList.toggle("active", q.regexp);
            wordBtn.classList.toggle("active", q.wholeWord);
          }
        }
      }
      if (update.selectionSet || update.docChanged) updateSearchCount(view, refs);
    },
    destroy() {
      find.removeEventListener("input", commitBound);
      repl.removeEventListener("input", commitBound);
    },
  };
}

export function openFindBar() {
  closePromptBar();
  const v = activeGroup()?.view;
  if (!v) return;
  openSearchPanel(v);
}

export function openReplaceBar() {
  closePromptBar();
  const v = activeGroup()?.view;
  if (!v) return;
  openSearchPanel(v);
  requestAnimationFrame(() => {
    const bar = document.querySelector(".prompt-bar");
    const input = bar?.querySelector<HTMLInputElement>('input[aria-label="Replace"]');
    input?.focus();
    input?.select();
  });
}

export function closeSearchBarIfOpen() {
  const v = activeGroup()?.view;
  if (!v) return;
  if (searchPanelOpen(v.state)) closeSearchPanel(v);
}

import { invoke } from "@tauri-apps/api/core";
import { open, save, message } from "@tauri-apps/plugin-dialog";
import { EditorState, Compartment, type Extension } from "@codemirror/state";
import {
  EditorView,
  lineNumbers,
  highlightActiveLineGutter,
  highlightSpecialChars,
  drawSelection,
  dropCursor,
  rectangularSelection,
  crosshairCursor,
  highlightActiveLine,
  keymap,
} from "@codemirror/view";
import { history, defaultKeymap, historyKeymap, indentWithTab } from "@codemirror/commands";
import { indentOnInput, bracketMatching, foldGutter, foldKeymap, indentUnit } from "@codemirror/language";
import { closeBrackets, completionKeymap, closeBracketsKeymap } from "@codemirror/autocomplete";
import { searchKeymap, highlightSelectionMatches } from "@codemirror/search";
import { themeCompartment, getTheme, getInitialTheme, setThemeName, type ThemeName } from "./theme";
import { createChevronElement } from "./chevron";
import { getLanguageFromPath, loadLanguageExtension } from "./lang";
import { detectIndent, DEFAULT_INDENT, DEFAULT_INDENT_SIZE } from "./indent";
import { notifyStatusbar, refreshStatusbar } from "./statusbar";

function defaultLineEnding(): string {
  return navigator.userAgent.includes("Windows") ? "\r\n" : "\n";
}
import { xIcon } from "./icons";
import { enableTabDrag } from "./tab-drag";
import { tabLeft, tabRight } from "./icons";

export interface Tab {
  id: string;
  path: string | null;
  name: string;
  state: EditorState;
  dirty: boolean;
  languageCompartment: Compartment;
  indentCompartment: Compartment;
  lineEnding: string;
}

export interface EditorGroup {
  id: string;
  tabs: Tab[];
  activeTabId: string | null;
  view: EditorView;
  tabBarEl: HTMLElement;
  tabbarEl: HTMLElement;
  editorHolderEl: HTMLElement;
  editorEl: HTMLElement;
  emptyEl: HTMLElement;
  leftArrowEl: HTMLElement;
  rightArrowEl: HTMLElement;
  rootEl: HTMLElement;
  dividerEl: HTMLElement | null;
  cleanup: Array<() => void>;
  resizeObserver: ResizeObserver | null;
}

export interface Settings {
  theme: ThemeName;
  wordWrap: boolean;
  editorFontSize: number;
}

const wordWrapCompartment = new Compartment();
const fontCompartment = new Compartment();

const EDITOR_FONT_MIN = 8;
const EDITOR_FONT_MAX = 40;
const EDITOR_FONT_DEFAULT = 14;

function clampEditorFont(n: number) {
  return Math.min(EDITOR_FONT_MAX, Math.max(EDITOR_FONT_MIN, n));
}

function loadEditorFont(): number {
  const n = parseInt(localStorage.getItem("editorZoom") ?? "", 10);
  return isNaN(n) ? EDITOR_FONT_DEFAULT : clampEditorFont(n);
}

function loadWordWrap(): boolean {
  const stored = localStorage.getItem("wordWrap");
  return stored === "true";
}

const fontThemeCache = new Map<number, Extension>();
export function fontTheme(size: number): Extension {
  const cached = fontThemeCache.get(size);
  if (cached) return cached;
  const lineHeightPx = Math.round(size * 1.4);
  const ext = EditorView.theme({
    ".cm-scroller": {
      fontSize: `${size}px`,
      lineHeight: `${lineHeightPx}px`,
    },
  });
  fontThemeCache.set(size, ext);
  return ext;
}

export const settings: Settings = {
  theme: getInitialTheme(),
  wordWrap: loadWordWrap(),
  editorFontSize: loadEditorFont(),
};

const groups: EditorGroup[] = [];
export { groups };
export let activeGroupId: string | null = null;
let folderOpen = false;
let projectFolder: string | null = null;

export function setProjectFolder(p: string | null) {
  projectFolder = p;
}
export function getProjectFolder(): string | null {
  return projectFolder;
}

let savedHook: ((path: string) => void) | null = null;
export function setSavedHook(fn: ((path: string) => void) | null) {
  savedHook = fn;
}

export function setFolderOpen(v: boolean) {
  folderOpen = v;
  for (const g of groups) updateEmptyState(g);
}

let groupCounter = 0;
let tabCounter = 0;

export function activeGroup(): EditorGroup | null {
  return groups.find((g) => g.id === activeGroupId) ?? groups[0] ?? null;
}

let baseExtCache: Extension[] | null = null;

function formatLineNumber(n: number): string {
  return String(n).padStart(2, "\u00A0");
}

function baseExtensions(): Extension[] {
  if (baseExtCache) return baseExtCache;
  baseExtCache = [
    keymap.of([indentWithTab]),
    fontCompartment.of(fontTheme(settings.editorFontSize)),
    lineNumbers({ formatNumber: formatLineNumber }),
    highlightActiveLineGutter(),
    highlightSpecialChars(),
    history(),
    drawSelection(),
    dropCursor(),
    indentOnInput(),
    bracketMatching(),
    closeBrackets(),
    rectangularSelection(),
    crosshairCursor(),
    highlightActiveLine(),
    highlightSelectionMatches(),
    keymap.of([
      ...defaultKeymap,
      ...historyKeymap,
      ...foldKeymap,
      ...completionKeymap,
      ...closeBracketsKeymap,
      ...searchKeymap.filter((b) => b.key !== "Mod-g" && b.mac !== "Cmd-g"),
    ]),
    foldGutter({ markerDOM: (open: boolean) => createChevronElement(open) }),
  ];
  return baseExtCache;
}

function buildTabState(tab: Tab, doc: string): EditorState {
  return EditorState.create({
    doc,
    extensions: [
      ...baseExtensions(),
      tab.languageCompartment.of([]),
      tab.indentCompartment.of(indentExtensions(DEFAULT_INDENT, DEFAULT_INDENT_SIZE)),
      themeCompartment.of(getTheme(settings.theme)),
      wordWrapCompartment.of(settings.wordWrap ? EditorView.lineWrapping : []),
      EditorView.updateListener.of((update) => {
        if (update.docChanged) {
          tab.dirty = true;
          refreshTabDirty(tab);
        }
        notifyStatusbar();
      }),
    ],
  });
}

function createTabShell(path: string | null, name: string, doc: string): Tab {
  const tab: Tab = {
    id: `tab-${++tabCounter}`,
    path,
    name,
    state: null as unknown as EditorState,
    dirty: false,
    languageCompartment: new Compartment(),
    indentCompartment: new Compartment(),
    lineEnding: defaultLineEnding(),
  };
  tab.state = buildTabState(tab, doc);
  return tab;
}

function indentExtensions(unit: string, tabSize: number): Extension[] {
  return [indentUnit.of(unit), EditorState.tabSize.of(tabSize)];
}

function applyIndent(tab: Tab, text: string, group?: EditorGroup) {
  const { unit, tabSize } = detectIndent(text);
  const exts = indentExtensions(unit, tabSize);
  if (group && group.activeTabId === tab.id) {
    group.view.dispatch({ effects: tab.indentCompartment.reconfigure(exts) });
    tab.state = group.view.state;
  } else {
    tab.state = tab.state.update({ effects: tab.indentCompartment.reconfigure(exts) }).state;
  }
}

function parentDir(path: string): string {
  const parts = path.split(/[\\/]/);
  return parts.length >= 2 ? parts[parts.length - 2] : "";
}

function updateWindowTitle() {
  const group = activeGroup();
  const tab = group?.tabs.find((t) => t.id === group.activeTabId);
  const name = tab ? tab.name : "Untitled";
  const marker = tab?.dirty ? " ●" : "";
  document.title = `Fasditor - ${name}${marker}`;
}

function refreshTabDirty(tab: Tab) {
  for (const g of groups) {
    const el = g.tabBarEl.querySelector(`.tab[data-id="${tab.id}"]`);
    if (el) {
      el.classList.toggle("dirty", tab.dirty);
      const close = el.querySelector(".tab-close");
      if (close) {
        close.classList.toggle("is-dirty", tab.dirty);
      }
    }
  }
  updateWindowTitle();
}

function reapplyGlobals(group: EditorGroup) {
  const tab = group.tabs.find((t) => t.id === group.activeTabId);
  if (!tab) return;
  group.view.dispatch({
    effects: [
      themeCompartment.reconfigure(getTheme(settings.theme)),
      wordWrapCompartment.reconfigure(settings.wordWrap ? EditorView.lineWrapping : []),
      fontCompartment.reconfigure(fontTheme(settings.editorFontSize)),
    ],
  });
  tab.state = group.view.state;
}

function scrollActiveIntoView(group: EditorGroup) {
  const el = group.tabBarEl.querySelector(`.tab[data-id="${group.activeTabId}"]`) as HTMLElement | null;
  el?.scrollIntoView({ inline: "nearest", block: "nearest" });
}

function updateTabBarActive(group: EditorGroup) {
  group.tabBarEl.querySelectorAll(".tab").forEach((el) => {
    el.classList.toggle("active", (el as HTMLElement).dataset.id === group.activeTabId);
  });
}

export function activateTab(group: EditorGroup, tabId: string) {
  const current = group.tabs.find((t) => t.id === group.activeTabId);
  if (current) current.state = group.view.state;
  group.activeTabId = tabId;
  const next = group.tabs.find((t) => t.id === tabId);
  if (!next) return;
  group.view.setState(next.state);
  reapplyGlobals(group);
  updateTabBarActive(group);
  scrollActiveIntoView(group);
  updateWindowTitle();
  refreshStatusbar();
}

function setTabLanguage(group: EditorGroup, tab: Tab, ext: Extension) {
  if (group.activeTabId === tab.id) {
    group.view.dispatch({ effects: tab.languageCompartment.reconfigure(ext) });
    tab.state = group.view.state;
  } else {
    tab.state = tab.state.update({ effects: tab.languageCompartment.reconfigure(ext) }).state;
  }
}

async function addTab(group: EditorGroup, path: string | null, name: string, doc: string): Promise<Tab> {
  const tab = createTabShell(path, name, doc);
  group.tabs.push(tab);
  renderTabBar(group);
  activateTab(group, tab.id);
  updateArrows(group);
  const lang = getLanguageFromPath(path);
  if (lang) {
    const ext = await loadLanguageExtension(lang);
    if (ext) setTabLanguage(group, tab, ext);
  }
  if (path) applyIndent(tab, doc, group);
  if (path) tab.lineEnding = doc.includes("\r\n") ? "\r\n" : "\n";
  return tab;
}

export function renderTabBar(group: EditorGroup) {
  const strip = group.tabBarEl;
  strip.innerHTML = "";
  const nameCount = new Map<string, number>();
  for (const t of group.tabs) nameCount.set(t.name, (nameCount.get(t.name) ?? 0) + 1);

  for (const tab of group.tabs) {
    const el = document.createElement("div");
    el.className = "tab";
    if (tab.id === group.activeTabId) el.classList.add("active");
    if (tab.dirty) el.classList.add("dirty");
    el.dataset.id = tab.id;

    const label = document.createElement("span");
    label.className = "tab-name";
    label.textContent = tab.name;
    el.appendChild(label);

    if ((nameCount.get(tab.name) ?? 0) > 1 && tab.path) {
      const parent = document.createElement("span");
      parent.className = "tab-parent";
      parent.textContent = parentDir(tab.path);
      el.appendChild(parent);
    }

    const close = document.createElement("button");
    close.className = "tab-close";
    close.innerHTML = `<span class="tab-dirty-dot"></span><span class="tab-x">${xIcon}</span>`;
    el.appendChild(close);

    strip.appendChild(el);
  }
  updateArrows(group);
  updateEmptyState(group);
}

function updateEmptyState(group: EditorGroup) {
  const empty = group.tabs.length === 0;
  if (group.editorEl) group.editorEl.style.display = empty ? "none" : "";
  if (group.emptyEl) group.emptyEl.style.display = empty ? "flex" : "none";
  const tabbarEl = group.rootEl.querySelector(".tabbar") as HTMLElement | null;
  if (tabbarEl) tabbarEl.style.display = empty ? "none" : "";
  const tree = document.getElementById("tree");
  const sidebarEmpty = document.getElementById("sidebar-empty");
  if (tree) tree.style.display = folderOpen ? "" : "none";
  if (sidebarEmpty) sidebarEmpty.style.display = folderOpen ? "none" : "flex";
}

export function updateArrows(group: EditorGroup) {
  const strip = group.tabBarEl;
  const overflow = strip.scrollWidth > strip.clientWidth + 1;
  group.leftArrowEl.style.display = overflow ? "flex" : "none";
  group.rightArrowEl.style.display = overflow ? "flex" : "none";
  if (overflow) {
    group.leftArrowEl.classList.toggle("disabled", strip.scrollLeft <= 0);
    const atEnd = strip.scrollLeft + strip.clientWidth >= strip.scrollWidth - 1;
    group.rightArrowEl.classList.toggle("disabled", atEnd);
  }
}

function emptyState(): EditorState {
  return EditorState.create({
    extensions: [
      ...baseExtensions(),
      themeCompartment.of(getTheme(settings.theme)),
      wordWrapCompartment.of(settings.wordWrap ? EditorView.lineWrapping : []),
      fontCompartment.of(fontTheme(settings.editorFontSize)),
    ],
  });
}

function buildGroupDOM(): {
  rootEl: HTMLElement;
  tabbarEl: HTMLElement;
  tabStrip: HTMLElement;
  leftEl: HTMLElement;
  rightEl: HTMLElement;
  editorEl: HTMLElement;
  emptyEl: HTMLElement;
  editorHolderEl: HTMLElement;
} {
  const rootEl = document.createElement("div");
  rootEl.className = "group";

  const tabbar = document.createElement("div");
  tabbar.className = "tabbar";
  const leftEl = document.createElement("button");
  leftEl.className = "tab-arrow";
  leftEl.setAttribute("aria-label", "Scroll tabs left");
  const rightEl = document.createElement("button");
  rightEl.className = "tab-arrow";
  rightEl.setAttribute("aria-label", "Scroll tabs right");
  const tabStrip = document.createElement("div");
  tabStrip.className = "tab-strip";
  const leftHolder = document.getElementById("tpl-tab-left");
  const rightHolder = document.getElementById("tpl-tab-right");
  leftEl.innerHTML = leftHolder ? leftHolder.innerHTML : tabLeft;
  rightEl.innerHTML = rightHolder ? rightHolder.innerHTML : tabRight;
  tabbar.append(leftEl, rightEl, tabStrip);

  const editorHolderEl = document.createElement("div");
  editorHolderEl.className = "editor-area";
  const editorEl = document.createElement("div");
  editorEl.className = "editor-host";
  const emptyEl = document.createElement("div");
  emptyEl.className = "empty-state";
  emptyEl.innerHTML = document.getElementById("tpl-empty")?.innerHTML ?? "";
  editorHolderEl.append(editorEl, emptyEl);

  rootEl.append(tabbar, editorHolderEl);
  return { rootEl, tabbarEl: tabbar, tabStrip, leftEl, rightEl, editorEl, emptyEl, editorHolderEl };
}

export function createGroup(
  editorEl: HTMLElement,
  stripEl: HTMLElement,
  leftEl: HTMLElement,
  rightEl: HTMLElement,
): EditorGroup {
  void editorEl;
  void stripEl;
  void leftEl;
  void rightEl;
  return createGroupInternal();
}

function createGroupInternal(): EditorGroup {
  const dom = buildGroupDOM();
  const group: EditorGroup = {
    id: `group-${++groupCounter}`,
    tabs: [],
    activeTabId: null,
    view: null as unknown as EditorView,
    tabBarEl: dom.tabStrip,
    tabbarEl: dom.tabbarEl,
    editorHolderEl: dom.editorHolderEl,
    editorEl: dom.editorEl,
    emptyEl: dom.emptyEl,
    leftArrowEl: dom.leftEl,
    rightArrowEl: dom.rightEl,
    rootEl: dom.rootEl,
    dividerEl: null,
    cleanup: [],
    resizeObserver: null,
  };
  group.view = new EditorView({
    state: emptyState(),
    parent: dom.editorEl,
  });
  groups.push(group);
  if (activeGroupId === null) activeGroupId = group.id;
  const container = document.getElementById("groups");
  container?.appendChild(dom.rootEl);
  paintActiveGroups();
  placeCluster();

  const on = <K extends keyof HTMLElementEventMap>(
    el: HTMLElement,
    type: K,
    fn: (e: HTMLElementEventMap[K]) => void,
    opts?: AddEventListenerOptions,
  ) => {
    el.addEventListener(type, fn as EventListener, opts);
    group.cleanup.push(() => el.removeEventListener(type, fn as EventListener, opts));
  };
  const onWin = (fn: (e: KeyboardEvent) => void) => {
    window.addEventListener("keydown", fn);
    group.cleanup.push(() => window.removeEventListener("keydown", fn));
  };

  const focusGroup = () => setActiveGroup(group.id);
  on(dom.rootEl, "pointerdown", focusGroup, { capture: true });
  on(dom.rootEl, "focusin", focusGroup);

  on(dom.tabStrip, "click", (e) => {
    const target = e.target as HTMLElement;
    const tabEl = target.closest(".tab") as HTMLElement | null;
    if (!tabEl) return;
    const id = tabEl.dataset.id!;
    if (target.closest(".tab-close")) {
      void closeTab(id);
    } else {
      activateTab(group, id);
    }
  });
  on(dom.tabStrip, "auxclick", (e) => {
    if ((e as MouseEvent).button !== 1) return;
    const target = e.target as HTMLElement;
    const tabEl = target.closest(".tab") as HTMLElement | null;
    if (!tabEl) return;
    e.preventDefault();
    void closeTab(tabEl.dataset.id!);
  });
  on(dom.tabStrip, "contextmenu", (e: MouseEvent) => {
    const target = e.target as HTMLElement;
    const tabEl = target.closest(".tab") as HTMLElement | null;
    if (!tabEl) return;
    e.preventDefault();
    showTabContextMenu(group, tabEl.dataset.id!, e.clientX, e.clientY);
  });

  let ticking = false;
  const onScroll = () => {
    if (ticking) return;
    ticking = true;
    requestAnimationFrame(() => {
      updateArrows(group);
      ticking = false;
    });
  };
  on(dom.tabStrip, "scroll", onScroll, { passive: true });
  on(dom.tabStrip, "wheel", (e: WheelEvent) => {
    if (dom.tabStrip.scrollWidth > dom.tabStrip.clientWidth + 1) {
      e.preventDefault();
      dom.tabStrip.scrollLeft += e.deltaY;
    }
  }, { passive: false });

  const ro = new ResizeObserver(() => updateArrows(group));
  ro.observe(dom.tabStrip);
  group.resizeObserver = ro;

  on(dom.leftEl, "click", () => dom.tabStrip.scrollBy({ left: -200, behavior: "smooth" }));
  on(dom.rightEl, "click", () => dom.tabStrip.scrollBy({ left: 200, behavior: "smooth" }));

  const disposeDrag = enableTabDrag(group);
  group.cleanup.push(disposeDrag);
  void onWin;
  updateEmptyState(group);

  return group;
}

function removeGroup(group: EditorGroup) {
  const idx = groups.indexOf(group);
  if (idx < 0) return;
  const wasActive = group.id === activeGroupId;
  groups.splice(idx, 1);
  for (const fn of group.cleanup) fn();
  group.resizeObserver?.disconnect();
  if (group.dividerEl) group.dividerEl.remove();
  group.rootEl.remove();
  group.view.destroy();
  if (groups.length > 0) {
    const nextActive = wasActive ? groups[Math.max(0, idx - 1)] : activeGroup();
    if (nextActive) {
      activeGroupId = nextActive.id;
      paintActiveGroups();
      placeCluster();
      updateWindowTitle();
      refreshStatusbar();
    }
  }
}

export function moveTabToGroup(tabId: string, targetGroupId: string) {
  const g = groups.find((x) => x.id === targetGroupId);
  if (!g) return;
  const from = findGroupOfTab(tabId);
  if (!from || from === g) return;
  const i = from.tabs.findIndex((t) => t.id === tabId);
  if (i < 0) return;
  const wasActive = from.activeTabId === tabId;
  const [tab] = from.tabs.splice(i, 1);
  if (wasActive) {
    if (from.tabs.length === 0) {
      from.activeTabId = null;
      from.view.setState(emptyState());
      if (groups.length > 1) removeGroup(from);
    } else {
      const next = from.tabs[Math.min(i, from.tabs.length - 1)];
      activateTab(from, next.id);
    }
  }
  g.tabs.push(tab);
  setActiveGroup(g.id);
  activateTab(g, tab.id);
  renderTabBar(g);
  if (from && groups.includes(from)) renderTabBar(from);
  placeCluster();
}

function showTabContextMenu(group: EditorGroup, tabId: string, x: number, y: number) {
  const idx = groups.indexOf(group);
  const items: import("./menus").MenuItem[] = [
    { label: "Move to Previous Group", enabled: () => idx > 0, action: () => idx > 0 && moveTabToGroup(tabId, groups[idx - 1].id) },
    { label: "Move to Next Group", enabled: () => idx < groups.length - 1, action: () => idx < groups.length - 1 && moveTabToGroup(tabId, groups[idx + 1].id) },
  ];
  import("./menus").then((m) => m.showContextMenu(items, x, y));
}

export function focusGroupByIndex(n: number) {
  const g = groups[n - 1];
  if (!g) return;
  setActiveGroup(g.id);
  g.view.focus();
}

export async function splitRight() {
  if (groups.length >= 3) {
    notice("Maximum 3 columns");
    return;
  }
  const container = document.getElementById("groups");
  if (!container) return;
  const avail = container.clientWidth;
  if (avail < (groups.length + 1) * 160) {
    notice("Not enough width to split");
    return;
  }
  const src = activeGroup();
  if (!src) return;
  const srcTab = src.tabs.find((t) => t.id === src.activeTabId);
  if (srcTab) srcTab.state = src.view.state;

  const dest = createGroupInternal();
  // createGroupInternal appended to the end of #groups; move it + a divider after src.
  const srcIdx = groups.indexOf(dest);
  groups.splice(srcIdx, 1);
  const insertAt = groups.indexOf(src) + 1;
  groups.splice(insertAt, 0, dest);

  const divider = document.createElement("div");
  divider.className = "group-divider";
  dest.dividerEl = divider;
  src.rootEl.after(divider, dest.rootEl);
  dest.rootEl.style.flexGrow = src.rootEl.style.flexGrow || "1";

  let moved: Tab | null = null;
  if (src.tabs.length >= 2 && src.activeTabId) {
    const ti = src.tabs.findIndex((t) => t.id === src.activeTabId);
    if (ti >= 0) {
      const [tab] = src.tabs.splice(ti, 1);
      moved = tab;
      dest.tabs.push(tab);
      dest.activeTabId = tab.id;
      const next = src.tabs[Math.min(ti, src.tabs.length - 1)];
      activateTab(src, next.id);
    }
  }
  if (moved) {
    dest.view.setState(moved.state);
  } else {
    dest.view.setState(emptyState());
  }

  attachDivider(divider, src, dest);
  setActiveGroup(dest.id);
  if (moved) {
    reapplyGlobals(dest);
    updateTabBarActive(dest);
    dest.view.setState(moved.state);
    reapplyGlobals(dest);
  }
  renderTabBar(src);
  renderTabBar(dest);
  updateEmptyState(src);
  updateEmptyState(dest);
  placeCluster();
  refreshStatusbar();
  updateWindowTitle();
  if (moved) dest.view.focus();
}

function attachDivider(divider: HTMLElement, left: EditorGroup, right: EditorGroup) {
  let dragging = false;
  let pointerId: number | null = null;
  let startX = 0;
  let startLF = 1;
  let startRF = 1;
  const growOf = (el: HTMLElement) => parseFloat(el.style.flexGrow || "1") || 1;
  const onDown = (e: PointerEvent) => {
    e.preventDefault();
    dragging = true;
    pointerId = e.pointerId;
    startX = e.clientX;
    startLF = growOf(left.rootEl);
    startRF = growOf(right.rootEl);
    divider.setPointerCapture(e.pointerId);
    divider.classList.add("dragging");
    document.body.style.userSelect = "none";
    document.body.style.cursor = "col-resize";
  };
  const onMove = (e: PointerEvent) => {
    if (!dragging || e.pointerId !== pointerId) return;
    const total = left.rootEl.getBoundingClientRect().width + right.rootEl.getBoundingClientRect().width;
    if (total <= 0) return;
    const startLeftW = (startLF / (startLF + startRF)) * total;
    const newLeftW = Math.min(Math.max(startLeftW + (e.clientX - startX), 160), total - 160);
    const sum = startLF + startRF;
    left.rootEl.style.flexGrow = String((newLeftW / total) * sum);
    right.rootEl.style.flexGrow = String(((total - newLeftW) / total) * sum);
  };
  const onUp = (e: PointerEvent) => {
    if (!dragging || e.pointerId !== pointerId) return;
    dragging = false;
    divider.classList.remove("dragging");
    document.body.style.userSelect = "";
    document.body.style.cursor = "";
    try { divider.releasePointerCapture(e.pointerId); } catch { /* noop */ }
    pointerId = null;
  };
  const onDbl = () => {
    const avg = (growOf(left.rootEl) + growOf(right.rootEl)) / 2;
    left.rootEl.style.flexGrow = String(avg);
    right.rootEl.style.flexGrow = String(avg);
  };
  divider.addEventListener("pointerdown", onDown);
  divider.addEventListener("pointermove", onMove);
  divider.addEventListener("pointerup", onUp);
  divider.addEventListener("pointercancel", onUp);
  divider.addEventListener("dblclick", onDbl);
  right.cleanup.push(() => {
    divider.removeEventListener("pointerdown", onDown);
    divider.removeEventListener("pointermove", onMove);
    divider.removeEventListener("pointerup", onUp);
    divider.removeEventListener("pointercancel", onUp);
    divider.removeEventListener("dblclick", onDbl);
  });
}

export async function openFileInTab(path: string) {
  for (const g of groups) {
    const existing = g.tabs.find((t) => t.path === path);
    if (existing) {
      setActiveGroup(g.id);
      activateTab(g, existing.id);
      return;
    }
  }
  const group = activeGroup();
  if (!group) return;
  const contents = await invoke<string>("read_file", { path });
  const name = path.split(/[\\/]/).pop()!;
  await addTab(group, path, name, contents);
}

export function newFile() {
  const group = activeGroup();
  if (!group) return;
  const n = group.tabs.filter((t) => t.path === null).length + 1;
  void addTab(group, null, `Untitled-${n}`, "");
}

export async function openFiles() {
  const selected = await open({ multiple: true, filters: [{ name: "All Files", extensions: ["*"] }] });
  if (!selected) return;
  const paths = Array.isArray(selected) ? selected : [selected];
  for (const p of paths) await openFileInTab(p);
}

async function writeTab(group: EditorGroup, tab: Tab, path: string) {
  const state = tab.id === group.activeTabId ? group.view.state : tab.state;
  const doc = state.doc.sliceString(0, state.doc.length, tab.lineEnding);
  await invoke("write_file", { path, contents: doc });
  tab.dirty = false;
  renderTabBar(group);
  updateWindowTitle();
  if (savedHook) savedHook(path);
}

export async function saveActive() {
  const group = activeGroup();
  if (!group) return;
  const tab = group.tabs.find((t) => t.id === group.activeTabId);
  if (!tab) return;
  if (!tab.path) {
    await saveAs();
    return;
  }
  try {
    await writeTab(group, tab, tab.path);
  } catch (e) {
    alert(`Failed to save file: ${e}`);
  }
}

export async function saveAs() {
  const group = activeGroup();
  if (!group) return;
  const tab = group.tabs.find((t) => t.id === group.activeTabId);
  if (!tab) return;
  const selected = await save({ filters: [{ name: "All Files", extensions: ["*"] }] });
  if (!selected) return;
  tab.path = selected;
  tab.name = selected.split(/[\\/]/).pop()!;
  try {
    await writeTab(group, tab, selected);
  } catch (e) {
    alert(`Failed to save file: ${e}`);
    return;
  }
  const lang = getLanguageFromPath(selected);
  if (lang) {
    const ext = await loadLanguageExtension(lang);
    if (ext) setTabLanguage(group, tab, ext);
  }
  renderTabBar(group);
  updateWindowTitle();
}

export async function saveAll() {
  for (const group of [...groups]) {
    for (const tab of [...group.tabs]) {
      if (!tab.dirty) continue;
      if (!tab.path) {
        setActiveGroup(group.id);
        activateTab(group, tab.id);
        await saveAs();
      } else {
        try {
          await writeTab(group, tab, tab.path);
        } catch (e) {
          alert(`Failed to save ${tab.name}: ${e}`);
        }
      }
    }
  }
  refreshStatusbar();
}

function findGroupOfTab(tabId: string): EditorGroup | undefined {
  return groups.find((g) => g.tabs.some((t) => t.id === tabId));
}

export async function closeTab(tabId: string) {
  const group = findGroupOfTab(tabId);
  if (!group) return;
  const idx = group.tabs.findIndex((t) => t.id === tabId);
  if (idx < 0) return;
  const tab = group.tabs[idx];

  if (tab.dirty) {
    const res = await message(`Save changes to ${tab.name}?`, {
      title: "Unsaved Changes",
      kind: "warning",
      buttons: "YesNoCancel",
    });
    if (res === "Cancel") return;
    if (res === "Yes") {
      if (!tab.path) {
        setActiveGroup(group.id);
        activateTab(group, tab.id);
        await saveAs();
        if (tab.dirty) return;
      } else {
        try {
          await writeTab(group, tab, tab.path);
        } catch (e) {
          alert(`Failed to save ${tab.name}: ${e}`);
          return;
        }
      }
    }
  }

  const wasActive = group.activeTabId === tabId;
  group.tabs.splice(idx, 1);

  if (wasActive) {
    if (group.tabs.length === 0) {
      group.activeTabId = null;
      group.view.setState(emptyState());
      if (groups.length > 1) {
        removeGroup(group);
        return;
      }
    } else {
      const next = group.tabs[idx] ?? group.tabs[idx - 1];
      activateTab(group, next.id);
      if (group.id === activeGroupId) updateWindowTitle();
      renderTabBar(group);
      return;
    }
  }
  renderTabBar(group);
  updateWindowTitle();
  refreshStatusbar();
}

export async function closeAll() {
  for (const group of [...groups]) {
    for (const tab of [...group.tabs]) {
      await closeTab(tab.id);
    }
  }
  for (const group of groups) {
    group.activeTabId = null;
    group.view.setState(emptyState());
    renderTabBar(group);
  }
  while (groups.length > 1) removeGroup(groups[groups.length - 1]);
  const g = activeGroup();
  if (g) {
    g.activeTabId = null;
    g.view.setState(emptyState());
    renderTabBar(g);
  }
  updateWindowTitle();
  refreshStatusbar();
}

export async function revertActive() {
  const group = activeGroup();
  if (!group) return;
  const tab = group.tabs.find((t) => t.id === group.activeTabId);
  if (!tab || !tab.path) return;
  try {
    const contents = await invoke<string>("read_file", { path: tab.path });
    tab.lineEnding = contents.includes("\r\n") ? "\r\n" : "\n";
    tab.state = buildTabState(tab, contents);
    tab.dirty = false;
    group.view.setState(tab.state);
    reapplyGlobals(group);
    renderTabBar(group);
    updateWindowTitle();
    const lang = getLanguageFromPath(tab.path);
    if (lang) {
      const ext = await loadLanguageExtension(lang);
      if (ext) setTabLanguage(group, tab, ext);
    }
    applyIndent(tab, contents, group);
  } catch (e) {
    alert(`Failed to revert file: ${e}`);
  }
}

export function hasUnsaved(): boolean {
  return groups.some((g) => g.tabs.some((t) => t.dirty));
}

export function setThemeSetting(theme: ThemeName) {
  settings.theme = theme;
  setThemeName(theme);
  reapplyAllGlobals();
  refreshStatusbar();
}

export function markTabDirty(tab: Tab) {
  tab.dirty = true;
  refreshTabDirty(tab);
  refreshStatusbar();
}

export function setEditorFontSize(size: number) {
  settings.editorFontSize = clampEditorFont(size);
  localStorage.setItem("editorZoom", String(settings.editorFontSize));
  reapplyAllGlobals();
  requestAnimationFrame(() => {
    for (const g of groups) g.view.requestMeasure();
  });
}

export function toggleWordWrap() {
  settings.wordWrap = !settings.wordWrap;
  localStorage.setItem("wordWrap", String(settings.wordWrap));
  reapplyAllGlobals();
}

export function setActiveGroup(id: string) {
  if (activeGroupId === id) return;
  const cur = groups.find((g) => g.id === activeGroupId);
  if (cur) {
    const t = cur.tabs.find((x) => x.id === cur.activeTabId);
    if (t) t.state = cur.view.state;
  }
  activeGroupId = id;
  paintActiveGroups();
  refreshStatusbar();
  updateWindowTitle();
}

export function notice(msg: string) {
  const el = document.getElementById("notice");
  if (!el) {
    alert(msg);
    return;
  }
  el.textContent = msg;
  el.style.display = "block";
  window.setTimeout(() => {
    el.style.display = "none";
  }, 3000);
}

const cluster = () => document.getElementById("tab-actions");

function placeCluster() {
  const c = cluster();
  if (!c || groups.length === 0) return;
  const last = groups[groups.length - 1];
  const anchor = last.editorHolderEl;
  if (c.parentElement !== last.tabbarEl || c.nextSibling !== anchor) {
    last.tabbarEl.appendChild(c);
  }
  c.style.display = "flex";
  const split = document.getElementById("tab-split");
  if (split) {
    const maxed = groups.length >= 3;
    split.toggleAttribute("disabled", maxed);
    split.title = maxed ? "Maximum 3 columns" : "Split Right (Ctrl+\\)";
  }
}

function paintActiveGroups() {
  for (const g of groups) g.rootEl.classList.toggle("active", g.id === activeGroupId);
}

export function reapplyAllGlobals() {
  for (const g of groups) reapplyGlobals(g);
}

export function setSavedHookPath(p: string) {
  if (savedHook) savedHook(p);
}

export function nextTab(delta: number) {
  const group = activeGroup();
  if (!group || group.tabs.length === 0) return;
  const idx = group.tabs.findIndex((t) => t.id === group.activeTabId);
  const next = (idx + delta + group.tabs.length) % group.tabs.length;
  activateTab(group, group.tabs[next].id);
}

async function relanguageTab(group: EditorGroup, tab: Tab) {
  const lang = getLanguageFromPath(tab.path);
  if (!lang) return;
  const ext = await loadLanguageExtension(lang);
  if (ext) setTabLanguage(group, tab, ext);
}

export async function renameTabPaths(oldPath: string, newPath: string) {
  const sep = oldPath.includes("\\") ? "\\" : "/";
  const prefix = oldPath.endsWith(sep) ? oldPath : oldPath + sep;
  for (const group of groups) {
    let changed = false;
    for (const tab of group.tabs) {
      if (!tab.path) continue;
      if (tab.path === oldPath) {
        tab.path = newPath;
        tab.name = newPath.split(/[\\/]/).pop()!;
        changed = true;
        await relanguageTab(group, tab);
      } else if (tab.path.startsWith(prefix)) {
        tab.path = newPath + tab.path.slice(oldPath.length);
        tab.name = tab.path.split(/[\\/]/).pop()!;
        changed = true;
        await relanguageTab(group, tab);
      }
    }
    if (changed) {
      renderTabBar(group);
      updateWindowTitle();
    }
  }
}

export function detachTabsUnder(path: string) {
  const sep = path.includes("\\") ? "\\" : "/";
  const prefix = path.endsWith(sep) ? path : path + sep;
  for (const group of groups) {
    let changed = false;
    for (const tab of group.tabs) {
      if (!tab.path) continue;
      if (tab.path === path || tab.path.startsWith(prefix)) {
        tab.path = null;
        tab.dirty = true;
        changed = true;
      }
    }
    if (changed) {
      renderTabBar(group);
      updateWindowTitle();
    }
  }
}

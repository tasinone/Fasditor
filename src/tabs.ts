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
import { search, searchKeymap, highlightSelectionMatches } from "@codemirror/search";
import { createSearchPanel } from "./prompt-bar";
import { themeCompartment, getTheme, getInitialTheme, setThemeName, type ThemeName } from "./theme";
import { chevronRight, chevronDown } from "./icons";

function createChevronElement(open: boolean): HTMLElement {
  const el = document.createElement("div");
  el.className = "cm-fold-chevron";
  el.innerHTML = open ? chevronDown : chevronRight;
  return el;
}
import { getLanguageFromPath, loadLanguageExtension } from "./lang";
import { detectIndent, DEFAULT_INDENT, DEFAULT_INDENT_SIZE } from "./indent";
import { notifyStatusbar, refreshStatusbar } from "./statusbar";

function defaultLineEnding(): string {
  return navigator.userAgent.includes("Windows") ? "\r\n" : "\n";
}

function isUnsupportedEncodingError(e: unknown): boolean {
  return String(e).includes("stream did not contain valid UTF-8");
}

function isUnsupportedEncodingText(path: string): boolean {
  return /\.(png|jpe?g|gif|webp|ico|bmp|tiff?|pdf|zip|gz|bz2|xz|7z|rar|tar|exe|dll|so|dylib|class|jar|war|wasm|mp3|mp4|mov|avi|mkv|wav|flac|ogg|bin|dat)$/i.test(path);
}
import { xIcon } from "./icons";
import { enableTabDrag } from "./tab-drag";

export interface Tab {
  id: string;
  path: string | null;
  name: string;
  state: EditorState;
  dirty: boolean;
  languageCompartment: Compartment;
  indentCompartment: Compartment;
  lineEnding: string;
  unsupported: boolean;
}

export interface EditorGroup {
  id: string;
  tabs: Tab[];
  activeTabId: string | null;
  view: EditorView;
  tabBarEl: HTMLElement;
  editorEl: HTMLElement;
  leftArrowEl: HTMLElement;
  rightArrowEl: HTMLElement;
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
    search({ createPanel: createSearchPanel }),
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
    unsupported: false,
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
  updateEmptyState(group);
}

function setTabLanguage(group: EditorGroup, tab: Tab, ext: Extension) {
  if (group.activeTabId === tab.id) {
    group.view.dispatch({ effects: tab.languageCompartment.reconfigure(ext) });
    tab.state = group.view.state;
  } else {
    tab.state = tab.state.update({ effects: tab.languageCompartment.reconfigure(ext) }).state;
  }
}

async function addTab(group: EditorGroup, path: string | null, name: string, doc: string, unsupported = false): Promise<Tab> {
  const tab = createTabShell(path, name, doc);
  tab.unsupported = unsupported;
  group.tabs.push(tab);
  renderTabBar(group);
  activateTab(group, tab.id);
  updateArrows(group);
  const lang = getLanguageFromPath(path);
  if (lang && !unsupported) {
    const ext = await loadLanguageExtension(lang);
    if (ext) setTabLanguage(group, tab, ext);
  }
  if (path && !unsupported) applyIndent(tab, doc, group);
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
  const activeTab = group.tabs.find((t) => t.id === group.activeTabId);
  const unsupported = !!activeTab?.unsupported;
  if (group.editorEl) group.editorEl.style.display = empty || unsupported ? "none" : "";
  const el = document.getElementById("empty-state");
  if (el) el.style.display = empty ? "flex" : "none";
  const unsupportedEl = document.getElementById("unsupported-state");
  if (unsupportedEl) unsupportedEl.style.display = unsupported ? "flex" : "none";
  const tabbar = document.getElementById("tabbar");
  if (tabbar) tabbar.style.display = empty ? "none" : "";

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

export function createGroup(
  editorEl: HTMLElement,
  stripEl: HTMLElement,
  leftEl: HTMLElement,
  rightEl: HTMLElement,
): EditorGroup {
  const group: EditorGroup = {
    id: `group-${++groupCounter}`,
    tabs: [],
    activeTabId: null,
    view: null as unknown as EditorView,
    tabBarEl: stripEl,
    editorEl,
    leftArrowEl: leftEl,
    rightArrowEl: rightEl,
  };
  group.view = new EditorView({
    state: EditorState.create({
      extensions: [
        ...baseExtensions(),
        themeCompartment.of(getTheme(settings.theme)),
        wordWrapCompartment.of(settings.wordWrap ? EditorView.lineWrapping : []),
      ],
    }),
    parent: editorEl,
  });
  groups.push(group);
  activeGroupId = group.id;

  stripEl.addEventListener("click", (e) => {
    const target = e.target as HTMLElement;
    const tabEl = target.closest(".tab") as HTMLElement | null;
    if (!tabEl) return;
    const id = tabEl.dataset.id!;
    if (target.closest(".tab-close")) {
      closeTab(id);
    } else {
      activateTab(group, id);
    }
  });
  stripEl.addEventListener("auxclick", (e) => {
    if (e.button !== 1) return;
    const tabEl = (e.target as HTMLElement).closest(".tab") as HTMLElement | null;
    if (!tabEl) return;
    e.preventDefault();
    closeTab(tabEl.dataset.id!);
  });

  let ticking = false;
  stripEl.addEventListener(
    "scroll",
    () => {
      if (ticking) return;
      ticking = true;
      requestAnimationFrame(() => {
        updateArrows(group);
        ticking = false;
      });
    },
    { passive: true },
  );

  stripEl.addEventListener(
    "wheel",
    (e) => {
      if (stripEl.scrollWidth > stripEl.clientWidth + 1) {
        e.preventDefault();
        stripEl.scrollLeft += e.deltaY;
      }
    },
    { passive: false },
  );

  const ro = new ResizeObserver(() => updateArrows(group));
  ro.observe(stripEl);

  leftEl.addEventListener("click", () => stripEl.scrollBy({ left: -200, behavior: "smooth" }));
  rightEl.addEventListener("click", () => stripEl.scrollBy({ left: 200, behavior: "smooth" }));

  enableTabDrag(group);
  updateEmptyState(group);

  return group;
}

export async function openFileInTab(path: string) {
  const group = activeGroup();
  if (!group) return;
  const existing = group.tabs.find((t) => t.path === path);
  if (existing) {
    activateTab(group, existing.id);
    return;
  }
  const name = path.split(/[\\/]/).pop()!;
  if (isUnsupportedEncodingText(path)) {
    await addTab(group, path, name, "", true);
    return;
  }
  try {
    const contents = await invoke<string>("read_file", { path });
    await addTab(group, path, name, contents);
  } catch (e) {
    if (isUnsupportedEncodingError(e) || isUnsupportedEncodingText(path)) {
      await addTab(group, path, name, "", true);
      return;
    }
    throw e;
  }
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
  if (tab.unsupported) return;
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
  if (!tab || tab.unsupported) return;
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
  if (!tab || tab.unsupported) return;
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
  const group = activeGroup();
  if (!group) return;
  for (const tab of [...group.tabs]) {
    if (!tab.dirty || tab.unsupported) continue;
    if (!tab.path) {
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

export async function closeTab(tabId: string) {
  const group = activeGroup();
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
      group.view.setState(
        EditorState.create({
          extensions: [
            ...baseExtensions(),
            themeCompartment.of(getTheme(settings.theme)),
            wordWrapCompartment.of(settings.wordWrap ? EditorView.lineWrapping : []),
          ],
        }),
      );
    } else {
      const next = group.tabs[idx] ?? group.tabs[idx - 1];
      activateTab(group, next.id);
    }
  }
  renderTabBar(group);
  updateWindowTitle();
}

export async function closeAll() {
  const group = activeGroup();
  if (!group) return;
  for (const tab of [...group.tabs]) {
    await closeTab(tab.id);
  }
}

export async function revertActive() {
  const group = activeGroup();
  if (!group) return;
  const tab = group.tabs.find((t) => t.id === group.activeTabId);
  if (!tab || !tab.path || tab.unsupported) return;
  try {
    const contents = await invoke<string>("read_file", { path: tab.path });
    tab.lineEnding = contents.includes("\r\n") ? "\r\n" : "\n";
    tab.state = buildTabState(tab, contents);
    tab.unsupported = false;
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
    if (isUnsupportedEncodingError(e)) {
      tab.unsupported = true;
      updateEmptyState(group);
      return;
    }
    alert(`Failed to revert file: ${e}`);
  }
}

export function hasUnsaved(): boolean {
  return groups.some((g) => g.tabs.some((t) => t.dirty));
}

export function setThemeSetting(theme: ThemeName) {
  settings.theme = theme;
  setThemeName(theme);
  const group = activeGroup();
  if (group) reapplyGlobals(group);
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
  const group = activeGroup();
  if (group) reapplyGlobals(group);
  requestAnimationFrame(() => activeGroup()?.view.requestMeasure());
}

export function toggleWordWrap() {
  settings.wordWrap = !settings.wordWrap;
  localStorage.setItem("wordWrap", String(settings.wordWrap));
  const group = activeGroup();
  if (group) reapplyGlobals(group);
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
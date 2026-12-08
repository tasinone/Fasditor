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

type MediaKind = "image" | "audio" | "video";

function mediaKind(path: string): MediaKind | null {
  const ext = path.split(".").pop()!.toLowerCase();
  if (["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "avif", "svg"].includes(ext)) return "image";
  if (["mp3", "wav", "ogg", "oga", "flac", "m4a", "aac", "opus"].includes(ext)) return "audio";
  if (["mp4", "webm", "ogv", "mov", "m4v"].includes(ext)) return "video";
  return null;
}

function mediaMime(path: string): string {
  const ext = path.split(".").pop()!.toLowerCase();
  switch (ext) {
    case "png": return "image/png";
    case "jpg":
    case "jpeg": return "image/jpeg";
    case "gif": return "image/gif";
    case "webp": return "image/webp";
    case "bmp": return "image/bmp";
    case "ico": return "image/x-icon";
    case "avif": return "image/avif";
    case "svg": return "image/svg+xml";
    case "mp3": return "audio/mpeg";
    case "wav": return "audio/wav";
    case "ogg":
    case "oga": return "audio/ogg";
    case "ogv": return "video/ogg";
    case "flac": return "audio/flac";
    case "m4a": return "audio/mp4";
    case "aac": return "audio/aac";
    case "opus": return "audio/opus";
    case "mp4":
    case "m4v": return "video/mp4";
    case "webm": return "video/webm";
    case "mov": return "video/quicktime";
    default: return "application/octet-stream";
  }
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
  media: { kind: "image" | "audio" | "video"; src: string } | null;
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
  tabbarEl: HTMLElement;
  emptyEl: HTMLElement;
  unsupportedEl: HTMLElement;
  mediaEl: HTMLElement;
  paneEl: HTMLElement;
  splitEl?: HTMLButtonElement;
  resizeObserver?: ResizeObserver;
}

export interface PaneElements {
  editorEl: HTMLElement;
  stripEl: HTMLElement;
  leftEl: HTMLElement;
  rightEl: HTMLElement;
  tabbarEl: HTMLElement;
  emptyEl: HTMLElement;
  unsupportedEl: HTMLElement;
  mediaEl: HTMLElement;
  paneEl: HTMLElement;
  splitEl?: HTMLButtonElement;
}

export const MAX_EDITOR_GROUPS = 3;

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

export function getGroupCount(): number {
  return groups.length;
}

function updatePaneActiveClasses() {
  for (const g of groups) g.paneEl.classList.toggle("active-pane", g.id === activeGroupId);
}

export function updateSplitButtons() {
  const disabled = groups.length >= MAX_EDITOR_GROUPS;
  for (const g of groups) {
    if (!g.splitEl) continue;
    g.splitEl.disabled = disabled;
    g.splitEl.title = disabled ? "Maximum 3 columns" : "Split Editor Right";
  }
}

export function setActiveGroup(group: EditorGroup) {
  if (!groups.includes(group)) return;
  if (activeGroupId === group.id) {
    updatePaneActiveClasses();
    return;
  }
  const current = groups.find((g) => g.id === activeGroupId);
  if (current) {
    const tab = current.tabs.find((t) => t.id === current.activeTabId);
    if (tab) tab.state = current.view.state;
  }
  activeGroupId = group.id;
  updatePaneActiveClasses();
  updateWindowTitle();
  refreshStatusbar();
  updateEmptyState(group);
}

function removeGroup(group: EditorGroup) {
  const idx = groups.indexOf(group);
  if (idx < 0) return;
  const wasActive = activeGroupId === group.id;
  groups.splice(idx, 1);
  group.resizeObserver?.disconnect();
  group.view.destroy();
  group.paneEl.remove();
  if (wasActive) {
    const next = groups[Math.min(idx, groups.length - 1)];
    activeGroupId = next?.id ?? null;
  }
  updatePaneActiveClasses();
  updateSplitButtons();
  if (wasActive) {
    const next = activeGroup();
    if (next?.activeTabId) activateTab(next, next.activeTabId);
    updateWindowTitle();
    refreshStatusbar();
  }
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
      ...searchKeymap.filter((b) => b.key !== "Mod-g" && b.mac !== "Cmd-g" && b.key !== "Mod-Alt-g" && b.mac !== "Cmd-Alt-g"),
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
    media: null,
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
  setActiveGroup(group);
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

async function addTab(group: EditorGroup, path: string | null, name: string, doc: string, unsupported = false, media: { kind: MediaKind; src: string } | null = null): Promise<Tab> {
  const tab = createTabShell(path, name, doc);
  tab.unsupported = unsupported;
  tab.media = media;
  group.tabs.push(tab);
  renderTabBar(group);
  activateTab(group, tab.id);
  updateArrows(group);
  const lang = getLanguageFromPath(path);
  if (lang && !unsupported && !media) {
    const ext = await loadLanguageExtension(lang);
    if (ext) setTabLanguage(group, tab, ext);
  }
  if (path && !unsupported && !media) applyIndent(tab, doc, group);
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
  const media = activeTab?.media ?? null;
  if (group.editorEl) group.editorEl.style.display = empty || unsupported || media ? "none" : "";
  if (group.emptyEl) group.emptyEl.style.display = empty ? "flex" : "none";
  if (group.unsupportedEl) group.unsupportedEl.style.display = unsupported ? "flex" : "none";
  const mediaEl = group.mediaEl;
  if (mediaEl) {
    mediaEl.style.display = media ? "flex" : "none";
    if (media) {
      const targets: Record<MediaKind, string> = { image: "img", audio: "audio", video: "video" };
      for (const kind of ["image", "audio", "video"] as MediaKind[]) {
        const node = mediaEl.querySelector(targets[kind]) as HTMLMediaElement | null;
        if (!node) continue;
        if (kind === media.kind) {
          node.style.display = "";
          if (node.getAttribute("src") !== media.src) node.setAttribute("src", media.src);
        } else {
          try { node.pause(); } catch { /* noop */ }
          node.style.display = "none";
        }
      }
    } else {
      mediaEl.querySelectorAll("video, audio").forEach((n) => {
        try { (n as HTMLMediaElement).pause(); } catch { /* noop */ }
      });
    }
  }
  if (group.tabbarEl) group.tabbarEl.style.display = empty ? "none" : "";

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

export function createGroup(els: PaneElements): EditorGroup {
  const { editorEl, stripEl, leftEl, rightEl } = els;
  const group: EditorGroup = {
    id: `group-${++groupCounter}`,
    tabs: [],
    activeTabId: null,
    view: null as unknown as EditorView,
    tabBarEl: stripEl,
    editorEl,
    leftArrowEl: leftEl,
    rightArrowEl: rightEl,
    tabbarEl: els.tabbarEl,
    emptyEl: els.emptyEl,
    unsupportedEl: els.unsupportedEl,
    mediaEl: els.mediaEl,
    paneEl: els.paneEl,
    splitEl: els.splitEl,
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
  updatePaneActiveClasses();
  updateSplitButtons();

  els.paneEl.addEventListener("pointerdown", () => setActiveGroup(group), true);
  group.view.dom.addEventListener("focusin", () => setActiveGroup(group));

  stripEl.addEventListener("click", (e) => {
    setActiveGroup(group);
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
    setActiveGroup(group);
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
  group.resizeObserver = ro;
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
  const kind = mediaKind(path);
  if (kind) {
    try {
      const b64 = await invoke<string>("read_file_bytes", { path });
      const src = `data:${mediaMime(path)};base64,${b64}`;
      await addTab(group, path, name, "", false, { kind, src });
      return;
    } catch {
      await addTab(group, path, name, "", true);
      return;
    }
  }
  try {
    const contents = await invoke<string>("read_file", { path });
    await addTab(group, path, name, contents);
  } catch (e) {
    if (isUnsupportedEncodingError(e)) {
      await addTab(group, path, name, "", true);
      return;
    }
    throw e;
  }
}

export function newFile() {
  const group = activeGroup();
  if (!group) return;
  let max = 0;
  for (const g of groups) {
    for (const t of g.tabs) {
      if (t.path !== null) continue;
      const m = t.name.match(/^Untitled-(\d+)$/);
      if (m) max = Math.max(max, parseInt(m[1], 10));
    }
  }
  const n = max + 1;
  void addTab(group, null, `Untitled-${n}`, "");
}

export async function openFiles() {
  const selected = await open({ multiple: true, filters: [{ name: "All Files", extensions: ["*"] }] });
  if (!selected) return;
  const paths = Array.isArray(selected) ? selected : [selected];
  for (const p of paths) await openFileInTab(p);
}

async function writeTab(group: EditorGroup, tab: Tab, path: string) {
  if (tab.unsupported || tab.media) return;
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
  if (!tab || tab.unsupported || tab.media) return;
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
  if (!tab || tab.unsupported || tab.media) return;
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
    if (!tab.dirty || tab.unsupported || tab.media) continue;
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

  if (group.tabs.length === 0 && groups.length > 1) {
    group.activeTabId = null;
    removeGroup(group);
    updateWindowTitle();
    refreshStatusbar();
    updateSplitButtons();
    return;
  }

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
  if (!tab || !tab.path || tab.unsupported || tab.media) return;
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
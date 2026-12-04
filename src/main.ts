import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import {
  activeGroup,
  createGroup,
  settings,
  setThemeSetting,
  toggleWordWrap,
  openFileInTab,
  newFile,
  openFiles,
  saveActive,
  saveAs,
  saveAll,
  closeTab,
  closeAll,
  revertActive,
  hasUnsaved,
  nextTab,
} from "./tabs";
import { getThemeColors, type ThemeName } from "./theme";
import { chevronRight, chevronDown, squareChevronLeft, squareChevronRight, play, squareTerminal } from "./icons";

import "./fonts.css";

let currentFolderPath: string | null = null;
let treeEl: HTMLElement;
let sidebarEl: HTMLElement;
let sidebarHeaderEl: HTMLElement;

interface DirEntry {
  name: string;
  path: string;
  is_dir: boolean;
}

interface TreeNode {
  path: string;
  name: string;
  is_dir: boolean;
  depth: number;
  children: TreeNode[] | null;
  loaded: boolean;
  rowEl: HTMLElement | null;
  childrenEl: HTMLElement | null;
}

const treeCache = new Map<string, TreeNode>();
const expandedMap = new Map<string, boolean>();

function applyThemeColors(theme: ThemeName) {
  const colors = getThemeColors(theme);
  const root = document.documentElement;
  root.style.setProperty("--bg", colors.bg);
  root.style.setProperty("--sidebar", colors.sidebar);
  root.style.setProperty("--crust", colors.crust);
  root.style.setProperty("--line", colors.line);
  root.style.setProperty("--selection", colors.selection);
  root.style.setProperty("--comment", colors.comment);
  root.style.setProperty("--fg", colors.fg);
  root.style.setProperty("--keyword", colors.keyword);
  root.style.setProperty("--string", colors.string);
  root.style.setProperty("--number", colors.number);
  root.style.setProperty("--function", colors.function);
  root.style.setProperty("--type", colors.type);
  root.style.setProperty("--constant", colors.constant);
  root.style.setProperty("--variable", colors.variable);
  root.style.setProperty("--tag", colors.tag);
  root.style.setProperty("--attribute", colors.attribute);
  root.style.setProperty("--operator", colors.operator);
  root.style.setProperty("--cursor", colors.cursor);
  root.style.setProperty("--error", colors.error);
  root.style.setProperty("--border", colors.border);
}

function toggleTheme() {
  const next: ThemeName = settings.theme === "catppuccin-mocha" ? "github-light" : "catppuccin-mocha";
  setThemeSetting(next);
  applyThemeColors(next);
}

function updateSidebarHeader() {
  if (currentFolderPath) {
    const folderName = currentFolderPath.split(/[\\/]/).pop()! || currentFolderPath;
    sidebarHeaderEl.textContent = folderName;
  } else {
    sidebarHeaderEl.textContent = "EXPLORER";
  }
}

function setSidebarVisible(visible: boolean) {
  sidebarEl.style.display = visible ? "flex" : "none";
}

function countFiles(entries: DirEntry[]): number {
  return entries.filter((e) => !e.is_dir).length;
}

function createRow(node: TreeNode): HTMLElement {
  const row = document.createElement("div");
  row.className = "tree-row" + (node.is_dir ? " folder" : "");
  row.dataset.path = node.path;
  row.dataset.type = node.is_dir ? "folder" : "file";
  row.style.paddingLeft = `${8 + node.depth * 12}px`;

  const chevronSlot = document.createElement("div");
  chevronSlot.className = "tree-chevron";
  if (node.is_dir) {
    chevronSlot.innerHTML = chevronRight;
  }
  row.appendChild(chevronSlot);

  const name = document.createElement("span");
  name.className = "tree-name";
  name.textContent = node.name;
  row.appendChild(name);

  node.rowEl = row;
  return row;
}

function createChildrenContainer(node: TreeNode): HTMLElement {
  const childrenEl = document.createElement("div");
  childrenEl.className = "tree-children collapsed";
  node.childrenEl = childrenEl;
  return childrenEl;
}

function renderNode(node: TreeNode): HTMLElement {
  const wrapper = document.createElement("div");
  wrapper.className = "tree-node";
  wrapper.appendChild(createRow(node));
  if (node.is_dir) {
    wrapper.appendChild(createChildrenContainer(node));
  }
  return wrapper;
}

async function loadAndRenderChildren(node: TreeNode) {
  if (node.loaded && node.children) {
    renderChildren(node);
    return;
  }
  try {
    const entries = await invoke<DirEntry[]>("list_dir", { path: node.path });
    entries.sort((a, b) => {
      if (a.is_dir !== b.is_dir) return a.is_dir ? -1 : 1;
      return a.name.toLowerCase().localeCompare(b.name.toLowerCase());
    });
    node.children = entries.map((e) => ({
      path: e.path,
      name: e.name,
      is_dir: e.is_dir,
      depth: node.depth + 1,
      children: null,
      loaded: false,
      rowEl: null,
      childrenEl: null,
    }));
    node.loaded = true;
    for (const child of node.children) treeCache.set(child.path, child);
    renderChildren(node);
  } catch (e) {
    console.error("Failed to load directory:", e);
    const errorEl = document.createElement("div");
    errorEl.className = "tree-error";
    errorEl.textContent = String(e);
    node.childrenEl!.appendChild(errorEl);
  }
}

function renderChildren(node: TreeNode) {
  if (!node.children || !node.childrenEl) return;
  node.childrenEl.innerHTML = "";
  for (const child of node.children) node.childrenEl.appendChild(renderNode(child));
  const expanded = expandedMap.get(node.path) ?? false;
  node.childrenEl.classList.toggle("collapsed", !expanded);
  updateChevron(node, expanded);
}

function updateChevron(node: TreeNode, expanded: boolean) {
  if (!node.rowEl || !node.is_dir) return;
  const chevronSlot = node.rowEl.querySelector(".tree-chevron");
  if (chevronSlot) {
    chevronSlot.innerHTML = expanded ? chevronDown : chevronRight;
  }
  expandedMap.set(node.path, expanded);
}

function toggleFolder(node: TreeNode) {
  if (!node.is_dir || !node.childrenEl) return;
  const expanded = !expandedMap.get(node.path);
  expandedMap.set(node.path, expanded);
  if (expanded) {
    if (!node.loaded) {
      loadAndRenderChildren(node);
    } else {
      node.childrenEl.classList.remove("collapsed");
      updateChevron(node, true);
    }
  } else {
    node.childrenEl.classList.add("collapsed");
    updateChevron(node, false);
  }
}

function selectFile(path: string | null) {
  document.querySelectorAll(".tree-row.selected").forEach((el) => el.classList.remove("selected"));
  if (!path) return;
  const row = treeEl.querySelector(`.tree-row[data-path="${path.replace(/\\/g, "\\\\")}"]`);
  row?.classList.add("selected");
}

async function openFileFromTree(path: string) {
  try {
    await openFileInTab(path);
    selectFile(path);
  } catch (e) {
    alert(`Failed to open file: ${e}`);
  }
}

function handleTreeClick(e: MouseEvent) {
  const target = e.target as HTMLElement;
  const row = target.closest("[data-type]") as HTMLElement | null;
  if (!row || row === treeEl) return;
  const path = row.dataset.path!;
  const type = row.dataset.type!;
  if (type === "folder") {
    const node = treeCache.get(path);
    if (node) toggleFolder(node);
  } else {
    void openFileFromTree(path);
  }
}

export async function openFolder() {
  const selected = await open({ directory: true, multiple: false });
  if (!selected) return;
  const path = Array.isArray(selected) ? selected[0] : selected;
  currentFolderPath = path;
  treeCache.clear();
  try {
    const entries = await invoke<DirEntry[]>("list_dir", { path });
    const fileCount = countFiles(entries);
    entries.sort((a, b) => {
      if (a.is_dir !== b.is_dir) return a.is_dir ? -1 : 1;
      return a.name.toLowerCase().localeCompare(b.name.toLowerCase());
    });
    treeEl.innerHTML = "";
    const rootNode: TreeNode = {
      path,
      name: path.split(/[\\/]/).pop()! || path,
      is_dir: true,
      depth: 0,
      children: entries.map((e) => ({
        path: e.path,
        name: e.name,
        is_dir: e.is_dir,
        depth: 1,
        children: null,
        loaded: false,
        rowEl: null,
        childrenEl: null,
      })),
      loaded: true,
      rowEl: null,
      childrenEl: null,
    };
    treeCache.set(path, rootNode);
    for (const child of rootNode.children!) {
      treeCache.set(child.path, child);
      treeEl.appendChild(renderNode(child));
    }
    updateSidebarHeader();
    setSidebarVisible(fileCount > 1);
    const group = activeGroup();
    const activeTab = group?.tabs.find((t) => t.id === group.activeTabId);
    selectFile(activeTab?.path ?? null);
  } catch (e) {
    alert(`Failed to open folder: ${e}`);
  }
}

export function closeFolder() {
  currentFolderPath = null;
  treeEl.innerHTML = "";
  treeCache.clear();
  updateSidebarHeader();
  setSidebarVisible(false);
}

function activeTabPath(): string | null {
  const group = activeGroup();
  return group?.tabs.find((t) => t.id === group.activeTabId)?.path ?? null;
}

export async function openTerminalHere() {
  let dir = currentFolderPath;
  if (!dir) {
    const p = activeTabPath();
    if (p) {
      const cut = Math.max(p.lastIndexOf("\\"), p.lastIndexOf("/"));
      dir = cut > 0 ? p.slice(0, cut) : p;
    }
  }
  try {
    await invoke("open_terminal", { path: dir ?? "" });
  } catch (e) {
    alert(`Failed to open terminal: ${e}`);
  }
}

function handleKeydown(e: KeyboardEvent) {
  const mod = e.ctrlKey || e.metaKey;
  const key = e.key.toLowerCase();
  const group = activeGroup();
  const activeId = group?.activeTabId ?? null;

  if (mod && key === "n") {
    e.preventDefault();
    newFile();
  } else if (mod && key === "o" && e.shiftKey) {
    e.preventDefault();
    void openFolder();
  } else if (mod && key === "o") {
    e.preventDefault();
    void openFiles();
  } else if (mod && key === "s" && e.shiftKey) {
    e.preventDefault();
    void saveAs();
  } else if (mod && key === "s") {
    e.preventDefault();
    void saveActive();
  } else if (mod && key === "w") {
    e.preventDefault();
    if (activeId) void closeTab(activeId);
  } else if (mod && e.key === "Tab") {
    e.preventDefault();
    nextTab(e.shiftKey ? -1 : 1);
  } else if (mod && (e.key === "PageDown" || e.key === "PageUp")) {
    e.preventDefault();
    nextTab(e.key === "PageDown" ? 1 : -1);
  } else if (mod && e.key === "`") {
    e.preventDefault();
    void openTerminalHere();
  } else if (e.altKey && key === "z") {
    e.preventDefault();
    toggleWordWrap();
  } else if (mod && e.shiftKey && key === "t") {
    e.preventDefault();
    toggleTheme();
  }
}

window.addEventListener("keydown", handleKeydown, true);

window.addEventListener("beforeunload", (e) => {
  if (hasUnsaved()) {
    e.preventDefault();
    e.returnValue = "";
    return "";
  }
});

window.addEventListener("DOMContentLoaded", () => {
  sidebarEl = document.getElementById("sidebar")!;
  treeEl = document.getElementById("tree")!;
  sidebarHeaderEl = document.getElementById("sidebar-header")!;

  treeEl.addEventListener("click", handleTreeClick);

  applyThemeColors(settings.theme);

  const editorEl = document.getElementById("editor")!;
  const stripEl = document.getElementById("tab-strip")!;
  const leftEl = document.getElementById("tab-left")!;
  const rightEl = document.getElementById("tab-right")!;
  leftEl.innerHTML = squareChevronLeft;
  rightEl.innerHTML = squareChevronRight;
  const playEl = document.getElementById("tab-play")!;
  playEl.innerHTML = play;
  playEl.title = "Coming soon: live preview";
  const termEl = document.getElementById("tab-terminal")!;
  termEl.innerHTML = squareTerminal;
  termEl.title = "Open terminal here (Ctrl+`)";
  createGroup(editorEl, stripEl, leftEl, rightEl);

  termEl.addEventListener("click", () => void openTerminalHere());

  updateSidebarHeader();
  setSidebarVisible(false);
});

export {
  newFile,
  openFiles,
  saveActive,
  saveAs,
  saveAll,
  closeTab,
  closeAll,
  revertActive,
  hasUnsaved,
};
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import {
  activeGroup,
  createGroup,
  getGroupCount,
  MAX_EDITOR_GROUPS,
  settings,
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
  setFolderOpen,
  setThemeSetting,
  setProjectFolder,
  setSavedHook,
  renameTabPaths,
  detachTabsUnder,
  type EditorGroup,
} from "./tabs";
import { applyThemeVars, resolveToggleTheme, initSavedUserTheme, type ThemeName } from "./theme";
import { chevronRight, chevronDown, tabLeft, tabRight, play, squareTerminal, columns2, filePlusCorner, folderPlusCorner, copyMinus } from "./icons";
import { initTitlebar } from "./titlebar";
import { showPromptBar, isValidName } from "./prompt-bar";
import { showContextMenu, type MenuItem } from "./menus";
import { initZoom } from "./zoom";
import { initStatusbar, setStatusMessage } from "./statusbar";
import { initLive, toggleLive, reloadLive } from "./live";

import "./fonts.css";

let currentFolderPath: string | null = null;
let selectedPath: string | null = null;
let treeEl: HTMLElement;
let sidebarEl: HTMLElement;
let sidebarTitleEl: HTMLElement;
let sidebarActionsEl: HTMLElement;

const SIDEBAR_MIN = 160;
const SIDEBAR_DEFAULT = 240;
const SIDEBAR_MAX_CAP = 600;

function sidebarMax() {
  return Math.min(SIDEBAR_MAX_CAP, window.innerWidth * 0.5);
}
function clampSidebarWidth(w: number) {
  return Math.min(sidebarMax(), Math.max(SIDEBAR_MIN, w));
}
function applySidebarWidth(w: number) {
  sidebarEl.style.width = `${clampSidebarWidth(w)}px`;
}
function saveSidebarWidth() {
  const w = parseInt(sidebarEl.style.width, 10);
  if (!isNaN(w)) localStorage.setItem("sidebarWidth", String(w));
}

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

export function applyThemeColors(theme: ThemeName) {
  applyThemeVars(theme);
}

function updateSidebarHeader() {
  if (currentFolderPath) {
    const folderName = currentFolderPath.split(/[\\/]/).pop()! || currentFolderPath;
    sidebarTitleEl.textContent = folderName;
    sidebarActionsEl.style.display = "flex";
  } else {
    sidebarTitleEl.textContent = "EXPLORER";
    sidebarActionsEl.style.display = "none";
  }
}

function setSidebarVisible(visible: boolean) {
  sidebarEl.style.display = visible ? "flex" : "none";
  const r = document.getElementById("sidebar-resizer");
  if (r) r.style.display = visible ? "block" : "none";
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
  selectedPath = path;
  if (type === "folder") {
    const node = treeCache.get(path);
    if (node) toggleFolder(node);
  } else {
    void openFileFromTree(path);
  }
}

async function renderTree(path: string) {
  const entries = await invoke<DirEntry[]>("list_dir", { path });
  const fileCount = countFiles(entries);
  entries.sort((a, b) => {
    if (a.is_dir !== b.is_dir) return a.is_dir ? -1 : 1;
    return a.name.toLowerCase().localeCompare(b.name.toLowerCase());
  });
  treeEl.innerHTML = "";
  treeCache.clear();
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
}

export async function openFolder() {
  const selected = await open({ directory: true, multiple: false });
  if (!selected) return;
  const path = Array.isArray(selected) ? selected[0] : selected;
  currentFolderPath = path;
  selectedPath = null;
  setProjectFolder(path);
  setFolderOpen(true);
  try {
    await renderTree(path);
  } catch (e) {
    alert(`Failed to open folder: ${e}`);
  }
}

async function refreshTree() {
  if (!currentFolderPath) return;
  try {
    await renderTree(currentFolderPath);
  } catch (e) {
    console.error(e);
  }
}

function joinPath(dir: string, name: string): string {
  const sep = dir.includes("\\") ? "\\" : "/";
  return dir.endsWith("\\") || dir.endsWith("/") ? dir + name : dir + sep + name;
}

function targetDir(): string | null {
  if (!currentFolderPath) return null;
  if (!selectedPath) return currentFolderPath;
  const node = treeCache.get(selectedPath);
  if (node?.is_dir) return selectedPath;
  const cut = Math.max(selectedPath.lastIndexOf("\\"), selectedPath.lastIndexOf("/"));
  return cut > 0 ? selectedPath.slice(0, cut) : currentFolderPath;
}

async function refreshFolder(dir: string, selectPath: string | null) {
  const node = treeCache.get(dir);
  if (!node || !node.is_dir || !node.childrenEl) {
    await refreshTree();
    if (selectPath) selectFile(selectPath);
    return;
  }
  node.loaded = false;
  node.children = null;
  expandedMap.set(dir, true);
  await loadAndRenderChildren(node);
  if (selectPath) selectFile(selectPath);
}

function newFileInFolder(dir: string | null = targetDir()) {
  if (!dir) return;
  showPromptBar({
    label: "File Name:",
    validate: (v) => isValidName(v, dir!),
    onSubmit: (name) => {
      void (async () => {
        try {
          const path = joinPath(dir!, name);
          await invoke("create_file", { path });
          await refreshFolder(dir!, path);
          await openFileInTab(path);
        } catch (e) {
          alert(`Failed to create file: ${e}`);
        }
      })();
    },
  });
}

function newFolderInFolder(dir: string | null = targetDir()) {
  if (!dir) return;
  showPromptBar({
    label: "Folder Name:",
    validate: (v) => isValidName(v, dir!),
    onSubmit: (name) => {
      void (async () => {
        try {
          const path = joinPath(dir!, name);
          await invoke("create_dir", { path });
          await refreshFolder(dir!, path);
        } catch (e) {
          alert(`Failed to create folder: ${e}`);
        }
      })();
    },
  });
}

function parentOf(path: string): string {
  const cut = Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/"));
  return cut > 0 ? path.slice(0, cut) : path;
}

function baseName(path: string): string {
  return path.split(/[\\/]/).pop()!;
}

function stripExt(name: string): string {
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(0, dot) : name;
}

function updatePathKeys(oldPath: string, newPath: string) {
  const sep = oldPath.includes("\\") ? "\\" : "/";
  const prefix = oldPath.endsWith(sep) ? oldPath : oldPath + sep;
  const remap = (k: string) => (k === oldPath ? newPath : k.startsWith(prefix) ? newPath + k.slice(oldPath.length) : k);
  for (const [k, v] of [...expandedMap]) {
    const nk = remap(k);
    if (nk !== k) {
      expandedMap.set(nk, v);
      expandedMap.delete(k);
    }
  }
  for (const [k, v] of [...treeCache]) {
    const nk = remap(k);
    if (nk !== k) {
      treeCache.set(nk, v);
      treeCache.delete(k);
    }
  }
  if (selectedPath) selectedPath = remap(selectedPath);
}

async function renameEntry(path: string, isDir: boolean) {
  const parent = parentOf(path);
  const name = baseName(path);
  const value = name;
  const selectEnd = isDir ? name.length : stripExt(name).length;
  showPromptBar({
    label: "New Name:",
    value,
    selectStart: 0,
    selectEnd,
    validate: (v) => isValidName(v, parent),
    onSubmit: (v) => {
      void (async () => {
        try {
          const newPath = joinPath(parent, v);
          await invoke("rename_path", { old: path, new: newPath });
          await renameTabPaths(path, newPath);
          if (isDir) updatePathKeys(path, newPath);
          selectedPath = newPath;
          await refreshFolder(parent, newPath);
        } catch (e) {
          alert(`Failed to rename: ${e}`);
        }
      })();
    },
  });
}

async function deleteEntry(path: string, isDir: boolean) {
  const { message } = await import("@tauri-apps/plugin-dialog");
  const kind = isDir ? "folder" : "file";
  const res = await message(`Move '${baseName(path)}' to the Recycle Bin?`, {
    title: "Delete",
    kind: "warning",
    buttons: "YesNo",
  });
  if (res !== "Yes") return;
  try {
    await invoke("delete_to_trash", { path });
    detachTabsUnder(path);
    selectedPath = null;
    await refreshFolder(parentOf(path), null);
  } catch (e) {
    alert(`Failed to delete ${kind}: ${e}`);
  }
}

function handleTreeContextMenu(e: MouseEvent) {
  const target = e.target as HTMLElement;
  const row = target.closest("[data-type]") as HTMLElement | null;
  if (!row || row === treeEl) return;
  e.preventDefault();
  const path = row.dataset.path!;
  const type = row.dataset.type!;
  selectedPath = path;
  selectFile(path);

  const copyPath = () => void writeText(path).catch((err) => alert(`Copy failed: ${err}`));
  const reveal = (select: boolean) => () =>
    void invoke("reveal_in_file_manager", { path, select }).catch((err) => alert(`Reveal failed: ${err}`));

  let items: MenuItem[];
  if (type === "folder") {
    items = [
      { label: "New File", action: () => newFileInFolder(path) },
      { label: "Rename…", action: () => void renameEntry(path, true) },
      { label: "Open Folder…", action: reveal(false) },
      { label: "Copy Path", action: copyPath },
      { separator: true },
      { label: "New Folder…", action: () => newFolderInFolder(path) },
      { label: "Delete Folder", action: () => void deleteEntry(path, true) },
      { label: "Find in Folder…", enabled: () => false },
    ];
  } else {
    items = [
      { label: "Rename…", action: () => void renameEntry(path, false) },
      { label: "Delete File", action: () => void deleteEntry(path, false) },
      { label: "Open Containing Folder…", action: reveal(true) },
      { label: "Copy Path", action: copyPath },
    ];
  }
  showContextMenu(items, e.clientX, e.clientY);
}

async function collapseAllFolders() {
  expandedMap.clear();
  await refreshTree();
}

export function closeFolder() {
  currentFolderPath = null;
  selectedPath = null;
  treeEl.innerHTML = "";
  treeCache.clear();
  updateSidebarHeader();
  setSidebarVisible(false);
  setProjectFolder(null);
  setFolderOpen(false);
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

function createPane(insertAfter?: HTMLElement | null): EditorGroup | null {
  if (getGroupCount() >= MAX_EDITOR_GROUPS) return null;
  const panesEl = document.getElementById("panes")!;

  const pane = document.createElement("section");
  pane.className = "pane";

  const tabbar = document.createElement("div");
  tabbar.className = "tabbar";

  const left = document.createElement("button");
  left.className = "tab-arrow";
  left.setAttribute("aria-label", "Scroll tabs left");
  left.innerHTML = tabLeft;

  const right = document.createElement("button");
  right.className = "tab-arrow";
  right.setAttribute("aria-label", "Scroll tabs right");
  right.innerHTML = tabRight;

  const strip = document.createElement("div");
  strip.className = "tab-strip";

  const actions = document.createElement("div");
  actions.className = "tab-actions";

  const playBtn = document.createElement("button");
  playBtn.className = "icon-btn";
  playBtn.dataset.livePlay = "";
  playBtn.setAttribute("aria-label", "Live server");
  playBtn.title = "Live server";
  playBtn.innerHTML = play;
  playBtn.addEventListener("click", () => void toggleLive());

  const terminalBtn = document.createElement("button");
  terminalBtn.className = "icon-btn";
  terminalBtn.setAttribute("aria-label", "Terminal");
  terminalBtn.title = "Terminal";
  terminalBtn.innerHTML = squareTerminal;
  terminalBtn.addEventListener("click", () => void openTerminalHere());

  const splitBtn = document.createElement("button");
  splitBtn.className = "icon-btn";
  splitBtn.setAttribute("aria-label", "Split Editor Right");
  splitBtn.title = "Split Editor Right";
  splitBtn.innerHTML = columns2;
  let createdGroup: EditorGroup | null = null;
  splitBtn.addEventListener("click", () => splitEditor(createdGroup));

  actions.append(playBtn, terminalBtn, splitBtn);
  tabbar.append(left, right, strip, actions);

  const editor = document.createElement("div");
  editor.className = "editor";

  const empty = document.createElement("div");
  empty.className = "empty-state";
  empty.innerHTML = `<div class="empty-shortcuts">
    <div><span>New File</span><span class="empty-keys">Ctrl + N</span></div>
    <div><span>Open File</span><span class="empty-keys">Ctrl + O</span></div>
    <div><span>Open Folder</span><span class="empty-keys">Ctrl +Shift + O</span></div>
  </div>`;

  const unsupported = document.createElement("div");
  unsupported.className = "unsupported-state";
  unsupported.innerHTML = "<span>Unsupported file type</span>";

  const media = document.createElement("div");
  media.className = "media-state";
  media.innerHTML = `<img alt="" /><audio controls preload="metadata"></audio><video controls preload="metadata"></video>`;

  pane.append(tabbar, editor, empty, unsupported, media);
  if (insertAfter && insertAfter.parentElement === panesEl) insertAfter.after(pane);
  else panesEl.appendChild(pane);

  createdGroup = createGroup({
    editorEl: editor,
    stripEl: strip,
    leftEl: left,
    rightEl: right,
    tabbarEl: tabbar,
    emptyEl: empty,
    unsupportedEl: unsupported,
    mediaEl: media,
    paneEl: pane,
    splitEl: splitBtn,
  });
  initLive();
  return createdGroup;
}

function splitEditor(source?: EditorGroup | null) {
  if (getGroupCount() >= MAX_EDITOR_GROUPS) return;
  const group = createPane(source?.paneEl ?? null);
  if (!group) return;
  newFile();
  group.view.focus();
}

window.addEventListener("DOMContentLoaded", async () => {
  let startupNotice: string | null = null;
  try {
    const init = await initSavedUserTheme();
    settings.theme = init.theme;
    startupNotice = init.notice;
  } catch {
    startupNotice = null;
  }

  sidebarEl = document.getElementById("sidebar")!;
  treeEl = document.getElementById("tree")!;
  sidebarTitleEl = document.getElementById("sidebar-title")!;
  sidebarActionsEl = document.getElementById("sidebar-actions")!;

  const resizer = document.getElementById("sidebar-resizer")!;
  const savedWidth = localStorage.getItem("sidebarWidth");
  applySidebarWidth(savedWidth ? parseInt(savedWidth, 10) : SIDEBAR_DEFAULT);
  let resizing = false;
  resizer.addEventListener("pointerdown", (e) => {
    resizing = true;
    resizer.classList.add("dragging");
    resizer.setPointerCapture(e.pointerId);
    document.body.style.userSelect = "none";
    document.body.style.cursor = "col-resize";
    e.preventDefault();
  });
  resizer.addEventListener("pointermove", (e) => {
    if (!resizing) return;
    applySidebarWidth(e.clientX - sidebarEl.getBoundingClientRect().left);
  });
  const endResize = () => {
    if (!resizing) return;
    resizing = false;
    resizer.classList.remove("dragging");
    document.body.style.userSelect = "";
    document.body.style.cursor = "";
    saveSidebarWidth();
  };
  resizer.addEventListener("pointerup", endResize);
  resizer.addEventListener("pointercancel", endResize);
  resizer.addEventListener("lostpointercapture", endResize);
  resizer.addEventListener("dblclick", () => {
    applySidebarWidth(SIDEBAR_DEFAULT);
    saveSidebarWidth();
  });
  window.addEventListener("resize", () => {
    const w = parseInt(sidebarEl.style.width, 10);
    applySidebarWidth(isNaN(w) ? SIDEBAR_DEFAULT : w);
  });

  treeEl.addEventListener("click", handleTreeClick);
  treeEl.addEventListener("contextmenu", handleTreeContextMenu);

  applyThemeColors(settings.theme);

  createPane();
  newFile();
  setSavedHook((p) => reloadLive(p));

  document.getElementById("sb-newfile")!.innerHTML = filePlusCorner;
  document.getElementById("sb-newfolder")!.innerHTML = folderPlusCorner;
  document.getElementById("sb-collapse")!.innerHTML = copyMinus;
  document.getElementById("sb-newfile")!.addEventListener("click", () => void newFileInFolder());
  document.getElementById("sb-newfolder")!.addEventListener("click", () => void newFolderInFolder());
  document.getElementById("sb-collapse")!.addEventListener("click", () => void collapseAllFolders());

  initTitlebar();
  initZoom();
  initStatusbar();
  if (startupNotice) setStatusMessage(startupNotice);
  initLive();
  setSidebarVisible(false);

  window.addEventListener("keydown", (e) => {
    if ((e.ctrlKey || e.metaKey) && e.shiftKey && e.key.toLowerCase() === "t") {
      e.preventDefault();
      void (async () => {
        const next = await resolveToggleTheme(settings.theme);
        setThemeSetting(next);
        applyThemeColors(next);
      })();
    }
  });

  updateSidebarHeader();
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
import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import { EditorView, basicSetup } from "codemirror";
import { EditorState } from "@codemirror/state";

let currentFilePath: string | null = null;
let currentFolderPath: string | null = null;
let view: EditorView;
let treeEl: HTMLElement;
let sidebarEl: HTMLElement;
let sidebarHeaderEl: HTMLElement;

interface DirEntry {
  name: string;
  path: string;
  is_dir: boolean;
}

function updateTitle() {
  const name = currentFilePath ? currentFilePath.split(/[\\/]/).pop()! : "Untitled";
  document.title = `fasditor - ${name}`;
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

async function openFile() {
  const selected = await open({
    multiple: false,
    filters: [{ name: "All Files", extensions: ["*"] }],
  });
  if (!selected) return;

  const path = Array.isArray(selected) ? selected[0] : selected;
  try {
    const contents = await invoke<string>("read_file", { path });
    currentFilePath = path;
    currentFolderPath = null;
    view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: contents } });
    updateTitle();
    updateSidebarHeader();
    setSidebarVisible(false);
    treeEl.innerHTML = "";
    highlightActiveFile(path);
  } catch (e) {
    alert(`Failed to open file: ${e}`);
  }
}

async function saveFile() {
  if (!currentFilePath) {
    await saveFileAs();
    return;
  }
  try {
    await invoke("write_file", { path: currentFilePath, contents: view.state.doc.toString() });
  } catch (e) {
    alert(`Failed to save file: ${e}`);
  }
}

async function saveFileAs() {
  const selected = await save({
    filters: [{ name: "All Files", extensions: ["*"] }],
  });
  if (!selected) return;

  currentFilePath = selected;
  currentFolderPath = null;
  try {
    await invoke("write_file", { path: currentFilePath, contents: view.state.doc.toString() });
    updateTitle();
    updateSidebarHeader();
    setSidebarVisible(false);
    treeEl.innerHTML = "";
    highlightActiveFile(currentFilePath);
  } catch (e) {
    alert(`Failed to save file: ${e}`);
  }
}

async function openFolder() {
  const selected = await open({
    directory: true,
    multiple: false,
  });
  if (!selected) return;

  const path = Array.isArray(selected) ? selected[0] : selected;
  currentFolderPath = path;

  try {
    const entries = await invoke<DirEntry[]>("list_dir", { path });
    const fileCount = countFiles(entries);

    treeEl.innerHTML = "";
    const rootItem = createTreeItem(path, true);
    treeEl.appendChild(rootItem);
    await loadChildren(rootItem, path);

    updateSidebarHeader();
    setSidebarVisible(fileCount > 1);
    highlightActiveFile(currentFilePath);
  } catch (e) {
    alert(`Failed to open folder: ${e}`);
  }
}

function createTreeItem(entryPath: string, isRoot = false): HTMLElement {
  const item = document.createElement("div");
  item.className = "tree-item";
  item.dataset.path = entryPath;

  const toggle = document.createElement("span");
  toggle.className = "tree-toggle";
  toggle.textContent = isRoot ? "" : "▶";

  const label = document.createElement("span");
  label.className = "tree-label";
  label.textContent = isRoot ? entryPath.split(/[\\/]/).pop()! || entryPath : entryPath.split(/[\\/]/).pop()!;

  const children = document.createElement("div");
  children.className = "tree-children";
  children.hidden = true;

  item.appendChild(toggle);
  item.appendChild(label);
  item.appendChild(children);

  if (isRoot) {
    toggle.style.visibility = "hidden";
  }

  return item;
}

async function loadChildren(itemEl: HTMLElement, path: string) {
  const childrenEl = itemEl.querySelector(".tree-children")!;
  const toggleEl = itemEl.querySelector(".tree-toggle")!;

  try {
    const entries = await invoke<DirEntry[]>("list_dir", { path });
    childrenEl.innerHTML = "";

    for (const entry of entries) {
      const childItem = createTreeItem(entry.path);
      childrenEl.appendChild(childItem);

      if (entry.is_dir) {
        const childToggle = childItem.querySelector(".tree-toggle")!;
        childToggle.addEventListener("click", (e) => {
          e.stopPropagation();
          toggleFolder(childItem, entry.path);
        });
      } else {
        childItem.addEventListener("click", (e) => {
          e.stopPropagation();
          openFileFromTree(entry.path);
        });
      }
    }

    (childrenEl as HTMLElement).hidden = false;
    toggleEl.textContent = "▼";
    itemEl.classList.add("expanded");
  } catch (e) {
    console.error("Failed to load directory:", e);
    toggleEl.textContent = "✗";
  }
}

function toggleFolder(itemEl: HTMLElement, path: string) {
  const childrenEl = itemEl.querySelector(".tree-children")!;
  const toggleEl = itemEl.querySelector(".tree-toggle")!;
  const isExpanded = itemEl.classList.toggle("expanded");

  if (isExpanded) {
    (childrenEl as HTMLElement).hidden = false;
    toggleEl.textContent = "▼";
    if (childrenEl.children.length === 0) {
      loadChildren(itemEl, path);
    }
  } else {
    (childrenEl as HTMLElement).hidden = true;
    toggleEl.textContent = "▶";
  }
}

async function openFileFromTree(path: string) {
  try {
    const contents = await invoke<string>("read_file", { path });
    currentFilePath = path;
    view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: contents } });
    updateTitle();
    highlightActiveFile(path);
  } catch (e) {
    alert(`Failed to open file: ${e}`);
  }
}

function highlightActiveFile(path: string | null) {
  document.querySelectorAll(".tree-item.active").forEach((el) => el.classList.remove("active"));
  if (path) {
    const activeEl = document.querySelector(`.tree-item[data-path="${path.replace(/\\/g, "\\\\")}"]`);
    activeEl?.classList.add("active");
  }
}

window.addEventListener("keydown", (e) => {
  if ((e.ctrlKey || e.metaKey) && e.key === "o" && !e.shiftKey) {
    e.preventDefault();
    openFile();
  }
  if ((e.ctrlKey || e.metaKey) && e.key === "s") {
    e.preventDefault();
    saveFile();
  }
  if ((e.ctrlKey || e.metaKey) && e.shiftKey && e.key === "O") {
    e.preventDefault();
    openFolder();
  }
});

window.addEventListener("DOMContentLoaded", () => {
  sidebarEl = document.getElementById("sidebar")!;
  treeEl = document.getElementById("tree")!;
  sidebarHeaderEl = document.getElementById("sidebar-header")!;

  const editorEl = document.getElementById("editor")!;
  view = new EditorView({
    state: EditorState.create({
      extensions: [basicSetup],
    }),
    parent: editorEl,
  });
  updateTitle();
  updateSidebarHeader();
  setSidebarVisible(false);
});
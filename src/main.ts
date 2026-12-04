import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import { EditorView, basicSetup } from "codemirror";
import { EditorState, Compartment } from "@codemirror/state";
import { themeCompartment, getTheme, getInitialTheme, setTheme, getThemeColors, type ThemeName } from "./theme";

import "./fonts.css";

let currentFilePath: string | null = null;
let currentFolderPath: string | null = null;
let view: EditorView;
let treeEl: HTMLElement;
let sidebarEl: HTMLElement;
let sidebarHeaderEl: HTMLElement;
let isModified = false;

const languageCompartment = new Compartment();
let currentTheme: ThemeName = getInitialTheme();

interface DirEntry {
  name: string;
  path: string;
  is_dir: boolean;
}

function updateTitle() {
  const name = currentFilePath ? currentFilePath.split(/[\\/]/).pop()! : "Untitled";
  const modifiedMarker = isModified ? " ●" : "";
  document.title = `fasditor - ${name}${modifiedMarker}`;
}

function setModified(modified: boolean) {
  isModified = modified;
  updateTitle();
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
  currentTheme = currentTheme === "catppuccin-mocha" ? "github-light" : "catppuccin-mocha";
  setTheme(currentTheme);
  view.dispatch({ effects: themeCompartment.reconfigure(getTheme(currentTheme)) });
  applyThemeColors(currentTheme);
}

function countFiles(entries: DirEntry[]): number {
  return entries.filter((e) => !e.is_dir).length;
}

function getLanguageFromPath(path: string): string | null {
  const ext = path.split(".").pop()?.toLowerCase();
  switch (ext) {
    case "js":
    case "jsx":
      return "javascript";
    case "ts":
    case "tsx":
      return "typescript";
    case "json":
      return "json";
    case "html":
    case "htm":
      return "html";
    case "css":
      return "css";
    case "py":
      return "python";
    default:
      return null;
  }
}

async function loadLanguageSupport(lang: string) {
  let support: any;
  switch (lang) {
    case "javascript": {
      const { javascript: js } = await import("@codemirror/lang-javascript");
      support = js();
      break;
    }
    case "typescript": {
      const { javascript: js } = await import("@codemirror/lang-javascript");
      support = js({ typescript: true });
      break;
    }
    case "json": {
      const { json } = await import("@codemirror/lang-json");
      support = json();
      break;
    }
    case "html": {
      const { html } = await import("@codemirror/lang-html");
      support = html();
      break;
    }
    case "css": {
      const { css } = await import("@codemirror/lang-css");
      support = css();
      break;
    }
    case "python": {
      const { python } = await import("@codemirror/lang-python");
      support = python();
      break;
    }
  }

  if (support) {
    view.dispatch({ effects: languageCompartment.reconfigure(support) });
  }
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
    setModified(false);
    updateTitle();
    updateSidebarHeader();
    setSidebarVisible(false);
    treeEl.innerHTML = "";
    highlightActiveFile(path);

    const lang = getLanguageFromPath(path);
    if (lang) await loadLanguageSupport(lang);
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
    setModified(false);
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
    setModified(false);
    updateTitle();
    updateSidebarHeader();
    setSidebarVisible(false);
    treeEl.innerHTML = "";
    highlightActiveFile(currentFilePath);

    const lang = getLanguageFromPath(currentFilePath);
    if (lang) await loadLanguageSupport(lang);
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
    setModified(false);
    updateTitle();
    highlightActiveFile(path);

    const lang = getLanguageFromPath(path);
    if (lang) await loadLanguageSupport(lang);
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

function handleDocumentChange() {
  if (!isModified) {
    setModified(true);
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
  if ((e.ctrlKey || e.metaKey) && e.shiftKey && e.key === "T") {
    e.preventDefault();
    toggleTheme();
  }
});

window.addEventListener("beforeunload", (e) => {
  if (isModified) {
    e.preventDefault();
    e.returnValue = "";
    return "";
  }
});

window.addEventListener("DOMContentLoaded", () => {
  sidebarEl = document.getElementById("sidebar")!;
  treeEl = document.getElementById("tree")!;
  sidebarHeaderEl = document.getElementById("sidebar-header")!;

  applyThemeColors(currentTheme);

  const editorEl = document.getElementById("editor")!;
  view = new EditorView({
    state: EditorState.create({
      extensions: [
        basicSetup,
        languageCompartment.of([]),
        themeCompartment.of(getTheme(currentTheme)),
        EditorView.updateListener.of((update) => {
          if (update.docChanged) {
            handleDocumentChange();
          }
        }),
      ],
    }),
    parent: editorEl,
  });
  updateTitle();
  updateSidebarHeader();
  setSidebarVisible(false);
});
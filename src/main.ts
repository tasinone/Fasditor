import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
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
import { history } from "@codemirror/commands";
import { indentOnInput, bracketMatching, foldGutter, foldKeymap } from "@codemirror/language";
import { closeBrackets } from "@codemirror/autocomplete";
import { highlightSelectionMatches, searchKeymap } from "@codemirror/search";
import {
  defaultKeymap,
  historyKeymap,
} from "@codemirror/commands";
import { completionKeymap, closeBracketsKeymap } from "@codemirror/autocomplete";
import { EditorState, Compartment } from "@codemirror/state";
import { themeCompartment, getTheme, getInitialTheme, setTheme, getThemeColors, type ThemeName } from "./theme";
import { createChevronElement } from "./chevron";
import { chevronRight, chevronDown } from "./icons";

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

    // Cache child nodes for click handling
    for (const child of node.children) {
      treeCache.set(child.path, child);
    }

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
  for (const child of node.children) {
    node.childrenEl.appendChild(renderNode(child));
  }
  const expanded = expandedMap.get(node.path) ?? false;
  if (expanded) {
    node.childrenEl.classList.remove("collapsed");
  } else {
    node.childrenEl.classList.add("collapsed");
  }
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
    const contents = await invoke<string>("read_file", { path });
    currentFilePath = path;
    view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: contents } });
    setModified(false);
    updateTitle();
    selectFile(path);

    const lang = getLanguageFromPath(path);
    if (lang) await loadLanguageSupport(lang);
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
    openFileFromTree(path);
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
    treeCache.clear();
    selectFile(path);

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
    treeCache.clear();
    selectFile(currentFilePath);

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
    selectFile(currentFilePath);
  } catch (e) {
    alert(`Failed to open folder: ${e}`);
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

  treeEl.addEventListener("click", handleTreeClick);

  applyThemeColors(currentTheme);

  const editorEl = document.getElementById("editor")!;
  view = new EditorView({
    state: EditorState.create({
      extensions: [
        lineNumbers(),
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
          ...searchKeymap,
        ]),
        languageCompartment.of([]),
        themeCompartment.of(getTheme(currentTheme)),
        foldGutter({
          markerDOM: (open: boolean) => createChevronElement(open),
        }),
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
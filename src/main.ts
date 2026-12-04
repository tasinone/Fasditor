import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import { EditorView, basicSetup } from "codemirror";
import { EditorState } from "@codemirror/state";

let currentFilePath: string | null = null;
let view: EditorView;

function updateTitle() {
  const name = currentFilePath ? currentFilePath.split(/[\\/]/).pop()! : "Untitled";
  document.title = `fasditor - ${name}`;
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
    view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: contents } });
    updateTitle();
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
  try {
    await invoke("write_file", { path: currentFilePath, contents: view.state.doc.toString() });
    updateTitle();
  } catch (e) {
    alert(`Failed to save file: ${e}`);
  }
}

window.addEventListener("keydown", (e) => {
  if ((e.ctrlKey || e.metaKey) && e.key === "o") {
    e.preventDefault();
    openFile();
  }
  if ((e.ctrlKey || e.metaKey) && e.key === "s") {
    e.preventDefault();
    saveFile();
  }
});

window.addEventListener("DOMContentLoaded", () => {
  const editorEl = document.getElementById("editor")!;
  view = new EditorView({
    state: EditorState.create({
      extensions: [basicSetup],
    }),
    parent: editorEl,
  });
  updateTitle();
});

import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { exit } from "@tauri-apps/api/app";
import { readText, writeText } from "@tauri-apps/plugin-clipboard-manager";
import { openUrl } from "@tauri-apps/plugin-opener";
import { EditorView } from "@codemirror/view";
import { undo, redo } from "@codemirror/commands";
import {
  openSearchPanel,
  findNext,
  findPrevious,
  replaceNext,
  replaceAll,
  selectMatches,
  getSearchQuery,
  setSearchQuery,
  SearchQuery,
  selectNextOccurrence as cmSelectNextOccurrence,
  selectSelectionMatches,
  gotoLine,
} from "@codemirror/search";
import {
  activeGroup,
  splitRight,
  focusGroupByIndex,
  hasUnsaved,
} from "./tabs";
import {
  newFile as tNewFile,
  openFiles as tOpenFiles,
  saveActive as tSaveActive,
  saveAs as tSaveAs,
  saveAll as tSaveAll,
  closeTab as tCloseTab,
  closeAll as tCloseAll,
  revertActive as tRevertActive,
  setThemeSetting,
  toggleWordWrap as tToggleWordWrap,
} from "./tabs";
import { openFolder, closeFolder, openTerminalHere, applyThemeColors } from "./main";
import { showAbout } from "./modals";
import { zoomIn, zoomOut, zoomReset } from "./zoom";
import { toggleLive } from "./live";
import { themeCompartment, getTheme, type ThemeName } from "./theme";

const appWindow = getCurrentWindow();

function view(): EditorView | null {
  return activeGroup()?.view ?? null;
}

function focusEditor() {
  view()?.focus();
}

async function confirmUnsaved(): Promise<boolean> {
  if (!hasUnsaved()) return true;
  const { message } = await import("@tauri-apps/plugin-dialog");
  const res = await message("You have unsaved changes. Save before closing?", {
    title: "Unsaved Changes",
    kind: "warning",
    buttons: "YesNoCancel",
  });
  if (res === "Cancel") return false;
  if (res === "Yes") {
    await tSaveAll();
    return !hasUnsaved();
  }
  return true;
}

export async function newWindow() {
  try {
    await invoke("new_window");
  } catch (e) {
    alert(`Failed to open new window: ${e}`);
  }
}

export async function closeWindow() {
  if (await confirmUnsaved()) await appWindow.close();
}

export async function exitApp() {
  if (await confirmUnsaved()) await exit(0);
}

export function undoEdit() {
  const v = view();
  if (v) undo(v);
  focusEditor();
}

export function redoEdit() {
  const v = view();
  if (v) redo(v);
  focusEditor();
}

export function selectAll() {
  const v = view();
  if (!v) return;
  v.dispatch({ selection: { anchor: 0, head: v.state.doc.length } });
  focusEditor();
}

export async function cutSelection() {
  const v = view();
  if (!v) return;
  const { from, to } = v.state.selection.main;
  await writeText(v.state.sliceDoc(from, to));
  v.dispatch({ changes: { from, to, insert: "" } });
  focusEditor();
}

export async function copySelection() {
  const v = view();
  if (!v) return;
  const { from, to } = v.state.selection.main;
  await writeText(v.state.sliceDoc(from, to));
  focusEditor();
}

export async function pasteClipboard() {
  const v = view();
  if (!v) return;
  const text = await readText();
  const { from, to } = v.state.selection.main;
  v.dispatch({ changes: { from, to, insert: text } });
  focusEditor();
}

export function findInFile() {
  const v = view();
  if (v) openSearchPanel(v);
  focusEditor();
}

export function findNextMatch() {
  const v = view();
  if (v) findNext(v);
  focusEditor();
}

export function findPrevMatch() {
  const v = view();
  if (v) findPrevious(v);
  focusEditor();
}

export function replaceInFile() {
  const v = view();
  if (!v) return;
  openSearchPanel(v);
  setTimeout(() => {
    const input = document.querySelector('.cm-search input[name="replace"]') as HTMLInputElement | null;
    input?.focus();
  }, 0);
}

export function replaceNextMatch() {
  const v = view();
  if (v) replaceNext(v);
  focusEditor();
}

export function replaceAllMatches() {
  const v = view();
  if (v) replaceAll(v);
  focusEditor();
}

export function selectAllMatches() {
  const v = view();
  if (v) selectMatches(v);
  focusEditor();
}

function toggleQueryFlag(flag: "caseSensitive" | "regexp" | "wholeWord") {
  const v = view();
  if (!v) return;
  const q = getSearchQuery(v.state);
  const opts = {
    search: q.search,
    regexp: q.regexp,
    caseSensitive: q.caseSensitive,
    wholeWord: q.wholeWord,
    replace: q.replace,
    literal: q.literal,
  } as any;
  opts[flag] = !q[flag];
  const next = new SearchQuery(opts);
  v.dispatch({ effects: setSearchQuery.of(next) });
  focusEditor();
}

export function toggleCase() {
  toggleQueryFlag("caseSensitive");
}
export function toggleRegex() {
  toggleQueryFlag("regexp");
}
export function toggleWholeWord() {
  toggleQueryFlag("wholeWord");
}

export function selectNextOccurrence() {
  const v = view();
  if (v) cmSelectNextOccurrence(v);
  focusEditor();
}

export function selectAllOccurrences() {
  const v = view();
  if (v) selectSelectionMatches(v);
  focusEditor();
}

export function goToLine() {
  const v = view();
  if (v) gotoLine(v);
  focusEditor();
}

export function setTheme(theme: ThemeName) {
  setThemeSetting(theme);
  document.documentElement.setAttribute("data-theme", theme);
  applyThemeColors(theme);
  const g = activeGroup();
  if (g) {
    g.view.dispatch({ effects: themeCompartment.reconfigure(getTheme(theme)) });
    const tab = g.tabs.find((t) => t.id === g.activeTabId);
    if (tab) tab.state = g.view.state;
  }
  focusEditor();
}

export function toggleWordWrap() {
  tToggleWordWrap();
  focusEditor();
}

export function openTerminal() {
  void openTerminalHere();
  focusEditor();
}

export function openLicense() {
  void openUrl("https://example.com");
}

export const actions = {
  newFile: tNewFile,
  openFiles: tOpenFiles,
  openFolder,
  closeFolder,
  saveActive: tSaveActive,
  saveAs: tSaveAs,
  saveAll: tSaveAll,
  newWindow,
  closeWindow,
  closeTab: () => {
    const g = activeGroup();
    if (g?.activeTabId) void tCloseTab(g.activeTabId);
    focusEditor();
  },
  revertActive: tRevertActive,
  closeAll: tCloseAll,
  exit: exitApp,
  undo: undoEdit,
  redo: redoEdit,
  cut: cutSelection,
  copy: copySelection,
  paste: pasteClipboard,
  selectAll,
  find: findInFile,
  findNext: findNextMatch,
  findPrev: findPrevMatch,
  replace: replaceInFile,
  replaceNext: replaceNextMatch,
  replaceAll: replaceAllMatches,
  selectAllMatches,
  toggleCase,
  toggleRegex,
  toggleWholeWord,
  selectNextOccurrence,
  selectAllOccurrences,
  goToLine,
  setTheme,
  toggleWordWrap,
  openTerminal,
  zoomIn,
  zoomOut,
  zoomReset,
  toggleLive,
  splitRight,
  focusGroup1: () => focusGroupByIndex(1),
  focusGroup2: () => focusGroupByIndex(2),
  focusGroup3: () => focusGroupByIndex(3),
  license: openLicense,
  about: showAbout,
};
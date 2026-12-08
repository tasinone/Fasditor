import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { activeGroup, getProjectFolder } from "./tabs";
import { play, square } from "./icons";

let running = false;
let port = 0;

export function isLiveRunning() {
  return running;
}

function liveRoot(): string | null {
  const proj = getProjectFolder();
  if (proj) return proj;
  const g = activeGroup();
  const tab = g?.tabs.find((t) => t.id === g.activeTabId);
  if (tab?.path) {
    const cut = Math.max(tab.path.lastIndexOf("\\"), tab.path.lastIndexOf("/"));
    if (cut > 0) return tab.path.slice(0, cut);
  }
  return null;
}

function updateUi() {
  for (const playBtn of document.querySelectorAll<HTMLButtonElement>("[data-live-play]")) {
    playBtn.innerHTML = running ? square : play;
    playBtn.style.color = running ? "var(--accent)" : "";
    playBtn.title = running
      ? `Live server on http://127.0.0.1:${port} (click to stop)`
      : "Live server";
  }
  const item = document.getElementById("status-live");
  if (item) {
    item.style.display = running ? "inline-flex" : "none";
    item.textContent = `Live Server: ${port}`;
  }
}

function openBrowser(root: string) {
  const g = activeGroup();
  const tab = g?.tabs.find((t) => t.id === g.activeTabId);
  let url = `http://127.0.0.1:${port}/`;
  if (tab?.path && /\.(html?|htm)$/i.test(tab.path)) {
    const norm = root.endsWith("\\") || root.endsWith("/") ? root : root + "\\";
    if (tab.path.toLowerCase().startsWith(norm.toLowerCase())) {
      const rel = tab.path.slice(norm.length).replace(/[\\/]+/g, "/");
      url = `http://127.0.0.1:${port}/` + rel.split("/").map(encodeURIComponent).join("/");
    }
  }
  openUrl(url).catch((e) => alert(`Failed to open browser: ${e}`));
}

export async function toggleLive() {
  if (running) {
    await stopLive();
    return;
  }
  const root = liveRoot();
  if (!root) {
    alert("No file or folder found");
    return;
  }
  try {
    const p = await invoke<number>("live_server_start", { root });
    running = true;
    port = p;
    updateUi();
    openBrowser(root);
  } catch (e) {
    alert(`Failed to start live server: ${e}`);
  }
}

export async function stopLive() {
  try {
    await invoke("live_server_stop");
  } catch {
    /* ignore */
  }
  running = false;
  port = 0;
  updateUi();
}

export function openLiveUrl() {
  if (!running) return;
  openUrl(`http://127.0.0.1:${port}/`).catch((e) => alert(`Failed to open browser: ${e}`));
}

export function reloadLive(savedPath: string) {
  if (!running) return;
  void invoke("live_server_reload", { savedPath }).catch(() => {});
}

export function initLive() {
  updateUi();
}
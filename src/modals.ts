import { getVersion } from "@tauri-apps/api/app";

const cmVersion = "6";

function onKey(e: KeyboardEvent) {
  if (e.key === "Escape") {
    document.querySelectorAll(".modal-backdrop").forEach((b) => b.remove());
    document.removeEventListener("keydown", onKey);
  }
}

function openModal(title: string, content: HTMLElement) {
  document.querySelectorAll(".modal-backdrop").forEach((b) => b.remove());
  const backdrop = document.createElement("div");
  backdrop.className = "modal-backdrop";
  const box = document.createElement("div");
  box.className = "modal";
  const h = document.createElement("h2");
  h.textContent = title;
  const body = document.createElement("div");
  body.className = "modal-body";
  body.appendChild(content);
  box.appendChild(h);
  box.appendChild(body);
  backdrop.appendChild(box);
  backdrop.addEventListener("mousedown", (e) => {
    if (e.target === backdrop) {
      backdrop.remove();
      document.removeEventListener("keydown", onKey);
    }
  });
  document.body.appendChild(backdrop);
  document.addEventListener("keydown", onKey);
}

export async function showAbout() {
  let appVersion = "0.1.0";
  try {
    appVersion = await getVersion();
  } catch {
    /* ignore */
  }
  const wrap = document.createElement("div");
  wrap.className = "about";
  const lines = [
    ["App", "Fasditor"],
    ["Version", appVersion],
    ["Tauri", "2"],
    ["CodeMirror", cmVersion],
  ];
  for (const [k, v] of lines) {
    const row = document.createElement("div");
    row.className = "shortcut-row";
    const l = document.createElement("span");
    l.textContent = k;
    const r = document.createElement("span");
    r.className = "shortcut-keys";
    r.textContent = v;
    row.appendChild(l);
    row.appendChild(r);
    wrap.appendChild(row);
  }
  openModal("About", wrap);
}
import { getCurrentWindow } from "@tauri-apps/api/window";
import { initMenus, bindMenuShortcuts } from "./menus";
import { hasUnsaved, saveAll, settings } from "./tabs";
import { minus, square, copy, xIcon, panelLeft } from "./icons";

const win = () => getCurrentWindow();

async function requestClose() {
  try {
    if (hasUnsaved()) {
      const { message } = await import("@tauri-apps/plugin-dialog");
      const res = await message("You have unsaved changes. Save before closing?", {
        title: "Unsaved Changes",
        kind: "warning",
        buttons: "YesNoCancel",
      });
      if (res === "Cancel") return;
      if (res === "Yes") {
        await saveAll();
        if (hasUnsaved()) return;
      }
    }
    await win().close();
  } catch (e) {
    alert(`Close failed: ${e}`);
  }
}

function sidebarVisible(): boolean {
  return localStorage.getItem("sidebar") === "1";
}

function applySidebar() {
  const sb = document.getElementById("sidebar");
  const visible = sidebarVisible();
  if (sb) sb.style.display = visible ? "flex" : "none";
  const r = document.getElementById("sidebar-resizer");
  if (r) r.style.display = visible ? "block" : "none";
}

function toggleSidebar() {
  const v = !sidebarVisible();
  localStorage.setItem("sidebar", v ? "1" : "0");
  applySidebar();
}

function updateMaxIcon() {
  const btn = document.getElementById("tb-max");
  if (!btn) return;
  void win()
    .isMaximized()
    .then((max) => {
      btn.innerHTML = max ? copy : square;
      btn.title = max ? "Restore" : "Maximize";
    })
    .catch(() => {});
}

export function initTitlebar() {
  document.documentElement.setAttribute("data-theme", settings.theme);
  applySidebar();
  bindMenuShortcuts();

  const bar = document.getElementById("titlebar")!;

  const left = document.createElement("div");
  left.className = "tb-left";
  const icon = document.createElement("img");
  icon.className = "tb-icon";
  icon.src = "/icon.png";
  icon.alt = "";
  left.appendChild(icon);
  const menusEl = document.createElement("div");
  menusEl.className = "tb-menus";
  left.appendChild(menusEl);
  initMenus(menusEl);

  const drag = document.createElement("div");
  drag.className = "tb-drag";
  drag.setAttribute("data-tauri-drag-region", "");
  drag.addEventListener("dblclick", () => void win().toggleMaximize().catch(() => {}));

  const right = document.createElement("div");
  right.className = "tb-right";

  const mkBtn = (id: string, icon: string, title: string, onClick: () => void) => {
    const b = document.createElement("button");
    b.id = id;
    b.className = "tb-button";
    b.innerHTML = icon;
    b.title = title;
    b.addEventListener("mousedown", (e) => {
      e.stopPropagation();
      onClick();
    });
    right.appendChild(b);
    return b;
  };

  mkBtn("tb-sidebar", panelLeft, "Toggle Sidebar (Ctrl+B)", toggleSidebar).className = "menu-button";
  mkBtn("tb-min", minus, "Minimize", () => void win().minimize().catch(() => {}));
  mkBtn("tb-max", square, "Maximize", () => void win().toggleMaximize().catch(() => {}));
  mkBtn("tb-close", xIcon, "Close", () => void requestClose());
  updateMaxIcon();
  win()
    .onResized(() => updateMaxIcon())
    .catch(() => {});

  bar.appendChild(left);
  bar.appendChild(drag);
  bar.appendChild(right);

  window.addEventListener("keydown", (e) => {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "b") {
      e.preventDefault();
      toggleSidebar();
    }
  });
}
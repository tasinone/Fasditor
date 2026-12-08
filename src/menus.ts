import { activeGroup, settings, nextTab } from "./tabs";
import { themes, getUserThemes, loadUserThemes, openThemesFolder } from "./theme";
import { setStatusMessage } from "./statusbar";
import { actions } from "./actions";
import { check, chevronRight } from "./icons";

export interface MenuItem {
  label?: string | (() => string);
  shortcut?: string;
  action?: () => void;
  enabled?: () => boolean;
  checked?: () => boolean;
  type?: "checkbox" | "radio";
  submenu?: MenuItem[] | (() => MenuItem[] | Promise<MenuItem[]>);
  separator?: boolean;
  handledByEditor?: boolean;
}
export interface Menu {
  label: string;
  items: MenuItem[];
}

const isUntitled = () => {
  const g = activeGroup();
  const t = g?.tabs.find((x) => x.id === g.activeTabId);
  return !t || !t.path;
};

function appearanceItems(): MenuItem[] {
  return [
    ...themes.map((th) => ({
      label: th.name,
      type: "radio" as const,
      checked: () => settings.theme === th.name,
      action: () => actions.setTheme(th.name),
    })),
    ...getUserThemes().map((entry) => ({
      label: entry.displayName,
      type: "radio" as const,
      checked: () => settings.theme === entry.key,
      action: () => actions.setTheme(entry.key),
    })),
    { separator: true },
    {
      label: "Open Themes Folder",
      action: () => {
        void openThemesFolder().catch((e) => setStatusMessage(`Failed to open themes folder: ${String(e)}`));
      },
    },
  ];
}

export const menus: Menu[] = [
  {
    label: "File",
    items: [
      { label: "New File", shortcut: "Ctrl+N", action: actions.newFile },
      { label: "Open File…", shortcut: "Ctrl+O", action: actions.openFiles },
      { label: "Open Folder…", shortcut: "Ctrl+Shift+O", action: actions.openFolder },
      { label: "Close Folder", shortcut: "Ctrl+Shift+W", action: actions.closeFolder },
      { separator: true },
      { label: "Save", shortcut: "Ctrl+S", action: actions.saveActive },
      { label: "Save As…", shortcut: "Ctrl+Shift+S", action: actions.saveAs },
      { label: "Save All", shortcut: "Ctrl+Alt+S", action: actions.saveAll },
      { separator: true },
      { label: "New Window", shortcut: "Ctrl+Shift+N", action: actions.newWindow },
      { label: "Close Window", shortcut: "Alt+F4", action: actions.closeWindow, handledByEditor: true },
      { label: "Close File", shortcut: "Ctrl+W", action: actions.closeTab },
      { label: "Revert File", action: actions.revertActive, enabled: () => !isUntitled() },
      { label: "Close All Files", shortcut: "Ctrl+Alt+W", action: actions.closeAll },
      { separator: true },
      { label: "Exit", shortcut: "Ctrl+Q", action: actions.exit },
    ],
  },
  {
    label: "Edit",
    items: [
      { label: "Undo", shortcut: "Ctrl+Z", action: actions.undo, handledByEditor: true },
      { label: "Redo", shortcut: "Ctrl+Y", action: actions.redo, handledByEditor: true },
      { separator: true },
      { label: "Cut", shortcut: "Ctrl+X", action: actions.cut },
      { label: "Copy", shortcut: "Ctrl+C", action: actions.copy },
      { label: "Paste", shortcut: "Ctrl+V", action: actions.paste },
      { separator: true },
      { label: "Select All", shortcut: "Ctrl+A", action: actions.selectAll, handledByEditor: true },
    ],
  },
  {
    label: "Find",
    items: [
      { label: "Find", shortcut: "Ctrl+F", action: actions.find, handledByEditor: true },
      { label: "Find Next", shortcut: "F3", action: actions.findNext },
      { label: "Find Previous", shortcut: "Shift+F3", action: actions.findPrev },
      { label: "Replace", shortcut: "Ctrl+H", action: actions.replace },
      { separator: true },
      { label: "Replace Next", shortcut: "Ctrl+Shift+1", action: actions.replaceNext },
      { label: "Replace All", shortcut: "Ctrl+Alt+Enter", action: actions.replaceAll },
      { separator: true },
      { label: "Toggle Match Case", shortcut: "Alt+C", action: actions.toggleCase },
      { label: "Toggle Regular Expression", shortcut: "Alt+R", action: actions.toggleRegex },
      { label: "Toggle Whole Word", shortcut: "Alt+W", action: actions.toggleWholeWord },
      { separator: true },
      { label: "Go to Line…", shortcut: "Ctrl+G", action: actions.goToLine },
    ],
  },
  {
    label: "View",
    items: [
      {
        label: "Appearance",
        submenu: async () => {
          const { notices } = await loadUserThemes();
          if (notices.length > 0) {
            setStatusMessage(notices.length > 1 ? `${notices[0]} (+${notices.length - 1} more)` : notices[0]);
          }
          return appearanceItems();
        },
      },
      {
        label: "Word Wrap",
        shortcut: "Alt+Z",
        type: "checkbox",
        checked: () => settings.wordWrap,
        action: actions.toggleWordWrap,
      },
      { separator: true },
      { label: "Zoom In", shortcut: "Ctrl+=", action: actions.zoomIn, handledByEditor: true },
      { label: "Zoom Out", shortcut: "Ctrl+-", action: actions.zoomOut, handledByEditor: true },
      { label: "Reset Zoom", shortcut: "Ctrl+0", action: actions.zoomReset, handledByEditor: true },
      { separator: true },
      { label: "Terminal", shortcut: "Ctrl+`", action: actions.openTerminal },
    ],
  },
  {
    label: "Help",
    items: [
      { label: "View License", action: actions.license },
      { separator: true },
      { label: "About", action: actions.about },
    ],
  },
];

let openButton: HTMLElement | null = null;
let dropdown: HTMLElement | null = null;
let subStack: HTMLElement[] = [];
let submenuToken = 0;

function focusEditor() {
  activeGroup()?.view.focus();
}

function closeMenus() {
  submenuToken++;
  dropdown?.remove();
  dropdown = null;
  subStack.forEach((s) => s.remove());
  subStack = [];
  openButton?.classList.remove("open");
  openButton = null;
}

function isDisabled(item: MenuItem): boolean {
  return item.enabled ? item.enabled() === false : false;
}

function buildDropdown(items: MenuItem[], depth: number): HTMLElement {
  const dd = document.createElement("div");
  dd.className = "dropdown";
  dd.style.minWidth = "260px";
  items.forEach((item) => {
    if (item.separator) {
      const sep = document.createElement("div");
      sep.className = "menu-separator";
      dd.appendChild(sep);
      return;
    }
    const row = document.createElement("div");
    row.className = "menu-item";
    if (isDisabled(item)) row.classList.add("disabled");

    const mark = document.createElement("span");
    mark.className = "menu-check";
    if (item.type && item.checked && item.checked()) mark.innerHTML = check;
    row.appendChild(mark);

    const label = document.createElement("span");
    label.className = "menu-label";
    label.textContent = typeof item.label === "function" ? item.label() : (item.label ?? "");
    row.appendChild(label);

    if (item.shortcut) {
      const sc = document.createElement("span");
      sc.className = "menu-shortcut";
      sc.textContent = item.shortcut;
      row.appendChild(sc);
    }

    if (item.submenu) {
      const arrow = document.createElement("span");
      arrow.className = "menu-arrow";
      arrow.innerHTML = chevronRight;
      row.appendChild(arrow);
      const openSub = async () => {
        if (isDisabled(item)) return;
        while (subStack.length > depth) subStack.pop()!.remove();
        const token = ++submenuToken;
        const produced = typeof item.submenu === "function" ? item.submenu() : item.submenu!;
        if (produced instanceof Promise) {
          const sub = buildDropdown([], depth + 1);
          document.body.appendChild(sub);
          const r = row.getBoundingClientRect();
          sub.style.left = `${r.right}px`;
          sub.style.top = `${r.top}px`;
          subStack.push(sub);
          const items = await produced;
          if (token !== submenuToken || !document.body.contains(sub)) return;
          const fresh = buildDropdown(items, depth + 1);
          sub.replaceChildren(...Array.from(fresh.childNodes));
          const rr = row.getBoundingClientRect();
          sub.style.left = `${rr.right}px`;
          sub.style.top = `${rr.top}px`;
          return;
        }
        const sub = buildDropdown(produced, depth + 1);
        document.body.appendChild(sub);
        const r = row.getBoundingClientRect();
        sub.style.left = `${r.right}px`;
        sub.style.top = `${r.top}px`;
        subStack.push(sub);
      };
      row.addEventListener("mouseenter", () => void openSub());
    } else {
      row.addEventListener("mouseenter", () => {
        while (subStack.length > depth) subStack.pop()!.remove();
      });
      row.addEventListener("click", () => {
        if (isDisabled(item)) return;
        closeMenus();
        item.action?.();
        focusEditor();
      });
    }
    dd.appendChild(row);
  });
  return dd;
}

function openMenu(menu: Menu, button: HTMLElement) {
  if (openButton === button) {
    closeMenus();
    return;
  }
  closeMenus();
  openButton = button;
  button.classList.add("open");
  dropdown = buildDropdown(menu.items, 0);
  document.body.appendChild(dropdown);
  const r = button.getBoundingClientRect();
  dropdown.style.left = `${r.left}px`;
  dropdown.style.top = `${r.bottom}px`;
}

export function showContextMenu(items: MenuItem[], x: number, y: number) {
  closeMenus();
  dropdown = buildDropdown(items, 0);
  document.body.appendChild(dropdown);
  const pad = 4;
  const rect = dropdown.getBoundingClientRect();
  let left = x;
  let top = y;
  if (left + rect.width > window.innerWidth - pad) left = window.innerWidth - rect.width - pad;
  if (top + rect.height > window.innerHeight - pad) top = window.innerHeight - rect.height - pad;
  dropdown.style.left = `${Math.max(pad, left)}px`;
  dropdown.style.top = `${Math.max(pad, top)}px`;
}

export function initMenus(container: HTMLElement) {
  for (const menu of menus) {
    const btn = document.createElement("button");
    btn.className = "menu-button";
    btn.textContent = menu.label;
    btn.addEventListener("click", (e) => {
      e.stopPropagation();
      openMenu(menu, btn);
    });
    btn.addEventListener("mouseenter", () => {
      if (openButton && openButton !== btn) openMenu(menu, btn);
    });
    container.appendChild(btn);
  }
  document.addEventListener("mousedown", (e) => {
    if (!dropdown) return;
    const t = e.target as HTMLElement;
    if (t.closest(".dropdown") || t.closest(".menu-button")) return;
    closeMenus();
  });
}

function parseSpec(spec: string) {
  const parts = spec.split("+");
  const key = parts.pop()!;
  return {
    key,
    ctrl: parts.some((p) => p.toLowerCase() === "ctrl"),
    shift: parts.some((p) => p.toLowerCase() === "shift"),
    alt: parts.some((p) => p.toLowerCase() === "alt"),
  };
}

function matches(e: KeyboardEvent, spec: string): boolean {
  const s = parseSpec(spec);
  const mod = e.ctrlKey || e.metaKey;
  if (mod !== s.ctrl || e.shiftKey !== s.shift || e.altKey !== s.alt) return false;
  if (/^[a-zA-Z]$/.test(s.key)) return e.code === `Key${s.key.toUpperCase()}`;
  if (/^[0-9]$/.test(s.key)) return e.code === `Digit${s.key}`;
  if (s.key === "`") return e.code === "Backquote";
  if (s.key === "Enter") return e.key === "Enter";
  return e.key === s.key;
}

function runShortcut(e: KeyboardEvent): boolean {
  for (const menu of menus) {
    for (const item of menu.items) {
      if (!item.shortcut || item.handledByEditor || isDisabled(item)) continue;
      if (matches(e, item.shortcut)) {
        item.action?.();
        focusEditor();
        return true;
      }
    }
  }
  return false;
}

function moveSelection(dir: number) {
  if (!dropdown) return;
  const items = Array.from(dropdown.querySelectorAll(":scope > .menu-item:not(.disabled)")) as HTMLElement[];
  if (items.length === 0) return;
  let idx = items.findIndex((el) => el.classList.contains("selected"));
  idx = idx < 0 ? (dir > 0 ? -1 : 0) : idx;
  const next = (idx + dir + items.length) % items.length;
  items.forEach((el) => el.classList.remove("selected"));
  items[next].classList.add("selected");
}

function activateSelection() {
  const sel = dropdown?.querySelector(":scope > .menu-item.selected") as HTMLElement | null;
  sel?.click();
}

export function bindMenuShortcuts() {
  window.addEventListener(
    "keydown",
    (e) => {
      if (dropdown) {
        if (e.key === "Escape") {
          closeMenus();
          e.preventDefault();
          return;
        }
        if (e.key === "ArrowDown" || e.key === "ArrowUp") {
          moveSelection(e.key === "ArrowDown" ? 1 : -1);
          e.preventDefault();
          return;
        }
        if (e.key === "Enter") {
          activateSelection();
          e.preventDefault();
          return;
        }
      }
      const mod = e.ctrlKey || e.metaKey;
      if (mod && e.key === "Tab") {
        e.preventDefault();
        nextTab(e.shiftKey ? -1 : 1);
        return;
      }
      if (mod && (e.key === "PageDown" || e.key === "PageUp")) {
        e.preventDefault();
        nextTab(e.key === "PageDown" ? 1 : -1);
        return;
      }
      if (runShortcut(e)) e.preventDefault();
    },
    true,
  );
}
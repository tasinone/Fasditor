import { invoke } from "@tauri-apps/api/core";

export interface PromptOptions {
  label: string;
  value?: string;
  selectStart?: number;
  selectEnd?: number;
  validate?: (value: string) => string | null | Promise<string | null>;
  onSubmit: (value: string) => void;
}

let currentCleanup: (() => void) | null = null;

export function closePromptBar() {
  if (currentCleanup) {
    currentCleanup();
    currentCleanup = null;
  }
}

export function showPromptBar(opts: PromptOptions) {
  closePromptBar();

  const bar = document.createElement("div");
  bar.className = "prompt-bar";

  const label = document.createElement("span");
  label.className = "prompt-label";
  label.textContent = opts.label;

  const input = document.createElement("input");
  input.className = "prompt-input";
  input.value = opts.value ?? "";

  const msg = document.createElement("span");
  msg.className = "prompt-msg";

  bar.appendChild(label);
  bar.appendChild(input);
  bar.appendChild(msg);
  document.body.appendChild(bar);

  const start = opts.selectStart ?? 0;
  const end = opts.selectEnd ?? input.value.length;
  input.focus();
  input.setSelectionRange(start, end);
  // Re-apply after any focus() queued by the caller (e.g. menu focusEditor)
  // so the requested selection isn't collapsed.
  requestAnimationFrame(() => {
    if (document.contains(input)) {
      input.focus();
      input.setSelectionRange(start, end);
    }
  });

  const runValidate = async (): Promise<string | null> => {
    const err = (await opts.validate?.(input.value)) ?? null;
    msg.textContent = err ?? "";
    return err;
  };
  void runValidate();
  input.addEventListener("input", () => void runValidate());

  const close = (refocus: boolean) => {
    bar.remove();
    document.removeEventListener("keydown", onKey);
    if (currentCleanup === cleanup) currentCleanup = null;
    if (refocus) input.blur();
  };

  const onKey = (e: KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      close(true);
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (input.value === "") {
        close(true);
        return;
      }
      void (async () => {
        if (await runValidate()) return;
        const v = input.value;
        close(true);
        opts.onSubmit(v);
      })();
    }
  };

  const cleanup = () => {
    bar.remove();
    document.removeEventListener("keydown", onKey);
  };
  currentCleanup = cleanup;
  document.addEventListener("keydown", onKey);
}

function joinPath(dir: string, name: string): string {
  const sep = dir.includes("\\") ? "\\" : "/";
  return dir.endsWith("\\") || dir.endsWith("/") ? dir + name : dir + sep + name;
}

function isInside(targetDir: string, path: string): boolean {
  const base = targetDir.endsWith("\\") || targetDir.endsWith("/") ? targetDir : targetDir + (targetDir.includes("\\") ? "\\" : "/");
  return path.startsWith(base);
}

export async function isValidName(name: string, targetDir: string): Promise<string | null> {
  if (!name) return "Name is empty";
  if (name === "." || name === "..") return "Invalid name";
  if (/[/\\:*?"<>|]/.test(name)) return "Invalid characters";
  const path = joinPath(targetDir, name);
  if (!isInside(targetDir, path)) return "Must stay inside folder";
  const exists = await invoke<boolean>("path_exists", { path });
  if (exists) return "Already exists";
  return null;
}
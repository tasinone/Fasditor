import { EditorView } from "@codemirror/view";
import { invoke } from "@tauri-apps/api/core";
import { HighlightStyle, syntaxHighlighting } from "@codemirror/language";
import { tags as t } from "@lezer/highlight";
import { Compartment, type Extension } from "@codemirror/state";
import darkJson from "./themes/fasditor-dark.json";
import lightJson from "./themes/fasditor-light.json";

export type ThemeType = "dark" | "light";

export interface SyntaxStyle {
  color: string;
  italic?: boolean;
  bold?: boolean;
  underline?: boolean;
}

export type SyntaxValue = string | SyntaxStyle;

export interface ThemeUI {
  chrome: string;
  panel: string;
  editor: string;
  border: string;
  text: string;
  textMuted: string;
  lineNumber: string;
  lineNumberActive: string;
  selection: string;
  activeLine: string;
  hover: string;
  selected: string;
  accent: string;
  cursor: string;
  searchMatch: string;
  searchMatchActive: string;
  error: string;
  warning: string;
  success: string;
}

export interface ThemeData {
  name: string;
  type: ThemeType;
  ui: ThemeUI;
  syntax: Record<string, SyntaxValue>;
}

const COLOR_RE = /^#([0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})$/i;

function isColor(v: unknown): v is string {
  return typeof v === "string" && COLOR_RE.test(v);
}

function parseSyntax(v: unknown, warnings: string[], key: string): SyntaxValue | null {
  if (isColor(v)) return v;
  if (v && typeof v === "object") {
    const o = v as Record<string, unknown>;
    if (!isColor(o.color)) {
      warnings.push(`syntax.${key}: invalid color, ignored`);
      return null;
    }
    const s: SyntaxStyle = { color: o.color };
    if (typeof o.italic === "boolean") s.italic = o.italic;
    if (typeof o.bold === "boolean") s.bold = o.bold;
    if (typeof o.underline === "boolean") s.underline = o.underline;
    return s;
  }
  warnings.push(`syntax.${key}: invalid value, ignored`);
  return null;
}

export function validateTheme(raw: unknown): { theme: ThemeData; warnings: string[] } {
  const warnings: string[] = [];
  const r = (raw && typeof raw === "object" ? raw : {}) as Record<string, unknown>;
  const type: ThemeType = r.type === "light" ? "light" : "dark";
  const base = type === "light" ? (lightJson as ThemeData) : (darkJson as ThemeData);
  const name = typeof r.name === "string" ? r.name.slice(0, 40) : base.name;

  const ui = { ...base.ui } as ThemeUI;
  const ru = (r.ui && typeof r.ui === "object" ? r.ui : {}) as Record<string, unknown>;
  for (const key of Object.keys(base.ui) as (keyof ThemeUI)[]) {
    if (key in ru) {
      if (isColor(ru[key])) ui[key] = ru[key] as string;
      else warnings.push(`ui.${key}: invalid color, ignored`);
    }
  }

  const syntax: Record<string, SyntaxValue> = { ...base.syntax };
  const rs = (r.syntax && typeof r.syntax === "object" ? r.syntax : {}) as Record<string, unknown>;
  for (const key of Object.keys(base.syntax)) {
    if (key in rs) {
      const parsed = parseSyntax(rs[key], warnings, key);
      if (parsed) syntax[key] = parsed;
    }
  }

  return { theme: { name, type, ui, syntax }, warnings };
}

const builtins: ThemeData[] = [
  validateTheme(darkJson).theme,
  validateTheme(lightJson).theme,
];

export const themes = builtins;
export type ThemeName = string;

export interface UserThemeEntry {
  key: string;
  fileName: string;
  displayName: string;
  data: ThemeData;
}

const USER_THEME_PREFIX = "user:";
let userThemes: UserThemeEntry[] = [];
let userThemesPromise: Promise<{ entries: UserThemeEntry[]; notices: string[] }> | null = null;

export function userThemeKey(fileName: string): string {
  return `${USER_THEME_PREFIX}${fileName}`;
}

export function getUserThemes(): UserThemeEntry[] {
  return [...userThemes];
}

function findUserThemeEntry(name: ThemeName): UserThemeEntry | undefined {
  if (name.startsWith(USER_THEME_PREFIX)) {
    const fileName = name.slice(USER_THEME_PREFIX.length);
    return userThemes.find((e) => e.fileName === fileName);
  }
  return userThemes.find((e) => e.data.name === name || e.displayName === name);
}

export function getThemeData(name: ThemeName): ThemeData {
  const user = findUserThemeEntry(name);
  if (user) return user.data;
  return builtins.find((x) => x.name === name) ?? builtins[0];
}

export function getThemeType(name: ThemeName): ThemeType {
  return getThemeData(name).type;
}

function styleFor(v: SyntaxValue | undefined): { color?: string; fontStyle?: string; fontWeight?: string; textDecoration?: string } {
  if (!v) return {};
  if (typeof v === "string") return { color: v };
  const out: { color: string; fontStyle?: string; fontWeight?: string; textDecoration?: string } = { color: v.color };
  if (v.italic) out.fontStyle = "italic";
  if (v.bold) out.fontWeight = "bold";
  if (v.underline) out.textDecoration = "underline";
  return out;
}

export function buildHighlightStyle(theme: ThemeData): HighlightStyle {
  const s = theme.syntax;
  return HighlightStyle.define([
    { tag: [t.comment, t.lineComment, t.blockComment, t.docComment], ...styleFor(s.comment) },
    { tag: [t.keyword, t.controlKeyword, t.definitionKeyword, t.moduleKeyword, t.operatorKeyword, t.modifier, t.self], ...styleFor(s.keyword) },
    { tag: [t.operator, t.arithmeticOperator, t.logicOperator, t.compareOperator, t.updateOperator, t.definitionOperator, t.typeOperator, t.controlOperator, t.derefOperator], ...styleFor(s.operator) },
    { tag: [t.string, t.special(t.string), t.docString, t.character, t.attributeValue, t.monospace], ...styleFor(s.string) },
    { tag: [t.number, t.integer, t.float], ...styleFor(s.number) },
    { tag: [t.bool, t.null, t.atom, t.constant(t.variableName), t.unit, t.color], ...styleFor(s.constant) },
    { tag: [t.function(t.variableName), t.function(t.propertyName), t.definition(t.function(t.variableName))], ...styleFor(s.function) },
    { tag: [t.variableName, t.definition(t.variableName), t.local(t.variableName), t.special(t.variableName)], ...styleFor(s.variable) },
    { tag: [t.propertyName, t.definition(t.propertyName)], ...styleFor(s.property) },
    { tag: [t.typeName, t.className, t.namespace, t.macroName, t.labelName], ...styleFor(s.type) },
    { tag: [t.tagName], ...styleFor(s.tag) },
    { tag: [t.attributeName], ...styleFor(s.attribute) },
    { tag: [t.punctuation, t.separator, t.bracket, t.angleBracket, t.squareBracket, t.paren, t.brace, t.contentSeparator], ...styleFor(s.punctuation) },
    { tag: [t.documentMeta, t.meta, t.processingInstruction, t.annotation], ...styleFor(s.meta) },
    { tag: [t.regexp, t.escape], ...styleFor(s.regexp) },
    { tag: [t.heading, t.heading1, t.heading2, t.heading3, t.heading4, t.heading5, t.heading6], ...styleFor(s.heading) },
    { tag: [t.link, t.url], ...styleFor(s.link) },
    { tag: [t.emphasis], ...styleFor(s.emphasis) },
    { tag: [t.strong], ...styleFor(s.strong) },
    { tag: [t.quote], ...styleFor(s.quote) },
    { tag: [t.invalid], ...styleFor(s.invalid) },
  ]);
}

export function buildEditorTheme(theme: ThemeData): Extension {
  const u = theme.ui;
  return [
    EditorView.theme(
      {
        "&": { color: u.text, backgroundColor: u.editor },
        ".cm-content": { caretColor: u.cursor },
        "&.cm-focused .cm-selectionBackground, .cm-selectionBackground, .cm-content ::selection": { backgroundColor: u.selection },
        ".cm-gutters": { backgroundColor: u.editor, color: u.lineNumber, borderRight: "none" },
        ".cm-activeLineGutter": { backgroundColor: u.activeLine, color: u.lineNumberActive },
        ".cm-activeLine": { backgroundColor: u.activeLine },
        ".cm-cursor": { borderLeftColor: u.cursor },
        ".cm-matchingBracket, .cm-nonmatchingBracket": { outline: `1px solid ${u.accent}` },
        ".cm-foldPlaceholder": { backgroundColor: u.hover, color: u.textMuted, border: "none" },
        ".cm-foldGutter .cm-gutterElement": { display: "flex", alignItems: "center", justifyContent: "center", padding: "0 4px" },
        ".cm-fold-chevron": { display: "flex", alignItems: "center", justifyContent: "center", lineHeight: "0", width: "auto", height: "auto", color: u.textMuted },
        ".cm-fold-chevron svg": { display: "block", width: "1em", height: "1em", flexShrink: "0" },
        ".cm-tooltip": { backgroundColor: u.panel, border: `1px solid ${u.border}`, color: u.text },
        ".cm-tooltip-autocomplete ul li[aria-selected]": { backgroundColor: u.selected, color: u.text },
        ".cm-panel.cm-search": { backgroundColor: u.panel, borderTop: `1px solid ${u.border}` },
        ".cm-search label input": { backgroundColor: u.hover, border: `1px solid ${u.border}`, color: u.text },
        ".cm-button": { backgroundColor: u.hover, border: `1px solid ${u.border}`, color: u.text },
        ".cm-button:hover": { backgroundColor: u.selected },
        ".cm-panels-top .cm-panel, .cm-panels-bottom .cm-panel": { backgroundColor: u.panel, border: `1px solid ${u.border}` },
        ".cm-selectionMatch": { backgroundColor: u.hover },
        ".cm-searchMatch": { backgroundColor: u.searchMatch, outline: `1px solid ${u.accent}` },
        ".cm-searchMatch.cm-searchMatch-selected": { backgroundColor: u.searchMatchActive },
        ".cm-diagnostic-error": { color: u.error },
        ".cm-diagnostic-warning": { color: u.warning },
        ".cm-lineNumbers .cm-gutterElement": { color: u.lineNumber, padding: "0 10px 0 20px", textAlign: "right" },
        "&.cm-focused": { outline: "none" },
      },
      { dark: theme.type === "dark" },
    ),
    syntaxHighlighting(buildHighlightStyle(theme)),
  ] as Extension;
}

export const themeCompartment = new Compartment();

const themeCache = new Map<string, Extension>();
export function getTheme(name: ThemeName): Extension {
  const cached = themeCache.get(name);
  if (cached) return cached;
  const ext = buildEditorTheme(getThemeData(name));
  themeCache.set(name, ext);
  return ext;
}

function osDefaultTheme(): ThemeName {
  return window.matchMedia("(prefers-color-scheme: dark)").matches ? builtins[0].name : builtins[1].name;
}

function themeKeyExists(key: string): boolean {
  if (key.startsWith(USER_THEME_PREFIX)) return !!findUserThemeEntry(key);
  return builtins.some((b) => b.name === key) || !!findUserThemeEntry(key);
}

export function getInitialTheme(): ThemeName {
  const file = localStorage.getItem("themeFile");
  if (file) return userThemeKey(file);
  const stored = localStorage.getItem("theme");
  if (stored && builtins.some((b) => b.name === stored)) return stored;
  return osDefaultTheme();
}

export function setThemeName(name: ThemeName) {
  const entry = findUserThemeEntry(name);
  const key = entry ? entry.key : name;
  const data = entry ? entry.data : getThemeData(key);
  localStorage.setItem("theme", data.name);
  if (entry) localStorage.setItem("themeFile", entry.fileName);
  else localStorage.removeItem("themeFile");
  if (data.type === "dark") localStorage.setItem("themeDark", key);
  else localStorage.setItem("themeLight", key);
}

export function toggleThemeName(current: ThemeName): ThemeName {
  const type = getThemeType(current);
  if (type === "dark") {
    const last = localStorage.getItem("themeLight");
    return last && themeKeyExists(last) ? last : builtins[1].name;
  }
  const last = localStorage.getItem("themeDark");
  return last && themeKeyExists(last) ? last : builtins[0].name;
}

export async function resolveToggleTheme(current: ThemeName): Promise<ThemeName> {
  const type = getThemeType(current);
  const oppositeKey = localStorage.getItem(type === "dark" ? "themeLight" : "themeDark");
  if (oppositeKey?.startsWith(USER_THEME_PREFIX) && !findUserThemeEntry(oppositeKey)) {
    await loadUserThemes();
  }
  return toggleThemeName(current);
}

interface ThemeFilePayload {
  file_name: string;
  contents: string;
}

export async function loadUserThemes(): Promise<{ entries: UserThemeEntry[]; notices: string[] }> {
  if (userThemesPromise) return userThemesPromise;
  userThemesPromise = (async () => {
    const notices: string[] = [];
    try {
      await invoke("ensure_themes_dir");
      const files = await invoke<ThemeFilePayload[]>("list_theme_files");
      const parsed: { data: ThemeData; fileName: string }[] = [];

      for (const file of files) {
        let raw: unknown;
        try {
          raw = JSON.parse(file.contents) as unknown;
        } catch (e) {
          const notice = `Theme ${file.file_name}: ${e instanceof Error ? e.message : String(e)}`;
          console.warn(notice);
          notices.push(notice);
          continue;
        }
        if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
          const notice = `Theme ${file.file_name}: invalid type`;
          console.warn(notice);
          notices.push(notice);
          continue;
        }
        const rec = raw as Record<string, unknown>;
        if (rec.type !== "dark" && rec.type !== "light") {
          const notice = `Theme ${file.file_name}: invalid type`;
          console.warn(notice);
          notices.push(notice);
          continue;
        }
        if (typeof rec.name !== "string" || !rec.name.trim()) {
          const notice = `Theme ${file.file_name}: invalid name`;
          console.warn(notice);
          notices.push(notice);
          continue;
        }
        const { theme, warnings } = validateTheme(raw);
        for (const warning of warnings) {
          const notice = `Theme ${file.file_name}: ${warning}`;
          console.warn(notice);
          notices.push(notice);
        }
        parsed.push({ data: theme, fileName: file.file_name });
      }

      parsed.sort((a, b) => a.data.name.localeCompare(b.data.name) || a.fileName.localeCompare(b.fileName));
      const counts = new Map<string, number>(builtins.map((b) => [b.name, 1]));
      userThemes = parsed.map(({ data, fileName }) => {
        const count = (counts.get(data.name) ?? 0) + 1;
        counts.set(data.name, count);
        return {
          key: userThemeKey(fileName),
          fileName,
          data,
          displayName: count === 1 ? data.name : `${data.name} (${count})`,
        };
      });

      for (const key of [...themeCache.keys()]) {
        if (key.startsWith(USER_THEME_PREFIX)) themeCache.delete(key);
      }
      return { entries: userThemes, notices };
    } catch (e) {
      const notice = `Failed to load user themes: ${String(e)}`;
      console.warn(notice);
      return { entries: userThemes, notices: [notice] };
    } finally {
      userThemesPromise = null;
    }
  })();
  return userThemesPromise;
}

export async function initSavedUserTheme(): Promise<{ theme: ThemeName; notice: string | null }> {
  const file = localStorage.getItem("themeFile");
  if (!file) return { theme: getInitialTheme(), notice: null };
  const { entries, notices } = await loadUserThemes();
  if (entries.some((e) => e.fileName === file)) {
    return { theme: userThemeKey(file), notice: notices[0] ?? null };
  }
  const fallback = osDefaultTheme();
  setThemeName(fallback);
  const invalid = notices.find((n) => n.startsWith(`Theme ${file}:`));
  return {
    theme: fallback,
    notice: invalid ? `${invalid} — using ${fallback}` : `Theme ${file} not found — using ${fallback}`,
  };
}

export async function openThemesFolder(): Promise<void> {
  const dir = await invoke<string>("ensure_themes_dir");
  await invoke("reveal_in_file_manager", { path: dir, select: false });
}

export function applyThemeVars(name: ThemeName) {
  const u = getThemeData(name).ui;
  const root = document.documentElement;
  const set = (k: string, v: string) => root.style.setProperty(k, v);
  set("--chrome", u.chrome);
  set("--panel", u.panel);
  set("--editor", u.editor);
  set("--border", u.border);
  set("--text", u.text);
  set("--text-muted", u.textMuted);
  set("--line-number", u.lineNumber);
  set("--line-number-active", u.lineNumberActive);
  set("--selection", u.selection);
  set("--active-line", u.activeLine);
  set("--hover", u.hover);
  set("--selected", u.selected);
  set("--accent", u.accent);
  set("--cursor", u.cursor);
  set("--error", u.error);
  set("--warning", u.warning);
  set("--success", u.success);
  set("--search-match", u.searchMatch);
  set("--search-match-active", u.searchMatchActive);
  root.setAttribute("data-theme", getThemeData(name).type);
}
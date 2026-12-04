import { EditorView } from "@codemirror/view";
import { HighlightStyle, syntaxHighlighting } from "@codemirror/language";
import { tags as t } from "@lezer/highlight";
import { Compartment, Extension } from "@codemirror/state";

const catppuccinMocha = {
  bg: "#1e1e2e",
  sidebar: "#181825",
  crust: "#11111b",
  line: "#313244",
  selection: "#45475a",
  comment: "#6c7086",
  fg: "#cdd6f4",
  keyword: "#cba6f7",
  string: "#a6e3a1",
  number: "#fab387",
  function: "#89b4fa",
  type: "#f9e2af",
  constant: "#fab387",
  variable: "#cdd6f4",
  tag: "#89b4fa",
  attribute: "#f9e2af",
  operator: "#89dceb",
  cursor: "#f5e0dc",
  error: "#f38ba8",
  border: "#313244",
};

const githubLight = {
  bg: "#ffffff",
  sidebar: "#f6f8fa",
  crust: "#ffffff",
  line: "#f6f8fa",
  selection: "#b6e3ff",
  comment: "#57606a",
  fg: "#1f2328",
  keyword: "#cf222e",
  string: "#0a3069",
  number: "#0550ae",
  function: "#8250df",
  type: "#953800",
  constant: "#0550ae",
  variable: "#953800",
  tag: "#116329",
  attribute: "#0550ae",
  operator: "#cf222e",
  cursor: "#1f2328",
  error: "#cf222e",
  border: "#d0d7de",
};

function createHighlightStyle(colors: typeof catppuccinMocha) {
  return HighlightStyle.define([
    { tag: t.keyword, color: colors.keyword },
    { tag: [t.controlKeyword, t.moduleKeyword], color: colors.keyword },
    { tag: [t.operator, t.operatorKeyword], color: colors.operator },
    { tag: [t.string, t.special(t.string)], color: colors.string },
    { tag: [t.number, t.float, t.integer], color: colors.number },
    { tag: [t.bool, t.null], color: colors.constant },
    { tag: [t.function(t.variableName), t.function(t.propertyName)], color: colors.function },
    { tag: [t.className, t.typeName, t.typeOperator], color: colors.type },
    { tag: [t.definition(t.typeName), t.definition(t.className)], color: colors.type },
    { tag: [t.variableName, t.propertyName, t.definition(t.variableName)], color: colors.variable },
    { tag: [t.labelName, t.namespace], color: colors.variable },
    { tag: [t.tagName], color: colors.tag },
    { tag: [t.attributeName], color: colors.attribute },
    { tag: [t.comment, t.lineComment, t.blockComment], color: colors.comment },
    { tag: [t.punctuation, t.bracket, t.separator], color: colors.fg },
    { tag: [t.angleBracket], color: colors.tag },
    { tag: [t.self], color: colors.keyword },
    { tag: [t.constant(t.name), t.definition(t.constant(t.name))], color: colors.constant },
    { tag: [t.invalid], color: colors.error },
  ]);
}

function createThemeExtension(colors: typeof catppuccinMocha): Extension {
  const highlightStyle = createHighlightStyle(colors);
  return [
    EditorView.theme(
      {
        "&": {
          color: colors.fg,
          backgroundColor: colors.bg,
        },
        ".cm-content": {
          caretColor: colors.cursor,
        },
        "&.cm-focused .cm-selectionBackground, .cm-selectionBackground, .cm-content ::selection": {
          backgroundColor: colors.selection,
        },
        ".cm-gutters": {
          backgroundColor: colors.sidebar,
          color: colors.comment,
          borderRight: `1px solid ${colors.border}`,
        },
        ".cm-activeLineGutter": {
          backgroundColor: colors.line,
        },
        ".cm-activeLine": {
          backgroundColor: colors.line,
        },
        ".cm-cursor": {
          borderLeftColor: colors.cursor,
        },
        ".cm-matchingBracket, .cm-nonmatchingBracket": {
          outline: `1px solid ${colors.operator}`,
        },
        ".cm-foldGutter": {
          backgroundColor: colors.sidebar,
          color: colors.comment,
        },
        ".cm-tooltip": {
          backgroundColor: colors.sidebar,
          border: `1px solid ${colors.border}`,
          color: colors.fg,
        },
        ".cm-tooltip-autocomplete ul li[aria-selected]": {
          backgroundColor: colors.line,
          color: colors.fg,
        },
        ".cm-panel.cm-search": {
          backgroundColor: colors.sidebar,
          borderTop: `1px solid ${colors.border}`,
        },
        ".cm-search label input": {
          backgroundColor: colors.line,
          border: `1px solid ${colors.border}`,
          color: colors.fg,
        },
        ".cm-button": {
          backgroundColor: colors.line,
          border: `1px solid ${colors.border}`,
          color: colors.fg,
        },
        ".cm-button:hover": {
          backgroundColor: colors.selection,
        },
        ".cm-panels-top .cm-panel, .cm-panels-bottom .cm-panel": {
          backgroundColor: colors.sidebar,
          border: `1px solid ${colors.border}`,
        },
        ".cm-selectionMatch": {
          backgroundColor: colors.selection,
        },
        ".cm-searchMatch": {
          backgroundColor: colors.selection,
          outline: `1px solid ${colors.operator}`,
        },
        ".cm-diagnostic-error": {
          color: colors.error,
        },
        ".cm-diagnostic-warning": {
          color: colors.operator,
        },
        ".cm-lineNumbers .cm-gutterElement": {
          color: colors.comment,
        },
        "&.cm-focused": {
          outline: "none",
        },
      },
      { dark: colors.bg === catppuccinMocha.bg },
    ),
    syntaxHighlighting(highlightStyle),
  ] as Extension;
}

export const catppuccinMochaTheme = createThemeExtension(catppuccinMocha);
export const githubLightTheme = createThemeExtension(githubLight);

export const themeCompartment = new Compartment();

export type ThemeName = "catppuccin-mocha" | "github-light";

export function getTheme(theme: ThemeName) {
  return theme === "catppuccin-mocha" ? catppuccinMochaTheme : githubLightTheme;
}

export function getThemeColors(theme: ThemeName) {
  return theme === "catppuccin-mocha" ? catppuccinMocha : githubLight;
}

export function getInitialTheme(): ThemeName {
  if (typeof localStorage !== "undefined") {
    const stored = localStorage.getItem("theme") as ThemeName | null;
    if (stored) return stored;
  }
  return window.matchMedia("(prefers-color-scheme: dark)").matches ? "catppuccin-mocha" : "github-light";
}

export function setTheme(theme: ThemeName) {
  localStorage.setItem("theme", theme);
}
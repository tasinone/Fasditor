# Fasditor themes

You can add your own theme by placing a `.json` file in Fasditor’s user themes folder:

```text
Windows:   %APPDATA%\fasditor\themes\
Linux:     ~/.local/share/fasditor/themes/
macOS:     ~/Library/Application Support/fasditor/themes/
```

Use **View > Appearance > Open Themes Folder** to open that folder. The folder is created when needed. Files must be directly in the folder (no subfolders), must end in `.json`, and each file must be at most 64&nbsp;KB. At most 100 files are loaded.

After adding or editing a file, reopen **View > Appearance** to reload the list. Invalid JSON and themes without a valid `type` are skipped; the problem is shown in the status bar and written to the developer console. Duplicate names are shown with a suffix such as `My Theme (2)`.

## Format

```json
{
  "name": "My Theme",
  "type": "dark",
  "ui": {
    "chrome": "#11111b"
  },
  "syntax": {
    "keyword": "#cba6f7",
    "comment": { "color": "#9399b2", "italic": true }
  }
}
```

Partial themes are allowed. Any missing `ui` or `syntax` key falls back to the built-in theme of the same `type` (`dark` or `light`). Unknown keys are ignored. Colors must be hex values in `#RGB`, `#RGBA`, `#RRGGBB`, or `#RRGGBBAA` form; invalid colors are ignored with a warning, so a theme file cannot inject arbitrary CSS or scripts.

## UI keys

- `chrome` — title bar and status bar background.
- `panel` — sidebar, tab strip, inactive tabs, menus, prompt/search bars, and modals.
- `editor` — code area, line-number gutter, and active tab background.
- `border` — 1px dividers and input borders.
- `text` — primary text.
- `textMuted` — secondary labels and hints.
- `lineNumber` — inactive line numbers.
- `lineNumberActive` — active line number.
- `selection` — selected text background.
- `activeLine` — current line and its gutter cell.
- `hover` — hovered rows, buttons, and tabs.
- `selected` — selected tree rows, menu items, and autocomplete items.
- `accent` — active-tab top line, focus rings, sidebar resizer, and active toggles.
- `cursor` — text caret.
- `searchMatch` — non-current search matches.
- `searchMatchActive` — current search match.
- `error` — errors and validation messages.
- `warning` — warnings.
- `success` — success indicators.

## Syntax keys

A syntax value is either a color string such as `"#a6e3a1"` or an object: `{ "color": "#a6e3a1", "italic": true, "bold": false, "underline": false }`.

- `comment` — comments and documentation comments.
- `keyword` — keywords, control/module/operator keywords, modifiers, and `self`.
- `operator` — operators.
- `string` — strings, documentation strings, characters, attribute values, and monospace code.
- `number` — integer and floating-point literals.
- `constant` — booleans, `null`, atoms, constants, units, and colors.
- `function` — function names and calls.
- `variable` — variables, locals, and special variables.
- `property` — property names.
- `type` — types, classes, namespaces, macros, and labels.
- `tag` — HTML/XML tag names.
- `attribute` — HTML/XML attribute names.
- `punctuation` — punctuation, separators, brackets, and content separators.
- `meta` — document metadata, processing instructions, and annotations.
- `regexp` — regular expressions and escapes.
- `heading` — Markdown headings.
- `link` — links and URLs.
- `emphasis` — emphasized text.
- `strong` — strong/bold text.
- `quote` — block quotes.
- `invalid` — invalid tokens.

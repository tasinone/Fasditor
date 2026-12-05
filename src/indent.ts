export const DEFAULT_INDENT = "  ";
export const DEFAULT_INDENT_SIZE = 2;
const DEFAULT_TAB_WIDTH = 4;

function leadingSpaces(line: string): number {
  const m = line.match(/^ */);
  return m ? m[0].length : 0;
}

export function detectIndent(text: string): { unit: string; tabSize: number } {
  const lines: string[] = [];
  for (const raw of text.split(/\r?\n/)) {
    if (lines.length >= 500) break;
    if (raw.trim() === "") continue;
    if (/^\s*\*/.test(raw)) continue;
    lines.push(raw);
  }

  let tabLines = 0;
  let spaceLines = 0;
  for (const l of lines) {
    if (l.startsWith("\t")) tabLines++;
    else if (/^ {2,}/.test(l)) spaceLines++;
  }
  if (tabLines > spaceLines) return { unit: "\t", tabSize: DEFAULT_TAB_WIDTH };

  const counts = new Map<number, number>();
  let samples = 0;
  for (let i = 1; i < lines.length; i++) {
    const a = leadingSpaces(lines[i - 1]);
    const b = leadingSpaces(lines[i]);
    if (b > a) {
      const d = b - a;
      if (d === 2 || d === 3 || d === 4 || d === 8) {
        counts.set(d, (counts.get(d) ?? 0) + 1);
        samples++;
      }
    }
  }
  if (samples < 3) return { unit: DEFAULT_INDENT, tabSize: DEFAULT_INDENT_SIZE };

  let best = 0;
  let bestCount = -1;
  for (const d of [2, 3, 4, 8]) {
    const c = counts.get(d) ?? 0;
    if (c > bestCount || (c === bestCount && d < best)) {
      best = d;
      bestCount = c;
    }
  }
  if (best === 0) return { unit: DEFAULT_INDENT, tabSize: DEFAULT_INDENT_SIZE };
  return { unit: " ".repeat(best), tabSize: best };
}
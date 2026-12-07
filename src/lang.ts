import type { Extension } from "@codemirror/state";

export const LANG_NAMES: Record<string, string> = {
  javascript: "JavaScript",
  typescript: "TypeScript",
  json: "JSON",
  html: "HTML",
  css: "CSS",
  python: "Python",
  markdown: "Markdown",
  php: "PHP",
  sql: "SQL",
  xml: "XML",
};

export function getLanguageFromPath(path: string | null): string | null {
  if (!path) return null;
  const ext = path.split(".").pop()?.toLowerCase();
  switch (ext) {
    case "js":
    case "jsx":
      return "javascript";
    case "ts":
    case "tsx":
      return "typescript";
    case "json":
      return "json";
    case "html":
    case "htm":
      return "html";
    case "css":
      return "css";
    case "py":
      return "python";
    case "md":
    case "markdown":
      return "markdown";
    case "php":
      return "php";
    case "sql":
      return "sql";
    case "xml":
    case "xsl":
    case "xsd":
    case "svg":
      return "xml";
    default:
      return null;
  }
}

export async function loadLanguageExtension(lang: string | null): Promise<Extension | null> {
  if (!lang) return null;
  switch (lang) {
    case "javascript": {
      const { javascript } = await import("@codemirror/lang-javascript");
      return javascript();
    }
    case "typescript": {
      const { javascript } = await import("@codemirror/lang-javascript");
      return javascript({ typescript: true });
    }
    case "json": {
      const { json } = await import("@codemirror/lang-json");
      return json();
    }
    case "html": {
      const { html } = await import("@codemirror/lang-html");
      return html();
    }
    case "css": {
      const { css } = await import("@codemirror/lang-css");
      return css();
    }
    case "python": {
      const { python } = await import("@codemirror/lang-python");
      return python();
    }
    case "markdown": {
      const { markdown } = await import("@codemirror/lang-markdown");
      return markdown();
    }
    case "php": {
      const { php } = await import("@codemirror/lang-php");
      return php();
    }
    case "sql": {
      const { sql } = await import("@codemirror/lang-sql");
      return sql();
    }
    case "xml": {
      const { xml } = await import("@codemirror/lang-xml");
      return xml();
    }
    default:
      return null;
  }
}
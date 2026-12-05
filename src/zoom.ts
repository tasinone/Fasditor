import { settings, setEditorFontSize } from "./tabs";

const DEFAULT = 14;
const STEP = 1;

export function zoomIn() {
  setEditorFontSize(settings.editorFontSize + STEP);
}

export function zoomOut() {
  setEditorFontSize(settings.editorFontSize - STEP);
}

export function zoomReset() {
  setEditorFontSize(DEFAULT);
}

export function initZoom() {
  setEditorFontSize(settings.editorFontSize);
  window.addEventListener(
    "keydown",
    (e) => {
      if (!(e.ctrlKey || e.metaKey)) return;
      if (e.key === "=" || e.key === "+") {
        e.preventDefault();
        zoomIn();
      } else if (e.key === "-" || e.key === "_") {
        e.preventDefault();
        zoomOut();
      } else if (e.key === "0") {
        e.preventDefault();
        zoomReset();
      }
    },
    true,
  );
  window.addEventListener(
    "wheel",
    (e) => {
      if (!e.ctrlKey) return;
      e.preventDefault();
      if (e.deltaY < 0) zoomIn();
      else zoomOut();
    },
    { capture: true, passive: false },
  );
}
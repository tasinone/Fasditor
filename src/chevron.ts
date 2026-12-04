import { chevronRight, chevronDown } from "./icons";

export function createChevronElement(open: boolean): HTMLElement {
  const el = document.createElement("div");
  el.className = "cm-fold-chevron";
  el.innerHTML = open ? chevronDown : chevronRight;
  return el;
}
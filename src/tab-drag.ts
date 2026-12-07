import type { EditorGroup } from "./tabs";
import { activateTab, renderTabBar, updateArrows, setActiveGroup } from "./tabs";

const THRESHOLD = 5;
const EDGE = 40;
const TRANSITION = "transform 120ms";

export function enableTabDrag(group: EditorGroup): () => void {
  const strip = group.tabBarEl;
  let pointerId: number | null = null;
  let startX = 0, startY = 0, lastX = 0, from = 0, to = 0;
  let dragging = false, rafId = 0, suppressClick = false;
  let el: HTMLElement | null = null;
  let draggedWidth = 0;
  let layouts: { el: HTMLElement; left: number; width: number }[] = [];

  const onKey = (e: KeyboardEvent) => { if (e.key === "Escape" && dragging) cleanup(true); };

  function autoScroll() {
    rafId = 0;
    if (!dragging) return;
    const r = strip.getBoundingClientRect();
    const d = lastX < r.left + EDGE ? -8 : lastX > r.right - EDGE ? 8 : 0;
    if (d) { strip.scrollLeft += d; updateArrows(group); }
    rafId = requestAnimationFrame(autoScroll);
  }

  function cleanup(cancel: boolean) {
    if (pointerId !== null && strip.hasPointerCapture(pointerId)) strip.releasePointerCapture(pointerId);
    if (rafId) cancelAnimationFrame(rafId);
    rafId = 0;
    window.removeEventListener("keydown", onKey);
    if (el) { el.classList.remove("dragging"); el.style.transform = ""; el.style.transition = ""; }
    for (const l of layouts) { l.el.style.transform = ""; l.el.style.transition = ""; }
    if (dragging && !cancel) {
      const [moved] = group.tabs.splice(from, 1);
      group.tabs.splice(to, 0, moved);
      suppressClick = true;
      setTimeout(() => (suppressClick = false), 0);
    }
    dragging = false; el = null; pointerId = null;
    renderTabBar(group);
    updateArrows(group);
    const a = group.tabBarEl.querySelector(`.tab[data-id="${group.activeTabId}"]`) as HTMLElement | null;
    a?.scrollIntoView({ inline: "nearest", block: "nearest" });
  }

  strip.addEventListener("pointerdown", (e) => {
    setActiveGroup(group.id);
    if (e.button !== 0 || (e.target as HTMLElement).closest(".tab-close")) return;
    const tab = (e.target as HTMLElement).closest(".tab") as HTMLElement | null;
    if (!tab) return;
    activateTab(group, tab.dataset.id!);
    pointerId = e.pointerId; startX = lastX = e.clientX; startY = e.clientY;
    el = tab; from = to = group.tabs.findIndex((t) => t.id === tab.dataset.id); dragging = false;
  });

  strip.addEventListener("pointermove", (e) => {
    if (!el || e.pointerId !== pointerId) return;
    const dx = e.clientX - startX;
    if (!dragging) {
      if (Math.abs(dx) < THRESHOLD || Math.abs(e.clientY - startY) > THRESHOLD) return;
      dragging = true;
      strip.setPointerCapture(pointerId!);
      layouts = Array.from(strip.querySelectorAll(".tab")).map((n) => {
        const h = n as HTMLElement;
        return { el: h, left: h.offsetLeft, width: h.offsetWidth };
      });
      draggedWidth = el.offsetWidth;
      el.classList.add("dragging"); el.style.transition = "none";
      window.addEventListener("keydown", onKey);
      rafId = requestAnimationFrame(autoScroll);
    }
    e.preventDefault(); lastX = e.clientX;
    el.style.transform = `translateX(${dx}px)`;
    const center = layouts[from].left + draggedWidth / 2 + dx;
    to = from;
    for (let i = 0; i < layouts.length; i++) {
      if (i === from) continue;
      const mid = layouts[i].left + layouts[i].width / 2;
      if (i < from && center < mid) to = Math.min(to, i);
      else if (i > from && center > mid) to = Math.max(to, i);
    }
    for (let i = 0; i < layouts.length; i++) {
      if (i === from) continue;
      const shift = from < to && i > from && i <= to ? -draggedWidth
        : from > to && i >= to && i < from ? draggedWidth : 0;
      layouts[i].el.style.transition = TRANSITION;
      layouts[i].el.style.transform = `translateX(${shift}px)`;
    }
  });

  strip.addEventListener("pointerup", (e) => { if (e.pointerId === pointerId) cleanup(false); });
  strip.addEventListener("pointercancel", (e) => { if (e.pointerId === pointerId) cleanup(true); });
  const onClickCapture = (e: Event) => {
    if (suppressClick) { e.preventDefault(); e.stopImmediatePropagation(); suppressClick = false; }
  };
  strip.addEventListener("click", onClickCapture, true);

  return () => {
    if (rafId) cancelAnimationFrame(rafId);
    window.removeEventListener("keydown", onKey);
    strip.removeEventListener("click", onClickCapture, true);
  };
}
/** What the on-screen keyboard leaves of the page. */
import { useEffect, useState } from "react";

/** The part of the page above the keyboard, CSS px. */
export interface VisiblePart {
  top: number;
  height: number;
}

/** Browser bars that come and go take less than this, keyboards more. */
const KEYBOARD_MIN_PX = 120;

/**
 * The part of the page the keyboard leaves free; `null` while none is open.
 * Phones lay the keyboard over the page and shrink only the visual
 * viewport; Safari also scrolls it towards the field (`offsetTop`).
 */
export function visiblePart(
  pageHeight: number,
  view: { height: number; offsetTop: number; scale: number } | null | undefined,
): VisiblePart | null {
  // Zoomed in by the browser itself: smaller, but no keyboard.
  if (!view || pageHeight - view.height * view.scale < KEYBOARD_MIN_PX) return null;
  return { top: Math.round(view.offsetTop), height: Math.round(view.height) };
}

/** Follows the keyboard. */
export function useVisiblePart(): VisiblePart | null {
  const [part, setPart] = useState<VisiblePart | null>(null);
  useEffect(() => {
    const view = window.visualViewport;
    if (!view) return;
    const update = () => {
      const next = visiblePart(window.innerHeight, view);
      setPart((p) => (p?.top === next?.top && p?.height === next?.height ? p : next));
    };
    update();
    view.addEventListener("resize", update);
    view.addEventListener("scroll", update);
    return () => {
      view.removeEventListener("resize", update);
      view.removeEventListener("scroll", update);
    };
  }, []);
  return part;
}

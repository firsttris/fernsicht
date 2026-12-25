/**
 * Dark and light: as the system has it, or as the user chose. The colours
 * are in theme.css, by the page's data-theme.
 */
import { useSyncExternalStore } from "react";

export type Theme = "dark" | "light";

const KEY = "fernsicht.theme";

function stored(): Theme | null {
  try {
    const t = localStorage.getItem(KEY);
    return t === "dark" || t === "light" ? t : null;
  } catch {
    return null;
  }
}

let choice: Theme | null = stored();
const listeners = new Set<() => void>();
// Not in every test environment.
const system = globalThis.matchMedia?.("(prefers-color-scheme: light)");

/** What the user chose; `null`: as the system. */
export const themeChoice = () => choice;

/** The theme to show. */
export const theme = (): Theme => choice ?? (system?.matches ? "light" : "dark");

function show() {
  document.documentElement.dataset.theme = theme();
  // The browser's own bars around the page.
  document
    .querySelector("meta[name=theme-color]")
    ?.setAttribute("content", theme() === "light" ? "#fafafa" : "#09090b");
  for (const l of listeners) l();
}

/** Shows the theme from now on, and follows the system's changes. */
export function startTheme() {
  show();
  system?.addEventListener("change", show);
}

/** Shows `next` from now on (`null`: as the system), and remembers it. */
export function chooseTheme(next: Theme | null) {
  choice = next;
  try {
    if (next) localStorage.setItem(KEY, next);
    else localStorage.removeItem(KEY);
  } catch {
    // Storage unavailable: it holds until the page closes.
  }
  show();
}

const listen = (changed: () => void) => {
  listeners.add(changed);
  return () => void listeners.delete(changed);
};

/** The theme shown and the user's choice, as they change. */
export const useTheme = () => ({
  shown: useSyncExternalStore(listen, theme),
  choice: useSyncExternalStore(listen, themeChoice),
});

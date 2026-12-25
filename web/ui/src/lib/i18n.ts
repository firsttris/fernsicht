/**
 * German and English. The German text is the key: components read as they
 * look, and each package's table has the English for its texts. A text
 * without one does not typecheck.
 */
import { Fragment, type ReactNode, createElement, useSyncExternalStore } from "react";

export type Language = "de" | "en";

const KEY = "fernsicht.language";

/** German where the system prefers it, else English. */
export function languageOf(preferred: readonly string[]): Language {
  return /^de\b/i.test(preferred[0] ?? "") ? "de" : "en";
}

function stored(): Language | null {
  try {
    const l = localStorage.getItem(KEY);
    return l === "de" || l === "en" ? l : null;
  } catch {
    return null;
  }
}

let choice: Language | null = stored();
const listeners = new Set<() => void>();

/** What the user chose; `null`: as the system. */
export const languageChoice = () => choice;

/** The language to show. */
export const language = (): Language =>
  choice ?? languageOf(navigator.languages ?? [navigator.language]);

/** Speaks `next` from now on (`null`: as the system), and remembers it. */
export function chooseLanguage(next: Language | null) {
  choice = next;
  try {
    if (next) localStorage.setItem(KEY, next);
    else localStorage.removeItem(KEY);
  } catch {
    // Storage unavailable: it holds until the page closes.
  }
  for (const l of listeners) l();
}

/** Everything inside speaks the language chosen: it starts anew with
 * another one. */
export function LanguageRoot({ children }: { children: ReactNode }) {
  const now = useSyncExternalStore((changed) => {
    listeners.add(changed);
    return () => listeners.delete(changed);
  }, language);
  document.documentElement.lang = now;
  return createElement(Fragment, { key: now }, children);
}

/** The names in `{…}` of a text. */
type Names<S extends string> = S extends `${string}{${infer N}}${infer Rest}`
  ? N | Names<Rest>
  : never;
/** The values a text takes; none for one without names. */
type Values<S extends string, V> = [Names<S>] extends [never] ? [] : [Record<Names<S>, V>];

/** The German texts of a table that take no values. */
export type PlainText<T> = {
  [K in keyof T & string]: [Names<K>] extends [never] ? K : never;
}[keyof T & string];

/** A table in which both languages of a text take the same values. */
type SameNames<T extends Record<string, string>> = {
  [K in keyof T & string]: [Names<K>, Names<T[K]>] extends [Names<T[K]>, Names<K>] ? string : never;
};

const PLACE = /\{(\w+)\}/;

/**
 * The texts of `english` (German → English) in the language to show: `t`
 * as a string, `rich` with elements for the names in braces.
 */
export function translator<T extends Record<string, string>>(english: T & SameNames<T>) {
  type Key = keyof T & string;
  const text = (key: Key): string => (language() === "en" ? english[key]! : key);
  return {
    t: <K extends Key>(key: K, ...values: Values<K, string | number>): string => {
      const v = (values[0] ?? {}) as Record<string, string | number>;
      // Odd parts are the names.
      return text(key)
        .split(PLACE)
        .map((part, i) => (i % 2 ? String(v[part]) : part))
        .join("");
    },
    rich: <K extends Key>(key: K, ...values: Values<K, ReactNode>): ReactNode => {
      const v = (values[0] ?? {}) as Record<string, ReactNode>;
      return text(key)
        .split(PLACE)
        .map((part, i) => createElement(Fragment, { key: i }, i % 2 ? v[part] : part));
    },
  };
}

/** The locale numbers are written in. */
export const numberLocale = () => (language() === "de" ? "de-DE" : "en-US");

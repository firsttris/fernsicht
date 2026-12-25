/**
 * Whether there is a newer version of the app. It asks GitHub, so only when
 * the user does, or switched on that it looks at every start: the app talks
 * to nobody outside the network by itself.
 */
import { getVersion } from "@tauri-apps/api/app";
import { queryOptions } from "@tanstack/react-query";

const LATEST = "https://api.github.com/repos/firsttris/fernsicht/releases/latest";
const KEY = "fernsicht.updates";

export interface Versions {
  /** This app. */
  current: string;
  /** The newest release. */
  latest: string;
}

/** "v0.1.10" as numbers; `null` for anything else. */
const numbers = (version: string): number[] | null =>
  /^v?\d+(\.\d+)*$/.test(version) ? version.replace("v", "").split(".").map(Number) : null;

/** Whether `latest` is a later version than `current`. */
export function isNewer({ latest, current }: Versions): boolean {
  const [a, b] = [numbers(latest), numbers(current)];
  if (!a || !b) return false;
  const at = Array.from({ length: Math.max(a.length, b.length) }, (_, i) => i).find(
    (i) => (a[i] ?? 0) !== (b[i] ?? 0),
  );
  return at !== undefined && (a[at] ?? 0) > (b[at] ?? 0);
}

/** Whether the app looks for a new version at every start. */
export function looksByItself(): boolean {
  try {
    return localStorage.getItem(KEY) === "auto";
  } catch {
    return false;
  }
}

export function setLooksByItself(on: boolean) {
  try {
    if (on) localStorage.setItem(KEY, "auto");
    else localStorage.removeItem(KEY);
  } catch {
    // Storage unavailable: it does not look.
  }
}

export const versionQuery = queryOptions({
  queryKey: ["version"],
  queryFn: getVersion,
  staleTime: Infinity,
});

export const updateQuery = queryOptions({
  queryKey: ["update"],
  queryFn: async (): Promise<Versions> => {
    const current = await getVersion();
    const r = await fetch(LATEST, { headers: { Accept: "application/vnd.github+json" } });
    const v: unknown = r.ok ? await r.json() : null;
    const tag = (v as { tag_name?: unknown } | null)?.tag_name;
    if (typeof tag !== "string") throw new Error(`GitHub: ${r.status}`);
    return { current, latest: tag.replace(/^v/, "") };
  },
  staleTime: Infinity,
  retry: false,
});

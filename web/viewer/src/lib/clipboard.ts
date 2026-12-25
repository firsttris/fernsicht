/**
 * The browser's clipboard. A page may read it only when the user pastes and
 * write it only right after they did something, and the modern API
 * (`navigator.clipboard`) exists on secure pages alone; the `paste` and
 * `copy` events work on plain http, too.
 */

/** What a clipboard holds. */
export type Clip = { kind: "text"; text: string } | { kind: "picture"; png: Blob };

/** Whether this key press pastes: Ctrl+V or Shift+Insert, Cmd+V on a Mac
 * (there the browser pastes nothing on Ctrl+V). */
export function isPasteKey(e: {
  type: string;
  code: string;
  ctrlKey: boolean;
  shiftKey: boolean;
  metaKey: boolean;
  altKey: boolean;
}): boolean {
  if (e.type !== "keydown" || e.altKey) return false;
  return (e.code === "KeyV" && (e.ctrlKey || e.metaKey)) || (e.code === "Insert" && e.shiftKey);
}

/** What a paste brings; text before a picture, as on the host. */
export function pasted(data: DataTransfer | null): Clip | null {
  const text = data?.getData("text/plain");
  if (text) return { kind: "text", text };
  const png = [...(data?.files ?? [])].find((f) => f.type === "image/png");
  return png ? { kind: "picture", png } : null;
}

/** Whether the page can read the clipboard when the user asks for it. */
export const canRead = () => typeof navigator.clipboard?.read === "function";

/** Reads the clipboard; the browser may ask the user. `null`: not allowed,
 * or nothing in it that goes across. */
export async function readClip(): Promise<Clip | null> {
  try {
    const items = await navigator.clipboard.read();
    const of = (type: string) => items.find((i) => i.types.includes(type))?.getType(type);
    const text = await (await of("text/plain"))?.text();
    if (text) return { kind: "text", text };
    const png = await of("image/png");
    return png ? { kind: "picture", png } : null;
  } catch {
    return null;
  }
}

/** Puts `clip` on the clipboard; whether the browser let us. */
export async function writeClip(clip: Clip): Promise<boolean> {
  try {
    if (clip.kind === "picture") {
      await navigator.clipboard.write([new ClipboardItem({ "image/png": clip.png })]);
      return true;
    }
    if (navigator.clipboard) {
      await navigator.clipboard.writeText(clip.text);
      return true;
    }
  } catch {
    // Not now: perhaps the older way, or with the next click.
  }
  return clip.kind === "text" && copyByEvent(clip.text);
}

/** The older way: a `copy` command, whose event takes our text. */
function copyByEvent(text: string): boolean {
  let taken = false;
  const onCopy = (e: ClipboardEvent) => {
    e.clipboardData?.setData("text/plain", text);
    e.preventDefault();
    e.stopImmediatePropagation();
    taken = e.clipboardData !== null;
  };
  document.addEventListener("copy", onCopy, true);
  try {
    // Deprecated, but the only one on plain http.
    document.execCommand("copy");
  } catch {
    return false;
  } finally {
    document.removeEventListener("copy", onCopy, true);
  }
  return taken;
}

/**
 * Holds key messages back while a paste is on its way: the host must have
 * the clipboard before it sees the V, and whatever is typed after stays
 * after.
 */
export function createKeyGate<M>(send: (m: M) => void) {
  let held: M[] | null = null;
  return {
    hold() {
      held ??= [];
    },
    push(messages: readonly M[]) {
      if (held) held.push(...messages);
      else for (const m of messages) send(m);
    },
    release() {
      const all = held ?? [];
      held = null;
      for (const m of all) send(m);
    },
    /** Forgets what is held (everything was let go). */
    drop() {
      held = null;
    },
  };
}

/**
 * The browser's physical keys (`KeyboardEvent.code`) as Linux key codes
 * (`KEY_*` in linux/input-event-codes.h). Physical keys, not characters:
 * the host's keyboard layout decides what they type, as with a real
 * keyboard plugged into it.
 */
import type { FromBrowser } from "./bindings/FromBrowser";

const KEYS: Record<string, number> = {
  Escape: 1,
  Minus: 12,
  Equal: 13,
  Backspace: 14,
  Tab: 15,
  BracketLeft: 26,
  BracketRight: 27,
  Enter: 28,
  ControlLeft: 29,
  Semicolon: 39,
  Quote: 40,
  Backquote: 41,
  ShiftLeft: 42,
  Backslash: 43,
  Comma: 51,
  Period: 52,
  Slash: 53,
  ShiftRight: 54,
  NumpadMultiply: 55,
  AltLeft: 56,
  Space: 57,
  CapsLock: 58,
  NumLock: 69,
  ScrollLock: 70,
  Numpad7: 71,
  Numpad8: 72,
  Numpad9: 73,
  NumpadSubtract: 74,
  Numpad4: 75,
  Numpad5: 76,
  Numpad6: 77,
  NumpadAdd: 78,
  Numpad1: 79,
  Numpad2: 80,
  Numpad3: 81,
  Numpad0: 82,
  NumpadDecimal: 83,
  IntlBackslash: 86,
  F11: 87,
  F12: 88,
  IntlRo: 89,
  NumpadEnter: 96,
  ControlRight: 97,
  NumpadDivide: 98,
  PrintScreen: 99,
  AltRight: 100,
  Home: 102,
  ArrowUp: 103,
  PageUp: 104,
  ArrowLeft: 105,
  ArrowRight: 106,
  End: 107,
  ArrowDown: 108,
  PageDown: 109,
  Insert: 110,
  Delete: 111,
  AudioVolumeMute: 113,
  AudioVolumeDown: 114,
  AudioVolumeUp: 115,
  NumpadEqual: 117,
  Pause: 119,
  NumpadComma: 121,
  IntlYen: 124,
  MetaLeft: 125,
  MetaRight: 126,
  ContextMenu: 127,
  MediaTrackNext: 163,
  MediaPlayPause: 164,
  MediaTrackPrevious: 165,
  MediaStop: 166,
};

const ROW_QWERTY = "QWERTYUIOP";
const ROW_ASDF = "ASDFGHJKL";
const ROW_ZXCV = "ZXCVBNM";

/** The Linux key code for a `KeyboardEvent.code`; `undefined` if unknown. */
export function linuxKeyCode(code: string): number | undefined {
  if (Object.hasOwn(KEYS, code)) return KEYS[code];
  let m = /^Digit(\d)$/.exec(code);
  if (m) return m[1] === "0" ? 11 : 1 + Number(m[1]);
  m = /^Key([A-Z])$/.exec(code);
  if (m) {
    const c = m[1]!;
    for (const [row, start] of [
      [ROW_QWERTY, 16],
      [ROW_ASDF, 30],
      [ROW_ZXCV, 44],
    ] as const) {
      const i = row.indexOf(c);
      if (i >= 0) return start + i;
    }
  }
  m = /^F(\d+)$/.exec(code);
  if (m) {
    const n = Number(m[1]);
    if (n >= 1 && n <= 10) return 58 + n;
    if (n >= 13 && n <= 24) return 170 + n;
  }
  return undefined;
}

/** Whether `target` is the field the on-screen keyboard types into. */
export const inTextField = (target: EventTarget | null): boolean =>
  target instanceof Element && target.closest("[data-keys-to-host]") !== null;

/**
 * Whether a key pressed with the focus on `target` goes to the host: yes
 * on the picture and the page itself (and the field the on-screen keyboard
 * types into), no in the session's own controls (toolbar, menus, dialogs,
 * buttons, other fields), so they can be used with the keyboard.
 */
export function keysGoToHost(target: EventTarget | null): boolean {
  if (!(target instanceof Element)) return true;
  if (inTextField(target)) return true;
  if (target.closest("[role=toolbar], [role=menu], [role=dialog], [role=radiogroup]")) {
    return false;
  }
  return !target.closest("button, a[href], input, select, textarea");
}

/** A key pressed or let go on the host. */
export type KeyMessage = Extract<FromBrowser, { t: "k" }>;

/** What a key step needs of a `KeyboardEvent`. */
export interface KeyInput {
  type: string;
  code: string;
  repeat: boolean;
  ctrlKey: boolean;
  altKey: boolean;
}

const META: ReadonlySet<number> = new Set([125, 126]);
/** Ctrl, Shift, Alt and Meta, left and right. */
const MODIFIERS: ReadonlySet<number> = new Set([29, 42, 54, 56, 97, 100, ...META]);

/**
 * One keyboard event against the keys held on the host (Linux codes).
 * `toHost`: the key was pressed where keys go to the host. A press counts
 * only there; letting go of a key the host has down always does, also when
 * the focus moved meanwhile (Ctrl+Alt+T into the toolbar). `mac`: macOS
 * reports no keyup for keys let go while Cmd is down, so they go with it.
 * `handled`: the browser must not act on the event itself.
 */
export function keyStep(
  held: readonly number[],
  e: KeyInput,
  toHost: boolean,
  mac: boolean,
): { held: readonly number[]; messages: KeyMessage[]; handled: boolean } {
  const ignored = { held, messages: [], handled: false };
  const c = linuxKeyCode(e.code);
  if (c === undefined) return ignored;
  const up = (codes: readonly number[]) => codes.map((c): KeyMessage => ({ t: "k", c, p: false }));
  if (e.type === "keyup") {
    if (!held.includes(c)) return ignored;
    const stuck = mac && META.has(c) ? held.filter((k) => !MODIFIERS.has(k)) : [];
    const gone = [...stuck, c];
    return { held: held.filter((k) => !gone.includes(k)), messages: up(gone), handled: true };
  }
  if (!toHost) return ignored;
  // Ctrl+Alt+F shows and hides the toolbar, Ctrl+Alt+T goes into it.
  if (e.ctrlKey && e.altKey && (e.code === "KeyF" || e.code === "KeyT")) return ignored;
  if (e.repeat) return { held, messages: [], handled: true };
  // Down again without having come up (Cmd+C twice on macOS): up first.
  const again = held.includes(c);
  return {
    held: again ? held : [...held, c],
    messages: [...(again ? up([c]) : []), { t: "k", c, p: true }],
    handled: true,
  };
}

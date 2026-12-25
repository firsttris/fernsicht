/** Mouse input in the browser, turned into the host's input messages. */
import type { FromBrowser } from "./bindings/FromBrowser";

/** Browser `MouseEvent.button` → Linux `BTN_*`, and its bit in
 * `MouseEvent.buttons` (Pointer Events, "Chorded Button Interactions"). */
const BUTTONS = [
  { code: 0x110, bit: 1 },
  { code: 0x112, bit: 4 },
  { code: 0x111, bit: 2 },
  { code: 0x113, bit: 8 },
  { code: 0x114, bit: 16 },
] as const;

/**
 * Captures the pointer for a game: raw movement, without the desktop's
 * acceleration (`unadjustedMovement`), where the browser can; else the
 * plain lock. A refusal (no click, the page not focused) is no error.
 */
export async function lockPointer(el: HTMLElement): Promise<void> {
  type Lock = (options?: { unadjustedMovement?: boolean }) => Promise<void> | undefined;
  const request = (el.requestPointerLock as Lock | undefined)?.bind(el);
  if (!request) return;
  try {
    await request({ unadjustedMovement: true });
  } catch {
    try {
      await request();
    } catch {
      // Not now; the next click asks again.
    }
  }
}

/** A mouse button pressed or let go on the host. */
export type ButtonMessage = Extract<FromBrowser, { t: "b" }>;

/**
 * What a pointer event changes in the buttons held on the host (`held`, a
 * mask as in `MouseEvent.buttons`). While one button is down, others come as
 * `pointermove`: only the mask tells of them. A press counts only in the
 * event that names it, so a button pressed elsewhere and dragged in is not
 * one; a release counts whenever the mask says so, so none is missed.
 * `capture`: the click goes to the pointer lock and stays here.
 */
export function buttonStep(
  held: number,
  e: { type: string; button: number; buttons: number },
  capture: boolean,
): { held: number; messages: ButtonMessage[]; lock: boolean } {
  const named = BUTTONS[e.button];
  const bit = named?.bit ?? 0;
  const down =
    e.type === "pointerdown"
      ? e.buttons | bit
      : e.type === "pointerup"
        ? e.buttons & ~bit
        : e.buttons;
  const released = BUTTONS.filter((b) => held & b.bit && !(down & b.bit));
  const pressed = named && down & bit && !(held & bit) ? named : undefined;
  const send = pressed && !capture ? pressed : undefined;
  return {
    held: (held & down) | (send?.bit ?? 0),
    messages: [
      ...released.map((b): ButtonMessage => ({ t: "b", c: b.code, p: false })),
      ...(send ? [{ t: "b", c: send.code, p: true } as const] : []),
    ],
    lock: pressed !== undefined && capture,
  };
}

/** The part of an element a video with `object-fit: contain` covers. */
export interface Rect {
  left: number;
  top: number;
  width: number;
  height: number;
}

export function contentRect(box: Rect, videoWidth: number, videoHeight: number): Rect {
  if (videoWidth <= 0 || videoHeight <= 0) return box;
  const scale = Math.min(box.width / videoWidth, box.height / videoHeight);
  const width = videoWidth * scale;
  const height = videoHeight * scale;
  return {
    left: box.left + (box.width - width) / 2,
    top: box.top + (box.height - height) / 2,
    width,
    height,
  };
}

/** A pointer position over the picture as 0..65535 on each axis (clamped). */
export function toAbsolute(
  clientX: number,
  clientY: number,
  picture: Rect,
): { x: number; y: number } {
  const f = (v: number, start: number, size: number) =>
    Math.round(Math.min(1, Math.max(0, size > 0 ? (v - start) / size : 0)) * 65535);
  return { x: f(clientX, picture.left, picture.width), y: f(clientY, picture.top, picture.height) };
}

/** Fractions of wheel units not sent yet. */
export interface WheelRest {
  x: number;
  y: number;
}

export const NO_WHEEL_REST: WheelRest = { x: 0, y: 0 };

/**
 * A wheel event in Linux hi-res wheel units (120 per notch, positive = up
 * and right), with the fractions carried over in `rest`.
 */
export function wheelStep(
  rest: WheelRest,
  e: { deltaX: number; deltaY: number; deltaMode: number },
): { rest: WheelRest; dx: number; dy: number } {
  // Pixels: a notch is about 100 px in browsers. Lines: 3 per notch.
  const scale = e.deltaMode === 1 ? 40 : e.deltaMode === 2 ? 120 * 3 : 1.2;
  const x = rest.x + e.deltaX * scale;
  const y = rest.y - e.deltaY * scale;
  const dx = Math.trunc(x);
  const dy = Math.trunc(y);
  return { rest: { x: x - dx, y: y - dy }, dx, dy };
}

/**
 * The host's pointer, as it arrives on the data channel: the same packets
 * as in the native protocol (crates/proto), little-endian.
 *
 * Cursor (28 bytes): magic, version, kind 8, flags (1 = visible, 2 = the
 * hotspot is known), session id, shape serial, x, y (i32, top-left corner
 * on the screen), screen width, screen height, hotspot x, hotspot y (u16).
 * With the hotspot known, the page shows the image as the browser's own
 * pointer, which moves without delay.
 *
 * CursorShape (20 bytes + piece): magic, version, kind 9, flags, session
 * id, serial, width, height (u16), offset (u32); then up to 1024 bytes of
 * the image from `offset` on, B G R A per pixel, premultiplied alpha.
 */

import { type Rect, contentRect } from "./input";

const MAGIC = 0xf5;
const VERSION = 1;
const KIND_CURSOR = 8;
const KIND_SHAPE = 9;
export const CURSOR_CHUNK = 1024;
const MAX_CURSOR_SIZE = 256;

export interface CursorPosition {
  kind: "position";
  visible: boolean;
  serial: number;
  x: number;
  y: number;
  screenWidth: number;
  screenHeight: number;
  /** Where in the image the pointer is, once the host learnt it. */
  hotspot: { x: number; y: number } | null;
}

export interface CursorPiece {
  kind: "shape";
  serial: number;
  width: number;
  height: number;
  offset: number;
  data: Uint8Array;
}

/** Reads one pointer packet; anything else or anything broken is `null`. */
export function decodeCursorPacket(buf: ArrayBuffer): CursorPosition | CursorPiece | null {
  const v = new DataView(buf);
  if (v.byteLength < 4 || v.getUint8(0) !== MAGIC || v.getUint8(1) !== VERSION) return null;
  const kind = v.getUint8(2);
  if (kind === KIND_CURSOR) {
    if (v.byteLength !== 28) return null;
    const flags = v.getUint8(3);
    return {
      kind: "position",
      visible: (flags & 1) === 1,
      serial: v.getUint32(8, true),
      x: v.getInt32(12, true),
      y: v.getInt32(16, true),
      screenWidth: v.getUint16(20, true),
      screenHeight: v.getUint16(22, true),
      hotspot: (flags & 2) === 2 ? { x: v.getUint16(24, true), y: v.getUint16(26, true) } : null,
    };
  }
  if (kind === KIND_SHAPE) {
    if (v.byteLength < 20) return null;
    const serial = v.getUint32(8, true);
    const width = v.getUint16(12, true);
    const height = v.getUint16(14, true);
    const offset = v.getUint32(16, true);
    const total = width * height * 4;
    const data = new Uint8Array(buf, 20);
    const ok =
      serial !== 0 &&
      width > 0 &&
      height > 0 &&
      width <= MAX_CURSOR_SIZE &&
      height <= MAX_CURSOR_SIZE &&
      offset % CURSOR_CHUNK === 0 &&
      offset < total &&
      data.length === Math.min(CURSOR_CHUNK, total - offset);
    return ok ? { kind: "shape", serial, width, height, offset, data } : null;
  }
  return null;
}

export interface CursorImage {
  serial: number;
  width: number;
  height: number;
  /** Straight-alpha RGBA, ready for `ImageData`. */
  rgba: Uint8ClampedArray<ArrayBuffer>;
}

/**
 * Where the pointer image goes in a `box` of that size showing a video of
 * `video` pixels: the host's position scaled like the picture. `null`
 * while it is hidden, its image is not the one it shows, or a size is not
 * known yet.
 */
export function placement(
  at: CursorPosition | null,
  image: CursorImage | null,
  box: { width: number; height: number },
  video: { width: number; height: number },
): Rect | null {
  if (!at?.visible || !image || at.serial !== image.serial) return null;
  if (!at.screenWidth || !at.screenHeight) return null;
  const pic = contentRect({ left: 0, top: 0, ...box }, video.width, video.height);
  const sx = pic.width / at.screenWidth;
  const sy = pic.height / at.screenHeight;
  return {
    left: pic.left + at.x * sx,
    top: pic.top + at.y * sy,
    width: image.width * sx,
    height: image.height * sy,
  };
}

/**
 * Puts a shape's pieces together; a piece of a newer shape starts over.
 * The returned function takes a piece and gives the image once its last
 * missing piece arrived.
 */
export function createCursorAssembler(): (p: CursorPiece) => CursorImage | null {
  let serial = 0;
  let width = 0;
  let height = 0;
  let bytes = new Uint8Array(0);
  const have = new Set<number>();
  return (p) => {
    if (p.serial !== serial || p.width !== width || p.height !== height) {
      ({ serial, width, height } = p);
      bytes = new Uint8Array(p.width * p.height * 4);
      have.clear();
    }
    bytes.set(p.data, p.offset);
    have.add(p.offset);
    if (have.size * CURSOR_CHUNK < bytes.length) return null;
    have.clear();
    return { serial, width, height, rgba: bgraPremultipliedToRgba(bytes) };
  };
}

/** Browsers refuse larger CSS cursors (Chrome and Firefox: 128 px). */
const OWN_CURSOR_MAX_PX = 128;

/** The pointer as the browser's own: its size on the page and the hotspot,
 * scaled like the picture (`placed`, from `placement`). `null` while the
 * host's hotspot is not known, the image is not the one shown, or it is too
 * large for a CSS cursor: then it is drawn over the picture. */
export function localCursor(
  at: CursorPosition | null,
  image: CursorImage | null,
  placed: Rect | null,
): { serial: number; width: number; height: number; hotX: number; hotY: number } | null {
  if (!at?.visible || !at.hotspot || !image || !placed || at.serial !== image.serial) return null;
  const scale = placed.width / image.width;
  const width = Math.max(1, Math.round(image.width * scale));
  const height = Math.max(1, Math.round(image.height * scale));
  if (Math.max(width, height) > OWN_CURSOR_MAX_PX) return null;
  const clamp = (v: number, max: number) => Math.min(max - 1, Math.max(0, Math.round(v * scale)));
  return {
    serial: image.serial,
    width,
    height,
    hotX: clamp(at.hotspot.x, width),
    hotY: clamp(at.hotspot.y, height),
  };
}

/** DRM ARGB8888 (B, G, R, A in memory, premultiplied) to straight RGBA. */
export function bgraPremultipliedToRgba(bgra: Uint8Array): Uint8ClampedArray<ArrayBuffer> {
  const out = new Uint8ClampedArray(bgra.length);
  for (let i = 0; i < bgra.length; i += 4) {
    const a = bgra[i + 3]!;
    const un = (c: number) => (a === 0 ? 0 : Math.round((c * 255) / a));
    out[i] = un(bgra[i + 2]!);
    out[i + 1] = un(bgra[i + 1]!);
    out[i + 2] = un(bgra[i]!);
    out[i + 3] = a;
  }
  return out;
}

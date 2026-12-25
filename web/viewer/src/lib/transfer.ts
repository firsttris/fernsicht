/**
 * The clipboard and files over a data channel of their own, both ways
 * (`apps/host-agent/src/web/transfers.rs`): a `begin` says what comes, then
 * its bytes as binary messages; the receiver answers each with an `end`.
 * The channel is reliable and ordered, so nothing is numbered.
 */
import type { Transfer } from "./bindings/Transfer";
import type { TransferEnd } from "./bindings/TransferEnd";
import type { TransferKind } from "./bindings/TransferKind";

export type { TransferEnd, TransferKind };

/** Bytes of one binary message: every browser sends and takes that much. */
const PIECE = 16 * 1024;
/** Bytes the browser may hold back before we wait. */
const HIGH_WATER = 1024 * 1024;
const LOW_WATER = 256 * 1024;

/** What arrived whole. */
export interface Arrived {
  kind: TransferKind;
  name: string;
  data: Blob;
}

/** How far a transfer is. */
export interface TransferProgress {
  name: string;
  size: number;
  done: number;
}

/** How sending ended; `closed`: the connection went first. */
export type SendEnd = TransferEnd | "closed";

export interface TransferLane {
  /** Sends `data` after what was sent before it; resolves when the host has
   * it, or why not. */
  send(
    kind: TransferKind,
    name: string,
    data: Blob,
    onProgress?: (p: TransferProgress) => void,
  ): Promise<SendEnd>;
  /** Stops listening; what is on its way ends as `closed`. */
  dispose(): void;
}

const KINDS: readonly string[] = ["text", "picture", "file"] satisfies TransferKind[];
const ENDS: readonly string[] = ["done", "refused", "failed"] satisfies TransferEnd[];

/** A text message of the channel, checked; `null` for anything else. */
export function parseTransfer(data: unknown): Transfer | null {
  if (typeof data !== "string") return null;
  let v: unknown;
  try {
    v = JSON.parse(data);
  } catch {
    return null;
  }
  if (typeof v !== "object" || v === null || !("t" in v)) return null;
  if (v.t === "cancel") return { t: "cancel" };
  if (v.t === "end" && "state" in v && ENDS.includes(v.state as string)) return v as Transfer;
  if (v.t !== "begin" || !("kind" in v && "name" in v && "size" in v)) return null;
  const ok =
    KINDS.includes(v.kind as string) &&
    typeof v.name === "string" &&
    Number.isSafeInteger(v.size) &&
    (v.size as number) >= 0;
  return ok ? (v as Transfer) : null;
}

/**
 * One channel's transfers. `onArrived` gets what the host sent once it is
 * whole, `onArriving` how far it is.
 */
export function createLane(
  channel: RTCDataChannel,
  onArrived: (a: Arrived) => void,
  onArriving: (p: TransferProgress | null) => void = () => {},
): TransferLane {
  channel.binaryType = "arraybuffer";
  channel.bufferedAmountLowThreshold = LOW_WATER;
  const waiting: ((end: SendEnd) => void)[] = [];
  let queue: Promise<unknown> = Promise.resolve();
  let over = false;
  let coming: { kind: TransferKind; name: string; size: number; got: number } | null = null;
  let pieces: ArrayBuffer[] = [];

  const say = (m: Transfer) => {
    if (channel.readyState === "open") channel.send(JSON.stringify(m));
  };
  const whole = () => {
    if (!coming || coming.got < coming.size) return;
    const { kind, name } = coming;
    const data = new Blob(pieces);
    coming = null;
    pieces = [];
    onArriving(null);
    onArrived({ kind, name, data });
    say({ t: "end", state: "done" });
  };
  const stop = () => {
    coming = null;
    pieces = [];
    onArriving(null);
  };
  const onMessage = (e: MessageEvent) => {
    if (e.data instanceof ArrayBuffer) {
      if (!coming) return;
      coming.got += e.data.byteLength;
      if (coming.got > coming.size) return stop();
      pieces.push(e.data);
      onArriving({ name: coming.name, size: coming.size, done: coming.got });
      return whole();
    }
    const m = parseTransfer(e.data);
    if (m?.t === "begin") {
      pieces = [];
      coming = { kind: m.kind, name: m.name, size: m.size, got: 0 };
      whole();
    } else if (m?.t === "cancel") stop();
    else if (m?.t === "end") waiting.shift()?.(m.state);
  };
  const onClose = () => {
    over = true;
    stop();
    for (const w of waiting.splice(0)) w("closed");
  };
  channel.addEventListener("message", onMessage);
  channel.addEventListener("close", onClose);

  /** Resolves once the channel is open and has room, or is gone. */
  const room = () =>
    new Promise<void>((resolve) => {
      const free = () => channel.readyState === "open" && channel.bufferedAmount <= HIGH_WATER;
      if (over || free()) return resolve();
      const again = () => {
        if (!over && !free()) return;
        for (const n of ["open", "bufferedamountlow", "close"]) {
          channel.removeEventListener(n, again);
        }
        resolve();
      };
      for (const n of ["open", "bufferedamountlow", "close"]) channel.addEventListener(n, again);
    });

  const run = async (
    kind: TransferKind,
    name: string,
    data: Blob,
    onProgress: (p: TransferProgress) => void,
  ): Promise<SendEnd> => {
    await room();
    if (over) return "closed";
    let early: SendEnd | null = null;
    const end = new Promise<SendEnd>((resolve) => {
      waiting.push((e) => {
        early = e;
        resolve(e);
      });
    });
    say({ t: "begin", kind, name, size: data.size });
    try {
      for (let at = 0; at < data.size && !early; at += PIECE) {
        const piece = await data.slice(at, at + PIECE).arrayBuffer();
        await room();
        if (over || early) break;
        channel.send(piece);
        const done = Math.min(data.size, at + PIECE) - channel.bufferedAmount;
        onProgress({ name, size: data.size, done: Math.max(0, done) });
      }
      // Refused halfway: the rest is not coming.
      if (early && early !== "done") say({ t: "cancel" });
    } catch {
      // The file is gone or was changed; nobody answers a cancelled one.
      waiting.pop();
      say({ t: "cancel" });
      return over ? "closed" : "failed";
    }
    return end;
  };

  return {
    send(kind, name, data, onProgress = () => {}) {
      const result = queue.then(() => run(kind, name, data, onProgress));
      queue = result;
      return result;
    },
    dispose() {
      channel.removeEventListener("message", onMessage);
      channel.removeEventListener("close", onClose);
      onClose();
    },
  };
}

/**
 * Talking to the host that served this page: who it is, and starting a
 * WebRTC session with the PIN it shows. Without a host (development
 * server, the demo) there is no `/api`, and the viewer shows the demo.
 */
import type { SessionStats } from "@fernsicht/ui";

import { type Text, t } from "../strings";
import type { Challenge } from "./bindings/Challenge";
import type { Connected } from "./bindings/Connected";
import type { FromBrowser } from "./bindings/FromBrowser";
import type { Info } from "./bindings/Info";
import type { ToBrowser } from "./bindings/ToBrowser";
import type { WebError } from "./bindings/WebError";
import { type Remembered, browserName, isRemembered, prove, saveRemembered } from "./browser";
import { chooseCodecs } from "./codecs";
import { shortPackets } from "./voice";

export type { FromBrowser, ToBrowser };

/** Who the host is (`/api/info`). */
export type HostInfo = Info;

const isObject = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null;
const isNumber = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v);

/** Why the host said no (`/api/connect`), or that it did not answer. */
export type ConnectErrorCode = WebError | "unreachable";

/** Each refusal in words; a `Record` so that a new code the host learns
 * does not typecheck until it has words here. */
const CONNECT_ERROR_TEXT: Record<ConnectErrorCode, Text> = {
  "wrong-pin": "Falsche PIN.",
  "too-many-attempts": "Zu viele falsche PINs. Am Host die Kopplung neu öffnen.",
  // A browser user has no app here that explains it.
  "pairing-closed":
    "Am Host ist gerade keine Kopplung offen. Dort in der Fernsicht-App „Gerät koppeln“ wählen und die neue PIN eingeben.",
  "unknown-browser":
    "Der Host kennt diesen Browser nicht mehr. Bitte wieder mit einer PIN verbinden.",
  unreachable: "Der Host antwortet nicht.",
  busy: "Gerade hat sich ein anderes Gerät mit diesem Host verbunden. Zum Übernehmen am Host „Gerät koppeln“ wählen und die neue PIN eingeben.",
  failed: "Die Sitzung konnte nicht starten. Details stehen im Log des Hosts.",
  "wrong-host":
    "Der Host antwortet nur unter seiner Adresse oder seinem Namen. Bitte die Seite darüber öffnen.",
  forbidden: "Diese Anfrage kam nicht von der Seite des Hosts.",
  "bad-request": "Der Host hat die Anfrage nicht verstanden. Bitte die Seite neu laden.",
  "not-found": "Der Host kennt diese Adresse nicht. Bitte die Seite neu laden.",
};

const isConnectErrorCode = (v: unknown): v is ConnectErrorCode =>
  typeof v === "string" && Object.hasOwn(CONNECT_ERROR_TEXT, v);

/** How long the host may take to say who it is. */
const INFO_TIMEOUT_MS = 5000;

/** What came back from `/api/info`: the host, a page without one (the demo,
 * the development server), or a host that refuses or does not answer. */
export type HostAnswer =
  | { kind: "host"; host: HostInfo }
  | { kind: "none" }
  | { kind: "failed"; error: ConnectErrorCode };

/** Asks who serves this page. */
export async function fetchHostInfo(): Promise<HostAnswer> {
  const unreachable: HostAnswer = { kind: "failed", error: "unreachable" };
  try {
    const r = await fetch("/api/info", {
      headers: { Accept: "application/json" },
      signal: AbortSignal.timeout(INFO_TIMEOUT_MS),
    });
    // A proxy before the host: it is there, the host is not.
    if (r.status >= 500) return unreachable;
    if (!(r.headers.get("content-type") ?? "").includes("json")) return { kind: "none" };
    const v: unknown = await r.json();
    if (!isObject(v)) return { kind: "none" };
    if (r.ok && typeof v.name === "string") {
      return { kind: "host", host: { name: v.name, pairing: !!v.pairing, busy: !!v.busy } };
    }
    return isConnectErrorCode(v.error) ? { kind: "failed", error: v.error } : { kind: "none" };
  } catch {
    return unreachable;
  }
}

/** What the connect page knows of the host by now. */
export type HostView =
  /** `answers`: it did just now, too. */
  { kind: "host"; host: HostInfo; answers: boolean } | Exclude<HostAnswer, { kind: "host" }>;

/** The page's view after another answer: a host once seen stays, and only a
 * first answer without an API makes the page the demo. */
export function hostView(before: HostView | undefined, answer: HostAnswer): HostView {
  if (answer.kind === "host") return { ...answer, answers: true };
  if (before?.kind === "host") return { ...before, answers: false };
  return before?.kind === "none" ? before : answer;
}

/** A connect attempt: the session, or why there is none. */
export type ConnectResult = { session: LiveSession } | { error: ConnectErrorCode };

export function connectErrorText(code: ConnectErrorCode): string {
  return t(CONNECT_ERROR_TEXT[code]);
}

/** The host's answer to a connect, if it is one. */
function connected(v: unknown): Connected | null {
  if (!isObject(v) || !isObject(v.answer)) return null;
  const { answer, width, height, fps, viewOnly, microphone } = v;
  const ok = answer.type === "answer" && typeof answer.sdp === "string";
  return ok && isNumber(width) && isNumber(height) && isNumber(fps)
    ? {
        answer: { type: "answer", sdp: answer.sdp as string },
        width,
        height,
        fps,
        viewOnly: viewOnly === true,
        // Hosts before it do not say so.
        microphone: microphone === true,
      }
    : null;
}

/** What the host sends once per second on the data channel. */
export type HostStats = Extract<ToBrowser, { type: "stats" }>;

/**
 * A text message from the host on the data channel, checked against its
 * type; `null` for anything else.
 */
export function parseToBrowser(data: unknown): ToBrowser | null {
  if (typeof data !== "string") return null;
  let v: unknown;
  try {
    v = JSON.parse(data);
  } catch {
    return null;
  }
  if (!isObject(v)) return null;
  if (v.type === "stats") {
    const { captureUs, encodeUs, fps, bitrateBps, width, height, codec } = v;
    const numbers = [captureUs, encodeUs, fps, bitrateBps, width, height];
    if (!numbers.every(isNumber) || typeof codec !== "string") return null;
    return v as HostStats;
  }
  if (v.type === "monitors" && isNumber(v.current) && Array.isArray(v.list)) {
    const ok = v.list.every(
      (m: unknown) =>
        isObject(m) && typeof m.name === "string" && isNumber(m.width) && isNumber(m.height),
    );
    return ok ? (v as Extract<ToBrowser, { type: "monitors" }>) : null;
  }
  if (v.type === "rumble") {
    const { pad, low, high, ms } = v;
    if (![pad, low, high, ms].every(isNumber)) return null;
    return v as Extract<ToBrowser, { type: "rumble" }>;
  }
  if (v.type === "remembered" && isRemembered(v)) {
    return { type: "remembered", id: v.id, secret: v.secret };
  }
  return null;
}

/** A running browser session. */
export interface LiveSession {
  hostName: string;
  pc: RTCPeerConnection;
  channel: RTCDataChannel;
  /** The clipboard and files, each on a channel of its own (`transfer.ts`). */
  clipboard: RTCDataChannel;
  files: RTCDataChannel;
  stream: MediaStream;
  width: number;
  height: number;
  /** The host takes no input from this browser. */
  viewOnly: boolean;
  /** Where the microphone goes in; `null` where the host takes none. */
  voice: RTCRtpSender | null;
  /**
   * Sends an input message (`FromBrowser`, generated from the host's type)
   * on the reliable, ordered channel.
   */
  send(msg: FromBrowser): void;
  /**
   * Sends a pointer move on the unordered channel without retransmits: a
   * lost one is not waited for, the next replaces it.
   */
  move(msg: Extract<FromBrowser, { t: "m" | "r" }>): void;
  /** Says goodbye and closes the connection (once; later calls do nothing). */
  close(): void;
}

/** The messages a browser that may only watch still sends. */
const NOT_INPUT: ReadonlySet<FromBrowser["t"]> = new Set([
  "monitor",
  "keyframe",
  "remember",
  "bye",
]);

let live: LiveSession | null = null;

/** The session the connect page started, for the session page. */
export const currentSession = () => live;

/** Where a session's connection is: `unreached` ended before it ever came
 * to be, `ended` after. */
export type ConnectionPhase = "connecting" | "live" | "interrupted" | "ended" | "unreached";

/** What the browser reports of the connection right now. */
export type ConnectionNow = Exclude<ConnectionPhase, "unreached">;

/**
 * `disconnected` is passing (ICE often recovers from a Wi-Fi blip);
 * `failed`, `closed` or a closed data channel (the host ended it) are not.
 */
export function connectionNow(
  pc: RTCPeerConnectionState,
  channel: RTCDataChannelState,
): ConnectionNow {
  if (pc === "failed" || pc === "closed" || channel === "closing" || channel === "closed") {
    return "ended";
  }
  if (pc === "disconnected") return "interrupted";
  return pc === "connected" ? "live" : "connecting";
}

/** The next phase: over stays over, and a connection is only interrupted
 * once it was there. */
export function phaseStep(before: ConnectionPhase, now: ConnectionNow): ConnectionPhase {
  if (before === "ended" || before === "unreached") return before;
  if (now === "live") return now;
  if (before === "connecting") return now === "ended" ? "unreached" : "connecting";
  return now === "connecting" ? "interrupted" : now;
}

/** How long connecting may take; the host gives up after 10 s
 * (`apps/host-agent/src/web`). */
export const CONNECT_GRACE_MS = 12_000;

/** How long an interrupted connection may take to come back. */
export const RECONNECT_GRACE_MS = 10_000;

const pendingClose = new WeakMap<LiveSession, ReturnType<typeof setTimeout>>();

/**
 * Keeps `session` open while a page shows it; the returned function lets
 * go, and the session closes unless a page holds it again at once (React's
 * StrictMode unmounts and mounts again to test effects).
 */
export function holdSession(session: LiveSession): () => void {
  clearTimeout(pendingClose.get(session));
  return () => {
    pendingClose.set(
      session,
      setTimeout(() => session.close(), 0),
    );
  };
}

/** How the browser gets in: with the PIN the host shows (and, if wanted,
 * without one from then on), or as one the host remembers. */
export type Login = { pin: string; remember: boolean } | { remembered: Remembered };

/** What a connect request says of who asks; `null`: no challenge came. */
async function credentials(login: Login, takeOver: boolean, sdp: string) {
  if ("pin" in login) return { pin: login.pin };
  const r = await fetch("/api/challenge");
  const v = (await r.json().catch(() => null)) as Partial<Challenge> | null;
  return typeof v?.challenge === "string"
    ? { browser: prove(login.remembered, v.challenge, takeOver, sdp) }
    : null;
}

/** Asks the host to remember this browser and keeps what it answers. */
function askToBeRemembered(channel: RTCDataChannel) {
  const ask = () => {
    const msg: FromBrowser = { t: "remember", name: browserName(navigator.userAgent) };
    channel.send(JSON.stringify(msg));
  };
  channel.addEventListener("message", (e: MessageEvent) => {
    const m = parseToBrowser(e.data);
    if (m?.type === "remembered") saveRemembered(m);
  });
  if (channel.readyState === "open") ask();
  else channel.addEventListener("open", ask, { once: true });
}

/**
 * Starts a session with the host serving this page. `takeOver`: the user
 * agreed to end the session that runs there.
 */
export async function connect(
  login: Login,
  hostName: string,
  takeOver = false,
): Promise<ConnectResult> {
  const pc = new RTCPeerConnection();
  const stream = new MediaStream();
  const video = pc.addTransceiver("video", { direction: "recvonly" });
  // Both ways from the start: the microphone then needs no new offer.
  const audio = pc.addTransceiver("audio", { direction: "sendrecv" });
  // As little buffering as the browser allows: this is remote control,
  // not a film.
  for (const r of pc.getReceivers()) setLowLatency(r);
  pc.ontrack = (e) => {
    setLowLatency(e.receiver);
    stream.addTrack(e.track);
  };
  const channel = pc.createDataChannel("fernsicht");
  channel.binaryType = "arraybuffer";
  // Pointer moves: one lost on the network must not hold up the next.
  const moves = pc.createDataChannel("moves", { ordered: false, maxRetransmits: 0 });
  const clipboard = pc.createDataChannel("clipboard");
  const files = pc.createDataChannel("files");
  try {
    await chooseCodecs(video);
    const offer = await pc.createOffer();
    await pc.setLocalDescription(offer);
    let r: Response;
    try {
      const who = await credentials(login, takeOver, offer.sdp ?? "");
      if (!who) {
        pc.close();
        return { error: "failed" };
      }
      r = await fetch("/api/connect", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ ...who, offer: { type: offer.type, sdp: offer.sdp }, takeOver }),
      });
    } catch {
      pc.close();
      return { error: "unreachable" };
    }
    const body: unknown = await r.json().catch(() => null);
    const answer = r.ok ? connected(body) : null;
    if (!answer) {
      pc.close();
      const code = isObject(body) ? body.error : undefined;
      // Forgotten at the host: the PIN again.
      if (code === "unknown-browser") saveRemembered(null);
      return { error: isConnectErrorCode(code) ? code : "failed" };
    }
    if ("pin" in login && login.remember) askToBeRemembered(channel);
    await pc.setRemoteDescription({ ...answer.answer, sdp: shortPackets(answer.answer.sdp) });
    // Positions carry a number from one counter on both channels: the host
    // drops one older than the last it applied (unordered delivery).
    let seq = 0;
    const stamp = (msg: FromBrowser): FromBrowser => {
      if (msg.t !== "m") return msg;
      seq = (seq + 1) >>> 0;
      return { ...msg, s: seq };
    };
    const send = (msg: FromBrowser) => {
      if (answer.viewOnly && !NOT_INPUT.has(msg.t)) return;
      if (channel.readyState === "open") channel.send(JSON.stringify(stamp(msg)));
    };
    const move = (msg: Extract<FromBrowser, { t: "m" | "r" }>) => {
      if (answer.viewOnly) return;
      if (moves.readyState === "open") moves.send(JSON.stringify(stamp(msg)));
      else send(msg);
    };
    let closed = false;
    const session: LiveSession = {
      hostName,
      pc,
      channel,
      clipboard,
      files,
      stream,
      width: answer.width,
      height: answer.height,
      viewOnly: answer.viewOnly,
      voice: answer.microphone ? audio.sender : null,
      send,
      move,
      close: () => {
        if (closed) return;
        closed = true;
        send({ t: "bye" });
        // Let the goodbye leave before the connection goes.
        setTimeout(() => pc.close(), 100);
        if (live === session) live = null;
      },
    };
    live = session;
    return { session };
  } catch {
    // WebRTC refused the offer or the answer.
    pc.close();
    return { error: "failed" };
  }
}

function setLowLatency(r: RTCRtpReceiver) {
  try {
    (r as RTCRtpReceiver & { jitterBufferTarget?: number }).jitterBufferTarget = 0;
  } catch {
    // Not every browser has it.
  }
}

/** Decode and display time of one shown frame, µs. */
export interface FrameTiming {
  decodeUs: number;
  presentUs: number;
}

/**
 * One frame's times from `requestVideoFrameCallback`: decoding took
 * `processingDuration`; from the last packet (`receiveTime`) to the screen
 * (`expectedDisplayTime`) the rest is waiting to be shown (jitter buffer,
 * compositor, the next refresh). `null` where the browser leaves these out.
 */
export function frameTiming(m: {
  receiveTime?: number;
  processingDuration?: number;
  expectedDisplayTime: number;
}): FrameTiming | null {
  if (m.receiveTime === undefined || m.processingDuration === undefined) return null;
  const decodeUs = m.processingDuration * 1e6;
  const presentUs = Math.max(0, (m.expectedDisplayTime - m.receiveTime) * 1e3 - decodeUs);
  return { decodeUs, presentUs };
}

/** The mean of frame timings; `null` for none. */
export function meanTiming(t: readonly FrameTiming[]): FrameTiming | null {
  if (t.length === 0) return null;
  const sum = t.reduce((a, b) => ({
    decodeUs: a.decodeUs + b.decodeUs,
    presentUs: a.presentUs + b.presentUs,
  }));
  return { decodeUs: sum.decodeUs / t.length, presentUs: sum.presentUs / t.length };
}

/** Counters from the last `getStats()`, to compute per-second values. */
export interface StatsSample {
  totalDecodeTime: number;
  framesDecoded: number;
  jitterBufferDelay: number;
  jitterBufferEmittedCount: number;
  packetsLost: number;
  packetsReceived: number;
  framesDropped: number;
  framesReceived: number;
}

type Report = Iterable<[string, Record<string, unknown>]> | Map<string, Record<string, unknown>>;

const num = (v: unknown) => (typeof v === "number" && Number.isFinite(v) ? v : 0);

/**
 * The overlay from the browser's WebRTC statistics and the host's share:
 * capture and encode come from the host, network is half the round trip,
 * decode and display from the frames shown (`frames`, measured with
 * `requestVideoFrameCallback`), else from the statistics (decode time, and
 * the jitter buffer for display).
 */
export function summarize(
  report: Report,
  previous: StatsSample | null,
  host: HostStats | null,
  frames: FrameTiming | null = null,
): { stats: SessionStats; sample: StatsSample } {
  let video: Record<string, unknown> | undefined;
  let rtt = 0;
  for (const [, s] of report instanceof Map ? report.entries() : report) {
    if (s.type === "inbound-rtp" && s.kind === "video") video = s;
    if (s.type === "candidate-pair" && (s.nominated || s.state === "succeeded")) {
      rtt = Math.max(rtt, num(s.currentRoundTripTime));
    }
  }
  const sample: StatsSample = {
    totalDecodeTime: num(video?.totalDecodeTime),
    framesDecoded: num(video?.framesDecoded),
    jitterBufferDelay: num(video?.jitterBufferDelay),
    jitterBufferEmittedCount: num(video?.jitterBufferEmittedCount),
    packetsLost: num(video?.packetsLost),
    packetsReceived: num(video?.packetsReceived),
    framesDropped: num(video?.framesDropped),
    framesReceived: num(video?.framesReceived),
  };
  const p = previous ?? {
    totalDecodeTime: 0,
    framesDecoded: 0,
    jitterBufferDelay: 0,
    jitterBufferEmittedCount: 0,
    packetsLost: 0,
    packetsReceived: 0,
    framesDropped: 0,
    framesReceived: 0,
  };
  const per = (a: number, b: number) => (b > 0 ? a / b : 0);
  const lost = sample.packetsLost - p.packetsLost;
  const received = sample.packetsReceived - p.packetsReceived;
  const stats: SessionStats = {
    stagesUs: {
      capture: host?.captureUs ?? 0,
      encode: host?.encodeUs ?? 0,
      network: (rtt * 1e6) / 2,
      decode:
        frames?.decodeUs ??
        per(sample.totalDecodeTime - p.totalDecodeTime, sample.framesDecoded - p.framesDecoded) *
          1e6,
      present:
        frames?.presentUs ??
        per(
          sample.jitterBufferDelay - p.jitterBufferDelay,
          sample.jitterBufferEmittedCount - p.jitterBufferEmittedCount,
        ) * 1e6,
    },
    // Unknown until the host's first report.
    codec: host?.codec ?? "–",
    fps: num(video?.framesPerSecond) || (host?.fps ?? 0),
    bitrateBps: host?.bitrateBps ?? 0,
    lossBeforeFec: per(Math.max(0, lost), Math.max(0, lost) + received),
    lossAfterFec: per(
      sample.framesDropped - p.framesDropped,
      sample.framesReceived - p.framesReceived,
    ),
    rttUs: rtt > 0 ? rtt * 1e6 : null,
    // WebRTC here has no FEC: packets lost → frames dropped.
    fec: false,
  };
  return { stats, sample };
}

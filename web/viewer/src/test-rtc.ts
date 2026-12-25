/**
 * Stand-ins for the browser's WebRTC objects (jsdom has none), recording
 * what the viewer does with them.
 */
import { vi } from "vitest";

export class FakeChannel extends EventTarget {
  readyState: RTCDataChannelState = "open";
  binaryType = "blob";
  init: RTCDataChannelInit | undefined;
  bufferedAmount = 0;
  bufferedAmountLowThreshold = 0;
  sent: Record<string, unknown>[] = [];
  /** Binary messages sent. */
  pieces: ArrayBuffer[] = [];
  send(data: string | ArrayBuffer) {
    if (typeof data !== "string") {
      this.pieces.push(data);
      return;
    }
    this.sent.push(JSON.parse(data) as Record<string, unknown>);
  }
  /** The channel goes. */
  close() {
    this.readyState = "closed";
    this.dispatchEvent(new Event("close"));
  }
  /** A message from the host. */
  receive(data: string | ArrayBuffer) {
    this.dispatchEvent(new MessageEvent("message", { data }));
  }
}

export class FakePeerConnection extends EventTarget {
  static last: FakePeerConnection | undefined;
  transceivers: [string, string | undefined][] = [];
  /** Data channels by label, in the order they were made. */
  channels = new Map<string, FakeChannel>();
  remote: RTCSessionDescriptionInit | undefined;
  /** Where the microphone goes in, and what went. */
  voice = { replaceTrack: vi.fn((_: object | null) => Promise.resolve()) };
  closed = false;
  /** The state new connections start in. */
  static initial: RTCPeerConnectionState = "connected";
  connectionState = FakePeerConnection.initial;
  ontrack: ((e: { receiver: object; track: object }) => void) | null = null;
  report = new Map<string, Record<string, unknown>>();

  constructor() {
    super();
    FakePeerConnection.last = this;
  }
  addTransceiver(kind: string, init?: RTCRtpTransceiverInit) {
    this.transceivers.push([kind, init?.direction]);
    return kind === "audio" ? { sender: this.voice } : {};
  }
  getReceivers() {
    return [{}, Object.freeze({})];
  }
  createDataChannel(label: string, init?: RTCDataChannelInit) {
    const c = new FakeChannel();
    c.init = init;
    this.channels.set(label, c);
    return c;
  }
  /** The reliable channel: everything but pointer moves. */
  get channel(): FakeChannel {
    return this.channels.get("fernsicht") ?? new FakeChannel();
  }
  /** Pointer moves: unordered, no retransmits. */
  get moves(): FakeChannel {
    return this.channels.get("moves") ?? new FakeChannel();
  }
  /** One of the channels for the clipboard and files. */
  lane(label: "clipboard" | "files"): FakeChannel {
    return this.channels.get(label) ?? new FakeChannel();
  }
  createOffer() {
    return Promise.resolve({ type: "offer" as const, sdp: "v=0 offer" });
  }
  setLocalDescription() {
    return Promise.resolve();
  }
  setRemoteDescription(d: RTCSessionDescriptionInit) {
    this.remote = d;
    // The host's tracks arrive.
    this.ontrack?.({ receiver: {}, track: { kind: "video" } });
    return Promise.resolve();
  }
  getStats() {
    return Promise.resolve(this.report);
  }
  close() {
    this.closed = true;
  }
  /** The connection drops. */
  drop() {
    this.setState("failed");
  }
  /** The connection's state changes. */
  setState(state: RTCPeerConnectionState) {
    this.connectionState = state;
    this.dispatchEvent(new Event("connectionstatechange"));
  }
}

class FakeMediaStream {
  tracks: object[] = [];
  addTrack(t: object) {
    this.tracks.push(t);
  }
}

type Reply = { status: number; body: unknown; json?: boolean };

/** Installs the fakes; `api` answers the viewer's requests by path. */
export function installFakes(api: (path: string, body: unknown) => Reply | "offline") {
  vi.stubGlobal("RTCPeerConnection", FakePeerConnection);
  vi.stubGlobal("MediaStream", FakeMediaStream);
  const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
    const body: unknown = init?.body ? JSON.parse(init.body as string) : undefined;
    const r = api(url, body);
    if (r === "offline") throw new TypeError("Failed to fetch");
    const json = r.json ?? true;
    return new Response(json ? JSON.stringify(r.body) : String(r.body), {
      status: r.status,
      headers: { "Content-Type": json ? "application/json" : "text/html" },
    });
  });
  vi.stubGlobal("fetch", fetchMock);
  return fetchMock;
}

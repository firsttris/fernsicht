/**
 * Shapes the client UI and the web viewer show. What the Rust side sends
 * has generated types (`web/client-ui/src/lib/bindings`,
 * `web/viewer/src/lib/bindings`); they must fit these, which the
 * typecheck tells.
 */

import type { Text } from "./strings";

export type SessionMode = "desktop" | "gaming";

export interface Device {
  id: string;
  name: string;
  online: boolean;
  os: string;
  /** GPU and best available encoder, e.g. "RX 7800 XT · AV1". */
  gpu: string;
  /**
   * Hosts in the LAN (desktop app): paired with this machine. Devices
   * from the account (demo, later the rendezvous server) leave it out.
   */
  paired?: boolean;
  /** Pairing is open on the host: it shows a PIN. */
  pairing?: boolean;
  /** Someone is connected to it. */
  busy?: boolean;
  /** Off or asleep, but Wake-on-LAN may bring it back. */
  wakeable?: boolean;
  /** Where it answered, e.g. "192.168.178.87:47800". */
  address?: string | null;
  /** Found through Tailscale only, not in this network. */
  remote?: boolean;
}

/** Mirrors `fernsicht_core::latency::Stage` (labels are texts of `strings.ts`), in pipeline order. */
export type Stage = "capture" | "encode" | "network" | "decode" | "present";

export const STAGES: { key: Stage; label: Text; color: string }[] = [
  { key: "capture", label: "Capture", color: "bg-stage-capture" },
  { key: "encode", label: "Encode", color: "bg-stage-encode" },
  { key: "network", label: "Netz", color: "bg-stage-network" },
  { key: "decode", label: "Decode", color: "bg-stage-decode" },
  { key: "present", label: "Anzeige", color: "bg-stage-present" },
];

/** Mirrors `fernsicht_render::overlay::StreamInfo` plus stage averages. */
export interface SessionStats {
  /** Average duration per stage, microseconds. */
  stagesUs: Record<Stage, number>;
  codec: string;
  fps: number;
  bitrateBps: number;
  /** Packet loss on the wire before FEC, 0–1. */
  lossBeforeFec: number;
  /** Frames lost after FEC, 0–1. */
  lossAfterFec: number;
  /** Glass-to-glass spread, where measured per frame (the app). */
  glassToGlassUs?: { avg: number; p95: number; max: number };
  /** Round trip to the host, µs, where known. */
  rttUs?: number | null;
  /** False where no FEC protects the stream (the web viewer): the loss row
   * then reads "packets → frames" without "FEC". */
  fec?: boolean;
}

export interface SessionInfo {
  deviceName: string;
  width: number;
  height: number;
  /** "P2P" or "Relay". */
  path: "P2P" | "Relay";
  encrypted: boolean;
}

/** The host's monitors, as the host reports them. */
export interface HostMonitors {
  /** Index of the one shown. */
  current: number;
  list: { name: string; width: number; height: number }[];
}

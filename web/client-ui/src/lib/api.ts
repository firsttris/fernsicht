/**
 * Data access for the client UI. In the desktop app (Tauri) it calls the
 * app's commands: hosts in the LAN, pairing, sessions in the native
 * window, the host on this machine. In a plain browser (development, the
 * demo) it serves demo data.
 */
import {
  demoDevices,
  demoStats,
  demoThisMachine,
  type Device,
  type HostMonitors,
  type SessionStats,
  language,
} from "@fernsicht/ui";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { type QueryClient, queryOptions } from "@tanstack/react-query";

import { type Text, t } from "../strings";
import type { CodecSetting } from "./bindings/CodecSetting";
import type { Device as AppDevice } from "./bindings/Device";
import type { Failure } from "./bindings/Failure";
import type { FailureCode } from "./bindings/FailureCode";
import type { PairingOpened } from "./bindings/PairingOpened";
import type { SessionState } from "./bindings/SessionState";
import type { Status } from "./bindings/Status";
import type { StreamSettings as AppStreamSettings } from "./bindings/StreamSettings";
import type { ThisMachine as AppMachine } from "./bindings/ThisMachine";

const delay = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** Whether the UI runs inside the desktop app. */
export const inApp = () => isTauri();

// What the app's commands answer and take, generated from the Rust types
// (apps/desktop/tests/bindings.rs).
export type { Failure } from "./bindings/Failure";
export type { FailureCode } from "./bindings/FailureCode";
export type { HostService } from "./bindings/HostService";
export type { SessionState } from "./bindings/SessionState";
/** The host running on this computer, as its control socket reports it. */
export type HostStatus = Status;
/** The video codec choice of the settings page. */
export type VideoCodec = CodecSetting;

export interface ThisMachine extends Partial<AppMachine> {
  /** Account id and code (demo; later the rendezvous server). */
  id?: string;
  code?: string;
}

export const devicesQuery = queryOptions({
  queryKey: ["devices"],
  queryFn: async (): Promise<Device[]> => {
    if (inApp()) return invoke<AppDevice[]>("devices");
    await delay(150);
    return demoDevices;
  },
  // Hosts come and go in the LAN.
  refetchInterval: () => (inApp() ? 5000 : false),
});

export const deviceQuery = (id: string) =>
  queryOptions({
    queryKey: ["devices", id],
    queryFn: async (): Promise<Device> => {
      await delay(50);
      return (
        demoDevices.find((d) => d.id === id) ?? {
          id,
          name: id.replace(/(\d{3})(?=\d)/g, "$1 "),
          online: true,
          os: "",
          gpu: "",
        }
      );
    },
  });

export const thisMachineQuery = queryOptions({
  queryKey: ["this-machine"],
  queryFn: async (): Promise<ThisMachine> =>
    inApp() ? invoke<AppMachine>("this_machine") : demoThisMachine,
  staleTime: () => (inApp() ? 0 : Infinity),
  refetchInterval: () => (inApp() ? 3000 : false),
});

/** The running session with its overlay, refreshed once per second. */
/** The session as the UI shows it: the app's `SessionState`, or the demo's
 * (whose overlay has no glass-to-glass of its own). */
export type Session = Omit<SessionState, "stats"> & {
  /** Mode and sound as the video window has them: its toolbar switches them, too. */
  stats?: (SessionStats & { monitors?: HostMonitors; gaming?: boolean; muted?: boolean }) | null;
};

export const sessionQuery = (deviceId: string) =>
  queryOptions({
    queryKey: ["session", deviceId],
    queryFn: async (): Promise<Session> =>
      inApp()
        ? invoke<SessionState>("session")
        : { active: true, away: false, deviceId, stats: demoStats(Date.now() / 1000) },
    refetchInterval: 1000,
  });

/** Shows the session a connect answered with, not the one before it that the
 * last poll left (its end would flash up). */
export async function showSession(client: QueryClient, deviceId: string, session: SessionState) {
  const { queryKey } = sessionQuery(deviceId);
  // An answer under way is from before.
  await client.cancelQueries({ queryKey });
  client.setQueryData(queryKey, session);
}

/** How sessions look (settings page); kept in this browser profile. The
 * mode (gaming or desktop) is chosen when connecting, as is ending another
 * device's session; the language is the UI's. */
export type StreamSettings = Omit<AppStreamSettings, "gaming" | "takeOver" | "language">;

export const DEFAULT_SETTINGS: StreamSettings = {
  width: 0,
  height: 0,
  fps: 0,
  bitrateMbit: 0,
  codec: "auto",
  smooth: false,
  microphone: false,
};
const SETTINGS_KEY = "fernsicht.settings";

export function loadSettings(): StreamSettings {
  try {
    const raw = localStorage.getItem(SETTINGS_KEY);
    return raw
      ? { ...DEFAULT_SETTINGS, ...(JSON.parse(raw) as Partial<StreamSettings>) }
      : DEFAULT_SETTINGS;
  } catch {
    return DEFAULT_SETTINGS;
  }
}

export function saveSettings(s: StreamSettings) {
  try {
    localStorage.setItem(SETTINGS_KEY, JSON.stringify(s));
  } catch {
    // Storage unavailable: the defaults stay.
  }
}

/** What the app can do (desktop app only). */
export const actions = {
  pair: (address: string, pin: string) => invoke<AppDevice>("pair", { address, pin }),
  connect: (id: string, gaming = false, takeOver = false) => {
    const settings: AppStreamSettings = {
      ...loadSettings(),
      gaming,
      takeOver,
      language: language(),
    };
    return invoke<SessionState>("connect", { id, settings });
  },
  /** Asks a paired host that is off or asleep to start (Wake-on-LAN). */
  wake: (id: string) => invoke<void>("wake", { id }),
  openReleases: () => invoke<void>("open_releases"),
  forget: (id: string) => invoke<void>("forget", { id }),
  disconnect: async () => {
    if (inApp()) await invoke("disconnect");
  },
  setMuted: async (muted: boolean) => {
    if (inApp()) await invoke("set_muted", { muted });
  },
  /** A key combination for the host (Linux key codes). */
  sendKeys: async (codes: number[]) => {
    if (inApp()) await invoke("send_keys", { codes });
  },
  /** Show the host's monitor `index`. */
  selectMonitor: async (index: number) => {
    if (inApp()) await invoke("select_monitor", { index });
  },
  setMode: async (gaming: boolean) => {
    if (inApp()) await invoke("set_mode", { gaming });
  },
  openPairing: () => invoke<PairingOpened>("open_pairing"),
  share: () => invoke<void>("share_this_machine"),
  setGpuBoost: (on: boolean) => invoke<void>("set_gpu_boost", { on }),
  /** Whether a device paired with this computer may only watch. */
  setViewOnly: (device: string, on: boolean) => invoke<void>("set_view_only", { device, on }),
  /** Removes a device paired with this computer's host (by its key); its
   * session ends. */
  unpairFromHost: (device: string) => invoke<void>("unpair_from_host", { device }),
  stopSharing: () => invoke<void>("stop_sharing"),
};

/** Each failure in the UI's words; `null`: the message says it best. */
const FAILURE_TEXT: Record<FailureCode, Text | null> = {
  "wrong-pin": "Falsche PIN.",
  "too-many-attempts": "Zu viele falsche PINs. Am Host die Kopplung neu öffnen.",
  "pairing-closed": "Am Host ist gerade keine Kopplung offen.",
  "not-paired": "Der Host kennt dieses Gerät nicht mehr. Bitte neu koppeln.",
  unavailable:
    "Der Host konnte die Sitzung nicht starten (kein Bild oder kein Video-Encoder). Sein Log sagt, warum.",
  busy: "Ein anderes Gerät ist gerade mit diesem Host verbunden. Übernimmst du, endet dessen Sitzung.",
  "no-answer": "Keine Antwort vom Host. Läuft er, und ist die Kopplung offen?",
  "host-silent": "Der Host antwortet nicht. Läuft er noch?",
  "gpu-lost": "Die Grafikkarte dieses Computers reagiert nicht mehr; die Sitzung wurde beendet.",
  "no-decoder":
    "Dieser Computer kann das Bild des Hosts nicht dekodieren. Es fehlt ein Grafiktreiber mit Hardware-Decoder (Vulkan Video, VAAPI oder NVDEC).",
  "ended-by-host": "Die Sitzung wurde am Host beendet.",
  "taken-over": "Ein anderes Gerät hat die Sitzung übernommen.",
  "host-stopped": "Der Host hat die Sitzung beendet und kam nicht zurück.",
  cancelled: "Abgebrochen.",
  "pkexec-missing": "Es fehlt pkexec (polkit), um als Administrator einzurichten.",
  other: null,
};

/**
 * Calls `f` with the names of files dropped on the app that did not go
 * anywhere; returns how to stop that.
 */
export function onFilesNotSent(f: (names: string[]) => void): () => void {
  if (!inApp()) return () => {};
  const listening = listen<string[]>("files-not-sent", (e) => f(e.payload));
  return () => void listening.then((stop) => stop());
}

/** Whether `e` is a failure the backend sent (a command's rejection). */
export function isFailure(e: unknown): e is Failure {
  if (typeof e !== "object" || e === null) return false;
  const { code, message } = e as Record<string, unknown>;
  return (
    typeof code === "string" && Object.hasOwn(FAILURE_TEXT, code) && typeof message === "string"
  );
}

/** A failure (or any other error) in the UI's words. */
export function errorText(e: unknown): string {
  if (isFailure(e)) {
    const text = FAILURE_TEXT[e.code];
    return text ? t(text) : e.message;
  }
  return e instanceof Error ? e.message : String(e);
}

/**
 * The UI inside the desktop app: data and actions come from the app's
 * commands (mocked here like the Rust backend answers).
 */
import type { Device } from "@fernsicht/ui";
import { act, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Failure, HostService, HostStatus, SessionState, ThisMachine } from "./lib/api";
import { renderApp } from "./test-utils";

const backend = vi.hoisted(() => ({
  devices: [] as Device[],
  thisMachine: { name: "bazzite", host: null } as ThisMachine,
  session: { active: false } as SessionState,
  fail: {} as Record<string, Failure>,
  calls: [] as [string, unknown][],
  listeners: {} as Record<string, (e: { payload: unknown }) => void>,
}));

vi.mock("@tauri-apps/api/app", () => ({ getVersion: async () => "0.1.9" }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (name: string, f: (e: { payload: unknown }) => void) => {
    backend.listeners[name] = f;
    return () => delete backend.listeners[name];
  },
}));
vi.mock("@tauri-apps/api/core", () => ({
  isTauri: () => true,
  invoke: async (cmd: string, args?: unknown) => {
    backend.calls.push([cmd, args]);
    if (backend.fail[cmd]) throw backend.fail[cmd];
    switch (cmd) {
      case "devices":
        // Fresh objects each time, as from the real backend.
        return structuredClone(backend.devices);
      case "this_machine":
        return backend.thisMachine;
      case "session":
        return backend.session;
      case "pair": {
        const { address } = args as { address: string };
        const d = backend.devices.find((d) => d.address?.startsWith(address));
        if (d) Object.assign(d, { paired: true, pairing: false });
        return d;
      }
      case "connect":
        backend.session = {
          active: true,
          away: false,
          deviceId: "k1",
          deviceName: "zentrale",
          stats: null,
        };
        return backend.session;
      case "forget":
        backend.devices = backend.devices.filter((d) => d.id !== (args as { id: string }).id);
        return null;
      case "wake":
      case "open_releases":
      case "set_muted":
      case "set_mode":
      case "send_keys":
      case "select_monitor":
        return null;
      case "set_gpu_boost":
        backend.thisMachine = {
          ...backend.thisMachine,
          host: host({ gpu_boost: (args as { on: boolean }).on }),
        };
        return null;
      case "share_this_machine":
        backend.thisMachine = {
          ...backend.thisMachine,
          host: host(),
          service: { ...service(), installed: true, active: true, version: "0.2.0" },
        };
        return null;
      case "unpair_from_host": {
        const { device } = args as { device: string };
        const h = backend.thisMachine.host!;
        backend.thisMachine = {
          ...backend.thisMachine,
          host: { ...h, paired: h.paired.filter((p) => p.key !== device) },
        };
        return null;
      }
      case "set_view_only": {
        const { device, on } = args as { device: string; on: boolean };
        const h = backend.thisMachine.host!;
        backend.thisMachine = {
          ...backend.thisMachine,
          host: {
            ...h,
            paired: h.paired.map((p) => (p.key === device ? { ...p, view_only: on } : p)),
          },
        };
        return null;
      }
      case "stop_sharing":
        backend.thisMachine = { ...backend.thisMachine, host: null, service: service() };
        return null;
      case "disconnect":
        backend.session = { ...backend.session, active: false };
        return null;
      case "open_pairing":
        return { pin: "482913", expires_in_s: 300 };
      default:
        throw new Error(`unexpected command ${cmd}`);
    }
  },
}));

const zentrale = (over: Partial<Device> = {}): Device => ({
  id: "k1",
  name: "zentrale",
  online: true,
  os: "Bazzite",
  gpu: "Radeon RX 7700 XT / 7800 XT · H.264",
  paired: true,
  pairing: false,
  busy: false,
  wakeable: false,
  address: "192.168.178.87:47800",
  ...over,
});

const service = (over: Partial<HostService> = {}): HostService => ({
  installed: false,
  active: false,
  version: null,
  bundled: "0.2.0",
  canInstall: true,
  ...over,
});

const host = (over: Partial<HostStatus> = {}): HostStatus => ({
  name: "bazzite",
  key: "aaaa",
  paired: [{ name: "zentrale", key: "bbbb", view_only: false, paired_at: 0 }],
  session: null,
  pairing: null,
  gpu_boost: true,
  tailnet: null,
  viewer: null,
  ...over,
});

beforeEach(() => {
  backend.devices = [];
  backend.thisMachine = { name: "bazzite", host: null };
  backend.session = { active: false, away: false };
  backend.fail = {};
  backend.calls = [];
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  localStorage.removeItem("fernsicht.updates");
});

const called = (cmd: string) => backend.calls.filter(([c]) => c === cmd);

describe("Desktop-App", () => {
  it("lists hosts in the LAN with address, OS and GPU", async () => {
    backend.devices = [
      zentrale(),
      zentrale({ id: "k2", name: "buero", online: false, address: "192.168.178.50:47800" }),
    ];
    await renderApp("/devices");
    const card = (await screen.findByText("zentrale")).closest("article")!;
    expect(within(card).getByText("192.168.178.87")).toBeInTheDocument();
    expect(within(card).getByText("Radeon RX 7700 XT / 7800 XT · H.264")).toBeInTheDocument();
    expect(within(card).getByRole("button", { name: "Desktop" })).toBeEnabled();
    const buero = screen.getByText("buero").closest("article")!;
    expect(within(buero).getByRole("button", { name: "Desktop" })).toBeDisabled();
    expect(within(card).queryByText("Über Tailscale")).not.toBeInTheDocument();
    // No account-id connect without the rendezvous server.
    expect(screen.queryByRole("button", { name: "Verbinden" })).not.toBeInTheDocument();
  });

  it("says which dropped files did not go", async () => {
    const { user } = await renderApp("/devices");
    await waitFor(() => expect(backend.listeners["files-not-sent"]).toBeDefined());
    act(() => backend.listeners["files-not-sent"]!({ payload: ["a.pdf", "Ordner"] }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Nicht gesendet: a.pdf, Ordner.");
    await user.click(screen.getByRole("button", { name: "Meldung schließen" }));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("finds devices by address", async () => {
    backend.devices = [
      zentrale(),
      zentrale({ id: "k2", name: "buero", address: "192.168.178.50:47800" }),
    ];
    const { user } = await renderApp("/devices");
    await screen.findByText("buero");
    await user.type(screen.getByPlaceholderText("Name oder Adresse suchen …"), "178.50");
    expect(
      screen.getAllByRole("article").map((a) => within(a).getByRole("heading").textContent),
    ).toEqual(["buero"]);
  });

  it("says when a host is reached through Tailscale", async () => {
    backend.devices = [zentrale({ address: "100.101.102.103:47800", remote: true })];
    await renderApp("/devices");
    const card = (await screen.findByText("zentrale")).closest("article")!;
    expect(within(card).getByText("Über Tailscale")).toBeInTheDocument();
  });

  it("says when no host answers", async () => {
    await renderApp("/devices");
    expect(await screen.findByText(/Kein Fernsicht-Host im Netzwerk gefunden/)).toBeInTheDocument();
  });

  it("pairs with a host using its PIN", async () => {
    backend.devices = [zentrale({ paired: false, pairing: true })];
    const { user } = await renderApp("/devices");
    const card = (await screen.findByText("zentrale")).closest("article")!;
    expect(within(card).getByText("Nicht gekoppelt")).toBeInTheDocument();
    expect(within(card).getByText("Kopplung offen")).toBeInTheDocument();
    await user.click(within(card).getByRole("button", { name: "Koppeln" }));
    const dialog = screen.getByRole("dialog", { name: "Gerät koppeln" });
    expect(within(dialog).getByLabelText("Host")).toHaveValue("192.168.178.87:47800");
    const submit = within(dialog).getByRole("button", { name: "Koppeln" });
    expect(submit).toBeDisabled();
    await user.type(within(dialog).getByLabelText("PIN"), "48a29 13");
    expect(within(dialog).getByLabelText("PIN")).toHaveValue("482913");
    await user.click(submit);
    await waitFor(() =>
      expect(called("pair")).toEqual([
        ["pair", { address: "192.168.178.87:47800", pin: "482913" }],
      ]),
    );
    // Paired now: the card offers a session.
    expect(await within(card).findByRole("button", { name: "Desktop" })).toBeInTheDocument();
  });

  it("explains a wrong PIN", async () => {
    backend.fail.pair = { code: "wrong-pin", message: "wrong PIN" };
    const { user } = await renderApp("/devices");
    await screen.findByText(/Kein Fernsicht-Host/);
    await user.click(screen.getByRole("button", { name: "Gerät hinzufügen" }));
    const dialog = screen.getByRole("dialog", { name: "Gerät koppeln" });
    await user.type(within(dialog).getByLabelText("Host"), "192.168.178.87");
    await user.type(within(dialog).getByLabelText("PIN"), "000000");
    await user.click(within(dialog).getByRole("button", { name: "Koppeln" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Falsche PIN.");
    await user.click(within(dialog).getByRole("button", { name: "Abbrechen" }));
  });

  it("starts a session in the native window and ends it", async () => {
    backend.devices = [zentrale()];
    const { router, user } = await renderApp("/devices");
    const card = (await screen.findByText("zentrale")).closest("article")!;
    await user.click(within(card).getByRole("button", { name: "Gaming" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/session/k1"));
    expect(router.state.location.search).toEqual({ mode: "gaming" });
    expect(called("connect")).toEqual([
      [
        "connect",
        {
          id: "k1",
          settings: {
            width: 0,
            height: 0,
            fps: 0,
            bitrateMbit: 0,
            codec: "auto",
            smooth: false,
            microphone: false,
            gaming: true,
            takeOver: false,
            language: "de",
          },
        },
      ],
    ]);
    expect(await screen.findByText(/läuft in einem eigenen Fenster/)).toBeInTheDocument();
    // The session's controls reach the client.
    await user.click(screen.getByRole("button", { name: "Stummschalten" }));
    expect(called("set_muted")).toEqual([["set_muted", { muted: true }]]);
    await user.click(screen.getByRole("button", { name: "Desktop" }));
    expect(called("set_mode")).toEqual([["set_mode", { gaming: false }]]);
    await user.click(screen.getByRole("button", { name: "Tasten senden" }));
    await user.click(screen.getByRole("menuitem", { name: "Super+W" }));
    expect(called("send_keys")).toEqual([["send_keys", { codes: [125, 17] }]]);
    await user.click(screen.getByRole("button", { name: "Trennen" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/devices"));
    expect(called("disconnect")).toHaveLength(1);
  });

  it("does not show the last session's end when the next one starts", async () => {
    backend.devices = [zentrale()];
    const { router, user } = await renderApp("/devices");
    const start = async () => {
      const card = (await screen.findByText("zentrale")).closest("article")!;
      await user.click(within(card).getByRole("button", { name: "Desktop" }));
      await waitFor(() => expect(router.state.location.pathname).toBe("/session/k1"));
    };
    await start();
    backend.session = { ...backend.session, active: false };
    await user.click(
      await screen.findByRole("button", { name: "Zurück zu den Geräten" }, { timeout: 3000 }),
    );
    // Everything the page shows from now on.
    const seen: string[] = [];
    const observer = new MutationObserver(() => seen.push(document.body.textContent ?? ""));
    observer.observe(document.body, { childList: true, subtree: true, characterData: true });
    await start();
    expect(await screen.findByText(/läuft in einem eigenen Fenster/)).toBeInTheDocument();
    observer.disconnect();
    expect(seen.filter((text) => text.includes("beendet"))).toEqual([]);
  });

  it("asks before it ends another device's session", async () => {
    backend.session = {
      active: false,
      away: false,
      deviceId: "k1",
      deviceName: "zentrale",
      error: { code: "busy", message: "another device is using the host" },
    };
    const { router, user } = await renderApp("/session/k1?mode=gaming");
    expect(
      await screen.findByRole("heading", { name: "zentrale ist in Benutzung" }),
    ).toBeInTheDocument();
    expect(screen.getByRole("alert")).toHaveTextContent("endet dessen Sitzung");
    expect(called("connect")).toEqual([]);
    await user.click(screen.getByRole("button", { name: "Übernehmen" }));
    expect(await screen.findByText(/läuft in einem eigenen Fenster/)).toBeInTheDocument();
    expect(called("connect")).toMatchObject([
      ["connect", { id: "k1", settings: { gaming: true, takeOver: true } }],
    ]);
    expect(router.state.location.pathname).toBe("/session/k1");
  });

  it("forgets a paired device after asking", async () => {
    backend.devices = [zentrale()];
    const { user } = await renderApp("/devices");
    const card = (await screen.findByText("zentrale")).closest("article")!;
    await user.click(within(card).getByRole("button", { name: "Mehr zu zentrale" }));
    await user.click(within(card).getByRole("menuitem", { name: "Gerät vergessen" }));
    expect(within(card).getByText("zentrale vergessen?")).toBeInTheDocument();
    await user.click(within(card).getByRole("button", { name: "Nein" }));
    expect(called("forget")).toEqual([]);
    await user.click(within(card).getByRole("button", { name: "Mehr zu zentrale" }));
    await user.click(within(card).getByRole("menuitem", { name: "Gerät vergessen" }));
    await user.click(within(card).getByRole("button", { name: "Vergessen" }));
    expect(called("forget")).toEqual([["forget", { id: "k1" }]]);
    expect(await screen.findByText(/Kein Fernsicht-Host im Netzwerk gefunden/)).toBeInTheDocument();
  });

  it("lets a paired device only watch", async () => {
    backend.thisMachine = { name: "bazzite", host: host(), service: service() };
    const { user } = await renderApp("/settings?tab=host");
    const box = await screen.findByRole("switch", { name: "zentrale darf nur zusehen" });
    expect(box).not.toBeChecked();
    await user.click(box);
    expect(called("set_view_only")).toEqual([["set_view_only", { device: "bbbb", on: true }]]);
    await waitFor(() => expect(box).toBeChecked());
  });

  it("wakes a paired computer that is off", async () => {
    backend.devices = [zentrale({ online: false, wakeable: true })];
    const { user } = await renderApp("/devices");
    await user.click(await screen.findByRole("button", { name: "Aufwecken" }));
    expect(called("wake")).toEqual([["wake", { id: "k1" }]]);
    expect(await screen.findByText(/Weckruf gesendet/)).toBeInTheDocument();
  });

  it("does not offer to wake one whose network card is unknown", async () => {
    backend.devices = [zentrale({ online: false })];
    await renderApp("/devices");
    await screen.findByText("zentrale");
    expect(screen.queryByRole("button", { name: "Aufwecken" })).not.toBeInTheDocument();
  });

  it("asks GitHub for a new version only when told to", async () => {
    const github = vi.fn(async () => Response.json({ tag_name: "v0.1.10" }));
    vi.stubGlobal("fetch", github);
    const { user } = await renderApp("/settings?tab=app");
    expect(await screen.findByText("Diese Version: 0.1.9")).toBeInTheDocument();
    expect(github).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Nach neuer Version suchen" }));
    expect(await screen.findByText("Version 0.1.10 ist da.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Zum Download" }));
    expect(called("open_releases")).toHaveLength(1);
  });

  it("looks for a new version at the start once that is switched on", async () => {
    localStorage.setItem("fernsicht.updates", "auto");
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => Response.json({ tag_name: "v0.2.0" })),
    );
    await renderApp("/devices");
    expect(await screen.findByText("Version 0.2.0 ist da.")).toBeInTheDocument();
  });

  it("says when GitHub does not answer", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response("", { status: 403 })),
    );
    const { user } = await renderApp("/settings?tab=app");
    await user.click(await screen.findByRole("button", { name: "Nach neuer Version suchen" }));
    expect(await screen.findByText("GitHub antwortet nicht.")).toBeInTheDocument();
  });

  it("uses the settings for new sessions", async () => {
    backend.devices = [zentrale()];
    const { user } = await renderApp("/settings");
    await user.click(await screen.findByRole("radio", { name: "1080p" }));
    await user.click(screen.getByRole("radio", { name: "120 fps" }));
    await user.click(screen.getByRole("radio", { name: "20" }));
    await user.click(screen.getByRole("radio", { name: "HEVC" }));
    await user.click(screen.getByRole("radio", { name: "Flüssig" }));
    await user.click(screen.getByRole("switch", { name: "Mikrofon" }));
    await user.click(screen.getByRole("link", { name: "Geräte" }));
    const card = (await screen.findByText("zentrale")).closest("article")!;
    await user.click(within(card).getByRole("button", { name: "Desktop" }));
    await waitFor(() =>
      expect(called("connect")).toEqual([
        [
          "connect",
          {
            id: "k1",
            settings: {
              width: 1920,
              height: 1080,
              fps: 120,
              bitrateMbit: 20,
              codec: "hevc",
              smooth: true,
              microphone: true,
              gaming: false,
              takeOver: false,
              language: "de",
            },
          },
        ],
      ]),
    );
    localStorage.clear();
  });

  it("shows why a connection failed", async () => {
    backend.devices = [zentrale()];
    backend.fail.connect = {
      code: "other",
      message: "starting fernsicht-client: No such file or directory",
    };
    const { user } = await renderApp("/devices");
    const card = (await screen.findByText("zentrale")).closest("article")!;
    await user.click(within(card).getByRole("button", { name: "Desktop" }));
    expect(await within(card).findByRole("alert")).toHaveTextContent("No such file");
  });

  it("shows the overlay and an ended session with its reason", async () => {
    backend.session = {
      active: true,
      away: false,
      deviceId: "k1",
      deviceName: "zentrale",
      stats: {
        glassToGlassUs: { avg: 8_000, p95: 9_000, max: 12_000 },
        stagesUs: { capture: 400, encode: 2_000, network: 1_500, decode: 900, present: 3_000 },
        codec: "H.264",
        fps: 60,
        bitrateBps: 35_000_000,
        lossBeforeFec: 0,
        lossAfterFec: 0,
        rttUs: null,
        gaming: true,
        muted: true,
      },
    };
    const { router, user } = await renderApp("/session/k1?mode=desktop");
    expect(await screen.findByRole("region", { name: "Latenz" })).toBeInTheDocument();
    // Switched in the video window's toolbar.
    await waitFor(() => expect(router.state.location.search).toEqual({ mode: "gaming" }));
    expect(screen.getByRole("button", { name: "Stummschalten" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    expect(screen.getByText("H.264")).toBeInTheDocument();
    backend.session = { ...backend.session, away: true };
    expect(await screen.findByRole("status", {}, { timeout: 3000 })).toHaveTextContent(
      "Verbindung zu „zentrale“ unterbrochen",
    );
    backend.session = {
      active: false,
      away: false,
      deviceId: "k1",
      deviceName: "zentrale",
      error: {
        code: "not-paired",
        message: "192.168.178.87:47800: this device is not paired with the host (…)",
      },
    };
    expect(
      await screen.findByRole(
        "heading",
        { name: "Sitzung mit zentrale beendet" },
        { timeout: 3000 },
      ),
    ).toBeInTheDocument();
    expect(screen.getByRole("alert")).toHaveTextContent("Bitte neu koppeln");
    await user.click(screen.getByRole("button", { name: "Zurück zu den Geräten" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/devices"));
  });

  it("shows its version in the navigation", async () => {
    await renderApp("/devices");
    expect(await screen.findByText("Version 0.1.9")).toBeInTheDocument();
  });

  it("offers a sleeping computer only the way to wake it", async () => {
    backend.devices = [zentrale({ online: false, wakeable: true })];
    await renderApp("/devices");
    await screen.findByRole("button", { name: "Aufwecken" });
    expect(screen.queryByRole("button", { name: "Desktop" })).not.toBeInTheDocument();
  });

  it("shows this computer without a host", async () => {
    await renderApp("/devices");
    expect(await screen.findByText("bazzite")).toBeInTheDocument();
    expect(screen.getByText(/Kein Host aktiv/)).toBeInTheDocument();
  });

  it("opens pairing on this computer's host and shows the PIN", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    backend.thisMachine = { name: "zentrale", host: host() };
    const { user } = await renderApp("/devices");
    expect(await screen.findByText(/Host aktiv · 1 Gerät gekoppelt/)).toBeInTheDocument();
    backend.thisMachine = { name: "zentrale", host: host({ pairing: 300 }) };
    await user.click(screen.getByRole("button", { name: "Gerät koppeln" }));
    expect(await screen.findByText("482 913")).toBeInTheDocument();
    expect(screen.getByText("gilt noch 5:00")).toBeInTheDocument();
    await act(() => vi.advanceTimersByTimeAsync(61_000));
    expect(screen.getByText("gilt noch 3:59")).toBeInTheDocument();
    // Still there after a look at the settings.
    await user.click(screen.getByRole("link", { name: "Einstellungen" }));
    await screen.findByRole("heading", { level: 1, name: "Einstellungen" });
    await user.click(screen.getByRole("link", { name: "Geräte" }));
    expect(await screen.findByText("482 913")).toBeInTheDocument();
    expect(screen.queryByText(/ist jetzt gekoppelt/)).not.toBeInTheDocument();
    // Paired: the host closed pairing, the PIN goes away.
    backend.thisMachine = {
      name: "zentrale",
      host: host({
        paired: [...host().paired, { name: "sofa", key: "cccc", view_only: false, paired_at: 0 }],
        session: {
          client: "sofa",
          address: "192.168.178.20:5000",
          width: 1920,
          height: 1080,
          fps: 60,
          encrypted: true,
          since: 0,
        },
      }),
    };
    expect(
      await screen.findByText(/2 Geräte gekoppelt · verbunden mit sofa/, undefined, {
        timeout: 5000,
      }),
    ).toBeInTheDocument();
    expect(screen.queryByText("482 913")).not.toBeInTheDocument();
    expect(screen.getByText("„sofa“ ist jetzt gekoppelt.")).toBeInTheDocument();
  });

  it("shares this computer from the AppImage and stops sharing", async () => {
    backend.thisMachine = { name: "zentrale", host: null, service: service() };
    const { user } = await renderApp("/devices");
    expect(
      await screen.findByText(/fragt einmal nach dem Administrator-Passwort/),
    ).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Diesen Rechner freigeben" }));
    expect(called("share_this_machine")).toHaveLength(1);
    expect(await screen.findByText(/Host aktiv/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Host aktualisieren/ })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Freigabe beenden" }));
    await user.click(screen.getByRole("button", { name: "Nein" }));
    expect(called("stop_sharing")).toHaveLength(0);
    await user.click(screen.getByRole("button", { name: "Freigabe beenden" }));
    await user.click(screen.getByRole("button", { name: "Beenden" }));
    expect(called("stop_sharing")).toHaveLength(1);
    expect(
      await screen.findByRole("button", { name: "Diesen Rechner freigeben" }),
    ).toBeInTheDocument();
  });

  it("offers no sharing where there is no host for the system", async () => {
    backend.thisMachine = { name: "windows-pc", host: null, service: null };
    renderApp("/devices");
    expect(await screen.findByText(/geht nur unter Linux/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /freigeben/ })).toBeNull();
    expect(screen.queryByText(/Kein Host aktiv/)).toBeNull();
  });

  it("offers an update when the AppImage carries a newer host", async () => {
    backend.thisMachine = {
      name: "zentrale",
      host: host(),
      service: service({ installed: true, active: true, version: "0.1.0" }),
    };
    const { user } = await renderApp("/devices");
    await user.click(await screen.findByRole("button", { name: "Host aktualisieren auf 0.2.0" }));
    expect(called("share_this_machine")).toHaveLength(1);
  });

  it("says when sharing is set up but the host does not run", async () => {
    backend.thisMachine = {
      name: "zentrale",
      host: null,
      service: service({ installed: true, version: "0.2.0" }),
    };
    await renderApp("/devices");
    expect(await screen.findByText(/journalctl -u fernsicht-host-agent/)).toBeInTheDocument();
  });

  it("says the password prompt was cancelled", async () => {
    backend.thisMachine = { name: "zentrale", host: null, service: service() };
    backend.fail.share_this_machine = { code: "cancelled", message: "cancelled" };
    const { user } = await renderApp("/devices");
    await user.click(await screen.findByRole("button", { name: "Diesen Rechner freigeben" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Abgebrochen.");
  });

  it("switches the host's GPU boost in the settings", async () => {
    backend.thisMachine = { name: "zentrale", host: host({ gpu_boost: true }) };
    const { user } = await renderApp("/settings?tab=host");
    const box = await screen.findByRole("switch", { name: "Hochtakten" });
    expect(box).toBeChecked();
    await user.click(box);
    expect(called("set_gpu_boost")).toEqual([["set_gpu_boost", { on: false }]]);
    await waitFor(() =>
      expect(screen.getByRole("switch", { name: "Hochtakten" })).not.toBeChecked(),
    );
  });

  it("removes a device paired with this computer", async () => {
    backend.thisMachine = { name: "zentrale", host: host() };
    const { user } = await renderApp("/settings?tab=host");
    await user.click(await screen.findByRole("button", { name: "zentrale entfernen" }));
    expect(called("unpair_from_host")).toEqual([]);
    await user.click(screen.getByRole("button", { name: "Entfernen" }));
    expect(called("unpair_from_host")).toEqual([["unpair_from_host", { device: "bbbb" }]]);
    expect(await screen.findByText("Noch keine.")).toBeInTheDocument();
  });

  it("shows no host settings without a host", async () => {
    await renderApp("/settings");
    await screen.findByRole("radio", { name: "Wie der Host" });
    expect(screen.queryByRole("tab", { name: "Dieser Rechner" })).not.toBeInTheDocument();
  });

  it("explains a failed pairing request on this computer", async () => {
    backend.thisMachine = { name: "zentrale", host: host() };
    backend.fail.open_pairing = {
      code: "other",
      message: "not allowed: only root and the desktop's user",
    };
    const { user } = await renderApp("/devices");
    await user.click(await screen.findByRole("button", { name: "Gerät koppeln" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("not allowed");
  });
});

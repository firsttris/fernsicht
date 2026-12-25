/**
 * The viewer served by a host: PIN, a live WebRTC session (with fakes for
 * the browser's WebRTC objects), input to the host, the host's pointer.
 */
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { loadRemembered, prove, saveRemembered } from "../lib/browser";
import { currentSession } from "../lib/host";
import { FakePeerConnection, installFakes } from "../test-rtc";
import { renderViewer } from "../test-utils";
import { toggleKeyboard } from "./text-input";

let pinOk = true;
let pairing = true;
let busy = false;
let refusal: string | null = null;
let viewOnly = false;
let offline = false;
let api: ReturnType<typeof installFakes>;

beforeEach(() => {
  pinOk = true;
  pairing = true;
  busy = false;
  refusal = null;
  viewOnly = false;
  offline = false;
  api = installFakes((path) => {
    if (offline) return "offline";
    if (path === "/api/info") return { status: 200, body: { name: "zentrale", pairing, busy } };
    if (path === "/api/challenge") return { status: 200, body: { challenge: "c1" } };
    if (refusal) return { status: 403, body: { error: refusal } };
    return pinOk
      ? {
          status: 200,
          body: {
            answer: { type: "answer", sdp: "v=0" },
            width: 1920,
            height: 1080,
            fps: 60,
            viewOnly,
          },
        }
      : { status: 403, body: { error: "wrong-pin" } };
  });
});

afterEach(() => {
  currentSession()?.close();
  FakePeerConnection.initial = "connected";
  localStorage.clear();
  vi.unstubAllGlobals();
});

async function connected(mode: "desktop" | "gaming" = "desktop") {
  const view = await renderViewer("/");
  await screen.findByRole("heading", { name: "Mit zentrale verbinden" });
  if (mode === "gaming") await view.user.click(screen.getByRole("radio", { name: /Gaming/ }));
  await view.user.type(screen.getByLabelText("PIN"), "482913");
  await view.user.click(screen.getByRole("button", { name: "Verbinden" }));
  await waitFor(() => expect(view.router.state.location.pathname).toBe("/session/host"));
  const pc = FakePeerConnection.last!;
  return { ...view, pc, screenEl: await screen.findByTestId("remote-screen") };
}

function cursorPosition(x: number, y: number): ArrayBuffer {
  const b = new ArrayBuffer(28);
  const v = new DataView(b);
  v.setUint8(0, 0xf5);
  v.setUint8(1, 1);
  v.setUint8(2, 8);
  v.setUint8(3, 1);
  v.setUint32(8, 1, true);
  v.setInt32(12, x, true);
  v.setInt32(16, y, true);
  v.setUint16(20, 1920, true);
  v.setUint16(22, 1080, true);
  return b;
}

function cursorShape(): ArrayBuffer {
  const b = new ArrayBuffer(20 + 16 * 16 * 4);
  const v = new DataView(b);
  v.setUint8(0, 0xf5);
  v.setUint8(1, 1);
  v.setUint8(2, 9);
  v.setUint32(8, 1, true);
  v.setUint16(12, 16, true);
  v.setUint16(14, 16, true);
  return b;
}

describe("Web-Viewer am Host", () => {
  it("says that the host is in use, and takes over only then", async () => {
    busy = true;
    const { user, router } = await renderViewer("/");
    expect(await screen.findByRole("status")).toHaveTextContent("endet die laufende Sitzung");
    await user.type(screen.getByLabelText("PIN"), "482913");
    await user.click(screen.getByRole("button", { name: "Übernehmen" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/session/host"));
    const post = api.mock.calls.find(([path]) => path === "/api/connect")!;
    expect(JSON.parse(post[1]!.body as string)).toMatchObject({ pin: "482913", takeOver: true });
  });

  it("keeps the host's form, and what was typed, while the host does not answer", async () => {
    const { user } = await renderViewer("/");
    await user.type(await screen.findByLabelText("PIN"), "482");
    offline = true;
    expect(await screen.findByRole("status", {}, { timeout: 5000 })).toHaveTextContent(
      "zentrale antwortet gerade nicht",
    );
    expect(screen.getByLabelText("PIN")).toHaveValue("482");
    offline = false;
    await waitFor(() => expect(screen.queryByRole("status")).not.toBeInTheDocument(), {
      timeout: 5000,
    });
  }, 15_000);

  it("waits for a host that does not answer at first instead of the demo", async () => {
    offline = true;
    await renderViewer("/", "status");
    expect(screen.getByRole("heading", { name: "Der Host antwortet nicht." })).toBeVisible();
    expect(screen.queryByLabelText("Geräte-ID")).not.toBeInTheDocument();
    offline = false;
    expect(await screen.findByLabelText("PIN", {}, { timeout: 5000 })).toBeVisible();
  }, 10_000);

  it("is remembered if the user wants, and needs no PIN then", async () => {
    const { user } = await renderViewer("/");
    await user.click(await screen.findByRole("checkbox", { name: "Diesen Browser merken" }));
    await user.type(screen.getByLabelText("PIN"), "482913");
    await user.click(screen.getByRole("button", { name: "Verbinden" }));
    await screen.findByTestId("remote-screen");
    const { channel } = FakePeerConnection.last!;
    expect(channel.sent).toContainEqual({ t: "remember", name: expect.any(String) });
    const secret = "07".repeat(32);
    act(() => channel.receive(JSON.stringify({ type: "remembered", id: "web-1", secret })));
    await user.click(screen.getByRole("button", { name: "Trennen" }));

    // Back on the page: no PIN asked, a proof sent.
    expect(await screen.findByText(/kennt diesen Browser/)).toBeVisible();
    expect(screen.queryByLabelText("PIN")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Verbinden" }));
    await screen.findByTestId("remote-screen");
    const post = api.mock.calls.filter(([path]) => path === "/api/connect")[1]!;
    const body = JSON.parse(post[1]!.body as string) as Record<string, unknown>;
    expect(body).toMatchObject({
      browser: prove({ id: "web-1", secret }, "c1", false, "v=0 offer"),
    });
    expect(JSON.stringify(body)).not.toContain(secret);
  });

  it("sends no input when the host lets it only watch", async () => {
    viewOnly = true;
    const { pc, screenEl, user } = await connected("gaming");
    expect(screen.getByText("Nur ansehen")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Gaming" })).not.toBeInTheDocument();
    fireEvent.pointerMove(screenEl, { clientX: 5, clientY: 5 });
    fireEvent.pointerDown(screenEl, { button: 0 });
    fireEvent.wheel(screenEl, { deltaY: 100 });
    await user.keyboard("a");
    const inputs = pc.channel.sent.filter((m) => !["keyframe", "monitor"].includes(m.t as string));
    expect(inputs).toEqual([]);
    await user.click(screen.getByRole("button", { name: "Trennen" }));
    expect(pc.channel.sent).toContainEqual({ t: "bye" });
  });

  it("asks for a PIN again once the host forgot the browser", async () => {
    saveRemembered({ id: "web-1", secret: "07".repeat(32) });
    refusal = "unknown-browser";
    const { user } = await renderViewer("/");
    await user.click(await screen.findByRole("button", { name: "Verbinden" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("kennt diesen Browser nicht mehr");
    expect(screen.getByLabelText("PIN")).toBeVisible();
    expect(loadRemembered()).toBeNull();
  });

  it("forgets the host's secret when asked to", async () => {
    saveRemembered({ id: "web-1", secret: "07".repeat(32) });
    const { user } = await renderViewer("/");
    await user.click(await screen.findByRole("button", { name: "Browser vergessen" }));
    expect(screen.getByLabelText("PIN")).toBeVisible();
    expect(loadRemembered()).toBeNull();
  });

  it("asks for the host's PIN", async () => {
    const { user } = await renderViewer("/");
    expect(await screen.findByRole("heading", { name: "Mit zentrale verbinden" })).toBeVisible();
    expect(screen.queryByLabelText("Geräte-ID")).not.toBeInTheDocument();
    const submit = screen.getByRole("button", { name: "Verbinden" });
    await user.type(screen.getByLabelText("PIN"), "48a29-13x9");
    expect(screen.getByLabelText("PIN")).toHaveValue("482913");
    expect(submit).toBeEnabled();
    await user.clear(screen.getByLabelText("PIN"));
    await user.type(screen.getByLabelText("PIN"), "123{Enter}");
    expect(submit).toBeDisabled();
  });

  it("says when the host shows no PIN yet", async () => {
    pairing = false;
    await renderViewer("/");
    expect(await screen.findByText(/keine Kopplung offen/)).toBeVisible();
  });

  it("leads to the same page over HTTPS", async () => {
    Object.defineProperty(window, "isSecureContext", { configurable: true, value: false });
    try {
      const { user } = await renderViewer("/");
      await user.click(await screen.findByText("Systemtasten und Spielmaus freischalten"));
      const link = screen.getByRole("link", { name: "Diese Seite über HTTPS öffnen" });
      expect(link).toHaveAttribute("href", window.location.href.replace("http:", "https:"));
    } finally {
      Reflect.deleteProperty(window, "isSecureContext");
    }
  });

  it("offers full screen only where the browser has it", async () => {
    await connected();
    // jsdom, like the iPhone's Safari, has no full screen for pages.
    expect(screen.queryByRole("button", { name: "Vollbild" })).not.toBeInTheDocument();
  });

  it("says when the PIN is wrong", async () => {
    pinOk = false;
    const { user, router } = await renderViewer("/");
    await user.type(await screen.findByLabelText("PIN"), "000000");
    await user.click(screen.getByRole("button", { name: "Verbinden" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Falsche PIN.");
    expect(screen.getByLabelText("PIN")).toHaveValue("");
    expect(router.state.location.pathname).toBe("/");
  });

  it("shows the host's screen, overlay and pointer", async () => {
    const { pc } = await connected();
    expect(screen.getByLabelText("Bildschirm von zentrale")).toBeInTheDocument();
    pc.report.set("in", {
      type: "inbound-rtp",
      kind: "video",
      totalDecodeTime: 0.12,
      framesDecoded: 60,
      framesPerSecond: 60,
    });
    act(() =>
      pc.channel.receive(
        JSON.stringify({
          type: "stats",
          captureUs: 300,
          encodeUs: 4000,
          fps: 60,
          bitrateBps: 3e7,
          width: 1920,
          height: 1080,
          codec: "H.264",
        }),
      ),
    );
    act(() => pc.channel.receive("not json"));
    expect(await screen.findByRole("region", { name: "Latenz" }, { timeout: 3000 })).toBeVisible();
    expect(screen.getByText("H.264")).toBeInTheDocument();
    act(() => {
      pc.channel.receive(cursorShape());
      pc.channel.receive(cursorPosition(960, 540));
    });
  });

  it("ends a session whose HEVC never shows, and asks for no more of it", async () => {
    const { pc } = await connected();
    const video = { type: "inbound-rtp", kind: "video", framesReceived: 200, framesDecoded: 0 };
    pc.report.set("in", video);
    const stats = { captureUs: 1, encodeUs: 1, fps: 60, bitrateBps: 1, width: 1, height: 1 };
    act(() => pc.channel.receive(JSON.stringify({ type: "stats", ...stats, codec: "HEVC" })));
    expect(
      await screen.findByRole("heading", { name: /zeigt HEVC nicht an/ }, { timeout: 3000 }),
    ).toBeVisible();
    await waitFor(() => expect(pc.closed).toBe(true));
    expect(localStorage.getItem("fernsicht.no-hevc")).toBe("1");
    localStorage.removeItem("fernsicht.no-hevc");
  });

  it("sends mouse and keyboard to the host", async () => {
    const { pc, screenEl } = await connected();
    const sent = () => pc.channel.sent;
    const capture = vi.fn();
    Object.assign(screenEl, { setPointerCapture: capture });
    fireEvent.pointerMove(screenEl, { clientX: 0, clientY: 0 });
    // Moves go unordered, without retransmits.
    expect(pc.moves.sent.at(-1)).toMatchObject({ t: "m", x: 0, y: 0 });
    fireEvent.pointerDown(screenEl, { button: 0, pointerId: 7 });
    // A click brings its position on the reliable channel, in order.
    expect(sent().slice(-2)).toEqual([
      { t: "m", x: 0, y: 0, s: expect.any(Number) },
      { t: "b", c: 0x110, p: true },
    ]);
    // The release comes to the picture even over the toolbar.
    expect(capture).toHaveBeenCalledWith(7);
    // The right button meanwhile: browsers tell of it in a move.
    fireEvent.pointerMove(screenEl, { button: 2, buttons: 3 });
    expect(sent().at(-1)).toEqual({ t: "b", c: 0x111, p: true });
    fireEvent.pointerUp(screenEl, { button: 0, buttons: 0 });
    expect(sent().slice(-2)).toEqual([
      { t: "b", c: 0x110, p: false },
      { t: "b", c: 0x111, p: false },
    ]);
    fireEvent.pointerDown(screenEl, { button: 9 });
    expect(sent().at(-1)).toEqual({ t: "b", c: 0x111, p: false });
    fireEvent.wheel(screenEl, { deltaY: 100, deltaMode: 0 });
    expect(sent().at(-1)).toEqual({ t: "w", dx: 0, dy: -120 });
    fireEvent.keyDown(window, { code: "KeyA" });
    expect(sent().at(-1)).toEqual({ t: "k", c: 30, p: true });
    const count = sent().length;
    fireEvent.keyDown(window, { code: "KeyA", repeat: true });
    fireEvent.keyDown(window, { code: "KeyF", ctrlKey: true, altKey: true });
    fireEvent.keyDown(window, { code: "Unidentified" });
    expect(sent()).toHaveLength(count);
    fireEvent.keyUp(window, { code: "KeyA" });
    expect(sent().at(-1)).toEqual({ t: "k", c: 30, p: false });
    expect(fireEvent.contextMenu(screenEl)).toBe(false);
    fireEvent.blur(window);
    expect(sent().at(-1)).toEqual({ t: "release" });
  });

  it("shows the host's monitors and switches", async () => {
    const { pc } = await connected();
    expect(screen.queryByRole("button", { name: "Bildschirm wählen" })).not.toBeInTheDocument();
    act(() =>
      pc.channel.receive(
        JSON.stringify({
          type: "monitors",
          current: 1,
          list: [
            { name: "DP-2", width: 2560, height: 1440 },
            { name: "DP-1", width: 2560, height: 1440 },
          ],
        }),
      ),
    );
    fireEvent.click(await screen.findByRole("button", { name: "Bildschirm wählen" }));
    expect(screen.getByRole("menuitemradio", { name: /Bildschirm 2 · DP-1/ })).toHaveAttribute(
      "aria-checked",
      "true",
    );
    fireEvent.click(screen.getByRole("menuitemradio", { name: /Bildschirm 1 · DP-2/ }));
    expect(pc.channel.sent.at(-1)).toEqual({ t: "monitor", i: 0 });
  });

  it("sends key combinations from the menu", async () => {
    const { pc } = await connected();
    const before = pc.channel.sent.length;
    fireEvent.click(screen.getByRole("button", { name: "Tasten senden" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Strg+Alt+Entf" }));
    expect(pc.channel.sent.slice(before)).toEqual([
      { t: "k", c: 29, p: true },
      { t: "k", c: 56, p: true },
      { t: "k", c: 111, p: true },
      { t: "k", c: 111, p: false },
      { t: "k", c: 56, p: false },
      { t: "k", c: 29, p: false },
    ]);
  });

  it("sends gamepads", async () => {
    let pressed = false;
    const buttons = () =>
      Array.from({ length: 17 }, (_, i) => ({ pressed: pressed && i === 0, value: 0 }));
    vi.stubGlobal("navigator", {
      ...navigator,
      languages: navigator.languages,
      getGamepads: () => [
        { index: 0, mapping: "standard", buttons: buttons(), axes: [0, 0, 0, 0] },
      ],
    });
    const { pc } = await connected();
    pressed = true;
    await waitFor(() =>
      expect(pc.channel.sent).toContainEqual({ t: "pb", n: 0, c: 0x130, p: true }),
    );
  });

  it("follows raw pointer updates where the browser sends them", async () => {
    const { pc, screenEl } = await connected();
    const raw = new MouseEvent("pointerrawupdate", { clientX: 0, clientY: 0 });
    fireEvent(screenEl, raw);
    expect(pc.moves.sent).toHaveLength(1);
    // The same move again with the frame: taken from the raw update only.
    fireEvent.pointerMove(screenEl, { clientX: 0, clientY: 0 });
    expect(pc.moves.sent).toHaveLength(1);
    // A button that comes with it counts all the same.
    fireEvent.pointerDown(screenEl, { button: 2, buttons: 2 });
    fireEvent.pointerMove(screenEl, { button: 0, buttons: 3 });
    expect(pc.channel.sent.at(-1)).toEqual({ t: "b", c: 0x110, p: true });
  });

  it("captures the pointer in gaming mode", async () => {
    const { pc, screenEl } = await connected("gaming");
    const lock = vi.fn();
    Object.assign(screenEl, { requestPointerLock: lock });
    fireEvent.pointerMove(screenEl, { clientX: 5, clientY: 5 });
    expect(pc.channel.sent).toEqual([]);
    expect(pc.moves.sent).toEqual([]);
    fireEvent.pointerDown(screenEl, { button: 0 });
    // Raw movement for games, where the browser can.
    expect(lock).toHaveBeenCalledWith({ unadjustedMovement: true });
    expect(pc.channel.sent).toEqual([]);
    Object.defineProperty(document, "pointerLockElement", {
      configurable: true,
      get: () => screenEl,
    });
    fireEvent.pointerMove(screenEl, { movementX: 3, movementY: -2 });
    expect(pc.moves.sent.at(-1)).toMatchObject({ t: "r" });
    fireEvent.pointerDown(screenEl, { button: 0 });
    expect(pc.channel.sent.at(-1)).toEqual({ t: "b", c: 0x110, p: true });
    Reflect.deleteProperty(document, "pointerLockElement");
    // Esc let the pointer go with the button still down: its release still
    // reaches the host.
    fireEvent.pointerUp(screenEl, { button: 0 });
    expect(pc.channel.sent.at(-1)).toEqual({ t: "b", c: 0x110, p: false });
  });

  it("a finger taps where it is, and works as a touchpad in gaming mode", async () => {
    const { pc, screenEl } = await connected();
    const sent = () => pc.channel.sent;
    const before = sent().length;
    const finger = { pointerType: "touch", pointerId: 7, clientX: 0, clientY: 0 };
    fireEvent.pointerDown(screenEl, finger);
    fireEvent.pointerUp(screenEl, finger);
    expect(sent().slice(before)).toEqual([
      { t: "m", x: 0, y: 0, s: expect.any(Number) },
      { t: "b", c: 0x110, p: true },
      { t: "b", c: 0x110, p: false },
    ]);
  });

  it("gaming mode on a touch screen clicks instead of waiting for a pointer lock", async () => {
    const { pc, screenEl } = await connected("gaming");
    const lock = vi.fn();
    Object.assign(screenEl, { requestPointerLock: lock });
    const finger = { pointerType: "touch", pointerId: 3, clientX: 10, clientY: 10 };
    fireEvent.pointerDown(screenEl, finger);
    fireEvent.pointerMove(screenEl, { ...finger, clientX: 40 });
    fireEvent.pointerUp(screenEl, { ...finger, clientX: 40 });
    expect(lock).not.toHaveBeenCalled();
    // Moved: relative motion, no click; then a tap clicks in place.
    expect(pc.channel.sent.at(-1)).toMatchObject({ t: "r", dy: 0 });
    fireEvent.pointerDown(screenEl, finger);
    fireEvent.pointerUp(screenEl, finger);
    expect(pc.channel.sent.slice(-2)).toEqual([
      { t: "b", c: 0x110, p: true },
      { t: "b", c: 0x110, p: false },
    ]);
  });

  it("types what the on-screen keyboard writes", async () => {
    const { pc } = await connected();
    fireEvent.click(screen.getByRole("button", { name: "Bildschirmtastatur" }));
    const field = screen.getByLabelText("Text an den Host");
    expect(field).toHaveFocus();
    const sentKeys = () =>
      pc.channel.sent.filter((m) => m.t === "k").map((m) => `${m.p ? "+" : "-"}${m.c}`);
    const before = sentKeys().length;
    const z = "\u200b\u200b";
    fireEvent.input(field, { target: { value: `${z}hi` } });
    expect(sentKeys().slice(before)).toEqual(["+35", "-35", "+23", "-23"]);
    // Backspace deletes one of the invisible characters: one Backspace.
    fireEvent.input(field, { target: { value: "\u200b" } });
    expect(sentKeys().slice(-2)).toEqual(["+14", "-14"]);
    fireEvent.keyDown(field, { key: "Enter", code: "" });
    expect(sentKeys().slice(-2)).toEqual(["+28", "-28"]);
  });

  it("takes text, not guessed keys, from the iPhone's keyboard", async () => {
    const { pc } = await connected();
    fireEvent.click(screen.getByRole("button", { name: "Bildschirmtastatur" }));
    const field = screen.getByLabelText("Text an den Host");
    const sentKeys = () =>
      pc.channel.sent.filter((m) => m.t === "k").map((m) => `${m.p ? "+" : "-"}${m.c}`);
    // Safari names a key for the character; the text field tells which it was.
    expect(fireEvent.keyDown(field, { key: "h", code: "KeyH" })).toBe(true);
    fireEvent.input(field, { target: { value: "\u200b\u200bh" } });
    fireEvent.keyUp(field, { key: "h", code: "KeyH" });
    expect(sentKeys()).toEqual(["+35", "-35"]);
    // Enter and Backspace go as keys, once, and leave the field alone.
    for (const [key, code] of [
      ["Enter", 28],
      ["Backspace", 14],
    ] as const) {
      expect(fireEvent.keyDown(field, { key, code: key })).toBe(false);
      fireEvent.keyUp(field, { key, code: key });
      expect(sentKeys().slice(2)).toEqual([`+${code}`, `-${code}`]);
      pc.channel.sent.splice(-2);
    }
  });

  it("opens and closes the on-screen keyboard with one button", async () => {
    await connected();
    const button = screen.getByRole("button", { name: "Bildschirmtastatur" });
    const field = screen.getByLabelText("Text an den Host");
    fireEvent.click(button);
    expect(field).toHaveFocus();
    fireEvent.click(button);
    expect(field).not.toHaveFocus();
  });

  it("opens the keyboard again that Android's back button closed", () => {
    render(<input aria-label="field" />);
    const field = screen.getByLabelText<HTMLInputElement>("field");
    const focused = vi.fn();
    field.addEventListener("focus", focused);
    toggleKeyboard(field, true, false);
    toggleKeyboard(field, true, false);
    expect(focused).toHaveBeenCalledTimes(2);
    toggleKeyboard(field, true, true);
    expect(field).not.toHaveFocus();
  });

  it("keeps the keys of its own toolbar", async () => {
    const { pc } = await connected();
    const keys = () => pc.channel.sent.filter((m) => m.t === "k");
    const mode = screen.getByRole("button", { name: "Gaming" });
    mode.focus();
    fireEvent.keyDown(mode, { code: "Tab", key: "Tab" });
    fireEvent.keyDown(mode, { code: "Enter", key: "Enter" });
    expect(keys()).toEqual([]);
    // Let go in the toolbar what was pressed on the page.
    fireEvent.keyDown(document.body, { code: "ControlLeft" });
    fireEvent.keyUp(mode, { code: "ControlLeft" });
    expect(keys()).toEqual([
      { t: "k", c: 29, p: true },
      { t: "k", c: 29, p: false },
    ]);
    // From the page itself they go to the host.
    fireEvent.keyDown(document.body, { code: "KeyA" });
    expect(keys().slice(2)).toEqual([{ t: "k", c: 30, p: true }]);
  });

  it("mutes the host's sound", async () => {
    const { user } = await connected();
    const picture = screen.getByLabelText<HTMLVideoElement>("Bildschirm von zentrale");
    expect(picture.muted).toBe(false);
    await user.click(screen.getByRole("button", { name: "Ton ausschalten" }));
    expect(picture.muted).toBe(true);
    await user.click(screen.getByRole("button", { name: "Ton einschalten" }));
    expect(picture.muted).toBe(false);
  });

  describe("where the browser refuses to play by itself", () => {
    const refused = () => new DOMException("play() without a click", "NotAllowedError");
    const play = (as: (this: HTMLVideoElement) => Promise<void>) =>
      vi.spyOn(HTMLMediaElement.prototype, "play").mockImplementation(as as () => Promise<void>);
    afterEach(() => void vi.restoreAllMocks());

    it("shows the picture without sound and offers the sound", async () => {
      let clicked = false;
      play(async function () {
        if (!this.muted && !clicked) throw refused();
      });
      const { pc, user } = await connected();
      const picture = screen.getByLabelText<HTMLVideoElement>("Bildschirm von zentrale");
      const offer = await screen.findByText("Ton einschalten");
      expect(picture.muted).toBe(true);
      const before = pc.channel.sent.length;
      clicked = true;
      await user.click(offer);
      expect(picture.muted).toBe(false);
      expect(offer).not.toBeInTheDocument();
      // The click was for the page, not for the host.
      expect(pc.channel.sent.slice(before).filter((m) => m.t === "b")).toEqual([]);
    });

    it("waits for a click if not even the picture may play", async () => {
      let clicked = false;
      play(async () => {
        if (!clicked) throw refused();
      });
      const { user } = await connected();
      const start = await screen.findByRole("button", { name: "Zum Starten klicken" });
      clicked = true;
      await user.click(start);
      expect(start).not.toBeInTheDocument();
      const picture = screen.getByLabelText<HTMLVideoElement>("Bildschirm von zentrale");
      expect(picture.muted).toBe(false);
    });
  });

  it("asks before the page goes while the session runs", async () => {
    const asks = () => !window.dispatchEvent(new Event("beforeunload", { cancelable: true }));
    const { pc } = await connected();
    expect(asks()).toBe(true);
    act(() => pc.drop());
    expect(asks()).toBe(false);
  });

  it("disconnects with a goodbye", async () => {
    const { pc, router, user } = await connected();
    await user.click(screen.getByRole("button", { name: "Trennen" }));
    expect(pc.channel.sent).toContainEqual({ t: "bye" });
    await waitFor(() => expect(router.state.location.pathname).toBe("/"));
    expect(currentSession()).toBeNull();
  });

  it("notices a dropped connection and closes it", async () => {
    const { pc, router, user } = await connected();
    act(() => pc.drop());
    expect(
      await screen.findByRole("heading", { name: "Verbindung mit zentrale beendet" }),
    ).toBeVisible();
    await waitFor(() => expect(pc.closed).toBe(true));
    expect(currentSession()).toBeNull();
    await user.click(screen.getByRole("button", { name: "Neu verbinden" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/"));
  });

  it("connects a remembered browser again at once, in the same mode", async () => {
    const first = await connected("gaming");
    const { router, user } = first;
    saveRemembered({ id: "web-1", secret: "07".repeat(32) });
    act(() => first.pc.drop());
    await user.click(await screen.findByRole("button", { name: "Neu verbinden" }));
    expect(await screen.findByTestId("remote-screen")).toBeInTheDocument();
    const next = FakePeerConnection.last!;
    expect(next).not.toBe(first.pc);
    expect(router.state.location.pathname).toBe("/session/host");
    expect(screen.getByRole("button", { name: "Gaming" })).toHaveAttribute("aria-pressed", "true");
    // The first one's end does not touch the second.
    await waitFor(() => expect(first.pc.closed).toBe(true));
    expect(next.closed).toBe(false);
    expect(currentSession()?.pc).toBe(next as unknown as RTCPeerConnection);
  });

  it("says why it could not connect again, and leaves taking over to the start page", async () => {
    const { pc, router, user } = await connected();
    saveRemembered({ id: "web-1", secret: "07".repeat(32) });
    act(() => pc.drop());
    offline = true;
    await user.click(await screen.findByRole("button", { name: "Neu verbinden" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Der Host antwortet nicht.");
    expect(screen.getByRole("button", { name: "Zur Startseite" })).toBeVisible();
    offline = false;
    refusal = "busy";
    await user.click(screen.getByRole("button", { name: "Neu verbinden" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/"));
  });

  it("says that it connects, until it does", async () => {
    FakePeerConnection.initial = "new";
    const { pc } = await connected();
    expect(screen.getByRole("status")).toHaveTextContent("Verbindung wird aufgebaut");
    act(() => pc.setState("connecting"));
    expect(screen.getByRole("status")).toHaveTextContent("Verbindung wird aufgebaut");
    act(() => pc.setState("connected"));
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
  });

  it("says why when no connection comes to be", async () => {
    FakePeerConnection.initial = "connecting";
    const { pc } = await connected();
    act(() => pc.drop());
    expect(
      screen.getByRole("heading", { name: "Keine Verbindung mit zentrale zustande gekommen" }),
    ).toBeVisible();
    expect(screen.getByRole("alert")).toHaveTextContent(/UDP.*Firewall.*VPN/);
    await waitFor(() => expect(pc.closed).toBe(true));
  });

  it("rides out a short interruption", async () => {
    const { pc } = await connected();
    act(() => pc.setState("disconnected"));
    expect(await screen.findByRole("status")).toHaveTextContent("Verbindung unterbrochen");
    act(() => pc.setState("connected"));
    await waitFor(() => expect(screen.queryByRole("status")).not.toBeInTheDocument());
    expect(screen.getByTestId("remote-screen")).toBeInTheDocument();
    expect(pc.closed).toBe(false);
  });

  it("ends an interruption that does not heal", async () => {
    const { pc } = await connected();
    vi.useFakeTimers();
    try {
      act(() => pc.setState("disconnected"));
      act(() => vi.advanceTimersByTime(10_000));
      expect(
        screen.getByRole("heading", { name: "Verbindung mit zentrale beendet" }),
      ).toBeVisible();
      // Ended stays ended, even if ICE comes back now.
      act(() => pc.setState("connected"));
      act(() => vi.advanceTimersByTime(200));
      expect(
        screen.getByRole("heading", { name: "Verbindung mit zentrale beendet" }),
      ).toBeVisible();
      expect(pc.closed).toBe(true);
    } finally {
      vi.useRealTimers();
    }
  });

  it("closes the session when the page goes away", async () => {
    const { pc, router } = await connected();
    act(() => void router.navigate({ to: "/" }));
    await waitFor(() => expect(pc.closed).toBe(true));
    expect(pc.channel.sent).toContainEqual({ t: "bye" });
    expect(currentSession()).toBeNull();
  });

  it("goes back to the PIN after a reload", async () => {
    const { router } = await renderViewer("/session/host", "form");
    expect(router.state.location.pathname).toBe("/");
  });
});

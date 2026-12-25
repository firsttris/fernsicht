/** Mouse, keyboard, touch and gamepads of the page, sent to the host. */
import type { SessionMode } from "@fernsicht/ui";
import { type RefObject, useEffect, useRef } from "react";

import { type Clip, createKeyGate, isPasteKey, pasted } from "../lib/clipboard";
import { NO_PADS, padStep } from "../lib/gamepad";
import { type FromBrowser, type LiveSession, parseToBrowser } from "../lib/host";
import {
  NO_WHEEL_REST,
  buttonStep,
  contentRect,
  lockPointer,
  toAbsolute,
  wheelStep,
} from "../lib/input";
import { inTextField, keyStep, keysGoToHost } from "../lib/keys";
import { playRumble } from "../lib/rumble";
import { writesText } from "../lib/textkeys";
import { type TouchMode, type Zoom, createTouchController } from "../lib/touch";

function connectedPads(): (Gamepad | null)[] {
  try {
    return navigator.getGamepads?.() ?? [];
  } catch {
    // Not allowed here.
    return [];
  }
}

/** Gamepads: polled once per frame (the API has no events for changes).
 * Some browsers keep them from plain-http pages; then there are none. */
export function useGamepads(session: LiveSession) {
  useEffect(() => {
    let state = NO_PADS;
    let frame = 0;
    const poll = () => {
      const step = padStep(state, connectedPads());
      state = step.pads;
      for (const msg of step.messages) session.send(msg);
      frame = requestAnimationFrame(poll);
    };
    frame = requestAnimationFrame(poll);
    const onMessage = (e: MessageEvent) => {
      const m = parseToBrowser(e.data);
      if (m?.type === "rumble") playRumble(m, connectedPads());
    };
    session.channel.addEventListener("message", onMessage);
    return () => {
      cancelAnimationFrame(frame);
      session.channel.removeEventListener("message", onMessage);
    };
  }, [session]);
}

/** How long a paste key waits for the browser's paste event. */
const PASTE_EVENT_MS = 100;

/** Mouse, touch and keyboard. `share` brings the clipboard to the host
 * before a paste key gets there. */
export function useRemoteInput(
  session: LiveSession,
  mode: SessionMode,
  box: RefObject<HTMLDivElement | null>,
  zoomed: RefObject<HTMLDivElement | null>,
  video: RefObject<HTMLVideoElement | null>,
  touchView: { touchMode: TouchMode; zoom: Zoom; onZoom: (z: Zoom) => void },
  share: (clip: Clip) => Promise<void>,
) {
  // The latest values for the input handlers, without re-registering them.
  const live = useRef(touchView);
  live.current = touchView;
  useEffect(() => {
    const el = box.current;
    if (!el) return;
    let wheelRest = NO_WHEEL_REST;
    // The picture as it is shown now, zoom included.
    const picture = () => {
      const r = (zoomed.current ?? el).getBoundingClientRect();
      const v = video.current;
      return contentRect(r, v?.videoWidth ?? 0, v?.videoHeight ?? 0);
    };
    const touch = createTouchController(
      // Games want relative motion: the finger is a touchpad there.
      () => (mode === "gaming" ? "trackpad" : live.current.touchMode),
      (x, y) => {
        const r = el.getBoundingClientRect();
        return toAbsolute(x + r.left, y + r.top, picture());
      },
      (a) => (a.kind === "send" ? session.send(a.msg) : live.current.onZoom(a.zoom)),
      () => el.getBoundingClientRect(),
    );
    touch.syncZoom(live.current.zoom);
    const isTouch = (e: PointerEvent) => e.pointerType === "touch" || e.pointerType === "pen";
    const local = (e: PointerEvent): [number, number] => {
      const r = el.getBoundingClientRect();
      return [e.clientX - r.left, e.clientY - r.top];
    };
    const ticker = setInterval(() => touch.tick(performance.now()), 100);
    const locked = () => document.pointerLockElement === el;
    const absolute = (e: PointerEvent) =>
      ({ t: "m", ...toAbsolute(e.clientX, e.clientY, picture()) }) as const;
    // The buttons down on the host, as a mask.
    let held = 0;
    /** Sends what the event changes in the buttons; whether it did. */
    const buttons = (e: PointerEvent) => {
      // Most moves change none.
      if (e.button < 0 && e.buttons === held) return false;
      const step = buttonStep(held, e, mode === "gaming" && !locked());
      held = step.held;
      if (step.lock) void lockPointer(el);
      if (step.messages.length === 0) return false;
      // A click brings its position on the reliable channel, in order.
      if (mode === "desktop") session.send(absolute(e));
      for (const m of step.messages) session.send(m);
      return true;
    };
    const onMove = (e: PointerEvent) => {
      if (isTouch(e)) {
        touch.syncZoom(live.current.zoom);
        touch.move(e.pointerId, ...local(e), performance.now());
        return;
      }
      if (locked()) {
        session.move({ t: "r", dx: e.movementX, dy: e.movementY });
        buttons(e);
      } else if (!buttons(e) && mode === "desktop") {
        session.move(absolute(e));
      }
    };
    const onButton = (e: PointerEvent) => {
      if (isTouch(e)) {
        e.preventDefault();
        touch.syncZoom(live.current.zoom);
        if (e.type === "pointerdown") touch.down(e.pointerId, ...local(e), performance.now());
        else touch.up(e.pointerId, ...local(e), performance.now());
        return;
      }
      e.preventDefault();
      // The release comes here even when the mouse is let go over the
      // toolbar (dragging a window up to the top of the screen).
      if (e.type === "pointerdown" && (mode === "desktop" || locked())) {
        el.setPointerCapture?.(e.pointerId);
      }
      buttons(e);
    };
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      const step = wheelStep(wheelRest, e);
      wheelRest = step.rest;
      const { dx, dy } = step;
      if (dx || dy) session.send({ t: "w", dx, dy });
    };
    const mac = /Mac|iPhone|iPad/.test(navigator.platform);
    let keys: readonly number[] = [];
    const gate = createKeyGate<FromBrowser>((m) => session.send(m));
    let pasteTimer: ReturnType<typeof setTimeout> | undefined;
    const onKey = (e: KeyboardEvent) => {
      if (session.viewOnly) return;
      // The on-screen keyboard's text field sends what is written itself.
      if (e.type === "keydown" && inTextField(e.target) && writesText(e)) return;
      const step = keyStep(keys, e, keysGoToHost(e.target), mac);
      keys = step.held;
      // The browser's paste follows this key press and brings what its
      // clipboard holds; until the host has that, the keys wait.
      if (step.messages.length > 0 && isPasteKey(e)) {
        gate.hold();
        clearTimeout(pasteTimer);
        pasteTimer = setTimeout(gate.release, PASTE_EVENT_MS);
      } else if (step.handled) e.preventDefault();
      gate.push(step.messages);
    };
    const onPaste = (e: ClipboardEvent) => {
      if (session.viewOnly || !keysGoToHost(e.target)) return;
      e.preventDefault();
      clearTimeout(pasteTimer);
      const clip = pasted(e.clipboardData);
      if (clip) void share(clip).then(gate.release);
      else gate.release();
    };
    const release = () => {
      held = 0;
      keys = [];
      gate.drop();
      session.send({ t: "release" });
    };
    const noMenu = (e: Event) => e.preventDefault();
    const onCancel = (e: PointerEvent) => touch.cancel(e.pointerId);
    // Raw updates come the moment the system reports a move, not with the
    // next frame (Chrome, secure pages only). Where they come, moves are
    // taken from them alone.
    let raw = false;
    const onRaw = (e: Event) => {
      raw = true;
      onMove(e as PointerEvent);
    };
    const onFrameMove = (e: PointerEvent) => {
      if (!raw) onMove(e);
      // A second button while one is down comes with this event.
      else if (!isTouch(e)) buttons(e);
    };
    el.addEventListener("pointerrawupdate", onRaw);
    el.addEventListener("pointermove", onFrameMove);
    el.addEventListener("pointerdown", onButton);
    el.addEventListener("pointerup", onButton);
    el.addEventListener("pointercancel", onCancel);
    el.addEventListener("wheel", onWheel, { passive: false });
    el.addEventListener("contextmenu", noMenu);
    window.addEventListener("keydown", onKey);
    window.addEventListener("keyup", onKey);
    window.addEventListener("paste", onPaste);
    window.addEventListener("blur", release);
    return () => {
      clearInterval(ticker);
      clearTimeout(pasteTimer);
      window.removeEventListener("paste", onPaste);
      el.removeEventListener("pointercancel", onCancel);
      el.removeEventListener("pointerrawupdate", onRaw);
      el.removeEventListener("pointermove", onFrameMove);
      el.removeEventListener("pointerdown", onButton);
      el.removeEventListener("pointerup", onButton);
      el.removeEventListener("wheel", onWheel);
      el.removeEventListener("contextmenu", noMenu);
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("keyup", onKey);
      window.removeEventListener("blur", release);
      release();
    };
  }, [session, mode, box, zoomed, video, share]);
}

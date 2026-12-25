import { describe, expect, it } from "vitest";

import { type KeyInput, keyStep, keysGoToHost, linuxKeyCode } from "./keys";

describe("keys", () => {
  it.each([
    ["KeyA", 30],
    ["KeyQ", 16],
    ["KeyZ", 44],
    ["KeyM", 50],
    ["KeyP", 25],
    ["KeyL", 38],
    ["Digit1", 2],
    ["Digit9", 10],
    ["Digit0", 11],
    ["F1", 59],
    ["F10", 68],
    ["F11", 87],
    ["F12", 88],
    ["F13", 183],
    ["F24", 194],
    ["Escape", 1],
    ["Enter", 28],
    ["Space", 57],
    ["ShiftLeft", 42],
    ["AltRight", 100],
    ["MetaLeft", 125],
    ["ArrowUp", 103],
    ["NumpadEnter", 96],
    ["IntlBackslash", 86],
  ])("%s is KEY code %i", (code, linux) => {
    expect(linuxKeyCode(code)).toBe(linux);
  });

  it("knows nothing of unknown keys", () => {
    for (const code of ["", "Fn", "F25", "F0", "KeyÄ", "Lang1", "toString"]) {
      expect(linuxKeyCode(code)).toBeUndefined();
    }
  });
});

describe("where keys go", () => {
  it("to the host from the picture and the page, not from the session's controls", () => {
    document.body.innerHTML = `
      <div data-testid="screen"><video></video></div>
      <div role="toolbar"><button id="mode">Desktop</button></div>
      <div role="menu"><button role="menuitem" id="item">Alt+Tab</button></div>
      <input id="typing" data-keys-to-host />
      <input id="other" />`;
    const el = (id: string) => document.getElementById(id);
    expect(keysGoToHost(null)).toBe(true);
    expect(keysGoToHost(document.body)).toBe(true);
    expect(keysGoToHost(document.querySelector("video"))).toBe(true);
    expect(keysGoToHost(el("typing"))).toBe(true);
    expect(keysGoToHost(el("mode"))).toBe(false);
    expect(keysGoToHost(el("item"))).toBe(false);
    expect(keysGoToHost(el("other"))).toBe(false);
    document.body.innerHTML = "";
  });
});

describe("keys held on the host", () => {
  const event = (type: "keydown" | "keyup", code: string, over: Partial<KeyInput> = {}) => ({
    type,
    code,
    repeat: false,
    ctrlKey: false,
    altKey: false,
    ...over,
  });
  /** Runs the events; what goes to the host, as "+30" and "-30". */
  const run = (events: [KeyInput, boolean?][], mac = false) => {
    let held: readonly number[] = [];
    const sent = events.flatMap(([e, toHost = true]) => {
      const step = keyStep(held, e, toHost, mac);
      held = step.held;
      return step.messages.map((m) => `${m.p ? "+" : "-"}${m.c}`);
    });
    return { held, sent };
  };

  it("lets go of what the host has down, wherever the focus is by then", () => {
    const chord = { ctrlKey: true, altKey: true };
    const { held, sent } = run([
      [event("keydown", "ControlLeft")],
      [event("keydown", "AltLeft", { ctrlKey: true })],
      // Goes into the toolbar.
      [event("keydown", "KeyT", chord)],
      [event("keyup", "KeyT", chord), false],
      [event("keyup", "AltLeft", { ctrlKey: true }), false],
      [event("keyup", "ControlLeft"), false],
    ]);
    expect(sent).toEqual(["+29", "+56", "-56", "-29"]);
    expect(held).toEqual([]);
  });

  it("sends nothing of keys pressed in the session's own controls", () => {
    expect(run([[event("keydown", "Enter"), false], [event("keyup", "Enter")]]).sent).toEqual([]);
  });

  it("leaves the repeating to the host", () => {
    const again = keyStep([30], event("keydown", "KeyA", { repeat: true }), true, false);
    expect(again).toEqual({ held: [30], messages: [], handled: true });
  });

  it("lets go with Cmd what macOS never reports, but no modifier", () => {
    const events: [KeyInput][] = [
      [event("keydown", "ShiftLeft")],
      [event("keydown", "MetaLeft")],
      [event("keydown", "KeyC")],
      [event("keydown", "KeyC")],
      [event("keyup", "MetaLeft")],
    ];
    expect(run(events, true)).toEqual({
      sent: ["+42", "+125", "+46", "-46", "+46", "-46", "-125"],
      held: [42],
    });
    // Elsewhere the keyup comes: a key held through Meta stays down.
    expect(run(events).held).toEqual([42, 46]);
  });
});

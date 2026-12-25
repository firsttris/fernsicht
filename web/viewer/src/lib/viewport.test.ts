import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { useVisiblePart, visiblePart } from "./viewport";

afterEach(() => vi.unstubAllGlobals());

describe("the page above the keyboard", () => {
  it("is what the visual viewport shows while a keyboard is open", () => {
    expect(visiblePart(800, { height: 460.4, offsetTop: 0, scale: 1 })).toEqual({
      top: 0,
      height: 460,
    });
    // Safari scrolled to the field.
    expect(visiblePart(800, { height: 460, offsetTop: 340, scale: 1 })?.top).toBe(340);
  });

  it("is the whole page without one", () => {
    expect(visiblePart(800, { height: 800, offsetTop: 0, scale: 1 })).toBeNull();
    // The address bar; the page zoomed in; no visual viewport at all.
    expect(visiblePart(800, { height: 744, offsetTop: 0, scale: 1 })).toBeNull();
    expect(visiblePart(800, { height: 400, offsetTop: 10, scale: 2 })).toBeNull();
    expect(visiblePart(800, undefined)).toBeNull();
  });

  it("follows the keyboard", () => {
    const view = Object.assign(new EventTarget(), { height: 768, offsetTop: 0, scale: 1 });
    vi.stubGlobal("visualViewport", view);
    vi.stubGlobal("innerHeight", 768);
    const { result } = renderHook(useVisiblePart);
    expect(result.current).toBeNull();
    view.height = 400;
    act(() => void view.dispatchEvent(new Event("resize")));
    expect(result.current).toEqual({ top: 0, height: 400 });
    view.height = 768;
    act(() => void view.dispatchEvent(new Event("resize")));
    expect(result.current).toBeNull();
  });
});

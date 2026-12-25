import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { useWhileLive } from "./while-live";

afterEach(() => void Reflect.deleteProperty(navigator, "wakeLock"));

/** Whether the browser would ask before it leaves the page. */
const asks = () => !window.dispatchEvent(new Event("beforeunload", { cancelable: true }));

describe("while a session is live", () => {
  it("asks before the page goes, and only then", () => {
    const { rerender, unmount } = renderHook(useWhileLive, { initialProps: false });
    expect(asks()).toBe(false);
    rerender(true);
    expect(asks()).toBe(true);
    unmount();
    expect(asks()).toBe(false);
  });

  it("keeps the screen on, also after the page was hidden", async () => {
    const release = vi.fn(async () => {});
    const request = vi.fn(async () => ({ release }));
    Object.defineProperty(navigator, "wakeLock", { configurable: true, value: { request } });
    const { rerender } = renderHook(useWhileLive, { initialProps: true });
    await act(async () => {});
    expect(request).toHaveBeenCalledWith("screen");
    await act(async () => void document.dispatchEvent(new Event("visibilitychange")));
    expect(request).toHaveBeenCalledTimes(2);
    rerender(false);
    expect(release).toHaveBeenCalled();
    document.dispatchEvent(new Event("visibilitychange"));
    expect(request).toHaveBeenCalledTimes(2);
  });

  it("takes a refusal", async () => {
    const request = vi.fn(async () => Promise.reject(new DOMException("no", "NotAllowedError")));
    Object.defineProperty(navigator, "wakeLock", { configurable: true, value: { request } });
    renderHook(useWhileLive, { initialProps: true });
    await act(async () => {});
    expect(request).toHaveBeenCalledOnce();
  });
});

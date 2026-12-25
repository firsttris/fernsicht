import { afterEach, describe, expect, it, vi } from "vitest";

import { canRead, createKeyGate, isPasteKey, pasted, readClip, writeClip } from "./clipboard";

const key = (over: object) => ({
  type: "keydown",
  code: "KeyV",
  ctrlKey: false,
  shiftKey: false,
  metaKey: false,
  altKey: false,
  ...over,
});
const png = new File(["x"], "a.png", { type: "image/png" });

/** A `navigator.clipboard` with these functions; none: a plain-http page. */
const clipboard = (c: object | undefined) =>
  vi.stubGlobal("navigator", { ...navigator, clipboard: c });

afterEach(() => {
  vi.unstubAllGlobals();
  Reflect.deleteProperty(document, "execCommand");
});

describe("the clipboard", () => {
  it("knows the keys that paste", () => {
    for (const k of [{ ctrlKey: true }, { metaKey: true }, { code: "Insert", shiftKey: true }]) {
      expect(isPasteKey(key(k))).toBe(true);
    }
    for (const k of [
      {},
      { ctrlKey: true, type: "keyup" },
      { ctrlKey: true, altKey: true },
      { ctrlKey: true, code: "KeyC" },
      { code: "Insert", ctrlKey: true },
    ]) {
      expect(isPasteKey(key(k))).toBe(false);
    }
  });

  it("takes text before a picture from a paste", () => {
    const data = (text: string, files: File[]) =>
      ({ getData: () => text, files }) as unknown as DataTransfer;
    expect(pasted(data("a", [png]))).toEqual({ kind: "text", text: "a" });
    expect(pasted(data("", [png]))).toEqual({ kind: "picture", png });
    expect(pasted(data("", [new File([], "a.txt")]))).toBeNull();
    expect(pasted(null)).toBeNull();
  });

  it("is read where the browser allows it", async () => {
    const item = (type: string, b: Blob) => ({
      types: [type],
      getType: () => Promise.resolve(b),
    });
    clipboard({ read: () => Promise.resolve([item("text/plain", new Blob(["ü"]))]) });
    expect(canRead()).toBe(true);
    expect(await readClip()).toEqual({ kind: "text", text: "ü" });
    clipboard({ read: () => Promise.resolve([item("image/png", png)]) });
    expect(await readClip()).toEqual({ kind: "picture", png });
    clipboard({ read: () => Promise.reject(new Error("denied")) });
    expect(await readClip()).toBeNull();
    clipboard(undefined);
    expect(canRead()).toBe(false);
  });

  it("is written, on plain http through the copy event", async () => {
    const writeText = vi.fn(() => Promise.resolve());
    clipboard({ writeText });
    expect(await writeClip({ kind: "text", text: "a" })).toBe(true);
    expect(writeText).toHaveBeenCalledWith("a");

    clipboard(undefined);
    const setData = vi.fn();
    Object.assign(document, {
      execCommand: () => {
        const e = new Event("copy", { cancelable: true });
        document.dispatchEvent(Object.assign(e, { clipboardData: { setData } }));
        return true;
      },
    });
    expect(await writeClip({ kind: "text", text: "b" })).toBe(true);
    expect(setData).toHaveBeenCalledWith("text/plain", "b");
    expect(await writeClip({ kind: "picture", png })).toBe(false);
    // Without a click there is no copy event.
    Object.assign(document, { execCommand: () => false });
    expect(await writeClip({ kind: "text", text: "b" })).toBe(false);
  });
});

it("keys wait at the gate and keep their order", () => {
  const sent: number[] = [];
  const gate = createKeyGate<number>((m) => sent.push(m));
  gate.push([1]);
  gate.hold();
  gate.push([2, 3]);
  gate.hold();
  gate.push([4]);
  expect(sent).toEqual([1]);
  gate.release();
  gate.push([5]);
  expect(sent).toEqual([1, 2, 3, 4, 5]);
  gate.hold();
  gate.push([6]);
  gate.drop();
  gate.release();
  expect(sent).toEqual([1, 2, 3, 4, 5]);
});

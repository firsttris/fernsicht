import { describe, expect, it, vi } from "vitest";

import { FakeChannel } from "../test-rtc";
import { type Arrived, createLane, parseTransfer } from "./transfer";

const bytes = (n: number) => new Uint8Array(n).map((_, i) => i);
const blob = (n: number) => new Blob([bytes(n)]);

function lane() {
  const channel = new FakeChannel();
  const arrived: Arrived[] = [];
  const arriving = vi.fn();
  const l = createLane(channel as unknown as RTCDataChannel, (a) => arrived.push(a), arriving);
  const say = (m: object) => channel.receive(JSON.stringify(m));
  return { channel, arrived, arriving, say, ...l };
}

describe("parseTransfer", () => {
  it("takes what the host sends and nothing else", () => {
    const begin = { t: "begin", kind: "file", name: "a", size: 3 };
    expect(parseTransfer(JSON.stringify(begin))).toEqual(begin);
    expect(parseTransfer('{"t":"end","state":"done"}')).toEqual({ t: "end", state: "done" });
    expect(parseTransfer('{"t":"cancel"}')).toEqual({ t: "cancel" });
    for (const bad of [
      new ArrayBuffer(1),
      "{",
      "null",
      '{"t":"end","state":"x"}',
      '{"t":"end"}',
      JSON.stringify({ ...begin, kind: "x" }),
      JSON.stringify({ ...begin, size: -1 }),
      JSON.stringify({ ...begin, size: 1.5 }),
      JSON.stringify({ ...begin, name: 1 }),
      '{"t":"begin"}',
    ]) {
      expect(parseTransfer(bad)).toBeNull();
    }
  });
});

describe("a lane", () => {
  it("sends in pieces and hears how it ended", async () => {
    const l = lane();
    const progress = vi.fn();
    const sent = l.send("file", "a.bin", blob(40_000), progress);
    const next = l.send("text", "", new Blob(["hallo"]));
    await vi.waitFor(() => expect(l.channel.pieces).toHaveLength(3));
    expect(l.channel.pieces.map((p) => p.byteLength)).toEqual([16384, 16384, 7232]);
    expect(progress).toHaveBeenLastCalledWith({ name: "a.bin", size: 40_000, done: 40_000 });
    // The next one waits until this one is answered.
    expect(l.channel.sent).toEqual([{ t: "begin", kind: "file", name: "a.bin", size: 40_000 }]);
    l.say({ t: "end", state: "done" });
    expect(await sent).toBe("done");
    await vi.waitFor(() => expect(l.channel.sent).toHaveLength(2));
    l.say({ t: "end", state: "failed" });
    expect(await next).toBe("failed");
  });

  it("waits while the browser holds much back", async () => {
    const l = lane();
    l.channel.bufferedAmount = 2 << 20;
    void l.send("file", "a", blob(5));
    await Promise.resolve();
    expect(l.channel.sent).toEqual([]);
    l.channel.bufferedAmount = 0;
    l.channel.dispatchEvent(new Event("bufferedamountlow"));
    await vi.waitFor(() => expect(l.channel.pieces).toHaveLength(1));
  });

  it("stops when the host refuses, and when the connection goes", async () => {
    const l = lane();
    let full = true;
    Object.defineProperty(l.channel, "bufferedAmount", {
      get: () => (full && l.channel.pieces.length > 0 ? 2 << 20 : 0),
    });
    const refused = l.send("file", "a", blob(100_000));
    await vi.waitFor(() => expect(l.channel.pieces).toHaveLength(1));
    l.say({ t: "end", state: "refused" });
    full = false;
    l.channel.dispatchEvent(new Event("bufferedamountlow"));
    expect(await refused).toBe("refused");
    await vi.waitFor(() => expect(l.channel.sent.at(-1)).toEqual({ t: "cancel" }));
    const cut = l.send("file", "b", blob(1));
    await vi.waitFor(() => expect(l.channel.sent.at(-1)).toMatchObject({ name: "b" }));
    l.channel.close();
    expect(await cut).toBe("closed");
    expect(await l.send("file", "c", blob(1))).toBe("closed");
  });

  it("gives up a file it cannot read", async () => {
    const l = lane();
    const gone = {
      size: 5,
      slice: () => ({ arrayBuffer: () => Promise.reject(new Error("gone")) }),
    } as unknown as Blob;
    expect(await l.send("file", "a", gone)).toBe("failed");
    expect(l.channel.sent.at(-1)).toEqual({ t: "cancel" });
  });

  it("hands over what arrived whole, and only that", async () => {
    const l = lane();
    l.say({ t: "begin", kind: "file", name: "a.txt", size: 5 });
    l.channel.receive(bytes(2).buffer);
    expect(l.arriving).toHaveBeenLastCalledWith({ name: "a.txt", size: 5, done: 2 });
    l.channel.receive(bytes(3).buffer);
    expect(l.arrived.map((a) => [a.kind, a.name, a.data.size])).toEqual([["file", "a.txt", 5]]);
    expect(l.channel.sent).toEqual([{ t: "end", state: "done" }]);
    // Cut off, too much, empty, and bytes nobody announced.
    l.say({ t: "begin", kind: "text", name: "", size: 5 });
    l.say({ t: "cancel" });
    l.say({ t: "begin", kind: "text", name: "", size: 1 });
    l.channel.receive(bytes(2).buffer);
    l.channel.receive(bytes(1).buffer);
    expect(l.arrived).toHaveLength(1);
    l.say({ t: "begin", kind: "text", name: "", size: 0 });
    expect(l.arrived.at(-1)).toMatchObject({ kind: "text" });
  });
});

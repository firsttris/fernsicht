import { describe, expect, it } from "vitest";

import { pairedSince } from "./pairing-pin";

const device = (key: string, paired_at: number) => ({
  name: key,
  key,
  view_only: false,
  paired_at,
});

describe("who paired", () => {
  it("is the new device, or a known one that paired again", () => {
    const before = [device("a", 1), device("b", 2)];
    expect(pairedSince(before, [...before, device("c", 3)])?.key).toBe("c");
    expect(pairedSince(before, [device("a", 1), device("b", 9)])?.key).toBe("b");
  });

  it("is nobody while nobody did, or one was removed", () => {
    const before = [device("a", 1), device("b", 2)];
    expect(pairedSince(before, before)).toBeUndefined();
    expect(pairedSince(before, [{ ...device("a", 1), view_only: true }])).toBeUndefined();
  });
});

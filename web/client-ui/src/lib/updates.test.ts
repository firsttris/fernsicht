import { describe, expect, it } from "vitest";

import { isNewer } from "./updates";

describe("isNewer", () => {
  it.each([
    ["0.1.10", "0.1.9", true],
    ["v1.0", "0.9.9", true],
    ["0.1.9.1", "0.1.9", true],
    ["0.1.9", "0.1.9", false],
    ["0.1.9", "0.1.9.0", false],
    ["0.1.8", "0.1.9", false],
    ["nightly", "0.1.9", false],
  ])("%s after %s: %s", (latest, current, newer) => {
    expect(isNewer({ latest, current })).toBe(newer);
  });
});

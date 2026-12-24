import { describe, expect, it } from "vitest";

import { secureUrl } from "./secure";

describe("secureUrl", () => {
  it("is the same page over HTTPS, on the same port", () => {
    expect(secureUrl({ secure: false, href: "http://192.168.178.87:47800/" })).toBe(
      "https://192.168.178.87:47800/",
    );
  });

  it("is nothing where the page is secure", () => {
    expect(secureUrl({ secure: true, href: "https://zentrale:47800/" })).toBeNull();
    expect(secureUrl({ secure: true, href: "http://localhost:47800/" })).toBeNull();
  });
});

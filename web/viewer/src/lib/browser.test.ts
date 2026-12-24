import { afterEach, describe, expect, it } from "vitest";

import { browserName, loadRemembered, prove, saveRemembered } from "./browser";

afterEach(() => localStorage.clear());

const REMEMBERED = { id: "web-1", secret: "07".repeat(32) };

describe("a remembered browser", () => {
  it("proves itself as the host expects", () => {
    // The same values as in crates/secure/src/browser.rs.
    expect(prove(REMEMBERED, "12.ab.cd", true, "v=0 offer")).toEqual({
      id: "web-1",
      challenge: "12.ab.cd",
      proof: "95c4191222fe73d6efd00bd6267f274e17bf7cd757518998ea52a5e8268e9065",
    });
  });

  it("is kept, forgotten, and nothing else is taken for it", () => {
    expect(loadRemembered()).toBeNull();
    saveRemembered(REMEMBERED);
    expect(loadRemembered()).toEqual(REMEMBERED);
    saveRemembered(null);
    expect(loadRemembered()).toBeNull();
    for (const bad of ["{", "1", '{"id":"a"}', '{"id":"a","secret":"xyz"}']) {
      localStorage.setItem("fernsicht.browser", bad);
      expect(loadRemembered()).toBeNull();
    }
  });
});

it("names browsers by what they are and run on", () => {
  const ua = (s: string) => browserName(`Mozilla/5.0 ${s}`);
  expect(ua("(X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0")).toBe("Firefox · Linux");
  expect(ua("(Windows NT 10.0) Chrome/141.0.0.0 Safari/537.36 Edg/141.0")).toBe("Edge · Windows");
  expect(ua("(Linux; Android 16) Chrome/141.0 Mobile Safari/537.36")).toBe("Chrome · Android");
  expect(ua("(iPhone; CPU iPhone OS 19_0 like Mac OS X) Version/19 Safari/604")).toBe(
    "Safari · iPhone",
  );
  expect(browserName("")).toBe("Browser");
});

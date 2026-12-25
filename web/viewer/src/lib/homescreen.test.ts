import { expect, it } from "vitest";

import { wantsHomeScreen } from "./homescreen";

it("offers the home screen where Safari has no fullscreen for pages", () => {
  // iPhone; iPad (has fullscreen); opened from the home screen; others.
  expect(wantsHomeScreen({ standalone: false, fullscreen: false })).toBe(true);
  expect(wantsHomeScreen({ standalone: false, fullscreen: true })).toBe(false);
  expect(wantsHomeScreen({ standalone: true, fullscreen: false })).toBe(false);
  expect(wantsHomeScreen({ standalone: undefined, fullscreen: false })).toBe(false);
});

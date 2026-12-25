import { afterEach, describe, expect, it } from "vitest";

import { chooseTheme, startTheme, theme, themeChoice } from "./theme";

afterEach(() => chooseTheme(null));

describe("theme", () => {
  it("is the system's until the user chooses, and remembers the choice", () => {
    startTheme();
    expect(themeChoice()).toBeNull();
    expect(document.documentElement.dataset.theme).toBe(theme());
    chooseTheme("light");
    expect(document.documentElement.dataset.theme).toBe("light");
    expect(localStorage.getItem("fernsicht.theme")).toBe("light");
    chooseTheme(null);
    expect(localStorage.getItem("fernsicht.theme")).toBeNull();
  });
});

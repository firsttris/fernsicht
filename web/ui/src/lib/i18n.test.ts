import { describe, expect, it } from "vitest";

import { chooseLanguage, language, languageChoice, languageOf, translator } from "./i18n";
import { formatMs, formatPercent } from "./utils";

const { t } = translator({
  Ton: "Sound",
  "{name} ist offline": "{name} is offline",
  "{a} an {b}": "to {b} from {a}",
} as const);

describe("language", () => {
  it("is German where the system prefers it, else English", () => {
    expect(languageOf(["de-AT", "en"])).toBe("de");
    expect(languageOf(["de"])).toBe("de");
    expect(languageOf(["en-GB", "de"])).toBe("en");
    expect(languageOf(["fr"])).toBe("en");
    expect(languageOf([])).toBe("en");
  });

  it("follows the choice before the system", () => {
    expect([language(), languageChoice()]).toEqual(["de", null]);
    chooseLanguage("en");
    expect([language(), languageChoice()]).toEqual(["en", "en"]);
    chooseLanguage(null);
    expect(language()).toBe("de");
  });
});

describe("translator", () => {
  it("says a text in the language, with its values in their places", () => {
    expect(t("Ton")).toBe("Ton");
    expect(t("{a} an {b}", { a: 1, b: 2 })).toBe("1 an 2");
    chooseLanguage("en");
    expect(t("Ton")).toBe("Sound");
    expect(t("{a} an {b}", { a: 1, b: 2 })).toBe("to 2 from 1");
    // A value is no template.
    expect(t("{name} ist offline", { name: "{name}" })).toBe("{name} is offline");
  });
});

it("writes numbers as the language does", () => {
  chooseLanguage("en");
  expect(formatMs(3_449, 1)).toBe("3.4 ms");
  expect(formatPercent(0.004)).toBe("0.4 %");
});

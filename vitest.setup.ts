import "@testing-library/jest-dom/vitest";
import { cleanup } from "@testing-library/react";
import { afterEach } from "vitest";

import { chooseLanguage } from "./web/ui/src/lib/i18n";

afterEach(() => {
  cleanup();
  chooseLanguage(null);
});

// The tests read the German interface; jsdom's browser is English.
Object.defineProperty(navigator, "languages", { value: ["de-DE"], configurable: true });

// jsdom lacks <dialog> methods.
HTMLDialogElement.prototype.showModal ??= function (this: HTMLDialogElement) {
  this.setAttribute("open", "");
};
HTMLDialogElement.prototype.close ??= function (this: HTMLDialogElement) {
  this.removeAttribute("open");
  this.dispatchEvent(new Event("close"));
};

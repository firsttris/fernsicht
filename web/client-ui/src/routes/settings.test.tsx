import { screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { DEFAULT_SETTINGS, loadSettings, saveSettings } from "../lib/api";
import { renderApp } from "../test-utils";

afterEach(() => {
  localStorage.clear();
  vi.restoreAllMocks();
});

describe("Einstellungen", () => {
  const group = (name: string) => within(screen.getByRole("radiogroup", { name }));

  it("starts with the host's size, automatic frame rate, bitrate and codec", async () => {
    await renderApp("/settings");
    expect(await screen.findByRole("radio", { name: "Wie der Host" })).toBeChecked();
    expect(group("Bildrate").getByRole("radio", { name: "Automatisch" })).toBeChecked();
    expect(group("Bitrate").getByRole("radio", { name: "Automatisch" })).toBeChecked();
    expect(group("Videoformat").getByRole("radio", { name: "Automatisch" })).toBeChecked();
  });

  it("keeps choices and resets them", async () => {
    const { user } = await renderApp("/settings");
    await user.click(await screen.findByRole("radio", { name: "720p" }));
    await user.click(screen.getByRole("radio", { name: "144 fps" }));
    await user.click(screen.getByRole("radio", { name: "50" }));
    await user.click(group("Videoformat").getByRole("radio", { name: "H.264" }));
    await user.click(screen.getByRole("radio", { name: "Flüssig" }));
    await user.click(screen.getByRole("switch", { name: "Mikrofon" }));
    expect(loadSettings()).toEqual({
      width: 1280,
      height: 720,
      fps: 144,
      bitrateMbit: 50,
      codec: "h264",
      smooth: true,
      microphone: true,
    });
    await user.click(screen.getByRole("radio", { name: "Wie der Host" }));
    expect(loadSettings()).toMatchObject({ width: 0, height: 0 });
    await user.click(screen.getByRole("button", { name: "Auf Standard zurücksetzen" }));
    expect(loadSettings()).toEqual(DEFAULT_SETTINGS);
    expect(group("Bildrate").getByRole("radio", { name: "Automatisch" })).toBeChecked();
  });

  it("switches between its tabs, with the keyboard too", async () => {
    const { router, user } = await renderApp("/settings");
    await user.click(await screen.findByRole("tab", { name: "App" }));
    expect(await screen.findByRole("radiogroup", { name: "Design" })).toBeInTheDocument();
    expect(router.state.location.search).toEqual({ tab: "app" });
    await user.keyboard("{ArrowLeft}");
    expect(await screen.findByRole("radiogroup", { name: "Auflösung" })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "Bild und Verbindung" })).toHaveFocus();
  });

  it("changes between light and dark, here and in the navigation", async () => {
    const { user } = await renderApp("/settings?tab=app");
    await user.click(await screen.findByRole("radio", { name: "Hell" }));
    expect(document.documentElement.dataset.theme).toBe("light");
    await user.click(screen.getByRole("button", { name: "Dunkles Design" }));
    expect(document.documentElement.dataset.theme).toBe("dark");
    expect(screen.getByRole("radio", { name: "Dunkel" })).toBeChecked();
  });

  it("speaks English when chosen, and keeps it", async () => {
    const { user } = await renderApp("/settings?tab=app");
    await user.click(await screen.findByRole("radio", { name: "English" }));
    expect(await screen.findByRole("heading", { name: "Settings" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Devices" })).toBeInTheDocument();
    expect(document.documentElement.lang).toBe("en");
    expect(localStorage.getItem("fernsicht.language")).toBe("en");
    await user.click(
      within(screen.getByRole("radiogroup", { name: "Language" })).getByRole("radio", {
        name: "As the system",
      }),
    );
    expect(await screen.findByRole("heading", { name: "Einstellungen" })).toBeInTheDocument();
    expect(localStorage.getItem("fernsicht.language")).toBeNull();
  });

  it("survives broken or unavailable storage", () => {
    localStorage.setItem("fernsicht.settings", "{not json");
    expect(loadSettings()).toEqual(DEFAULT_SETTINGS);
    localStorage.setItem("fernsicht.settings", JSON.stringify({ fps: 30, odd: 1, width: 7 }));
    // Settings saved before the codec choice existed: automatic.
    expect(loadSettings()).toMatchObject({ fps: 30, width: 7, height: 0, codec: "auto" });
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("quota");
    });
    expect(() => saveSettings(DEFAULT_SETTINGS)).not.toThrow();
  });
});

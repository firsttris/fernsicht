import { screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { renderApp } from "../test-utils";

afterEach(() => vi.restoreAllMocks());

describe("App-Layout", () => {
  it("highlights the active section", async () => {
    await renderApp("/devices");
    const nav = screen.getByRole("navigation", { name: "Hauptnavigation" });
    expect(nav.querySelector('a[href="/devices"]')).toHaveClass("bg-secondary");
    expect(nav.querySelector('a[href="/settings"]')).not.toHaveClass("bg-secondary");
  });

  it("navigates to the settings; every section leads to a finished page", async () => {
    const { router, user } = await renderApp("/devices");
    const nav = screen.getByRole("navigation", { name: "Hauptnavigation" });
    const labels = within(nav)
      .getAllByRole("link")
      .map((a) => a.textContent);
    expect(labels).toEqual(["Geräte", "Einstellungen"]);
    await user.click(screen.getByRole("link", { name: "Einstellungen" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/settings"));
    expect(screen.getByRole("heading", { level: 1, name: "Einstellungen" })).toBeInTheDocument();
  });

  it("shows this machine's id and code", async () => {
    await renderApp("/devices");
    expect(await screen.findByText("482 913 057")).toBeInTheDocument();
    expect(screen.getByText("Code: k7f-2qx")).toBeInTheDocument();
  });

  it("copies id and code to the clipboard", async () => {
    const { user } = await renderApp("/devices");
    const writeText = vi.spyOn(navigator.clipboard, "writeText").mockResolvedValue();
    await user.click(await screen.findByRole("button", { name: "ID und Code kopieren" }));
    expect(writeText).toHaveBeenCalledWith("482 913 057 · k7f-2qx");
    expect(await screen.findByRole("button", { name: "Kopiert" })).toBeInTheDocument();
    await waitFor(
      () => expect(screen.getByRole("button", { name: "ID und Code kopieren" })).toBeVisible(),
      { timeout: 3000 },
    );
  });

  it("survives a clipboard that refuses", async () => {
    const { user } = await renderApp("/devices");
    vi.spyOn(navigator.clipboard, "writeText").mockRejectedValue(new Error("denied"));
    await user.click(await screen.findByRole("button", { name: "ID und Code kopieren" }));
    expect(screen.getByRole("button", { name: "ID und Code kopieren" })).toBeInTheDocument();
  });
});

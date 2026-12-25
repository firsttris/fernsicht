import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import { demoStats } from "../demo";
import type { SessionViewProps } from "./session-view";
import { SessionView } from "./session-view";

function setup(props: Partial<SessionViewProps> = {}) {
  const onModeChange = vi.fn();
  const onDisconnect = vi.fn();
  render(
    <SessionView
      session={{ deviceName: "zentrale", width: 2560, height: 1440, encrypted: true }}
      stats={demoStats(1)}
      mode="desktop"
      onModeChange={onModeChange}
      onDisconnect={onDisconnect}
      {...props}
    />,
  );
  return { onModeChange, onDisconnect, user: userEvent.setup() };
}

describe("SessionView", () => {
  it("shows the device, connection path and a placeholder video", () => {
    setup();
    expect(screen.getByText("zentrale")).toBeInTheDocument();
    expect(screen.getByText("verschlüsselt")).toBeInTheDocument();
    expect(screen.getByText("Videostream von „zentrale“ – 2560 × 1440")).toBeInTheDocument();
  });

  it("does not call an unencrypted session encrypted", () => {
    setup({
      session: { deviceName: "x", width: 1, height: 1, encrypted: false },
    });
    expect(screen.queryByText(/verschlüsselt/)).not.toBeInTheDocument();
  });

  it("puts the toolbar away by a button and by a finger on the picture, and brings it back", async () => {
    const { user } = setup({ overVideo: true });
    await user.click(screen.getByRole("button", { name: "Leiste ausblenden" }));
    expect(screen.queryByRole("toolbar")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Leiste einblenden" }));
    expect(screen.getByRole("toolbar")).toBeInTheDocument();
    const picture = screen.getByText(/Videostream von/);
    fireEvent.pointerDown(picture, { pointerType: "mouse" });
    expect(screen.getByRole("toolbar")).toBeInTheDocument();
    fireEvent.pointerDown(picture, { pointerType: "touch" });
    expect(screen.queryByRole("toolbar")).not.toBeInTheDocument();
  });

  it("marks the active mode and reports changes", async () => {
    const { onModeChange, user } = setup();
    expect(screen.getByRole("button", { name: "Desktop" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("button", { name: "Gaming" })).toHaveAttribute("aria-pressed", "false");
    await user.click(screen.getByRole("button", { name: "Gaming" }));
    expect(onModeChange).toHaveBeenCalledWith("gaming");
  });

  it("the toolbar can be used with the keyboard", async () => {
    const onSendKeys = vi.fn();
    const { user } = setup({ onSendKeys });
    // Strg+Alt+T takes the keyboard into the toolbar.
    await user.keyboard("{Control>}{Alt>}t{/Alt}{/Control}");
    expect(screen.getByRole("button", { name: "Desktop" })).toHaveFocus();
    // The menu: opened from the keyboard, the focus goes in; arrows move;
    // Esc goes back to the button.
    const menuButton = screen.getByRole("button", { name: "Tasten senden" });
    menuButton.focus();
    await user.keyboard("{ArrowDown}");
    const items = screen.getAllByRole("menuitem");
    expect(items[0]).toHaveFocus();
    await user.keyboard("{ArrowDown}");
    expect(items[1]).toHaveFocus();
    await user.keyboard("{ArrowUp}{ArrowUp}");
    expect(items.at(-1)).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(menuButton).toHaveFocus();
    await user.keyboard("{Enter}");
    await user.keyboard("{Enter}");
    expect(onSendKeys).toHaveBeenCalledWith([29, 56, 111]);
    expect(menuButton).toHaveFocus();
    // Esc in the toolbar gives the keyboard back.
    await user.keyboard("{Escape}");
    expect(document.body).toHaveFocus();
  });

  it("a click on the toolbar leaves the focus where it was", () => {
    setup();
    const desktop = screen.getByRole("button", { name: "Desktop" });
    const notPrevented = fireEvent.mouseDown(desktop);
    expect(notPrevented).toBe(false);
  });

  it("sends key combinations from the menu", async () => {
    const onSendKeys = vi.fn();
    const { user } = setup({ onSendKeys });
    const button = screen.getByRole("button", { name: "Tasten senden" });
    expect(button).toHaveAttribute("aria-expanded", "false");
    await user.click(button);
    await user.click(screen.getByRole("menuitem", { name: "Strg+Alt+Entf" }));
    expect(onSendKeys).toHaveBeenCalledWith([29, 56, 111]);
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    // Esc and a click elsewhere close it without sending.
    await user.click(button);
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    await user.click(button);
    await user.click(screen.getByText("zentrale"));
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(onSendKeys).toHaveBeenCalledOnce();
  });

  it("switches between the host's monitors", async () => {
    const onSelectMonitor = vi.fn();
    const monitors = {
      current: 0,
      list: [
        { name: "DP-2", width: 2560, height: 1440 },
        { name: "DP-1", width: 1920, height: 1080 },
      ],
    };
    const { user } = setup({ monitors, onSelectMonitor });
    await user.click(screen.getByRole("button", { name: "Bildschirm wählen" }));
    expect(
      screen.getByRole("menuitemradio", { name: /Bildschirm 1 · DP-2 · 2560×1440/ }),
    ).toHaveAttribute("aria-checked", "true");
    await user.click(screen.getByRole("menuitemradio", { name: /Bildschirm 2 · DP-1/ }));
    expect(onSelectMonitor).toHaveBeenCalledWith(1);
  });

  it("offers no monitor menu for a single monitor", () => {
    setup({
      monitors: { current: 0, list: [{ name: "DP-1", width: 1920, height: 1080 }] },
      onSelectMonitor: vi.fn(),
    });
    expect(screen.queryByRole("button", { name: "Bildschirm wählen" })).not.toBeInTheDocument();
  });

  it("offers the on-screen keyboard, the touch mode and a way out of the zoom", async () => {
    const onShowKeyboard = vi.fn();
    const onTouchModeChange = vi.fn();
    const onResetZoom = vi.fn();
    const { user } = setup({
      onShowKeyboard,
      touchMode: "direct",
      onTouchModeChange,
      zoomed: true,
      onResetZoom,
    });
    await user.click(screen.getByRole("button", { name: "Bildschirmtastatur" }));
    expect(onShowKeyboard).toHaveBeenCalledOnce();
    const pad = screen.getByRole("button", { name: "Touchpad-Modus" });
    expect(pad).toHaveAttribute("aria-pressed", "false");
    await user.click(pad);
    expect(onTouchModeChange).toHaveBeenCalledWith("trackpad");
    await user.click(screen.getByRole("button", { name: "Zoom zurücksetzen" }));
    expect(onResetZoom).toHaveBeenCalledOnce();
    cleanup();
    setup({ touchMode: "trackpad", onTouchModeChange, zoomed: false, onResetZoom });
    expect(screen.getByRole("button", { name: "Touchpad-Modus" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    expect(screen.queryByRole("button", { name: "Zoom zurücksetzen" })).not.toBeInTheDocument();
  });

  it("has no keys menu or fullscreen button without a handler", () => {
    setup();
    expect(screen.queryByRole("button", { name: "Tasten senden" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Vollbild" })).not.toBeInTheDocument();
  });

  it("asks for fullscreen and back", async () => {
    const onFullscreenChange = vi.fn();
    const { user } = setup({ onFullscreenChange });
    await user.click(screen.getByRole("button", { name: "Vollbild" }));
    expect(onFullscreenChange).toHaveBeenLastCalledWith(true);
    cleanup();
    setup({ onFullscreenChange, fullscreen: true });
    const leave = screen.getByRole("button", { name: "Vollbild verlassen" });
    // The name says what it does; "pressed" on top would say the opposite.
    expect(leave).not.toHaveAttribute("aria-pressed");
    await user.click(leave);
    expect(onFullscreenChange).toHaveBeenLastCalledWith(false);
  });

  it("disconnects", async () => {
    const { onDisconnect, user } = setup();
    await user.click(screen.getByRole("button", { name: "Trennen" }));
    expect(onDisconnect).toHaveBeenCalledOnce();
  });

  it("stays above the on-screen keyboard", () => {
    setup({ visible: { top: 40, height: 300 } });
    const page = screen.getByRole("toolbar").closest<HTMLElement>(".h-dvh")!;
    expect(page).toHaveStyle({ height: "300px", transform: "translateY(40px)" });
  });

  it("toggles sound", async () => {
    const { user } = setup();
    const mute = screen.getByRole("button", { name: "Stummschalten" });
    expect(mute).toHaveAttribute("aria-pressed", "false");
    expect(mute).toHaveAttribute("title", "Stummschalten");
    await user.click(mute);
    // The name stays, the state says it.
    expect(mute).toHaveAccessibleName("Stummschalten");
    expect(mute).toHaveAttribute("aria-pressed", "true");
  });

  it("names every icon for the mouse, too", () => {
    setup({ onShowKeyboard: () => {}, onSendKeys: () => {}, onFullscreenChange: () => {} });
    for (const button of within(screen.getByRole("toolbar")).getAllByRole("button")) {
      if (!button.textContent) expect(button.title).toBe(button.getAttribute("aria-label"));
    }
  });

  it("follows the sound switched elsewhere", () => {
    setup({ muted: true });
    const pressed = () =>
      screen.getByRole("button", { name: "Stummschalten" }).getAttribute("aria-pressed");
    expect(pressed()).toBe("true");
    cleanup();
    setup({ muted: false });
    expect(pressed()).toBe("false");
  });

  it("hides and restores toolbar and overlay with Strg+Alt+F", () => {
    setup();
    expect(screen.getByRole("toolbar")).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "f", ctrlKey: true, altKey: true });
    expect(screen.queryByRole("toolbar")).not.toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Latenz" })).not.toBeInTheDocument();
    fireEvent.keyDown(window, { key: "F", ctrlKey: true, altKey: true });
    expect(screen.getByRole("toolbar")).toBeInTheDocument();
  });

  it("ignores F without both modifiers", () => {
    setup();
    fireEvent.keyDown(window, { key: "f", ctrlKey: true });
    fireEvent.keyDown(window, { key: "f" });
    expect(screen.getByRole("toolbar")).toBeInTheDocument();
  });

  it("shows no overlay until stats arrive, and renders a custom video surface", () => {
    setup({ stats: undefined, children: <canvas aria-label="Stream" /> });
    expect(screen.queryByRole("region", { name: "Latenz" })).not.toBeInTheDocument();
    expect(screen.getByLabelText("Stream")).toBeInTheDocument();
    expect(screen.queryByText(/Videostream von/)).not.toBeInTheDocument();
  });

  it("labels every icon-only button", () => {
    setup({
      monitors: {
        current: 0,
        list: [
          { name: "DP-2", width: 2560, height: 1440 },
          { name: "DP-1", width: 2560, height: 1440 },
        ],
      },
      onSelectMonitor: vi.fn(),
      onSendKeys: vi.fn(),
      onFullscreenChange: vi.fn(),
    });
    for (const name of ["Bildschirm wählen", "Tasten senden", "Stummschalten", "Vollbild"]) {
      expect(screen.getByRole("button", { name })).toBeInTheDocument();
    }
  });
});

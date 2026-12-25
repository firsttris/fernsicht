import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import { TailnetInfo, ViewerAddress, qrPath } from "./reach";

const lan = "http://192.168.178.87:47800";
const tailnet = "https://zentrale.tail1234.ts.net:47800";

describe("Where a browser opens this computer", () => {
  it("shows the code for home, and for away on request", async () => {
    const user = userEvent.setup();
    render(<ViewerAddress viewer={{ lan, tailnet }} />);
    const atHome = screen.getByRole("img", { name: `QR-Code mit ${lan}` });
    const path = atHome.querySelector("path")!.getAttribute("d");
    await user.click(screen.getByText("Unterwegs"));
    const away = screen.getByRole("img", { name: `QR-Code mit ${tailnet}` });
    expect(away.querySelector("path")!.getAttribute("d")).not.toBe(path);
    expect(screen.getByText(tailnet)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Adresse kopieren" }));
    expect(await navigator.clipboard.readText()).toBe(tailnet);
  });

  it("offers no choice where there is only one address", () => {
    render(<ViewerAddress viewer={{ lan: null, tailnet }} />);
    expect(screen.getByText(tailnet)).toBeInTheDocument();
    expect(screen.queryByText("Zu Hause")).not.toBeInTheDocument();
  });

  it("draws the dark modules", () => {
    expect(
      qrPath([
        [true, false],
        [false, true],
      ]),
    ).toBe("M0 0h1v1h-1zM1 1h1v1h-1z");
  });

  it("says how to get rid of the warning until there is a certificate", () => {
    const at = { name: "zentrale.tail1234.ts.net", address: "100.101.102.103" };
    const { rerender } = render(<TailnetInfo tailnet={{ ...at, https: false }} />);
    expect(screen.getByText(/HTTPS Certificates/)).toBeInTheDocument();
    rerender(<TailnetInfo tailnet={{ ...at, https: true }} />);
    expect(screen.getByText(/ohne Warnung\.$/)).toBeInTheDocument();
    rerender(<TailnetInfo tailnet={null} />);
    expect(screen.getByText("Läuft auf diesem Rechner nicht.")).toBeInTheDocument();
  });
});

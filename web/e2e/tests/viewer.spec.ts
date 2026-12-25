import { expect, test } from "@playwright/test";

import { VIEWER, expectAccessible, expectNoHorizontalScroll, openLatency } from "./helpers";

test.describe("Web-Viewer", () => {
  test("connect from a shared link in gaming mode", async ({ page }) => {
    await page.goto(`${VIEWER}/?id=214776390`);
    const form = page.getByRole("form", { name: "Mit einem Rechner verbinden" });
    await expect(form.getByLabel("Geräte-ID")).toHaveValue("214 776 390");
    const connect = form.getByRole("button", { name: "Verbinden" });
    await expect(connect).toBeDisabled();

    await form.getByLabel("Einmal-Code").fill("K7F-2QX");
    await expect(form.getByLabel("Einmal-Code")).toHaveValue("k7f-2qx");
    await form.getByText("Gaming", { exact: true }).click();
    await connect.click();

    await expect(page).toHaveURL(/\/session\/214776390\?mode=gaming$/);
    await expect(page.getByText("zentrale", { exact: true })).toBeVisible();
    await openLatency(page);
  });

  test("disconnect returns to the form with the id kept", async ({ page }) => {
    await page.goto(`${VIEWER}/session/903118452`);
    await page.getByRole("button", { name: "Trennen" }).click();
    await expect(page.getByLabel("Geräte-ID")).toHaveValue("903 118 452");
  });

  test("the form is accessible and fits a phone", async ({ page }) => {
    await page.goto(VIEWER);
    await expect(page.getByRole("form")).toBeVisible();
    await expectAccessible(page);
    await expectNoHorizontalScroll(page);
  });

  test("can be installed as an app, with its icons", async ({ page, request }) => {
    await page.goto(VIEWER);
    const href = await page.locator('link[rel="manifest"]').getAttribute("href");
    const manifest = await (await request.get(new URL(href!, VIEWER).href)).json();
    expect(manifest).toMatchObject({ name: "Fernsicht", display: "standalone", start_url: "/" });
    const touch = await page.locator('link[rel="apple-touch-icon"]').getAttribute("href");
    const icons = [touch!, ...manifest.icons.map((i: { src: string }) => i.src)];
    for (const icon of icons) {
      const answer = await request.get(new URL(icon, VIEWER).href);
      expect(answer.headers()["content-type"], icon).toBe("image/png");
    }
  });

  test("the session view is accessible and fits the screen", async ({ page }) => {
    await page.goto(`${VIEWER}/session/214776390`);
    await expect(page.getByRole("toolbar")).toBeVisible();
    await expectAccessible(page);
    await expectNoHorizontalScroll(page);
    // Toolbar and its buttons stay on screen, also with little height.
    const bar = await page.getByRole("toolbar").boundingBox();
    const view = page.viewportSize()!;
    expect(bar!.y + bar!.height).toBeLessThanOrEqual(view.height);
    await expect(page.getByRole("button", { name: "Trennen" })).toBeInViewport();
    // So does the whole picture.
    const picture = await page.getByText(/Videostream von/).boundingBox();
    expect(picture!.y + picture!.height).toBeLessThanOrEqual(view.height);
    expect(await page.evaluate(() => document.documentElement.scrollHeight)).toBe(view.height);
  });
});

test.describe("in an English browser", () => {
  test.use({ locale: "en-GB" });

  test("the viewer speaks English", async ({ page }) => {
    await page.goto(VIEWER);
    await expect(page.getByRole("heading", { name: "Connect to a computer" })).toBeVisible();
    await expect(page.locator("html")).toHaveAttribute("lang", "en");
    await expectNoHorizontalScroll(page);
  });
});

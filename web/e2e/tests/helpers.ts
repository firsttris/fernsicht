import AxeBuilder from "@axe-core/playwright";
import { type Page, expect } from "@playwright/test";

export const CLIENT = "http://localhost:4301";
export const VIEWER = "http://localhost:4302";

/** No serious or critical WCAG 2.1 AA violations on the current page. */
export async function expectAccessible(page: Page) {
  const results = await new AxeBuilder({ page })
    .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"])
    .analyze();
  const serious = results.violations
    .filter((v) => v.impact === "serious" || v.impact === "critical")
    .map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(", ")}`);
  expect(serious).toEqual([]);
}

/** The page never scrolls sideways (phone layouts). */
export async function expectNoHorizontalScroll(page: Page) {
  const overflow = await page.evaluate(
    () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
  );
  expect(overflow).toBeLessThanOrEqual(0);
}

/** The latency panel, opened where it starts closed (touch screens). */
export async function openLatency(page: Page) {
  const button = page.getByRole("button", { name: "Latenz anzeigen" });
  if ((await button.getAttribute("aria-pressed")) === "false") await button.click();
  const panel = page.getByRole("region", { name: "Latenz" });
  await expect(panel).toBeVisible();
  return panel;
}

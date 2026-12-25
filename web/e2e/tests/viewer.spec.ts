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

test.describe("with a host", () => {
  const info = { name: "zentrale", pairing: true, busy: false };

  test("a host that stops answering keeps its form", async ({ page }) => {
    let up = true;
    await page.route("**/api/info", (route) =>
      up ? route.fulfill({ json: info }) : route.abort("connectionrefused"),
    );
    await page.goto(VIEWER);
    await page.getByLabel("PIN").fill("4829");
    up = false;
    await expect(page.getByRole("status")).toContainText("zentrale antwortet gerade nicht");
    await expect(page.getByLabel("PIN")).toHaveValue("4829");
    await expectAccessible(page);
    up = true;
    await expect(page.getByRole("status")).toHaveCount(0);
  });

  test("a session that never connects names what is in the way", async ({ page }) => {
    await page.route("**/api/info", (route) => route.fulfill({ json: info }));
    // An answer from this browser's own WebRTC, without a way to it.
    await page.route("**/api/connect", async (route) => {
      const { offer } = route.request().postDataJSON();
      const answer = await page.evaluate(async (offer) => {
        const pc = new RTCPeerConnection();
        await pc.setRemoteDescription(offer);
        const answer = await pc.createAnswer();
        return { type: answer.type, sdp: answer.sdp };
      }, offer);
      await route.fulfill({ json: { answer, width: 1920, height: 1080, fps: 60 } });
    });
    await page.goto(VIEWER);
    await page.getByLabel("PIN").fill("482913");
    await page.getByRole("button", { name: "Verbinden" }).click();
    await expect(page.getByRole("status")).toContainText("Verbindung wird aufgebaut");
    await expect(page.getByRole("heading", { name: /Keine Verbindung mit zentrale/ })).toBeVisible({
      timeout: 20_000,
    });
    await expect(page.getByRole("alert")).toContainText("UDP");
    await expectAccessible(page);
  });
});

test.describe("clipboard and files", () => {
  test.use({ permissions: ["clipboard-read", "clipboard-write"] });

  test("go both ways through a real browser", async ({ page }) => {
    await page.route("**/api/info", (route) =>
      route.fulfill({ json: { name: "zentrale", pairing: true, busy: false } }),
    );
    // The host is a second peer in the page: it notes what arrives, in
    // order, and answers each transfer.
    await page.route("**/api/connect", async (route) => {
      const { offer } = route.request().postDataJSON();
      const answer = await page.evaluate(async (offer) => {
        const pc = new RTCPeerConnection();
        const log: string[] = [];
        const lanes: Record<string, RTCDataChannel> = {};
        Object.assign(window, { host: { pc, log, lanes } });
        pc.ondatachannel = ({ channel }) => {
          lanes[channel.label] = channel;
          channel.binaryType = "arraybuffer";
          let left = 0;
          channel.onmessage = ({ data }) => {
            if (typeof data === "string") {
              const m = JSON.parse(data);
              if (m.t === "k") log.push(`key ${m.c} ${m.p}`);
              if (m.t !== "begin") return;
              log.push(`${m.kind} ${m.name}`);
              left = m.size;
            } else {
              left -= data.byteLength;
              if (left > 0) return;
              if (channel.label === "clipboard") log.push(new TextDecoder().decode(data));
              channel.send('{"t":"end","state":"done"}');
            }
          };
        };
        // One way to it is enough, and gathering may not end at all.
        const reachable = new Promise((found) => pc.addEventListener("icecandidate", found));
        await pc.setRemoteDescription(offer);
        await pc.setLocalDescription(await pc.createAnswer());
        await reachable;
        return { type: "answer", sdp: pc.localDescription!.sdp };
      }, offer);
      await route.fulfill({ json: { answer, width: 1920, height: 1080, fps: 60 } });
    });
    type Fake = { host: { log: string[]; lanes: Record<string, RTCDataChannel> } };
    const log = () => page.evaluate(() => (window as unknown as Fake).host.log);
    const fromHost = (lane: string, kind: string, name: string, text: string) =>
      page.evaluate(
        ([lane, kind, name, text]) => {
          const channel = (window as unknown as Fake).host.lanes[lane!]!;
          const data = new TextEncoder().encode(text);
          channel.send(JSON.stringify({ t: "begin", kind, name, size: data.length }));
          channel.send(data);
        },
        [lane, kind, name, text],
      );
    await page.goto(VIEWER);
    await page.getByLabel("PIN").fill("482913");
    await page.getByRole("button", { name: "Verbinden" }).click();
    await expect
      .poll(() => page.evaluate(() => Object.keys((window as unknown as Fake).host?.lanes ?? {})))
      .toContain("files");

    // The clipboard is there before the V.
    await page.evaluate(() => navigator.clipboard.writeText("Grüße"));
    await page.keyboard.press("Control+KeyV");
    await expect
      .poll(log)
      .toEqual(["key 29 true", "text ", "Grüße", "key 47 true", "key 47 false", "key 29 false"]);

    await fromHost("clipboard", "text", "", "vom Host");
    await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe("vom Host");

    const download = page.waitForEvent("download");
    await fromHost("files", "file", "bericht.txt", "Inhalt");
    expect((await download).suggestedFilename()).toBe("bericht.txt");

    const chooser = page.waitForEvent("filechooser");
    await page.getByRole("button", { name: "Dateien senden" }).click();
    const file = { name: "foto.png", mimeType: "image/png", buffer: Buffer.alloc(100_000) };
    await (await chooser).setFiles(file);
    await expect(page.getByText("„foto.png“ liegt auf dem Host im Download-Ordner")).toBeVisible();
    await expectAccessible(page);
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

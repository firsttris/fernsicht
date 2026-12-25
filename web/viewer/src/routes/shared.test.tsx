/** The clipboard and files of a session, from the page's side. */
import { act, cleanup, createEvent, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

import { currentSession } from "../lib/host";
import { FakePeerConnection, installFakes } from "../test-rtc";
import { renderViewer } from "../test-utils";

let viewOnly = false;

beforeEach(() => {
  viewOnly = false;
  installFakes((path) =>
    path === "/api/info"
      ? { status: 200, body: { name: "zentrale", pairing: true, busy: false } }
      : {
          status: 200,
          body: { answer: { type: "answer", sdp: "v=0" }, width: 1, height: 1, fps: 60, viewOnly },
        },
  );
});

afterEach(() => {
  currentSession()?.close();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

async function connected() {
  const view = await renderViewer("/");
  await view.user.type(await screen.findByLabelText("PIN"), "482913");
  await view.user.click(screen.getByRole("button", { name: "Verbinden" }));
  const screenEl = await screen.findByTestId("remote-screen");
  const pc = FakePeerConnection.last!;
  const done = (lane: "clipboard" | "files", state = "done") =>
    act(() => pc.lane(lane).receive(JSON.stringify({ t: "end", state })));
  const keys = () => pc.channel.sent.filter((m) => m.t === "k").map((m) => [m.c, m.p]);
  return { ...view, pc, screenEl, done, keys };
}

const V = { code: "KeyV", key: "v", ctrlKey: true };

function paste(text: string) {
  const e = createEvent.paste(document.body, {
    clipboardData: { getData: () => text, files: [] },
  });
  fireEvent(document.body, e);
}

it("brings the clipboard to the host before the paste key", async () => {
  const { pc, keys, done } = await connected();
  const down = createEvent.keyDown(document.body, V);
  fireEvent(document.body, down);
  expect(down.defaultPrevented).toBe(false);
  paste("Grüße");
  fireEvent.keyUp(document.body, V);
  await waitFor(() => expect(pc.lane("clipboard").pieces).toHaveLength(1));
  expect(pc.lane("clipboard").sent).toEqual([{ t: "begin", kind: "text", name: "", size: 7 }]);
  expect(keys()).toEqual([]);
  done("clipboard");
  await waitFor(() =>
    expect(keys()).toEqual([
      [47, true],
      [47, false],
    ]),
  );
  // The same again: the host has it.
  fireEvent.keyDown(document.body, V);
  paste("Grüße");
  await waitFor(() => expect(keys()).toHaveLength(3));
  expect(pc.lane("clipboard").sent).toHaveLength(1);
});

it("sends the paste key alone when the browser pastes nothing", async () => {
  const { keys } = await connected();
  fireEvent.keyDown(document.body, V);
  expect(keys()).toEqual([]);
  await waitFor(() => expect(keys()).toEqual([[47, true]]));
});

it("puts what is copied on the host on the clipboard here, with the next click if need be", async () => {
  const { pc, screenEl } = await connected();
  const writeText = vi
    .spyOn(navigator.clipboard, "writeText")
    .mockRejectedValueOnce(new Error("no click"))
    .mockResolvedValue();
  // Of jsdom's realm, as a browser's are of the page's.
  const abc = new ArrayBuffer(3);
  new Uint8Array(abc).set([97, 98, 99]);
  act(() => {
    pc.lane("clipboard").receive('{"t":"begin","kind":"text","name":"","size":3}');
    pc.lane("clipboard").receive(abc);
  });
  await waitFor(() => expect(writeText).toHaveBeenCalledTimes(1));
  await act(async () => {});
  fireEvent.pointerUp(screenEl);
  await waitFor(() => expect(writeText).toHaveBeenCalledTimes(2));
  expect(writeText).toHaveBeenLastCalledWith("abc");
});

it("sends dropped files and says how they went", async () => {
  const { pc, screenEl, done } = await connected();
  const drop = (name: string) =>
    fireEvent.drop(screenEl, { dataTransfer: { files: [new File(["hallo"], name)] } });
  drop("a.txt");
  await waitFor(() =>
    expect(pc.lane("files").sent).toEqual([{ t: "begin", kind: "file", name: "a.txt", size: 5 }]),
  );
  expect(await screen.findByText("„a.txt“ wird gesendet: 100 %")).toBeInTheDocument();
  done("files");
  expect(
    await screen.findByText("„a.txt“ liegt auf dem Host im Download-Ordner"),
  ).toBeInTheDocument();
  drop("b.txt");
  await waitFor(() => expect(pc.lane("files").pieces).toHaveLength(2));
  done("files", "failed");
  expect(await screen.findByText(/„b.txt“ kam nicht an. Der Host konnte/)).toBeInTheDocument();
});

it("sends a dropped folder's files with their way there, until the host refuses", async () => {
  const { pc, screenEl, done } = await connected();
  const file = (fullPath: string) => ({
    isDirectory: false,
    name: fullPath.split("/").at(-1),
    fullPath,
    file: (ok: (f: File) => void) => ok(new File(["x"], "x")),
  });
  // Browsers hand a folder out in parts, the last one empty.
  const folder = (fullPath: string, ...parts: object[][]) => ({
    isDirectory: true,
    name: fullPath.split("/").at(-1),
    fullPath,
    createReader: () => ({ readEntries: (ok: (e: object[]) => void) => ok(parts.shift() ?? []) }),
  });
  const photos = folder(
    "/Fotos",
    [file("/Fotos/b.jpg")],
    [folder("/Fotos/2024", [file("/Fotos/2024/a.jpg")]), file("/Fotos/c.jpg")],
  );
  fireEvent.drop(screenEl, {
    dataTransfer: { files: [], items: [{ webkitGetAsEntry: () => photos }] },
  });
  const names = () => pc.lane("files").sent.map((m) => m.name);
  await waitFor(() => expect(names()).toEqual(["Fotos/2024/a.jpg"]));
  done("files");
  await waitFor(() => expect(names()).toEqual(["Fotos/2024/a.jpg", "Fotos/b.jpg"]));
  done("files", "refused");
  expect(await screen.findByText(/nimmt von diesem Browser keine Dateien/)).toBeInTheDocument();
  expect(names()).toHaveLength(2);
});

it("saves a file from the host", async () => {
  const { pc } = await connected();
  const createObjectURL = vi.fn(() => "blob:x");
  vi.stubGlobal("URL", Object.assign(URL, { createObjectURL, revokeObjectURL: () => {} }));
  const saved: string[] = [];
  vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (
    this: HTMLAnchorElement,
  ) {
    saved.push(this.download);
  });
  act(() => {
    pc.lane("files").receive('{"t":"begin","kind":"file","name":"c.pdf","size":2}');
    pc.lane("files").receive(new ArrayBuffer(1));
  });
  expect(await screen.findByText("„c.pdf“ kommt vom Host: 50 %")).toBeInTheDocument();
  act(() => pc.lane("files").receive(new ArrayBuffer(1)));
  expect(await screen.findByText("„c.pdf“ ist im Download-Ordner")).toBeInTheDocument();
  expect(saved).toEqual(["c.pdf"]);
});

it("offers files and clipboard in the toolbar, not to who only watches", async () => {
  const first = await connected();
  const text = { types: ["text/plain"], getType: () => Promise.resolve(new Blob(["x"])) };
  vi.spyOn(navigator.clipboard, "read").mockResolvedValue([text as unknown as ClipboardItem]);
  await first.user.click(screen.getByRole("button", { name: "Zwischenablage senden" }));
  await waitFor(() => expect(first.pc.lane("clipboard").pieces).toHaveLength(1));
  const click = vi.spyOn(HTMLInputElement.prototype, "click").mockImplementation(() => {});
  await first.user.click(screen.getByRole("button", { name: "Dateien senden" }));
  expect(click).toHaveBeenCalled();
  currentSession()?.close();
  cleanup();
  viewOnly = true;
  await connected();
  expect(screen.queryByRole("button", { name: "Dateien senden" })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Zwischenablage senden" })).not.toBeInTheDocument();
});

/** What a session shares with the host besides the picture: the clipboard
 * and files. */
import { type DragEvent, useCallback, useEffect, useMemo, useRef, useState } from "react";

import { type Clip, readClip, writeClip } from "../lib/clipboard";
import { type Outgoing, dropped, outgoing } from "../lib/drop";
import type { LiveSession } from "../lib/host";
import {
  type SendEnd,
  type TransferLane,
  type TransferProgress,
  createLane,
} from "../lib/transfer";
import { type Text, t } from "../strings";

/** How long a paste waits for the host to have the clipboard: a picture may
 * take a while, but keys must not hang on it. */
const PASTE_WAIT_MS = 3000;
/** How long the end of a file is shown. */
const SHOWN_MS = 6000;

const sameText = (a: Clip | null, b: Clip) =>
  a?.kind === "text" && b.kind === "text" && a.text === b.text;

/**
 * The clipboard shared with the host: what is copied there goes to the
 * browser's as soon as it lets us; the returned function sends ours and
 * resolves when a paste on the host finds it.
 */
export function useSharedClipboard(session: LiveSession): (clip: Clip) => Promise<void> {
  const lane = useRef<TransferLane>(null);
  // What both sides hold: pasting it again sends nothing.
  const held = useRef<Clip>(null);
  useEffect(() => {
    let waiting: Clip | null = null;
    const write = async () => {
      const clip = waiting;
      if (!clip) return;
      waiting = null;
      // Not without a click or a key: with the next one then.
      if (!(await writeClip(clip))) waiting ??= clip;
    };
    lane.current = createLane(session.clipboard, ({ kind, data }) => {
      const take = (clip: Clip) => {
        held.current = clip;
        waiting = clip;
        void write();
      };
      if (kind === "text") void data.text().then((text) => take({ kind, text }));
      else if (kind === "picture") take({ kind, png: new Blob([data], { type: "image/png" }) });
    });
    const again = () => void write();
    const events = ["pointerup", "keydown", "focus"];
    for (const e of events) window.addEventListener(e, again, true);
    return () => {
      for (const e of events) window.removeEventListener(e, again, true);
      lane.current?.dispose();
      lane.current = null;
    };
  }, [session]);
  return useCallback(async (clip) => {
    if (!lane.current || sameText(held.current, clip)) return;
    held.current = clip;
    const sent =
      clip.kind === "text"
        ? lane.current.send("text", "", new Blob([clip.text]))
        : lane.current.send("picture", "", clip.png);
    await Promise.race([sent, new Promise((r) => setTimeout(r, PASTE_WAIT_MS))]);
  }, []);
}

/** The toolbar's button: what the clipboard here holds goes to the host's. */
export async function sendClipboard(share: (clip: Clip) => Promise<void>) {
  const clip = await readClip();
  if (clip) await share(clip);
}

/** A file on its way, or how the last one ended. */
export type FileState =
  | { step: "sending" | "receiving"; progress: TransferProgress }
  | { step: "sent" | "received"; name: string }
  | { step: "failed"; name: string; why: Failure };

type Failure = Exclude<SendEnd, "done"> | "unreadable";

const WHY = {
  refused: "Der Host nimmt von diesem Browser keine Dateien an.",
  failed: "Der Host konnte sie nicht speichern.",
  closed: "Die Verbindung war weg.",
  unreadable: "Der Browser kann das nicht lesen.",
} as const satisfies Record<Failure, Text>;

/** What the page says about a file. */
export function fileText(f: FileState): string {
  if ("progress" in f) {
    const { name, size, done } = f.progress;
    const percent = size > 0 ? Math.floor((done * 100) / size) : 100;
    return t(
      f.step === "sending"
        ? "„{name}“ wird gesendet: {percent} %"
        : "„{name}“ kommt vom Host: {percent} %",
      { name, percent },
    );
  }
  if (f.step === "failed") {
    if (!f.name) return t(WHY[f.why]);
    return `${t("„{name}“ kam nicht an.", { name: f.name })} ${t(WHY[f.why])}`;
  }
  return t(
    f.step === "sent"
      ? "„{name}“ liegt auf dem Host im Download-Ordner"
      : "„{name}“ ist im Download-Ordner",
    { name: f.name },
  );
}

/** Lets the browser save `data`. */
function save(name: string, data: Blob) {
  const url = URL.createObjectURL(data);
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  a.click();
  // The download has its own hold on it soon after.
  setTimeout(() => URL.revokeObjectURL(url), 60_000);
}

/** Files to and from the host. */
export function useFiles(session: LiveSession) {
  const lane = useRef<TransferLane>(null);
  const [file, setFile] = useState<FileState>();
  useEffect(() => {
    lane.current = createLane(
      session.files,
      ({ name, data }) => {
        // A folder's file: a download has no folders.
        save(name.replaceAll("/", " - "), data);
        setFile({ step: "received", name });
      },
      (progress) => progress && setFile({ step: "receiving", progress }),
    );
    return () => {
      lane.current?.dispose();
      lane.current = null;
    };
  }, [session]);
  // The end of one is shown for a while.
  useEffect(() => {
    if (!file || "progress" in file) return;
    const timer = setTimeout(() => setFile(undefined), SHOWN_MS);
    return () => clearTimeout(timer);
  }, [file]);
  const send = useCallback(async (files: Iterable<Outgoing> | AsyncIterable<Outgoing>) => {
    const onProgress = (progress: TransferProgress) => setFile({ step: "sending", progress });
    try {
      for await (const { name, open } of files) {
        const data = await open().catch(() => null);
        if (!lane.current) return;
        const end = data
          ? await lane.current.send("file", name, data, onProgress)
          : ("unreadable" as const);
        setFile(end === "done" ? { step: "sent", name } : { step: "failed", name, why: end });
        // The others would fare no better.
        if (end === "refused" || end === "closed") return;
      }
    } catch {
      // The rest of the folder cannot be read.
      setFile({ step: "failed", name: "", why: "unreadable" });
    }
  }, []);
  // Dropped on the page: to the host, instead of opening here.
  const drop = useMemo(
    () => ({
      onDragOver: (e: DragEvent) => e.preventDefault(),
      onDrop: (e: DragEvent) => {
        e.preventDefault();
        void send(dropped(e.dataTransfer));
      },
    }),
    [send],
  );
  return { file, send, drop };
}

/** Asks for files and hands them over. */
export function pickFiles(send: (files: Iterable<Outgoing>) => Promise<void>) {
  const input = document.createElement("input");
  input.type = "file";
  input.multiple = true;
  input.addEventListener("change", () => void send(outgoing(input.files ?? [])));
  input.click();
}

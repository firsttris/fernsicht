/** The host's pointer over the picture. */
import { type RefObject, useEffect } from "react";

import {
  type CursorImage,
  createCursorAssembler,
  type CursorPosition,
  decodeCursorPacket,
  localCursor,
  placement,
} from "../lib/cursor";
import type { LiveSession } from "../lib/host";

/**
 * Draws the host's pointer on `pointer`, or makes it the browser's own.
 * All of it outside React: its packets come with every frame, and a render
 * per packet would redo the whole screen.
 */
export function useHostPointer(
  session: LiveSession,
  box: RefObject<HTMLDivElement | null>,
  video: RefObject<HTMLVideoElement | null>,
  pointer: RefObject<HTMLCanvasElement | null>,
) {
  useEffect(() => {
    const c = pointer.current;
    const el = box.current;
    const v = video.current;
    if (!c || !el || !v) return;
    const assemble = createCursorAssembler();
    let image: CursorImage | null = null;
    let at: CursorPosition | null = null;
    // The box's size is read when it changes, not per packet.
    let size = { width: el.clientWidth, height: el.clientHeight };
    let shown = "";
    // The pointer as the browser's own, once the host knows its hotspot:
    // the image (scaled like the picture) as the video's CSS cursor.
    let own = { key: "", css: null as string | null };
    const ownCursor = (p: ReturnType<typeof placement>) => {
      // The pointer here is not the host's: that one is drawn where it is.
      if (session.viewOnly) return null;
      const local = localCursor(at, image, p);
      if (!local) return null;
      const key = `${local.serial} ${local.width} ${local.height} ${local.hotX} ${local.hotY}`;
      if (key !== own.key) {
        const canvas = document.createElement("canvas");
        canvas.width = local.width;
        canvas.height = local.height;
        const ctx = canvas.getContext("2d");
        ctx?.drawImage(c, 0, 0, local.width, local.height);
        own = {
          key,
          css: ctx
            ? `url(${canvas.toDataURL("image/png")}) ${local.hotX} ${local.hotY}, none`
            : null,
        };
      }
      return own.css;
    };
    const place = () => {
      const p = placement(at, image, size, { width: v.videoWidth, height: v.videoHeight });
      const css = ownCursor(p);
      v.style.cursor = css ?? "";
      const key = css ? "own" : p ? `${p.left} ${p.top} ${p.width} ${p.height}` : "";
      if (key === shown) return;
      shown = key;
      if (!p || css) {
        c.style.display = "none";
        return;
      }
      Object.assign(c.style, {
        display: "",
        left: `${p.left}px`,
        top: `${p.top}px`,
        width: `${p.width}px`,
        height: `${p.height}px`,
      });
    };
    const draw = (img: CursorImage) => {
      image = img;
      c.width = img.width;
      c.height = img.height;
      c.getContext("2d")?.putImageData(new ImageData(img.rgba, img.width, img.height), 0, 0);
    };
    const onMessage = (e: MessageEvent) => {
      if (!(e.data instanceof ArrayBuffer)) return;
      const p = decodeCursorPacket(e.data);
      if (p?.kind === "position") {
        at = p;
        place();
      } else if (p?.kind === "shape" && p.serial !== image?.serial) {
        // The host repeats shapes so a lost piece heals; a known one is
        // drawn already.
        const img = assemble(p);
        if (img) {
          draw(img);
          place();
        }
      }
    };
    const resized = () => {
      size = { width: el.clientWidth, height: el.clientHeight };
      place();
    };
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(resized);
    observer?.observe(el);
    window.addEventListener("resize", resized);
    // The picture's size changes with the monitor shown.
    v.addEventListener("resize", place);
    session.channel.addEventListener("message", onMessage);
    return () => {
      session.channel.removeEventListener("message", onMessage);
      v.removeEventListener("resize", place);
      window.removeEventListener("resize", resized);
      observer?.disconnect();
    };
  }, [session, box, video, pointer]);
}

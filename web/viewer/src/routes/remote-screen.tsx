/**
 * The host's screen in the page: picture and sound from WebRTC, the host's
 * pointer drawn over the picture, mouse and keyboard to the host. In gaming
 * mode a click captures the pointer (relative movement, as games want it).
 */
import { Button, type SessionMode } from "@fernsicht/ui";
import { VolumeX } from "lucide-react";
import { type RefObject, useEffect, useRef } from "react";

import type { Clip } from "../lib/clipboard";
import { type FrameTiming, type LiveSession, frameTiming } from "../lib/host";
import { NO_ZOOM, type TouchMode, type Zoom } from "../lib/touch";
import { t } from "../strings";
import { useHostPointer } from "./host-pointer";
import { usePlayback } from "./playback";
import { useGamepads, useRemoteInput } from "./remote-input";

const nothing = () => Promise.resolve();

/** The picture, the pointer, and the input that goes to the host. */
export function RemoteScreen({
  session,
  mode,
  muted = false,
  frameTimes,
  touchMode = "direct",
  zoom = NO_ZOOM,
  onZoom = () => {},
  share = nothing,
}: {
  session: LiveSession;
  mode: SessionMode;
  /** The host's sound off (the toolbar's sound button). */
  muted?: boolean;
  /** Where the times of the frames shown go (for the overlay). */
  frameTimes?: RefObject<FrameTiming[]>;
  touchMode?: TouchMode;
  zoom?: Zoom;
  onZoom?: (z: Zoom) => void;
  /** Brings the clipboard here to the host. */
  share?: (clip: Clip) => Promise<void>;
}) {
  const box = useRef<HTMLDivElement>(null);
  const zoomed = useRef<HTMLDivElement>(null);
  const video = useRef<HTMLVideoElement>(null);
  const pointer = useRef<HTMLCanvasElement>(null);

  const { playback, listen } = usePlayback(video, session.stream, muted);

  // Each frame shown: how long it took to decode and to reach the screen.
  useEffect(() => {
    const v = video.current;
    if (!v?.requestVideoFrameCallback || !frameTimes) return;
    let handle = 0;
    const onFrame: VideoFrameRequestCallback = (_, meta) => {
      const t = frameTiming(meta);
      // At most a few seconds' worth if nobody reads them.
      if (t && frameTimes.current.length < 1000) frameTimes.current.push(t);
      handle = v.requestVideoFrameCallback(onFrame);
    };
    handle = v.requestVideoFrameCallback(onFrame);
    return () => v.cancelVideoFrameCallback(handle);
  }, [frameTimes]);

  useHostPointer(session, box, video, pointer);
  useGamepads(session);
  useRemoteInput(session, mode, box, zoomed, video, { touchMode, zoom, onZoom }, share);

  return (
    <>
      <div
        ref={box}
        data-testid="remote-screen"
        className="absolute inset-0 touch-none select-none"
        style={{ cursor: mode === "desktop" && !session.viewOnly ? "none" : "default" }}
      >
        <div
          ref={zoomed}
          className="absolute inset-0 origin-top-left"
          style={
            zoom.scale > 1
              ? { transform: `translate(${zoom.x}px, ${zoom.y}px) scale(${zoom.scale})` }
              : undefined
          }
        >
          <video
            ref={video}
            autoPlay
            playsInline
            muted={muted || playback === "silent"}
            className="h-full w-full object-contain"
            aria-label={t("Bildschirm von {name}", { name: session.hostName })}
          />
          {/* Placed by the pointer effect above, not by React. */}
          <canvas
            ref={pointer}
            aria-hidden
            className="pointer-events-none absolute"
            style={{ display: "none" }}
          />
        </div>
      </div>
      {/* Beside the screen, not in it: a click there goes to the host. */}
      {playback === "click" && (
        <button
          type="button"
          className="absolute inset-0 flex items-center justify-center bg-black/60 text-lg text-foreground"
          onClick={listen}
        >
          {t("Zum Starten klicken")}
        </button>
      )}
      {playback === "silent" && (
        <Button className="absolute inset-x-0 bottom-6 mx-auto w-fit" onClick={listen}>
          <VolumeX size={16} aria-hidden />
          {t("Ton einschalten")}
        </Button>
      )}
    </>
  );
}

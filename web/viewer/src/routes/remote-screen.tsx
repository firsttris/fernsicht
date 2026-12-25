/**
 * The host's screen in the page: picture and sound from WebRTC, the host's
 * pointer drawn over the picture, mouse and keyboard to the host. In gaming
 * mode a click captures the pointer (relative movement, as games want it).
 */
import type { SessionMode } from "@fernsicht/ui";
import { type RefObject, useEffect, useRef, useState } from "react";

import { type FrameTiming, type LiveSession, frameTiming } from "../lib/host";
import { NO_ZOOM, type TouchMode, type Zoom } from "../lib/touch";
import { t } from "../strings";
import { useHostPointer } from "./host-pointer";
import { useGamepads, useRemoteInput } from "./remote-input";

/** The picture, the pointer, and the input that goes to the host. */
export function RemoteScreen({
  session,
  mode,
  muted = false,
  frameTimes,
  touchMode = "direct",
  zoom = NO_ZOOM,
  onZoom = () => {},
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
}) {
  const box = useRef<HTMLDivElement>(null);
  const zoomed = useRef<HTMLDivElement>(null);
  const video = useRef<HTMLVideoElement>(null);
  const pointer = useRef<HTMLCanvasElement>(null);
  const [needsClick, setNeedsClick] = useState(false);

  // Picture and sound. Playing with sound needs a click on the page; the
  // connect button usually was one.
  useEffect(() => {
    const v = video.current;
    if (!v) return;
    v.srcObject = session.stream;
    v.play()?.catch(() => setNeedsClick(true));
  }, [session]);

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
  useRemoteInput(session, mode, box, zoomed, video, { touchMode, zoom, onZoom });

  return (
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
          muted={muted}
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
      {needsClick && (
        <button
          type="button"
          className="absolute inset-0 flex items-center justify-center bg-black/60 text-lg text-foreground"
          onClick={() => {
            void video.current?.play();
            setNeedsClick(false);
          }}
        >
          {t("Zum Starten klicken")}
        </button>
      )}
    </div>
  );
}

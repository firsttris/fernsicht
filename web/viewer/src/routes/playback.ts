/** Starting the picture and the sound. */
import { type RefObject, useEffect, useState } from "react";

/** How the picture runs: as wanted, without the sound the browser refused,
 * or not before a click. */
export type Playback = "playing" | "silent" | "click";

/** Browsers may refuse sound before the user clicked on the page (the
 * connect button usually was that click); the picture alone they allow. */
async function start(v: HTMLVideoElement): Promise<Playback> {
  try {
    await v.play();
    return "playing";
  } catch (e) {
    // The stream changed under it: `autoplay` goes on with the new one.
    if (e instanceof DOMException && e.name === "AbortError") return "playing";
  }
  v.muted = true;
  try {
    await v.play();
    return "silent";
  } catch {
    return "click";
  }
}

/** Shows `stream` in `video`. `listen`, called in a click, starts picture
 * and sound as wanted. */
export function usePlayback(
  video: RefObject<HTMLVideoElement | null>,
  stream: MediaStream,
  muted: boolean,
): { playback: Playback; listen: () => void } {
  const [playback, setPlayback] = useState<Playback>("playing");
  useEffect(() => {
    const v = video.current;
    if (!v) return;
    let gone = false;
    v.srcObject = stream;
    void start(v).then((p) => {
      if (!gone) setPlayback(p);
    });
    return () => {
      gone = true;
    };
  }, [video, stream]);
  // The toolbar's sound button takes over; its next click brings the sound.
  useEffect(() => {
    if (muted) setPlayback((p) => (p === "silent" ? "playing" : p));
  }, [muted]);
  const listen = () => {
    const v = video.current;
    if (!v) return;
    v.muted = muted;
    void v.play()?.catch(() => setPlayback("click"));
    setPlayback("playing");
  };
  return { playback, listen };
}

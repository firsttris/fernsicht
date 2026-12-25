/** The toolbar's microphone button. */
import { useCallback, useEffect, useRef, useState } from "react";

import type { LiveSession } from "../lib/host";
import { type NoVoice, openMicrophone } from "../lib/voice";
import { type Text, t } from "../strings";

const WHY = {
  insecure: "Der Browser gibt das Mikrofon nur über HTTPS frei.",
  denied: "Der Browser darf das Mikrofon nicht benutzen.",
  none: "Hier ist kein Mikrofon.",
} as const satisfies Record<NoVoice, Text>;

/** How long the page says why there is none. */
const SHOWN_MS = 6000;

/** The microphone for the host: off until it is switched on, and let go of
 * with the session. `toggle` is missing where the host takes none. */
export function useMicrophone(session: LiveSession) {
  const track = useRef<MediaStreamTrack>(null);
  const [on, setOn] = useState(false);
  const [problem, setProblem] = useState<string>();
  const { voice } = session;

  const stop = useCallback(() => {
    track.current?.stop();
    track.current = null;
    setOn(false);
    // Closed already: nothing goes out.
    void voice?.replaceTrack(null).catch(() => {});
  }, [voice]);

  const gone = useRef(false);
  useEffect(() => {
    gone.current = false;
    return () => {
      gone.current = true;
      stop();
    };
  }, [stop]);

  useEffect(() => {
    if (!problem) return;
    const timer = setTimeout(() => setProblem(undefined), SHOWN_MS);
    return () => clearTimeout(timer);
  }, [problem]);

  const start = async () => {
    const got = await openMicrophone();
    if (typeof got === "string") return setProblem(t(WHY[got]));
    // The session ended, or a second click came, while the browser asked.
    if (gone.current || track.current) return got.stop();
    track.current = got;
    // Unplugged, or taken back in the browser.
    got.addEventListener("ended", stop);
    setProblem(undefined);
    setOn(true);
    await voice?.replaceTrack(got).catch(stop);
  };

  return { on, problem, toggle: voice ? () => (on ? stop() : void start()) : undefined };
}

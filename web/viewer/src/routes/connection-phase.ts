/** The connection of a session, as its page shows it. */
import { useEffect, useState } from "react";

import {
  type ConnectionPhase,
  type LiveSession,
  RECONNECT_GRACE_MS,
  connectionPhase,
  holdSession,
} from "../lib/host";

/**
 * The connection's phase. An interruption that lasts longer than the
 * grace time ends the session; an ended session stays ended and is closed
 * (also when the page goes away, e.g. browser back).
 */
export function useConnectionPhase(session: LiveSession): ConnectionPhase {
  const [phase, setPhase] = useState<ConnectionPhase>("live");
  useEffect(() => holdSession(session), [session]);
  useEffect(() => {
    let grace: ReturnType<typeof setTimeout> | undefined;
    const update = () => {
      const next = connectionPhase(session.pc.connectionState, session.channel.readyState);
      clearTimeout(grace);
      if (next === "interrupted") {
        grace = setTimeout(() => setPhase("ended"), RECONNECT_GRACE_MS);
      }
      setPhase((p) => (p === "ended" ? p : next));
    };
    session.pc.addEventListener("connectionstatechange", update);
    session.channel.addEventListener("close", update);
    return () => {
      clearTimeout(grace);
      session.pc.removeEventListener("connectionstatechange", update);
      session.channel.removeEventListener("close", update);
    };
  }, [session]);
  useEffect(() => {
    if (phase === "ended") session.close();
  }, [phase, session]);
  return phase;
}

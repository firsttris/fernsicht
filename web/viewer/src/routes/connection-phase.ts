/** The connection of a session, as its page shows it. */
import { useEffect, useState } from "react";

import {
  CONNECT_GRACE_MS,
  type ConnectionPhase,
  type LiveSession,
  RECONNECT_GRACE_MS,
  connectionNow,
  holdSession,
  phaseStep,
} from "../lib/host";

const now = (s: LiveSession) => connectionNow(s.pc.connectionState, s.channel.readyState);

/** How long a phase may last before the session is given up. */
const GRACE_MS: Partial<Record<ConnectionPhase, number>> = {
  connecting: CONNECT_GRACE_MS,
  interrupted: RECONNECT_GRACE_MS,
};

/** Whether the session is over. */
export const isOver = (phase: ConnectionPhase) => phase === "ended" || phase === "unreached";

/**
 * The connection's phase. Connecting, or an interruption, that lasts longer
 * than its grace time ends the session; an ended session stays ended and is
 * closed (also when the page goes away, e.g. browser back).
 */
export function useConnectionPhase(session: LiveSession): ConnectionPhase {
  const [phase, setPhase] = useState(() => phaseStep("connecting", now(session)));
  useEffect(() => holdSession(session), [session]);
  useEffect(() => {
    const update = () => setPhase((p) => phaseStep(p, now(session)));
    // It may have moved on since the first render.
    update();
    session.pc.addEventListener("connectionstatechange", update);
    session.channel.addEventListener("close", update);
    return () => {
      session.pc.removeEventListener("connectionstatechange", update);
      session.channel.removeEventListener("close", update);
    };
  }, [session]);
  useEffect(() => {
    const ms = GRACE_MS[phase];
    if (ms === undefined) return;
    const timer = setTimeout(() => setPhase((p) => phaseStep(p, "ended")), ms);
    return () => clearTimeout(timer);
  }, [phase]);
  useEffect(() => {
    if (isOver(phase)) session.close();
  }, [phase, session]);
  return phase;
}

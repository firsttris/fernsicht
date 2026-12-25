/** The screen after a browser session: what ended, and the way back in. */
import { SessionEnded } from "@fernsicht/ui";
import { useEffect, useRef, useState } from "react";

import { loadRemembered } from "../lib/browser";
import { type ConnectErrorCode, type LiveSession, connect, connectErrorText } from "../lib/host";
import { t } from "../strings";

/** What the session's end is called. */
const ENDINGS = {
  ended: "Verbindung mit {name} beendet",
  unreached: "Keine Verbindung mit {name} zustande gekommen",
  "no-hevc":
    "Dieser Browser zeigt HEVC nicht an. Ab jetzt nimmt Fernsicht hier ein anderes Format.",
} as const;

export type Ending = keyof typeof ENDINGS;

/** The host answered the page (TCP), WebRTC's packets got nowhere. */
const UNREACHED_WHY =
  "Der Host hat geantwortet, aber Bild und Ton kommen nicht durch: Sie brauchen UDP. Oft blockiert es eine Firewall (am Host oder im Netz) oder ein VPN, das nur Webseiten durchlässt.";

/** These the connect page settles: it asks for the PIN, or offers to take
 * the host over. */
const FOR_CONNECT_PAGE: ReadonlySet<ConnectErrorCode> = new Set(["busy", "unknown-browser"]);

/**
 * “Neu verbinden” starts the next session at once where the host knows this
 * browser; otherwise the connect page asks for a PIN.
 */
export function SessionOver({
  hostName,
  ending,
  onReconnected,
  onConnectPage,
}: {
  hostName: string;
  ending: Ending;
  onReconnected: (session: LiveSession) => void;
  onConnectPage: () => void;
}) {
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<ConnectErrorCode | null>(null);

  const here = useRef(true);
  useEffect(() => {
    here.current = true;
    return () => {
      here.current = false;
    };
  }, []);

  const again = async () => {
    const remembered = loadRemembered();
    if (!remembered) return onConnectPage();
    setPending(true);
    const r = await connect({ remembered }, hostName);
    // The user went elsewhere meanwhile: no session without a page.
    if (!here.current) return "session" in r ? r.session.close() : undefined;
    if ("session" in r) return onReconnected(r.session);
    if (FOR_CONNECT_PAGE.has(r.error)) return onConnectPage();
    setError(r.error);
    setPending(false);
  };

  return (
    <SessionEnded
      title={t(ENDINGS[ending], { name: hostName })}
      reason={
        error ? connectErrorText(error) : ending === "unreached" ? t(UNREACHED_WHY) : undefined
      }
      action={t(pending ? "Verbinde …" : "Neu verbinden")}
      onAction={() => void again()}
      pending={pending}
      back={error ? t("Zur Startseite") : undefined}
      onBack={onConnectPage}
    />
  );
}

import { Button, Segmented } from "@fernsicht/ui";
import { Check, Copy } from "lucide-react";
import { useMemo, useState } from "react";
import { encode } from "uqr";

import type { HostStatus } from "../lib/api";
import { t } from "../strings";

type Place = "lan" | "tailnet";

/** The dark modules of a QR code as one SVG path, a unit each. */
export const qrPath = (modules: boolean[][]): string =>
  modules.flatMap((row, y) => row.map((dark, x) => (dark ? `M${x} ${y}h1v1h-1z` : ""))).join("");

/** `text` to point a camera at. Always dark on white: readers want that. */
export function QrCode({ text }: { text: string }) {
  const { size, path } = useMemo(() => {
    // The border is the quiet zone of 4 modules (ISO/IEC 18004).
    const { size, data } = encode(text, { border: 4 });
    return { size, path: qrPath(data) };
  }, [text]);
  return (
    <svg
      role="img"
      aria-label={t("QR-Code mit {url}", { url: text })}
      viewBox={`0 0 ${size} ${size}`}
      shapeRendering="crispEdges"
      className="size-44 rounded-lg border border-border bg-white"
    >
      <path d={path} fill="#000" />
    </svg>
  );
}

/** Where a browser opens this computer: at home, and from anywhere through
 * Tailscale. */
export function ViewerAddress({ viewer }: { viewer: NonNullable<HostStatus["viewer"]> }) {
  const [wanted, setWanted] = useState<Place>("lan");
  const [copied, setCopied] = useState(false);
  const url = viewer[wanted] ?? viewer.lan ?? viewer.tailnet;
  if (!url) return null;
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(url);
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch {
      // The address can be read all the same.
    }
  };
  return (
    <div className="flex flex-col items-start gap-3">
      {viewer.lan && viewer.tailnet && (
        <Segmented<Place>
          label={t("Im Browser öffnen")}
          value={wanted}
          onChange={setWanted}
          options={[
            { value: "lan", label: t("Zu Hause") },
            { value: "tailnet", label: t("Unterwegs") },
          ]}
        />
      )}
      <QrCode text={url} />
      <div className="flex items-center gap-2">
        <span className="font-mono text-xs break-all">{url}</span>
        <Button
          variant="outline"
          size="icon"
          className="size-7"
          aria-label={t(copied ? "Kopiert" : "Adresse kopieren")}
          onClick={copy}
        >
          {copied ? <Check size={14} /> : <Copy size={14} />}
        </Button>
      </div>
    </div>
  );
}

/** This computer in the user's Tailscale network. */
export function TailnetInfo({ tailnet }: { tailnet: HostStatus["tailnet"] }) {
  if (!tailnet)
    return <p className="m-0 text-muted-foreground">{t("Läuft auf diesem Rechner nicht.")}</p>;
  return (
    <div className="flex flex-col gap-1">
      <span className="font-mono text-xs break-all">{tailnet.name}</span>
      <span className="font-mono text-xs text-muted-foreground">{tailnet.address}</span>
      <span className="text-xs text-muted-foreground">
        {t(
          tailnet.https
            ? "Der Browser öffnet diesen Rechner darüber mit HTTPS und ohne Warnung."
            : "Für HTTPS ohne Warnung im Browser in der Tailscale-Verwaltung unter „DNS“ die „HTTPS Certificates“ einschalten. Der Name dieses Rechners steht dann in öffentlichen Zertifikatslisten. Den Rest erledigt der Host.",
        )}
      </span>
    </div>
  );
}

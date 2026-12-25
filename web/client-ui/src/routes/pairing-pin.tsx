/** Pairing a device with this computer's host: its PIN, and that it worked. */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";

import { type HostStatus, actions } from "../lib/api";
import { t } from "../strings";

type Paired = HostStatus["paired"];

/** The pairing opened last. */
interface Pairing {
  pin: string;
  /** When the PIN runs out, ms. */
  until: number;
  /** Who was paired before. */
  before: Paired;
}

/** The device that paired since `before`: a new one, or a known one again. */
export const pairedSince = (before: Paired, now: Paired) =>
  now.find((d) => !before.some((b) => b.key === d.key && b.paired_at === d.paired_at));

const PAIRING_KEY = ["pairing"] as const;

/** Opens pairing. The PIN lives in the query cache: it is still there after
 * a look at another page. */
export function usePairing(host: HostStatus | null) {
  const queryClient = useQueryClient();
  const { data: pairing } = useQuery<Pairing | null>({
    queryKey: PAIRING_KEY,
    queryFn: () => null,
    enabled: false,
    staleTime: Infinity,
    gcTime: Infinity,
  });
  const open = useMutation({
    mutationFn: actions.openPairing,
    onSuccess: (r) => {
      queryClient.setQueryData<Pairing>(PAIRING_KEY, {
        pin: r.pin,
        until: Date.now() + r.expires_in_s * 1000,
        before: host?.paired ?? [],
      });
      void queryClient.invalidateQueries({ queryKey: ["this-machine"] });
    },
  });
  const [now, setNow] = useState(() => Date.now());
  // The PIN counts down.
  useEffect(() => {
    if (!pairing) return;
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [pairing]);
  const left = pairing ? Math.max(0, Math.round((pairing.until - now) / 1000)) : 0;
  const current = pairing && left > 0 && host ? pairing : null;
  return {
    open,
    // Gone once the host closed pairing (a device paired, or time ran out).
    pin: current && host?.pairing != null ? { digits: current.pin, left } : null,
    // Said as long as the PIN would have been there.
    paired:
      current && host?.pairing == null ? pairedSince(current.before, host?.paired ?? []) : null,
  };
}

/** "482913" → "482 913". */
const formatPin = (pin: string) => pin.replace(/(\d{3})(?=\d)/, "$1 ");

/** "4:59" */
const formatLeft = (s: number) => `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;

export function PairingPin({ digits, left }: { digits: string; left: number }) {
  return (
    <div className="flex flex-col gap-1" aria-live="polite">
      <span className="text-xs text-muted-foreground">{t("PIN für das neue Gerät")}</span>
      <span className="font-mono text-2xl font-medium tracking-wider">{formatPin(digits)}</span>
      <span className="text-xs text-muted-foreground">
        {t("gilt noch {time}", { time: formatLeft(left) })}
      </span>
    </div>
  );
}

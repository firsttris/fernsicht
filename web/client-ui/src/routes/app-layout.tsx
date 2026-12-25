import { Button, Logo, ThemeButton, formatDeviceId } from "@fernsicht/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, Outlet } from "@tanstack/react-router";
import { Check, Copy, Monitor, Settings } from "lucide-react";
import { useEffect, useState } from "react";

import {
  type HostService,
  type HostStatus,
  actions,
  errorText,
  inApp,
  thisMachineQuery,
} from "../lib/api";
import { versionQuery } from "../lib/updates";
import { t } from "../strings";
import { UpdateHint } from "./updates";

const NAV = [
  { to: "/devices", label: "Geräte", icon: Monitor },
  { to: "/settings", label: "Einstellungen", icon: Settings },
] as const;

export function AppLayout() {
  return (
    <div className="flex min-h-dvh bg-background max-sm:flex-col">
      <nav
        aria-label={t("Hauptnavigation")}
        className="flex w-60 shrink-0 flex-col gap-1 border-r border-border bg-sidebar px-3 py-4 sm:sticky sm:top-0 sm:h-dvh sm:overflow-y-auto max-sm:w-full max-sm:border-r-0 max-sm:border-b"
      >
        <div className="flex items-center gap-2.5 px-2 pt-2 pb-5">
          <Logo />
          <span className="text-[15px] font-semibold tracking-tight">Fernsicht</span>
        </div>
        {NAV.map(({ to, label, icon: Icon }) => (
          <Link
            key={to}
            to={to}
            className="flex items-center gap-2.5 rounded-md px-2.5 py-2 text-muted-foreground transition-colors hover:text-foreground"
            activeProps={{ className: "bg-secondary font-medium !text-foreground" }}
          >
            <Icon size={16} aria-hidden />
            {t(label)}
          </Link>
        ))}
        <div className="grow" />
        <UpdateHint />
        <ThisMachineCard />
        <Version />
      </nav>
      <main className="flex min-w-0 grow flex-col gap-6 px-8 py-7 max-md:px-5">
        <Outlet />
      </main>
    </div>
  );
}

/** The app's version and the switch between dark and light. */
function Version() {
  const { data: version } = useQuery({ ...versionQuery, enabled: inApp() });
  return (
    <div className="mt-2 flex items-center justify-between pl-2 text-xs text-muted-foreground">
      <span>{version && t("Version {version}", { version })}</span>
      <ThemeButton />
    </div>
  );
}

function ThisMachineCard() {
  const { data } = useQuery(thisMachineQuery);
  const [copied, setCopied] = useState(false);
  if (!data) return null;
  if (data.name !== undefined)
    return <LocalHostCard name={data.name} host={data.host ?? null} service={data.service} />;
  if (!data.id) return null;
  const id = data.id;

  const copy = async () => {
    try {
      await navigator.clipboard.writeText(`${formatDeviceId(id)} · ${data.code}`);
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch {
      // Clipboard can be unavailable (insecure context); nothing to do.
    }
  };

  return (
    <div className="mt-4 flex flex-col gap-2 rounded-lg border border-border bg-card p-3.5">
      <span className="text-xs text-muted-foreground">{t("Dieser Rechner")}</span>
      <span className="font-mono text-lg font-medium tracking-wider">{formatDeviceId(id)}</span>
      <div className="flex items-center justify-between">
        <span className="font-mono text-muted-foreground">Code: {data.code}</span>
        <Button
          variant="outline"
          size="icon"
          className="size-7"
          aria-label={t(copied ? "Kopiert" : "ID und Code kopieren")}
          onClick={copy}
        >
          {copied ? <Check size={14} /> : <Copy size={14} />}
        </Button>
      </div>
    </div>
  );
}

/** "482913" → "482 913". */
const formatPin = (pin: string) => pin.replace(/(\d{3})(?=\d)/, "$1 ");

/** "4:59" */
const formatLeft = (s: number) => `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;

/**
 * Desktop app: this computer and the host running on it. "Gerät koppeln"
 * opens pairing there and shows the PIN to type on the other device.
 */
function LocalHostCard({
  name,
  host,
  service,
}: {
  name: string;
  host: HostStatus | null;
  service?: HostService;
}) {
  const queryClient = useQueryClient();
  const [pin, setPin] = useState<{ pin: string; until: number } | null>(null);
  const [now, setNow] = useState(() => Date.now());
  const open = useMutation({
    mutationFn: actions.openPairing,
    onSuccess: (r) => {
      setPin({ pin: r.pin, until: Date.now() + r.expires_in_s * 1000 });
      void queryClient.invalidateQueries({ queryKey: ["this-machine"] });
    },
  });
  // The PIN counts down; it is gone once the host closed pairing (a
  // device paired, or time ran out).
  useEffect(() => {
    if (!pin) return;
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, [pin]);
  const left = pin ? Math.max(0, Math.round((pin.until - now) / 1000)) : 0;
  const showPin = pin && left > 0 && host?.pairing != null;

  return (
    <div className="mt-4 flex flex-col gap-2 rounded-lg border border-border bg-card p-3.5">
      <span className="text-xs text-muted-foreground">{t("Dieser Rechner")}</span>
      <span className="text-base font-medium">{name}</span>
      {host ? (
        <>
          <span className="text-xs text-muted-foreground">
            {[
              t("Host aktiv"),
              t(host.paired.length === 1 ? "{n} Gerät gekoppelt" : "{n} Geräte gekoppelt", {
                n: host.paired.length,
              }),
              host.session && t("verbunden mit {name}", { name: host.session.client }),
            ]
              .filter(Boolean)
              .join(" · ")}
          </span>
          {showPin ? (
            <div className="flex flex-col gap-1" aria-live="polite">
              <span className="text-xs text-muted-foreground">{t("PIN für das neue Gerät")}</span>
              <span className="font-mono text-2xl font-medium tracking-wider">
                {formatPin(pin.pin)}
              </span>
              <span className="text-xs text-muted-foreground">
                {t("gilt noch {time}", { time: formatLeft(left) })}
              </span>
            </div>
          ) : (
            <Button
              size="sm"
              variant="outline"
              disabled={open.isPending}
              onClick={() => open.mutate()}
            >
              {t("Gerät koppeln")}
            </Button>
          )}
          {open.isError && (
            <span role="alert" className="text-xs text-danger">
              {errorText(open.error)}
            </span>
          )}
        </>
      ) : service?.installed ? (
        <span className="text-xs text-muted-foreground">
          {t(
            "Freigabe eingerichtet, der Host läuft aber nicht. Log: journalctl -u fernsicht-host-agent",
          )}
        </span>
      ) : service?.canInstall ? (
        <span className="text-xs text-muted-foreground">
          {t(
            "Damit andere Geräte auf diesen Rechner zugreifen können, ihn freigeben. Das fragt einmal nach dem Administrator-Passwort.",
          )}
        </span>
      ) : (
        <span className="text-xs text-muted-foreground">
          {t(
            "Kein Host aktiv. Damit andere Geräte auf diesen Rechner zugreifen können, den Host einrichten (docs/installation.md).",
          )}
        </span>
      )}
      {service && <ShareControls service={service} />}
    </div>
  );
}

/**
 * Sets the host up from the AppImage, updates it, or removes it. Each step
 * asks for the admin password (pkexec).
 */
function ShareControls({ service }: { service: HostService }) {
  const queryClient = useQueryClient();
  const [sure, setSure] = useState(false);
  const done = () => {
    setSure(false);
    return queryClient.invalidateQueries({ queryKey: ["this-machine"] });
  };
  const share = useMutation({ mutationFn: actions.share, onSuccess: done });
  const stop = useMutation({ mutationFn: actions.stopSharing, onSuccess: done });
  const busy = share.isPending || stop.isPending;
  const outdated =
    service.installed &&
    service.canInstall &&
    service.bundled !== null &&
    service.version !== service.bundled;
  const error = share.error ?? stop.error;

  return (
    <>
      {!service.installed && service.canInstall && (
        <Button size="sm" disabled={busy} onClick={() => share.mutate()}>
          {t(share.isPending ? "Wird eingerichtet …" : "Diesen Rechner freigeben")}
        </Button>
      )}
      {outdated && (
        <Button size="sm" variant="outline" disabled={busy} onClick={() => share.mutate()}>
          {share.isPending
            ? t("Wird aktualisiert …")
            : t("Host aktualisieren auf {version}", { version: service.bundled ?? "" })}
        </Button>
      )}
      {service.installed &&
        (sure ? (
          <div className="flex flex-wrap items-center gap-2 text-xs">
            <span className="text-muted-foreground">{t("Freigabe beenden?")}</span>
            <Button size="sm" variant="outline" onClick={() => setSure(false)}>
              {t("Nein")}
            </Button>
            <Button size="sm" variant="destructive" disabled={busy} onClick={() => stop.mutate()}>
              {t("Beenden")}
            </Button>
          </div>
        ) : (
          <button
            type="button"
            className="cursor-pointer self-start border-0 bg-transparent p-0 text-xs text-muted-foreground underline-offset-2 hover:text-foreground hover:underline"
            onClick={() => setSure(true)}
          >
            {t("Freigabe beenden")}
          </button>
        ))}
      {error && (
        <span role="alert" className="text-xs text-danger">
          {errorText(error)}
        </span>
      )}
    </>
  );
}

import {
  Badge,
  Button,
  DeviceIdField,
  Input,
  Label,
  Logo,
  PinField,
  ThemeButton,
  type SessionMode,
  cn,
  deviceIdDigits,
  formatDeviceId,
  isDeviceId,
  isPin,
  sessionModes,
} from "@fernsicht/ui";
import { queryOptions, useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { ArrowRight, Lock } from "lucide-react";
import { type ReactNode, useState } from "react";

import { loadRemembered, saveRemembered } from "../lib/browser";
import { currentDisplay, wantsHomeScreen } from "../lib/homescreen";
import {
  type ConnectErrorCode,
  type HostInfo,
  type HostView,
  connect,
  connectErrorText,
  fetchHostInfo,
  hostView,
} from "../lib/host";
import { currentPage, secureUrl } from "../lib/secure";
import { rich, t } from "../strings";

/** The host serving this page, if any (otherwise the demo). */
export const hostInfoQuery = queryOptions({
  queryKey: ["host-info"],
  queryFn: async ({ client, queryKey }): Promise<HostView> =>
    hostView(client.getQueryData<HostView>(queryKey), await fetchHostInfo()),
  staleTime: Infinity,
  retry: false,
  // Whether the host shows a PIN changes while the page is open.
  refetchInterval: 3000,
});

export function ConnectPage() {
  const { data: view } = useQuery(hostInfoQuery);
  if (!view) return null;
  return (
    <Page>
      {view.kind === "host" && <HostForm host={view.host} answers={view.answers} />}
      {view.kind === "none" && <DemoForm />}
      {view.kind === "failed" && <NoHost error={view.error} />}
    </Page>
  );
}

/** The page is here, its host is not (yet). */
function NoHost({ error }: { error: ConnectErrorCode }) {
  return (
    <div role="status" className={formClass}>
      <h1 className="m-0 text-[22px] font-semibold tracking-tight">{connectErrorText(error)}</h1>
      {error === "unreachable" && (
        <p className="m-0 leading-normal text-muted-foreground">
          {t("Ist der Rechner an und im selben Netz? Sobald er antwortet, geht es hier weiter.")}
        </p>
      )}
    </div>
  );
}

function Page({ children }: { children: ReactNode }) {
  return (
    <div className="flex min-h-dvh flex-col bg-background">
      <header className="flex h-14 items-center justify-between border-b border-border px-6">
        <div className="flex items-center gap-2.5">
          <Logo size={26} />
          <span className="font-semibold">Fernsicht</span>
          <Badge>Web</Badge>
        </div>
        <ThemeButton />
      </header>
      <main className="flex grow items-center justify-center px-4 py-8">{children}</main>
    </div>
  );
}

function ModeChoice({ mode, onChange }: { mode: SessionMode; onChange: (m: SessionMode) => void }) {
  return (
    <fieldset className="m-0 flex flex-col gap-2 border-0 p-0">
      <legend className="mb-2 p-0 text-[13px] font-medium">{t("Modus")}</legend>
      <div className="grid grid-cols-2 gap-2">
        {sessionModes().map((m) => (
          <label
            key={m.mode}
            className={cn(
              "flex cursor-pointer flex-col gap-1 rounded-lg border p-3 transition-colors",
              mode === m.mode ? "border-foreground" : "border-border hover:border-ring",
            )}
          >
            <span className="flex items-center gap-2 font-medium">
              <input
                type="radio"
                name="mode"
                value={m.mode}
                checked={mode === m.mode}
                onChange={() => onChange(m.mode)}
                className="m-0 accent-foreground"
              />
              {m.label}
            </span>
            <span className="text-xs text-muted-foreground">{m.hint}</span>
          </label>
        ))}
      </div>
    </fieldset>
  );
}

const formClass =
  "flex w-full max-w-[400px] flex-col gap-[22px] rounded-xl border border-border bg-card p-7";

/** Served by a host: its PIN starts a WebRTC session, or none if the host
 * remembers this browser. */
function HostForm({ host, answers }: { host: HostInfo; answers: boolean }) {
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const [remembered, setRemembered] = useState(loadRemembered);
  const [pin, setPin] = useState("");
  const [remember, setRemember] = useState(false);
  const [mode, setMode] = useState<SessionMode>("desktop");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const valid = remembered !== null || isPin(pin);

  return (
    <form
      aria-labelledby="connect-title"
      className={formClass}
      onSubmit={(e) => {
        e.preventDefault();
        if (!valid || busy) return;
        setBusy(true);
        setError(null);
        void connect(remembered ? { remembered } : { pin, remember }, host.name, host.busy).then(
          (r) => {
            if ("session" in r) {
              void navigate({
                to: "/session/$deviceId",
                params: { deviceId: "host" },
                search: { mode },
              });
              return;
            }
            // Someone else came first: the page says so and offers to take over.
            const askAgain = remembered !== null && r.error === "busy";
            if (askAgain) void queryClient.invalidateQueries(hostInfoQuery);
            setError(askAgain ? null : connectErrorText(r.error));
            setPin("");
            // The host may have forgotten this browser.
            setRemembered(loadRemembered());
            setBusy(false);
          },
        );
      }}
    >
      <div className="flex flex-col gap-1.5">
        <h1 id="connect-title" className="m-0 text-[22px] font-semibold tracking-tight">
          {t("Mit {name} verbinden", { name: host.name })}
        </h1>
        <p className="m-0 leading-normal text-muted-foreground">
          {remembered
            ? t("Der Host kennt diesen Browser, eine PIN ist nicht nötig.")
            : rich(
                "Am Host in der Fernsicht-App unter „Dieser Rechner“ auf „Gerät koppeln“ klicken (oder dort {command} ausführen) und die PIN hier eingeben.",
                { command: <code>fernsicht-host-agent pair</code> },
              )}
        </p>
      </div>

      {remembered ? (
        <button
          type="button"
          className="cursor-pointer self-start border-0 bg-transparent p-0 text-xs text-muted-foreground underline-offset-2 hover:text-foreground hover:underline"
          onClick={() => {
            saveRemembered(null);
            setRemembered(null);
          }}
        >
          {t("Browser vergessen")}
        </button>
      ) : (
        <PinLogin
          open={host.pairing}
          pin={pin}
          onPin={setPin}
          remember={remember}
          onRemember={setRemember}
        />
      )}

      <ModeChoice mode={mode} onChange={setMode} />

      {!answers && (
        <p role="status" className="m-0 leading-normal">
          {t("{name} antwortet gerade nicht. Ist der Rechner an und im selben Netz?", {
            name: host.name,
          })}
        </p>
      )}

      {answers && host.busy && (
        <p role="status" className="m-0 leading-normal">
          {t("{name} ist gerade in Benutzung. Übernimmst du, endet die laufende Sitzung.", {
            name: host.name,
          })}
        </p>
      )}

      {error && (
        <p role="alert" className="m-0 leading-normal text-muted-foreground">
          {error}
        </p>
      )}

      <Button type="submit" size="lg" disabled={!valid || busy}>
        {t(busy ? "Verbinde …" : host.busy ? "Übernehmen" : "Verbinden")}
        <ArrowRight size={14} strokeWidth={2.2} />
      </Button>

      <div className="flex items-start gap-2.5 rounded-lg border border-border bg-muted p-3 text-xs leading-normal text-muted-foreground">
        <Lock size={16} className="mt-px shrink-0 text-subtle-foreground" aria-hidden />
        <span>
          {t(
            "Bild, Ton und Eingaben laufen verschlüsselt (WebRTC). Die PIN gilt einmal. Für die niedrigste Latenz nutze die Desktop-App.",
          )}
        </span>
      </div>

      {wantsHomeScreen(currentDisplay()) && <HomeScreenHint />}
      <SecureLink url={secureUrl(currentPage())} />
    </form>
  );
}

/** The PIN, and whether it is to be the last one for this browser. */
function PinLogin(p: {
  open: boolean;
  pin: string;
  onPin: (pin: string) => void;
  remember: boolean;
  onRemember: (on: boolean) => void;
}) {
  return (
    <>
      <PinField id="pin" value={p.pin} onChange={p.onPin} />
      {!p.open && (
        <p className="m-0 text-xs leading-normal text-muted-foreground">
          {t("Am Host ist gerade keine Kopplung offen: dort zuerst „Gerät koppeln“ wählen.")}
        </p>
      )}
      <div className="flex flex-col gap-1">
        <label className="flex cursor-pointer items-center gap-2 font-medium">
          <input
            type="checkbox"
            checked={p.remember}
            onChange={(e) => p.onRemember(e.target.checked)}
            aria-describedby="remember-hint"
            className="m-0 size-4 accent-foreground"
          />
          {t("Diesen Browser merken")}
        </label>
        <span id="remember-hint" className="text-xs leading-normal text-muted-foreground">
          {t(
            "Dann geht es nächstes Mal ohne PIN. Nur auf eigenen Geräten: Wer diesen Browser benutzt, kann den Host steuern. Am Host lässt er sich unter „Gekoppelte Geräte“ wieder entfernen.",
          )}
        </span>
      </div>
    </>
  );
}

/** iPhone: how to get the whole screen. */
function HomeScreenHint() {
  return (
    <details className="text-xs leading-normal text-muted-foreground">
      <summary className="cursor-pointer">{t("Den ganzen Bildschirm nutzen")}</summary>
      <p className="mb-0 mt-2">
        {t(
          "In Safari auf „Teilen“ und dann „Zum Home-Bildschirm“ tippen. Von dort geöffnet, hat Fernsicht den ganzen Bildschirm für sich. Diese App merkt sich den Host getrennt von Safari: „Diesen Browser merken“ dort noch einmal ankreuzen.",
        )}
      </p>
    </details>
  );
}

/** The way to this page over HTTPS, and what it brings. */
function SecureLink({ url }: { url: string | null }) {
  if (!url) return null;
  return (
    <details className="text-xs leading-normal text-muted-foreground">
      <summary className="cursor-pointer">{t("Systemtasten und Spielmaus freischalten")}</summary>
      <p className="mb-0 mt-2">
        <a href={url} className="font-medium text-foreground underline">
          {t("Diese Seite über HTTPS öffnen")}
        </a>
        {". "}
        {t(
          "Dann gibt der Browser im Vollbild auch Alt+Tab und die Super-Taste an den Host weiter und liefert in Spielen rohe Mausbewegungen, soweit er das kann. Hat der Host kein eigenes Zertifikat, warnt der Browser beim ersten Mal: einmal bestätigen. Einen gemerkten Browser fragt die Seite dort noch einmal nach der PIN.",
        )}
      </p>
    </details>
  );
}

/** Without a host (demo, later the rendezvous server): device id and code. */
function DemoForm() {
  const search = useSearch({ from: "/" });
  const navigate = useNavigate();
  const [id, setId] = useState(formatDeviceId(search.id ?? ""));
  const [code, setCode] = useState("");
  const [mode, setMode] = useState<SessionMode>("desktop");

  const digits = deviceIdDigits(id);
  const codeValid = /^[a-z0-9]{3}-[a-z0-9]{3}$/i.test(code.trim());
  const valid = isDeviceId(id) && codeValid;

  return (
    <form
      aria-labelledby="connect-title"
      className={formClass}
      onSubmit={(e) => {
        e.preventDefault();
        if (!valid) return;
        // Later (docs/next-steps.md): the one-time code goes to a
        // rendezvous server, which asks the host to confirm and then sets up
        // WebRTC (str0m).
        void navigate({
          to: "/session/$deviceId",
          params: { deviceId: digits },
          search: { mode },
        });
      }}
    >
      <div className="flex flex-col gap-1.5">
        <h1 id="connect-title" className="m-0 text-[22px] font-semibold tracking-tight">
          {t("Mit einem Rechner verbinden")}
        </h1>
        <p className="m-0 leading-normal text-muted-foreground">
          {t(
            "Direkt im Browser, ohne Installation. Die ID und den Code findest du auf dem Zielrechner.",
          )}
        </p>
      </div>

      <DeviceIdField id="rid" value={id} onChange={setId} />

      <div className="flex flex-col gap-2">
        <Label htmlFor="code">{t("Einmal-Code")}</Label>
        <Input
          id="code"
          autoComplete="one-time-code"
          placeholder="xxx-xxx"
          value={code}
          onChange={(e) => setCode(e.target.value.toLowerCase().slice(0, 7))}
          className="h-11 font-mono text-base tracking-wider"
        />
      </div>

      <ModeChoice mode={mode} onChange={setMode} />

      <Button type="submit" size="lg" disabled={!valid}>
        {t("Verbinden")}
        <ArrowRight size={14} strokeWidth={2.2} />
      </Button>

      <div className="flex items-start gap-2.5 rounded-lg border border-border bg-muted p-3 text-xs leading-normal text-muted-foreground">
        <Lock size={16} className="mt-px shrink-0 text-subtle-foreground" aria-hidden />
        <span>
          {t(
            "Ende-zu-Ende verschlüsselt. Der Zielrechner muss die Verbindung bestätigen. Für die niedrigste Latenz nutze die Desktop-App.",
          )}
        </span>
      </div>
    </form>
  );
}

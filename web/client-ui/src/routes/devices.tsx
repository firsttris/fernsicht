import {
  Badge,
  Button,
  type ButtonProps,
  type Device,
  DeviceIdField,
  Input,
  Label,
  MenuButton,
  PinField,
  Segmented,
  type SessionMode,
  deviceIdDigits,
  formatDeviceId,
  isDeviceId,
  isPin,
  sessionModes,
} from "@fernsicht/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import { ArrowRight, EllipsisVertical, Gamepad2, Monitor, Power } from "lucide-react";
import { Fragment, type ReactNode, useMemo, useRef, useState } from "react";

import { actions, devicesQuery, errorText, inApp, showSession } from "../lib/api";
import { rich, t } from "../strings";

type Filter = "all" | "online";

export function DevicesPage() {
  const { data: devices, isPending, isError } = useQuery(devicesQuery);
  const [search, setSearch] = useState("");
  const [filter, setFilter] = useState<Filter>("all");
  const connectDialog = useRef<HTMLDialogElement>(null);
  const pairDialog = useRef<HTMLDialogElement>(null);
  const [pairAddress, setPairAddress] = useState("");
  const app = inApp();
  const openPairing = (address: string) => {
    setPairAddress(address);
    pairDialog.current?.showModal();
  };

  const visible = useMemo(() => {
    const q = search.trim().toLowerCase();
    const qDigits = q.replace(/\s/g, "");
    return (devices ?? []).filter((d) => {
      if (filter === "online" && !d.online) return false;
      if (!q) return true;
      return (
        d.name.toLowerCase().includes(q) ||
        (d.address ?? "").includes(q) ||
        (qDigits !== "" && d.id.includes(qDigits))
      );
    });
  }, [devices, search, filter]);

  return (
    <>
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div className="flex flex-col gap-1">
          <h1 className="m-0 text-2xl font-semibold tracking-tight">{t("Geräte")}</h1>
          <span className="text-muted-foreground">
            {t(app ? "Rechner in deinem Netzwerk" : "Deine Rechner und freigegebenen Geräte")}
          </span>
        </div>
        <div className="flex gap-2">
          {app ? (
            <Button variant="outline" onClick={() => openPairing("")}>
              {t("Gerät hinzufügen")}
            </Button>
          ) : (
            // Outside the LAN, pairing needs the rendezvous server.
            <Button variant="outline" disabled title={t("Pairing kommt mit dem Rendezvous-Server")}>
              {t("Gerät hinzufügen")}
            </Button>
          )}
          {!app && (
            <Button onClick={() => connectDialog.current?.showModal()}>
              <ArrowRight size={14} strokeWidth={2.2} />
              {t("Verbinden")}
            </Button>
          )}
        </div>
      </div>

      {devices && devices.length > 0 && (
        <div className="flex flex-wrap items-center gap-2">
          <label htmlFor="search" className="sr-only">
            {t("Geräte durchsuchen")}
          </label>
          <Input
            id="search"
            type="search"
            placeholder={t(app ? "Name oder Adresse suchen …" : "ID oder Name suchen …")}
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            className="max-w-[360px] flex-[1_1_280px]"
          />
          <Segmented<Filter>
            label={t("Filter")}
            value={filter}
            onChange={setFilter}
            options={[
              { value: "all", label: t("Alle") },
              { value: "online", label: t("Online") },
            ]}
          />
        </div>
      )}

      {isPending && (
        <p className="text-muted-foreground">
          {t(app ? "Suche Rechner im Netzwerk …" : "Lade Geräte …")}
        </p>
      )}
      {isError && (
        <p className="text-muted-foreground">{t("Geräte konnten nicht geladen werden.")}</p>
      )}
      {app && devices?.length === 0 && <NoDevices onAdd={() => openPairing("")} />}
      {devices && visible.length === 0 && !(app && devices.length === 0) && (
        <p className="text-muted-foreground">{t("Keine Geräte gefunden.")}</p>
      )}

      <div className="grid grid-cols-[repeat(auto-fill,minmax(280px,1fr))] gap-4">
        {visible.map((d) => (
          <DeviceCard key={d.id} device={d} onPair={() => openPairing(d.address ?? "")} />
        ))}
      </div>

      <ConnectDialog ref={connectDialog} />
      {app && <PairDialog ref={pairDialog} address={pairAddress} />}
    </>
  );
}

/** "192.168.178.87:47800" without the default port. */
const hostOnly = (address: string) => address.replace(/:47800$/, "");

/** Nothing found yet: how the first computer gets here. */
function NoDevices({ onAdd }: { onAdd: () => void }) {
  return (
    <section className="flex max-w-[640px] flex-col gap-4 rounded-xl border border-border bg-card p-6">
      <h2 className="m-0 text-base font-semibold">
        {t("Kein Fernsicht-Host im Netzwerk gefunden")}
      </h2>
      <ol className="m-0 flex list-decimal flex-col gap-2 pl-5 text-muted-foreground">
        <li>{t("Fernsicht auf dem Rechner starten, den du steuern willst, und ihn freigeben.")}</li>
        <li>{t("Dort unter „Dieser Rechner“ auf „Gerät koppeln“ klicken: Er zeigt eine PIN.")}</li>
        <li>{t("Er erscheint dann hier. Hier auf „Koppeln“ klicken und die PIN eingeben.")}</li>
      </ol>
      <p className="m-0 text-xs text-muted-foreground">
        {t("Erscheint er nicht, lässt vielleicht seine Firewall UDP-Port 47800 nicht durch.")}
      </p>
      <div>
        <Button variant="outline" onClick={onAdd}>
          {t("Per Adresse hinzufügen")}
        </Button>
      </div>
    </section>
  );
}

/** Every card has the same rows and the same line of buttons at the bottom,
 * so that they line up across the list. */
function DeviceCard({ device: d, onPair }: { device: Device; onPair: () => void }) {
  const app = inApp();
  const [forgetting, setForgetting] = useState(false);
  return (
    <article className="flex flex-col rounded-xl border border-border bg-card">
      <div className="flex items-center gap-3 p-4">
        <div className="flex size-10 shrink-0 items-center justify-center rounded-lg border border-border bg-muted text-subtle-foreground">
          <Monitor size={18} aria-hidden />
        </div>
        <div className="flex min-w-0 grow flex-col gap-0.5">
          <h2 className="m-0 truncate text-sm font-semibold">{d.name}</h2>
          <span className="truncate font-mono text-xs text-muted-foreground">
            {d.address ? hostOnly(d.address) : formatDeviceId(d.id)}
          </span>
        </div>
        <Badge variant={d.online ? "online" : "offline"}>
          {t(d.online ? "Online" : "Offline")}
        </Badge>
        {app && d.paired && (
          <MenuButton
            label={t("Mehr zu {name}", { name: d.name })}
            icon={<EllipsisVertical size={16} />}
            align="end"
            items={[{ label: t("Gerät vergessen"), onSelect: () => setForgetting(true) }]}
          />
        )}
      </div>
      <dl className="m-0 grid grow grid-cols-[auto_minmax(0,1fr)] content-start gap-x-4 gap-y-1.5 border-t border-border px-4 py-3 text-xs">
        <Fact name={t("System")}>{d.os || "–"}</Fact>
        <Fact name={t("Grafik")}>{d.gpu || "–"}</Fact>
        {d.paired !== undefined && (
          <Fact name={t("Zugang")}>
            {access(d).map((text, i) => (
              <Fragment key={text}>
                {i > 0 && " · "}
                <span>{t(text)}</span>
              </Fragment>
            ))}
          </Fact>
        )}
      </dl>
      <div className="flex flex-col gap-2 border-t border-border p-3">
        {forgetting ? (
          <ForgetDevice device={d} onKeep={() => setForgetting(false)} />
        ) : d.paired === false ? (
          <Button size="sm" onClick={onPair}>
            {t("Koppeln")}
          </Button>
        ) : !app ? (
          <LinkButtons device={d} />
        ) : !d.online && d.wakeable ? (
          <WakeButton device={d} />
        ) : (
          <ConnectButtons device={d} />
        )}
      </div>
    </article>
  );
}

/** How this computer gets at a host, and what is in the way. */
const access = (d: Device) =>
  [
    d.paired ? ("Gekoppelt" as const) : ("Nicht gekoppelt" as const),
    !d.paired && d.pairing && ("Kopplung offen" as const),
    d.remote && ("Über Tailscale" as const),
    d.busy && ("In Benutzung" as const),
  ].filter((x) => typeof x === "string");

function Fact({ name, children }: { name: string; children: ReactNode }) {
  return (
    <>
      <dt className="text-muted-foreground">{name}</dt>
      <dd className="m-0 truncate text-right">{children}</dd>
    </>
  );
}

const MODE_ICONS = { desktop: Monitor, gaming: Gamepad2 } as const;

/** Desktop app: start the session in the native window, then show it. */
function ConnectButtons({ device: d }: { device: Device }) {
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const connect = useMutation({
    mutationFn: ({ mode }: { mode: SessionMode }) => actions.connect(d.id, mode === "gaming"),
    onSuccess: async (started, { mode }) => {
      await showSession(queryClient, d.id, started);
      await navigate({ to: "/session/$deviceId", params: { deviceId: d.id }, search: { mode } });
    },
  });
  return (
    <>
      <div className="grid grid-cols-2 gap-2">
        {sessionModes().map(({ mode, label }) => (
          <ModeButton
            key={mode}
            mode={mode}
            device={d}
            disabled={!d.online || connect.isPending}
            onClick={() => connect.mutate({ mode })}
          >
            {label}
          </ModeButton>
        ))}
      </div>
      {connect.isError && (
        <p role="alert" className="m-0 text-xs text-danger">
          {errorText(connect.error)}
        </p>
      )}
    </>
  );
}

/** Starts a session in one mode. */
function ModeButton({
  mode,
  device: d,
  children,
  ...props
}: { mode: SessionMode; device: Device } & Omit<ButtonProps, "size" | "variant" | "title">) {
  const Icon = MODE_ICONS[mode];
  return (
    <Button
      size="sm"
      variant={mode === "desktop" && d.online ? "default" : "outline"}
      title={d.online ? undefined : t("{name} ist offline", { name: d.name })}
      {...props}
    >
      <Icon size={14} aria-hidden />
      {children}
    </Button>
  );
}

/** Wake-on-LAN. The list shows the host online once it is up. */
function WakeButton({ device: d }: { device: Device }) {
  const wake = useMutation({ mutationFn: () => actions.wake(d.id) });
  return (
    <>
      <Button size="sm" variant="outline" disabled={wake.isPending} onClick={() => wake.mutate()}>
        <Power size={14} aria-hidden />
        {t("Aufwecken")}
      </Button>
      {wake.isError && (
        <p role="alert" className="m-0 text-xs text-danger">
          {errorText(wake.error)}
        </p>
      )}
      {wake.isSuccess && (
        <p role="status" className="m-0 text-xs text-muted-foreground">
          {t(
            "Weckruf gesendet. Bis der Rechner da ist, kann es eine Minute dauern. Wake-on-LAN muss dort eingeschaltet sein.",
          )}
        </p>
      )}
    </>
  );
}

/** The demo's: links to its sessions. */
function LinkButtons({ device: d }: { device: Device }) {
  return (
    <div className="grid grid-cols-2 gap-2">
      {sessionModes().map(({ mode, label }) => {
        const Icon = MODE_ICONS[mode];
        return d.online ? (
          <Button key={mode} asChild size="sm" variant={mode === "desktop" ? "default" : "outline"}>
            <Link to="/session/$deviceId" params={{ deviceId: d.id }} search={{ mode }}>
              <Icon size={14} aria-hidden />
              {label}
            </Link>
          </Button>
        ) : (
          <ModeButton key={mode} mode={mode} device={d} disabled>
            {label}
          </ModeButton>
        );
      })}
    </div>
  );
}

/** Forgets a paired host here (it has to be paired again), once sure. */
function ForgetDevice({ device: d, onKeep }: { device: Device; onKeep: () => void }) {
  const queryClient = useQueryClient();
  const forget = useMutation({
    mutationFn: () => actions.forget(d.id),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ["devices"] }),
  });
  return (
    <>
      <span className="text-xs">{t("{name} vergessen?", { name: d.name })}</span>
      <div className="grid grid-cols-2 gap-2">
        <Button size="sm" variant="outline" onClick={onKeep}>
          {t("Nein")}
        </Button>
        <Button
          size="sm"
          variant="destructive"
          disabled={forget.isPending}
          onClick={() => forget.mutate()}
        >
          {t("Vergessen")}
        </Button>
      </div>
      {forget.isError && (
        <p role="alert" className="m-0 text-xs text-danger">
          {errorText(forget.error)}
        </p>
      )}
    </>
  );
}

/** Pairing with a host in the LAN: its address and the PIN it shows. */
function PairDialog({ ref, address }: { ref: React.Ref<HTMLDialogElement>; address: string }) {
  const queryClient = useQueryClient();
  const [host, setHost] = useState(address);
  const [pin, setPin] = useState("");
  const [shownFor, setShownFor] = useState(address);
  // A new device to pair with: start over.
  if (shownFor !== address) {
    setShownFor(address);
    setHost(address);
    setPin("");
  }
  const pair = useMutation({
    mutationFn: () => actions.pair(host.trim(), pin),
    onSuccess: async () => {
      setPin("");
      await queryClient.invalidateQueries({ queryKey: ["devices"] });
    },
  });
  const valid = host.trim() !== "" && isPin(pin);

  return (
    <dialog
      ref={ref}
      aria-labelledby="pair-title"
      className="m-auto w-full max-w-[400px] rounded-xl border border-border bg-card p-7 text-foreground backdrop:bg-black/60"
      onClose={() => pair.reset()}
    >
      <form
        className="flex flex-col gap-5"
        onSubmit={(e) => {
          e.preventDefault();
          const dialog = e.currentTarget.closest("dialog");
          if (valid) pair.mutate(undefined, { onSuccess: () => dialog?.close() });
        }}
      >
        <div className="flex flex-col gap-1.5">
          <h2 id="pair-title" className="m-0 text-xl font-semibold tracking-tight">
            {t("Gerät koppeln")}
          </h2>
          <span className="leading-normal text-muted-foreground">
            {rich(
              "Auf dem Host unter „Dieser Rechner“ auf „Gerät koppeln“ klicken (oder dort {command} ausführen) und die PIN hier eingeben.",
              { command: <code>fernsicht-host-agent pair</code> },
            )}
          </span>
        </div>
        <div className="flex flex-col gap-2">
          <Label htmlFor="pair-host">Host</Label>
          <Input
            id="pair-host"
            autoComplete="off"
            placeholder="192.168.178.87"
            value={host}
            onChange={(e) => setHost(e.target.value)}
          />
        </div>
        <PinField id="pair-pin" value={pin} onChange={setPin} />
        {pair.isError && (
          <p role="alert" className="m-0 text-danger">
            {errorText(pair.error)}
          </p>
        )}
        <div className="flex justify-end gap-2">
          <Button
            type="button"
            variant="outline"
            onClick={(e) => e.currentTarget.closest("dialog")?.close()}
          >
            {t("Abbrechen")}
          </Button>
          <Button type="submit" disabled={!valid || pair.isPending}>
            {t(pair.isPending ? "Kopple …" : "Koppeln")}
          </Button>
        </div>
      </form>
    </dialog>
  );
}

function ConnectDialog({ ref }: { ref: React.Ref<HTMLDialogElement> }) {
  const navigate = useNavigate();
  const [id, setId] = useState("");
  const digits = deviceIdDigits(id);
  const valid = isDeviceId(id);

  return (
    <dialog
      ref={ref}
      aria-labelledby="connect-title"
      className="m-auto w-full max-w-[400px] rounded-xl border border-border bg-card p-7 text-foreground backdrop:bg-black/60"
    >
      <form
        method="dialog"
        className="flex flex-col gap-5"
        onSubmit={(e) => {
          if (!valid) {
            e.preventDefault();
            return;
          }
          void navigate({
            to: "/session/$deviceId",
            params: { deviceId: digits },
            search: { mode: "desktop" },
          });
        }}
      >
        <div className="flex flex-col gap-1.5">
          <h2 id="connect-title" className="m-0 text-xl font-semibold tracking-tight">
            {t("Mit einem Rechner verbinden")}
          </h2>
          <span className="leading-normal text-muted-foreground">
            {t("Die ID steht auf dem Zielrechner unter „Dieser Rechner“.")}
          </span>
        </div>
        <DeviceIdField id="connect-id" value={id} onChange={setId} />
        <div className="flex justify-end gap-2">
          <Button
            type="button"
            variant="outline"
            onClick={(e) => e.currentTarget.closest("dialog")?.close()}
          >
            {t("Abbrechen")}
          </Button>
          <Button type="submit" disabled={!valid}>
            {t("Verbinden")}
          </Button>
        </div>
      </form>
    </dialog>
  );
}

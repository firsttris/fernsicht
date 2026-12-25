import {
  Button,
  type Language,
  Segmented,
  Switch,
  Tabs,
  type Theme,
  chooseLanguage,
  chooseTheme,
  languageChoice,
  useTheme,
} from "@fernsicht/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { useState } from "react";

import {
  DEFAULT_SETTINGS,
  type HostStatus,
  type StreamSettings,
  type VideoCodec,
  actions,
  errorText,
  inApp,
  loadSettings,
  saveSettings,
  thisMachineQuery,
} from "../lib/api";
import { t } from "../strings";
import { TailnetInfo, ViewerAddress } from "./reach";
import { UpdateSettings } from "./updates";

const SIZES = [
  { value: "host", size: [0, 0] },
  { value: "2560", label: "1440p", size: [2560, 1440] },
  { value: "1920", label: "1080p", size: [1920, 1080] },
  { value: "1280", label: "720p", size: [1280, 720] },
] as const;
type SizeKey = (typeof SIZES)[number]["value"];

const FPS = ["0", "30", "60", "120", "144"] as const;
const BITRATES = [
  { value: "0" },
  { value: "10", label: "10" },
  { value: "20", label: "20" },
  { value: "35", label: "35" },
  { value: "50", label: "50" },
  { value: "80", label: "80" },
] as const;

const CODECS: { value: VideoCodec; label?: string }[] = [
  { value: "auto" },
  { value: "av1", label: "AV1" },
  { value: "hevc", label: "HEVC" },
  { value: "h264", label: "H.264" },
];

const sizeKey = (s: StreamSettings): SizeKey =>
  SIZES.find((x) => x.size[0] === s.width && x.size[1] === s.height)?.value ?? "host";

const TABS = ["picture", "app", "host"] as const;
type SettingsTab = (typeof TABS)[number];

/** `?tab=…`; without one the first. */
export const settingsSearch = (search: Record<string, unknown>): { tab?: SettingsTab } => {
  const tab = TABS.find((x) => x === search.tab);
  return tab ? { tab } : {};
};

/** Settings by subject: sessions, the app, and the host on this computer
 * where one runs. */
export function SettingsPage() {
  const { tab: wanted = "picture" } = useSearch({ from: "/app/settings" });
  const navigate = useNavigate();
  const { data: machine } = useQuery({ ...thisMachineQuery, enabled: inApp() });
  const host = (inApp() && machine?.host) || null;
  const tab = wanted === "host" && !host ? "picture" : wanted;
  return (
    <>
      <h1 className="m-0 text-2xl font-semibold tracking-tight">{t("Einstellungen")}</h1>
      <Tabs<SettingsTab>
        label={t("Einstellungen")}
        value={tab}
        onChange={(v) => void navigate({ to: "/settings", search: { tab: v }, replace: true })}
        tabs={[
          { value: "picture", label: t("Bild und Verbindung") },
          { value: "app", label: t("App") },
          ...(host ? [{ value: "host" as const, label: t("Dieser Rechner") }] : []),
        ]}
      >
        {tab === "picture" && <PictureSettings />}
        {tab === "app" && <AppSettings />}
        {tab === "host" && host && <HostSettings host={host} />}
      </Tabs>
    </>
  );
}

/** How sessions look. Applies to the next session. */
function PictureSettings() {
  const [s, setS] = useState(loadSettings);
  const update = (next: StreamSettings) => {
    setS(next);
    saveSettings(next);
  };
  const changed = JSON.stringify(s) !== JSON.stringify(DEFAULT_SETTINGS);

  return (
    <>
      <p className="m-0 text-muted-foreground">{t("Gilt für die nächste Sitzung.")}</p>
      <section className="flex max-w-[900px] flex-col divide-y divide-border rounded-xl border border-border bg-card">
        <Setting
          title={t("Auflösung")}
          hint={t("„Wie der Host“ streamt den Bildschirm des Hosts in seiner eigenen Größe.")}
        >
          <Segmented<SizeKey>
            className="flex-wrap"
            label={t("Auflösung")}
            value={sizeKey(s)}
            onChange={(v) => {
              const [width, height] = SIZES.find((x) => x.value === v)!.size;
              update({ ...s, width, height });
            }}
            options={SIZES.map((x) => ({
              value: x.value,
              label: "label" in x ? x.label : t("Wie der Host"),
            }))}
          />
        </Setting>
        <Setting
          title={t("Bildrate")}
          hint={t(
            "Höher fühlt sich direkter an und braucht mehr Bitrate. „Automatisch“ nimmt, was dein Bildschirm zeigt, höchstens so viel wie der des Hosts.",
          )}
        >
          <Segmented<(typeof FPS)[number]>
            className="flex-wrap"
            label={t("Bildrate")}
            value={(FPS.find((f) => Number(f) === s.fps) ?? "0") as (typeof FPS)[number]}
            onChange={(v) => update({ ...s, fps: Number(v) })}
            options={FPS.map((f) => ({
              value: f,
              label: f === "0" ? t("Automatisch") : `${f} fps`,
            }))}
          />
        </Setting>
        <Setting
          title={t("Bitrate in Mbit/s")}
          hint={t(
            "Obergrenze. Der Host senkt sie selbst, wenn das Netz nicht mitkommt (WLAN), und hebt sie danach wieder an.",
          )}
        >
          <Segmented<(typeof BITRATES)[number]["value"]>
            className="flex-wrap"
            label={t("Bitrate")}
            value={
              (BITRATES.find((b) => Number(b.value) === s.bitrateMbit)?.value ??
                "0") as (typeof BITRATES)[number]["value"]
            }
            onChange={(v) => update({ ...s, bitrateMbit: Number(v) })}
            options={BITRATES.map((x) => ({
              value: x.value,
              label: "label" in x ? x.label : t("Automatisch"),
            }))}
          />
        </Setting>
        <Setting
          title={t("Videoformat")}
          hint={t(
            "AV1 und HEVC zeigen bei gleicher Bitrate ein deutlich schärferes Bild als H.264, vor allem über WLAN. „Automatisch“ nimmt das Beste, das beide Rechner in Hardware können: AV1, sonst HEVC, sonst H.264.",
          )}
        >
          <Segmented<VideoCodec>
            className="flex-wrap"
            label={t("Videoformat")}
            value={CODECS.some((c) => c.value === s.codec) ? s.codec : "auto"}
            onChange={(v) => update({ ...s, codec: v })}
            options={CODECS.map((x) => ({ value: x.value, label: x.label ?? t("Automatisch") }))}
          />
        </Setting>
        <Setting
          title={t("Nach Verlusten")}
          hint={t(
            "Gehen über WLAN Pakete verloren, wartet das Bild normalerweise kurz auf ein frisches Vollbild und ist dann sofort scharf. „Flüssig“ lässt es weiterlaufen; verschmierte Stellen heilen in etwa einer halben Sekunde, und die Bitrate springt nicht. Wirkt bei Hosts mit NVIDIA-Grafik.",
          )}
        >
          <Segmented<"sharp" | "smooth">
            label={t("Nach Verlusten")}
            value={s.smooth ? "smooth" : "sharp"}
            onChange={(v) => update({ ...s, smooth: v === "smooth" })}
            options={[
              { value: "sharp", label: t("Scharf") },
              { value: "smooth", label: t("Flüssig") },
            ]}
          />
        </Setting>
        <Setting
          title={t("Mikrofon")}
          hint={t(
            "Programme auf dem Host hören das Mikrofon dieses Rechners, von Beginn der Sitzung an. In der Leiste des Videofensters lässt es sich jederzeit an- und ausschalten.",
          )}
        >
          <Switch
            aria-label={t("Mikrofon")}
            checked={s.microphone}
            onChange={(e) => update({ ...s, microphone: e.target.checked })}
          />
        </Setting>
      </section>
      <div>
        <Button
          variant="outline"
          size="sm"
          disabled={!changed}
          onClick={() => update(DEFAULT_SETTINGS)}
        >
          {t("Auf Standard zurücksetzen")}
        </Button>
      </div>
    </>
  );
}

function ThemeSetting() {
  const { choice } = useTheme();
  return (
    <Segmented<Theme | "system">
      label={t("Design")}
      value={choice ?? "system"}
      onChange={(v) => chooseTheme(v === "system" ? null : v)}
      options={[
        { value: "system", label: t("Wie das System") },
        { value: "light", label: t("Hell") },
        { value: "dark", label: t("Dunkel") },
      ]}
    />
  );
}

/** The app itself: how it looks, what it speaks (its own choice, or as the system), and
 * new versions. */
function AppSettings() {
  return (
    <section className="flex max-w-[900px] flex-col divide-y divide-border rounded-xl border border-border bg-card">
      <Setting title={t("Design")} hint={t("Hell oder dunkel. Das Videofenster bleibt dunkel.")}>
        <ThemeSetting />
      </Setting>
      <Setting
        title={t("Sprache")}
        hint={t("Gilt auch für das Videofenster, dort ab der nächsten Sitzung.")}
      >
        <Segmented<Language | "system">
          label={t("Sprache")}
          value={languageChoice() ?? "system"}
          onChange={(v) => chooseLanguage(v === "system" ? null : v)}
          options={[
            { value: "system", label: t("Wie das System") },
            { value: "de", label: "Deutsch" },
            { value: "en", label: "English" },
          ]}
        />
      </Setting>
      {inApp() && (
        <Setting
          title={t("Neue Versionen")}
          hint={t(
            "Fragt GitHub nach der neuesten Version, sonst nichts und niemanden. Von selbst nur, wenn du es unten einschaltest.",
          )}
        >
          <UpdateSettings />
        </Setting>
      )}
    </section>
  );
}

/** Settings of the host on this computer. */
function HostSettings({ host }: { host: HostStatus }) {
  const queryClient = useQueryClient();
  const refresh = () => queryClient.invalidateQueries({ queryKey: ["this-machine"] });
  const boost = useMutation({ mutationFn: actions.setGpuBoost, onSuccess: refresh });
  const unpair = useMutation({ mutationFn: actions.unpairFromHost, onSuccess: refresh });
  const watch = useMutation({
    mutationFn: (d: { key: string; viewOnly: boolean }) => actions.setViewOnly(d.key, d.viewOnly),
    onSuccess: refresh,
  });
  const failed = unpair.error ?? watch.error;
  return (
    <section className="flex max-w-[900px] flex-col divide-y divide-border rounded-xl border border-border bg-card">
      {host.viewer && (
        <Setting
          title={t("Im Browser öffnen")}
          hint={t(
            "Für Handy, Tablet oder einen Rechner ohne Fernsicht: mit der Kamera auf den Code zeigen oder die Adresse eintippen. Die PIN steckt nicht im Code, sie kommt von „Gerät koppeln“.",
          )}
        >
          <ViewerAddress viewer={host.viewer} />
        </Setting>
      )}
      <Setting
        title="Tailscale"
        hint={t(
          "Ein VPN zwischen deinen eigenen Geräten. Läuft es hier und auf dem anderen Gerät, verbindet sich Fernsicht auch von unterwegs: Gekoppelte Geräte merken sich die Adresse in der nächsten Sitzung von selbst.",
        )}
      >
        <TailnetInfo tailnet={host.tailnet} />
      </Setting>
      <Setting
        title={t("Grafikkarte während Sitzungen hochtakten")}
        hint={t(
          "Zwischen zwei Bildern taktet die Grafikkarte herunter, und das nächste Bild braucht zum Kodieren länger. Während eine Sitzung läuft, hält der Host sie deshalb auf vollem Takt und stellt danach alles zurück. Kostet nur in Sitzungen mehr Strom. Gilt für AMD und Intel.",
        )}
      >
        <Switch
          aria-label={t("Hochtakten")}
          checked={host.gpu_boost ?? true}
          disabled={boost.isPending}
          onChange={(e) => boost.mutate(e.target.checked)}
        />
      </Setting>
      {boost.isError && (
        <p role="alert" className="m-0 px-5 py-3 text-xs text-danger">
          {errorText(boost.error)}
        </p>
      )}
      <Setting
        title={t("Gekoppelte Geräte")}
        hint={t(
          "Diese Geräte dürfen sich mit diesem Rechner verbinden. Eines, das nur zusehen darf, bekommt Bild und Ton, aber weder Maus, Tastatur und Controller noch die Zwischenablage. Ein entferntes Gerät muss neu gekoppelt werden. Läuft gerade eine Sitzung mit dem Gerät, endet sie mit der Änderung.",
        )}
      >
        {host.paired.length === 0 ? (
          <p className="m-0 text-muted-foreground">{t("Noch keine.")}</p>
        ) : (
          <ul className="m-0 flex w-full list-none flex-col divide-y divide-border p-0">
            {host.paired.map((d) => (
              <PairedDevice
                key={d.key}
                device={d}
                busy={unpair.isPending || watch.isPending}
                onWatch={(viewOnly) => watch.mutate({ key: d.key, viewOnly })}
                onRemove={() => unpair.mutate(d.key)}
              />
            ))}
          </ul>
        )}
      </Setting>
      {failed && (
        <p role="alert" className="m-0 px-5 py-3 text-xs text-danger">
          {errorText(failed)}
        </p>
      )}
    </section>
  );
}

/** One that may connect here. Removing it asks once: its session ends. */
function PairedDevice({
  device: d,
  busy,
  onWatch,
  onRemove,
}: {
  device: HostStatus["paired"][number];
  busy: boolean;
  onWatch: (viewOnly: boolean) => void;
  onRemove: () => void;
}) {
  const [sure, setSure] = useState(false);
  return (
    <li className="flex flex-col gap-3 py-3 first:pt-0 last:pb-0">
      <div className="flex items-center justify-between gap-3">
        <span className="flex min-w-0 flex-col">
          <span className="truncate font-medium">{d.name}</span>
          <span className="truncate font-mono text-xs text-muted-foreground">{d.key}</span>
        </span>
        {sure ? (
          <span className="flex shrink-0 gap-2">
            <Button size="sm" variant="outline" onClick={() => setSure(false)}>
              {t("Abbrechen")}
            </Button>
            <Button size="sm" variant="destructive" disabled={busy} onClick={onRemove}>
              {t("Entfernen")}
            </Button>
          </span>
        ) : (
          <Button
            size="sm"
            variant="outline"
            disabled={busy}
            aria-label={t("{name} entfernen", { name: d.name })}
            onClick={() => setSure(true)}
          >
            {t("Entfernen")}
          </Button>
        )}
      </div>
      <label className="flex cursor-pointer items-center justify-between gap-3 text-[13px]">
        {t("Darf nur zusehen")}
        <Switch
          checked={d.view_only}
          disabled={busy}
          aria-label={t("{name} darf nur zusehen", { name: d.name })}
          onChange={(e) => onWatch(e.target.checked)}
        />
      </label>
    </li>
  );
}

/** A row: what it is and does on the left, the choice on the right. */
function Setting({
  title,
  hint,
  children,
}: {
  title: string;
  hint: string;
  children: React.ReactNode;
}) {
  return (
    <div className="grid gap-x-8 gap-y-3 px-5 py-4 lg:grid-cols-[minmax(0,1fr)_minmax(0,1.1fr)]">
      <div className="flex flex-col gap-1">
        <h2 className="m-0 text-sm font-semibold">{title}</h2>
        <span className="text-xs leading-normal text-muted-foreground">{hint}</span>
      </div>
      <div className="flex flex-wrap items-start lg:justify-end">{children}</div>
    </div>
  );
}

import { Button, type Language, Segmented, chooseLanguage, languageChoice } from "@fernsicht/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";

import {
  DEFAULT_SETTINGS,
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

const FPS = ["30", "60", "120", "144"] as const;
const BITRATES = [
  { value: "0" },
  { value: "10", label: "10 Mbit/s" },
  { value: "20", label: "20 Mbit/s" },
  { value: "35", label: "35 Mbit/s" },
  { value: "50", label: "50 Mbit/s" },
  { value: "80", label: "80 Mbit/s" },
] as const;

const CODECS: { value: VideoCodec; label?: string }[] = [
  { value: "auto" },
  { value: "av1", label: "AV1" },
  { value: "hevc", label: "HEVC" },
  { value: "h264", label: "H.264" },
];

const sizeKey = (s: StreamSettings): SizeKey =>
  SIZES.find((x) => x.size[0] === s.width && x.size[1] === s.height)?.value ?? "host";

/** How sessions look. Applies to the next session. */
export function SettingsPage() {
  const [s, setS] = useState(loadSettings);
  const update = (next: StreamSettings) => {
    setS(next);
    saveSettings(next);
  };

  return (
    <>
      <div className="flex flex-col gap-1">
        <h1 className="m-0 text-2xl font-semibold tracking-tight">{t("Einstellungen")}</h1>
        <span className="text-muted-foreground">{t("Gilt für die nächste Sitzung.")}</span>
      </div>

      <section className="flex max-w-[640px] flex-col gap-6">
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
          hint={t("Höher fühlt sich direkter an und braucht mehr Bitrate.")}
        >
          <Segmented<(typeof FPS)[number]>
            className="flex-wrap"
            label={t("Bildrate")}
            value={(FPS.find((f) => Number(f) === s.fps) ?? "60") as (typeof FPS)[number]}
            onChange={(v) => update({ ...s, fps: Number(v) })}
            options={FPS.map((f) => ({ value: f, label: `${f} fps` }))}
          />
        </Setting>
        <Setting
          title={t("Bitrate")}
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
        <div>
          <button
            type="button"
            className="cursor-pointer border-0 bg-transparent p-0 text-muted-foreground underline-offset-2 hover:text-foreground hover:underline"
            onClick={() => update(DEFAULT_SETTINGS)}
          >
            {t("Zurücksetzen")}
          </button>
        </div>
      </section>
      <AppSettings />
      {inApp() && <HostSettings />}
    </>
  );
}

/** The app itself: what it speaks (its own choice, or as the system), and
 * new versions. */
function AppSettings() {
  return (
    <section className="flex max-w-[640px] flex-col gap-6 border-t border-border pt-6">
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

/** Settings of the host on this computer, when one runs. */
function HostSettings() {
  const queryClient = useQueryClient();
  const { data } = useQuery(thisMachineQuery);
  const refresh = () => queryClient.invalidateQueries({ queryKey: ["this-machine"] });
  const boost = useMutation({ mutationFn: actions.setGpuBoost, onSuccess: refresh });
  const unpair = useMutation({ mutationFn: actions.unpairFromHost, onSuccess: refresh });
  const watch = useMutation({
    mutationFn: (d: { key: string; viewOnly: boolean }) => actions.setViewOnly(d.key, d.viewOnly),
    onSuccess: refresh,
  });
  const host = data?.host;
  if (!host) return null;
  const failed = unpair.error ?? watch.error;
  return (
    <section className="flex max-w-[640px] flex-col gap-6 border-t border-border pt-6">
      <h2 className="m-0 text-lg font-semibold tracking-tight">{t("Dieser Rechner als Host")}</h2>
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
        <label className="flex cursor-pointer items-center gap-2">
          <input
            type="checkbox"
            checked={host.gpu_boost ?? true}
            disabled={boost.isPending}
            onChange={(e) => boost.mutate(e.target.checked)}
            className="m-0 size-4 accent-foreground"
          />
          {t("Hochtakten")}
        </label>
      </Setting>
      {boost.isError && (
        <p role="alert" className="m-0 text-xs text-muted-foreground">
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
          <ul className="m-0 flex list-none flex-col gap-2 p-0">
            {host.paired.map((d) => (
              <li key={d.key} className="flex items-center justify-between gap-3">
                <span className="flex flex-col">
                  <span className="font-medium">{d.name}</span>
                  <span className="font-mono text-xs text-muted-foreground">{d.key}</span>
                  <label className="mt-1 flex cursor-pointer items-center gap-2 text-xs">
                    <input
                      type="checkbox"
                      checked={d.view_only}
                      disabled={watch.isPending}
                      aria-label={t("{name} darf nur zusehen", { name: d.name })}
                      onChange={(e) => watch.mutate({ key: d.key, viewOnly: e.target.checked })}
                      className="m-0 size-3.5 accent-foreground"
                    />
                    {t("Darf nur zusehen")}
                  </label>
                </span>
                <Button
                  size="sm"
                  variant="outline"
                  disabled={unpair.isPending}
                  aria-label={t("{name} entfernen", { name: d.name })}
                  onClick={() => unpair.mutate(d.key)}
                >
                  {t("Entfernen")}
                </Button>
              </li>
            ))}
          </ul>
        )}
      </Setting>
      {failed && (
        <p role="alert" className="m-0 text-xs text-muted-foreground">
          {errorText(failed)}
        </p>
      )}
    </section>
  );
}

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
    <div className="flex flex-col gap-2">
      <h2 className="m-0 text-sm font-semibold">{title}</h2>
      <span className="text-xs leading-normal text-muted-foreground">{hint}</span>
      <div className="flex flex-wrap">{children}</div>
    </div>
  );
}

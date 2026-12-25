import { SessionEnded, SessionView } from "@fernsicht/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate, useParams, useSearch } from "@tanstack/react-router";
import { AppWindow, Unplug } from "lucide-react";
import { useEffect } from "react";

import { actions, deviceQuery, errorText, inApp, sessionQuery, showSession } from "../lib/api";
import type { FileProgress } from "../lib/bindings/FileProgress";
import { t } from "../strings";
import { SentFile } from "./session-file";

/**
 * Running session. In the desktop app the video itself is drawn by the
 * native winit/Vulkan window (no webview in the image path); this view is
 * its control surface and the same layout the web viewer uses.
 */
export function SessionPage() {
  const { deviceId } = useParams({ from: "/session/$deviceId" });
  const { mode } = useSearch({ from: "/session/$deviceId" });
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const app = inApp();
  const { data: device } = useQuery({ ...deviceQuery(deviceId), enabled: !app });
  const { data: session } = useQuery(sessionQuery(deviceId));
  const name = session?.deviceName ?? device?.name ?? "…";
  const back = () => void navigate({ to: "/devices" });

  // The video window's own toolbar switches the mode, too: follow it when it
  // changes there.
  const gaming = session?.stats?.gaming;
  useEffect(() => {
    if (gaming === undefined) return;
    void navigate({ to: ".", search: { mode: gaming ? "gaming" : "desktop" }, replace: true });
  }, [gaming, navigate]);

  const connect = useMutation({
    mutationFn: (takeOver: boolean) => actions.connect(deviceId, mode === "gaming", takeOver),
    onSuccess: (started) => showSession(queryClient, deviceId, started),
  });

  if (app && session?.error?.code === "busy" && !session.active) {
    return (
      <SessionEnded
        title={t("{name} ist in Benutzung", { name })}
        reason={errorText(connect.error ?? session.error)}
        action={t("Übernehmen")}
        onAction={() => connect.mutate(true)}
        pending={connect.isPending}
        back={t("Zurück zu den Geräten")}
        onBack={back}
      />
    );
  }
  if (app && session?.error && !session.active) {
    return (
      <SessionEnded
        title={t("Sitzung mit {name} beendet", { name })}
        reason={errorText(connect.error ?? session.error)}
        action={t("Erneut verbinden")}
        onAction={() => connect.mutate(false)}
        pending={connect.isPending}
        back={t("Zurück zu den Geräten")}
        onBack={back}
      />
    );
  }
  if (app && session && !session.active) {
    return (
      <SessionEnded
        title={t("Sitzung mit {name} beendet", { name })}
        action={t("Zurück zu den Geräten")}
        onAction={back}
      />
    );
  }

  return (
    <SessionView
      session={{
        deviceName: name,
        width: 2560,
        height: 1440,
        encrypted: true,
      }}
      stats={session?.stats ?? undefined}
      mode={mode}
      onModeChange={(m) => {
        void actions.setMode(m === "gaming");
        void navigate({ to: ".", search: { mode: m }, replace: true });
      }}
      muted={session?.stats?.muted}
      onMuteChange={(muted) => void actions.setMuted(muted)}
      onSendKeys={(codes) => void actions.sendKeys(codes)}
      monitors={session?.stats?.monitors}
      onSelectMonitor={(i) => void actions.selectMonitor(i)}
      onDisconnect={() => void actions.disconnect().then(back)}
    >
      {app ? (
        <NativeWindowNotice name={name} away={session?.away ?? false} file={session?.file} />
      ) : undefined}
    </SessionView>
  );
}

function NativeWindowNotice({
  name,
  away,
  file,
}: {
  name: string;
  away: boolean;
  file?: FileProgress | null;
}) {
  if (away) {
    return (
      <div
        role="status"
        className="flex max-w-[520px] flex-col items-center gap-3 p-6 text-center text-muted-foreground"
      >
        <Unplug size={40} strokeWidth={1.5} aria-hidden />
        <span className="text-foreground">
          {t("Verbindung zu „{name}“ unterbrochen.", { name })}
        </span>
        <span>{t("Die App versucht zwei Minuten lang, sie wiederherzustellen.")}</span>
      </div>
    );
  }
  return (
    <div className="flex max-w-[520px] flex-col items-center gap-3 p-6 text-center text-muted-foreground">
      <AppWindow size={40} strokeWidth={1.5} aria-hidden />
      <span className="text-foreground">
        {t("Das Bild von „{name}“ läuft in einem eigenen Fenster.", { name })}
      </span>
      <span>
        {t(
          "Dort gehen Maus und Tastatur an den Host, im Vollbild auch die Super-Taste und Alt+Tab. Strg+Alt+Umschalt+T öffnet dort die Leiste mit Ton, Latenz, Vollbild und Trennen, ebenso der Zeiger, wenn er oben in der Mitte kurz ruht. Strg+Alt+Entf und Co. gibt es hier oben unter „Tasten senden“.",
        )}
      </span>
      {file ? (
        <SentFile file={file} host={name} />
      ) : (
        <span>
          {t(
            "Dateien und Ordner auf dieses oder das andere Fenster ziehen: Sie gehen in den Download-Ordner von „{name}“.",
            { name },
          )}
        </span>
      )}
    </div>
  );
}

import { FileCheck, FileDown, FileUp, FileX } from "lucide-react";

import type { FileProgress } from "../lib/bindings/FileProgress";
import type { FileStep } from "../lib/bindings/FileStep";
import { type Text, t } from "../strings";

/** Why a file did not get to the host. */
const FAILED: Record<Exclude<FileStep, "moving" | "done">, Text> = {
  unreadable: "Das ist keine lesbare Datei. Ordner bitte vorher packen.",
  changed: "Die Datei wurde währenddessen kürzer.",
  refused: "Der Host nimmt von diesem Gerät keine Dateien an.",
  "not-written": "Der Host konnte sie nicht speichern. Ist dort jemand angemeldet und Platz frei?",
  "no-answer": "Der Host antwortet nicht darauf. Er braucht wohl eine neuere Version.",
  cancelled: "Die Verbindung war weg.",
};

/** The last file sent to the host or by it, and how it goes. */
export function SentFile({ file, host }: { file: FileProgress; host: string }) {
  const { name, state, incoming } = file;
  if (state === "moving") {
    const percent = file.size > 0 ? Math.floor((file.done * 100) / file.size) : 0;
    const label = incoming
      ? t("„{name}“ kommt von „{host}“", { name, host })
      : t("„{name}“ wird gesendet", { name });
    const Way = incoming ? FileDown : FileUp;
    return (
      <div className="flex w-full flex-col items-center gap-2">
        <span className="flex items-center gap-2 text-foreground">
          <Way size={16} aria-hidden />
          {label}: {percent} %
        </span>
        <progress aria-label={label} className="w-full" max={100} value={percent} />
      </div>
    );
  }
  if (state === "done") {
    return (
      <span role="status" className="flex items-center gap-2 text-foreground">
        <FileCheck size={16} aria-hidden />
        {incoming
          ? t("„{name}“ von „{host}“ liegt hier im Download-Ordner.", { name, host })
          : t("„{name}“ liegt auf „{host}“ im Download-Ordner.", { name, host })}
      </span>
    );
  }
  return (
    <span role="alert" className="flex items-center gap-2 text-foreground">
      <FileX size={16} aria-hidden />
      {incoming
        ? t("„{name}“ ist nicht angekommen.", { name })
        : `${t("„{name}“ wurde nicht gesendet.", { name })} ${t(FAILED[state])}`}
    </span>
  );
}

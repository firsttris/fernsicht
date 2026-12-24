import { Button } from "@fernsicht/ui";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";

import { actions, inApp } from "../lib/api";
import {
  isNewer,
  looksByItself,
  setLooksByItself,
  updateQuery,
  versionQuery,
} from "../lib/updates";
import { t } from "../strings";

/** In the navigation: a newer version, once one was found. */
export function UpdateHint() {
  // Also shows what the settings page found.
  const { data } = useQuery({ ...updateQuery, enabled: inApp() && looksByItself() });
  if (!data || !isNewer(data)) return null;
  return (
    <div role="status" className="mt-4 flex flex-col gap-2 rounded-lg border border-border p-3.5">
      <span className="text-xs text-muted-foreground">
        {t("Version {version} ist da.", { version: data.latest })}
      </span>
      <Button size="sm" variant="outline" onClick={() => void actions.openReleases()}>
        {t("Zum Download")}
      </Button>
    </div>
  );
}

/** Settings: this version, and looking for a newer one. */
export function UpdateSettings() {
  const { data: version } = useQuery(versionQuery);
  const update = useQuery({ ...updateQuery, enabled: false });
  const [auto, setAuto] = useState(looksByItself);
  return (
    <div className="flex flex-col items-start gap-3">
      <span>{t("Diese Version: {version}", { version: version ?? "…" })}</span>
      <Button
        size="sm"
        variant="outline"
        disabled={update.isFetching}
        onClick={() => void update.refetch()}
      >
        {t("Nach neuer Version suchen")}
      </Button>
      {update.isError && (
        <p role="alert" className="m-0 text-xs text-muted-foreground">
          {t("GitHub antwortet nicht.")}
        </p>
      )}
      {update.data && !isNewer(update.data) && (
        <p role="status" className="m-0 text-xs text-muted-foreground">
          {t("Das ist die neueste Version.")}
        </p>
      )}
      <label className="flex cursor-pointer items-center gap-2">
        <input
          type="checkbox"
          checked={auto}
          onChange={(e) => {
            setLooksByItself(e.target.checked);
            setAuto(e.target.checked);
          }}
          className="m-0 size-4 accent-foreground"
        />
        {t("Bei jedem Start nachsehen")}
      </label>
    </div>
  );
}

/** What the page does for a session while it runs. */
import { useEffect } from "react";

/** Keeps the screen on, where the browser can (secure pages only). It lets
 * go by itself when the page is hidden, so it is asked again after. */
function useWakeLock(active: boolean) {
  useEffect(() => {
    if (!active || !("wakeLock" in navigator)) return;
    let lock: WakeLockSentinel | undefined;
    let over = false;
    const ask = async () => {
      if (document.visibilityState !== "visible") return;
      try {
        const got = await navigator.wakeLock.request("screen");
        if (over) void got.release();
        else lock = got;
      } catch {
        // Refused (battery saver): the screen follows the device's settings.
      }
    };
    void ask();
    document.addEventListener("visibilitychange", ask);
    return () => {
      over = true;
      document.removeEventListener("visibilitychange", ask);
      void lock?.release();
    };
  }, [active]);
}

/** Has the browser ask before it leaves the page: Ctrl+W and Ctrl+R never
 * reach the host, they would end the session. */
function useLeaveGuard(active: boolean) {
  useEffect(() => {
    if (!active) return;
    const ask = (e: BeforeUnloadEvent) => e.preventDefault();
    window.addEventListener("beforeunload", ask);
    return () => window.removeEventListener("beforeunload", ask);
  }, [active]);
}

/** The screen stays on and the page asks before it goes, while `active`. */
export function useWhileLive(active: boolean) {
  useWakeLock(active);
  useLeaveGuard(active);
}

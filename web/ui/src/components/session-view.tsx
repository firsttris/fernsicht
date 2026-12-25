import {
  Activity,
  ChevronUp,
  Ellipsis,
  Keyboard,
  MousePointer2,
  ZoomOut,
  Maximize,
  Minimize,
  Monitor,
  MonitorPlay,
  Volume2,
  VolumeX,
} from "lucide-react";
import { type ReactNode, useEffect, useRef, useState } from "react";

import { cn } from "../lib/utils";
import { t } from "../strings";
import type { HostMonitors, SessionInfo, SessionMode, SessionStats } from "../types";
import { Button } from "./button";
import { LatencyOverlay } from "./latency-overlay";
import { MenuButton } from "./menu-button";
import { SendKeysMenu } from "./send-keys";

export interface SessionViewProps {
  /** The picture is in this page, under the toolbar. */
  overVideo?: boolean;
  /** The part of the page to stay in (above the on-screen keyboard), CSS px. */
  visible?: { top: number; height: number } | null;
  session: SessionInfo;
  stats: SessionStats | undefined;
  mode: SessionMode;
  /** The host takes no input from here: no modes, and it says so. */
  viewOnly?: boolean;
  onModeChange: (mode: SessionMode) => void;
  /** The sound as it is, where something else switches it, too. */
  muted?: boolean;
  /** The sound button was pressed (muted = true). */
  onMuteChange?: (muted: boolean) => void;
  /** A key combination from the "send keys" menu (Linux key codes). */
  onSendKeys?: (codes: number[]) => void;
  /** The host's monitors; with two or more, a menu switches between them. */
  monitors?: HostMonitors;
  onSelectMonitor?: (index: number) => void;
  /** Opens the on-screen keyboard (the web viewer on phones). */
  onShowKeyboard?: () => void;
  /** Touch screens: the finger clicks where it is, or works as a touchpad. */
  touchMode?: "direct" | "trackpad";
  onTouchModeChange?: (mode: "direct" | "trackpad") => void;
  /** The picture is zoomed in here (pinch); offers a way back. */
  zoomed?: boolean;
  onResetZoom?: () => void;
  /** Fullscreen button (the web viewer; the app's window has its own). */
  fullscreen?: boolean;
  onFullscreenChange?: (on: boolean) => void;
  onDisconnect: () => void;
  /** The video surface. Defaults to a placeholder frame. */
  children?: ReactNode;
}

/**
 * Running session: video, floating toolbar, latency overlay.
 * Strg+Alt+F toggles toolbar and overlay.
 */
export function SessionView({
  session,
  stats,
  mode,
  viewOnly = false,
  onModeChange,
  muted: mutedElsewhere,
  onMuteChange,
  onSendKeys,
  monitors,
  onSelectMonitor,
  onShowKeyboard,
  touchMode,
  onTouchModeChange,
  zoomed = false,
  onResetZoom,
  fullscreen = false,
  onFullscreenChange,
  onDisconnect,
  overVideo = false,
  visible,
  children,
}: SessionViewProps) {
  const [chromeVisible, setChromeVisible] = useState(true);
  // On a phone the numbers would cover much of the picture.
  const [showStats, setShowStats] = useState(() => !fingers());
  const [muted, setMuted] = useState(false);
  useEffect(() => {
    if (mutedElsewhere !== undefined) setMuted(mutedElsewhere);
  }, [mutedElsewhere]);
  const toolbar = useRef<HTMLDivElement>(null);
  const [focusToolbar, setFocusToolbar] = useState(false);

  // Strg+Alt+F shows and hides the toolbar; Strg+Alt+T takes the keyboard
  // into it (every other key goes to the host).
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!e.ctrlKey || !e.altKey) return;
      const key = e.key.toLowerCase();
      if (key === "f") {
        e.preventDefault();
        setChromeVisible((v) => !v);
      } else if (key === "t") {
        e.preventDefault();
        setChromeVisible(true);
        setFocusToolbar(true);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  useEffect(() => {
    if (!focusToolbar || !chromeVisible) return;
    toolbar.current?.querySelector<HTMLElement>("button")?.focus();
    setFocusToolbar(false);
  }, [focusToolbar, chromeVisible]);

  return (
    <div
      // The bars lie on the picture there: dark, as the picture's frame.
      data-theme={overVideo ? "dark" : undefined}
      className="relative h-dvh overflow-hidden bg-stage text-foreground"
      style={
        visible ? { height: visible.height, transform: `translateY(${visible.top}px)` } : undefined
      }
    >
      <div
        className="absolute inset-0 flex items-center justify-center bg-stage"
        // A finger on the picture puts the toolbar away.
        onPointerDown={(e) => {
          if (overVideo && e.pointerType === "touch") setChromeVisible(false);
        }}
      >
        {children ?? <VideoPlaceholder session={session} />}
      </div>

      {!chromeVisible && (
        <Button
          size="icon"
          variant="outline"
          aria-label={t("Leiste einblenden")}
          className="absolute top-[max(0.5rem,env(safe-area-inset-top))] right-[max(0.5rem,env(safe-area-inset-right))] hidden size-11 rounded-full bg-overlay opacity-70 pointer-coarse:flex"
          onClick={() => setChromeVisible(true)}
        >
          <Ellipsis size={20} />
        </Button>
      )}

      {chromeVisible && (
        <>
          {/* Toolbar and overlay share one column so the overlay always sits
              below the toolbar, however often the toolbar wraps (phones). */}
          <div className="pointer-events-none absolute inset-x-4 top-3.5 flex flex-col gap-3">
            <div
              ref={toolbar}
              role="toolbar"
              aria-label="Session"
              aria-keyshortcuts="Control+Alt+T"
              className="pointer-events-auto flex max-w-full flex-wrap items-center justify-center gap-1 self-center rounded-xl border border-border bg-overlay p-1.5 backdrop-blur pointer-coarse:[&_button]:min-h-11 pointer-coarse:[&_button]:min-w-11"
              // A click here leaves the focus where it was: typing right
              // after still goes to the host.
              onMouseDown={(e) => e.preventDefault()}
              // Esc gives the keyboard back to the host.
              onKeyDown={(e) => {
                if (e.key === "Escape") {
                  (document.activeElement as HTMLElement | null)?.blur();
                }
              }}
            >
              <div className="mr-1 flex items-center gap-2 border-r border-border pr-2.5 pl-1.5">
                <span className="size-2 rounded-full bg-success" aria-hidden />
                <span className="font-semibold">{session.deviceName}</span>
                <span className="text-xs text-muted-foreground max-sm:hidden">
                  {session.encrypted && t("verschlüsselt")}
                </span>
              </div>
              {viewOnly && <span className="px-2 text-sm">{t("Nur ansehen")}</span>}
              {(viewOnly ? [] : (["desktop", "gaming"] as const)).map((m) => (
                <Button
                  key={m}
                  size="sm"
                  variant={mode === m ? "secondary" : "ghost"}
                  aria-pressed={mode === m}
                  onClick={() => onModeChange(m)}
                  className={cn(mode !== m && "text-muted-foreground")}
                >
                  {t(m === "desktop" ? "Desktop" : "Gaming")}
                </Button>
              ))}
              <Divider />
              {onShowKeyboard && (
                <Button
                  size="icon"
                  variant="ghost"
                  aria-label={t("Bildschirmtastatur")}
                  onClick={onShowKeyboard}
                >
                  <Keyboard size={16} />
                </Button>
              )}
              {onSendKeys && <SendKeysMenu onSend={onSendKeys} />}
              {touchMode && onTouchModeChange && (
                <Button
                  size="icon"
                  variant="ghost"
                  aria-label={t("Touchpad-Modus")}
                  aria-pressed={touchMode === "trackpad"}
                  onClick={() =>
                    onTouchModeChange(touchMode === "trackpad" ? "direct" : "trackpad")
                  }
                >
                  <MousePointer2 size={16} />
                </Button>
              )}
              {zoomed && onResetZoom && (
                <Button
                  size="icon"
                  variant="ghost"
                  aria-label={t("Zoom zurücksetzen")}
                  onClick={onResetZoom}
                >
                  <ZoomOut size={16} />
                </Button>
              )}
              {monitors && monitors.list.length > 1 && onSelectMonitor && (
                <MenuButton
                  label={t("Bildschirm wählen")}
                  icon={<Monitor size={16} />}
                  items={monitors.list.map((m, i) => ({
                    label: `${t("Bildschirm {n}", { n: i + 1 })} · ${m.name} · ${m.width}×${m.height}`,
                    checked: i === monitors.current,
                    onSelect: () => onSelectMonitor(i),
                  }))}
                />
              )}
              <Button
                size="icon"
                variant="ghost"
                aria-label={t(muted ? "Ton einschalten" : "Ton ausschalten")}
                aria-pressed={muted}
                onClick={() => {
                  onMuteChange?.(!muted);
                  setMuted(!muted);
                }}
              >
                {muted ? <VolumeX size={16} /> : <Volume2 size={16} />}
              </Button>
              {onFullscreenChange && (
                <Button
                  size="icon"
                  variant="ghost"
                  aria-label={t(fullscreen ? "Vollbild verlassen" : "Vollbild")}
                  aria-pressed={fullscreen}
                  onClick={() => onFullscreenChange(!fullscreen)}
                >
                  {fullscreen ? <Minimize size={16} /> : <Maximize size={16} />}
                </Button>
              )}
              {stats && (
                <Button
                  size="icon"
                  variant="ghost"
                  aria-label={t("Latenz anzeigen")}
                  aria-pressed={showStats}
                  onClick={() => setShowStats(!showStats)}
                >
                  <Activity size={16} />
                </Button>
              )}
              <Button
                size="icon"
                variant="ghost"
                aria-label={t("Leiste ausblenden")}
                className="hidden pointer-coarse:inline-flex"
                onClick={() => setChromeVisible(false)}
              >
                <ChevronUp size={16} />
              </Button>
              <Divider />
              <Button size="sm" variant="destructive" onClick={onDisconnect}>
                {t("Trennen")}
              </Button>
            </div>

            {stats && showStats && (
              <LatencyOverlay stats={stats} className="pointer-events-auto self-end" />
            )}
          </div>

          <div className="absolute bottom-4 left-4 hidden items-center gap-2 sm:pointer-fine:flex rounded-lg border border-border bg-overlay px-2.5 py-1.5 text-xs text-muted-foreground">
            <Kbd>{t("Strg")}</Kbd>
            <Kbd>Alt</Kbd>
            <Kbd>F</Kbd>
            {t("Leiste ein- und ausblenden")} ·<Kbd>{t("Strg")}</Kbd>
            <Kbd>Alt</Kbd>
            <Kbd>T</Kbd>
            {t("Leiste per Tastatur")}
          </div>
        </>
      )}
    </div>
  );
}

/** Whether this device is used with fingers. */
const fingers = () => globalThis.matchMedia?.("(pointer: coarse)").matches ?? false;

function Divider() {
  return <span className="mx-1 h-5 w-px bg-border" aria-hidden />;
}

function Kbd({ children }: { children: ReactNode }) {
  return (
    <kbd className="rounded border border-ring/60 px-1.5 py-px font-mono text-foreground">
      {children}
    </kbd>
  );
}

function VideoPlaceholder({ session }: { session: SessionInfo }) {
  return (
    <div className="flex aspect-video w-[78%] max-w-[980px] flex-col items-center justify-center gap-2 rounded-lg border border-dashed border-input text-muted-foreground">
      <MonitorPlay size={40} strokeWidth={1.5} aria-hidden />
      <span>
        {t("Videostream von „{name}“", { name: session.deviceName })} – {session.width} ×{" "}
        {session.height}
      </span>
    </div>
  );
}

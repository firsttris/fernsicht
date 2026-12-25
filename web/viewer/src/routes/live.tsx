/**
 * A browser session with a host: the picture (`remote-screen.tsx`) under
 * the toolbar, the overlay's numbers, and what is shown when it ends.
 */
import { type HostMonitors, type SessionMode, type SessionStats, SessionView } from "@fernsicht/ui";
import { useEffect, useRef, useState } from "react";

import { canRead } from "../lib/clipboard";
import { avoidHevc, showsNoHevc } from "../lib/codecs";
import { useFullscreen } from "../lib/fullscreen";
import {
  type FrameTiming,
  type HostStats,
  type LiveSession,
  type StatsSample,
  meanTiming,
  parseToBrowser,
  summarize,
} from "../lib/host";
import { NO_ZOOM, type TouchMode, type Zoom } from "../lib/touch";
import { useVisiblePart } from "../lib/viewport";
import { useWhileLive } from "../lib/while-live";
import { t } from "../strings";
import { isOver, useConnectionPhase } from "./connection-phase";
import { useMicrophone } from "./microphone";
import { RemoteScreen } from "./remote-screen";
import { SessionOver } from "./session-over";
import { fileText, pickFiles, sendClipboard, useFiles, useSharedClipboard } from "./shared";
import { TextInput, toggleKeyboard, useTouchScreen } from "./text-input";

export function LiveSessionPage({
  session,
  mode,
  onModeChange,
  onReconnected,
  onEnd,
}: {
  session: LiveSession;
  mode: SessionMode;
  onModeChange: (m: SessionMode) => void;
  /** The next session with the same host is there. */
  onReconnected: (session: LiveSession) => void;
  onEnd: () => void;
}) {
  const [stats, setStats] = useState<SessionStats>();
  const [noHevc, setNoHevc] = useState(false);
  const phase = useConnectionPhase(session);
  useWhileLive(phase === "live" || phase === "interrupted");
  const [size, setSize] = useState({ width: session.width, height: session.height });
  const [fullscreen, setFullscreen] = useFullscreen();
  const [monitors, setMonitors] = useState<HostMonitors>();
  const [touchMode, setTouchMode] = useState<TouchMode>("direct");
  const [muted, setMuted] = useState(false);
  // Decode and display times of the frames shown, gathered by the screen.
  const frameTimes = useRef<FrameTiming[]>([]);
  const [zoom, setZoom] = useState<Zoom>(NO_ZOOM);
  const keyboard = useRef<HTMLInputElement>(null);
  const touch = useTouchScreen();
  const visible = useVisiblePart();
  const share = useSharedClipboard(session);
  const files = useFiles(session);
  const microphone = useMicrophone(session);
  const notice = microphone.problem ?? (files.file && fileText(files.file));

  // The overlay, once per second; the host's share comes on the channel.
  useEffect(() => {
    let host: HostStats | null = null;
    let previous: StatsSample | null = null;
    const onMessage = (e: MessageEvent) => {
      // Binary messages are the pointer's; anything unknown is not for us.
      const m = parseToBrowser(e.data);
      if (m?.type === "monitors") {
        setMonitors({ current: m.current, list: m.list });
      } else if (m?.type === "stats") {
        host = m;
        if (m.width && m.height) setSize({ width: m.width, height: m.height });
      }
    };
    session.channel.addEventListener("message", onMessage);
    const timer = setInterval(() => {
      void session.pc.getStats().then((report) => {
        const r = summarize(
          report as unknown as Map<string, Record<string, unknown>>,
          previous,
          host,
          meanTiming(frameTimes.current.splice(0)),
        );
        previous = r.sample;
        setStats(r.stats);
        if (showsNoHevc(host?.codec, r.sample)) {
          avoidHevc();
          setNoHevc(true);
          session.close();
        }
      });
    }, 1000);
    return () => {
      clearInterval(timer);
      session.channel.removeEventListener("message", onMessage);
    };
  }, [session]);

  if (isOver(phase) || noHevc) {
    return (
      <SessionOver
        hostName={session.hostName}
        ending={noHevc ? "no-hevc" : phase === "unreached" ? "unreached" : "ended"}
        onReconnected={onReconnected}
        onConnectPage={onEnd}
      />
    );
  }

  return (
    <SessionView
      overVideo
      visible={visible}
      session={{
        deviceName: session.hostName,
        width: size.width,
        height: size.height,
        encrypted: true,
      }}
      stats={stats}
      mode={mode}
      viewOnly={session.viewOnly}
      onModeChange={onModeChange}
      onMuteChange={setMuted}
      microphone={microphone.on}
      onMicrophoneChange={microphone.toggle}
      fullscreen={fullscreen}
      // No button where pages cannot go full screen (the iPhone).
      onFullscreenChange={document.fullscreenEnabled ? setFullscreen : undefined}
      monitors={monitors}
      onSelectMonitor={(i) => session.send({ t: "monitor", i })}
      onShowKeyboard={
        session.viewOnly
          ? undefined
          : () => toggleKeyboard(keyboard.current, touch, visible !== null)
      }
      touchMode={touch && !session.viewOnly ? touchMode : undefined}
      onTouchModeChange={setTouchMode}
      zoomed={zoom.scale > 1}
      onResetZoom={() => setZoom(NO_ZOOM)}
      onSendKeys={session.viewOnly ? undefined : (codes) => sendKeys(session, codes)}
      onSendFiles={session.viewOnly ? undefined : () => pickFiles(files.send)}
      onSendClipboard={session.viewOnly || !canRead() ? undefined : () => void sendClipboard(share)}
      drop={files.drop}
      onDisconnect={() => {
        session.close();
        onEnd();
      }}
    >
      <RemoteScreen
        session={session}
        // Gaming mode is about input: nothing to capture here.
        mode={session.viewOnly ? "desktop" : mode}
        muted={muted}
        frameTimes={frameTimes}
        touchMode={touchMode}
        zoom={zoom}
        onZoom={setZoom}
        share={share}
      />
      <TextInput session={session} input={keyboard} />
      {notice && (
        <div
          role="status"
          className="pointer-events-none absolute inset-x-0 bottom-16 mx-auto w-fit max-w-[90%] truncate rounded-md bg-background/90 px-4 py-2 text-sm shadow-lg"
        >
          {notice}
        </div>
      )}
      {(phase === "connecting" || phase === "interrupted") && (
        <div
          role="status"
          className="pointer-events-none absolute inset-x-0 top-1/3 mx-auto w-fit rounded-md bg-background/90 px-4 py-2 text-sm shadow-lg"
        >
          {t(PHASE_TEXT[phase])}
        </div>
      )}
    </SessionView>
  );
}

/** What a phase says over the picture. */
const PHASE_TEXT = {
  connecting: "Verbindung wird aufgebaut …",
  interrupted: "Verbindung unterbrochen …",
} as const;

/** Pressed in order, released in reverse, like a person would. */
function sendKeys(session: LiveSession, codes: number[]) {
  for (const c of codes) session.send({ t: "k", c, p: true });
  for (const c of [...codes].reverse()) session.send({ t: "k", c, p: false });
}

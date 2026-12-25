/**
 * Which video formats this browser asks the host for. The host takes AV1
 * before HEVC before H.264. Browsers list HEVC only where the hardware
 * decodes it, but AV1 also where the processor has to: HEVC is quicker
 * then, and spares the battery.
 */

const AV1 = "video/av1";
const HEVC = "video/h265";

/** This browser took HEVC and showed nothing. */
const NO_HEVC = "fernsicht.no-hevc";

type Listed = { mimeType: string };

const is = (mime: string) => (c: Listed) => c.mimeType.toLowerCase() === mime;

/** `codecs` without those not to ask for. */
export function wanted<C extends Listed>(
  codecs: readonly C[],
  can: { av1InHardware: boolean; hevcWorks: boolean },
): C[] {
  const left = can.hevcWorks ? [...codecs] : codecs.filter((c) => !is(HEVC)(c));
  return !can.av1InHardware && left.some(is(HEVC)) ? left.filter((c) => !is(AV1)(c)) : left;
}

/** Whether AV1 is decoded in hardware; `true` where the browser does not
 * say, so that its own list counts. */
async function av1InHardware(): Promise<boolean> {
  try {
    const info = await navigator.mediaCapabilities.decodingInfo({
      type: "webrtc",
      video: {
        contentType: "video/AV1",
        width: 1920,
        height: 1080,
        framerate: 60,
        bitrate: 20_000_000,
      },
    });
    return info.powerEfficient;
  } catch {
    return true;
  }
}

/** Sets what `video` asks for; leaves it alone where the browser cannot. */
export async function chooseCodecs(video: RTCRtpTransceiver): Promise<void> {
  try {
    const listed = RTCRtpReceiver.getCapabilities("video")?.codecs ?? [];
    if (!listed.some(is(HEVC))) return;
    const can = { av1InHardware: await av1InHardware(), hevcWorks: hevcWorks() };
    video.setCodecPreferences(wanted(listed, can));
  } catch {
    // The browser's own list.
  }
}

function hevcWorks(): boolean {
  try {
    return localStorage.getItem(NO_HEVC) === null;
  } catch {
    return true;
  }
}

/** Never ask for HEVC again in this browser. */
export function avoidHevc() {
  try {
    localStorage.setItem(NO_HEVC, "1");
  } catch {
    // Storage unavailable: it is found out again.
  }
}

/** Frames of a stream that must have come before it counts as unshowable:
 * two seconds' worth, so a slow start does not. */
const FRAMES_ENOUGH = 120;

/** HEVC arrives, and nothing of it is ever decoded. */
export const showsNoHevc = (
  codec: string | undefined,
  s: { framesReceived: number; framesDecoded: number },
): boolean => codec === "HEVC" && s.framesDecoded === 0 && s.framesReceived >= FRAMES_ENOUGH;

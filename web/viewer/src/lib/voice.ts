/** The microphone for the host's programs. */

/**
 * The host's answer, asking for 10 ms of sound per packet instead of the
 * usual 20 (`a=ptime`, RFC 8866): half the wait before a word leaves.
 */
export function shortPackets(sdp = ""): string {
  // Before the first attribute of the sound's section.
  return sdp.replace(/^(m=audio [\s\S]*?\r?\n)(?=a=)/m, "$1a=ptime:10\r\n");
}

/** Why there is no sound from the microphone. */
export type NoVoice = "insecure" | "denied" | "none";

/** The microphone's track, or why there is none. */
export async function openMicrophone(
  devices: MediaDevices | undefined = navigator.mediaDevices,
): Promise<MediaStreamTrack | NoVoice> {
  // Browsers leave it out on pages that are not secure.
  if (!devices?.getUserMedia) return "insecure";
  try {
    const stream = await devices.getUserMedia({
      // The host's sound comes out of the speakers here.
      audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true },
    });
    return stream.getAudioTracks()[0] ?? "none";
  } catch (e) {
    return e instanceof DOMException && e.name === "NotAllowedError" ? "denied" : "none";
  }
}

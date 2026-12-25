import { afterEach, describe, expect, it, vi } from "vitest";

import { avoidHevc, chooseCodecs, showsNoHevc, wanted } from "./codecs";

const list = (...names: string[]) => names.map((n) => ({ mimeType: `video/${n}` }));
const all = list("VP8", "rtx", "H264", "AV1", "H265");

afterEach(() => {
  vi.unstubAllGlobals();
  localStorage.clear();
});

describe("video formats asked for", () => {
  it("takes HEVC in hardware before AV1 in software, and nothing else away", () => {
    const fine = { av1InHardware: true, hevcWorks: true };
    expect(wanted(all, fine)).toEqual(all);
    expect(wanted(all, { ...fine, av1InHardware: false })).toEqual(
      list("VP8", "rtx", "H264", "H265"),
    );
    // Without HEVC, AV1 in software is still the best there is.
    const without = list("VP8", "rtx", "H264", "AV1");
    expect(wanted(without, { ...fine, av1InHardware: false })).toEqual(without);
    expect(wanted(all, { av1InHardware: false, hevcWorks: false })).toEqual(without);
  });

  it("asks the browser what its hardware does, and keeps away from HEVC that failed", async () => {
    vi.stubGlobal("RTCRtpReceiver", { getCapabilities: () => ({ codecs: all }) });
    vi.stubGlobal("navigator", {
      mediaCapabilities: { decodingInfo: async () => ({ powerEfficient: false }) },
    });
    const setCodecPreferences = vi.fn();
    const video = { setCodecPreferences } as unknown as RTCRtpTransceiver;
    await chooseCodecs(video);
    expect(setCodecPreferences).toHaveBeenLastCalledWith(list("VP8", "rtx", "H264", "H265"));
    avoidHevc();
    await chooseCodecs(video);
    expect(setCodecPreferences).toHaveBeenLastCalledWith(list("VP8", "rtx", "H264", "AV1"));
  });

  it("notices HEVC that is never decoded", () => {
    expect(showsNoHevc("HEVC", { framesReceived: 200, framesDecoded: 0 })).toBe(true);
    expect(showsNoHevc("HEVC", { framesReceived: 30, framesDecoded: 0 })).toBe(false);
    expect(showsNoHevc("HEVC", { framesReceived: 200, framesDecoded: 1 })).toBe(false);
    expect(showsNoHevc("AV1", { framesReceived: 200, framesDecoded: 0 })).toBe(false);
    expect(showsNoHevc(undefined, { framesReceived: 200, framesDecoded: 0 })).toBe(false);
  });
});

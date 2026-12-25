import { expect, it, vi } from "vitest";

import { openMicrophone, shortPackets } from "./voice";

it("asks for short packets in the sound's section only", () => {
  const video = "m=video 9 UDP/TLS/RTP/SAVPF 96\r\nc=IN IP4 0.0.0.0\r\na=mid:0\r\n";
  const audio = "m=audio 9 UDP/TLS/RTP/SAVPF 111\r\nc=IN IP4 0.0.0.0\r\n";
  expect(shortPackets(`v=0\r\n${video}${audio}a=mid:1\r\n`)).toBe(
    `v=0\r\n${video}${audio}a=ptime:10\r\na=mid:1\r\n`,
  );
  expect(shortPackets(video)).toBe(video);
  expect(shortPackets(undefined)).toBe("");
});

it("opens the microphone or says why not", async () => {
  const devices = (getUserMedia: () => Promise<unknown>) =>
    ({ getUserMedia: vi.fn(getUserMedia) }) as unknown as MediaDevices;
  const failed = (name: string) =>
    openMicrophone(devices(() => Promise.reject(new DOMException("", name))));
  const track = {};
  expect(await openMicrophone(devices(async () => ({ getAudioTracks: () => [track] })))).toBe(
    track,
  );
  expect(await failed("NotAllowedError")).toBe("denied");
  expect(await failed("NotFoundError")).toBe("none");
  // A page that is not secure has no `mediaDevices`.
  expect(await openMicrophone(undefined)).toBe("insecure");
});

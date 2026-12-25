/** The microphone button of a session. */
import { act, cleanup, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";

import { currentSession } from "../lib/host";
import { FakePeerConnection, installFakes } from "../test-rtc";
import { renderViewer } from "../test-utils";

afterEach(() => {
  currentSession()?.close();
  vi.unstubAllGlobals();
  Reflect.deleteProperty(navigator, "mediaDevices");
});

class FakeTrack extends EventTarget {
  stop = vi.fn();
}

async function connected(microphone: boolean, getUserMedia?: () => Promise<unknown>) {
  installFakes((path) =>
    path === "/api/info"
      ? { status: 200, body: { name: "zentrale", pairing: true, busy: false } }
      : {
          status: 200,
          body: {
            answer: { type: "answer", sdp: "v=0" },
            width: 1,
            height: 1,
            fps: 60,
            microphone,
          },
        },
  );
  if (getUserMedia) {
    Object.defineProperty(navigator, "mediaDevices", {
      value: { getUserMedia },
      configurable: true,
    });
  }
  const view = await renderViewer("/");
  await view.user.type(await screen.findByLabelText("PIN"), "482913");
  await view.user.click(screen.getByRole("button", { name: "Verbinden" }));
  await screen.findByTestId("remote-screen");
  return { ...view, voice: FakePeerConnection.last!.voice.replaceTrack };
}

const button = () => screen.getByRole("button", { name: "Mikrofon" });

it("goes to the host while it is on, and is let go of after", async () => {
  const tracks: FakeTrack[] = [];
  const { user, voice } = await connected(true, async () => {
    const track = new FakeTrack();
    tracks.push(track);
    return { getAudioTracks: () => [track] };
  });
  expect(button()).toHaveAttribute("aria-pressed", "false");
  expect(tracks).toHaveLength(0);
  await user.click(button());
  await waitFor(() => expect(button()).toHaveAttribute("aria-pressed", "true"));
  expect(voice).toHaveBeenLastCalledWith(tracks[0]);
  await user.click(button());
  expect(button()).toHaveAttribute("aria-pressed", "false");
  expect(tracks[0]!.stop).toHaveBeenCalled();
  expect(voice).toHaveBeenLastCalledWith(null);
  // Unplugged.
  await user.click(button());
  await waitFor(() => expect(button()).toHaveAttribute("aria-pressed", "true"));
  act(() => void tracks[1]!.dispatchEvent(new Event("ended")));
  expect(button()).toHaveAttribute("aria-pressed", "false");
  // The page goes.
  await user.click(button());
  await waitFor(() => expect(button()).toHaveAttribute("aria-pressed", "true"));
  cleanup();
  expect(tracks[2]!.stop).toHaveBeenCalled();
});

it("says why there is none", async () => {
  const { user } = await connected(true);
  await user.click(button());
  expect(await screen.findByText(/nur über HTTPS/)).toBeInTheDocument();
  expect(button()).toHaveAttribute("aria-pressed", "false");
});

it("has no button where the host takes none", async () => {
  await connected(false);
  expect(screen.queryByRole("button", { name: "Mikrofon" })).toBeNull();
});

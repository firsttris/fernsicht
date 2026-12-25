import { expect, it, vi } from "vitest";

import { playRumble, rumbleEffect } from "./rumble";

const rumble = { type: "rumble", pad: 1, low: 65535, high: 0, ms: 250 } as const;

it("turns the host's rumble into the browser's effect", () => {
  expect(rumbleEffect(rumble)).toEqual({
    duration: 250,
    strongMagnitude: 1,
    weakMagnitude: 0,
  });
  // Browsers refuse longer ones.
  expect(rumbleEffect({ ...rumble, ms: 100_000 })?.duration).toBe(5000);
  expect(rumbleEffect({ ...rumble, low: 0 })).toBeNull();
});

it("rumbles the pad it is for", () => {
  const motors = () => ({
    playEffect: vi.fn(() => Promise.reject(new Error("not now"))),
    reset: vi.fn(() => Promise.resolve("complete")),
  });
  const [first, second] = [motors(), motors()];
  const pads = [
    { index: 0, vibrationActuator: first },
    null,
    { index: 1, vibrationActuator: second },
  ] as unknown as (Gamepad | null)[];
  playRumble(rumble, pads);
  playRumble({ ...rumble, low: 0 }, pads);
  playRumble({ ...rumble, pad: 3 }, pads);
  expect(first.playEffect).not.toHaveBeenCalled();
  expect(second.playEffect).toHaveBeenCalledExactlyOnceWith(
    "dual-rumble",
    expect.objectContaining({ duration: 250 }),
  );
  expect(second.reset).toHaveBeenCalledOnce();
});

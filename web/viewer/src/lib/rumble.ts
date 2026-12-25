/** What the host's games ask of the gamepads' motors (Gamepad API). */
import type { ToBrowser } from "./bindings/ToBrowser";

type Rumble = Extract<ToBrowser, { type: "rumble" }>;

/** The longest effect browsers play (Chromium: `kMaxEffectDurationMs`). */
const LONGEST_MS = 5000;

/** The effect for the browser; `null`: the motors stop. */
export function rumbleEffect(r: Rumble): GamepadEffectParameters | null {
  if ((r.low === 0 && r.high === 0) || r.ms === 0) return null;
  const strength = (v: number) => Math.max(0, Math.min(1, v / 65535));
  return {
    duration: Math.min(r.ms, LONGEST_MS),
    // The large, slow motor is the strong one.
    strongMagnitude: strength(r.low),
    weakMagnitude: strength(r.high),
  };
}

/** Rumbles the pad, where it and the browser can. */
export function playRumble(r: Rumble, pads: readonly (Gamepad | null)[]) {
  const motors = pads.find((p) => p?.index === r.pad)?.vibrationActuator;
  if (!motors) return;
  const effect = rumbleEffect(r);
  // One effect replaces the other; which it was does not matter here.
  const played = effect ? motors.playEffect("dual-rumble", effect) : motors.reset();
  void played.catch(() => {});
}

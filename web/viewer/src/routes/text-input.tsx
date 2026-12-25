/** Typing on a phone: the field its on-screen keyboard writes into. */
import { type RefObject, useEffect, useRef, useState } from "react";

import type { LiveSession } from "../lib/host";
import { BACKSPACE, ENTER, diffText, guessLayout, tapKey, typeText } from "../lib/textkeys";
import { t } from "../strings";

/** Whether this device is used with a finger (phones, tablets). */
export function useTouchScreen(): boolean {
  const query = "(pointer: coarse)";
  const [coarse, setCoarse] = useState(() => window.matchMedia?.(query).matches ?? false);
  useEffect(() => {
    const m = window.matchMedia?.(query);
    if (!m) return;
    const on = () => setCoarse(m.matches);
    m.addEventListener("change", on);
    return () => m.removeEventListener("change", on);
  }, []);
  return coarse;
}

/**
 * The toolbar's keyboard button: closes the keyboard, or opens it. Android's
 * back button closes it and leaves the focus in the field, where another
 * `focus()` does nothing: so out of it first.
 * `open`: the keyboard covers part of the page.
 */
export function toggleKeyboard(field: HTMLInputElement | null, touch: boolean, open: boolean) {
  if (!field) return;
  const focused = document.activeElement === field;
  field.blur();
  // Without a touch screen there is no keyboard to see: the focus decides.
  if (!focused || (touch && !open)) field.focus();
}

/**
 * The on-screen keyboard's target: an almost invisible text field. What
 * the keyboard writes into it goes to the host as key presses (phone
 * keyboards report text, not keys); hardware keys still go the usual way.
 */
export function TextInput({
  session,
  input,
}: {
  session: LiveSession;
  input: RefObject<HTMLInputElement | null>;
}) {
  // Two characters the user cannot see: Backspace has something to delete.
  const SENTINEL = "\u200b\u200b";
  const layout = guessLayout(navigator.languages ?? [navigator.language]);
  const before = useRef(SENTINEL);
  const reset = (el: HTMLInputElement) => {
    el.value = SENTINEL;
    before.current = SENTINEL;
  };
  return (
    // 16 px text (`text-base`): iOS zooms into fields with smaller.
    <input
      ref={input}
      data-keys-to-host
      aria-label={t("Text an den Host")}
      autoCapitalize="off"
      autoComplete="off"
      autoCorrect="off"
      spellCheck={false}
      defaultValue={SENTINEL}
      className="fixed bottom-0 left-0 h-px w-px text-base opacity-0"
      onInput={(e) => {
        const el = e.currentTarget;
        const { backspaces, text } = diffText(before.current, el.value);
        for (let i = 0; i < backspaces; i++) for (const m of tapKey(BACKSPACE)) session.send(m);
        for (const m of typeText(text.replaceAll("\u200b", ""), layout)) session.send(m);
        before.current = el.value;
        // While a word is being composed, the keyboard owns the field.
        if (!(e.nativeEvent as InputEvent).isComposing) reset(el);
      }}
      onCompositionEnd={(e) => reset(e.currentTarget)}
      onKeyDown={(e) => {
        // Enter from an on-screen keyboard: no text, but a key.
        if (e.key === "Enter" && e.nativeEvent.code === "") {
          for (const m of tapKey(ENTER)) session.send(m);
        }
      }}
      onFocus={(e) => reset(e.currentTarget)}
    />
  );
}

import { type PlainText, translator } from "./lib/i18n";

/** The English for this package's German texts. */
const ENGLISH = {
  "Geräte-ID": "Device ID",
  Latenz: "Latency",
  Netz: "Network",
  Anzeige: "Display",
  Capture: "Capture",
  Encode: "Encode",
  Decode: "Decode",
  Bildrate: "Frame rate",
  Verlust: "Loss",
  "Verlust (FEC)": "Loss (FEC)",
  "Strg+Alt+Entf": "Ctrl+Alt+Del",
  "Super-Taste": "Super key",
  "Super+W": "Super+W",
  "Alt+Tab": "Alt+Tab",
  "Alt+F4": "Alt+F4",
  Druck: "Print",
  "Tasten senden": "Send keys",
  Bildschirmtastatur: "On-screen keyboard",
  "Touchpad-Modus": "Touchpad mode",
  "Zoom zurücksetzen": "Reset zoom",
  "Bildschirm wählen": "Choose screen",
  "Bildschirm {n}": "Screen {n}",
  Stummschalten: "Mute",
  Mikrofon: "Microphone",
  Vollbild: "Fullscreen",
  "Zwischenablage senden": "Send clipboard",
  "Dateien senden": "Send files",
  "Vollbild verlassen": "Leave fullscreen",
  Trennen: "Disconnect",
  Strg: "Ctrl",
  "Leiste ein- und ausblenden": "Show and hide the toolbar",
  "Leiste per Tastatur": "Toolbar by keyboard",
  "Videostream von „{name}“": "Video stream of “{name}”",
  "Latenz anzeigen": "Show latency",
  "Leiste einblenden": "Show the toolbar",
  "Leiste ausblenden": "Hide the toolbar",
  "Helles Design": "Light theme",
  "Dunkles Design": "Dark theme",
  verschlüsselt: "encrypted",
  Desktop: "Desktop",
  Gaming: "Gaming",
  "Nur ansehen": "Watching only",
  "Maus und Tastatur, der Zeiger bleibt frei": "Mouse and keyboard, the pointer stays free",
  "Zeiger gefangen (Pointer-Lock), Gamepads": "Pointer captured (pointer lock), gamepads",
} as const;

/** A German text of this package that takes no values. */
export type Text = PlainText<typeof ENGLISH>;

export const { t } = translator(ENGLISH);

import type { Nav } from "@speicherstadt/docs";

/**
 * The sidebar: file without .md, then its English and German name, also the title of a page without its
 * own `title:`. A new page in docs/ is added here.
 */
export const nav: Nav = [
  ["index", "Start", "Start"],
  ["overview", "Overview", "Übersicht"],
  {
    label: ["Getting started", "Loslegen"],
    items: [
      ["status", "Status", "Stand"],
      ["installation", "Installation", "Installation"],
      ["remote-access", "Remote access", "Zugriff von außen"],
    ],
  },
  {
    label: ["Using it", "Benutzen"],
    items: [
      ["app", "The app", "Die App"],
      ["web-viewer", "Web viewer", "Web-Viewer"],
      ["command-line", "Command line", "Kommandozeile"],
      ["kms-capture", "KMS capture", "KMS-Capture"],
    ],
  },
  {
    label: ["How it works", "So funktioniert es"],
    items: [
      ["architecture", "Architecture", "Architektur"],
      ["modules", "Modules", "Module"],
      ["video", "Video path", "Videopfad"],
      ["protocol", "Protocol", "Protokoll"],
      ["security", "Security", "Sicherheit"],
    ],
  },
  {
    label: ["Performance", "Performance"],
    items: [
      ["performance", "Performance", "Performance"],
      ["latency-baseline", "Latency baseline", "Latenz-Vergleichsmessung"],
      ["next-steps", "Next steps", "Nächste Schritte"],
      ["code-review", "Code review", "Code-Review"],
    ],
  },
  {
    label: ["Development", "Entwicklung"],
    items: [
      ["development", "Development", "Entwicklung"],
      ["testing", "Testing", "Tests"],
      ["gpu-runner", "GPU runner", "GPU-Runner"],
      ["handover", "Handover notes", "Übergabenotizen"],
    ],
  },
];

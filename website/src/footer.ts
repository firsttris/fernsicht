import type { Footer } from "@speicherstadt/docs";
import { REPO } from "./site.ts";

export const footer: Footer = {
  claim: {
    en: "Low-latency remote desktop and game streaming for Linux, self-hosted.",
    de: "Remote-Desktop und Game-Streaming für Linux mit niedriger Latenz, selbst gehostet.",
  },
  columns: [
    {
      title: { en: "Project", de: "Projekt" },
      links: [
        { label: { en: "Source on GitHub", de: "Quellcode auf GitHub" }, href: REPO },
        { label: { en: "Latest release", de: "Neuestes Release" }, href: `${REPO}/releases/latest` },
      ],
    },
  ],
  legal: {
    text: {
      en: "AGPL-3.0 · © Tristan Teufel and contributors",
      de: "AGPL-3.0 · © Tristan Teufel und Mitwirkende",
    },
    links: [],
  },
};

// docs/ as a website at https://firsttris.github.io/fernsicht/; most of it comes from
// @speicherstadt/docs (Speicherstadt/bausteine). .github/workflows/docs.yml publishes it.
import { docsConfig } from "@speicherstadt/docs";
import { defineConfig } from "astro/config";
import { footer } from "./src/footer.ts";
import { nav } from "./src/nav.ts";
import { DESCRIPTION, LANGUAGES, REPO, SITE, structuredData } from "./src/site.ts";

export default defineConfig(
  docsConfig({
    site: SITE,
    title: "Fernsicht",
    description: DESCRIPTION,
    languages: LANGUAGES,
    // The app's blue (web/ui); as text 5.2:1 on white, 8:1 on black
    accent: { light: "#2563eb", dark: "#60a5fa" },
    // Umlauts stay in anchors, as on GitHub
    anchors: "unicode",
    repo: REPO,
    nav,
    footer,
    // The screenshots and the link preview; banner.png is only the README's
    files: ["screenshot-*.png", "social-preview.png", "assets/icon.svg"],
    pictures: "screenshot-*.png",
    previewImage: "social-preview.png",
    structuredData,
    starlight: {
      logo: { src: "../docs/assets/icon.svg" },
      customCss: ["./src/styles/start.css"],
    },
  }),
);

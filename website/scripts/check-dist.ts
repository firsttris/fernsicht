/**
 * Checks the built website; what is checked is in @speicherstadt/docs/check: links and anchors, the
 * data for search engines, noindex only on 404, Markdown left as text, the date under every page, no
 * fonts from elsewhere. Here are the rules only Fernsicht has.
 */
import { join } from "node:path";
import { runCheck } from "@speicherstadt/docs/check";
import { LANGUAGES, SITE } from "../src/site.ts";

await runCheck(join(import.meta.dirname, "../dist"), {
  site: SITE,
  languages: Object.keys(LANGUAGES),
  required: [
    // The start page is the product page, in both languages, as a free application for search engines
    ["index.html", "showcase-hero"],
    ["index.html", "application/ld+json"],
    ["de/index.html", "showcase-hero"],
    ["de/index.html", "application/ld+json"],
    ["overview.html", "dt-cards"],
    ["de/overview.html", `hreflang="en" href="${SITE}/overview.html"`],
  ],
});

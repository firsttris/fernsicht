/** What several files of the website need: address, repository, languages, descriptions. */

export const SITE = "https://firsttris.github.io/fernsicht";
export const REPO = "https://github.com/firsttris/fernsicht";
export const DESCRIPTION =
  "Low-latency remote desktop and game streaming for Linux: KMS capture, hardware encoding with VAAPI and NVENC (AV1, HEVC, H.264), Vulkan display, about 10 ms in the LAN. Self-hosted, written in Rust.";
const DESCRIPTION_DE =
  "Remote-Desktop und Game-Streaming für Linux mit niedriger Latenz: KMS-Capture, Hardware-Encoding mit VAAPI und NVENC (AV1, HEVC, H.264), Anzeige über Vulkan, rund 10 ms im LAN. Selbst gehostet, in Rust geschrieben.";
export const LANGUAGES = { en: "English", de: "Deutsch" };

const software = (lang: keyof typeof LANGUAGES, description: string) => {
  const home = lang === "en" ? `${SITE}/` : `${SITE}/${lang}/`;
  return {
    "@context": "https://schema.org",
    "@type": "SoftwareApplication",
    name: "Fernsicht",
    url: home,
    description,
    applicationCategory: "UtilitiesApplication",
    operatingSystem: "Linux",
    inLanguage: lang,
    isAccessibleForFree: true,
    license: "https://www.gnu.org/licenses/agpl-3.0.html",
    image: `${SITE}/social-preview.png`,
    downloadUrl: `${REPO}/releases/latest`,
    installUrl: `${SITE}/installation.html`,
    offers: { "@type": "Offer", price: "0", priceCurrency: "EUR" },
  };
};

/** Search engines read the start page as a free application (schema.org) */
export const structuredData = { en: software("en", DESCRIPTION), de: software("de", DESCRIPTION_DE) };

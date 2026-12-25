/**
 * This browser as the host remembers it: a secret from the host instead of
 * a PIN each time. It came over the encrypted data channel; what goes over
 * plain HTTP is only a proof of it for one request (the host's side is
 * crates/secure/src/browser.rs).
 *
 * The browser's own HMAC (`crypto.subtle`) exists on secure pages only, so
 * it comes from a library here.
 */
import { hmac } from "@noble/hashes/hmac.js";
import { sha256 } from "@noble/hashes/sha2.js";
import { bytesToHex, hexToBytes, utf8ToBytes } from "@noble/hashes/utils.js";

/** What this browser proves itself with. */
export interface Remembered {
  id: string;
  /** 32 bytes, hex. */
  secret: string;
}

/** A remembered browser's proof, in a connect request. */
export interface BrowserProof {
  id: string;
  challenge: string;
  proof: string;
}

const KEY = "fernsicht.browser";

/** Whether `v` is what the host hands a browser it remembers. */
export const isRemembered = (v: unknown): v is Remembered => {
  const r = v as Partial<Remembered> | null;
  return typeof r?.id === "string" && /^[0-9a-f]{64}$/.test(r.secret ?? "");
};

/** The secret of the host serving this page (storage is per origin). */
export function loadRemembered(): Remembered | null {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(KEY) ?? "null");
    return isRemembered(v) ? { id: v.id, secret: v.secret } : null;
  } catch {
    return null;
  }
}

export function saveRemembered(r: Remembered | null) {
  try {
    if (r) localStorage.setItem(KEY, JSON.stringify({ id: r.id, secret: r.secret }));
    else localStorage.removeItem(KEY);
  } catch {
    // Storage unavailable: the PIN again next time.
  }
}

/** Proves that this browser has the secret, for this one request. */
export function prove(
  r: Remembered,
  challenge: string,
  takeOver: boolean,
  offerSdp: string,
): BrowserProof {
  const request = `fernsicht browser v1\n${challenge}\n${takeOver ? 1 : 0}\n${offerSdp}`;
  const proof = bytesToHex(hmac(sha256, hexToBytes(r.secret), utf8ToBytes(request)));
  return { id: r.id, challenge, proof };
}

const BROWSERS: [RegExp, string][] = [
  [/Edg(iOS|A)?\//, "Edge"],
  [/OPR\//, "Opera"],
  [/(Firefox|FxiOS)\//, "Firefox"],
  [/(Chrome|CriOS)\//, "Chrome"],
  [/Safari\//, "Safari"],
];
const SYSTEMS: [RegExp, string][] = [
  [/Android/, "Android"],
  [/iPhone/, "iPhone"],
  [/iPad/, "iPad"],
  [/Windows/, "Windows"],
  [/Mac OS X/, "Mac"],
  [/Linux/, "Linux"],
];

/** A name for this browser in the host's list: "Firefox · Linux". */
export function browserName(userAgent: string): string {
  const find = (of: [RegExp, string][]) => of.find(([re]) => re.test(userAgent))?.[1];
  return [find(BROWSERS) ?? "Browser", find(SYSTEMS)].filter(Boolean).join(" · ");
}

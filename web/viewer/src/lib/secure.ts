/**
 * The host serves its page over HTTP and, on the same port, HTTPS. Browsers
 * keep much to secure pages: Keyboard Lock (system keys in fullscreen), raw
 * pointer movement (`pointerrawupdate`), in some of them the Gamepad API.
 * The host signs its certificate itself unless it was given one, so the
 * browser warns once; the page is a secure context all the same.
 */

/** This page over HTTPS; `null` where it is secure already. */
export function secureUrl(page: { secure: boolean; href: string }): string | null {
  if (page.secure || !page.href.startsWith("http://")) return null;
  return page.href.replace("http://", "https://");
}

export const currentPage = () => ({
  secure: window.isSecureContext === true,
  href: window.location.href,
});

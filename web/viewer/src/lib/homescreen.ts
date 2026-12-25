/**
 * The page as an app of its own (`manifest.webmanifest`). On the iPhone,
 * where web pages have no fullscreen, opening it from the home screen is
 * the only way to get rid of Safari's bars.
 */

interface PageDisplay {
  /** `navigator.standalone`: Safari on iPhone and iPad only. */
  standalone: boolean | undefined;
  fullscreen: boolean;
}

/** Whether to tell how to add the page to the home screen. */
export const wantsHomeScreen = (d: PageDisplay): boolean => d.standalone === false && !d.fullscreen;

export const currentDisplay = (): PageDisplay => ({
  standalone: (navigator as Navigator & { standalone?: boolean }).standalone,
  fullscreen: document.fullscreenEnabled === true,
});

---
description: >-
  Control your Linux computer from any browser in the LAN, including phones and tablets with gestures and an on-screen keyboard.
---

# Web viewer

Use a Fernsicht host from the browser of any computer, tablet or phone on the same network, without
installing anything. The host serves the page itself.

![The web viewer's connect page](screenshot-viewer-connect.png)

## Connect

1. Open the host's address: `http://192.168.178.87:47800` (the install script prints it).
2. On the host, choose **Pair device** in the app, or run `fernsicht-host-agent pair`.
3. Enter the PIN in the browser and click **Connect**.

If another device uses the host, the button reads **Take over** and ends its session. While the host
does not answer (off, asleep, another network), the page says so and goes on once it does.

## How it works

Video (AV1, HEVC or H.264, the best that the host and the browser do, [details](video.md#codecs)),
sound and input travel encrypted over WebRTC. The bitrate follows what your network carries, never
above what the session started with.

### Access

A PIN is valid for one session. Tick **Remember this browser** and the host lets it in without a PIN
from then on. Do that only on your own devices.

To remove a remembered browser, use **Paired devices** in the host's app or
`fernsicht-host-agent unpair`. **Forget this browser** on the page only makes this browser forget the
host. How this is safe over plain HTTP: [security](security.md#the-web-viewer).

### Controls

- **Desktop** mode: the mouse controls the host directly, with the host's pointer image.
- **Gaming** mode: click into the video to capture the pointer, Esc releases it.
- **Controllers:** see [gamepads](#gamepads).
- **Send keys:** Ctrl+Alt+Del, the Super key (KDE: Meta) and the like.
- **Choose screen** (two or more monitors on the host) switches the one shown.
- **Toolbar by keyboard:** Ctrl+Alt+T moves into it, Esc goes back to the host, Ctrl+Alt+F shows and
  hides it.
- **Sound:** if the browser blocks it at first, press **Turn sound on**.

Keys the browser keeps for itself (for example Ctrl+T) do not reach the host; use the
[app](app.md) for that. Chrome and Edge also pass the Super key, Alt+Tab and Esc through in full
screen, but only [over HTTPS](#https).

In the latency overlay, decode and display are measured on the frames the browser shows, and the loss
row reads packets lost → frames dropped (there is no FEC).

### Interruptions

- A short drop shows **Connection interrupted …** and continues; after 10 s the session ends.
- Closing the tab or going back ends the session on the host at once.
- No connection within 10 s (blocked UDP): the page says a firewall or VPN may be in the way.
- **Connect again** restarts in the same mode if the host remembers the browser, else asks for a PIN.
- While a session runs, the page asks before closing or reloading, and on HTTPS keeps the screen on.

### As an app on the phone

iPhones have no full screen for web pages. In Safari, tap **Share** → **Add to Home Screen** and open
it from there. It keeps its own memory, so tick **Remember this browser** once more. Chrome and Edge
install the page from their menu, but only over [HTTPS without a warning](#https).

## Clipboard and files

- **Paste on the host:** press Ctrl+V. On a Mac, or without a keyboard, use **Send clipboard** first
  (only on [HTTPS](#https) pages). Text and PNG pictures go across.
- **Copy on the host:** it lands in your clipboard, sometimes only with your next click or key.
  Pictures need HTTPS.
- **Files to the host:** drop files or folders on the picture, or choose **Send files**. They go to
  the download folder of the user at the host's desktop.
- **Files from the host:** run `fernsicht-host-agent send report.pdf` there. The browser saves it as
  a download, a folder's files one by one (`Photos - 2024 - a.jpg`), each kept in memory until whole.

A browser that may only watch shares no clipboard and sends no files. Which desktops share their
clipboard, and how to switch it off: [clipboard](app.md#clipboard), [files](app.md#files).

## Microphone

**Microphone** in the toolbar lets programs on the host hear you, as
[Fernsicht Microphone](app.md#microphone). It is off until you press it, and the browser asks first.

It needs [HTTPS](#https). The browser removes the host's sound from what it hears, so it works
without headphones. There is no button if the host takes no microphone (`--no-microphone`) or you
may only watch.

## Gamepads

Controllers the browser knows as “standard” are Xbox controllers on the host, up to four. They rumble
where the browser can (Chrome, Edge, Safari), five seconds at most at a time. Some browsers show
controllers only to HTTPS pages.

## HTTPS

Open `https://192.168.178.87:47800` (same port), or on the connect page **Unlock system keys and the
game mouse** → **Open this page over HTTPS**. Browsers then allow system keys and raw mouse movement
(Chrome, Edge) and whatever else needs a secure page.

A browser is remembered per address: one remembered over `http://` asks for a PIN once more over
`https://`.

### The certificate warning

Without a certificate of yours, the host signs one itself, so the browser warns the first time:
**Advanced** → **Proceed** (Firefox: **Accept the Risk and Continue**). To be sure it is your host,
compare the certificate's SHA-256 fingerprint with the one in its log:

```sh
journalctl -u fernsicht-host-agent | grep "certificate SHA-256"
```

### Without a warning

**With Tailscale** on the host ([remote access](remote-access.md#tailscale-recommended)):

1. Switch on **HTTPS Certificates** in its admin console.
2. Open `https://zentrale.tail1234.ts.net:47800` (the app shows the address and a QR code).

The host fetches and renews the certificate itself; the first takes up to a minute. If that fails,
the log says why, and it tries again after an hour. This needs the host to run as the service (root),
or `sudo tailscale set --operator=$USER`.

**With a certificate from elsewhere:** `--web-cert chain.pem --web-key key.pem`. The host reads a
new one without a restart.

## Phones and tablets

<table>
  <tr>
    <td width="62%"><img src="screenshot-viewer-phone-landscape.png" alt="The web viewer on a phone in landscape"></td>
    <td width="38%"><img src="screenshot-viewer-phone.png" alt="The web viewer on a phone in portrait"></td>
  </tr>
</table>

| Gesture | Desktop mode | Touchpad mode |
|---|---|---|
| Tap | left click where the finger is | left click where the pointer is |
| Move one finger | drag with the left button | move the pointer |
| Long press | right click | then move: drag |
| Two fingers together | scroll | scroll |
| Short tap with two fingers | right click | right click |
| Spread or pinch two fingers | zoom into the picture | zoom into the picture |

- **Toolbar:** a finger on the picture or the arrow in the toolbar puts it away; the round button at
  the top right brings it back. The pulse line in it opens the latency panel.
- **Zoom** stays on the phone. While zoomed, two fingers move the view; the magnifier resets it.
- **Touchpad mode** (pointer icon) is easier for small targets. Gaming mode always uses it.
- **On-screen keyboard** (keyboard icon): what you type, word suggestions included, reaches the host
  as key presses. It assumes the host's keyboard layout matches your browser language (German or US).
- Portrait and landscape both work.

## Limitations

> [!WARNING]
> Over `http://` the page and the PIN travel unencrypted through the LAN. The PIN works once and only
> for 5 minutes; the secret of a remembered browser never crosses the network readable.

- **Firewall:** the host needs TCP 47800 for the page and a free UDP port above 1024 for WebRTC.
  Fedora and Bazzite allow both; `install-host.sh` opens 47800.
- **Browser:** tested with Chrome, Firefox and on a phone. Firefox plays H.264 only with a suitable
  decoder installed.
- **Over the internet:** only through a VPN for now ([remote access](remote-access.md)).

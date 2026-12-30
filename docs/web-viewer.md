---
description: >-
  Control your Linux computer from any browser in the LAN, including phones and tablets with gestures and an on-screen keyboard.
---

# Web viewer

The web viewer lets you use a Fernsicht host from a browser, without
installing anything, from any computer, tablet or phone on the same
network. The host serves the page itself.

![The web viewer's connect page](screenshot-viewer-connect.png)

## Connect

1. In the browser, open the host's address: `http://192.168.178.87:47800`
   (the install script prints it at the end).
2. On the host, choose “Gerät koppeln” (pair device), either in the app or
   with `fernsicht-host-agent pair`.
3. Enter the PIN in the browser and click **“Verbinden”** (connect). If another device uses
   the host, the page says so and the button reads “Übernehmen” (take over): that ends its session.
   While the host does not answer (off, asleep, another network), the page says that and goes on
   once it does.

## How it works

- **Access:** The PIN is valid for one session. With **“Diesen Browser
  merken”** (remember this browser) ticked next to it, the host remembers the
  browser, and from then on it connects without a PIN. Tick it only on your
  own devices. The host's app lists remembered browsers under “Gekoppelte
  Geräte” (“Firefox · Linux”) and removes them there, as does
  `fernsicht-host-agent unpair`; “Browser vergessen” on the page forgets
  the host in this browser only. How that is safe over plain HTTP:
  [security](security.md#the-web-viewer).
- **Transport:** Video (AV1, HEVC or H.264: the best that the host's
  graphics card and the browser do, [details](video.md#codecs)), audio and input are sent encrypted over
  WebRTC. Input takes two data channels: pointer moves an unordered one
  without retransmits (a lost move is not waited for, the next one
  replaces it), everything else a reliable, ordered one. The clipboard and files have a
  channel each, so that a large file holds up neither. Positions are
  numbered across both, so an old one never undoes a newer one.
- **Bitrate:** the browser reports how the packets arrive (TWCC), and the
  host estimates from that what the path carries: the video takes 85 % of
  it, never more than the session started with. It drops at once when the
  path narrows (Wi-Fi, a phone on mobile data) and climbs back after 5 s
  in steps of at most 1.5×, as each change costs the encoder a keyframe.
  Single large pictures leave faster than that, at up to 2.5× the session's
  bitrate, once the path has shown that it carries it.
- **Latency:** each picture tells the browser to show it as soon as it is
  decoded (the playout-delay RTP extension, 0 to 0 ms); without it, Chrome
  smooths jitter with a render time of its own and waits for the sound.
- **Input:** In **Desktop** mode the mouse controls the host directly, and
  the host's pointer image is the browser's own pointer (it moves at once,
  without the round trip) as soon as the host knows its tip; one above
  128 px, which browsers refuse, is drawn over the picture. In
  **Gaming** mode a click into the video captures the mouse pointer, and
  Esc releases it; where the browser can, the movement is raw, without the
  desktop's acceleration (`unadjustedMovement`). Buttons can be held together (aim with the right
  one, shoot with the left). On secure pages Chrome
  reports moves the moment the system does (`pointerrawupdate`), not with
  the next frame. Controllers work through the Gamepad API; some browsers
  only expose them on HTTPS pages.
- **Interruptions:** if the connection drops for a moment (Wi-Fi), the
  picture shows “Verbindung unterbrochen …” and continues when it comes
  back; after 10 s without it, the session ends. Leaving the page (browser
  back, closing the tab) ends the session on the host at once. A browser
  that never manages to connect (blocked UDP) is given up after 10 s; the
  page then says that a firewall or a VPN may be in the way. “Neu verbinden”
  (connect again) starts the next session at once, in the same mode, if the
  host remembers the browser; otherwise it leads to the PIN.
- **While it runs** the page asks before it closes or reloads (Ctrl+W and
  Ctrl+R would end the session), and on secure pages it keeps the screen on.
- **Sound:** a browser that refuses sound before a click on the page shows
  the picture without it and the button “Ton einschalten” (turn sound on).
- **Monitors:** with two or more monitors on the host, “Bildschirm wählen”
  (choose screen) in the toolbar switches the one shown.
- **Clipboard and files** go both ways, see [below](#clipboard-and-files).
- **System keys:** Ctrl+Alt+Del, the Super key (KDE: Meta) and similar keys are in
  the “Tasten senden” (send keys) menu. Chrome and Edge can also pass the
  Super key, Alt+Tab and Esc through in full screen (Keyboard Lock), but
  only on secure pages: open the page [over HTTPS](#https).
- **Toolbar by keyboard:** Ctrl+Alt+T moves the keyboard into the toolbar,
  Esc gives it back to the host; Ctrl+Alt+F shows and hides the toolbar.
- **What does not work:** Keys that the browser keeps for itself (for
  example Ctrl+T) do not reach the host. Use the app for that.
- **As an app on the phone:** iPhones have no full screen for web pages.
  Add the page to the home screen (Safari: Share → “Add to Home Screen”)
  and open it from there: then the browser's bars are gone. It keeps its
  own memory, so tick “Diesen Browser merken” there once more. Chrome and
  Edge install the page like an app, too, from their menu, but only over
  [HTTPS without a warning](#https).

## Clipboard and files

- **Paste on the host:** press Ctrl+V (on a Mac the browser does not paste with it: use the button
  first). The page sends what this device's clipboard holds, text or a PNG picture,
  and passes the V on once the host has it. Without a keyboard, “Zwischenablage senden” (send
  clipboard) in the toolbar does the first half; browsers offer that only on [secure pages](#https).
- **Copy on the host:** what is copied there lands in this device's clipboard. Browsers may allow that
  only right after a click or a key, then it happens with the next one. Pictures need a secure page.
- **Files to the host:** drop them, or whole folders, on the picture or choose “Dateien senden” (send files) in the
  toolbar; they go to the download folder of the user at the host's desktop.
- **Files from the host:** `fernsicht-host-agent send bericht.pdf` on the host; the browser saves it as
  a download, those of a folder one by one (`Photos - 2024 - a.jpg`). It is kept in memory until it is whole.

A browser that may only watch shares no clipboard and sends no files. Which desktops share their
clipboard, and how to switch it off on the host: [clipboard](app.md#clipboard), [files](app.md#files).

## Microphone

“Mikrofon” (microphone) in the toolbar lets programs on the host hear this device: they find it as
“Fernsicht Microphone” ([how](app.md#microphone)). It is off until you press it, and the browser asks
first. Browsers allow it only on [secure pages](#https). They take the host's sound out of what they
hear, so it works without headphones, too. There is no button where the host takes none
(`--no-microphone`, or a browser that may only watch).

## Gamepads

Controllers that the browser knows as “standard” are Xbox controllers on the host, up to four. When a
game there rumbles, the controller here does, where the browser can (Chrome, Edge, Safari), for five
seconds at most at a time.

## HTTPS

The host answers `https://` on the same port as `http://`: open
`https://192.168.178.87:47800`, or on the connect page “Systemtasten und
Spielmaus freischalten” (unlock system keys and the gaming mouse) → “Diese
Seite über HTTPS öffnen” (open this page over HTTPS). Browsers then allow
Keyboard Lock and raw mouse movement (Chrome, Edge), and controllers where
they want a secure page for them.

**The warning:** without a certificate of yours the host signs one itself and
keeps it, so the browser warns the first time: “Advanced” → “Proceed”
(Firefox: “Accept the Risk and Continue”). To be sure that it is your host, compare the
certificate's SHA-256 fingerprint with the one in the host's log:

```sh
journalctl -u fernsicht-host-agent | grep "certificate SHA-256"
```

**Without a warning:** the browser wants a certificate it trusts, for a
name. With [Tailscale](remote-access.md#tailscale-recommended) on the host,
switch on “HTTPS Certificates” in its admin console and open
`https://zentrale.tail1234.ts.net:47800` (the app shows the address and a QR
code): the host gets the certificate from the Tailscale on its machine, asks
twice a day for a renewed one, and shows it to browsers that ask for that
name. The first one takes up to a minute; when it fails, the log says why,
and the host tries again after an hour. That needs the service (it runs as
root) or `sudo tailscale set --operator=$USER`.

A certificate from elsewhere goes in with `--web-cert chain.pem --web-key
key.pem`; the host reads a new one without a restart.

The browser keeps what it remembers per address: one remembered over
`http://` is asked for a PIN once more over `https://`.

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

- **The toolbar** goes away with a finger on the picture or the arrow in it; the round button at the
  top right brings it back. The latency panel starts closed on touch screens; the pulse line in the
  toolbar opens it.
- **Zoom** happens only on the phone; the host does not notice. While
  zoomed in, two fingers move the visible area; the magnifier in the
  toolbar resets it.
- **Touchpad mode** (pointer icon in the toolbar, shown on touch screens):
  your finger moves the pointer like on a touchpad, which is easier for
  small targets. In Gaming mode this always applies (phones have no
  pointer capture).
- **On-screen keyboard:** the keyboard icon in the toolbar opens and
  closes it. What you type is
  sent to the host as key presses, word suggestions included. The picture
  shrinks to the part above the keyboard. For the typing the
  viewer assumes that the host uses the keyboard layout of the browser
  language (German or US).
- Portrait and landscape both work; the video adapts when you rotate the
  device, and taps keep hitting the right place.

## Limitations

!!! warning "Unencrypted on the LAN"
    The page and the PIN travel unencrypted through the LAN (`http://`).
    The PIN is valid only once and only for 5 minutes; the secret of a
    remembered browser never crosses the network readable.

- **Firewall:** The host needs TCP 47800 for the page and a free UDP port
  above 1024 for WebRTC. Fedora and Bazzite allow both;
  `install-host.sh` opens 47800.
- **Browser:** Tested with Chrome and Firefox and on a phone. Firefox plays
  H.264 only with a suitable H.264 decoder installed.
- **Over the internet:** only through a VPN for now, see
  [remote access](remote-access.md).

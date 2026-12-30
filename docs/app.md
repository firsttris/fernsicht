---
description: >-
  Use the Fernsicht app: find and pair computers, run sessions, video window keys, gaming mode, monitors and settings.
---

# The app

The Fernsicht app finds the computers in your network, pairs with them and shows their screen in a
window of its own. It runs on Linux, and on [Windows](installation.md#on-windows) to connect from.

[Install it](installation.md), share the computer you want to control, pair once, and click
**Desktop** or **Gaming**. The app speaks German on a German system, else English.

## Devices

![The device list](screenshot-devices.png)

**Devices** lists every host found in your network and every host you paired with, paired ones
first. Each card shows:

- **Online** or **Offline**, the operating system, the graphics card and its best codec;
- whether it is paired, **Pairing open** (it shows a PIN now), **In use** or **Over Tailscale**.

What you can do there:

- **Desktop** or **Gaming** starts a session in that mode.
- Search by name or address, or filter with **All** / **Online**.
- **Add device** pairs with a host by its address.
- **Forget device** (menu at the top right of a paired card) removes it; you have to pair again.
- **Wake up** switches on a paired host that is off or asleep ([Wake-on-LAN](#wake-on-lan)).

Discovery is a broadcast on UDP 47800 and stays in the local network. Paired hosts are also asked at
their last address, so they show up through a VPN ([remote access](remote-access.md)). The computer
you sit at is not listed: it is **This computer**, at the bottom of the sidebar.

### Wake-on-LAN

The button appears after one session with the host in the same network (command line:
`fernsicht-client wake <HOST>`). The host needs:

- a cable: most Wi-Fi cards do not listen while the computer is off;
- Wake-on-LAN in the BIOS/UEFI (often “Power on by PCI-E”) and in the network card. With
  NetworkManager: `nmcli connection modify <connection> 802-3-ethernet.wake-on-lan magic`, then
  reconnect. `ethtool <card>` shows `Wake-on: g` when it is on;
- you in the same network: the wake-up call is a broadcast and does not get through a VPN.

<details>
<summary>The connect dialog in the browser demo</summary>

The UI in a plain browser (the demo) lists devices of an account and connects by device ID. That
needs a rendezvous server, which is not built yet ([next steps](next-steps.md)).

![The connect dialog](screenshot-connect.png)

</details>

## Pairing

Once per pair of devices:

1. On the computer to control: **This computer** → **Pair device**. It shows a 6-digit PIN for
   5 minutes. Without the app: `fernsicht-host-agent pair`.
2. On the other computer: click **Pair** on the host's card and enter the PIN.

From then on the two know each other's keys and every session is encrypted. Three wrong PINs lock that
address out, ten in all close the pairing; then open it again. How it works:
[security](security.md).

## Sharing this computer

Under **This computer** (Linux only):

- **Share this computer** installs the host from the AppImage as the system service
  `fernsicht-host-agent`. It asks once for the administrator password.
- **Update host to …** appears when the app carries a newer host than the installed one.
- **Stop sharing** removes the service.
- A host installed [without the app](installation.md#on-a-server-over-ssh) (`install.sh`, `.deb`,
  `.rpm`) shows as installed, with its version.

## A session

![A session with the latency overlay](screenshot-session.png)

The picture is in its own window. While your input goes to the host, the window keeps only these
keys:

| Keys | |
|---|---|
| Ctrl+Alt+Shift+T | open or close the toolbar |
| Ctrl+Alt+Shift+F | fullscreen on and off |
| Ctrl+Alt+Shift+M | capture the pointer, or let it go |
| Ctrl+Alt+Shift+← / → | the host's previous / next monitor |
| Ctrl+Alt+Shift+Q | end the session |

The window's toolbar has **Gaming**, **Screen 1/2** (next monitor, with two or more), **Sound**,
**Microphone**, **Latency**, **Fullscreen** and **Disconnect**. It opens in two ways:

- **Ctrl+Alt+Shift+T:** the toolbar has the keyboard until it closes: ← / → or Tab choose, Enter
  presses, Esc or a click beside it closes. A captured pointer is let go.
- **Rest the pointer at the middle of the window's upper edge** for a moment: it opens for the mouse
  and goes when the pointer leaves it. Your keys still go to the host.

The window opens with the size it had last (also maximized), and so does the app. The latency panel
stays on or off for the next session.

When only watching (`--view-only`), Esc closes, F11 toggles fullscreen and PageUp/PageDown switch
monitors.

The app's session page has a toolbar too, in step with the window's:

- **Desktop** / **Gaming** switches the mode.
- **Send keys** sends Ctrl+Alt+Del, the Super key (KDE: Meta), Super+W, Alt+Tab, Alt+F4 or Print.
- **Choose screen** (two or more monitors on the host) switches the monitor; the pointer follows.
- Sound on and off, the latency overlay, **Disconnect**.
- Files dropped on the page go to the host ([files](#files)).

Every key goes to the host, so this toolbar has its own keys: Ctrl+Alt+F shows and hides it,
Ctrl+Alt+T moves the keyboard into it (Tab, arrows, Enter), Esc gives the keyboard back. Clicking it
does not take the keyboard from the host.

### Latency overlay

The overlay shows glass-to-glass latency with p95 and maximum, and its stages: Capture, Encode,
Network, Decode, Display. Also the codec and decoder (Vulkan Video, VAAPI or NVDEC), frame rate,
bitrate, loss before and after FEC, and the round trip (RTT).

Glass-to-glass ends when the picture is handed to the window; the monitor's own delay comes on top
([architecture](architecture.md#latency-measurement)).

### Desktop and gaming mode

- **Desktop:** the pointer is where your mouse is. The host's pointer image is the window's own
  pointer, so it moves at once, without the round trip.
- **Gaming:** a click into the window captures the pointer, which then moves relatively, as games
  want it. Ctrl+Alt+Shift+M lets it go.

Gaming also shows each frame as soon as it is drawn: up to one refresh less latency (≈ 8 ms at
60 Hz), with occasional tearing as in games without vsync. On Wayland only where the desktop allows
it (KDE: in fullscreen).

### System keys

In **fullscreen or with a captured pointer**, Meta, Meta+W, Alt+Tab and Ctrl+Alt+Del go to the host.
KDE on Wayland asks once whether to allow it. In a plain window Alt+Tab stays on your computer, so
you can always get out. If the desktop refuses, use **Send keys**.

### A host in use

One device uses a host at a time. If another one is connected, the app says so and **Take over** ends
that session (command line: `--take-over`). A device's own earlier session is replaced without
asking.

### When the connection breaks

If the host goes quiet (Wi-Fi gone, computer asleep, host restarted), the window keeps the last
picture and says so. After five seconds the client reconnects, for up to two minutes, in the same
window. What you type meanwhile, or before the first session began, is dropped.

It does not reconnect if the session was ended at the host, another device took over, or this device
was unpaired; the app says which. It does if the host stopped, was updated or changed this device's
rights.

### No sleep during a session

While the window is open, your screen stays on, also when you only watch or play with a controller.
The host keeps itself awake too
([how the service runs](installation.md#3-install-the-host-service)).

### Clipboard

Text (up to 256 KiB) and pictures (PNG, up to 32 MiB) copied on one computer can be pasted on the
other. When a session starts, your clipboard goes to the host and replaces what it held.

- A Linux computer needs Wayland's data-control protocol: KDE Plasma, Sway, Hyprland, COSMIC have
  it. GNOME does not, so there is no shared clipboard there.
- A view-only session shares none.
- `--no-clipboard` (client or host) turns it off.
- The browser works [a little differently](web-viewer.md#clipboard-and-files).

### Microphone

Programs on the host can hear your microphone, for a call or voice chat. It is off until you press
**Microphone** in the window's toolbar, or switch it on for every session in the settings.

- On the host it is called **Fernsicht Microphone**, from the first sound to the end of the session.
  Choose it in the program, unless the host has no other. This needs PipeWire on the host.
- Use headphones, or the host's sound goes back through your speakers.
- A view-only session has no microphone; `--no-microphone` on the host refuses it.
- The [web viewer](web-viewer.md#microphone) has the button too.

### Files

**To the host:** drag files or folders onto the video window or the session page. They land in the
download folder of the user at the host's desktop; both show the progress or why it failed.

- Folders keep their structure, without links and empty folders. A host up to 0.1.10 puts all files
  straight into the download folder.
- Nothing is replaced: a name that exists becomes “name (1)”.
- Files give way to picture and input, so large ones take longer while much moves on screen
  ([how](protocol.md#files)).

**From the host:** drag files or folders onto the app on the host's own desktop, or run there:

```bash
fernsicht-host-agent send report.pdf Photos
```

They land in your device's download folder.

Only devices that may control the host send or receive files. A host's download folder outside
`/home` needs a `ReadWritePaths=` in the service's unit. `--no-files` (client or host) turns
receiving off. The browser works [a little differently](web-viewer.md#clipboard-and-files).

### Gamepads

Up to four controllers appear on the host as Xbox 360 pads (“Fernsicht X-Box 360 pad 1” …), which
Steam and games use without setup. A PlayStation pad (DualShock 4, DualSense) appears as a DualSense
(“Fernsicht DualSense pad 1”) with gyro and touchpad; that needs `/dev/uhid` on the host, else it
becomes an Xbox pad and the host's log says so.

- Pads follow the focus: while another window has it, they do nothing on the host.
- `--no-gamepad` leaves them out.
- Rumble works when the client reads pads through SDL3 (the AppImage and the Windows installer carry
  it; a build from source uses the system's). Without SDL3, Linux reads them without rumble. The log
  says which (“gamepads through SDL”).

## Settings

![Settings](screenshot-settings.png)

**Settings** → **Picture and connection** applies to the next session. **Reset to defaults** puts
these back:

| Setting | |
|---|---|
| **Resolution** | **As the host** (its screen's own size), 1440p, 1080p, 720p |
| **Frame rate** | **Automatic** (what your monitor shows, at most what the host's shows) or 30, 60, 120, 144 fps |
| **Bitrate in Mbit/s** | **Automatic** (about 20 for 1080p60, 36 for 1440p60) or 10, 20, 35, 50, 80. An upper limit: the host lowers it on congestion |
| **Video format** | **Automatic** (the best both do in hardware: AV1, then HEVC, then H.264), AV1, HEVC, H.264 ([codecs](video.md#codecs)) |
| **After losses** | **Sharp** (the picture waits one round trip for a keyframe) or **Smooth** (it goes on and mends within half a second; NVIDIA hosts only) ([intra refresh](video.md#conversion-and-encoding)) |
| **Microphone** | on from the start of each session; off by default |

**App** tab:

- **Theme:** **As the system**, **Light** or **Dark** (also the button next to the version in the
  sidebar). The video window stays dark.
- **Language:** **As the system**, Deutsch or English; the video window follows with the next
  session. The command-line client takes `--language de|en`, else the system's (`LC_ALL`,
  `LC_MESSAGES`, `LANG`). A browser session speaks the browser's language.
- **New versions:** **Look for a new version** asks GitHub and offers the download page.
  **Look at every start** is off until you switch it on. It is the only request the app makes outside
  your network, says nothing about you or your devices, and installs nothing.

**This computer** tab, when a host runs here:

- **Open in a browser:** the address and QR code of the [web viewer](web-viewer.md).
- **Tailscale:** its state, for [remote access](remote-access.md).
- **Raise the graphics card's clocks during sessions:** encodes faster
  ([how the service runs](installation.md#3-install-the-host-service)).
- **Paired devices:** who may connect, including
  [remembered browsers](web-viewer.md#how-it-works). **May only watch** gives picture and sound but
  no mouse, keyboard, controllers, clipboard or files ([security](security.md)). **Remove** asks once,
  ends a running session, and the device has to pair again.

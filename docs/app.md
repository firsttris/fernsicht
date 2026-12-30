---
description: >-
  Use the Fernsicht app: find and pair computers, run sessions, video window keys, gaming mode, monitors and settings.
---

# The app

The Fernsicht app lists the computers in your network, pairs with them and starts sessions. The
picture opens in its own window (Vulkan); the app shows the session's controls and the latency
overlay next to it. The interface is German on a German system and English everywhere else, or what
you choose under Settings → App. It is dark or light as the system is; the button next to the version
at the bottom of the sidebar switches it. The labels below are the German ones with their meaning.

Install it as described in the [installation guide](installation.md). On a computer you also want
to control, the app sets up the host service as well (“Diesen Rechner freigeben”).

## Devices

![The device list](screenshot-devices.png)

“Geräte” (devices) shows every host the app found in the LAN and every host you paired with, paired
ones first:

- **Online / Offline**, the operating system, the GPU and its best codec, “Kopplung offen” (pairing
  open, a PIN is shown there now) and “In Benutzung” (in use by someone else).
- Search by name or address (“Name oder Adresse suchen …”), filter with “Alle” or “Online” (all,
  online).
- **Desktop** and **Gaming** start a session in that mode.
- “Gerät vergessen” (forget device), in the menu at the top right of a paired device, removes a paired host here; it has to be paired again.
- **“Aufwecken”** (wake up) on a paired host that is off or asleep switches it on: [Wake-on-LAN](#wake-on-lan).
- The list refreshes every 5 seconds. The computer's own host is not listed: it is “Dieser Rechner”
  (this computer) at the bottom of the sidebar.

Discovery is a broadcast on UDP 47800 and only reaches the local network. Hosts you paired with are
also asked directly at their last address, so they show up through a VPN too
([remote access](remote-access.md)).

### Wake-on-LAN

The app learns the address of the host's network card during a session in the same network; after the first
one, the button is there whenever the host does not answer (on the command line: `fernsicht-client wake <HOST>`).
What the computer needs:

- a cable: most Wi-Fi cards do not listen while the computer is off;
- Wake-on-LAN in the BIOS/UEFI (often “Power on by PCI-E”) and in the network card. With NetworkManager:
  `nmcli connection modify <connection> 802-3-ethernet.wake-on-lan magic`, then reconnect.
  `ethtool <card>` shows `Wake-on: g` when it is on;
- to be in the same network: the wake-up call is a broadcast and does not get through a VPN.

In the app a session starts from the device's card. The UI in a plain browser (the demo) shows
devices of an account instead, which needs the rendezvous server that is not built yet
([next steps](next-steps.md)); there “Verbinden” (connect) opens a dialog for a device ID:

![The connect dialog](screenshot-connect.png)

## Pairing

Once per pair of devices:

1. On the computer to control: “Dieser Rechner” → “Gerät koppeln” (pair a device). It shows a
   6-digit PIN for 5 minutes (“PIN für das neue Gerät”). On a host without the app:
   `fernsicht-host-agent pair`. Once the device has paired, the app names it there.
2. On the other computer: the host shows “Kopplung offen”; click “Koppeln” (pair) and enter the PIN.

From then on the two know each other's keys and every session is encrypted. Three wrong PINs close
the pairing. How it works: [security](security.md).

## Sharing this computer

Under “Dieser Rechner” (this computer):

- “Diesen Rechner freigeben” (share this computer) installs the host from the AppImage as the system
  service `fernsicht-host-agent` (KDE asks for your password).
- “Host aktualisieren auf …” (update the host to …) appears when the app carries a newer host than
  the installed one.
- “Freigabe beenden” (stop sharing) removes the service again.
- A host installed without the app (`install.sh` or the `.deb`/`.rpm`, [on a server](installation.md#on-a-server-over-ssh))
  shows as installed, with its version.

## A session

![A session with the latency overlay](screenshot-session.png)

The picture opens in its own window. While input goes to the host, the window keeps a few key
combinations for itself:

| Keys | |
|---|---|
| Ctrl+Alt+Shift+T | open the toolbar, or close it |
| Ctrl+Alt+Shift+F | fullscreen on and off |
| Ctrl+Alt+Shift+M | capture the pointer, or let it go |
| Ctrl+Alt+Shift+← / → | the host's previous / next monitor |
| Ctrl+Alt+Shift+Q | end the session |

The window has a toolbar of its own, drawn over the picture: Gaming, the host's next monitor
(“Bildschirm 1/2”, with two or more), sound, the microphone (“Mikrofon”), the latency panel (“Latenz”), fullscreen and “Trennen”
(disconnect). It opens in two ways:

- **Ctrl+Alt+Shift+T:** the toolbar has the keyboard until it closes: ← / → or Tab choose, Enter
  presses, Esc closes. A captured pointer is let go. A click beside it closes it, too.
- **The pointer rests at the middle of the window's upper edge** for a good half second: the toolbar
  comes for the mouse and goes when the pointer leaves it; the keys keep going to the host. A panel
  or a tab up there on the host stays usable, and dragging a window to the edge does not open it.

At the start of a session the window says so for a few seconds. The latency panel stays on or off for
the next session.

The window opens with the size it had last (also maximized; not fullscreen). So does the app's own.

Watching only (`--view-only`): the toolbar works the same; Esc closes, F11 toggles fullscreen, PageUp/PageDown switch monitors.

The app's session page has a toolbar, too; what is switched in one shows in the other:

- **Desktop / Gaming** switches the mode during the session.
- “Tasten senden” (send keys) sends Ctrl+Alt+Del, the Super key (KDE: Meta), Super+W, Alt+Tab, Alt+F4 or
  Print to the host.
- “Bildschirm wählen” (choose screen), with two or more monitors on the host: switch the monitor
  shown. The pointer follows.
- Sound on and off; “Trennen”.
- The clipboard needs no button: it is shared by itself ([below](#clipboard)).
- Files dropped on the page go to the host ([below](#files)).

Every key goes to the host, so the toolbar has its own way in: Ctrl+Alt+F shows and hides it,
Ctrl+Alt+T moves the keyboard into it (Tab, arrows, Enter; menus open with the arrow keys), and Esc
gives the keyboard back to the host. A mouse click on the toolbar does not take the keyboard away
from the host.

### Latency overlay

The overlay shows glass-to-glass latency and its stages – Capture, Encode, “Netz” (network), Decode,
“Anzeige” (display) – with the spread (p95 and maximum) below it, plus the codec and what decodes it
on this computer (Vulkan Video, VAAPI or NVDEC: the app takes the first that works, in this order),
frame rate, bitrate, loss before and after FEC and the round trip (RTT). Glass-to-glass here is
measured up to the moment the picture is handed to the window; the monitor's own delay comes on top
([architecture](architecture.md#latency-measurement)). In the web viewer, decode and display come
from the frames the browser shows (from the last packet to the screen), and the loss row reads
packets lost → frames dropped, as WebRTC there has no FEC.

### Desktop and gaming mode

- **Desktop:** the pointer moves absolutely. The window shows the host's pointer image as its own
  pointer, so it moves at once, without the round trip; until the host knows where in the image the
  pointer's tip is (a moment after the first move), the host's pointer is drawn in the picture.
- **Gaming:** a click into the window captures the pointer; it then moves relatively, as games want
  it. Ctrl+Alt+Shift+M lets it go; the window says so for a few seconds. Frames show the moment they are drawn instead of at the monitor's
  next refresh (up to one refresh less latency, ≈ 8 ms at 60 Hz), at the cost of occasional
  tearing, as in games without vsync; on Wayland where the desktop allows it (KDE: in full
  screen).

### System keys

The desktop the app runs on keeps keys such as Meta, Meta+W, Alt+Tab and Ctrl+Alt+Del for itself.
While the window has the focus **and** is fullscreen or holds the pointer, it asks the desktop to
pass them to the host instead (Wayland `keyboard-shortcuts-inhibit`; KDE asks once whether to allow
it; on X11 a keyboard grab). In a plain window Alt+Tab stays local, so you can always get out. When
the desktop refuses, the “Tasten senden” menu still works.

### A host in use

One device uses a host at a time. If another one is connected, the app says that the host is in use
(“ist in Benutzung”) and only “Übernehmen” (take over) ends that session; on the command line that is
`--take-over`. A device's own earlier session is replaced without asking.

### When the connection breaks

If the host is not heard from for a second and a half (Wi-Fi gone, this computer slept, the host
restarted), the window keeps the last picture and says so; the app's session page does, too. A short
gap just ends. After five seconds the client starts over with a new socket and a new handshake, again
and again for two minutes, and goes on in the same window when the host answers. What was typed
meanwhile, or before the first session began, is dropped. A session the host ended (“Trennen” there, another device took over, this
device was unpaired) is not taken up again, and the app says which it was. One the host ended because
it stops, was updated or changed this device's rights is.

### No sleep during a session

While the window is open, this computer's screen stays on, also when you only watch or play with a
controller (Wayland `idle-inhibit`; on X11 the screen saver is suspended). The host does its part: after 30 seconds
without keyboard or mouse input it asks its desktop not to go dark or to sleep
([how the service runs](installation.md)).

### Clipboard

Text (up to 256 KiB) and pictures (PNG, up to 32 MiB) copied on one side can be pasted on the other,
both ways; a picture travels like a file and is there a moment later. When a session starts,
this computer's clipboard goes to the host (it wins over what the host held). It takes a desktop
that offers Wayland's clipboard protocol for managers (data control): KDE Plasma, Sway, Hyprland,
COSMIC. GNOME does not offer it, and then there is no shared clipboard. Only sessions that may
control the host share it; a view-only session does not. In the browser it works a little
differently ([web viewer](web-viewer.md#clipboard-and-files)). `--no-clipboard` (client
and host) turns it off.

### Microphone

Programs on the host can hear this computer's microphone: for a call there, or voice chat in a game.
It is off until you switch it on, with “Mikrofon” in the window's toolbar, or for every session in the
settings. Only while it is on does Fernsicht open the microphone, and the desktop shows it as in use.
On the host it is a microphone called “Fernsicht Microphone”, from the first sound to the end of the
session; choose it in the program, unless the host has no other. That takes PipeWire on the host. Use
headphones: the host's sound from your speakers would go back. A view-only session has none;
`--no-microphone` on the host refuses it. The [web viewer](web-viewer.md#microphone) has the button, too.

### Files

Drag files and folders from the file manager onto the video window or the app's session page: they go to the
download folder of the user at the host's desktop, one after the other. The window and the page show
how far each is and where it went, or why it did not. A folder arrives with its
folders in it, without links and empty folders; a host up to 0.1.10 puts all its files into the download
folder itself. A file that is there already is not replaced; the new one is called “name (1)”, also in
a folder that is there already. Files give way to the picture and the input, so
a large one takes longer while much moves on the screen ([how](protocol.md#files)).

The other way, from the host to the connected device: drag files or folders onto the app on the host's
own desktop, or there run

```bash
fernsicht-host-agent send report.pdf Photos
```

It arrives in the device's download folder. Only devices that may control the host can send it files.
In the browser it works a little differently ([web viewer](web-viewer.md#clipboard-and-files)). A host's download folder outside `/home` needs a
`ReadWritePaths=` in the service's unit. `--no-files` (client and host) turns receiving off.

### Gamepads

Up to four controllers on the client become virtual Xbox 360 controllers on the host (“Fernsicht
X-Box 360 pad 1” …), which Steam and games use without setup. `--no-gamepad` leaves them out.
Like keyboard and mouse they follow the focus: while another window has it, the pads do nothing on
the host (buttons are let go, sticks centred).

The client reads them through SDL3, which the AppImage carries (a client built from source uses
the system's): SDL's controller database knows the layout of hundreds of pads, so A is the bottom
button on any of them. When a game on the host rumbles its pad, the client's pad rumbles too (SDL
only). Without SDL3 the client reads the pads from the kernel (evdev) as before, without rumble;
the log says which (“gamepads through SDL”).

A PlayStation pad (DualShock 4 or DualSense) becomes a DualSense on the host instead (“Fernsicht
DualSense pad 1”), with its motion sensors, touchpad and touchpad click, so games with gyro aiming
or touchpad controls get them; rumble works the same. That takes `/dev/uhid` on the host, which the
host service has; a host without it makes an Xbox pad as before (its log says so).

## Settings

![Settings](screenshot-settings.png)

“Einstellungen” (settings) has three tabs. “Bild und Verbindung” (picture and connection) applies to
the next session:

| Setting | |
|---|---|
| “Auflösung” (resolution) | “Wie der Host” (as the host: its screen's own size), 1440p, 1080p, 720p |
| “Bildrate” (frame rate) | “Automatisch” (as many as this device's monitor shows, at most what the host's shows) or 30, 60, 120, 144 fps |
| “Bitrate” | “Automatisch” (chosen by the host for the size: about 20 Mbit/s for 1080p60, 36 for 1440p60) or 10–80 (Mbit/s). An upper bound: the host lowers it by itself on congestion |
| “Videoformat” (video format) | “Automatisch” (the best both computers do in hardware: AV1, then HEVC, then H.264), AV1, HEVC, H.264 ([codecs](video.md#codecs)) |
| “Nach Verlusten” (after losses) | “Scharf” (sharp: the host sends a keyframe, the picture waits one round trip and is sharp again) or “Flüssig” (smooth: the picture goes on and mends itself within half a second; NVIDIA hosts only, others stay sharp) ([intra refresh](video.md#conversion-and-encoding)) |

“Auf Standard zurücksetzen” (reset to defaults) puts these back.

The tab “App”: “Design” (theme) is “Wie das System” (as the system), “Hell” (light) or “Dunkel” (dark);
the video window's toolbar stays dark. “Sprache” (language) sets what the app speaks: “Wie das System” (as the system), Deutsch or
English. It changes at once; the video window follows with the next session. The command-line client
takes `--language de|en`, else the system's language (`LC_ALL`, `LC_MESSAGES`, `LANG`). A browser session
speaks the browser's language.

“Neue Versionen” (new versions) shows the app's version. “Nach neuer Version suchen” (look for a new
version) asks GitHub for the latest release and, if there is one, offers the download page; “Bei jedem
Start nachsehen” (look at every start) does it by itself and is off until you switch it on. It is the
only request the app makes outside your network, and it says nothing about you or your devices. Nothing is
installed by itself.

With a host on this computer there is a third tab, “Dieser Rechner” (this computer): “Grafikkarte während Sitzungen hochtakten” (raise the GPU's clocks during sessions). Between
two frames a GPU clocks down and the next frame takes longer to encode; while a session runs the
host keeps it at full clocks and restores everything afterwards (AMD and Intel). Below it, “Gekoppelte Geräte” (paired devices) lists the devices and
[remembered browsers](web-viewer.md#how-it-works) that may connect to this computer; with “Darf nur zusehen” (may only watch) a device gets picture and sound but no mouse, keyboard, controllers, clipboard or files ([details](security.md)); “Entfernen” (remove) asks once, forgets the device, ends its session if it has one, and it has to be
paired again.

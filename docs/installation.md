---
description: >-
  Install Fernsicht on Linux: the AppImage, sharing a computer, the host as a systemd service, building from source and uninstalling.
---

# Installing Fernsicht

Install the app on the computer you connect *from* and the host on the one you want to control; a
computer can have both. On a desktop, the AppImage is all you need.

## With the AppImage (recommended)

One file holds the app, the stream window, the host and the web viewer. It runs on x86-64 with
glibc 2.39 or newer (Ubuntu 24.04 and newer, for example).

1. Download `Fernsicht-<Version>-x86_64.AppImage` from the
   [Releases](https://github.com/firsttris/fernsicht/releases) page, make it executable (file
   manager: Properties › Permissions, or `chmod +x Fernsicht-*.AppImage`) and start it.
2. **On the computer you want to control:** bottom left, under “Dieser Rechner” (this computer),
   click **“Diesen Rechner freigeben”** (share this computer). It asks for the administrator
   password once.
3. **On the computer you connect from:** start the same AppImage, then
   [pair and connect](#4-pair-and-connect-in-the-app).

The host then runs as the system service `fernsicht-host-agent` from `/opt/fernsicht`, from boot on
and without the app. A newer AppImage offers to update it. **“Freigabe beenden”** (stop sharing)
removes it; keys and pairings in `/var/lib/fernsicht` are kept.

<details>
<summary>What the AppImage carries</summary>

It bundles its own libraries (FFmpeg, SDL3 for gamepads, WebKit) and takes the graphics drivers
(Mesa/VAAPI, NVIDIA, Vulkan) from your system, so that hardware encoding matches them. Its FFmpeg (9.1)
is built by `packaging/ffmpeg.sh`, because Ubuntu 24.04's is too old for Vulkan Video.

</details>

## On Windows

A Windows 10 or 11 computer (x86-64) can connect **to** a Linux host; it cannot be a host.

1. Download `Fernsicht-<Version>-x64-setup.exe` from the
   [latest release](https://github.com/firsttris/fernsicht/releases/latest) and start it. It is not
   signed: on “Windows protected your PC”, click “More info”, then “Run anyway”. It installs for
   your user only, without an administrator.
2. Start Fernsicht from the start menu, pair with the host's PIN and connect ([the app](app.md)).

The graphics card decodes through Vulkan Video, which current AMD, Intel and NVIDIA drivers have.
The app needs Microsoft's WebView2; where it is missing, the installer fetches it. To remove it, use
“Apps” in Windows' settings.

## On a server, over SSH

The host alone, without the app, for a computer you only reach over SSH:

```sh
curl -fsSL https://github.com/firsttris/fernsicht/releases/latest/download/install.sh | sudo sh
```

```text
Fernsicht-Host 0.1.10 läuft.
  Gerät koppeln: sudo fernsicht-host-agent pair
  Im Browser:    http://192.168.178.20:47800 (oder https://…)
  Log:           journalctl -u fernsicht-host-agent.service -f
  Entfernen:     sudo /opt/fernsicht/host/install.sh --uninstall
```

Then run `sudo fernsicht-host-agent pair` and enter the PIN in a browser at that address
([web viewer](web-viewer.md)) or in the app.

It needs:

- x86-64 with systemd and glibc 2.39 or newer (Arch, Fedora 40+, Debian 13, Ubuntu 24.04 and newer);
- `libva` and `libdrm` (the script names the packages if they are missing);
- a graphics card with a hardware video encoder, VAAPI or NVENC (`vainfo | grep EncSlice` shows
  it; the AMD RX 6500 XT and 6400, for example, have none).

> [!WARNING]
> A monitor must be on: the host streams what the graphics card shows ([KMS capture](kms-capture.md)).
> Without one, an HDMI or DisplayPort dummy plug keeps an output on; set up automatic login if you
> want the desktop rather than the login screen.

- **Update:** `sudo /opt/fernsicht/host/install.sh` (latest release; `FERNSICHT_VERSION=0.1.7` picks
  another).
- **Remove:** `sudo /opt/fernsicht/host/install.sh --uninstall`. Keys and pairings in
  `/var/lib/fernsicht` stay.
- **Read it first:** download `install.sh` from the
  [release](https://github.com/firsttris/fernsicht/releases/latest), read it, run `sudo sh install.sh`.
  Run from an unpacked archive, it installs that one.

<details>
<summary>What the script does</summary>

It downloads `fernsicht-host-<version>-x86_64.tar.gz`, checks it against the release's `SHA256SUMS`,
installs to `/opt/fernsicht/host`, links `/usr/local/bin/fernsicht-host-agent`, starts the
`fernsicht-host-agent` service and opens TCP and UDP port 47800 if firewalld runs. It replaces a host
shared from the AppImage.

</details>

### As a .deb or .rpm

The same host as a package, for your package manager to update and remove:

```sh
sudo apt install ./fernsicht-host_<version>-1_amd64.deb     # Debian, Ubuntu
sudo dnf install ./fernsicht-host-<version>-1.x86_64.rpm    # Fedora
```

It installs to `/usr/lib/fernsicht-host` (service in `/usr/lib/systemd/system`), pulls in `libva` and
`libdrm`, and starts the service. It replaces a host installed by the app or `install.sh`, and
`install.sh` then leaves it alone. The app shows it as installed; “Diesen Rechner freigeben” would
put the app's own copy in front of it.

## From source

For development, or your own build. The steps below assume [Distrobox](https://distrobox.it).

## 1. Build

Once per computer, create the box:

```sh
git clone https://github.com/firsttris/fernsicht ~/fernsicht
~/fernsicht/dev/setup.sh
```

Then build, and again after each `git pull` (the script enters the box by itself):

```sh
cd ~/fernsicht
./packaging/build.sh
```

The programs run directly on a system that has the box's libraries, such as Bazzite (FFmpeg, libva,
WebKitGTK).

## 2. Install the app

For your own user, without `sudo`:

```sh
./packaging/install-app.sh
```

**Fernsicht** appears in the start menu; the app and client are in `~/.local/bin`.
`--uninstall` removes both again.

## 3. Install the host service

On the computer you want to control:

```sh
sudo ./packaging/install-host.sh
```

```text
Fernsicht-Host läuft. Gerät koppeln: fernsicht-host-agent pair
```

It copies the program to `/usr/local/bin`, starts the `fernsicht-host-agent` service
([unit](https://github.com/firsttris/fernsicht/blob/main/packaging/fernsicht-host-agent.service)) and,
if firewalld runs, opens TCP and UDP port 47800. To update, build and run the script again.

However it was installed, the service:

- runs as root and captures the monitor over KMS;
- picks the encoder for the graphics card (`--encoder auto`): VAAPI on AMD and Intel, NVENC on NVIDIA;
- accepts mouse and keyboard from paired devices (`--input`);
- takes sound and monitor layout from the logged-in user;
- keeps an AMD or Intel graphics card at full clocks during a session and restores it afterwards.
  To turn this off: in the app “Einstellungen › Dieser Rechner” (settings › this computer),
  “Grafikkarte während Sitzungen hochtakten”, or `--no-gpu-boost`;
- after 30 seconds of a session without keyboard or mouse input (watching, or playing with a
  controller), stops the computer from sleeping (`systemd-inhibit --list` shows the lock). KDE also
  keeps the screen on; GNOME still turns it off after its own time (“Settings › Power › Automatic
  Screen Blank”). The next input releases the lock, so you can send the host to sleep as usual.

## 4. Pair and connect (in the app)

1. **On the host:** open Fernsicht and under “Dieser Rechner” (this computer) click
   **“Gerät koppeln”** (pair device). The 6-digit PIN is valid for 5 minutes.
2. **On the other computer:** the host appears in the list. Click **“Koppeln”** (pair) and enter the PIN.
3. Click **Desktop**. The video opens in its own window, the app shows the latency.
   - <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>F</kbd> toggles full screen.
   - <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>Q</kbd> or **“Trennen”** (disconnect) in the
     app ends the session.

You pair only once per pair of devices.

## In the browser

Any computer, tablet or phone on the same network can connect without installing anything:
[the web viewer](web-viewer.md).

## Gaming

Choose **Gaming** for a device in the app:

- A click into the window captures the pointer, which then moves relatively.
  <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd> captures and releases it, also in
  desktop mode.
- Up to four controllers are passed through: Xbox 360 pads on the host, PlayStation pads as DualSense
  with gyro and touchpad ([gamepads](app.md#gamepads)).
- “Einstellungen” (settings) has resolution, frame rate (up to 144) and a bitrate limit. The host
  lowers the bitrate by itself when the network cannot keep up.

## Find hosts on the network

```sh
fernsicht-client discover
```

```text
zentrale  192.168.178.87:47800  Bazzite · Radeon RX 7700 XT / 7800 XT · AV1  paired
```

It searches the local network and asks paired hosts directly, on UDP port 47800; a new address of a
paired host (DHCP) is remembered. The answers are not authenticated, but the key check on connecting
is: a fake entry in the list does no harm.

## Pair devices

The same in the terminal. On the host, without `sudo`:

```sh
fernsicht-host-agent pair
```

```text
Pairing open for 5 minutes. PIN: 482913
On the new device: fernsicht-client pair <this address> <PIN>
```

On the new device, with the name from `discover` or the address:

```sh
fernsicht-client pair zentrale 482913
```

Only root, the host's own user and the user logged in at the desktop may pair (checked on the socket
`/run/fernsicht/control.sock`).

## Overview and removing devices

```sh
fernsicht-host-agent status
```

```text
Host zentrale (key 3f2a-…)
Connected: bazzite (192.168.178.20:51234), 2560×1440 at 60 fps, encrypted
Paired devices: 1
  bazzite  9c41-…
```

```sh
fernsicht-host-agent unpair bazzite
```

A removed device cannot connect until it is paired again.

## Log, stop, uninstall

```sh
journalctl -u fernsicht-host-agent -f        # follow the log
sudo systemctl stop fernsicht-host-agent     # stop (starts again at the next boot)
sudo systemctl disable --now fernsicht-host-agent   # stop and no longer start automatically
sudo ./packaging/install-host.sh --uninstall       # remove completely (built from source)
sudo /opt/fernsicht/host/install.sh --uninstall    # remove completely (installed with install.sh)
```

A host from the AppImage goes with “Freigabe beenden”, a package with `apt` or `dnf`.

Keys and pairings stay in `/var/lib/fernsicht`.

> [!WARNING]
> Deleting `host.json` there gives the host a new key: every device must be paired again.

If a host built from source reports `libavcodec.so.NN: cannot open shared object file` after a system
update, FFmpeg's major version changed: run `dev/setup.sh`, build and install again. The AppImage and
the release's host carry their own FFmpeg.

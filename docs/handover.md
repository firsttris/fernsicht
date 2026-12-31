---
description: >-
  Where the work on Fernsicht stands: machines, what has been seen working live, what has not, and how to go on.
---

# Handover notes

For the next session, human or agent: the test machines, what still needs a live test and what is
open. What is built and what has been seen working is on the [status](status.md) page.

## The machines

| | zentrale | bazzite |
|---|---|---|
| Role | Host (is remote-controlled), development machine | Client |
| GPU | AMD RX 7800 XT (VAAPI) | NVIDIA GTX 1080, driver 580 (NVENC/NVDEC) |
| Network | Wired, 192.168.178.87 | Wi-Fi |
| System | Bazzite 44, KDE Wayland, two monitors 2560×1440@165 (DP-2 left, DP-1 right) | Bazzite |
| Repo | `~/fernsicht` | `~/Projects/fernsicht` |

- **Building:** in the distrobox `fernsicht` (image: `dev/Containerfile`). The programs built there
  run directly on Bazzite, which ships FFmpeg 8, libva and WebKitGTK 4.1.
- **GPU tests:** both machines have a self-hosted runner ([GPU runners](gpu-runner.md)).
- **Discovery** uses broadcast, not mDNS: the zentrale's firewall blocks 5353.

> [!WARNING]
> bazzite's GTX 1080 throws GPU errors (NVIDIA Xid 13 and 32), also from other programs and right
> after boot. A red or hung NVIDIA run is worth a rerun before blaming the code;
> `journalctl -k | grep Xid` tells whether an Xid came with it.

<details>
<summary>What is known about the GPU errors</summary>

- Work in the faulted channel never finishes: a test waiting for it times out or hangs. Fernsicht
  itself ends the session with `gpu-lost`, or restarts the host after an NVENC call hangs for 5 s
  ([video](video.md#when-the-gpu-stops-responding); never seen live).
- Not the cause: the clocks (same errors held at P0) or PCIe (no AER errors, x16). Possible
  remedies: another 580 driver, another card.
- Most failed GPU runs on `main` in December 2026 were this card (hang, `gpu-lost` or SIGABRT inside
  the driver). The runner's container cannot read the kernel log, so CI cannot tell.
- Since 2026-12-24 the GPU job leaves the machine out (repository variable `GPU_RUNNERS` =
  `["amd"]`), so CI tests no NVIDIA path on hardware until the driver or card changes.

</details>

## What is done

Pairing and encryption, the host service, discovery, the app, installation, the web viewer, gaming
mode with gamepads, the AppImage and AV1/HEVC are built and tested automatically:
[status](status.md#phases) lists each, [modules](modules.md) where the code is, and
[releases](development.md#releases) how a release is made.

## What nobody has seen live yet

These are tested automatically but not tried on real hardware by a person, and need the user at the
machine. What was confirmed (2026-10-10) is under [seen working live](status.md#seen-working-live);
**sound** was not checked, neither in the web viewer nor in the app.

1. **Service on the zentrale.**
   - First stop the old host the user started in the root box `fernsicht-root`: it holds UDP 47800,
     so the service cannot start.
   - `./packaging/build.sh && sudo ./packaging/install-host.sh`
   - Check, as root without a sudo session: picture via KMS, sound of the logged-in user (pulse as
     root via `/run/user/1000/pulse/native`), monitor layout (the desktop user's KWin config), input
     via uinput, GPU clocks raised during a session and back afterwards.
   - The unit is hardened ([review B10](code-review.md#b10--the-service-unit-is-barely-hardened-the-firewall-opens-in-the-default-zone)):
     sound through the user's socket and the GPU's clocks in sysfs are the likeliest to need more.
   - Log: `journalctl -u fernsicht-host-agent -f`
2. **App on both machines.**
   - `./packaging/build.sh && ./packaging/install-app.sh`
   - On the zentrale: “Gerät koppeln” (pair device). On the bazzite: pick zentrale, “Koppeln”
     (pair), enter the PIN, “Desktop”.
   - Check: list, online status, PIN countdown, overlay, disconnect, closing the app ends the
     session.
3. **App on NVIDIA (bazzite).** Done: the window shows its content.
4. **Web viewer on the installed service.** From another device open `http://192.168.178.87:47800`,
   enter the PIN, check KMS picture, sound, mouse and keyboard. Also with Firefox and a phone.
5. **AppImage sharing.**
   - Start a release's AppImage on the zentrale, choose “Diesen Rechner freigeben” (share this
     computer); KDE asks for the password.
   - Check: `systemctl status fernsicht-host-agent`, picture, sound, input, and that
     `/opt/fernsicht/app` belongs to root.
   - Then “Freigabe beenden” (stop sharing) and share again.
6. **Gaming mode and gamepad.**
   - Choose “Gaming”: a click into the window captures the pointer, Ctrl+Alt+Shift+M releases it.
     Check a game with mouse control.
   - An Xbox controller on the client shows up on the host as “Fernsicht X-Box 360 pad 1”: check
     in Steam or `evtest` that A is at the bottom and Y at the top. Also try a PlayStation pad.
7. **Bitrate adaptation over Wi-Fi.**
   - Connect from the bazzite and watch the host's log for `bitrate … Mbit/s (… queue … ms, … CE)`.
   - Normal Wi-Fi loss and jitter (a few ms of queue) should leave the bitrate alone; frames lost
     despite FEC, an overloaded sender, 15 ms of queue or CE marks lower it.
   - NACK: losses FEC cannot repair should cost no frame in the LAN; the client's closing summary
     says how many packets were “sent again”.
   - CE marks need a router that marks (fq_codel or CAKE with ECN), which the home network
     probably lacks.
8. **Discovery over Wi-Fi.** Does the bazzite's broadcast reach the zentrale and the answer come
   back? The answer goes to an ephemeral port; Fedora's zone `FedoraWorkstation` allows UDP
   1025–65535 (check: `firewall-cmd --list-all`). The app also asks paired hosts directly.
9. **System keys to the host.**
   - App, in fullscreen or with a captured pointer (KDE asks the first time): Meta, Meta+W, Alt+Tab
     and Ctrl+Alt+Del reach the host; in a normal window Alt+Tab stays local; Ctrl+Alt+Shift+F/M/Q
     still work.
   - Web viewer over [HTTPS](web-viewer.md#https): the fullscreen button locks the keyboard in
     Chrome/Edge (hold Esc to leave).
   - Both: the “Tasten senden” (send keys) menu with Ctrl+Alt+Del, Super, Super+W, Alt+Tab, Alt+F4
     and Print.
10. **Switching monitors** (“Bildschirm wählen” (choose screen) in the toolbar,
    Ctrl+Alt+Shift+←/→ in the app window).
    - Switch both ways on the zentrale: mouse and pointer must land on the monitor shown.
    - Also with monitors of different shapes: the stream takes each one's aspect ratio, and picture
      and mouse follow.
11. **Web viewer on a phone** (Android Chrome, iPhone Safari): tap, drag, long press for right
    click, two-finger scrolling, zoom and reset, touchpad mode, gaming mode, typing with
    Gboard/iOS keyboard (with word suggestions), rotation.
12. **10 bit and HDR.**
    - On zentrale (KDE, `AB30`) the overlay should say “HEVC 10 Bit” (or “AV1 10 Bit”) on a client
      that decodes it.
    - Switch KDE to HDR (needs an HDR monitor): the host's log says “the captured monitor now gets
      (Bt2020, Pq)”, the overlay “HDR”, and the picture on an SDR client looks like the desktop,
      not washed out. An HDR monitor on the client also gets it tone-mapped to SDR.
13. **Rumble.** On a client with SDL3 (the log says “gamepad 1 (SDL): …”; the AppImage carries
    SDL3, never run from a release) a game on the host, or `fftest /dev/input/eventN` on the virtual
    pad (linuxconsoletools), should rumble the client's pad.
14. **Clipboard.** In a session bazzite → zentrale: copy text on one, paste on the other, both
    ways; what bazzite held at the start should be on zentrale. The host's log says “clipboard
    shared”.
15. **DualSense.** With a PS4 or PS5 pad on the client, the host's log says “gamepad 1 connected
    (DualSense)”, Steam shows a DualSense, and gyro aiming and touchpad work (or watch “Fernsicht
    DualSense pad 1 Motion Sensors” with `evtest`).
16. **Host on a server, without the app** (CI only installs the packages in containers). On a
    headless KDE machine with a dummy plug, over SSH:
    - `curl -fsSL …/releases/latest/download/install.sh | sudo sh`, then
      `sudo fernsicht-host-agent pair`.
    - The service runs, the log names the GPU's encoder and the monitor, and a browser at
      `http://<server>:47800` shows the desktop.
17. **The app on Windows** (tested only in CI and Wine).
    - Install the CI artifact `windows-installer` or a release's `Fernsicht-…-x64-setup.exe`, pair
      and connect.
    - Check: the overlay names a Vulkan decoder (not the CPU), picture, sound, microphone, Alt+Tab
      and the Windows key in fullscreen, clipboard both ways, a dropped file, a gamepad, waking a
      host, closing the window while it streams, no console window. Windows may ask about the
      firewall when searching for hosts.
18. **AV1 and HEVC.** bazzite → zentrale: the app's overlay should show “HEVC”, the web viewer's in
    Chrome or Firefox “AV1” (in Chrome also
    under `chrome://webrtc-internals`).

## Open tasks, by importance

[Code review](code-review.md) findings come first, top to bottom; further work is in
[next steps](next-steps.md) and [performance](performance.md).

1. **The live tests above**, then fix the bugs that turn up.
2. **Measure the GPU clock boost** (“Hochtakten” in “Einstellungen”, `--no-gpu-boost`; sets
   `power_dpm_force_performance_level` to `high`):
   `scripts/measure-boost.sh zentrale` on the bazzite compares the encode time with and without,
   with the host as a root service, and says when to flip the switch. If it does not help enough,
   try `pp_power_profile_mode` (e.g. the VR profile).
3. **Check sharpness at native resolution:** the user found 1080p over Wi-Fi not quite sharp
   (bitrate, keyframe quality).
4. **Reference measurement with Sunshine/Moonlight** ([latency baseline](latency-baseline.md)).
5. **NVIDIA as host, live.** Capture with NVENC has only run on test patterns. On the bazzite
   (HDMI-A-1) the user starts
   `sudo ./target/release/fernsicht-host-agent --capture kms --encoder nvenc --pair`, and the
   zentrale connects. Check capture without vblank there too
   ([review F5](code-review.md#f-second-review-2026-12-25)).
6. **File transfer, live:** a file dropped on the window in KDE, the root service writing to a real
   user's download folder, a transfer over Wi-Fi.
7. **Web viewer's bitrate adaptation,** live on a phone over mobile data.
8. **Games:** more than 4 controllers; the DualSense's adaptive triggers and lightbar.

## Rules for working

The rules (the user's desktop, root commands, pushing, language, code style, checks before every
push) are in [`CLAUDE.md`](https://github.com/firsttris/fernsicht/blob/main/CLAUDE.md), the test
setup in [testing](testing.md).

## Viewing the app without a real desktop

This keeps the user's screen free: a virtual X display, no Wayland, sound goes nowhere.

```sh
Xvfb :99 -screen 0 1280x800x24 &
env -u WAYLAND_DISPLAY DISPLAY=:99 GDK_BACKEND=x11 WEBKIT_DISABLE_COMPOSITING_MODE=1 \
  LIBGL_ALWAYS_SOFTWARE=1 PULSE_SERVER=unix:/nonexistent \
  XDG_CONFIG_HOME=$(mktemp -d) FERNSICHT_CLIENT=$PWD/target/debug/fernsicht-client \
  apps/desktop/target/debug/fernsicht &
sleep 8; xwd -root -display :99 | magick xwd:- target/shots/app.png
```

- **Test host:** one on another port (`--bind 127.0.0.1:47801 --pair`) is not found by broadcast.
  Pair it first with the same `XDG_CONFIG_HOME` (`fernsicht-client pair 127.0.0.1:47801 PIN`); the
  app then asks it directly.
- **Clicking:** `DISPLAY=:99 xdotool mousemove X Y click 1`
- **Screenshots** go to `target/shots`: the `/tmp` of the VS Code Flatpak is not visible on the
  host.

---
description: >-
  How the Fernsicht host reads the screen with KMS, how to run it by hand, troubleshooting and limits.
---

# KMS capture

With `--capture kms` the host streams the real screen: also the login screen and Gaming Mode
(gamescope), without a confirmation dialog, and without copying pixels through the CPU. It needs root
rights (**`CAP_SYS_ADMIN`**): only then does the kernel hand out other programs' framebuffers. The
[host service](installation.md#3-install-the-host-service) already does all this.

It works on AMD and Intel (`--encoder vaapi`) and on NVIDIA (`--encoder nvenc`). `--encoder auto`
picks the right one; with several GPUs, the one that is captured.

<details>
<summary>How it works, and what happens with several graphics cards</summary>

The host waits for the monitor's VBlank, takes the framebuffer the graphics card is showing and hands
it to the encoder as a DMA-BUF. The GPU converts RGB → NV12 (BT.709) and scales: on AMD/Intel with
the video processor (`scale_vaapi`), on NVIDIA with a Vulkan compute shader into memory that CUDA
and NVENC read. If a VBlank wait fails (monitor off, mode change), it watches for the compositor's
flips instead ([video](video.md#capture)) and retries every second.

- **Which card:** the one given with `--kms-card`, else the first (by number) with the
  `--kms-connector` monitor, or with any monitor on. The encoder must be on the same GPU, or the
  stream shows noise; `--encoder vaapi` and `vulkan` use `--render-node` as given.
- **Monitor list:** with `--encoder auto` the client lists the monitors of every card, else only
  those of the captured card. A name two cards share appears as `DP-1 (card0)` for the other card.
  Plugged or unplugged monitors show within 2 s.
- **Switching to another card** moves the encoder to that GPU. If it cannot encode the session's
  codec (AV1 on an older card, say), the capture goes back and the log says why. The GPU clock boost
  stays on the first GPU.
- With two NVIDIA cards, NVENC always runs on CUDA device 0: switching to the second is not supported
  yet.

</details>

## Build (in the Distrobox)

```sh
distrobox enter fernsicht
cd ~/fernsicht
git pull
cargo build --release -p fernsicht-host-agent --features vaapi,kms
cargo build --release -p fernsicht-client --features vaapi,window
```

On NVIDIA, build the client with `--features nvidia,window`; it uses NVDEC when VAAPI does not work.

## Start (directly on the host)

Run the programs outside the box: Bazzite ships FFmpeg and libva, and `sudo` there is real root.

### Once: pair devices

Only paired devices may connect. Once per client computer:

1. Start the host with `--pair`. It shows a 6-digit PIN that is valid for 5 minutes:
   ```sh
   sudo ./target/release/fernsicht-host-agent --capture kms --encoder vaapi --pair
   ```
   ```text
   Pairing open for 5 minutes. PIN: 482913
   ```
2. Enter the PIN on the client computer:
   ```sh
   fernsicht-client pair 192.168.178.87 482913
   ```
   ```text
   Paired with zentrale (192.168.178.87:47800, key 3f2a-…).
   ```

On a host that already runs, `fernsicht-host-agent pair` opens pairing without a restart. Three wrong
PINs lock that address out, ten in all close the pairing; then open it again.

`fernsicht-client hosts` lists paired hosts, `fernsicht-client forget zentrale` forgets one. Keys are
in `/var/lib/fernsicht` (host as root) or `~/.config/fernsicht/host`, on the client in
`~/.config/fernsicht`.

### Run

**Terminal 1 – host agent**

```sh
cd ~/fernsicht
sudo ./target/release/fernsicht-host-agent --capture kms --encoder vaapi
```

Once a client connects, it shows the captured monitor:
`capturing 2560×1440 over KMS (Selection { plane: 71, crtc: 80, pipe: 1 })`.

**Terminal 2 – client**

```sh
~/fernsicht/target/release/fernsicht-client zentrale
```

The address works too (port 47800 by default). A window opens with the video, and its title shows the
latency. [Window keys](app.md#a-session): Ctrl+Alt+Shift+F for full screen, Ctrl+Alt+Shift+Q to
quit. On the same computer you see a mirror in a mirror, as expected.

Without a window, recording to a file:

```sh
./target/release/fernsicht-client zentrale --headless --duration 10 --record ~/fernsicht-test.h264
ffplay -framerate 60 ~/fernsicht-test.h264
```

If a program reports `libavcodec.so.NN: cannot open shared object file` after a Bazzite update, the
FFmpeg major version changed: update the box (`dev/setup.sh`) and build again.

## Audio

With `--capture kms` the client plays what the host plays. Turn it off with `--audio off` (host) or
`--no-audio` (client); `--audio tone` sends a 440 Hz test tone. Started with sudo, the host finds the
user's sound server itself (through `SUDO_UID`).

## Remote control (mouse and keyboard)

With `--input` the host accepts mouse and keyboard from paired devices, encrypted like everything
else:

```sh
sudo ./target/release/fernsicht-host-agent --capture kms --encoder vaapi --input
```

In the client window all keys then go to the host, including Esc and F11. The client keeps:

| Keys | Effect |
|---|---|
| Ctrl+Alt+Shift+Q | Quit the client |
| Ctrl+Alt+Shift+F | Toggle full screen |

The others are on the [app page](app.md#a-session). With `--view-only` the client sends nothing, and
Esc quits, F11 toggles full screen. When the window loses focus, all keys are released on the host.

With several monitors, the host reads the running desktop's layout (KDE's
`~/.config/kwinoutputconfig.json`, GNOME's `~/.config/monitors.xml`), so the pointer lands on the
streamed monitor. A laptop's panel is left out while the lid is closed. The log shows
`pointer input mapped to DP-1: …`, or warns when no saved arrangement fits.

## Options

| Option | Meaning |
|---|---|
| `--kms-card /dev/dri/card1` | The graphics card (default: the first with an active monitor) |
| `--kms-connector DP-1` | The monitor a session starts with. `ls /sys/class/drm` shows e.g. `card1-DP-1` → `DP-1`. Switch during the session with **Choose screen** or Ctrl+Alt+Shift+←/→ |
| `--max-width/--max-height` | Largest stream resolution; bigger monitors are scaled down |

All others: [command line](command-line.md).

## Troubleshooting

| Message | Cause and fix |
|---|---|
| `KMS capture needs CAP_SYS_ADMIN` | Not started with `sudo`, or started in the Distrobox instead of on the host. |
| `no display to capture` | No monitor active, or the wrong card. Choose with `--kms-card` or `--kms-connector`. |
| `connector DP-2 is not active (active: ["DP-1"])` | Use the name shown. |
| `the driver cannot import this DMA-BUF (…)` | The driver cannot read the buffer format. Please send the whole line. |
| `display is off (no framebuffer)` | The monitor is in standby. The session stays; the picture returns when it wakes (a key press from the client wakes it). |
| Session is rejected (client waits for a reply) | The error is in the host agent's terminal. |

## Known limitations

- **Mouse pointer:** it is on its own hardware plane, so the host sends it separately and the client
  draws it.
- **Overlays are missing:** only the primary plane is captured, and gamescope puts some Steam
  overlays on their own planes.
- **Root process:** the whole host agent runs as root, meant only for testing on the LAN. A small
  privileged helper is to take over the capture.
- **HDR:** 10-bit desktops (KDE on AMD) stream in 10 bit if the client decodes HEVC Main 10 or 10-bit
  AV1, else in 8 bit. An HDR desktop (PQ) streams as BT.2020/PQ; the client tone-maps it to SDR. HDR
  output on the client is not there yet ([video](video.md)).
- Minimal **tearing** is possible if the compositor writes into the buffer being read (as with
  Sunshine).

## How it is tested

Unit tests and the GPU runners cover everything up to the framebuffer
([`nvidia.rs`](https://github.com/firsttris/fernsicht/blob/main/crates/codec/tests/nvidia.rs),
[`convert.rs`](https://github.com/firsttris/fernsicht/blob/main/crates/gpu/tests/convert.rs),
[testing](testing.md)). The capture itself needs a monitor and root, so it is tested by hand, as
above.

## Alternative: rootful Distrobox

If the programs do not start on the host (another FFmpeg version), use a rootful box, where `sudo`
is real root:

1. `dev/setup.sh --root` (once)
2. `distrobox enter --root fernsicht-root` (the first time it asks for a new password, used only for
   `sudo` in this box)
3. Start with `sudo` as above.

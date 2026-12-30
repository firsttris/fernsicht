---
description: >-
  Set up a machine as a self-hosted GitHub runner for Fernsicht's GPU tests.
---

# GPU runners

Set up a Bazzite machine to run CI's GPU tests on real hardware (VAAPI on the Radeon RX 7800 XT,
NVENC/NVDEC on the GTX 1080) and to develop there with GPU access. AMD and NVIDIA differ only in the
switch `amd` or `nvidia`; the first setup takes 10–20 minutes.

## How it is structured

```text
Bazzite (host, stays unchanged)
├── Distrobox "fernsicht"            ← for development, shares your $HOME
│     Image: localhost/fernsicht-dev
└── Podman container "fernsicht-runner-amd|nvidia"  ← for CI, isolated
      Image: localhost/fernsicht-runner (= dev image + GitHub runner)
      runs as a systemd user service (Quadlet), starts with the machine
```

> [!WARNING]
> Never run the runner in the Distrobox. A Distrobox shares your whole home directory (`~/.ssh`,
> browser profile, passwords), and the runner executes code from a **public** repo. Its own container
> sees only the GPU and its own volumes.

## Requirements

| | AMD machine (RX 7800 XT) | NVIDIA machine (GTX 1080) |
|---|---|---|
| Bazzite image | regular Bazzite | Bazzite **with the closed NVIDIA driver** (`bazzite-nvidia`, *not* `-open`: the open kernel modules only support RTX 20xx and newer) |
| Check | `ls /dev/dri` shows `renderD128` | `nvidia-smi` shows the GTX 1080 |
| Additionally | nothing | CDI specification, see below |

**NVIDIA only:** Podman passes the GPU into containers via CDI. Check that the specification exists:

```sh
nvidia-ctk cdi list        # must contain "nvidia.com/gpu=all"
```

If it does not, generate it. Repeat this after every NVIDIA driver update, unless Bazzite does it for
you:

```sh
sudo nvidia-ctk cdi generate --output=/etc/cdi/nvidia.yaml
```

> [!NOTE]
> NVIDIA has announced the 580 driver branch as the last one for Pascal cards such as the GTX 1080.
> That is enough for development. The card encodes and decodes H.264 and HEVC, not AV1.

## Step 1: Clone the repo

On the host, in a terminal (Ptyxis/Konsole):

```sh
git clone https://github.com/firsttris/fernsicht.git ~/fernsicht
cd ~/fernsicht
```

## Step 2: Distrobox for development

```sh
dev/setup.sh            # AMD machine
dev/setup.sh --nvidia   # NVIDIA machine

distrobox enter fernsicht          # or fernsicht-nvidia
cd ~/fernsicht
dev/gpu-check.sh                   # what can the GPU do?
cargo test --workspace             # the existing test suite
```

`dev/gpu-check.sh` also encodes and decodes two seconds of 1080p60 in hardware. These should show
**PASS**:

- AMD: `vaapi-h264-encode`, `vaapi-h264-decode`
- NVIDIA: `nvenc-h264-encode`, `nvdec-h264-decode`

Claude Code started inside the Distrobox has the same GPU and can test hardware code directly.

## Step 3: Get a runner token

1. Open <https://github.com/firsttris/fernsicht/settings/actions/runners/new>
   (*Settings → Actions → Runners → New self-hosted runner*).
2. Under "Configure", copy only the token from the command with `--token XXXXX`.

The token is valid for one hour and is needed only once.

## Step 4: Set up the runner

**On the host**, not in the Distrobox. The script asks for the token only after building the images,
which can outlast it, so enter it first, hidden (this also keeps it out of your shell history):

```sh
# bash
read -rsp "Token: " RUNNER_TOKEN && export RUNNER_TOKEN
# fish (default shell on many Bazzite installations)
read -gxsP "Token: " RUNNER_TOKEN
```

Then:

```sh
cd ~/fernsicht
dev/runner/setup-runner.sh --gpu amd       # AMD machine
dev/runner/setup-runner.sh --gpu nvidia    # NVIDIA machine
```

<details>
<summary>What the script does</summary>

1. Checks GPU access (render node, or `nvidia-smi` and CDI).
2. Builds `localhost/fernsicht-dev` and `localhost/fernsicht-runner` with the current GitHub runner.
3. Registers the runner once, with the labels `self-hosted, linux, gpu-amd` or `gpu-nvidia`. The
   registration is kept in the volume `fernsicht-runner-<gpu>` and survives image updates.
4. Installs the systemd user service `fernsicht-runner-<gpu>` (Quadlet, in
   `~/.config/containers/systemd/`), enables "lingering" so that it runs without a login, and starts it.
5. Runs `gpu-check.sh` in the runner container, to see that the GPU reaches CI jobs.

</details>

## Step 5: Verify

- <https://github.com/firsttris/fernsicht/settings/actions/runners> should show the runner as
  **Idle**.
- Under <https://github.com/firsttris/fernsicht/actions/workflows/gpu.yml>, click **Run workflow**.
  The job `GPU · amd` or `GPU · nvidia` runs on your machine, with the `gpu-check.sh` table in its
  summary.

On the machine itself:

```sh
systemctl --user status fernsicht-runner-amd
journalctl --user -u fernsicht-runner-amd -f
```

### Which machines the workflow uses

By default only the AMD runner gets jobs. To use the NVIDIA machine too, create the repository
variable `GPU_RUNNERS` with the value `["amd","nvidia"]` under *Settings → Secrets and variables →
Actions → Variables*.

## When the GPU jobs run

[`gpu.yml`](https://github.com/firsttris/fernsicht/blob/main/.github/workflows/gpu.yml) runs

- on pushes to `main` that change GPU code (`scripts/ci-changes.sh` decides): the GPU crates, the
  host's encoder and the client's decoder, the GPU tests, `Cargo.lock`, `dev/` or this workflow;
- every night (this catches Mesa and driver updates from Bazzite);
- on demand (*Run workflow*).

It **never** runs on pull requests, not even on those from forks.

If a machine is off, its job waits in the queue. GitHub cancels it after 24 hours; you can also cancel
it in the Actions tab. The regular CI runs independently.

## Measurements by hand

Start these under *Actions*, choosing the runner:

- **Measure** (`measure.yml`, `commit-lead`): how long before the vblank a compositor's new picture
  shows on the primary plane. Something must move on that machine's screen. The NVIDIA driver has no
  vblank wait, so this needs AMD.
- **GPU stress** (`gpu-stress.yml`): the Vulkan renderer tests many times over, to catch rare crashes.

## Security

The repo is public, and a self-hosted runner executes its code on your machine.

- **Who can start code:** only people who may push to `main`, that is, you. Pull requests do not
  trigger the workflow, and it also checks the repo and the event.
- **What the code sees:** the container is rootless, its root is your user on the host, and no host
  directory is mounted: only the GPU and the volumes `fernsicht-runner-*`.
- **What you should also configure:** under *Settings → Actions → General*, for "Fork pull request
  workflows from outside collaborators", choose **"Require approval for all external contributors"**.
- **Known trade-off:** SELinux labels are disabled for the container (`label=disable`), otherwise
  SELinux blocks GPU access (NVIDIA's documented setting for CDI devices).

## Operation

| Task | Command |
|---|---|
| Rebuild after a Bazzite update | `dev/runner/setup-runner.sh --gpu amd` (does not register again; see the pinned Mesa below) |
| Pause | `systemctl --user stop fernsicht-runner-amd` |
| Remove | `dev/runner/setup-runner.sh --gpu amd --remove`, then delete the runner on GitHub |
| Clear the build cache | `podman volume rm fernsicht-runner-cache` (stop the service first) |

The build cache (`/cache` in the container: Cargo registry and `target/`) makes later runs fast.

## Known limitations

- **KMS capture needs `CAP_SYS_ADMIN` on the host**, which the runner and a normal Distrobox do not
  have. Try it on the host (`sudo setcap cap_sys_admin+p target/release/fernsicht-host-agent`) or in a
  rootful box ([KMS capture](kms-capture.md)). Encode, decode and Vulkan work in the runner.
- **Real glass-to-glass latency** needs a person with a phone's slow-motion camera
  ([latency baseline](latency-baseline.md)). The runner measures the stages, not the screen.

## Troubleshooting

**"No access to /dev/dri/renderD128" (AMD).** On Fedora Atomic (Bazzite), system groups live in
`/usr/lib/group`, where `usermod` cannot change them. Add yourself to `render` like this, then log in
again:

```sh
ls -l /dev/dri/renderD128                       # show group and permissions
grep -E '^render:' /usr/lib/group | sudo tee -a /etc/group
sudo usermod -aG render "$USER"
```

**`vaapi-h264-encode` FAIL, but the GPU is there.** The image uses the Mesa VA driver without H.264.
`rpm -q mesa-va-drivers-freeworld` must show it installed; rebuild the image with `dev/setup.sh` or
`setup-runner.sh`.

**The GPU resets during a VAAPI test (AMD).** Mesa 26.2 with Linux 7.3 hangs the video encoder
when an encoder is made anew at a size used before ("Failed to map output buffers", then `vcn_unified` ring timeouts and a GPU reset in `journalctl -k`).
The runner image therefore pins Mesa (`MESA_VERSION` in `dev/runner/Containerfile`, 26.0.3 from
Fedora 44), and the affected test skips itself on that combination.

Before moving the runner to a newer Mesa, take the `known_encoder_hang` check
(`crates/codec/src/vaapi.rs`) out of the test and run it once by hand, **only when nothing else on the
desktop needs the GPU**:

```sh
cargo test -p fernsicht-codec --features vaapi --test vaapi a_new_stream_size
```

**`nvidia-smi` fails in the container.** Usually the CDI specification is out of date after a driver
update: `sudo nvidia-ctk cdi generate --output=/etc/cdi/nvidia.yaml`, then
`systemctl --user restart fernsicht-runner-nvidia`.

**Runner shows "Offline" on GitHub.** Check `systemctl --user status fernsicht-runner-<gpu>` and
`loginctl show-user "$USER" | grep Linger` (must be `Linger=yes`).

**Token expired.** Get a new token (step 3) and run the script again. If the runner is not registered
yet, it asks for the token.

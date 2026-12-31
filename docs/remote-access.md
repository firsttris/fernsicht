---
description: >-
  Reach your Fernsicht host from outside your home network today: Tailscale, Cloudflare WARP or port forwarding.
---

# Remote access

Reach your computer from anywhere through a VPN that makes your devices look like one network;
Tailscale is the easiest. Fernsicht has no NAT traversal of its own yet ([roadmap](next-steps.md)).

## Tailscale (recommended)

[Tailscale](https://tailscale.com) needs no server and no port forwarding. Devices connect
**directly** to each other (WireGuard), through relays only when that fails. Free for personal use
(3 users, 100 devices).

1. On the host (on Bazzite it is usually installed already):

   ```sh
   sudo systemctl enable --now tailscaled
   sudo tailscale up        # prints a link to sign in
   ```

2. On your other devices, install the Tailscale app and sign in with the same account.

Then, with Fernsicht:

- **The app:** nothing to set up. A paired device learns the host's Tailscale address in its next
  session. Away from home, also after a session breaks off, it connects there; the device list says
  “Über Tailscale” (over Tailscale).
- **A device that never connected at home** since the host got Tailscale: pair it with the host's
  Tailscale name or address (`zentrale` or `100.x.y.z`).
- **The web viewer:** the app shows the address and a QR code under “Einstellungen” → “Dieser Rechner”
  (settings, this computer) → “Im Browser öffnen” (open in a browser); choose “Unterwegs” (away). The
  PIN is not in the code; “Gerät koppeln” (pair device) shows it.
- **HTTPS without a warning:** switch on “HTTPS Certificates” under
  [DNS in the Tailscale admin console](https://login.tailscale.com/admin/dns), once
  ([HTTPS](web-viewer.md#https)). The host's name is then in public certificate logs.

The host asks its local Tailscale (`/run/tailscale/tailscaled.sock`) every 30 s; `--no-tailscale`
turns that off.

> [!NOTE]
> This was tested against a stand-in for Tailscale, not in a real tailnet yet.

## Cloudflare

A normal **Cloudflare Tunnel** with a public hostname (`fernsicht.example.com`) does not work: it
forwards no UDP to port 47800, so the app cannot connect, and the web viewer gets its page but no
picture.

**Cloudflare Zero Trust with WARP** does work, as a VPN:

1. `cloudflared` on the host shares the home network (e.g. `192.168.178.0/24`).
2. The **WARP client** runs on the laptop or phone.
3. Connect to the host's LAN address. Discovery does not pass; paired hosts are asked directly.

It needs a Cloudflare account, not a domain of your own, and is free for up to 50 users.

| | Tailscale | Cloudflare WARP + Tunnel |
|---|---|---|
| UDP (app, web viewer) | ✅ | ✅ |
| Path of the data | mostly direct | always through Cloudflare |
| Extra latency | ≈ 0–5 ms (direct) | ≈ 10–40 ms |
| Setup | an app on each device, sign in | `cloudflared` + Zero Trust rules + WARP client |

Take Cloudflare if you use it anyway or a network blocks direct connections (some company Wi-Fi).
The overlay's glass-to-glass and loss figures show the difference (10–16 ms in the LAN).

## Port forwarding

Forward UDP 47800 on the router to the host and pair the app with your public address (or a DynDNS
name). That should work for the app but has not been tested; it is not enough for the web viewer.

> [!WARNING]
> This opens the host to the internet. Only paired devices get in and the connection is encrypted,
> but a VPN is the safer choice.

## What is missing for the internet

- **Discovery** is a broadcast and stays in the local network.
- **NAT:** there is no rendezvous server to get through the routers (hole punching), as Parsec or
  Moonlight with Sunshine do.
- **Web viewer:** WebRTC needs a direct route to the host (LAN or VPN). Over plain `http://` its page
  and the PIN travel in clear; [`https://`](web-viewer.md#https) works on the same port.

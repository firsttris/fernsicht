---
description: >-
  How Fernsicht pairs devices with SPAKE2, encrypts sessions with Noise IK and protects the web viewer.
---

# Security

Only devices you paired, and browsers you let in with a PIN, can connect. What they exchange is
encrypted and authenticated. The code is in the `secure` crate.

> [!WARNING]
> Use a VPN for remote access ([remote access](remote-access.md)). The web viewer over plain `http://`
> is only for your own LAN, see [the web viewer](#the-web-viewer).

## Keys

Every device creates a long-term key pair (X25519) on first start and keeps it in its state directory
(`~/.config/fernsicht`; `/var/lib/fernsicht` for the host service). It is shown as a fingerprint of the
public key (e.g. `3f2a-…`). Each side keeps the list of devices it is paired with.

## Pairing with a PIN

You pair two devices once. The host shows a 6-digit PIN for 5 minutes (“Gerät koppeln” in the app, or
`fernsicht-host-agent pair`), and you enter it on the client.

- Someone who records the exchange cannot test PINs against it offline; an active attacker gets one
  guess per attempt.
- Each address gets **3 attempts** per pairing window, all together 10; then the host closes pairing.
  One machine cannot close pairing for the others: a message that cannot be a pairing message costs no
  attempt, and a guess needs a full exchange, which a forged address cannot complete.

<details>
<summary>How the exchange works</summary>

```text
client                               host (pairing open, PIN shown)
  1  spake A, name           ─────►
                             ◄─────  2  spake B, seal(host key, name)
  3  seal(client key)        ─────►     host stores the client
                             ◄─────  4  seal("ok")
  client stores the host
```

Both sides run **SPAKE2** with the PIN and get the same key only if the PIN matched. With it they swap
their long-term public keys and names, sealed with ChaCha20-Poly1305 and bound to the SPAKE2 messages.

</details>

## Sessions: Noise IK

Each connection starts with a **Noise IK** handshake (`Noise_IK_25519_ChaChaPoly_BLAKE2s`, the pattern
WireGuard uses), in one round trip:

- The host checks the client's key, sent encrypted, against its paired list before answering. Unknown
  clients get a Reject.
- Both sides get fresh keys (forward secrecy), and both messages' payloads are encrypted.
- A replayed handshake (not newer than the last one accepted from that device) is refused, also after
  a restart. Pairing a device again resets this.
- The host sends nothing until the client's first sealed packet proves it holds the keys, so a
  replayed handshake from a forged address cannot point a video stream at someone.

## Sealed packets

After the handshake every packet is sealed with ChaCha20-Poly1305 and an explicit 64-bit counter. A
**replay window** of 2,048 packets accepts each counter once, tolerates reordering and rejects anything
older, as WireGuard and IPsec do. Packets that fail to open are dropped silently.

The client believes only what proves to come from the host: a handshake answer that does not verify is
ignored, a rejection counts only while it asks for a session, and only packets that open keep a session
alive.

## The host

### What runs as root

The host service runs as root: KMS capture needs `CAP_SYS_ADMIN`, input needs `/dev/uinput` (and
`/dev/uhid` for DualSense pads). Its unit (`packaging/fernsicht-host-agent.service`):

- keeps only `CAP_SYS_ADMIN`, `CAP_DAC_OVERRIDE`, `CAP_DAC_READ_SEARCH`, `CAP_SYS_NICE`,
  `CAP_NET_ADMIN`, `CAP_SETUID` and `CAP_SETGID`;
- mounts the system read-only, except its state and runtime directories and `/home` (for files sent to
  the user);
- forbids loading kernel modules, new privileges, namespaces and set-uid files.

A small privileged helper for capture only is a possible [next step](next-steps.md).

Pairing and unpairing go through a local control socket (`/run/fernsicht/control.sock`). It answers
only root, the service's own user and the user of the active session on the machine's seat (as logind
reports it): another local or SSH user cannot open pairing. That user's sound and monitor layout are
the ones streamed.

### What a session can reach

These need a session that may control the desktop (input on); a view-only session gets none of them.

- **Clipboard:** the desktop user's (through Wayland data control), inside the session's encryption,
  for a browser inside WebRTC's. A page reads the browser's clipboard only when the user pastes or asks
  for it. `--no-clipboard` turns it off.
- **Microphone:** the client's is heard on the host only while the user at the client has it switched on
  (off at first). The host has no way to ask for it. `--no-microphone` on the host refuses it.
- **Files:** `--no-files` on either side turns them off.

A paired host can put files on the client without asking, as a paired device can on the host. For both:

- Every part of a name is stripped of control and direction characters and leading dots; the folders a
  file comes in only go down from the download folder and are never links.
- Nothing existing is replaced (“a (1).pdf”), and a file cut off is deleted.
- Files are for the user alone (`0600`), never opened or executable.
- The root service writes them with the desktop user's file-system user and group (`setfsuid`), so a
  link in the user's folder leads nowhere they could not write themselves.
- To send, the host reads a file with the rights of whoever asked on the control socket.

### Watch only, unpair, disconnect

- **Watch only:** set it in the app's settings or with `fernsicht-host-agent access <name> watch`. The
  device gets picture and sound and may switch the monitor, and cannot end another device's session.
  The host enforces it: no input device, clipboard or files exist for such a session.
- A change of rights ends the device's running session; the next one has the new rights.
- Watch only holds for paired devices and remembered browsers. Someone who enters a PIN the host shows
  (a browser with the PIN, a device pairing again) gets full rights.
- `fernsicht-host-agent unpair <name>` or the app forgets a device: its session ends at once, it is
  turned away from then on, and the app says why.
- `fernsicht-host-agent disconnect` ends the running session, whoever it is.

## The web viewer

Picture, sound and input travel over WebRTC, encrypted with DTLS-SRTP.

> [!WARNING]
> Over `http://` the page and the PIN travel in clear. That is acceptable in your own LAN, not over the
> internet.

Over [`https://`](web-viewer.md#https) (the same port) they are encrypted, but nobody vouches for the
certificate the host signs itself: someone in your network could answer with one of their own the first
time. Compare the fingerprint once, or give the host a certificate the browser trusts. The host's own
key lies in its state directory (`web-cert.pem`, mode 0600).

### The PIN

A browser is not paired like a device. The PIN opens one session, once, within 5 minutes, with the same
attempt limit as pairing.

- It is used up when that session starts (a session in the way costs an attempt, not the PIN).
- Using it in a browser closes pairing for devices, and refuses a device pairing that began with it.
  Someone who reads the PIN off the network therefore cannot pair a device with it.
- Only an attacker who can intercept and hold back the browser's request could use it first, which
  HTTPS for the viewer would close ([next steps](next-steps.md)).

The QR code in the app holds the viewer's address, never the PIN.

### Remembering a browser

It is your choice on the PIN page, off by default.

> [!WARNING]
> The secret lies in that browser's storage, so whoever can use the browser can use the host. If the
> page comes over plain HTTP, someone who can *change* traffic in your LAN (not just listen) could serve
> a page that takes the secret, which then works until you remove the browser. Don't remember browsers
> in networks you don't trust.

The host lists remembered browsers with the paired devices; forgetting one ends its session and its
access.

<details>
<summary>How the secret is used</summary>

The host makes a random 256-bit secret and sends it inside the WebRTC session, so listening on the
network does not reveal it. The browser then proves it has it: an HMAC-SHA256 over a challenge of the
host (good for one minute and one use), the request and its WebRTC offer, which names the certificate
the session is encrypted for. A recorded request is worth nothing. The host keeps the secrets in
`browsers.json` in its state directory (mode 0600).

</details>

### The web server

- **Tailscale:** the host's name and address there go to paired devices (inside the encrypted session)
  and to the desktop's user. With “HTTPS Certificates” on in the tailnet, the host requests a
  certificate, and the name then is in public certificate logs.
- **Only this machine's names:** the API answers requests for its IP address, its bare name, its name
  in a home-network domain (`.local`, `.fritz.box`, `.lan` and the like, or one `/etc/resolv.conf`
  searches) or its Tailscale name. DNS rebinding is refused, also with a name that begins with the
  host's.
- **Only its own page:** `/api/connect` takes only JSON from the page's origin, so another website
  cannot spend the PIN attempts. Every answer carries a content security policy (own scripts only),
  forbids framing and sniffing.
- **Bounded:** one request per connection, head at most 8 KiB and 32 headers, body at most 64 KiB, 10 s
  to send it, 90 s for the whole connection, 32 connections and 8 per address.

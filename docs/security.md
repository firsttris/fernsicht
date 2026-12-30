---
description: >-
  How Fernsicht pairs devices with SPAKE2, encrypts sessions with Noise IK and protects the web viewer.
---

# Security

Only devices you paired can connect, and everything they exchange is encrypted and authenticated. The
code is in the `secure` crate.

## Keys

Every device has a long-term key pair (X25519), created on first start and kept in its state
directory (`~/.config/fernsicht`, for the host service `/var/lib/fernsicht`). Devices are shown by a
fingerprint of their public key (e.g. `3f2a-…`). Each side keeps the list of devices it is paired
with.

## Pairing with a PIN

Pairing happens once per pair of devices:

```text
client                               host (pairing open, PIN shown)
  1  spake A, name           ─────►
                             ◄─────  2  spake B, seal(host key, name)
  3  seal(client key)        ─────►     host stores the client
                             ◄─────  4  seal("ok")
  client stores the host
```

- The host shows a 6-digit PIN for 5 minutes (`fernsicht-host-agent pair` or “Gerät koppeln” in the
  app).
- Both sides run **SPAKE2** with the PIN and get the same key only if the PIN matched. Someone who
  records the exchange learns nothing to test PINs against offline; an active attacker gets one guess
  per attempt.
- With that key they swap their long-term public keys and names, sealed with ChaCha20-Poly1305 and
  bound to the SPAKE2 messages.
- Each address gets **3 attempts** per pairing window, all together 10; then the host closes
  pairing. A message that cannot be a pairing message costs no attempt. One machine therefore
  cannot close pairing for the others, and guessing needs a full exchange per try, which a forged
  address cannot complete.

## Sessions: Noise IK

Each connection starts with a **Noise IK** handshake (`Noise_IK_25519_ChaChaPoly_BLAKE2s`, the
pattern WireGuard uses):

- The client knows the host's key from pairing and sends its own key encrypted in the first message,
  so the host checks it against its paired list before answering. Unknown clients get a Reject.
- One round trip; both sides end up with fresh keys (forward secrecy). The payloads of both messages
  are encrypted too: the Hello with the client's wall clock and the HelloAck. A handshake not newer
  than the last one accepted from that device is a replay and is refused; the times are kept with
  the paired list, so a restart does not forget them (pairing a device again resets its time).
- The host sends nothing to a new session until the client's first sealed packet proves it holds the
  keys. A handshake replayed from a forged address therefore cannot point a video stream at someone.

## Sealed packets

The client believes only what proves to come from the host: a handshake answer that does not
verify is ignored (the real one can still come), a rejection counts only while it asks for a
session, and only sealed packets that open keep a session alive.

After the handshake every packet travels as a Sealed packet: ChaCha20-Poly1305 with an explicit 64-bit
counter (UDP loses and reorders, so the nonce cannot be implicit). A **replay window** of 2,048 packets
accepts each counter once, tolerates reordering within the window and rejects anything older, as
WireGuard and IPsec do. Packets that fail to open are dropped silently.

## The host

- The host service runs as root, because KMS capture needs `CAP_SYS_ADMIN` and input injection needs
  `/dev/uinput` (and `/dev/uhid` for DualSense pads). Its unit keeps only the capabilities it uses (`CAP_SYS_ADMIN`, `CAP_DAC_OVERRIDE`,
  `CAP_DAC_READ_SEARCH`, `CAP_SYS_NICE`, `CAP_NET_ADMIN`, `CAP_SETUID`, `CAP_SETGID`), mounts the system read-only except its
  state and runtime directories and `/home` (for files sent to the user), and forbids loading kernel modules, new privileges, namespaces and
  set-uid files (`packaging/fernsicht-host-agent.service`). A small privileged helper for capture only
  is a possible next step ([next steps](next-steps.md)).
- The control socket (`/run/fernsicht/control.sock`) is local only; pairing and unpairing go through
  it. It answers root, the service's own user and the user of the active session on the machine's
  seat, as logind reports it (`sd_seat_get_active`): another local or SSH user cannot open pairing.
  The same user's sound and monitor layout are the ones streamed.
- The clipboard is that user's too: the host reaches it through their compositor's socket (Wayland
  data control). Only a session that may control the desktop (input on) shares it; a view-only
  session never does, and `--no-clipboard` turns it off. It travels inside the session's sealed
  packets, to a browser inside WebRTC's encryption. A page reads the browser's clipboard only when the
  user pastes or asks for it.
- **The microphone** of a client is heard on the host only from a session that may control the desktop,
  and only while the user at the client has it switched on (off at first). The host has no way to ask
  for it. `--no-microphone` on the host refuses it.
- **Files** are taken only from a session that may control the desktop. Of the name only the last part
  counts, without control or direction characters and leading dots; nothing that exists is replaced
  (“a (1).pdf”), and a file cut off is deleted. The root service writes them as the desktop's user: the
  writing thread takes on their file-system user and group (`setfsuid`) and with that loses root's way
  around permissions, so a link in the user's folder leads nowhere they could not write themselves; the folders of a file that
  comes in one are never links. The
  other way, the host reads a file as whoever asked for it on the control socket, and the client writes
  it to its own user's download folder. A paired host can thus put files there without a question, as
  a paired device can on the host; they are for the user alone (`0600`) and never opened or executable. `--no-files`
  on either side turns it off.
- **A device can be allowed to only watch** (the app's settings, or `fernsicht-host-agent access <name> watch`).
  It gets picture and sound and may switch the monitor. The host enforces it: such a session has no input
  device, no clipboard and sends no files, so whatever the client sends goes nowhere. It cannot end another device's session
  either. The change ends a session the device has running, and the next one starts with the new rights. This
  holds for paired devices and remembered browsers; someone who enters a PIN the host shows (a browser with
  the PIN, a device pairing again) gets full rights.
- `fernsicht-host-agent unpair <name>` or the app forgets a device; a session it has running ends at
  once, it is turned away from then on, and the app says why. `fernsicht-host-agent disconnect` ends
  the running session, whoever it is.

## The web viewer

- A browser is not paired like a device: the PIN opens one session, once, within 5 minutes, with the same attempt
  limit as pairing. It is used up when that session starts: a session in the way costs an attempt, not
  the PIN. Using it in a browser closes pairing for devices, and a device pairing that
  began with that PIN is refused (it must finish in the pairing window it began in). Someone who
  reads the PIN off the network therefore cannot pair a device with it; only an attacker who can
  intercept and hold back the browser's request could use it first, which HTTPS for the viewer
  would close ([next steps](next-steps.md)).
- Picture, sound and input then travel over WebRTC, which encrypts with DTLS-SRTP.
- **Remembering a browser** is the user's choice on the PIN page, off by default. The host makes a random
  256-bit secret and sends it inside that WebRTC session, so listening on the network does not reveal
  it. From then on the browser proves it has the secret: an HMAC-SHA256 over a challenge of the host (good
  for one minute and one use), the request and its WebRTC offer, which names the certificate the
  session is encrypted for. A recorded request is worth nothing. The host keeps the secrets in
  `browsers.json` in its state directory (mode 0600), lists the browsers with the paired devices, and
  forgetting one ends its session and its access.
- What remembering costs: the secret lies in that browser's storage, so whoever can use the browser can
  use the host. And if the page itself comes over plain HTTP, someone who can *change* traffic in your
  LAN (not just listen) could serve a page that takes the secret, which then works until you remove the
  browser. Don't remember browsers in networks you don't trust.
- With Tailscale on the host, its name and address there go to paired devices, inside the encrypted
  session, and to the desktop's user. With “HTTPS Certificates” on in the tailnet, the host asks the
  local Tailscale for a certificate; the name then is in public certificate logs.
- The QR code in the app holds the viewer's address, never the PIN.
- The API answers only requests addressed to this machine: its IP address, its name alone, its name in
  a domain of the home network (`.local`, `.fritz.box`, `.lan` and the like, or one the host's
  `/etc/resolv.conf` searches), or its Tailscale name. A page elsewhere whose name was pointed at the
  host (DNS rebinding) is refused, also when it begins with the host's name. `/api/connect` takes only
  JSON from the page's own origin (another website cannot spend the PIN attempts). Every answer
  carries a content security policy (the page's own scripts only), no framing, no sniffing.
- The host's small web server takes one request per connection with everything bounded: a request
  head of at most 8 KiB and 32 headers, a body of at most 64 KiB, 10 s to send it, 90 s for the
  whole connection, 32 connections at once and 8 from one address. A slow or oversized request cannot tie up the root service.
- **Over `http://` the page and the PIN travel in clear.** That is acceptable in your own LAN, not over the
  internet. Over [`https://`](web-viewer.md#https) (the same port) they are encrypted, but with the certificate
  the host signs itself nobody vouches for it: someone in your network could answer with one of their own the
  first time. Compare the fingerprint once, or give the host a certificate the browser trusts. The host's own key lies
  in its state directory (`web-cert.pem`, mode 0600). Use a VPN for remote access ([remote access](remote-access.md)).

---
title: Remote-Desktop und Game-Streaming für Linux mit wenig Latenz
description: >-
  Fernsicht streamt einen Linux-Desktop oder ein Spiel in rund 10 ms auf einen anderen Rechner oder
  in jeden Browser: KMS-Capture, Hardware-Encoding (AV1, HEVC, H.264), einmal mit PIN koppeln.
  Selbst gehostet, Ende-zu-Ende-verschlüsselt, in Rust geschrieben.
hide:
  - navigation
  - toc
---

<!-- Die deutsche Fassung von ../index.md: gleiche Anker, gleiche Bilder. Seiten, die es nur auf
     Englisch gibt, sind mit ../ verlinkt. -->

<div class="showcase-hero" markdown>

<p class="showcase-kicker">Remote-Desktop und Game-Streaming, selbst gehostet</p>

# Dein Linux-Desktop, überall im Haus, in rund 10 ms. { #your-linux-desktop-anywhere-in-the-house-in-about-10-ms }

<p class="showcase-claim">Die Latenz von Sunshine/Moonlight oder Parsec, der Komfort von TeamViewer:
einmal mit einer PIN koppeln, dann klicken und spielen. AMD, Intel und NVIDIA, Wayland und X11,
AV1, HEVC und H.264 in Hardware.</p>

[Loslegen](../installation.md){ .md-button .md-button--primary } [Quellcode auf GitHub](https://github.com/firsttris/fernsicht){ .md-button }

<p class="showcase-hinweis" markdown>Kein Konto, keine Cloud, Open Source. [Alle Seiten auf einen Blick](overview.md). Die ausführliche Doku gibt es auf Englisch.</p>

</div>

<div class="showcase-shot showcase-shot--hero" markdown>
![Eine Fernsicht-Sitzung: der entfernte Desktop mit der Leiste oben und der Latenzanzeige mit 14 ms von Glas zu Glas, aufgeteilt in Aufnahme, Kodieren, Netz, Dekodieren und Anzeige](../screenshot-session.png){ width="2160" height="1350" }
</div>

<div class="showcase-feature" markdown>
<div markdown>
<span class="showcase-kicker">Geräte</span>

## Finden, koppeln, klicken { #find-it-pair-it-click }

Die App listet die Rechner in deinem Netzwerk mit System, Grafikkarte und bestem Codec. Einmal mit
einer 6-stelligen PIN koppeln, dann startet **Desktop** oder **Gaming** die Sitzung. Auf dem Rechner,
den du steuern willst, gibt ein Klick ihn als Systemdienst frei.

[Die App](../app.md)
</div>
<div class="showcase-shot" markdown>
![Fernsicht-App: Geräte im Netzwerk mit System, Grafikkarte und Codec, Online-Status und den Knöpfen Desktop und Gaming](../screenshot-devices.png){ width="2160" height="1350" loading="lazy" }
</div>
</div>

<div class="showcase-feature showcase-feature--flip" markdown>
<div markdown>
<span class="showcase-kicker">Einstellungen</span>

## Der beste Codec, den beide Seiten können { #the-best-codec-both-sides-can-do }

Jede Sitzung nimmt AV1, sonst HEVC, sonst H.264 – was beide Rechner in Hardware können. Auflösung,
30 bis 144 fps und eine Bitraten-Obergrenze, die der Host selbst senkt, wenn das Netz nicht
mitkommt.

[Einstellungen](../app.md#settings)
</div>
<div class="showcase-shot" markdown>
![Fernsicht-Einstellungen: Auflösung, Bildrate, Bitrate und Videoformat (Automatisch, AV1, HEVC, H.264)](../screenshot-settings.png){ width="2160" height="1350" loading="lazy" }
</div>
</div>

<div class="showcase-feature" markdown>
<div markdown>
<span class="showcase-kicker">Web-Viewer</span>

## Jeder Browser, nichts zu installieren { #any-browser-nothing-to-install }

Der Host liefert den Viewer selbst aus: Öffne seine Adresse in Chrome, Edge, Firefox oder Safari im
LAN, gib einmal die Kopplungs-PIN ein, und das Bild kommt per WebRTC in AV1 oder H.264.

[Web-Viewer](../web-viewer.md)
</div>
<div class="showcase-shot" markdown>
![Der Web-Viewer im Browser: Verbinden mit der Kopplungs-PIN](../screenshot-viewer-connect.png){ width="2160" height="1350" loading="lazy" }
</div>
</div>

<div class="showcase-feature showcase-feature--flip" markdown>
<div markdown>
<span class="showcase-kicker">Handy und Tablet</span>

## Der Desktop auf dem Sofa { #the-desktop-on-the-sofa }

Auf dem Handy bringt der Viewer Gesten, einen Touchpad-Modus, Zoom mit zwei Fingern und die
Bildschirmtastatur mit. Die Leiste und die Latenzanzeige kommen mit.

[Handy und Tablet](../web-viewer.md#phones-and-tablets)
</div>
<div class="showcase-shot showcase-shot--ganz" markdown>
![Der Web-Viewer auf einem Handy im Querformat: der entfernte Desktop mit Leiste und Latenzanzeige](../screenshot-viewer-phone-landscape.png){ width="2265" height="945" loading="lazy" }
</div>
</div>

<div class="showcase-center" markdown>

<span class="showcase-kicker">Desktop und Gaming</span>

## Eine App für beides { #one-app-for-both }

</div>

<div class="showcase-cards showcase-cards--sechs" markdown>
<div markdown>
**Remote-Desktop**

Maus und Tastatur zuverlässig über UDP, mehrere Monitore, Systemtasten, gemeinsame Zwischenablage und Dateien per Drag-and-drop.
[Die App](../app.md)
</div>
<div markdown>
**Game-Streaming**

Eingefangener Zeiger, bis zu vier Controller als Xbox-360- oder DualSense-Pads, 60 bis 144 fps.
[Gamepads](../app.md#gamepads)
</div>
<div markdown>
**Ton**

Was der Host abspielt, als Opus mit 5-ms-Frames und 15 ms Jitter-Puffer.
[Videopfad](../video.md)
</div>
<div markdown>
**Schlechte Netze**

Vorwärtsfehlerkorrektur nach dem gemessenen Verlust; 1 % Verlust kostet kein Bild.
[Protokoll](../protocol.md)
</div>
<div markdown>
**Latenzanzeige**

Aufnahme, Kodieren, Netz, Dekodieren und Anzeige live, jeweils in Millisekunden.
[Latenzanzeige](../app.md#latency-overlay)
</div>
<div markdown>
**Host als Dienst**

Ein systemd-Dienst mit dem passenden Encoder für die Grafikkarte, Grafikkarte während Sitzungen hochgetaktet.
[Installation](../installation.md)
</div>
</div>

<div class="showcase-center" markdown>

## Und warum Fernsicht? { #and-why-fernsicht }

<p class="showcase-claim">Schnell wie ein Game-Streamer, einfach wie ein Remote-Desktop-Programm, gemacht für Linux.</p>

</div>

<div class="showcase-cards showcase-cards--sechs" markdown>
<div markdown>
**Für Linux gemacht**

KMS-Capture unter KDE, GNOME, Hyprland, gamescope und am Anmeldebildschirm, ohne Portal-Dialog.
[KMS-Capture](../kms-capture.md)
</div>
<div markdown>
**AMD, Intel, NVIDIA**

VAAPI bei AMD und Intel, NVENC und NVDEC bei NVIDIA, Vulkan Video, wo es hilft.
</div>
<div markdown>
**Ende-zu-Ende-verschlüsselt**

Kopplung mit SPAKE2, Noise IK je Sitzung, jedes Paket versiegelt. [Sicherheit](../security.md)
</div>
<div markdown>
**Kein Konto, keine Cloud**

Geräte koppeln sich direkt; übers Internet durch ein VPN. [Zugriff von außen](../remote-access.md)
</div>
<div markdown>
**Auf echten GPUs getestet**

Jede Nacht auf eigenen GPU-Runnern, dazu CI bei jedem Push. [Stand](../status.md)
</div>
<div markdown>
**Open Source**

AGPL-3.0; Issues und Pull Requests sind willkommen. [Entwicklung](../development.md)
</div>
</div>

<div class="showcase-hero" markdown>

## Dein Desktop. <span class="showcase-akzent">Wo immer du sitzt.</span> { #your-desktop-wherever-you-sit }

<p class="showcase-claim">Lade das AppImage aus dem <a href="https://github.com/firsttris/fernsicht/releases/latest">neuesten Release</a> und starte es auf beiden Rechnern, oder richte nur den Host per SSH auf einem Server ein:</p>

```sh
curl -fsSL https://github.com/firsttris/fernsicht/releases/latest/download/install.sh | sudo sh
```

[Installieren](../installation.md){ .md-button .md-button--primary } [Quellcode auf GitHub](https://github.com/firsttris/fernsicht){ .md-button }

</div>

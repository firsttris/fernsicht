---
title: Übersicht
description: >-
  Alle Seiten der Fernsicht-Doku auf einen Blick: installieren, verbinden, verstehen und mitentwickeln.
---

# Übersicht { #overview }

Fernsicht ist Remote-Desktop und Game-Streaming für Linux, selbst gehostet und in Rust geschrieben:
die Latenz von Sunshine/Moonlight oder Parsec mit dem Komfort von TeamViewer. Du findest den anderen
Rechner, koppelst einmal mit einer PIN, klickst und bist dort.

![Eine Fernsicht-Sitzung mit der Latenzanzeige](../screenshot-session.png)

Die [Startseite](index.md) zeigt es in Bildern, die Website mit Suche findest du unter
**https://firsttris.github.io/fernsicht/**. Die verlinkten Seiten gibt es auf Englisch.

## Loslegen { #getting-started }

| | |
|---|---|
| [Stand](../status.md) | was heute geht und was noch unerprobt ist |
| [Installation](../installation.md) | AppImage, Windows, Server, aus dem Quelltext, deinstallieren |
| [Zugriff von außen](../remote-access.md) | von unterwegs auf deinen Rechner: Tailscale und andere |

## Benutzen { #using-it }

| | |
|---|---|
| [Die App](../app.md) | Geräte, Koppeln, Sitzungen, Tasten, Einstellungen |
| [Web-Viewer](../web-viewer.md) | aus jedem Browser verbinden, auch vom Handy oder Tablet |
| [Kommandozeile](../command-line.md) | alle Optionen von Host und Client |
| [KMS-Capture](../kms-capture.md) | wie der Host den Bildschirm liest, Fehlersuche, Grenzen |

## Unter der Haube { #under-the-hood }

| | |
|---|---|
| [Architektur](../architecture.md) | der Weg von Bildschirm zu Bildschirm |
| [Module](../modules.md) | Crates, Apps und Web-Pakete |
| [Videopfad](../video.md) | Aufnahme, Encoder, Codecs, Decoder, Renderer |
| [Protokoll](../protocol.md) | UDP-Pakete, Fehlerkorrektur, Uhrenabgleich, Eingaben, Ton |
| [Sicherheit](../security.md) | Koppeln, Verschlüsselung und Zugriff |

## Performance und Pläne { #performance-and-plans }

| | |
|---|---|
| [Performance](../performance.md) | Messungen und was noch schneller werden kann |
| [Latenz-Vergleichsmessung](../latency-baseline.md) | so wird mit Sunshine/Moonlight verglichen |
| [Nächste Schritte](../next-steps.md) | was als Nächstes gebaut wird |
| [Code-Review](../code-review.md) | Befunde im Code und ihr Stand |

## Entwicklung { #development }

| | |
|---|---|
| [Entwicklung](../development.md) | Dev-Container, Bauen, Prüfungen, Releases |
| [Tests](../testing.md) | von Unit-Tests bis Fuzzing und echten GPUs |
| [GPU-Runner](../gpu-runner.md) | einen Rechner für die GPU-Tests einrichten |
| [Übergabenotizen](../handover.md) | wo die Arbeit steht |

## So funktioniert Fernsicht, in einer Minute { #how-fernsicht-works-in-one-minute }

- **Zwei Programme.** `fernsicht-host-agent` läuft auf dem Rechner, den du steuerst, meist als
  Systemdienst. `fernsicht-client` zeigt dessen Bildschirm. Die App ist das freundliche Gesicht des Clients.
- **Das Bild bleibt auf der Grafikkarte.** Der Host gibt, was der Monitor zeigt (KMS), direkt an den
  Hardware-Encoder (VAAPI bei AMD und Intel, NVENC bei NVIDIA). Auch der Client dekodiert in Hardware.
- **Eigenes Protokoll über UDP.** Fehlerkorrektur repariert Verluste, Eingaben werden wiederholt, bis
  sie ankommen. Ein Browser bekommt den Stream über WebRTC.
- **Nur gekoppelte Geräte.** Einmal mit einer 6-stelligen PIN koppeln; jede Sitzung ist verschlüsselt.
- **Durchgehend gemessen.** Eine Anzeige zeigt die Latenz jeder Stufe, von der Aufnahme bis zum Bild.

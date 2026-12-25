import { type PlainText, translator } from "@fernsicht/ui";

/** The English for the app's German texts. */
const ENGLISH = {
  // Navigation and this computer
  Geräte: "Devices",
  Einstellungen: "Settings",
  Hauptnavigation: "Main navigation",
  "Dieser Rechner": "This computer",
  Kopiert: "Copied",
  "ID und Code kopieren": "Copy ID and code",
  "Host aktiv": "Host running",
  "{n} Gerät gekoppelt": "{n} device paired",
  "{n} Geräte gekoppelt": "{n} devices paired",
  "verbunden mit {name}": "connected to {name}",
  "PIN für das neue Gerät": "PIN for the new device",
  "gilt noch {time}": "valid for {time}",
  "„{name}“ ist jetzt gekoppelt.": "“{name}” is paired now.",
  "Gerät koppeln": "Pair device",
  "Freigabe eingerichtet, der Host läuft aber nicht. Log: journalctl -u fernsicht-host-agent":
    "Sharing is set up, but the host is not running. Log: journalctl -u fernsicht-host-agent",
  "Damit andere Geräte auf diesen Rechner zugreifen können, ihn freigeben. Das fragt einmal nach dem Administrator-Passwort.":
    "Share this computer so that other devices can use it. This asks once for the administrator password.",
  "Kein Host aktiv. Damit andere Geräte auf diesen Rechner zugreifen können, den Host einrichten (docs/installation.md).":
    "No host running. Set the host up so that other devices can use this computer (docs/installation.md).",
  "Wird eingerichtet …": "Setting up …",
  "Diesen Rechner freigeben": "Share this computer",
  "Wird aktualisiert …": "Updating …",
  "Host aktualisieren auf {version}": "Update host to {version}",
  "Freigabe beenden?": "Stop sharing?",
  "Freigabe beenden": "Stop sharing",
  Nein: "No",
  Beenden: "Stop",

  // Devices
  "Rechner in deinem Netzwerk": "Computers in your network",
  "Deine Rechner und freigegebenen Geräte": "Your computers and shared devices",
  "Gerät hinzufügen": "Add device",
  "Pairing kommt mit dem Rendezvous-Server": "Pairing comes with the rendezvous server",
  Verbinden: "Connect",
  "Geräte durchsuchen": "Search devices",
  "Name oder Adresse suchen …": "Search name or address …",
  "ID oder Name suchen …": "Search ID or name …",
  Filter: "Filter",
  Alle: "All",
  Online: "Online",
  Offline: "Offline",
  "Suche Rechner im Netzwerk …": "Looking for computers in the network …",
  "Lade Geräte …": "Loading devices …",
  "Geräte konnten nicht geladen werden.": "The devices could not be loaded.",
  "Kein Fernsicht-Host im Netzwerk gefunden": "No Fernsicht host found in the network",
  "Fernsicht auf dem Rechner starten, den du steuern willst, und ihn freigeben.":
    "Start Fernsicht on the computer you want to control and share it.",
  "Dort unter „Dieser Rechner“ auf „Gerät koppeln“ klicken: Er zeigt eine PIN.":
    "There, click “Pair device” under “This computer”: it shows a PIN.",
  "Er erscheint dann hier. Hier auf „Koppeln“ klicken und die PIN eingeben.":
    "It then appears here. Click “Pair” here and enter the PIN.",
  "Erscheint er nicht, lässt vielleicht seine Firewall UDP-Port 47800 nicht durch.":
    "If it does not appear, its firewall may be blocking UDP port 47800.",
  "Per Adresse hinzufügen": "Add by address",
  "Mehr zu {name}": "More about {name}",
  System: "System",
  Grafik: "Graphics",
  Zugang: "Access",
  Gekoppelt: "Paired",
  "Keine Geräte gefunden.": "No devices found.",
  "Nicht gekoppelt": "Not paired",
  "Kopplung offen": "Pairing open",
  "In Benutzung": "In use",
  "Über Tailscale": "Over Tailscale",
  Koppeln: "Pair",
  "Kopple …": "Pairing …",
  "{name} ist offline": "{name} is offline",
  "{name} vergessen?": "Forget {name}?",
  Vergessen: "Forget",
  "Gerät vergessen": "Forget device",
  "Auf dem Host unter „Dieser Rechner“ auf „Gerät koppeln“ klicken (oder dort {command} ausführen) und die PIN hier eingeben.":
    "On the host, click “Pair device” under “This computer” (or run {command} there) and enter the PIN here.",
  Aufwecken: "Wake up",
  "Weckruf gesendet. Bis der Rechner da ist, kann es eine Minute dauern. Wake-on-LAN muss dort eingeschaltet sein.":
    "Asked it to wake up. It can take a minute until the computer is there. Wake-on-LAN has to be switched on in it.",
  Abbrechen: "Cancel",
  "Mit einem Rechner verbinden": "Connect to a computer",
  "Die ID steht auf dem Zielrechner unter „Dieser Rechner“.":
    "The ID is on the other computer under “This computer”.",

  // Session
  "{name} ist in Benutzung": "{name} is in use",
  Übernehmen: "Take over",
  "Erneut verbinden": "Connect again",
  "Zurück zu den Geräten": "Back to the devices",
  "Sitzung mit {name} beendet": "Session with {name} ended",
  "Verbindung zu „{name}“ unterbrochen.": "Connection to “{name}” lost.",
  "Die App versucht zwei Minuten lang, sie wiederherzustellen.":
    "The app tries for two minutes to get it back.",
  "Dateien und Ordner auf dieses oder das andere Fenster ziehen: Sie gehen in den Download-Ordner von „{name}“.":
    "Drag files and folders onto this window or the other: they go to the download folder of “{name}”.",
  "„{name}“ wird gesendet": "Sending “{name}”",
  "„{name}“ liegt auf „{host}“ im Download-Ordner.":
    "“{name}” is in the download folder of “{host}”.",
  "„{name}“ kommt von „{host}“": "Receiving “{name}” from “{host}”",
  "„{name}“ von „{host}“ liegt hier im Download-Ordner.":
    "“{name}” from “{host}” is in the download folder here.",
  "„{name}“ ist nicht angekommen.": "“{name}” did not arrive.",
  "„{name}“ wurde nicht gesendet.": "“{name}” was not sent.",
  "Das ist nicht lesbar oder leer.": "This cannot be read, or is empty.",
  "Die Datei wurde währenddessen kürzer.": "The file got shorter meanwhile.",
  "Der Host nimmt von diesem Gerät keine Dateien an.": "The host takes no files from this device.",
  "Der Host konnte sie nicht speichern. Ist dort jemand angemeldet und Platz frei?":
    "The host could not save it. Is somebody logged in there, and is there space?",
  "Der Host antwortet nicht darauf. Er braucht wohl eine neuere Version.":
    "The host does not answer to it. It probably needs a newer version.",
  "Die Verbindung war weg.": "The connection was gone.",
  "Das Bild von „{name}“ läuft in einem eigenen Fenster.":
    "The picture of “{name}” is in a window of its own.",
  "Dort gehen Maus und Tastatur an den Host, im Vollbild auch die Super-Taste und Alt+Tab. Strg+Alt+Umschalt+T öffnet dort die Leiste mit Ton, Latenz, Vollbild und Trennen, ebenso der Zeiger, wenn er oben in der Mitte kurz ruht. Strg+Alt+Entf und Co. gibt es hier oben unter „Tasten senden“.":
    "Mouse and keyboard go to the host there, in fullscreen also the Super key and Alt+Tab. Ctrl+Alt+Shift+T opens the toolbar there with sound, latency, fullscreen and disconnect, and so does the pointer when it rests at the middle of the upper edge. Ctrl+Alt+Del and the like are up here under “Send keys”.",

  // Settings
  "Gilt für die nächste Sitzung.": "Applies to the next session.",
  "Bild und Verbindung": "Picture and connection",
  App: "App",
  Design: "Theme",
  "Hell oder dunkel. Das Videofenster bleibt dunkel.":
    "Light or dark. The video window stays dark.",
  Hell: "Light",
  Dunkel: "Dark",
  Sprache: "Language",
  "Gilt auch für das Videofenster, dort ab der nächsten Sitzung.":
    "Also for the video window, there from the next session on.",
  "Wie das System": "As the system",
  "Wie der Host": "As the host",
  Automatisch: "Automatic",
  Auflösung: "Resolution",
  "„Wie der Host“ streamt den Bildschirm des Hosts in seiner eigenen Größe.":
    "“As the host” streams the host's screen in its own size.",
  Bildrate: "Frame rate",
  "Höher fühlt sich direkter an und braucht mehr Bitrate. „Automatisch“ nimmt, was dein Bildschirm zeigt, höchstens so viel wie der des Hosts.":
    "Higher feels more direct and needs more bitrate. “Automatic” takes what your monitor shows, at most what the host's does.",
  Bitrate: "Bitrate",
  "Bitrate in Mbit/s": "Bitrate in Mbit/s",
  "Obergrenze. Der Host senkt sie selbst, wenn das Netz nicht mitkommt (WLAN), und hebt sie danach wieder an.":
    "Upper limit. The host lowers it by itself when the network cannot keep up (Wi-Fi) and raises it again afterwards.",
  Videoformat: "Video format",
  "AV1 und HEVC zeigen bei gleicher Bitrate ein deutlich schärferes Bild als H.264, vor allem über WLAN. „Automatisch“ nimmt das Beste, das beide Rechner in Hardware können: AV1, sonst HEVC, sonst H.264.":
    "At the same bitrate AV1 and HEVC show a much sharper picture than H.264, above all over Wi-Fi. “Automatic” takes the best both computers do in hardware: AV1, else HEVC, else H.264.",
  "Nach Verlusten": "After losses",
  "Gehen über WLAN Pakete verloren, wartet das Bild normalerweise kurz auf ein frisches Vollbild und ist dann sofort scharf. „Flüssig“ lässt es weiterlaufen; verschmierte Stellen heilen in etwa einer halben Sekunde, und die Bitrate springt nicht. Wirkt bei Hosts mit NVIDIA-Grafik.":
    "When packets get lost over Wi-Fi, the picture normally waits a moment for a fresh full frame and is sharp again at once. “Smooth” lets it go on; smeared parts heal in about half a second, and the bitrate does not jump. Works with hosts that have NVIDIA graphics.",
  Scharf: "Sharp",
  Flüssig: "Smooth",
  Mikrofon: "Microphone",
  "Programme auf dem Host hören das Mikrofon dieses Rechners, von Beginn der Sitzung an. In der Leiste des Videofensters lässt es sich jederzeit an- und ausschalten.":
    "Programs on the host hear this computer's microphone from the start of the session. The toolbar of the video window switches it on and off at any time.",
  "Auf Standard zurücksetzen": "Reset to defaults",
  "Grafikkarte während Sitzungen hochtakten": "Raise the graphics card's clocks during sessions",
  "Zwischen zwei Bildern taktet die Grafikkarte herunter, und das nächste Bild braucht zum Kodieren länger. Während eine Sitzung läuft, hält der Host sie deshalb auf vollem Takt und stellt danach alles zurück. Kostet nur in Sitzungen mehr Strom. Gilt für AMD und Intel.":
    "Between two frames the graphics card clocks down, and the next frame takes longer to encode. While a session runs, the host therefore keeps it at full clocks and restores everything afterwards. Costs more power only during sessions. For AMD and Intel.",
  Hochtakten: "Raise clocks",
  "Im Browser öffnen": "Open in a browser",
  "Für Handy, Tablet oder einen Rechner ohne Fernsicht: mit der Kamera auf den Code zeigen oder die Adresse eintippen. Die PIN steckt nicht im Code, sie kommt von „Gerät koppeln“.":
    "For a phone, a tablet or a computer without Fernsicht: point the camera at the code or type the address. The PIN is not in the code; “Pair device” shows it.",
  "Zu Hause": "At home",
  Unterwegs: "Away",
  "QR-Code mit {url}": "QR code with {url}",
  "Adresse kopieren": "Copy the address",
  "Ein VPN zwischen deinen eigenen Geräten. Läuft es hier und auf dem anderen Gerät, verbindet sich Fernsicht auch von unterwegs: Gekoppelte Geräte merken sich die Adresse in der nächsten Sitzung von selbst.":
    "A VPN between your own devices. With it running here and on the other device, Fernsicht connects from anywhere: paired devices learn the address by themselves in their next session.",
  "Läuft auf diesem Rechner nicht.": "Not running on this computer.",
  "Der Browser öffnet diesen Rechner darüber mit HTTPS und ohne Warnung.":
    "Browsers open this computer through it with HTTPS and without a warning.",
  "Für HTTPS ohne Warnung im Browser in der Tailscale-Verwaltung unter „DNS“ die „HTTPS Certificates“ einschalten. Der Name dieses Rechners steht dann in öffentlichen Zertifikatslisten. Den Rest erledigt der Host.":
    "For HTTPS without a warning in the browser, switch on “HTTPS Certificates” under “DNS” in the Tailscale admin console. This computer's name is then in public certificate logs. The host does the rest.",
  "Gekoppelte Geräte": "Paired devices",
  "Diese Geräte dürfen sich mit diesem Rechner verbinden. Eines, das nur zusehen darf, bekommt Bild und Ton, aber weder Maus, Tastatur und Controller noch die Zwischenablage. Ein entferntes Gerät muss neu gekoppelt werden. Läuft gerade eine Sitzung mit dem Gerät, endet sie mit der Änderung.":
    "These devices may connect to this computer. One that may only watch gets picture and sound, but no mouse, keyboard, controllers or clipboard. A removed device has to be paired again. A session running with the device ends with the change.",
  "Darf nur zusehen": "May only watch",
  "{name} darf nur zusehen": "{name} may only watch",
  "Noch keine.": "None yet.",
  "{name} entfernen": "Remove {name}",
  Entfernen: "Remove",

  // New versions
  "Neue Versionen": "New versions",
  "Fragt GitHub nach der neuesten Version, sonst nichts und niemanden. Von selbst nur, wenn du es unten einschaltest.":
    "Asks GitHub for the newest version, nothing and nobody else. By itself only if you switch that on below.",
  "Version {version}": "Version {version}",
  "Diese Version: {version}": "This version: {version}",
  "Nach neuer Version suchen": "Look for a new version",
  "Das ist die neueste Version.": "This is the newest version.",
  "GitHub antwortet nicht.": "GitHub does not answer.",
  "Bei jedem Start nachsehen": "Look at every start",
  "Version {version} ist da.": "Version {version} is out.",
  "Zum Download": "To the download",

  // Failures
  "Falsche PIN.": "Wrong PIN.",
  "Zu viele falsche PINs. Am Host die Kopplung neu öffnen.":
    "Too many wrong PINs. Open pairing on the host again.",
  "Am Host ist gerade keine Kopplung offen.": "Pairing is not open on the host right now.",
  "Der Host kennt dieses Gerät nicht mehr. Bitte neu koppeln.":
    "The host does not know this device any more. Please pair again.",
  "Der Host konnte die Sitzung nicht starten (kein Bild oder kein Video-Encoder). Sein Log sagt, warum.":
    "The host could not start the session (no picture or no video encoder). Its log says why.",
  "Ein anderes Gerät ist gerade mit diesem Host verbunden. Übernimmst du, endet dessen Sitzung.":
    "Another device is connected to this host. If you take over, its session ends.",
  "Keine Antwort vom Host. Läuft er, und ist die Kopplung offen?":
    "No answer from the host. Is it running, and is pairing open?",
  "Der Host antwortet nicht. Läuft er noch?": "The host does not answer. Is it still running?",
  "Die Grafikkarte dieses Computers reagiert nicht mehr; die Sitzung wurde beendet.":
    "This computer's graphics card stopped responding; the session was ended.",
  "Dieser Computer kann das Bild des Hosts nicht dekodieren. Es fehlt ein Grafiktreiber mit Hardware-Decoder (Vulkan Video, VAAPI oder NVDEC).":
    "This computer cannot decode the host's picture. A graphics driver with a hardware decoder is missing (Vulkan Video, VAAPI or NVDEC).",
  "Die Sitzung wurde am Host beendet.": "The session was ended at the host.",
  "Ein anderes Gerät hat die Sitzung übernommen.": "Another device took the session over.",
  "Der Host hat die Sitzung beendet und kam nicht zurück.":
    "The host ended the session and did not come back.",
  "Nicht gesendet: {names}. Es gehen nur Dateien, und nur an ein verbundenes Gerät (kein Browser).":
    "Not sent: {names}. Only files can be sent, and only to a connected device (not a browser).",
  "Meldung schließen": "Close message",
  "Abgebrochen.": "Cancelled.",
  "Von hier aus auf andere Rechner zugreifen. Diesen Rechner freigeben geht nur unter Linux.":
    "Access other computers from here. Sharing this computer works on Linux only.",
  "Es fehlt pkexec (polkit), um als Administrator einzurichten.":
    "pkexec (polkit) is missing to set this up as administrator.",
} as const;

/** A German text of the app that takes no values. */
export type Text = PlainText<typeof ENGLISH>;

export const { t, rich } = translator(ENGLISH);

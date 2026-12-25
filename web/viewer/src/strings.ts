import { type PlainText, translator } from "@fernsicht/ui";

/** The English for the viewer's German texts. */
const ENGLISH = {
  // Connect
  Modus: "Mode",
  "Mit {name} verbinden": "Connect to {name}",
  "Am Host in der Fernsicht-App unter „Dieser Rechner“ auf „Gerät koppeln“ klicken (oder dort {command} ausführen) und die PIN hier eingeben.":
    "On the host, click “Pair device” under “This computer” in the Fernsicht app (or run {command} there) and enter the PIN here.",
  "Am Host ist gerade keine Kopplung offen: dort zuerst „Gerät koppeln“ wählen.":
    "Pairing is not open on the host right now: choose “Pair device” there first.",
  "{name} ist gerade in Benutzung. Übernimmst du, endet die laufende Sitzung.":
    "{name} is in use right now. If you take over, the running session ends.",
  "{name} antwortet gerade nicht. Ist der Rechner an und im selben Netz?":
    "{name} does not answer right now. Is the computer on and in the same network?",
  "Ist der Rechner an und im selben Netz? Sobald er antwortet, geht es hier weiter.":
    "Is the computer on and in the same network? This page goes on once it answers.",
  "Diesen Browser merken": "Remember this browser",
  "Dann geht es nächstes Mal ohne PIN. Nur auf eigenen Geräten: Wer diesen Browser benutzt, kann den Host steuern. Am Host lässt er sich unter „Gekoppelte Geräte“ wieder entfernen.":
    "Next time it works without a PIN. Only on your own devices: whoever uses this browser can control the host. It can be removed again on the host under “Paired devices”.",
  "Der Host kennt diesen Browser, eine PIN ist nicht nötig.":
    "The host knows this browser, no PIN is needed.",
  "Browser vergessen": "Forget this browser",
  "Verbinde …": "Connecting …",
  Verbinden: "Connect",
  Übernehmen: "Take over",
  "Bild, Ton und Eingaben laufen verschlüsselt (WebRTC). Die PIN gilt einmal. Für die niedrigste Latenz nutze die Desktop-App.":
    "Picture, sound and input are encrypted (WebRTC). The PIN works once. For the lowest latency use the desktop app.",
  "Systemtasten und Spielmaus freischalten": "Unlock system keys and the game mouse",
  "Diese Seite über HTTPS öffnen": "Open this page over HTTPS",
  "Dann gibt der Browser im Vollbild auch Alt+Tab und die Super-Taste an den Host weiter und liefert in Spielen rohe Mausbewegungen, soweit er das kann. Hat der Host kein eigenes Zertifikat, warnt der Browser beim ersten Mal: einmal bestätigen. Einen gemerkten Browser fragt die Seite dort noch einmal nach der PIN.":
    "The browser then also passes Alt+Tab and the Super key on to the host in fullscreen and gives games raw mouse movement, as far as it can. If the host has no certificate of its own, the browser warns the first time: confirm it once. A remembered browser is asked for the PIN once more there.",
  "Mit einem Rechner verbinden": "Connect to a computer",
  "Direkt im Browser, ohne Installation. Die ID und den Code findest du auf dem Zielrechner.":
    "Right in the browser, nothing to install. The ID and the code are on the other computer.",
  "Einmal-Code": "One-time code",
  "Ende-zu-Ende verschlüsselt. Der Zielrechner muss die Verbindung bestätigen. Für die niedrigste Latenz nutze die Desktop-App.":
    "End-to-end encrypted. The other computer has to confirm the connection. For the lowest latency use the desktop app.",

  // Session
  "Verbindung mit {name} beendet": "Connection to {name} ended",
  "Keine Verbindung mit {name} zustande gekommen": "Could not connect to {name}",
  "Der Host hat geantwortet, aber Bild und Ton kommen nicht durch: Sie brauchen UDP. Oft blockiert es eine Firewall (am Host oder im Netz) oder ein VPN, das nur Webseiten durchlässt.":
    "The host answered, but picture and sound do not get through: they need UDP. Often a firewall (on the host or in the network) blocks it, or a VPN that lets only web pages through.",
  "Zur Startseite": "To the start page",
  "Neu verbinden": "Connect again",
  "Verbindung wird aufgebaut …": "Connecting …",
  "Verbindung unterbrochen …": "Connection interrupted …",
  "Bildschirm von {name}": "Screen of {name}",
  "Ton einschalten": "Turn sound on",
  "Zum Starten klicken": "Click to start",
  "Text an den Host": "Text for the host",
  "„{name}“ wird gesendet: {percent} %": "Sending {name}: {percent} %",
  "„{name}“ kommt vom Host: {percent} %": "Receiving {name} from the host: {percent} %",
  "„{name}“ liegt auf dem Host im Download-Ordner": "{name} is in the download folder of the host",
  "„{name}“ ist im Download-Ordner": "{name} is in the download folder",
  "„{name}“ kam nicht an.": "{name} did not get there.",
  "Der Host nimmt von diesem Browser keine Dateien an.":
    "The host takes no files from this browser.",
  "Der Host konnte sie nicht speichern.": "The host could not save it.",
  "Die Verbindung war weg.": "The connection was gone.",
  "Der Browser kann das nicht lesen.": "The browser cannot read it.",
  "Der Browser gibt das Mikrofon nur über HTTPS frei.":
    "The browser allows the microphone only over HTTPS.",
  "Der Browser darf das Mikrofon nicht benutzen.": "The browser may not use the microphone.",
  "Hier ist kein Mikrofon.": "There is no microphone here.",

  // Failures
  "Falsche PIN.": "Wrong PIN.",
  "Zu viele falsche PINs. Am Host die Kopplung neu öffnen.":
    "Too many wrong PINs. Open pairing on the host again.",
  "Am Host ist gerade keine Kopplung offen. Dort in der Fernsicht-App „Gerät koppeln“ wählen und die neue PIN eingeben.":
    "Pairing is not open on the host right now. Choose “Pair device” in the Fernsicht app there and enter the new PIN.",
  "Der Host kennt diesen Browser nicht mehr. Bitte wieder mit einer PIN verbinden.":
    "The host does not know this browser any more. Please connect with a PIN again.",
  "Der Host antwortet nicht.": "The host does not answer.",
  "Gerade hat sich ein anderes Gerät mit diesem Host verbunden. Zum Übernehmen am Host „Gerät koppeln“ wählen und die neue PIN eingeben.":
    "Another device has just connected to this host. To take over, choose “Pair device” on the host and enter the new PIN.",
  "Die Sitzung konnte nicht starten. Details stehen im Log des Hosts.":
    "The session could not start. The host's log has the details.",
  "Der Host antwortet nur unter seiner Adresse oder seinem Namen. Bitte die Seite darüber öffnen.":
    "The host answers only at its address or its name. Please open the page that way.",
  "Dieser Browser zeigt HEVC nicht an. Ab jetzt nimmt Fernsicht hier ein anderes Format.":
    "This browser does not show HEVC. From now on, Fernsicht uses another format here.",
  "Den ganzen Bildschirm nutzen": "Use the whole screen",
  "In Safari auf „Teilen“ und dann „Zum Home-Bildschirm“ tippen. Von dort geöffnet, hat Fernsicht den ganzen Bildschirm für sich. Diese App merkt sich den Host getrennt von Safari: „Diesen Browser merken“ dort noch einmal ankreuzen.":
    "In Safari, tap “Share”, then “Add to Home Screen”. Opened from there, Fernsicht has the whole screen to itself. That app keeps its own memory apart from Safari's: tick “Remember this browser” there once more.",
  "Diese Anfrage kam nicht von der Seite des Hosts.":
    "This request did not come from the host's page.",
  "Der Host hat die Anfrage nicht verstanden. Bitte die Seite neu laden.":
    "The host did not understand the request. Please reload the page.",
  "Der Host kennt diese Adresse nicht. Bitte die Seite neu laden.":
    "The host does not know this address. Please reload the page.",
} as const;

/** A German text of the viewer that takes no values. */
export type Text = PlainText<typeof ENGLISH>;

export const { t, rich } = translator(ENGLISH);

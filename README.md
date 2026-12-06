# iSynq

Text, Links, Fotos und Dateien zwischen iPhone und Windows-PC – direkt im WLAN, ohne Cloud.

iSynq besteht aus zwei Teilen:

- einer kleinen **Windows-App** (Tray-Symbol unten rechts), die im Heimnetz auf Port 47474 wartet,
- einer **Web-App für das iPhone**, die du per QR-Code öffnest und auf den Home-Bildschirm legst. Dazu kommt optional ein **iOS-Kurzbefehl** für das Teilen-Menü.

Kein Konto, kein Server im Internet. Die Daten gehen nur zwischen iPhone und PC.

Website: https://xeminz.github.io/iSynq/

## Was diese Version kann

- **Text → Zwischenablage:** Du schickst Text vom iPhone, am PC liegt er sofort in der Zwischenablage. Strg+V genügt.
- **Links:** Ein einzelner Link landet ebenfalls in der Zwischenablage. Wenn du willst, öffnet iSynq ihn direkt im Standardbrowser (Einstellung „Links automatisch öffnen“, standardmäßig aus).
- **Fotos und Dateien → `Downloads\iSynq`:** Fotos, Videos und Dateien kommen unverändert an (HEIC bleibt HEIC). Bestehende Dateien werden nie überschrieben.
- **Benachrichtigung** am PC bei jedem Empfang.
- **Verlauf:** die letzten 50 Einträge, in der Windows-App und in der Web-App. Löschen geht in beiden.
- **Koppeln per QR-Code**, mehrere Geräte möglich, jedes einzeln entfernbar.
- **PC → iPhone (ab 0.2.0):** Im iSynq-Fenster unter „An iPhone senden“ Text oder Links eingeben, Dateien wählen oder ins Fenster ziehen. Im Tray-Menü gibt es „Zwischenablage an iPhone senden“. Am iPhone steht alles in der Web-App unter „Vom PC“: Text kopieren, Links öffnen, Dateien laden (sie landen in der Dateien-App unter Downloads). Einträge verfallen nach 24 Stunden.
- **Updates in der App (ab 0.1.2):** Einstellungen → Version → Nach Updates suchen.

## Grenzen (ehrlich)

- **Senden ist auf iOS immer eine aktive Aktion.** Du tippst in der Web-App auf „An PC senden“ oder nutzt den Kurzbefehl. Ein automatischer Abgleich der Zwischenablage im Hintergrund ist auf dem iPhone nicht möglich.
- **Die Web-App ist nur aktuell, solange sie offen ist.** Verlauf und „Vom PC“ lädt sie beim Öffnen und alle 10 Sekunden neu. Über HTTP erlaubt iOS keine Push-Mitteilungen; was der PC schickt, siehst du beim nächsten Öffnen.
- **Nur im eigenen WLAN.** iPhone und PC müssen im selben Netz sein. Benutze iSynq nur im eigenen, vertrauenswürdigen Heim-WLAN, nicht in Hotel-, Uni-, Firmen- oder Café-WLANs.
- **Unverschlüsselt (MVP).** Die Verbindung läuft über HTTP. Wer im selben WLAN mitschneidet, kann Inhalte und den Zugangsschlüssel lesen. Ende-zu-Ende-Verschlüsselung kommt später.

## Installation

1. Lade den Installer herunter: https://github.com/xeminz/iSynq/releases/latest/download/iSynq-setup.exe
2. Starte den Installer. Er ist nicht signiert, deshalb zeigt Windows SmartScreen eine Warnung. Klick auf **Weitere Informationen → Trotzdem ausführen**.
3. Der Installer legt die Firewall-Regel für Port 47474 an (nur Profil *Privat*, nur lokales Subnetz) und entfernt sie bei der Deinstallation wieder.

Voraussetzungen: Windows 10 oder 11, iPhone mit iOS 17.2 oder neuer (empfohlen), beide im selben WLAN.

## Einrichtung

1. **WLAN-Profil auf Privat stellen.** Einstellungen → Netzwerk und Internet → WLAN → dein Netzwerk → Netzwerkprofiltyp → *Privat*. Im Profil *Öffentlich* blockiert Windows die Verbindung vom iPhone. Das ist Absicht. iSynq ändert das Profil nie selbst und zeigt einen Hinweis, wenn es *Öffentlich* ist.
2. **Firewall:** Macht der Installer. Nur wenn du aus dem Quellcode startest, brauchst du die Regel selbst (PowerShell als Administrator):

   ```powershell
   New-NetFirewallRule -DisplayName "iSynq" -Direction Inbound -Action Allow -Protocol TCP -LocalPort 47474 -Profile Private -RemoteAddress LocalSubnet
   ```

3. **Koppeln:** Klick auf das iSynq-Symbol im Tray. Scanne den QR-Code mit der iPhone-Kamera. Safari öffnet die Web-App und meldet „Gekoppelt“. Der Code gilt 10 Minuten. Klappt der Scan nicht, tipp den 8-stelligen Code in der Web-App ein.
4. **Zum Home-Bildschirm:** In Safari auf **Teilen → Zum Home-Bildschirm**. Ab iOS 17.2 bleibt die Kopplung dabei erhalten. Bei älteren Versionen musst du den Code in der Home-Bildschirm-App einmal neu eingeben.
5. **Kurzbefehl (optional):** Damit schickst du Text, Links und Fotos direkt aus dem Teilen-Menü. Anleitung: [docs/kurzbefehl.md](docs/kurzbefehl.md) oder https://xeminz.github.io/iSynq/kurzbefehl.html

Wie du alles Schritt für Schritt prüfst: [docs/testen.md](docs/testen.md).

## Entwicklung

Voraussetzungen:

- Windows 10/11
- [Rust](https://rustup.rs/) (stable) mit MSVC-Toolchain und den Visual Studio Build Tools („Desktopentwicklung mit C++“)
- Node.js 20 oder neuer, npm
- WebView2 (bei Windows 11 schon dabei)

```powershell
npm install
npm run tauri dev
```

**Langer Projektpfad:** Liegt das Projekt in einem tiefen Ordner, bricht `link.exe` mit `LNK1104` ab (MAX_PATH). Setz dann vorher ein kurzes Build-Verzeichnis:

```powershell
$env:CARGO_TARGET_DIR = "C:\t\isynq"
npm run tauri dev
```

Tests (Rust):

```powershell
cd src-tauri
cargo test
```

Release-Build (Installer unter `<CARGO_TARGET_DIR>\release\bundle\nsis\`):

```powershell
npm run tauri build
```

Im Dev-Modus erscheinen Benachrichtigungen als „Windows PowerShell“. Nach der Installation heißen sie iSynq.

## Projektstruktur

```
src-tauri/          Windows-App in Rust (Tauri 2)
  src/server/       HTTP-Server (axum, Port 47474)
  src/files.rs      Dateien speichern, Dateinamen bereinigen
  src/links.rs      Links prüfen
  windows/          NSIS-Hook (Firewall-Regel)
src/, index.html    Fenster der Windows-App (TypeScript, Vite)
pwa/                Web-App fürs iPhone (HTML/CSS/JS, ohne Build, in die Exe eingebettet)
website/            Projektseite für GitHub Pages (statisch)
docs/               Spezifikation, Sicherheitsregeln, Kurzbefehl, Testanleitung
```

Details: [docs/spezifikation.md](docs/spezifikation.md) und [docs/sicherheit-mvp.md](docs/sicherheit-mvp.md).

## Roadmap

- Kurzbefehl „Vom PC holen“ (ohne Web-App öffnen)
- Tastenkürzel am PC
- Ende-zu-Ende-Verschlüsselung (Schlüssel über den QR-Code)
- Relay für unterwegs (optional, verschlüsselt)
- Bessere Verwaltung mehrerer Geräte

## Hinweis

iSynq ist ein unabhängiges Projekt und nicht mit Apple verbunden. iPhone ist eine Marke von Apple Inc., registriert in den USA und weiteren Ländern.

## Lizenz

MIT, siehe [LICENSE](LICENSE).

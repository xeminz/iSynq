# iSynq testen (Schritt 1 + 2)

So prüfst du auf deinem Laptop und deinem iPhone, ob alles läuft: Koppeln, Text, Links, Fotos, Verlauf und Kurzbefehl. Plan etwa 30 Minuten ein.

## Was du brauchst

- Windows-Laptop mit Rust, Node.js und npm (siehe README, Abschnitt „Entwicklung“). `npm install` ist einmal gelaufen.
- iPhone, am besten mit iOS 17.2 oder neuer.
- Laptop und iPhone im **selben, eigenen WLAN**. Kein Gäste-WLAN (das trennt Geräte oft voneinander), kein VPN auf dem iPhone.

## Schritte

### 1. WLAN-Profil auf Privat stellen

Einstellungen → **Netzwerk und Internet** → **WLAN** → dein Netzwerk anklicken → **Netzwerkprofiltyp** → **Privates Netzwerk**.

Prüfen in PowerShell:

```powershell
Get-NetConnectionProfile | Select-Object Name, InterfaceAlias, NetworkCategory
```

Erwartet: Bei deinem WLAN steht `NetworkCategory : Private`.

### 2. Firewall-Regel anlegen

Öffne **PowerShell als Administrator** (Startmenü → „PowerShell“ → Rechtsklick → *Als Administrator ausführen*) und führ aus:

```powershell
New-NetFirewallRule -DisplayName "iSynq" -Direction Inbound -Action Allow -Protocol TCP -LocalPort 47474 -Profile Private -RemoteAddress LocalSubnet
```

Das brauchst du nur beim Entwickeln. Der Installer legt die Regel später selbst an.

Erwartet: PowerShell zeigt die neue Regel mit `Enabled : True` und `Profile : Private`.

Prüfen geht auch später mit `Get-NetFirewallRule -DisplayName "iSynq"`.

### 3. App starten

In einer normalen PowerShell im Projektordner:

```powershell
$env:CARGO_TARGET_DIR = "C:\t\isynq"
npm run tauri dev
```

`CARGO_TARGET_DIR` brauchst du, weil der Projektpfad lang ist. Sonst bricht der Linker mit `LNK1104` ab. Der erste Build dauert einige Minuten.

Erwartet: Unten rechts im Tray erscheint das iSynq-Symbol. Fragt Windows nach einer Firewall-Freigabe, setz **nur** den Haken bei *Private Netzwerke*.

### 4. Fenster öffnen und Status prüfen

Klick auf das iSynq-Symbol im Tray.

Erwartet: Das Fenster zeigt „Server läuft“ und eine Adresse wie `http://192.168.178.23:47474`. Es gibt **keinen** gelben Hinweis „Öffentliches Netz“. Darunter ein QR-Code, ein 8-stelliger Code und die Ablaufzeit (10 Minuten).

Wenn mehrere Adressen angezeigt werden: Wähl die deines WLAN-Adapters.

### 5. Erreichbarkeit vom iPhone prüfen

Öffne in Safari auf dem iPhone `http://<Adresse aus dem Fenster>/api/health`, z. B. `http://192.168.178.23:47474/api/health`.

Erwartet: Safari zeigt `{"ok":true}`.

### 6. Koppeln per QR-Code

Öffne die Kamera-App und halte sie auf den QR-Code im Fenster. Tippe auf den gelben Link.

Erwartet: Safari öffnet die iSynq-Web-App und zeigt „Gekoppelt ✓“. In der Adressleiste steht **kein** `#p=…` mehr. Im Windows-Fenster erscheint unter „Geräte“ ein neues Gerät.

Ohne Kamera: Öffne die Adresse in Safari und gib den 8-stelligen Code von Hand ein.

### 7. Zum Home-Bildschirm hinzufügen

In Safari: **Teilen** → **Zum Home-Bildschirm** → **Hinzufügen**. Öffne iSynq dann vom Home-Bildschirm.

Erwartet: Die App startet ohne Safari-Leiste und ist direkt angemeldet (ab iOS 17.2). Bei älterem iOS fragt sie nach dem Code. Dann im Windows-Fenster „Neuer Code“ klicken und eingeben.

### 8. Text senden

Tipp in der Web-App einen Text ein, z. B. `Hallo vom iPhone`, und tippe auf **An PC senden**.

Erwartet: Am PC erscheint eine Benachrichtigung „Text in Zwischenablage“ mit dem Anfang des Textes. Der Eintrag steht im Verlauf der Web-App.

### 9. Zwischenablage prüfen

Öffne am PC den Editor (Notepad) und drück **Strg+V**.

Erwartet: `Hallo vom iPhone` wird eingefügt.

### 10. Link senden

Sende `https://example.com` aus der Web-App.

Erwartet: Benachrichtigung „Link empfangen“ mit `example.com`. Strg+V fügt den Link ein. Der Browser öffnet sich **nicht** (Einstellung ist standardmäßig aus). Im Verlauf ist der Eintrag als Link markiert und anklickbar.

### 11. „Links automatisch öffnen“ einschalten

Schalte im Windows-Fenster unter Einstellungen **„Links automatisch öffnen“** ein. Sende noch einmal `https://example.com`.

Erwartet: Der Standardbrowser öffnet `https://example.com`.

Gegenprobe: Sende `http://localhost:47474`. Erwartet: Der Link landet in der Zwischenablage, wird aber **nicht** automatisch geöffnet. Schalte die Einstellung danach wieder aus.

### 12. Drei Fotos senden

Tippe in der Web-App auf **Fotos & Dateien**, wähle **Fotomediathek** und markiere 3 Fotos. Bestätige mit **Hinzufügen**.

Erwartet: Die Web-App zeigt den Fortschritt, Foto für Foto. Am Ende stehen 3 neue Einträge im Verlauf.

### 13. Ordner und Benachrichtigung prüfen

Öffne am PC den Explorer → **Downloads** → **iSynq** (oder im Tray-Menü „Ordner iSynq öffnen“).

Erwartet: Die 3 Fotos liegen dort, mit Originalnamen (z. B. `IMG_1234.HEIC`; ob HEIC oder JPG ankommt, entscheidet iOS). Du hast zu den Fotos Benachrichtigungen gesehen. Schickst du dasselbe Foto erneut, heißt die Kopie `IMG_1234 (1).HEIC`; nichts wird überschrieben.

Hinweis: HEIC-Dateien öffnet Windows erst mit der „HEIF-Bilderweiterung“ aus dem Microsoft Store.

### 14. Verlauf in beiden Apps

Vergleiche den Verlauf im Windows-Fenster und in der Web-App.

Erwartet: Beide zeigen dieselben Einträge, neueste oben (Text, Links, Fotos). Im Windows-Fenster kopiert „Kopieren“ einen Text erneut in die Zwischenablage, „Im Ordner zeigen“ öffnet den Explorer mit markierter Datei. In der Web-App kopiert „Kopieren“ einen Eintrag in die iPhone-Zwischenablage.

Dann **Verlauf löschen** in einer der beiden Apps.

Erwartet: Der Verlauf ist in beiden Apps leer (die Web-App spätestens nach 10 Sekunden). Die Fotos in `Downloads\iSynq` bleiben erhalten.

### 15. Kurzbefehl testen

Bau den Kurzbefehl nach [kurzbefehl.md](kurzbefehl.md). Dann:

1. In Safari eine Seite öffnen → Teilen → **An PC senden**.
   Erwartet: iOS fragt einmal nach Erlaubnis („Immer erlauben“). Danach „An PC gesendet“ auf dem iPhone, am PC „Link empfangen“, Link in der Zwischenablage.
2. In Notizen Text markieren → Teilen → **An PC senden**.
   Erwartet: Text in der PC-Zwischenablage.
3. In Fotos 2 Fotos auswählen → Teilen → **An PC senden**.
   Erwartet: Beide Fotos in `Downloads\iSynq`.
4. Etwas kopieren und den Kurzbefehl in der Kurzbefehle-App antippen (ohne Teilen).
   Erwartet: Die Zwischenablage kommt am PC an.
5. Im Windows-Fenster das Gerät „Kurzbefehl“ entfernen und erneut senden.
   Erwartet: Am PC kommt nichts an. Mit „Ergebnis anzeigen“ siehst du `{"error":"unauthorized"}`.

### 16. Gerät entfernen

Entferne im Windows-Fenster das iPhone-Gerät und öffne die Web-App neu.

Erwartet: Die Web-App zeigt „Bitte neu koppeln“.

## Wenn etwas nicht klappt

| Problem | Was du prüfst |
|---|---|
| `link.exe` meldet `LNK1104` | `$env:CARGO_TARGET_DIR = "C:\t\isynq"` in **derselben** PowerShell setzen, dann neu starten. |
| Fenster zeigt „Fehler“ statt „Server läuft“ | Läuft iSynq schon ein zweites Mal? Im Task-Manager `isynq.exe` beenden. Belegt ein anderes Programm Port 47474? `Get-NetTCPConnection -LocalPort 47474` |
| Hinweis „Öffentliches Netz“ | Schritt 1 wiederholen. Danach das Fenster schließen und neu öffnen. |
| `/api/health` lädt auf dem iPhone nicht | Gleiches WLAN? Gäste-WLAN oder VPN aus? Profil *Privat* (Schritt 1)? Firewall-Regel da (Schritt 2)? Richtige Adresse gewählt (Schritt 4)? |
| `/api/health` geht am Laptop selbst (`http://localhost:47474/api/health`), aber nicht vom iPhone | Fast immer Firewall oder Profil. Manche Router haben „AP-Isolation“ / „Client-Isolation“; die muss aus sein. |
| QR-Code abgelaufen oder „Code falsch“ | „Neuer Code“ klicken. Nach 5 Fehlversuchen sperrt iSynq das iPhone kurz (1 Minute). |
| Home-Bildschirm-App fragt nach dem Code | iOS älter als 17.2 oder Cookies gelöscht: neuen Code am PC holen und eingeben. |
| Keine Benachrichtigung am PC | Windows-Einstellungen → System → Benachrichtigungen: an? „Nicht stören“ aus? Im Dev-Modus heißt der Absender „Windows PowerShell“. |
| Fotos kommen nicht an | Fortschritt in der Web-App beobachten. Bei Fehlern zeigt sie eine Meldung. Genug Platz auf `C:`? |
| Web-App zeigt „Bitte neu koppeln“ | Das Gerät wurde entfernt. Neu koppeln (Schritt 6). |

Wenn du einen Fehler meldest: Schreib dazu, welcher Schritt, was du erwartet hast und was passiert ist. Bitte **keine** Tokens, Codes oder privaten Texte in Screenshots.

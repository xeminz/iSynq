# Brücke – Sicherheitsregeln MVP

Geltungsbereich: Windows-Tray-App (Tauri 2, Rust, axum) auf TCP 53317 (HTTP, LAN), Safari-PWA auf dem iPhone, iOS-Kurzbefehl.
Format: **Regel** – Begründung. „MUSS“ ist Pflicht für den MVP, „SOLL“ ist dringend empfohlen.

---

## 0. Bedrohungsmodell (ehrlich)

**Der MVP schützt gegen:**
- Geräte im selben WLAN, die den Token nicht kennen (sie können nichts senden oder abrufen).
- Webseiten im Browser auf dem Laptop oder iPhone, die den Server per CSRF, CORS oder DNS-Rebinding ansprechen wollen.
- Bösartige Dateinamen und Inhalte (Path Traversal, Überschreiben, Auto-Start, XSS).
- Brute-Force auf den Token und einfaches Überfluten (DoS-light).

**Der MVP schützt NICHT gegen:**
- **Mitlesen im WLAN:** Es läuft unverschlüsseltes HTTP. Wer im selben Netz mitschneidet (offenes WLAN, WPA2-PSK mit bekanntem Passwort, ARP-Spoofing), sieht Token, Texte, Links und Dateien im Klartext.
- **Aktive Angreifer im WLAN (MITM):** Sie können Antworten verändern, Schadcode in die PWA einschleusen und so den Token stehlen.
- Einen kompromittierten Laptop oder ein kompromittiertes iPhone sowie Personen mit Zugriff auf den Kurzbefehl (dieser enthält den Token).

**Konsequenz (MUSS in UI und README stehen):** „Nur im eigenen, vertrauenswürdigen Heim-WLAN benutzen. Nicht in Hotel-, Uni-, Firmen- oder Café-WLANs.“ Ende-zu-Ende-Verschlüsselung (TLS/Noise mit Pinning über den QR-Code) ist bewusst auf nach dem MVP verschoben.

---

## 1. Token und Kopplung

- **MUSS: Token = 32 Byte aus dem OS-CSPRNG (`getrandom`/`rand::rngs::OsRng`), kodiert als base64url ohne Padding (43 Zeichen).** – 256 Bit lassen sich nicht erraten; `thread_rng` oder zeitbasierte Seeds sind verboten.
- **MUSS: Der Token steht im QR-Code im Fragment: `http://<lan-ip>:53317/pair#<token>`.** – Das Fragment wird nie an den Server geschickt, landet also nicht in Logs, Proxys oder im Referer.
- **SOLL: `?t=<token>` nur als Fallback akzeptieren; die PWA entfernt es sofort per `history.replaceState`.** – Query-Strings landen in Verlauf, Logs und Referer.
- **MUSS: Die PWA speichert den Token in `localStorage` und entfernt ihn danach per `history.replaceState` aus der URL.** – Sonst steht er im Safari-Verlauf und in Screenshots der Adressleiste.
- **MUSS: Auth per `Authorization: Bearer <token>` für alle `/api/*`-Routen. Keine Cookies.** – Ohne Cookies schickt der Browser keine Credentials automatisch mit; klassisches CSRF fällt damit weg.
- **MUSS: WebSocket-Auth über die erste Nachricht `{"type":"auth","token":"…"}` innerhalb von 5 s, sonst wird geschlossen (Close-Code 4401). Vor erfolgreicher Auth werden keine Daten gesendet.** – Safari kann bei WebSockets keine eigenen Header setzen; der Query-Parameter landet in Logs.
- **MUSS: Konstantzeit-Vergleich: `Sha256(präsentiert).ct_eq(&Sha256(gespeichert))` mit `subtle::ConstantTimeEq`.** – Vergleich mit `==` verrät per Timing Präfixe; das Hashen davor verhindert auch ein Leck über die Länge.
- **MUSS: „Neu koppeln“ erzeugt einen neuen Token, ersetzt die Datei atomar (Temp-Datei, dann `rename`), schließt alle offenen WebSockets und lehnt den alten Token sofort mit 401 ab.** – Ein verlorenes oder geteiltes Gerät muss sich sofort aussperren lassen.
- **MUSS: Bei 401 zeigt die PWA „Bitte neu koppeln“ und löscht den gespeicherten Token.** – Sonst funktioniert der Widerruf nur scheinbar.
- **MUSS: Speicherort ist `app_data_dir()` von Tauri (`%APPDATA%\<identifier>\token.bin`), verschlüsselt mit DPAPI (`CryptProtectData`, Benutzer-Scope).** – Nicht im Download-Ordner, nicht in der Registry, nicht im Repo; DPAPI schützt vor anderen Windows-Konten und vor Backups im Klartext.
- **MUSS: Der Token wird nie geloggt, weder in `tracing` noch in Panics, Crash-Reports oder `Debug`-Ausgaben.** – Logs werden geteilt und hochgeladen. Umsetzung: Newtype `Token` mit eigenem `Debug`, das `"Token(***)"` ausgibt; das `TraceLayer` loggt keine Header und keine Query-Strings.
- **SOLL: Das QR-Fenster nur auf Klick öffnen, nach 120 s automatisch schließen und den Hinweis „Nicht fotografieren oder teilen“ anzeigen.** – Der QR-Code ist das Geheimnis.
- **MUSS: In der Kurzbefehl-Anleitung steht: „Kurzbefehl nicht per iCloud-Link teilen, er enthält deinen Schlüssel.“** – Geteilte Kurzbefehle geben den Token weiter.

## 2. Netzwerk, Bind-Adresse, Firewall

- **SOLL: Statt `0.0.0.0` an die privaten IPv4-Adressen der aktiven Interfaces (RFC 1918) plus `127.0.0.1` binden und bei einem Netzwechsel neu binden.** – Kein Lauschen auf VPN-, Hotspot- oder öffentlichen Interfaces. Falls doch `0.0.0.0`: Abschnitt 3 und der Quell-IP-Filter sind Pflicht.
- **MUSS: Quell-IP-Filter: Verbindungen nur von Loopback, RFC-1918-Adressen (10/8, 172.16/12, 192.168/16) und Link-Local annehmen, alle anderen sofort schließen.** – Zweite Verteidigungslinie, falls die Firewall falsch konfiguriert ist.
- **MUSS: Die Firewall-Regel legt der Installer an (mit Adminrechten) und genau so:**
  `New-NetFirewallRule -DisplayName "Brücke" -Direction Inbound -Action Allow -Program "<Installationspfad>\bruecke.exe" -Protocol TCP -LocalPort 53317 -Profile Private -RemoteAddress LocalSubnet` – nur das Profil „Privat“, nur diese EXE, nur dieser Port, nur das lokale Subnetz.
- **MUSS: Keine Regel für das Profil „Öffentlich“ oder „Domäne“. Der Deinstaller entfernt die Regel wieder.** – In fremden Netzen bleibt der Port zu.
- **MUSS: Die App ändert das Netzwerkprofil nie selbst.** – Das ist eine Sicherheitsentscheidung des Nutzers.
- **MUSS: Die App erkennt das Profil (`INetworkListManager` bzw. `Get-NetConnectionProfile`) und zeigt bei „Öffentlich“:**
  „Dein WLAN ist als *Öffentlich* eingestuft, deshalb blockiert Windows die Verbindung vom iPhone. Ist das dein eigenes Heimnetz? Dann: Einstellungen → Netzwerk und Internet → WLAN → [Netzwerkname] → Netzwerkprofiltyp → *Privat*. In fremden WLANs Brücke nicht verwenden.“
  – **Achtung: Auf diesem Laptop ist das WLAN-Profil derzeit „Öffentlich“.** Ohne Umstellung kann sich das iPhone nicht verbinden. Das ist gewollt.
- **SOLL: Ein Windows-Firewall-Popup beim ersten Start vermeiden (die Regel kommt aus dem Installer).** – Im Popup setzen Nutzer sonst schnell den Haken bei „Öffentliche Netzwerke“.

## 3. Origin, CORS, Host-Header (DNS-Rebinding)

- **MUSS: Keinen `CorsLayer` und keinerlei `Access-Control-Allow-*`-Header senden, insbesondere nie `*`.** – Die PWA kommt vom selben Origin und braucht kein CORS. Ohne diese Header blockiert der Browser fremde Seiten.
- **MUSS: `OPTIONS`-Preflights auf `/api/*` mit 403 beantworten.** – Es gibt keine legitimen Cross-Origin-Aufrufer.
- **MUSS: Ist ein `Origin`-Header vorhanden, muss er exakt in der Allow-List stehen (`http://<lan-ip>:53317`, `http://<hostname>:53317`, `http://<hostname>.local:53317`, `http://localhost:53317`, `http://127.0.0.1:53317`), sonst 403.** – Damit werden fremde Webseiten abgewiesen, auch bei „simple requests“, die kein Preflight auslösen.
- **MUSS: Fehlt der `Origin`-Header, wird die Anfrage nur mit gültigem Bearer-Token angenommen. Der iOS-Kurzbefehl sendet keinen Origin-Header und ist damit gültig.** – Ein Browser kann cross-origin keinen `Authorization`-Header ohne Preflight setzen.
- **MUSS: `Sec-Fetch-Site: cross-site` auf `/api/*` mit 403 beantworten.** – Zusätzliche, billige Prüfung für moderne Browser.
- **MUSS: Host-Allow-List gilt für jede Anfrage, auch für statische PWA-Dateien und das WebSocket-Upgrade: `Host` ∈ {`<jede aktuelle LAN-IP>`, `<hostname>`, `<hostname>.local`, `localhost`, `127.0.0.1`}, jeweils mit oder ohne `:53317`. Sonst 421 bzw. 403.** – Schutz vor DNS-Rebinding: Eine Seite `evil.example`, die auf 192.168.x.x umgebogen wird, schickt `Host: evil.example`.
- **MUSS: Die Allow-List wird bei einem Netzwechsel (neue IP) neu berechnet.** – Sonst führen veraltete IPs zu Ausfällen oder sind zu großzügig.
- **MUSS: Beim WebSocket-Upgrade dieselbe Origin-Prüfung durchführen.** – Schutz vor Cross-Site-WebSocket-Hijacking.

## 4. Brute-Force und Rate-Limiting

- **MUSS: Fehlversuche pro Quell-IP zählen. Ab 5 Fehlern in 60 s die IP 60 s sperren; jede weitere Sperre verdoppelt die Dauer bis maximal 15 min. Gesperrte IPs erhalten 429 ohne Token-Prüfung.** – Bremst das Raten aus und verhindert Log-Flut. Bei 256 Bit geht es hauptsächlich um DoS.
- **MUSS: 401-Antworten sind einheitlich (`{"error":"unauthorized"}`) und enthalten keinen Hinweis wie „Token falsch“ oder „Format falsch“.** – Kein Orakel.
- **MUSS: Allgemeines Limit von etwa 30 Anfragen/s pro IP, maximal 64 gleichzeitige Verbindungen (`tower::limit::ConcurrencyLimit`) und maximal 4 WebSockets pro Token.** – Ein einzelnes Gerät soll den Laptop nicht lahmlegen.
- **MUSS: Timeouts: Header 10 s, Upload-Leerlauf 30 s, WebSocket-Ping alle 30 s und Schließen nach 2 verpassten Pongs.** – Schutz vor Slowloris und vor hängenden Verbindungen.
- **SOLL: Zähler und Sperren nur im RAM halten, nicht persistieren.** – Einfach und für den MVP ausreichend.

## 5. Uploads (iPhone → PC)

- **MUSS: Limits: höchstens 2 GiB pro Datei, 4 GiB und 50 Dateien pro Anfrage, Text-/Link-Endpunkte höchstens 1 MiB (`DefaultBodyLimit` pro Route explizit setzen). Vor dem Schreiben müssen nach dem Upload noch mindestens 2 GiB frei sein.** – Damit lässt sich die Platte nicht volllaufen und der RAM nicht erschöpfen.
- **MUSS: Streaming direkt auf die Platte (`Multipart`-Felder bzw. Body-Stream chunkweise in eine Datei), nie die ganze Datei im RAM puffern.** – Große Videos würden sonst den Prozess sprengen.
- **MUSS: Erst in `Brücke\.incoming\<zufällige-id>.part` schreiben, nach Abschluss umbenennen; bei Abbruch oder Fehler die `.part`-Datei löschen.** – Halbe Dateien sehen sonst wie fertige aus.
- **MUSS: Zielordner über `SHGetKnownFolderPath(FOLDERID_Downloads)` + `Brücke` ermitteln, nicht per String `%USERPROFILE%\Downloads`.** – Der Download-Ordner kann umgeleitet sein (OneDrive, andere Partition).
- **MUSS: Der Zielordner darf kein Reparse-Point sein (Symlink/Junction, `FILE_ATTRIBUTE_REPARSE_POINT`); sonst die Annahme verweigern.** – Ein umgebogener Ordner würde Schreibzugriffe an beliebige Orte leiten.
- **MUSS: Dateinamen bereinigen, in dieser Reihenfolge:**
  1. Nur die letzte Komponente nach `/` **und** `\` behalten. – Verhindert `..\..\Windows\…`.
  2. Unicode NFC normalisieren; Steuerzeichen U+0000–U+001F und U+007F, Bidi-Overrides (U+202A–U+202E, U+2066–U+2069) entfernen. – Verhindert versteckte oder umgedrehte Endungen wie `rechnung‮fdp.exe`.
  3. Die Zeichen `< > : " / \ | ? *` durch `_` ersetzen. **Insbesondere `:`**, weil sonst ein NTFS Alternate Data Stream entsteht (`foto.jpg:evil.exe`).
  4. Führende und abschließende Punkte und Leerzeichen entfernen. – Windows entfernt sie stillschweigend, sonst kommt es zu Kollisionen oder Umgehungen (`a.exe.` wird zu `a.exe`).
  5. Reservierte Namen erkennen, ohne Groß-/Kleinschreibung und auch mit Endung: `CON PRN AUX NUL COM0–9 LPT0–9 COM¹ COM² COM³ LPT¹ LPT² LPT³ CONIN$ CONOUT$` (z. B. `nul.txt`). Treffer bekommen `_` vorangestellt. – Diese Namen öffnen Geräte statt Dateien.
  6. `desktop.ini`, `thumbs.db`, `autorun.inf` und Namen, die mit `.` beginnen, bekommen ein `_` vorangestellt. – Explorer wertet `desktop.ini` beim bloßen Öffnen des Ordners aus.
  7. Endungen `.lnk .url .scf .library-ms .searchConnector-ms .settingcontent-ms` bekommen zusätzlich `.txt` angehängt. – Explorer verarbeitet diese Dateien schon bei der Anzeige des Ordners (Icon-Pfade, NTLM-Leck über UNC).
  8. Länge auf 180 UTF-16-Einheiten begrenzen, die Endung (höchstens 16 Zeichen) dabei erhalten. – `MAX_PATH` und Pfadreserve für ` (n)`.
  9. Ist das Ergebnis leer, `datei` verwenden; die Endung ableiten (oder `.bin`).
- **MUSS: Nach dem Zusammensetzen prüfen: `ziel.parent() == zielordner` (kanonisiert), sonst abbrechen.** – Defense in depth gegen Lücken in der Bereinigung.
- **MUSS: Nie überschreiben: Öffnen bzw. Umbenennen mit `create_new(true)` bzw. `MoveFileExW` ohne `MOVEFILE_REPLACE_EXISTING`. Bei `AlreadyExists` ` (1)`, ` (2)`, … vor der Endung anhängen, bis höchstens ` (999)`, danach Fehler.** – Atomar, ohne Race zwischen Prüfen und Schreiben.
- **MUSS: Mark-of-the-Web setzen: Nach dem Umbenennen die ADS `<pfad>:Zone.Identifier` schreiben mit dem Inhalt
  `[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=about:internet\r\n`. Schlägt das fehl (z. B. bei FAT32 oder exFAT), eine Warnung loggen und den Nutzer informieren.** – Danach warnen SmartScreen, Office (Geschützte Ansicht) und Windows vor dem Ausführen.
- **MUSS: Empfangene Dateien nie automatisch öffnen oder ausführen. Die Benachrichtigung bietet nur „Im Ordner zeigen“ an (`explorer.exe /select,<pfad>` als Argument-Array, nicht über eine Shell).** – Ein Auto-Open wäre Remote Code Execution per Dateiversand.
- **MUSS: Keine Inhaltsverarbeitung im MVP (keine Thumbnails im Rust-Code, kein Entpacken, kein EXIF-Parsing).** – Jeder Parser ist Angriffsfläche.

## 6. Links

- **MUSS: Mit `url::Url::parse` parsen. Das Schema muss exakt `http` oder `https` sein und der Host darf nicht leer sein; höchstens 2048 Zeichen.** – Alles andere wird abgelehnt.
- **MUSS: Verboten sind insbesondere `file: javascript: data: vbscript: ms-*: search-ms: ms-msdt: ms-settings: ms-officecmd: shell: mailto: tel:` und jedes andere Schema bzw. jeder andere Protocol-Handler.** – Protocol-Handler sind ein bekannter RCE-Vektor unter Windows (Follina, `search-ms`).
- **MUSS: „Links automatisch öffnen“ ist eine Einstellung, standardmäßig AUS. Wenn sie aus ist: Benachrichtigung mit Button „Öffnen“ und Anzeige der vollständigen URL.** – Der Nutzer entscheidet selbst.
- **MUSS: Öffnen nur über `tauri-plugin-opener` mit der zuvor geprüften URL, nie über `cmd /c start`, `ShellExecute` mit Rohstring oder `explorer <url>`.** – `cmd` interpretiert `&`, `|` und `^`, das wäre Command Injection.
- **SOLL: Links auf `localhost`, `127.0.0.0/8`, `[::1]` und auf den Laptop selbst nie automatisch öffnen, nur per Klick.** – Sonst wäre CSRF gegen lokale Dienste möglich.
- **SOLL: In der UI die URL mit hervorgehobener Domain anzeigen (Punycode, `xn--`, sichtbar machen).** – Erschwert Homograph-Täuschung.

## 7. Zwischenablage

- **MUSS: Text höchstens 1 MiB (UTF-8). Ungültiges UTF-8 wird mit 400 abgelehnt, NUL-Zeichen werden entfernt.** – Ein riesiger Clipboard-Inhalt lässt Zielanwendungen abstürzen.
- **MUSS: Nur als reinen Text setzen (`CF_UNICODETEXT`), nie als HTML, RTF, Dateiliste (`CF_HDROP`) oder Bild aus einem Text-Request.** – Eine Dateiliste in der Zwischenablage kann beim Einfügen in Explorer Dateien kopieren.
- **MUSS: Keine Ausführung oder Interpretation: kein Auto-Paste, kein Tastendruck-Senden, kein Öffnen von Pfaden oder URLs aus dem Text.** – Die Zwischenablage ist nur Transport.
- **MUSS: Die Vorschau in der Benachrichtigung ist auf 100 Zeichen gekürzt und reiner Text.** – Lange oder manipulierte Texte sollen die UI nicht kapern.
- **SOLL: Die Einstellung „Nicht in Windows-Zwischenablage-Verlauf/Cloud-Sync aufnehmen“ setzt die Formate `ExcludeClipboardContentFromMonitorProcessing` und `CanIncludeInClipboardHistory=0`.** – Passwörter vom iPhone sollen nicht in Win+V oder in der Cloud landen.
- **MUSS: Clipboard-Inhalte werden nie geloggt.** – Sie enthalten oft Passwörter oder 2FA-Codes.

## 8. XSS in PWA und Tauri-UI

- **MUSS: Empfangene Texte, Dateinamen, URLs und Gerätenamen nur per `textContent` bzw. `createTextNode` rendern.** – Alle diese Daten kommen vom anderen Gerät und sind nicht vertrauenswürdig.
- **MUSS: Verboten mit Daten: `innerHTML`, `outerHTML`, `insertAdjacentHTML`, `document.write`, `eval`, `new Function`, `setTimeout(string)` sowie Template-Literals, die in HTML landen.** – Das sind die klassischen XSS-Senken. Lint-Regel: `no-restricted-properties` / `no-unsanitized`.
- **MUSS: Klickbare Links: `a.href` nur setzen, wenn `new URL(x).protocol` `http:` oder `https:` ist, und immer `rel="noopener noreferrer"`, `target="_blank"` setzen.** – Verhindert `javascript:`-Links im Verlauf.
- **MUSS: Security-Header für alle PWA-Antworten:**
  - `Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' blob: data:; connect-src 'self' ws://<host>:53317; manifest-src 'self'; worker-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'` – kein Inline-Script, kein Nachladen fremder Quellen. `<host>` ist der aktuelle Host aus der Allow-List.
  - `Referrer-Policy: no-referrer` – kein Token oder URL-Leck an Links.
  - `X-Content-Type-Options: nosniff`, `X-Frame-Options: DENY` – kein MIME-Sniffing, kein Clickjacking.
  - `Cache-Control: no-store` auf `/api/*`.
- **MUSS: Keine externen CDNs, Fonts oder Analytics; alle Assets werden ins Binary eingebettet.** – Die CSP bleibt `'self'`, und Dritte bekommen keine Daten.
- **MUSS: Tauri-UI: CSP in `tauri.conf.json` (`app.security.csp`) setzen, analog zur PWA und ohne `unsafe-inline`/`unsafe-eval`.** – In der Tauri-UI führt XSS zum Zugriff auf IPC-Befehle.
- **MUSS: Tauri-Capabilities minimal halten: nur die eigenen Commands; kein `shell:allow-execute`, kein `fs:` mit Wildcard, `opener` nur mit http/https-Scope.** – XSS darf nicht zu Dateisystem- oder Prozesszugriff eskalieren.
- **MUSS: Tauri-Commands validieren ihre Argumente erneut in Rust (IDs statt Pfade).** – Der Frontend-Code gilt als potenziell kompromittiert.

## 9. Downloads PC → iPhone (Outbox)

- **MUSS: Ausgelieferte Dateien werden nur über zufällige IDs adressiert (128 Bit, z. B. UUID v4): `GET /api/outbox/{id}`. Die Zuordnung ID → Pfad liegt nur im Server-Speicher.** – Kein Pfadparameter bedeutet kein Path Traversal und keine Auflistung fremder Dateien.
- **MUSS: Nur Dateien, die der Nutzer aktiv in die Outbox gelegt hat. Unbekannte oder abgelaufene IDs ergeben 404.** – Der Server ist kein Dateibrowser.
- **MUSS: Outbox-Einträge laufen nach 24 h oder nach „Neu koppeln“ ab.** – Begrenzt das Zeitfenster für Datenabfluss.
- **MUSS: Antwort-Header:**
  - `Content-Disposition: attachment; filename="<ASCII-Fallback>"; filename*=UTF-8''<percent-encoded>`, wobei der Name ohne `"`, `\`, CR und LF ist. – Kein Inline-Rendern im Origin der PWA und keine Header-Injection.
  - `Content-Type: application/octet-stream` (Ausnahme: Allow-List `image/jpeg`, `image/png`, `image/heic` für die Vorschau, trotzdem `attachment`).
  - `X-Content-Type-Options: nosniff`, `Cache-Control: no-store`, CSP `default-src 'none'; sandbox`. – Eine hochgeladene HTML- oder SVG-Datei darf nie als Seite im PWA-Origin laufen (XSS, Token-Diebstahl).
- **MUSS: Auth auch für Downloads. Die PWA lädt per `fetch` mit Bearer-Header in einen Blob und gibt ihn dann über die Share-Sheet aus. Alternative: ein Einmal-Ticket `?dl=<zufällig>` (60 s gültig, einmal verwendbar, an die ID gebunden), nie den Token in die URL.** – `<a href>` kann keine Header setzen; ein Token in der URL würde geloggt.
- **MUSS: Clipboard-Text vom PC zum iPhone geht als JSON (`{"type":"text","text":…}`) raus und wird in der PWA nur per `textContent` gerendert.** – Wie in Abschnitt 8.

## 10. Verlauf (letzte 50 Einträge) und Logging

- **MUSS: Den Verlauf auf 50 Einträge begrenzen (Ringpuffer) und nur im `app_data_dir` speichern; der Button „Verlauf löschen“ löscht die Datei wirklich.** – Der Verlauf enthält sensible Texte.
- **SOLL: Den Verlauf von Text und Clipboard nur im RAM halten (Option „Verlauf speichern“ standardmäßig aus); Dateien zeigt der Verlauf nur als Verweis auf den Speicherort.** – Weniger persistente Geheimnisse.
- **MUSS: Logs enthalten Zeitpunkt, Route, Status, Quell-IP und Größe, aber keinen Token, keine Header, keine Query-Strings, keinen Clipboard-Text und keinen Dateiinhalt. Dateinamen nur auf Level `debug`.** – Logs gelten als öffentlich.
- **MUSS: Log-Rotation (z. B. 5 × 5 MiB) in `app_log_dir`.** – Logs sollen die Platte nicht füllen.

## 11. Sonstiges

- **MUSS: Ohne Auth sind nur diese Routen erreichbar: statische PWA-Assets, `/pair` (statisches HTML) und `GET /api/health` (Antwort `{"ok":true}` ohne Version, Hostname oder Pfade).** – Minimale Angriffsfläche ohne Token.
- **MUSS: Keine `unwrap()`/`expect()` auf Daten aus Anfragen; jeder Fehler wird zu 4xx/5xx statt zu einem Panic.** – Ein Panic im Handler darf nicht die Tray-App beenden.
- **MUSS: Fehlerantworten enthalten keine Pfade, Stacktraces oder Rust-Fehlertexte.** – Keine Informationslecks.
- **SOLL: `cargo audit` bzw. `cargo deny` in CI ausführen.** – Bekannte CVEs in Abhängigkeiten finden.

---

## Prüfliste für Code-Review

**Token und Auth**
- [ ] Der Token stammt aus `OsRng`/`getrandom`, ist 32 Byte groß und base64url-kodiert.
- [ ] Der Vergleich nutzt `subtle::ct_eq` auf SHA-256-Hashes; nirgends steht `==` auf dem Token.
- [ ] `Token` hat ein eigenes `Debug`/`Display` (`***`), und der Token taucht in keinem `tracing`-Makro auf.
- [ ] Der Token ist DPAPI-geschützt in `app_data_dir` gespeichert und wird atomar ersetzt.
- [ ] „Neu koppeln“ invalidiert den alten Token sofort, schließt alle WebSockets und leert die Outbox.
- [ ] Jede `/api/*`-Route hängt hinter der Auth-Middleware (Router-Struktur prüfen, nicht einzelne Handler).
- [ ] Der WebSocket authentifiziert sich per erster Nachricht innerhalb von 5 s; vorher fließen keine Daten.
- [ ] Die PWA entfernt den Token per `history.replaceState` aus der URL und löscht ihn bei 401.

**Netzwerk und Header**
- [ ] Der Bind geht nur an private IPs und Loopback, oder es greift der Quell-IP-Filter.
- [ ] Die Host-Allow-List gilt für alle Routen inklusive statischer Dateien und WebSocket-Upgrade.
- [ ] Ein fremder `Origin` ergibt 403, `Sec-Fetch-Site: cross-site` ergibt 403, `OPTIONS` ergibt 403.
- [ ] Es gibt keinen `CorsLayer` und keinen `Access-Control-Allow-Origin`-Header.
- [ ] Die Firewall-Regel gilt nur für das Profil Private, die eigene EXE, TCP 53317 und LocalSubnet; der Deinstaller entfernt sie.
- [ ] Der Hinweis für das Netzwerkprofil „Öffentlich“ ist implementiert; die App ändert das Profil nicht.
- [ ] Rate-Limit, Backoff bei Fehlversuchen, Verbindungs-Limit und Timeouts sind aktiv.

**Uploads**
- [ ] `DefaultBodyLimit` ist pro Route explizit gesetzt; Datei-, Gesamt- und Anzahl-Limits sowie die Prüfung des freien Speichers sind vorhanden.
- [ ] Uploads werden gestreamt; es gibt kein `.bytes()`/`to_vec()` auf dem Upload-Body.
- [ ] Die `.part`-Datei wird bei Fehlern und Abbrüchen gelöscht.
- [ ] Die Dateinamensbereinigung deckt alle 9 Schritte ab, mit Unit-Tests für mindestens diese Fälle:
  - `../../x`, `..\..\x`, `C:\x`, `\\server\share\x`
  - `a:b.exe`, `CON`, `nul.txt`, `COM¹`
  - `x.exe.`, `x.exe `, `desktop.ini`, `a.lnk`
  - Bidi-Zeichen, leerer Name, 300 Zeichen
- [ ] Es wird nie überschrieben (`create_new`), und das ` (n)`-Suffix ist getestet.
- [ ] Die ADS `Zone.Identifier` mit `ZoneId=3` wird geschrieben und der Fehlerfall behandelt.
- [ ] Empfangene Dateien werden nirgends geöffnet oder ausgeführt (`open`, `ShellExecute`, `Command::new` mit dem Dateipfad).

**Links und Zwischenablage**
- [ ] Die Schema-Prüfung `http`/`https` passiert in Rust per `Url::parse`, nicht per String-Präfix.
- [ ] „Links automatisch öffnen“ ist standardmäßig aus.
- [ ] Es gibt kein `cmd /c start` und kein `Command::new` mit einer URL.
- [ ] Clipboard-Limit 1 MiB, nur `CF_UNICODETEXT`, keine Clipboard-Inhalte in Logs.

**Frontend (PWA und Tauri)**
- [ ] Ein grep auf `innerHTML|outerHTML|insertAdjacentHTML|document.write|eval(|new Function` ergibt keine Treffer mit Daten.
- [ ] Hrefs werden nur nach der Protokollprüfung gesetzt, immer mit `rel="noopener noreferrer"`.
- [ ] CSP, `Referrer-Policy`, `nosniff` und `X-Frame-Options` sind auf allen PWA-Antworten gesetzt; es gibt keine externen Ressourcen.
- [ ] Die Tauri-CSP ist gesetzt, die Capabilities sind minimal, und Commands nehmen IDs statt Pfaden.

**Downloads (Outbox)**
- [ ] Downloads laufen nur über zufällige IDs, es gibt keinen Pfadparameter, und die IDs laufen ab.
- [ ] Antworten haben `Content-Disposition: attachment` mit bereinigtem Namen, `nosniff`, Sandbox-CSP und `no-store`.
- [ ] Downloads verlangen Auth (Bearer per `fetch` oder ein Einmal-Ticket); der Token steht nie in der URL.

**Allgemein**
- [ ] In Request-Handlern gibt es kein `unwrap()` und kein `expect()` auf Eingabedaten.
- [ ] Fehlerantworten enthalten keine Pfade und keine internen Fehlermeldungen.
- [ ] Der Hinweis „Nur im vertrauenswürdigen Heim-WLAN“ steht in der UI (Kopplungsdialog) und im README.
- [ ] `cargo audit` ist sauber.

# iSynq – Spezifikation (Schritt 1 bis 3)

Verbindlich für alle, die am Code arbeiten. Bei Widerspruch zu `docs/sicherheit-mvp.md` gilt **diese Datei** (Abweichungen stehen unten in Abschnitt 9).

iSynq verbindet ein iPhone (Safari-Web-App + iOS-Kurzbefehl) mit einem Windows-Laptop (Tauri-2-Tray-App) direkt im WLAN. Kein Account, keine Cloud.

**Umfang dieser Runde**
- Schritt 1: Koppeln per QR-Code; Text vom iPhone landet in der Windows-Zwischenablage.
- Schritt 2: Links (optional im Browser öffnen), Fotos und Dateien vom iPhone in `Downloads\iSynq`, Windows-Benachrichtigung, Verlauf (50 Einträge) in beiden Apps.
- Schritt 3 (ab 0.2.0): PC → iPhone über eine Outbox. Text, Links und Dateien legt der Nutzer am PC bereit (Fenster, Drag & Drop, Tray „Zwischenablage an iPhone senden“), die Web-App zeigt sie unter „Vom PC“.
- **Nicht** in dieser Runde: WebSocket/Push, Tastenkürzel, Explorer-Kontextmenü, Autostart, mDNS.

---

## 1. Namen und feste Werte

| Was | Wert |
|---|---|
| Produktname | `iSynq` |
| Cargo-Paket / Lib / Exe | `isynq` / `isynq_lib` / `isynq.exe` |
| Tauri-Identifier | `app.isynq.desktop` |
| Port | **47474** (TCP), gebunden an `0.0.0.0` |
| Zielordner | `<Known Folder Downloads>\iSynq` (`dirs::download_dir()` nutzt auf Windows `SHGetKnownFolderPath`) |
| App-Daten | Tauri `app_data_dir()` → `%APPDATA%\app.isynq.desktop\` |
| GitHub | `https://github.com/xeminz/iSynq` (öffentlich), Website per GitHub Pages: `https://xeminz.github.io/iSynq/` |
| Sprache der UI | Deutsch, du-Form |

Build-Hinweis: Der Projektpfad ist lang. Cargo immer mit kurzem `CARGO_TARGET_DIR` aufrufen (sonst Linker-Fehler LNK1104).

## 2. Ordner und Zuständigkeiten

```
bruecke/                      (lokaler Ordnername bleibt; Repo heißt iSynq)
  src-tauri/                  Rust – Agent "rust-core" (außer files.rs, links.rs, icons/, windows/)
    src/files.rs, links.rs    Agent "rust-files"
    icons/                    Agent "brand"
    windows/hooks.nsh         Agent "ci-release"
  src/, index.html            Tray-Fenster (Vanilla TS, Vite) – Agent "tray-ui"
  pwa/                        iPhone-Web-App (HTML/CSS/JS ohne Build) – Agent "pwa"
  pwa/icons/                  Agent "brand"
  website/                    GitHub-Pages-Seite (statisch) – Agent "docs-web"
  docs/kurzbefehl.md, README.md, docs/testen.md – Agent "docs-web"
  .github/workflows/          Agent "ci-release"
```
Niemand ändert Dateien eines anderen Agenten. Wenn etwas fehlt: im Abschlussbericht melden.

## 3. Kopplung und Anmeldung

Hintergrund (recherchiert): Eine Home-Bildschirm-Web-App hat **eigenen Speicher**, getrennt von Safari. Beim Hinzufügen übernimmt iOS ≥ 17.2 **nur Cookies**. `localStorage` wird nicht übernommen. Service Worker, `navigator.clipboard`, `navigator.share`, Notifications und `crypto.randomUUID` gibt es auf `http://192.168.x.x` nicht (kein Secure Context).

**Ablauf**
1. Tray-Fenster zeigt QR-Code mit `http://<lan-ip>:47474/#p=<kopplungscode>` und den Code als Text.
   - Kopplungscode: 8 Zeichen aus `ABCDEFGHJKLMNPQRSTUVWXYZ23456789` (OS-Zufall), gültig 10 min, **mehrfach** verwendbar innerhalb der Gültigkeit (Safari + Kurzbefehl), danach neuer Code. Button „Neuer Code“.
2. iPhone-Kamera scannt → Safari öffnet die PWA. Die PWA liest `#p=…` aus `location.hash`, entfernt ihn sofort (`history.replaceState(null, '', '/')`) und ruft `POST /api/pair` auf.
3. Server prüft den Code (Konstantzeit), legt ein **Gerät** an, antwortet mit Token + `Set-Cookie`.
4. Die PWA zeigt: „Gekoppelt ✓ – Teilen → Zum Home-Bildschirm“. Das Cookie wandert beim Hinzufügen mit.
5. Fallback (älteres iOS / Cookie fehlt): Die PWA zeigt ein Eingabefeld „Code vom PC eingeben“ → gleicher `POST /api/pair`.

**Token und Geräte**
- Geräte-Token: 32 Byte OS-Zufall, base64url ohne Padding. Server speichert **nur SHA-256-Hashes** in `devices.json` (atomar schreiben: temp + rename). Damit ist DPAPI nicht nötig.
- Gerät: `{ id: uuid, name: string, kind: "web" | "shortcut", createdAt, lastSeen, tokenHash: hex }`.
- Anmeldung an `/api/*` (außer `health`, `pair`): **entweder** Cookie `isynq_t=<token>` **oder** Header `Authorization: Bearer <token>`. Vergleich: SHA-256 des präsentierten Tokens gegen alle Hashes mit `subtle::ConstantTimeEq`.
- Cookie: `isynq_t=<token>; Path=/; HttpOnly; SameSite=Strict; Max-Age=315360000` (kein `Secure`, da http).
- Kurzbefehl-Token: In der PWA unter „Kurzbefehl einrichten“ → `POST /api/shortcut-token` (nur mit Cookie-Anmeldung) legt Gerät `kind: "shortcut"` an und liefert Token + URL. Anzeige mit Kopieren-Buttons.
- Tray-Fenster: Geräteliste mit „Entfernen“ je Gerät und „Alle Geräte entfernen“. Entfernte Tokens → sofort 401.

## 4. HTTP-API (axum, Port 47474)

Alle JSON-Antworten `Content-Type: application/json; charset=utf-8`, `/api/*` mit `Cache-Control: no-store`. Fehler: `{"error":"<code>","message":"<deutscher Text ohne Pfade>"}`.

| Methode + Pfad | Anmeldung | Body | Antwort |
|---|---|---|---|
| `GET /` und statische Dateien aus `pwa/` | nein | – | PWA (rust-embed) |
| `GET /api/health` | nein | – | `{"ok":true}` |
| `POST /api/pair` | nein (Kopplungscode) | `{"code":"ABCD2345","name":"iPhone"}` | `200 {"token","deviceId","pcName"}` + Set-Cookie; `401 {"error":"bad_code"}` |
| `GET /api/session` | ja | – | `{"deviceId","deviceName","kind","pcName","settings":{"openLinks":bool}}` |
| `POST /api/text` | ja | JSON `{"text":"…"}` **oder** `text/plain` Rohtext | `200 {"ok":true,"item":HistoryItem}` |
| `POST /api/upload` | ja | `multipart/form-data`, ein oder mehrere Felder namens `file` (Dateiname aus dem Part) | `200 {"ok":true,"items":[HistoryItem…]}` |
| `GET /api/history` | ja | – | `{"items":[HistoryItem…]}` neueste zuerst, max. 50 |
| `DELETE /api/history` | ja | – | `{"ok":true}` |
| `GET /api/outbox` | ja | – | `{"items":[OutItem…]}` neueste zuerst, max. 50; `OutItem = {id, kind: text|link|file, text?, url?, fileName?, size?, createdAt, fetched}` |
| `DELETE /api/outbox/{id}` | ja | – | `200 {"ok":true}`; unbekannt → `404` |
| `GET /api/outbox/{id}/file` | ja (Cookie oder Bearer) | – | Datei als Stream: `Content-Disposition: attachment` (ASCII + `filename*`), `Content-Type` octet-stream (Ausnahme jpeg/png/heic), CSP `default-src 'none'; sandbox`, `no-store`. Unbekannt/Text → `404`, Datei am PC weg → `410` |
| `POST /api/shortcut-token` | ja, **nur Cookie** | `{"name":"Kurzbefehl"}` optional | `{"token","url":"http://<lan-ip>:47474"}` |

**`POST /api/text` – Verhalten**
- Max. 1 MiB, gültiges UTF-8, NUL entfernt, leer (nach trim) → 400 `empty`.
- Ist der getrimmte Text **genau ein** http(s)-Link (`links::as_single_link`) → Eintrag `kind:"link"`:
  - Link kommt in die Zwischenablage.
  - Einstellung `openLinks` an **und** kein lokales Ziel (`links::is_local_target`) → im Standardbrowser öffnen (`tauri-plugin-opener`, `open_url`).
  - Benachrichtigung „Link empfangen“ + Domain.
- Sonst `kind:"text"`: Text in die Windows-Zwischenablage (`app.clipboard().write_text`, auf blockierendem Thread, 3 Versuche mit 100 ms Pause), Benachrichtigung „Text in Zwischenablage“ + erste 100 Zeichen.

**`POST /api/upload` – Verhalten**
- Limits: 2 GiB je Datei, 4 GiB und 50 Dateien je Anfrage (`DefaultBodyLimit::max(4 GiB)` nur auf dieser Route, sonst 1 MiB).
- Jede Datei über `files::save_field(target_dir, raw_name, &mut field, 2 GiB)`. Typ wird nicht interpretiert (HEIC bleibt HEIC).
- Pro Anfrage **eine** Benachrichtigung: „Foto empfangen“ / „3 Dateien empfangen“ + Name(n). Klick darauf öffnet nichts automatisch.
- Fehler bei einer Datei → bis dahin gespeicherte bleiben, Antwort 4xx/5xx mit `message` aus `SaveError`.

**HistoryItem**
```json
{ "id": "uuid", "kind": "text" | "link" | "file", "direction": "in",
  "text": "…" , "url": "https://…", "fileName": "IMG_0001.heic", "size": 123456,
  "createdAt": "2026-12-04T18:00:00Z", "deviceName": "iPhone" }
```
Felder je nach `kind` (`text` → text; `link` → url; `file` → fileName, size). Der Dateipfad wird **nie** über HTTP ausgeliefert.
Verlauf: Ringpuffer 50, gespeichert in `history.json` im App-Datenordner (atomar). Nach jeder Änderung Tauri-Event `history-changed` an das Fenster.

**Server-Schutz (Kurzfassung, Details in sicherheit-mvp.md)**
- Host-Allow-List (aktuelle LAN-IPs, `localhost`, `127.0.0.1`, Rechnername, jeweils mit/ohne `:47474`) für **alle** Anfragen, sonst 421.
- `Origin` vorhanden → muss `http://<erlaubter Host>:47474` sein, sonst 403. `Sec-Fetch-Site: cross-site` → 403. `OPTIONS` → 403. Kein CorsLayer.
- Quell-IP nur Loopback, RFC 1918, Link-Local (`ConnectInfo<SocketAddr>`), sonst Verbindung ablehnen.
- Fehlversuche (401 / falscher Code) pro IP: ab 5 in 60 s → 60 s Sperre (429), verdoppelnd bis 15 min. Nur im RAM.
- PWA-Antworten: CSP `default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data: blob:; connect-src 'self'; manifest-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'`, `Referrer-Policy: no-referrer`, `X-Content-Type-Options: nosniff`, `X-Frame-Options: DENY`.
- Kein `unwrap/expect` auf Eingaben, keine Tokens/Texte/Header in Logs.

## 5. Tauri-Fenster (Tray-UI) – Commands und Events

Fenster 420×640, nicht in der Taskleiste nötig, schließen = verstecken. Tray: Linksklick öffnet, Menü „Öffnen“, „Ordner iSynq öffnen“, „Beenden“.

Commands (Rust `#[tauri::command]`, Namen exakt so, Rückgaben als JSON via serde, camelCase):
| Command | Argumente | Rückgabe |
|---|---|---|
| `get_status` | – | `{ port, pcName, addresses:[{ip, adapter}], selectedIp, url, networkPublic: bool \| null, devices:[{id,name,kind,createdAt,lastSeen}], settings:{openLinks}, serverRunning: bool, serverError: string \| null }` |
| `get_pairing` | `{ renew: bool }` | `{ code, expiresAt, url, qrSvg }` (qrSvg = SVG-String vom `qrcode`-Crate; die UI setzt ihn als `img.src = "data:image/svg+xml;utf8," + encodeURIComponent(svg)`, nie per innerHTML) |
| `set_selected_ip` | `{ ip }` | `null` – nur IPs aus `addresses` erlaubt |
| `get_history` | – | `HistoryItem[]` |
| `clear_history` | – | `null` |
| `copy_history_item` | `{ id }` | `null` – Text/Link in Zwischenablage |
| `open_target_folder` | – | `null` |
| `reveal_history_file` | `{ id }` | `null` – Explorer mit Datei markiert (nur IDs, Pfad bleibt in Rust) |
| `set_open_links` | `{ value: bool }` | `null` |
| `remove_device` | `{ id }` | `null` |
| `remove_all_devices` | – | `null` – leert auch die Outbox |
| `get_outbox` | – | `OutItem[]` |
| `send_text_to_phone` | `{ text }` | `OutItem` – einzelner http(s)-Link wird `kind: link`, max. 1 MB |
| `pick_files_for_phone` | – | `{ added, skipped }` – öffnet den Dateidialog in Rust, Pfade kommen nie aus der Web-View |
| `remove_outbox_item` | `{ id }` | `null` |
| `clear_outbox` | – | `null` |
| `check_update` / `install_update` | – | `{ current, latest, available }` / `null` (lädt, prüft SHA-256, startet Installer, beendet App) |
Event: `history-changed` (ohne Payload) → UI lädt `get_history` neu; `devices-changed` und `outbox-changed` analog. `outbox-dropped` (`{added, skipped}`) nach Drag & Drop von Dateien ins Fenster (Pfade aus dem Tauri-Fensterereignis in Rust).

Adresswahl: `local_ip_address::list_afinet_netifas()`, nur IPv4 privat (10/8, 172.16/12, 192.168/16), ohne Adapter mit `vEthernet|WSL|Hyper-V|VirtualBox|VMware|Tailscale|ZeroTier|WireGuard|VPN|Loopback` im Namen; WLAN-Adapter bevorzugen. Gewählte IP in `settings.json` merken.
Netzwerkprofil: `powershell -NoProfile -Command "(Get-NetConnectionProfile).NetworkCategory"` mit `CREATE_NO_WINDOW`, beim Fensteröffnen; `Public` → `networkPublic: true`. UI zeigt dann den Hinweis aus sicherheit-mvp.md §2 (Profil auf *Privat* stellen).

UI-Aufbau: Kopf mit Status (Server läuft / Fehler, Adresse), QR-Karte (QR, Code, Ablaufzeit, „Neuer Code“, Hinweis „Nur im eigenen WLAN“), Hinweisbox Öffentliches Netz, Verlauf (Liste mit Kopieren / „Im Ordner zeigen“), Einstellungen (Links automatisch öffnen, Geräte). CSP in `tauri.conf.json`: `default-src 'self'; img-src 'self' data:; style-src 'self'; script-src 'self'`.

## 6. PWA (pwa/)

Reines HTML/CSS/JS (ES-Module, keine Bibliotheken, keine externen Ressourcen, kein Inline-Script/-Style wegen CSP). Dateien: `index.html`, `app.js`, `style.css`, `manifest.webmanifest` (name/short_name „iSynq“, `display: standalone`, `start_url: "/"`, `scope: "/"`, Icons aus `pwa/icons/`), `apple-touch-icon` 180×180.
- Start: Hash `#p=` vorhanden → koppeln. Sonst `GET /api/session` (Cookie) → angemeldet oder Kopplungsbildschirm.
- Hauptansicht: Textfeld + „An PC senden“; „Fotos & Dateien“ (`<input type="file" multiple>` ohne `accept`, damit iOS Fotos, Kamera und Dateien anbietet) – Upload **eine Datei pro Anfrage, nacheinander**, mit Fortschritt (XMLHttpRequest `upload.onprogress`); Verlauf mit „Kopieren“ (Text/Link) und klickbaren Links (nur http/https, `rel="noopener noreferrer"`, `target="_blank"`); „Kurzbefehl einrichten“ (zeigt URL + Token mit Kopieren-Buttons, Link zur Anleitung auf der Website); Hinweis „Zum Home-Bildschirm hinzufügen“ wenn nicht `navigator.standalone`.
- Kopieren: `navigator.clipboard` existiert nicht → offscreen `<textarea readonly>` (font-size 16px, nicht `display:none`), `select()` + `setSelectionRange(0, len)` + `document.execCommand('copy')`, **synchron** im Klick-Handler (vorher kein `await`).
- Verlauf neu laden bei `visibilitychange` → visible, nach jedem Senden und alle 10 s solange sichtbar.
- 401 → Kopplungsbildschirm „Bitte neu koppeln“.
- Alle Fremddaten per `textContent`. IDs clientseitig mit `crypto.getRandomValues`.
- Gestaltung: mobil zuerst, iOS-ähnlich, Hell/Dunkel per `prefers-color-scheme`, `viewport-fit=cover` + safe-area-Abstände, Schrift `-apple-system`.

## 7. iOS-Kurzbefehl (Anleitung, kein Download)

Ein `.shortcut` kann unter Windows nicht signiert werden → Schritt-für-Schritt-Anleitung (docs/kurzbefehl.md + Website). Kurzbefehl „An PC senden“:
1. Im Share-Sheet zeigen; Eingabe: Text, URLs, Safari-Webseiten, Bilder, Dateien. Falls keine Eingabe: Zwischenablage abrufen.
2. Text-Aktion `URL` = `http://<ip>:47474`, Text-Aktion `TOKEN` = Token aus der PWA.
3. Wenn Eingabe Bilder/Dateien enthält: „Wiederhole mit jedem“ → „Inhalte von URL abrufen“ POST `URL/api/upload`, Header `Authorization: Bearer TOKEN`, Body „Formular“, Feld `file` (Typ Datei) = Wiederholungsobjekt.
4. Sonst (Text/Link/Webseite – bei Webseite vorher „URLs aus Eingabe abrufen“): POST `URL/api/text`, Header wie oben, Body JSON `text` = Eingabe.
5. „Mitteilung anzeigen“: „An PC gesendet“.
Hinweise: Kurzbefehl **nicht** per iCloud-Link teilen (enthält Token); bei geänderter PC-IP die URL anpassen; beim ersten Senden fragt iOS nach Erlaubnis („Immer erlauben“).

## 8. Windows-Einrichtung (für Doku)

- WLAN-Profil auf **Privat** stellen (Einstellungen → Netzwerk und Internet → WLAN → Netzwerk → Netzwerkprofiltyp).
- Firewall-Regel (Installer legt sie an; für Entwicklung manuell als Admin):
  `New-NetFirewallRule -DisplayName "iSynq" -Direction Inbound -Action Allow -Protocol TCP -LocalPort 47474 -Profile Private -RemoteAddress LocalSubnet`
- Installer: NSIS, `installMode: "perMachine"`, Hook `src-tauri/windows/hooks.nsh` legt Regel an (`netsh advfirewall firewall add rule name="iSynq" dir=in action=allow program="$INSTDIR\isynq.exe" protocol=TCP localport=47474 profile=private remoteip=localsubnet`) und entfernt sie bei Deinstallation. Unsigniert → SmartScreen-Hinweis „Weitere Informationen → Trotzdem ausführen“.
- Benachrichtigungen erscheinen im Dev-Modus als „Windows PowerShell“; nach Installation als iSynq.

## 9. Abweichungen von sicherheit-mvp.md (diese Datei gilt)

1. Anmeldung: Cookie (`HttpOnly`, `SameSite=Strict`) **oder** Bearer – statt nur Bearer/localStorage (wegen getrennter Home-Bildschirm-Speicher). CSRF-Schutz über SameSite=Strict + Origin-/Host-Prüfung + Sec-Fetch-Site.
2. QR enthält einen **Kopplungscode** (10 min), nicht den Geräte-Token. Geräte-Tokens pro Gerät, gespeichert nur als SHA-256 → kein DPAPI.
3. Bind an `0.0.0.0` + Quell-IP-Filter (kein Neu-Binden pro Interface).
4. Kein WebSocket. Die Web-App fragt `/api/outbox` zusammen mit dem Verlauf alle 10 s ab, solange sie offen ist. Outbox nur im Speicher (Neustart leert sie), 24 h, max. 50 Einträge.
   Downloads (§9 dort): Auth über das HttpOnly-Cookie, das Safari bei der Navigation auf denselben Origin mitschickt (`<a href download>`), oder Bearer (Kurzbefehl). Kein Blob/Share-Sheet (über HTTP nicht verfügbar) und kein Einmal-Ticket nötig; der Token steht nie in der URL.
5. Verlauf wird gespeichert (`history.json`), mit „Verlauf löschen“ in beiden Apps.
6. Log-Rotation und allgemeines Requests/s-Limit: SOLL, nicht Pflicht in dieser Runde.
7. Firewall-Regel im Installer nutzt `netsh` (gleiche Parameter wie dort).

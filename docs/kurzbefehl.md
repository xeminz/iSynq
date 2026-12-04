# iOS-Kurzbefehl für iSynq

Mit dem Kurzbefehl schickst du Text, Links, Fotos und Dateien direkt aus dem Teilen-Menü an deinen PC, ohne die Web-App zu öffnen.

Einen fertigen Kurzbefehl zum Laden gibt es nicht: Unter Windows lässt sich keine `.shortcut`-Datei signieren. Du baust ihn einmal selbst. Das dauert etwa 10 Minuten.

> **Hinweis zu den Bezeichnungen:** Die Aktionsnamen stammen aus der Kurzbefehle-App auf Deutsch (iOS 17/18). Je nach iOS-Version können einzelne Feldnamen leicht abweichen. Nicht auf jeder Version geprüft sind vor allem die Aktion **„Typ abrufen“** und die Feldnamen in **„Inhalte von URL abrufen“** (Methode, Header, Anfragetext). Wenn etwas anders heißt, such nach dem ähnlichsten Eintrag.

## Vorbereitung

1. iSynq läuft auf dem PC, dein iPhone ist gekoppelt.
2. Öffne die iSynq-Web-App auf dem iPhone und tippe auf **„Kurzbefehl einrichten“**.
3. Du siehst zwei Werte mit Kopieren-Buttons:
   - **URL**, z. B. `http://192.168.178.23:47474`
   - **Token**, eine lange Zeichenkette

   Lass die Seite offen. Du kopierst die Werte gleich nacheinander.

**Wichtig:** Der Kurzbefehl enthält deinen Token. **Teile ihn nie per iCloud-Link** und schick ihn niemandem. Wer den Token hat, kann Dateien auf deinen PC schicken. Falls es doch passiert: Gerät „Kurzbefehl“ in der Windows-App entfernen und neu einrichten.

## Kurzbefehl „An PC senden“

### 1. Anlegen und Teilen-Menü einschalten

1. Öffne die App **Kurzbefehle** → Tab **Kurzbefehle** → **+** (oben rechts).
2. Tippe oben auf den Namen und nenne ihn **An PC senden**.
3. Tippe auf das **ⓘ** (Details) unten bzw. oben und schalte **„Im Share-Sheet anzeigen“** ein. Tippe auf **Fertig**.
4. Oben im Kurzbefehl steht jetzt ein Block wie **„Empfange Beliebig von Share-Sheet“**.
   - Tippe auf **Beliebig** und lass nur diese Typen an: **Bilder, Dateien, Medien, Safari-Webseiten, Text, URLs**.
   - Darunter steht **„Falls keine Eingabe: Fortfahren“**. Tippe auf **Fortfahren** und wähle **Zwischenablage abrufen**.

   So sendet der Kurzbefehl den Inhalt der Zwischenablage, wenn du ihn ohne Teilen startest.

### 2. URL und Token hinterlegen

5. Füge die Aktion **„Text“** hinzu und füge die **URL** aus der Web-App ein (z. B. `http://192.168.178.23:47474`, ohne `/` am Ende).
6. Füge darunter **„Variable festlegen“** hinzu. Name: **PC**. Eingabe: **Text** (die Ausgabe der vorigen Aktion).
7. Füge noch einmal **„Text“** hinzu und füge den **Token** ein.
8. Füge **„Variable festlegen“** hinzu. Name: **TOKEN**. Eingabe: **Text**.

### 3. Eingabe unterscheiden

9. Füge **„Typ abrufen“** hinzu. Eingabe: **Kurzbefehleingabe**.
10. Füge **„Wenn“** hinzu. Stell es so ein: **Wenn `Typ` `enthält` `Text`**.

    Die Kurzbefehle-App legt automatisch **Sonst** und **Ende Wenn** an.

### 4. Zweig „Text“ (zwischen Wenn und Sonst)

11. Zieh **„Inhalte von URL abrufen“** zwischen **Wenn** und **Sonst** und richte sie so ein:
    - **URL:** Tippe ins URL-Feld, setz die Variable **PC** ein und tipp direkt dahinter `/api/text`.
    - Tippe auf den Pfeil **›** bzw. **„Mehr anzeigen“**, damit die Optionen erscheinen.
    - **Methode:** `POST`
    - **Header:** „Neuen Header hinzufügen“ → Schlüssel `Authorization`, Wert: `Bearer ` (mit Leerzeichen) und dahinter die Variable **TOKEN**.
    - **Anfragetext:** **JSON** → „Neues Feld hinzufügen“ → **Text** → Schlüssel `text`, Wert: Variable **Kurzbefehleingabe**.

### 5. Zweig „Link oder Foto/Datei“ (zwischen Sonst und Ende Wenn)

12. Zieh **„URLs aus Eingabe abrufen“** unter **Sonst**. Eingabe: **Kurzbefehleingabe**.
13. Darunter ein zweites **„Wenn“**: **Wenn `URLs` `hat beliebigen Wert`**.
14. Zwischen dieses **Wenn** und sein **Sonst**: **„Inhalte von URL abrufen“** wie in Schritt 11, aber im JSON-Feld `text` als Wert die Variable **URLs**.

    Tipp: Halt die Aktion aus Schritt 11 gedrückt → **Duplizieren** und zieh die Kopie hierher. Dann nur den Wert tauschen.
15. Zwischen das zweite **Sonst** und sein **Ende Wenn**: **„Wiederholen mit jedem“**. Eingabe: **Kurzbefehleingabe**.
16. In die Wiederholung (vor **Ende Wiederholung**): **„Inhalte von URL abrufen“**:
    - **URL:** Variable **PC**, dahinter `/api/upload`
    - **Methode:** `POST`
    - **Header:** Schlüssel `Authorization`, Wert `Bearer ` + Variable **TOKEN**
    - **Anfragetext:** **Formular** → „Neues Feld hinzufügen“ → **Datei** → Schlüssel `file`, Wert: Variable **Wiederholungsobjekt**.

### 6. Rückmeldung

17. Ganz unten, nach dem letzten **Ende Wenn**: **„Mitteilung anzeigen“** mit dem Text `An PC gesendet`.

### So sieht der fertige Kurzbefehl aus

```
Empfange Bilder, Dateien, Medien, Safari-Webseiten, Text, URLs von Share-Sheet
  Falls keine Eingabe: Zwischenablage abrufen
Text  http://192.168.178.23:47474
Variable festlegen  PC = Text
Text  <dein Token>
Variable festlegen  TOKEN = Text
Typ abrufen  von Kurzbefehleingabe
Wenn  Typ  enthält  Text
    Inhalte von URL abrufen   POST  PC/api/text    JSON  text = Kurzbefehleingabe
Sonst
    URLs aus Eingabe abrufen  von Kurzbefehleingabe
    Wenn  URLs  hat beliebigen Wert
        Inhalte von URL abrufen   POST  PC/api/text    JSON  text = URLs
    Sonst
        Wiederholen mit jedem  Kurzbefehleingabe
            Inhalte von URL abrufen   POST  PC/api/upload   Formular  file = Wiederholungsobjekt
        Ende Wiederholung
    Ende Wenn
Ende Wenn
Mitteilung anzeigen  An PC gesendet
```

Jede „Inhalte von URL abrufen“-Aktion hat den Header `Authorization: Bearer <TOKEN>`.

### Benutzen

- **Aus einer App:** Teilen → **An PC senden**. Wenn er nicht in der Liste steht: ganz nach unten → **Aktionen bearbeiten** → hinzufügen.
- **Aus Fotos:** Fotos auswählen → Teilen → **An PC senden**. Jedes Foto geht einzeln raus und landet in `Downloads\iSynq`.
- **Ohne Teilen** (z. B. aus der Kurzbefehle-App): sendet die Zwischenablage.

Beim ersten Senden fragt iOS, ob der Kurzbefehl Daten an deine PC-Adresse senden darf. Wähle **„Immer erlauben“**. Bei Fotos kommt eine ähnliche Frage für den Zugriff auf die Dateien.

## Mini-Kurzbefehl „Zwischenablage an PC“

Ein Tipp, und was du auf dem iPhone kopiert hast, liegt am PC in der Zwischenablage. Gut für den Home-Bildschirm oder „Auf Rückseite tippen“.

1. Neuer Kurzbefehl, Name **Zwischenablage an PC**.
2. **„Zwischenablage abrufen“**
3. **„Inhalte von URL abrufen“**:
   - **URL:** deine URL aus der Web-App, dahinter `/api/text` (z. B. `http://192.168.178.23:47474/api/text`)
   - **Methode:** `POST`
   - **Header:** `Authorization` = `Bearer <dein Token>`
   - **Anfragetext:** **JSON** → Feld **Text**, Schlüssel `text`, Wert: Variable **Zwischenablage**
4. **„Mitteilung anzeigen“**: `An PC gesendet`

Der Mini-Kurzbefehl schickt nur Text. Für Fotos nimm „An PC senden“.

**Auf den Home-Bildschirm:** Im Kurzbefehl auf **ⓘ** → **Zum Home-Bildschirm**.

**Auf die Rückseite tippen:** Einstellungen → **Bedienungshilfen** → **Tippen** → **Auf Rückseite tippen** → **Doppeltippen** → **Zwischenablage an PC**.

## Einfachere Variante, falls die Verzweigung nicht klappt

Wenn der falsche Zweig läuft (z. B. ein Foto kommt als Text an), kannst du statt eines großen Kurzbefehls zwei kleine bauen. Das Teilen-Menü zeigt dann je nach Inhalt nur den passenden an:

- **„Text an PC“**: empfängt nur *Text, URLs, Safari-Webseiten*, falls keine Eingabe: *Zwischenablage abrufen*. Darin: PC und TOKEN (Schritt 5–8), dann Schritt 11. **„URLs aus Eingabe abrufen“** brauchst du nur, wenn du Safari-Webseiten teilst.
- **„Dateien an PC“**: empfängt nur *Bilder, Medien, Dateien*. Darin: Schritt 5–8, dann Schritt 15–16 und die Mitteilung.

## Fehlerbehebung

Die Aktion „Inhalte von URL abrufen“ meldet einen Fehler vom PC nicht von selbst. Zum Prüfen kannst du direkt danach vorübergehend **„Ergebnis anzeigen“** einfügen. Du siehst dann die Antwort des PCs.

| Was du siehst | Ursache | Lösung |
|---|---|---|
| `{"error":"unauthorized"}` oder Status 401 | Token falsch oder das Gerät wurde in der Windows-App entfernt | In der Web-App **„Kurzbefehl einrichten“** erneut öffnen, neuen Token kopieren und in der Text-Aktion (Schritt 7) ersetzen |
| „Verbindung zum Server konnte nicht hergestellt werden“ oder Zeitüberschreitung | PC aus, iSynq läuft nicht, anderes WLAN, Firewall oder WLAN-Profil *Öffentlich* | iSynq am PC starten. Gleiches WLAN prüfen. Am PC das WLAN-Profil auf *Privat* stellen. Firewall-Regel prüfen (siehe [Testanleitung](testen.md), Schritt 2) |
| Ging bisher, jetzt nicht mehr | Der PC hat eine neue IP bekommen | Aktuelle Adresse in der Windows-App ablesen und die URL in der Text-Aktion (Schritt 5) anpassen. Tipp: Im Router dem PC eine feste IP geben |
| iOS fragt bei jedem Senden nach Erlaubnis | Du hast „Einmal erlauben“ gewählt | Beim nächsten Mal **„Immer erlauben“**. Oder: Kurzbefehl → ⓘ → **Datenschutz** und dort zurücksetzen |
| `{"error":"empty"}` | Es kam leerer Text an (z. B. leere Zwischenablage) | Etwas kopieren bzw. teilen und erneut senden |
| Status 429 | Zu viele Fehlversuche, der PC sperrt kurz | 1 Minute warten, dann Token prüfen |
| Ein PDF kommt als Link statt als Datei an | „URLs aus Eingabe abrufen“ findet Links im PDF | PDF über die Web-App senden oder die einfachere Variante mit zwei Kurzbefehlen nutzen |
| Der falsche Zweig läuft | Der Typname heißt auf deinem iPhone anders | Nach „Typ abrufen“ kurz **„Ergebnis anzeigen“** einfügen, Typ ablesen und die Bedingung in Schritt 10 anpassen |

Weitere Hilfe: [Testanleitung](testen.md).

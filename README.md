# 📊 Orgasmus Tracker Telegram Bot (Rust Edition 🦀)

Ein privater Telegram-Bot in **Rust** zur Erfassung und Auswertung persönlicher Orgasmus-Protokolle. Einträge werden im Chat über Buttons und kurze Texteingaben erfasst, lokal in einer **SQLite**-Datenbank gespeichert und lassen sich als Liste, Statistik oder CSV-Export abrufen.

Technische Basis: **teloxide 0.17** (Telegram-Framework mit Dialog-Zustandsmaschine), **Tokio** (asynchrone Laufzeit), **SQLx** (SQLite mit WAL-Modus und Foreign Keys), **Docker** (Multi-Stage-Build, Non-Root-Container) und eine **GitHub-Actions**-Pipeline, die Tests ausführt und das Image in der **GitHub Container Registry** (`ghcr.io`) veröffentlicht.

Aktuelle Version: **1.6.0** (siehe [Versionshistorie](#-versionshistorie)).

---

## 📑 Inhalt

- [✨ Funktionen im Überblick](#-funktionen-im-überblick)
- [📱 Bedienung](#-bedienung)
  - [Befehle](#befehle)
  - [Einfacher Eintrag](#einfacher-eintrag)
  - [Ausführlicher Eintrag Schritt für Schritt](#ausführlicher-eintrag-schritt-für-schritt)
  - [Mehrfachauswahl: Personen und Stichworte](#mehrfachauswahl-personen-und-stichworte)
  - [Fertigstellen und Abbrechen](#fertigstellen-und-abbrechen)
  - [Verlauf und Löschen (`/liste`)](#verlauf-und-löschen-liste)
  - [Statistiken (`/statistik`)](#statistiken-statistik)
  - [CSV-Export (`/export`)](#csv-export-export)
  - [Verhalten in Gruppen und bei fremden Nutzern](#verhalten-in-gruppen-und-bei-fremden-nutzern)
  - [Freischaltung neuer Nutzer](#freischaltung-neuer-nutzer)
  - [Adminbereich (`/admin`)](#adminbereich-admin)
- [🔒 Datenschutz und Sicherheit](#-datenschutz-und-sicherheit)
- [🚀 Einrichtung](#-einrichtung)
  - [1. Bot bei Telegram anlegen](#1-bot-bei-telegram-anlegen)
  - [2. Eigene Telegram-User-ID herausfinden](#2-eigene-telegram-user-id-herausfinden)
  - [3. Konfiguration (`.env`)](#3-konfiguration-env)
- [🐳 Betrieb mit Docker Compose](#-betrieb-mit-docker-compose)
  - [Starten, Logs, Stoppen](#starten-logs-stoppen)
  - [Update](#update)
  - [Bestimmte Version verwenden und Rollback](#bestimmte-version-verwenden-und-rollback)
  - [Backup und Wiederherstellung](#backup-und-wiederherstellung)
  - [Eigenes Image bauen (z.B. für ARM)](#eigenes-image-bauen-zb-für-arm)
- [📋 Datenbank](#-datenbank)
- [🧩 Architektur](#-architektur)
- [💻 Lokale Entwicklung und Tests](#-lokale-entwicklung-und-tests)
- [🔄 CI/CD mit GitHub Actions](#-cicd-mit-github-actions)
- [🩺 Fehlerbehebung und FAQ](#-fehlerbehebung-und-faq)
- [📦 Versionshistorie](#-versionshistorie)
- [📜 Lizenz](#-lizenz)

---

## ✨ Funktionen im Überblick

- **⚡ Einfacher Eintrag:** ein Klick, gespeichert mit aktuellem Datum und aktueller Uhrzeit.
- **📝 Ausführlicher Eintrag:** geführte Erfassung von Datum/Uhrzeit, Begleitung, Personen, Ort, Qualität (1 bis 10), Stichworten und Notiz.
- **👥 Mehrere Personen pro Eintrag:** Nach „Mit anderer Person“ lassen sich beliebig viele Personen an- und abwählen, z.B. für einen Dreier. Neue Namen werden einfach eingetippt.
- **🏷️ Stichworte:** bis zu 5 vordefinierte Stichworte aus der Konfiguration plus bis zu 10 eigene, die man ebenfalls einfach eintippt.
- **💡 Lernende Vorschläge:** Orte, Personen und eigene Stichworte werden aus den eigenen bisherigen Einträgen vorgeschlagen, die häufigsten zuerst.
- **📜 Verlauf mit Löschfunktion:** alle Einträge zum Durchblättern (10 pro Seite), mit Mehrfachauswahl und Sicherheitsabfrage zum Löschen.
- **📈 Statistiken:** Zeiträume, Begleitung, Ø Qualität, Serien und Pausen, Wochentage und Tageszeiten, Top Orte, Top Partner, Top Stichworte.
- **📄 CSV-Export:** alle eigenen Einträge als Excel-taugliche CSV-Datei direkt im Chat.
- **👥 Mehrere Nutzer:** Neue Nutzer fragen direkt im Bot eine Freischaltung an; ein Admin nimmt sie per Button an oder lehnt sie ab. Keine User-IDs mehr in der `.env` pflegen.
- **🛠️ Adminbereich (`/admin`):** Nutzerliste mit Name, Username, Anzahl der Einträge und letztem Eintrag; Anfragen bearbeiten; Nutzer pausieren (nur noch lesen) und wieder aktivieren; alle Daten eines Nutzers nach doppelter Bestätigung löschen.
- **🔒 Privat:** Betrieb nur in privaten Chats, Daten in der eigenen SQLite-Datei, jeder Nutzer sieht nur seine eigenen Daten. Auch Admins sehen keine Einträge anderer Nutzer.
- **🐳 Einfacher Betrieb:** fertiges Docker-Image, `docker-compose.yml`, automatische Datenbank-Migrationen beim Start.

---

## 📱 Bedienung

### Befehle

Die Befehle werden beim Start des Bots automatisch im Telegram-Menü registriert, außer `/start` (sendet Telegram selbst beim ersten Kontakt) und `/admin`.

| Befehl | Aliase | Funktion |
| :--- | :--- | :--- |
| `/start` | – | Begrüßung mit Befehlsübersicht. Beendet einen laufenden Dialog. |
| `/orgasmus` | – | Startet einen neuen Eintrag (einfach oder ausführlich). Ein laufender Eintrag wird dabei verworfen. |
| `/liste` | `/letzte`, `/list` | Zeigt alle Einträge seitenweise (10 pro Seite, neueste zuerst), mit Löschfunktion. |
| `/statistik` | `/stats` | Zeigt persönliche Statistiken. |
| `/export` | – | Schickt alle eigenen Einträge als CSV-Datei. |
| `/hilfe` | `/help` | Zeigt alle für dich verfügbaren Befehle zum Antippen, die Schritte des ausführlichen Eintrags und den Ansprechpartner (`SUPPORT_CONTACT` in `src/handlers.rs`). |
| `/abbrechen` | `/cancel` | Bricht den laufenden Dialog ab („❌ Vorgang abgebrochen.“). |
| `/admin` | – | Nur für Admins: öffnet den [Adminbereich](#adminbereich-admin). Steht bei Admins in `/hilfe`, aber nicht im Telegram-Menü. |

Jeder Befehl entfernt die Buttons der vorherigen Bot-Nachricht, damit keine veralteten Buttons stehen bleiben. Außerhalb eines Dialogs reagiert der Bot nur auf Befehle.

### Einfacher Eintrag

1. `/orgasmus` senden.
2. **⚡ Einfach (Jetzt)** antippen.
3. Der Eintrag ist sofort gespeichert:

   ```text
   ✅ Einfacher Orgasmus erfolgreich gespeichert!

   📅 Datum & Uhrzeit: 13.12.2026 um 09:30 Uhr
   ```

Ein einfacher Eintrag enthält nur Datum und Uhrzeit (in der konfigurierten Zeitzone `TZ`). Er zählt in allen Zeit-Statistiken mit (Zeiträume, Serien, Wochentage, Tageszeiten), aber nicht bei Begleitung, Qualität, Orten, Personen und Stichworten.

### Ausführlicher Eintrag Schritt für Schritt

```mermaid
flowchart TD
    A["/orgasmus"] --> B{"Einfach oder ausführlich?"}
    B -- "⚡ Einfach" --> S1["✅ Sofort gespeichert"]
    B -- "📝 Ausführlich" --> C["📅 Datum & Uhrzeit"]
    C --> D{"👥 Begleitung"}
    D -- "👤 Alleine" --> F["📍 Ort"]
    D -- "👥 Mit anderer Person" --> E["👥 Personen (Mehrfachauswahl)"]
    E -- "➡️ Weiter" --> F
    F --> G["⭐ Qualität 1–10"]
    G -- "KEYWORDS gesetzt" --> H["🏷️ Stichworte (Mehrfachauswahl)"]
    G -- "keine KEYWORDS" --> I["📝 Beschreibung"]
    H -- "➡️ Weiter" --> I
    I --> S2["✅ Gespeichert + Zusammenfassung"]
```

In jedem Schritt gibt es zusätzlich **✅ Fertigstellen** (sofort speichern) und **❌ Abbruch** (Entwurf verwerfen), siehe [Fertigstellen und Abbrechen](#fertigstellen-und-abbrechen).

#### 1. 📅 Datum und Uhrzeit

- **🕒 Jetzt (Aktuelle Zeit)** übernimmt den aktuellen Zeitpunkt.
- Oder Datum und Uhrzeit als Text schicken. Akzeptiert werden:
  - `TT.MM.JJJJ HH:MM`, z.B. `12.12.2026 22:15` (empfohlen)
  - `TT.MM.JJJJ HH:MM:SS`
  - `JJJJ-MM-TT HH:MM` und `JJJJ-MM-TT HH:MM:SS`, z.B. `2026-12-12 22:15`
  - ISO-Form mit `T`, z.B. `2026-12-12T22:15:00`
- Gespeichert wird minutengenau (`JJJJ-MM-TT HH:MM`), Sekunden fallen weg.
- Ein Zeitpunkt in der Zukunft wird abgelehnt („⚠️ Ungültiges Datum! Das Datum darf nicht in der Zukunft liegen.“), ein unlesbares Format ebenso („⚠️ Ungültiges Datumsformat!“). Der Bot fragt dann erneut.

#### 2. 👥 Begleitung

„Warst du alleine oder mit einer anderen Person?“

- **👤 Alleine:** weiter zum Ort.
- **👥 Mit anderer Person:** weiter zur Personen-Auswahl.

#### 3. 👥 Personen (nur bei „Mit anderer Person“)

Eine Mehrfachauswahl wie bei den Stichworten:

- Angezeigt werden die **10 häufigsten Personen** aus deinen bisherigen Einträgen als Buttons (`⬜` = nicht ausgewählt, `☑️` = ausgewählt). Bei Gleichstand stehen die zuletzt verwendeten vorne.
- Ein Tipp auf einen Button wählt die Person an oder ab.
- **Neue Namen** schickst du einfach als Nachricht, mehrere mit Komma oder Zeilenumbruch getrennt, z.B. `Julia, Alex`. Jeder Name darf höchstens 100 Zeichen lang sein. Neue Namen erscheinen sofort als Button und sind schon ausgewählt.
- Weiter geht es **nur** mit **➡️ Weiter**. Der Button zeigt die Zahl der ausgewählten Personen, z.B. `➡️ Weiter (2)`.

Alle Regeln (Groß-/Kleinschreibung, volle Auswahl usw.) stehen unter [Mehrfachauswahl](#mehrfachauswahl-personen-und-stichworte).

#### 4. 📍 Ort

- Bis zu **4 Vorschläge** aus deinen bisherigen Einträgen (die häufigsten, bei Gleichstand die zuletzt verwendeten). Ein Tipp übernimmt den Ort und geht direkt weiter.
- **✏️ Neuen Ort eingeben** blendet die Vorschläge aus; danach den Ort als Text schicken.
- Ein Ort kann auch ohne diesen Button direkt als Text geschickt werden (max. 100 Zeichen).
- Ohne bisherige Orte fragt der Bot direkt nach dem Ort als Text; mit **✅ Fertigstellen** kann der Ort entfallen.

#### 5. ⭐ Qualität

Zehn Buttons `⭐ 1` bis `⭐ 10` (10 = das Beste). Die Qualität wird nur per Button gewählt.

#### 6. 🏷️ Stichworte (nur wenn `KEYWORDS` gesetzt ist)

Eine Mehrfachauswahl mit bis zu 5 vordefinierten Stichworten aus `KEYWORDS` und bis zu 10 eigenen Stichworten (also höchstens 15 Buttons). Eigene Stichworte werden als Nachricht geschickt (mehrere mit Komma getrennt, je max. 20 Zeichen). Weiter mit **➡️ Weiter**. Ohne konfigurierte `KEYWORDS` entfällt der Schritt ganz.

#### 7. 📝 Beschreibung

Eine optionale Notiz als Nachricht (max. 300 Zeichen). Mit dem Senden ist der Eintrag gespeichert. Ohne Notiz einfach **✅ Fertigstellen** antippen.

#### Zusammenfassung

Nach dem Speichern zeigt der Bot eine Zusammenfassung, z.B.:

```text
✅ Ausführlicher Orgasmus erfolgreich gespeichert!

📅 Datum & Uhrzeit: 12.12.2026 um 22:15 Uhr
👥 Begleitung: Mit anderen Personen (Julia, Alex)
📍 Ort: Zuhause
⭐ Qualität: 9/10
🏷️ Stichworte: Entspannt, Spontan
📝 Beschreibung: Schön
```

- Mit genau einer Person lautet die Zeile `Mit anderer Person (Julia)`, ohne Person nur `Mit anderer Person`.
- Die Ort-Zeile fehlt, wenn kein Ort angegeben wurde.
- Die Stichwort-Zeile erscheint nur, wenn der Stichwort-Schritt erreicht wurde: mit Auswahl als Liste, ohne Auswahl als *Keine*.
- Ohne Qualität steht *Keine Angabe*, ohne Beschreibung *Keine*.

### Mehrfachauswahl: Personen und Stichworte

Beide Schritte funktionieren gleich; nur Grenzen und Ziel unterscheiden sich.

| | 👥 Personen | 🏷️ Stichworte |
| :--- | :--- | :--- |
| Erscheint | nach „👥 Mit anderer Person“ | nach der Qualität, nur mit `KEYWORDS` |
| Angebotene Buttons | bis zu 10 deiner Personen | bis zu 5 aus `KEYWORDS` + bis zu 10 eigene |
| Reihenfolge der Vorschläge | am häufigsten verwendet zuerst, dann zuletzt verwendet, dann alphabetisch | gleich (nach den vordefinierten Stichworten) |
| Neue Einträge per Nachricht | ja, max. 100 Zeichen je Name | ja, max. 20 Zeichen je Stichwort |
| „➡️ Weiter“ führt zu | 📍 Ort | 📝 Beschreibung |
| „➡️ Weiter“ ohne Auswahl | weiter ohne Namen, gespeichert wird nur „Mit anderer Person“ | weiter ohne Stichworte, die Zusammenfassung zeigt „Stichworte: Keine“ |

Gemeinsame Regeln:

- **Mehrere auf einmal:** Namen bzw. Stichworte können mit Komma oder Zeilenumbruch getrennt in einer Nachricht kommen. Leerzeichen am Anfang und Ende werden entfernt, leere Teile ignoriert. Ein Komma kann deshalb nicht Teil eines Namens oder Stichworts sein.
- **Keine Dubletten:** Entspricht ein eingetippter Name (ohne Beachtung der Groß-/Kleinschreibung) einem angezeigten Button, wird dieser ausgewählt; es entsteht kein zweiter Button. Schreibweise des Buttons bleibt erhalten.
- **Rückmeldung:** Auf jede Nachricht antwortet der Bot mit dem Ergebnis und schickt die Buttons neu:

  ```text
  ✅ Neu hinzugefügt: Sam, Mika
  ☑️ Ausgewählt: Julia
  ⚠️ Ein Name ist zu lang (max. 100 Zeichen) und wurde nicht übernommen.

  👥 Wähle weitere Personen aus oder schick noch einen Namen. Tippe dann auf ➡️ Weiter:
  ```

  Die Buttons der vorherigen Nachricht werden entfernt. Enthält die Nachricht gar keinen Namen (z.B. nur Kommas oder ein Sticker), kommt ein Hinweis („⚠️ Kein Name erkannt!“ bzw. „⚠️ Kein Stichwort erkannt!“).
- **Wenn die Auswahl voll ist:** Sind schon 10 Personen (bzw. 10 eigene Stichworte) angezeigt, macht der letzte **nicht ausgewählte** Button Platz für den neuen Namen. Sind alle ausgewählt, wird der neue Name mit einem Hinweis abgelehnt („⚠️ Kein Platz mehr für …“); dann zuerst einen abwählen. Werden sehr viele Namen auf einmal abgelehnt, nennt der Hinweis nur die ersten 5 („… und 3 weitere“).
- **Gespeichert wird erst mit dem Eintrag:** Ein eingetippter Name existiert bis dahin nur im laufenden Dialog. Bei ❌ Abbruch ist er wieder weg.
- **Reihenfolge beim Speichern:** Die ausgewählten Einträge werden in Button-Reihenfolge gespeichert, nicht in Klick-Reihenfolge.
- **Layout:** Namen und Stichworte mit bis zu 12 Zeichen stehen zu zweit in einer Zeile, längere bekommen eine eigene Zeile.
- **Veraltete Buttons:** Wurde die Auswahl schon neu geschickt, antwortet ein Button in einer älteren Nachricht mit „⚠️ Diese Auswahl ist nicht mehr aktiv. Bitte nutze die aktuelle Nachricht.“ Ist gar kein passender Dialog mehr aktiv (z.B. nach einem Neustart), lautet der Hinweis „… Bitte starte mit /orgasmus neu.“
- **Vorschläge verschwinden** nur, wenn die Einträge gelöscht werden, die sie enthalten. Wie bei den Orten werden selten genutzte Vorschläge von häufiger genutzten verdrängt: Sind 10 Personen schon je mindestens zweimal verwendet, erscheint eine nur einmal genutzte Person beim nächsten Mal nicht mehr unter den Buttons. Tippst du ihren Namen ein, wird sie wieder angelegt und ausgewählt.

### Fertigstellen und Abbrechen

**❌ Abbruch** verwirft den ganzen Entwurf („❌ Eintrag abgebrochen.“). Es wird nichts gespeichert.

**✅ Fertigstellen** speichert sofort alles, was bis dahin angegeben wurde:

| Schritt, in dem „Fertigstellen“ gedrückt wird | Gespeichert wird |
| :--- | :--- |
| 📅 Datum & Uhrzeit | der Zeitpunkt, zu dem „📝 Ausführlich“ gewählt wurde; Begleitung *Keine Angabe* |
| 👥 Begleitung | Zeitpunkt; Begleitung *Keine Angabe* |
| 👥 Personen | Zeitpunkt, „Mit anderer Person“ und die gerade **ausgewählten** Personen |
| 📍 Ort | bisherige Angaben, ohne Ort |
| ⭐ Qualität | bisherige Angaben, ohne Qualität |
| 🏷️ Stichworte | bisherige Angaben und die gerade ausgewählten Stichworte (auch „Keine“) |
| 📝 Beschreibung | bisherige Angaben, ohne Beschreibung |

Ein Eintrag ist immer „ausführlich“, sobald „📝 Ausführlich“ gewählt wurde, auch wenn früh fertiggestellt wird.

> ⚠️ **Laufende Dialoge liegen nur im Arbeitsspeicher.** Wird der Bot neu gestartet (z.B. bei einem Update), ist ein angefangener, noch nicht gespeicherter Eintrag verloren. Gespeicherte Einträge sind davon nicht betroffen.

### Verlauf und Löschen (`/liste`)

`/liste` (oder `/letzte`, `/list`) zeigt deine Einträge, die neuesten zuerst, 10 pro Seite:

```text
📊 Deine Einträge (12 gesamt) – Seite 2/2

11. 📅 13.12.2026 um 09:30 Uhr (Einfach)

12. 📅 12.12.2026 um 22:15 Uhr (Ausführlich)
   👥 Begleitung: Mit Julia, Alex
   📍 Ort: Zuhause
   ⭐ Qualität: 9/10
   🏷️ Stichworte: Entspannt, Spontan
   📝 Notiz: Schön
```

**Blättern:** Gibt es mehr als 10 Einträge, wechselst du mit **◀️ Zurück** und **Weiter ▶️** die Seite. Die Nummern laufen durch: Seite 1 zeigt 1–10, Seite 2 zeigt 11–20 und so weiter. Nummer 1 ist immer der neueste Eintrag.

Eine Telegram-Nachricht darf höchstens 4096 Zeichen lang sein. Wird eine Seite länger (z.B. durch zehn lange Notizen), kürzt der Bot die längsten Angaben so weit wie nötig mit „…“ und weist darunter darauf hin. Gespeichert bleibt alles vollständig; `/export` enthält die ungekürzten Texte.

**Einträge löschen:**

1. Zur gewünschten Seite blättern und **🗑️ Einträge löschen** antippen. Unter der Liste erscheinen die Nummern dieser Seite als Buttons (z.B. `⬜ 11` … `⬜ 20`, fünf pro Zeile). Löschen lassen sich immer nur Einträge der angezeigten Seite, also höchstens 10 auf einmal. Zum Blättern erst **❌ Abbrechen**; die Auswahl wird dabei verworfen.
2. Die Einträge auswählen, die weg sollen (`☑️`). Sobald mindestens einer ausgewählt ist, erscheint **🗑️ Auswahl löschen (n)**.
3. Es folgt eine **Sicherheitsabfrage**, die jeden ausgewählten Eintrag mit Nummer, Datum, Typ und Begleitung auflistet:
   - **✅ Ja, endgültig löschen** löscht genau diese Einträge (in einer Datenbank-Transaktion, inklusive ihrer Stichworte und Personen).
   - **🔙 Zurück zur Auswahl** kehrt mit der bisherigen Auswahl zurück.
   - **❌ Abbrechen** beendet den Löschmodus, ohne etwas zu löschen.
4. Danach zeigt der Bot wieder dieselbe Seite (oder die letzte, falls es sie nicht mehr gibt).

Sicherheitsdetails: Gelöscht wird anhand der intern gespeicherten Eintrags-IDs dieser einen Abfrage, nicht anhand des angezeigten Textes. Zwei Einträge mit gleicher Uhrzeit werden also nie versehentlich gemeinsam gelöscht. Ein „Ja“-Button aus einer älteren oder nicht mehr aktiven Abfrage löscht nichts, sondern meldet „⚠️ Diese Löschanfrage ist nicht mehr aktiv. Bitte öffne /liste erneut.“ Gelöscht werden immer nur eigene Einträge.

Kommt ein Eintrag dazu oder wird einer gelöscht, während in einer älteren Nachricht gerade ausgewählt wird, verschieben sich die Nummern. Der Bot aktualisiert die Nachricht dann zuerst und meldet „⚠️ Die Liste hat sich inzwischen geändert und wurde aktualisiert. Bitte prüfe deine Auswahl.“ Was weiterhin auf der Seite steht, bleibt ausgewählt.

### Statistiken (`/statistik`)

`/statistik` (oder `/stats`) wertet alle eigenen Einträge aus. Grundlage ist die konfigurierte Zeitzone `TZ`.

| Abschnitt | Inhalt |
| :--- | :--- |
| 📈 **Einträge nach Zeitraum** | Gesamt, letzte 7 Tage, letzte 30 Tage, laufendes Jahr (ab 1. Januar), letzte 365 Tage und, falls vorhanden, Vorjahr. Einfache und ausführliche Einträge zählen gleich. |
| 👥 **Begleitung (Ausführlich)** | Anzahl der Einträge „Alleine“ und „Mit anderer Person“. Ein Eintrag mit mehreren Personen zählt hier einmal. |
| ⭐ **Qualitäts-Durchschnitt** | Ø Qualität aller Einträge mit Qualität, auf eine Nachkommastelle gerundet. |
| 🔥 **Serien & Abstände** | *Aktuelle Serie*: aufeinanderfolgende Kalendertage mit mindestens einem Eintrag, die heute oder gestern enden. *Längste Serie*. *Letzter Eintrag*: Heute, Gestern oder vor n Tagen. *Ø Abstand*: Zeit zwischen erstem und letztem Eintrag geteilt durch die Zahl der Abstände (in Tagen, eine Nachkommastelle). *Längste Pause*: größter Abstand zwischen zwei aufeinanderfolgenden Einträgen in Kalendertagen. |
| 🕒 **Zeit-Muster** | *Beliebtester Tag* (Wochentag mit den meisten Einträgen; bei Gleichstand der frühere ab Montag) und die Verteilung auf Tageszeiten: 🌅 Morgens 06:00–11:59, ☀️ Mittags 12:00–17:59, 🌆 Abends 18:00–23:59, 🌙 Nachts 00:00–05:59. |
| 📍 **Top Orte** | Die 3 häufigsten Orte mit Anzahl und Ø Qualität. |
| 💖 **Top Partner** | Die 3 häufigsten Personen (nur Einträge „Mit anderer Person“) mit Anzahl und Ø Qualität. **Jede Person eines Eintrags zählt einzeln:** Ein Dreier mit Julia und Alex zählt für Julia und für Alex je einmal. |
| 🏷️ **Top Stichworte** | Die 5 häufigsten Stichworte mit Anzahl, Anteil an allen Einträgen mit Stichworten, Ø Qualität und Abweichung vom Gesamtschnitt (z.B. `+0.6`, `−0.5`, `±0.0`). Dazu 🏆 *Beste Qualität*: das Stichwort mit der höchsten Ø Qualität unter allen, die mindestens 3-mal verwendet wurden. Auch Stichworte, die nicht mehr in `KEYWORDS` stehen, zählen mit. |

Bei Gleichstand in den Top-Listen entscheidet die höhere Ø Qualität, danach der Name. Abschnitte ohne Daten (z.B. Top Orte ohne Orte) werden weggelassen.

### CSV-Export (`/export`)

`/export` schickt eine Datei `orgasmus_tracker_export_JJJJ-MM-TT.csv` mit **allen** eigenen Einträgen in den Chat (chronologisch, älteste zuerst). Ohne Einträge kommt nur ein Hinweis.

Format, passend für ein deutsches Excel:

- UTF-8 mit BOM, Trennzeichen `;`, Zeilenende `CRLF`
- Felder mit `;`, `"` oder Zeilenumbruch stehen in Anführungszeichen, `"` wird verdoppelt (RFC 4180)

| Spalte | Inhalt |
| :--- | :--- |
| `ID` | interne Eintrags-ID |
| `Typ` | `simple` oder `detailed` |
| `Datum_Uhrzeit` | `JJJJ-MM-TT HH:MM` |
| `Begleitung` | `Alleine`, `Mit anderer Person` oder leer |
| `Partner` | Namen der Personen, mit `, ` getrennt |
| `Ort` | Ort |
| `Qualitaet` | 1 bis 10 oder leer |
| `Stichworte` | Stichworte, mit `, ` getrennt |
| `Notiz` | Beschreibung |
| `Erstellt_Am` | Zeitpunkt der Erfassung (ISO 8601 mit Zeitzone) |

Beispiel:

```text
ID;Typ;Datum_Uhrzeit;Begleitung;Partner;Ort;Qualitaet;Stichworte;Notiz;Erstellt_Am
1;simple;2026-12-13 09:30;;;;;;;2026-12-13T09:30:12.512345678+01:00
2;detailed;2026-12-12 22:15;Mit anderer Person;Julia, Alex;Zuhause;9;Entspannt, Spontan;Schön;2026-12-12T22:20:01.104857600+01:00
```

### Verhalten in Gruppen und bei fremden Nutzern

- **Nur private Chats:** Damit Einträge, Statistiken und Exporte nie in einer Gruppe landen, arbeitet der Bot ausschließlich im privaten Chat. In Gruppen beantwortet er Befehle an sich nur mit „ℹ️ Dieser Bot funktioniert nicht in Gruppen. Bitte schreib mir in einem privaten Chat.“ und ignoriert alles andere. Den gleichen Hinweis schickt er einmal, wenn er zu einer Gruppe hinzugefügt wird. Befehle an andere Bots (`/start@AndererBot`) bleiben unbeantwortet. Diese Prüfung gilt für alle Nutzer, auch für freigeschaltete.
- **Nicht freigeschaltete Nutzer** können keine Daten sehen oder anlegen. Sie bekommen auf jede Nachricht nur den Hinweis zur Freischaltung, siehe [unten](#freischaltung-neuer-nutzer).

### Freischaltung neuer Nutzer

Wer `ALLOWED_USER_IDS` in der `.env` steht, ist **Admin** und hat immer vollen Zugriff. Alle anderen werden direkt im Bot freigeschaltet:

1. Ein unbekannter Nutzer schreibt dem Bot (egal was). Er bekommt „🔒 Dieser Bot ist privat.“ mit seiner Telegram-ID und dem Button **📨 Freischaltung anfragen**. Bis dahin wird nichts über ihn gespeichert.
2. Nach dem Tippen auf den Button bekommt **jeder Admin** eine Nachricht mit Telegram-Name und Username des Nutzers und den Buttons **✅ Annehmen** und **❌ Ablehnen**. Der Nutzer sieht „📨 Anfrage gesendet!“. Weitere Nachrichten von ihm werden mit „⏳ Deine Anfrage wartet noch.“ beantwortet; eine zweite Anfrage gibt es nicht.
3. **Annehmen:** Der Nutzer bekommt „✅ Du wurdest freigeschaltet!“ mit der Befehlsübersicht und kann ab sofort alles, was ein normaler Nutzer kann: eigene Einträge erfassen, ansehen, löschen, Statistiken und Export.
4. **Ablehnen:** Der Nutzer bekommt „⛔ Deine Anfrage auf Freischaltung wurde abgelehnt.“ und kann **keine neue Anfrage** stellen; auch alte Buttons bewirken nichts. Ein Admin kann ihn später im Adminbereich trotzdem noch freischalten.

Haben zwei Admins dieselbe Anfrage offen, gilt die erste Entscheidung; der zweite Admin bekommt den Hinweis „ℹ️ Nicht möglich: Der Status ist inzwischen …“.

> 💡 Admins bekommen Benachrichtigungen nur, wenn sie dem Bot schon einmal geschrieben haben (Telegram erlaubt Bots keine Nachricht an Nutzer, die den Chat nie gestartet haben). Also nach dem ersten Start einmal `/start` an den eigenen Bot schicken.

### Adminbereich (`/admin`)

`/admin` öffnet ein Menü mit Inline-Buttons; alles weitere passiert durch Antippen in derselben Nachricht.

```text
🛠️ Adminbereich

✅ Aktive Nutzer: 3
⏸️ Pausiert: 1
⏳ Offene Anfragen: 1
⛔ Abgelehnt: 0

[👥 Nutzerliste] [📨 Offene Anfragen (1)] [❌ Schließen]
```

- **👥 Nutzerliste:** alle aktiven, pausierten und abgelehnten Nutzer (Admins mit 👑), sortiert nach Anzahl der Einträge (meiste zuerst, bei Gleichstand alphabetisch), 8 pro Seite (◀️/▶️ zum Blättern). Je Nutzer: **Telegram-Name, Username, Status, Anzahl der Einträge und Zeitpunkt des letzten Eintrags.** Mehr sieht ein Admin von anderen Nutzern nicht: keine Orte, Personen, Stichworte, Qualität, Notizen oder Statistiken.
- **📨 Offene Anfragen:** die noch nicht entschiedenen Anfragen.
- Ein Tipp auf einen Nutzer öffnet seine **Detailansicht** mit den passenden Aktionen:

| Status | Aktionen |
| :--- | :--- |
| ⏳ Anfrage offen | ✅ Annehmen, ❌ Ablehnen, 🗑️ Alle Daten löschen |
| ✅ Aktiv | ⏸️ Deaktivieren (pausieren), 🗑️ Alle Daten löschen |
| ⏸️ Pausiert | ▶️ Wieder aktivieren, 🗑️ Alle Daten löschen |
| ⛔ Abgelehnt | ✅ Doch freischalten, 🗑️ Alle Daten löschen |
| 👑 Admin | keine (Admins werden nur über die `.env` verwaltet) |

**Deaktivieren (Pausemodus):** Es werden **keine Daten gelöscht**. Der Nutzer kann mit `/liste`, `/statistik` und `/export` weiterhin auf seine Daten zugreifen, aber keine neuen Einträge speichern und auch keine löschen (`/liste` zeigt dann nur die Buttons zum Blättern, keinen Lösch-Button). `/orgasmus` und alle Eintrags-Buttons antworten mit „⏸️ Dein Profil ist pausiert.“; ein gerade laufender Eintrag wird verworfen. **▶️ Wieder aktivieren** hebt das auf. Der Nutzer wird jeweils per Nachricht informiert.

**Rückmeldung zur Nachricht:** Nach jeder dieser Aktionen steht im Adminbereich, ob die Nachricht beim Nutzer angekommen ist: „📨 Der Nutzer wurde benachrichtigt.“ oder z.B. „⚠️ Nachricht nicht zugestellt: Der Nutzer hat den Bot blockiert.“ Die Aktion selbst gilt in jedem Fall. Die Nachricht wird später nicht nachgeholt.

**Alle Daten löschen** braucht zwei Bestätigungen:

1. **🗑️ Alle Daten löschen** → *Schritt 1 von 2* nennt den Nutzer und die Zahl der Einträge: **⚠️ Ja, weiter zu Schritt 2** oder **❌ Nein, abbrechen**.
2. *Schritt 2 von 2* („Letzte Bestätigung“): **❌ Nein, nichts löschen** steht jetzt oben, **🗑️ Ja, endgültig alles löschen** unten. Die Buttons sind gegenüber Schritt 1 vertauscht, damit ein versehentlicher Doppel-Tipp nichts löscht.

Gelöscht werden in einer Transaktion alle Einträge des Nutzers (mit Stichworten und Personen) und sein Profil. Er verliert damit den Zugang, wird per Nachricht informiert und könnte danach eine neue Anfrage stellen. Daten anderer Nutzer bleiben unberührt.

Sicherheitsdetails: Jede Admin-Aktion prüft serverseitig erneut, ob der Tippende Admin ist und ob der aktuelle Status des Nutzers die Aktion erlaubt. Der endgültige Lösch-Button funktioniert nur in genau der Nachricht, in der Schritt 2 gerade angezeigt wird, und nur für den dort genannten Nutzer; nach jedem anderen Admin-Button oder `/admin` ist er wirkungslos („⚠️ Diese Löschbestätigung ist nicht mehr aktiv …“). Admins aus der `.env` können weder pausiert noch abgelehnt noch gelöscht werden.

---

## 🔒 Datenschutz und Sicherheit

- **Freischaltung:** Nur Admins (`ALLOWED_USER_IDS`) und von einem Admin freigeschaltete Nutzer können den Bot benutzen. Von unbekannten Nutzern wird erst etwas gespeichert (Telegram-Name, Username, ID), wenn sie selbst eine Freischaltung anfragen.
- **Admins sehen keine Einträge anderer:** Der Adminbereich liest von anderen Nutzern ausschließlich Telegram-Name, Username, Status, Anzahl der Einträge und den Zeitpunkt des letzten Eintrags. Die Testsuite prüft ausdrücklich, dass nichts anderes beim Admin ankommt.
- **Strikte Trennung der Nutzer:** Jede Abfrage filtert auf die Telegram-ID des anfragenden Nutzers. Das gilt für Liste, Löschen, Statistik, Export und alle Vorschläge (Orte, Personen, eigene Stichworte). Die Tabellen `entry_keywords` und `entry_partners` haben keine eigene Nutzer-Spalte; der Besitzer ergibt sich immer aus dem verknüpften Eintrag. Die Testsuite prüft das ausdrücklich, auch mit gleichen Namen bei verschiedenen Nutzern.
- **Nur private Chats**, siehe [oben](#verhalten-in-gruppen-und-bei-fremden-nutzern).
- **Lokale Speicherung:** Alle Einträge liegen in deiner SQLite-Datei (bei Docker im Ordner `./data`). Es gibt kein externes Tracking und keine Cloud außer Telegram selbst.
- **Telegram:** Nachrichten und Buttons laufen, wie bei jedem Telegram-Bot, über die Server von Telegram.
- **Sparsame Logs:** Beim Speichern loggt der Bot nur, *dass* ein Eintrag für einen Nutzer angelegt wurde (`@username` bzw. Vorname und Telegram-ID), nie den Inhalt des Eintrags. Von Nachrichten, die der Bot nicht verarbeitet, steht nur die Art im Log, z.B. „Nicht verarbeitet: message (text)“, weder Text noch Absender. Das gilt auch für Updates und Antworten von Telegram, die der Bot nicht lesen kann.
- **Container:** Das Image läuft als unprivilegierter Nutzer `appuser` (UID/GID 10001) auf `debian:12-slim`.
- **Secrets:** `.env` und der Ordner `data/` stehen in `.gitignore` und `.dockerignore` und landen weder im Repository noch im Image.

---

## 🚀 Einrichtung

### 1. Bot bei Telegram anlegen

1. In Telegram einen Chat mit [@BotFather](https://t.me/BotFather) öffnen.
2. `/newbot` senden, einen Anzeigenamen und einen Benutzernamen vergeben (muss auf `bot` enden, z.B. `MeinTrackerBot`).
3. Den **HTTP API Token** kopieren (Form `123456789:ABCdefGhIJKlmNoPQRsTUVwxyZ`). Er gehört nur in die `.env`.

Das Befehlsmenü muss nicht bei BotFather eingerichtet werden: Der Bot registriert `/orgasmus`, `/liste`, `/statistik`, `/export`, `/hilfe` und `/abbrechen` beim Start selbst. Im Log steht dann „Bot-Befehle erfolgreich im Telegram-Menü registriert.“

### 2. Eigene Telegram-User-ID herausfinden

- Den Bot [@userinfobot](https://t.me/userinfobot) anschreiben; er nennt die ID sofort.
- **Oder** den eigenen Bot zunächst mit leerem `ALLOWED_USER_IDS` starten und ihm `/start` schicken. Die Antwort „🔒 Dieser Bot ist privat.“ enthält die eigene ID.

Diese ID kommt als Admin in `ALLOWED_USER_IDS`. Weitere Nutzer müssen nicht eingetragen werden; sie fragen ihre Freischaltung im Bot an.

### 3. Konfiguration (`.env`)

```bash
cp .env.example .env
```

| Variable | Pflicht | Standard | Bedeutung |
| :--- | :--- | :--- | :--- |
| `TELEGRAM_BOT_TOKEN` | **ja** | – | Token von @BotFather. Fehlt er, beendet sich der Bot mit „TELEGRAM_BOT_TOKEN ist nicht gesetzt oder leer.“ |
| `ALLOWED_USER_IDS` | praktisch ja | leer (kein Admin) | Kommagetrennte Telegram-User-IDs der **Admins**, z.B. `123456789`. Admins haben immer vollen Zugriff, bekommen die Freischaltungsanfragen und können `/admin` nutzen. Alle anderen Nutzer fragen ihre Freischaltung im Bot an. Ungültige Werte werden mit Warnung im Log ignoriert. |
| `DB_PATH` | nein | `/app/data/tracker.db` | Pfad zur SQLite-Datei. Fehlende Ordner werden angelegt. In `docker-compose.yml` fest auf `/app/data/tracker.db` gesetzt. |
| `TZ` | nein | `Europe/Berlin` | Zeitzone für Zeitstempel und Statistiken (IANA-Name, z.B. `Europe/Vienna`). Ein ungültiger Wert fällt mit Warnung auf `Europe/Berlin` zurück. |
| `KEYWORDS` | nein | leer | Vordefinierte Stichworte, kommagetrennt. Leer = kein Stichwort-Schritt. Details unten. |
| `RUST_LOG` | nein | `info` | Log-Level (`error`, `warn`, `info`, `debug`, `trace`). In `docker-compose.yml` fest auf `info` gesetzt. |
| `GIT_HASH` / `IMAGE_SHA` | nein | Commit des Builds | Überschreibt die beim Start geloggte Commit-SHA. Normalerweise nicht nötig, das Image bringt sie mit. |

Beispiel:

```env
TELEGRAM_BOT_TOKEN=123456789:ABCdefGhIJKlmNoPQRsTUVwxyZ
ALLOWED_USER_IDS=123456789
DB_PATH=/app/data/tracker.db
TZ=Europe/Berlin
KEYWORDS=Entspannt,Intensiv,Spontan,Romantisch,Morgens
RUST_LOG=info
```

**Regeln für `KEYWORDS`:**

- Höchstens **5** Stichworte werden verwendet; weitere werden mit Warnung im Log ignoriert.
- Jedes Stichwort darf höchstens **20 Zeichen** lang sein; längere werden mit Warnung ignoriert.
- Leerzeichen am Rand werden entfernt, leere Einträge und Duplikate (ohne Beachtung der Groß-/Kleinschreibung) fallen weg; die Reihenfolge bleibt erhalten.
- Da Kommas trennen, kann ein Stichwort selbst kein Komma enthalten.
- Fehlt die Variable oder ist sie leer, entfällt der Stichwort-Schritt, und damit auch die eigenen Stichworte.
- Früher verwendete Stichworte, die nicht mehr in `KEYWORDS` stehen (oder über die ersten 5 hinausgehen), erscheinen weiterhin als eigene Stichworte, sofern sie zu deinen 10 häufigsten gehören. In der Statistik zählen sie immer mit.

Änderungen an der `.env` wirken erst nach einem Neustart des Bots.

---

## 🐳 Betrieb mit Docker Compose

Die mitgelieferte `docker-compose.yml` verwendet das fertige Image `ghcr.io/nilsee1/orgasmustracker:latest`:

```yaml
services:
  orgasmus-tracker:
    image: ghcr.io/nilsee1/orgasmustracker:latest
    pull_policy: always            # holt bei jedem "up" das aktuelle Image
    container_name: orgasmus-tracker-bot
    restart: unless-stopped
    env_file:
      - .env
    environment:                   # hat Vorrang vor der .env
      - RUST_LOG=info
      - TZ=${TZ:-Europe/Berlin}    # TZ aus der .env, sonst Europe/Berlin
      - DB_PATH=/app/data/tracker.db
    volumes:
      - ./data:/app/data           # hier liegt die Datenbank
    logging:
      driver: "json-file"
      options:
        max-size: "10m"            # Logs werden rotiert: höchstens 3 × 10 MB
        max-file: "3"
```

Der Bot braucht keine offenen Ports: Er holt Nachrichten per Long Polling selbst bei Telegram ab und benötigt nur ausgehenden Internetzugang.

### Starten, Logs, Stoppen

```bash
# 1. Datenordner anlegen und dem Container-Nutzer (UID 10001) gehören lassen
mkdir -p data
sudo chown -R 10001:10001 data     # alternativ, weniger sauber: chmod 777 data

# 2. Starten
docker compose up -d

# 3. Logs verfolgen
docker compose logs -f

# Stoppen bzw. neu starten
docker compose down
docker compose restart
```

Beim Stoppen bearbeitet der Bot angefangene Anfragen noch zu Ende, schließt die Datenbank und beendet sich dann selbst. Das dauert normalerweise nur wenige Sekunden.

Ein erfolgreicher Start sieht im Log so aus:

```text
INFO  orgasmus_tracker] Starting OrgasmusTracker v1.4.0 (SHA: e1da1338a5ffce948447fb75578339786eed0607)
INFO  orgasmus_tracker] Bot-Befehle erfolgreich im Telegram-Menü registriert.
```

### Update

```bash
docker compose pull
docker compose up -d
```

Beim Start migriert der Bot die Datenbank automatisch (siehe [Migrationen](#migrationen)). Danach steht die neue Version im Log (`Starting OrgasmusTracker v…`). Vorher ein [Backup](#backup-und-wiederherstellung) zu machen schadet nie. Angefangene, noch nicht gespeicherte Einträge gehen beim Neustart verloren.

### Bestimmte Version verwenden und Rollback

Statt `latest` kann eine feste Version eingetragen werden:

```yaml
    image: ghcr.io/nilsee1/orgasmustracker:1.4.0   # genau diese Version
    # image: ghcr.io/nilsee1/orgasmustracker:1.4   # immer der neueste 1.4.x-Patch
```

Für jedes Release `vX.Y.Z` gibt es die Image-Tags `X.Y.Z` und `X.Y` (siehe [CI/CD](#-cicd-mit-github-actions)). Ein Rollback ist ein Wechsel auf eine ältere Version und `docker compose up -d`:

- **1.6.x → 1.5.x** ist möglich, der Aufbau der Datenbank ist gleich. Admins bekommen dann wieder ein eigenes Menü mit `/admin`.
- **1.5.x → 1.4.x** ist möglich. Die Tabelle `users` stört 1.4 nicht, wird dort aber ignoriert: Dann haben wieder nur die IDs aus `ALLOWED_USER_IDS` Zugriff. Nach einem erneuten Update auf 1.5 gelten alle Freischaltungen wieder wie vorher.
- **1.4.x → 1.3.0** ist möglich. Die zusätzliche Tabelle `entry_partners` stört 1.3.0 nicht. Einträge mit mehreren Personen erscheinen dort aber in Vorschlägen und Statistik als ein einziger Name („Julia, Alex“). Nach einem erneuten Update auf 1.4 werden Einträge, die zwischenzeitlich mit 1.3.0 angelegt wurden, automatisch nachgetragen.
- **1.3.0 → 1.2.x** ist ebenfalls möglich; die Stichworte stehen weiterhin auch in `entries.keywords`.

### Backup und Wiederherstellung

Die gesamte Datenbank liegt in `./data`. Wegen des WAL-Modus gehören neben `tracker.db` auch `tracker.db-wal` und `tracker.db-shm` dazu, solange der Bot läuft. Am einfachsten und sichersten:

```bash
docker compose stop
cp -a data "data-backup-$(date +%F)"
docker compose start
```

Ohne Unterbrechung geht es mit dem `sqlite3`-Werkzeug auf dem Host:

```bash
sqlite3 data/tracker.db ".backup 'tracker-backup.db'"
```

Wiederherstellen: Bot stoppen, die Dateien in `data/` durch das Backup ersetzen (Besitzer UID 10001), Bot starten.

### Eigenes Image bauen (z.B. für ARM)

Das veröffentlichte Image wird für **`linux/amd64`** gebaut. Auf anderen Plattformen (z.B. einem Raspberry Pi mit `arm64`) das Image selbst bauen:

```bash
docker build -t orgasmus-tracker:local --build-arg GIT_HASH=$(git rev-parse HEAD) .
```

In `docker-compose.yml` dann `image: orgasmus-tracker:local` eintragen und `pull_policy: always` entfernen (sonst versucht Compose, das lokale Image aus einer Registry zu holen).

Das `Dockerfile` baut in zwei Stufen: Im `rust:1-slim`-Builder werden zuerst nur die Abhängigkeiten kompiliert (gecacht, solange sich `Cargo.toml`/`Cargo.lock` nicht ändern), dann der eigentliche Code. Das fertige Binary kommt in ein schlankes `debian:12-slim` mit `ca-certificates` und `tzdata` und läuft dort als `appuser`. `GIT_HASH` wird ins Binary übernommen und beim Start geloggt.

---

## 📋 Datenbank

SQLite im **WAL-Modus** mit aktivierten **Foreign Keys** (auf jeder Verbindung des Pools). Tabellen, Spalten und Indizes werden beim Start automatisch angelegt bzw. ergänzt; bestehende Daten werden dabei nie gelöscht oder umgeschrieben.

### Tabelle `entries`

| Spalte | Typ | Beschreibung |
| :--- | :--- | :--- |
| `id` | `INTEGER PRIMARY KEY AUTOINCREMENT` | Eindeutige Eintrags-ID (wird nie wiederverwendet) |
| `user_id` | `INTEGER NOT NULL` | Telegram-ID des Nutzers |
| `type` | `TEXT NOT NULL` | `'simple'` oder `'detailed'` |
| `timestamp` | `TEXT NOT NULL` | Datum & Uhrzeit des Orgasmus (`YYYY-MM-DD HH:MM`, Ortszeit `TZ`) |
| `company` | `TEXT NULL` | `'Alleine'`, `'Mit anderer Person'` oder `NULL` |
| `partner_name` | `TEXT NULL` | Namen der Personen, mit `", "` verbunden (`NULL`, wenn keine) |
| `location` | `TEXT NULL` | Ort |
| `quality` | `INTEGER NULL` | Bewertung von `1` bis `10` |
| `keywords` | `TEXT NULL` | Ausgewählte Stichworte, mit `", "` verbunden (`NULL`, wenn keine) |
| `description` | `TEXT NULL` | Notiz/Beschreibung |
| `created_at` | `TEXT NOT NULL` | Zeitpunkt der Erfassung (RFC 3339 mit Zeitzone) |

Indizes: `idx_entries_user_ts (user_id, timestamp DESC, id DESC)` für Verlauf und Statistik, `idx_entries_user_location (user_id, location)` für die Ort-Vorschläge, `idx_entries_user_partner (user_id, partner_name)`.

### Tabelle `entry_keywords`

Jedes ausgewählte Stichwort eines Eintrags als eigene Zeile; Grundlage für die Stichwort-Statistik und die eigenen Stichworte.

| Spalte | Typ | Beschreibung |
| :--- | :--- | :--- |
| `entry_id` | `INTEGER NOT NULL` | Verweis auf `entries(id)` (`ON DELETE CASCADE`) |
| `keyword` | `TEXT NOT NULL` | Das Stichwort |
| `position` | `INTEGER NOT NULL` | Reihenfolge in der Auswahl (ab `0`) |

Primärschlüssel `(entry_id, keyword)`, Index `idx_entry_keywords_keyword (keyword)`.

### Tabelle `entry_partners`

Jede ausgewählte Person eines Eintrags als eigene Zeile; Grundlage für die Personen-Vorschläge und „Top Partner“.

| Spalte | Typ | Beschreibung |
| :--- | :--- | :--- |
| `entry_id` | `INTEGER NOT NULL` | Verweis auf `entries(id)` (`ON DELETE CASCADE`) |
| `name` | `TEXT NOT NULL` | Name der Person |
| `position` | `INTEGER NOT NULL` | Reihenfolge in der Auswahl (ab `0`) |

Primärschlüssel `(entry_id, name)`.

### Tabelle `users`

Ein Eintrag pro bekanntem Telegram-Nutzer (seit v1.5.0); Grundlage für Freischaltung und Adminbereich.

| Spalte | Typ | Beschreibung |
| :--- | :--- | :--- |
| `user_id` | `INTEGER PRIMARY KEY` | Telegram-ID |
| `first_name`, `last_name`, `username` | `TEXT NULL` | Telegram-Profil, bei jeder Nachricht des Nutzers aktualisiert |
| `status` | `TEXT NOT NULL` | `'pending'` (Anfrage offen), `'approved'` (aktiv), `'paused'` (nur lesen) oder `'rejected'` (abgelehnt); per `CHECK` erzwungen |
| `created_at` | `TEXT NOT NULL` | Zeitpunkt der Anfrage bzw. Übernahme (RFC 3339, UTC) |
| `status_changed_at` | `TEXT NOT NULL` | Zeitpunkt der letzten Statusänderung |

Admins aus `ALLOWED_USER_IDS` werden beim Start als `approved` eingetragen; ihr Zugriff hängt aber nie von dieser Tabelle ab.

### Doppelte Speicherung (Dual-Write)

Stichworte und Personen werden beim Speichern in **einer Transaktion** zweimal geschrieben:

- verbunden in `entries.keywords` bzw. `entries.partner_name`: Quelle für `/liste` und den CSV-Export, und lesbar für ältere Versionen (Rollback);
- als einzelne Zeilen in `entry_keywords` bzw. `entry_partners`: für Vorschläge und Statistiken.

Dabei werden Namen getrimmt, leere entfernt und exakte Duplikate nur einmal gespeichert. Schlägt ein Teil fehl, wird der ganze Eintrag zurückgerollt. Beim Löschen werden die zugehörigen Zeilen in derselben Transaktion ausdrücklich mitgelöscht (zusätzlich zur Kaskade über die Foreign Keys).

Weder `entry_keywords` noch `entry_partners` hat eine Nutzer-Spalte: Wem eine Zeile gehört, ergibt sich immer über `JOIN entries … WHERE entries.user_id = ?`.

### Migrationen

Beim Start, jeweils idempotent (mehrfaches Ausführen ändert nichts):

1. Fehlende Spalten `location` und `keywords` in `entries` werden ergänzt (Datenbanken aus älteren Versionen).
2. Fehlende Tabellen und Indizes werden angelegt.
3. **Stichwort-Nachtrag:** Einträge mit gefüllter `keywords`-Spalte, aber ohne Zeilen in `entry_keywords` (vor v1.2.1 gespeichert oder nach einem Rollback) bekommen ihre Zeilen.
4. **Personen-Nachtrag:** Einträge mit gefüllter `partner_name`-Spalte, aber ohne Zeilen in `entry_partners` (vor v1.4.0 gespeichert oder nach einem Rollback) bekommen eine Zeile mit dem getrimmten Namen. Ältere Versionen haben genau einen Namen pro Eintrag gespeichert; er bleibt eine Person, auch wenn er ein Komma enthält. Im Log erscheint dann „Partner-Tabelle für N bestehende Einträge befüllt.“
5. **Nutzer-Übernahme (v1.5.0):** Jede Telegram-ID, die schon Einträge hat, aber noch nicht in `users` steht, wird eingetragen. Ihre Einträge bleiben unverändert und gehören weiter ihr. IDs, die in `ALLOWED_USER_IDS` stehen, werden dabei Admins mit vollem Zugriff. IDs, die **nicht mehr** in `ALLOWED_USER_IDS` stehen (früher freigeschaltet, später entfernt), werden **pausiert**: Sie können ihre alten Daten ansehen, aber nichts Neues speichern, bis ein Admin sie im Adminbereich wieder aktiviert oder ihre Daten löscht. Bereits eingetragene Nutzer und Entscheidungen der Admins werden bei späteren Starts nie überschrieben.

### Eigene Auswertungen

Die Datenbank kann mit jedem SQLite-Werkzeug gelesen werden, am besten auf einer Kopie (siehe [Backup](#backup-und-wiederherstellung)). Beispiel: Personen nach Anzahl gemeinsamer Einträge:

```sql
SELECT p.name, COUNT(*) AS anzahl, ROUND(AVG(e.quality), 1) AS qualitaet
FROM entry_partners p
JOIN entries e ON e.id = p.entry_id
WHERE e.user_id = 123456789
GROUP BY p.name
ORDER BY anzahl DESC;
```

---

## 🧩 Architektur

### Module

| Datei | Aufgabe |
| :--- | :--- |
| `src/main.rs` | Start: Konfiguration laden, Datenbank verbinden, Admins eintragen, Bot laufen lassen, Datenbank schließen. |
| `src/runtime.rs` | Laufender Betrieb: Befehle registrieren, Updates abrufen und verteilen, Fehler loggen, bei `SIGTERM` oder `SIGINT` (Strg+C) geordnet beenden. |
| `src/logging.rs` | Beschreibt Updates und Fehler für das Log, ohne Nachrichteninhalte. |
| `src/bot.rs` | Handler-Baum (`schema()`) mit Chat-Prüfung, Zugriffsprüfung und allen Zweigen; Befehlsmenüs für Nutzer und Admins. |
| `src/access.rs` | Nutzerverwaltung: Status (`UserStatus`), Zugriffsstufen (`Access`), Tabelle `users`, Anfragen, Statuswechsel, Admin-Übersicht, Löschen aller Daten eines Nutzers. |
| `src/admin.rs` | Freischaltungsanfragen, Pausemodus und Adminbereich: Texte, Keyboards, Callback-Kennungen (`AdminAction`) und Handler. |
| `src/config.rs` | Liest und prüft die Umgebungsvariablen (`Config::from_env`), parst `ALLOWED_USER_IDS` (Admins) und `KEYWORDS`, ermittelt die Commit-SHA. |
| `src/handlers.rs` | Dialog-Zustände (`State`), Befehle, Text- und Button-Handler, Mehrfachauswahl-Logik, Schutz für Gruppen-Chats. |
| `src/list.rs` | `/liste`: Blättern, Auswahl, Sicherheitsabfrage und Löschen, mit Keyboards und Callback-Kennungen (`ListAction`). |
| `src/keyboards.rs` | Inline-Keyboards und Callback-Kennungen der Eingabeschritte. |
| `src/database.rs` | SQLite-Zugriff: Schema, Migrationen, Speichern, Löschen, Vorschläge, Statistiken. |
| `src/models.rs` | Datentypen (`Entry`, `NewEntry`, `DraftEntry`, Statistik-Typen) und Grenzwerte. |
| `src/telegram.rs` | Senden mit Wiederholung (`with_retry`), wenn Telegram wegen zu vieler Anfragen ablehnt. |
| `src/utils.rs` | Datums-Parsing und alle Textformate (Zusammenfassung, Liste, Statistik, CSV). |
| `src/lib.rs` | Bindet die Module als Bibliothek ein (für die Tests). |

### Dialog-Zustände

Jeder private Chat hat einen eigenen Zustand (gespeichert in `InMemStorage`, also im Arbeitsspeicher):

| Zustand | Bedeutung |
| :--- | :--- |
| `Start` | Kein Dialog aktiv. |
| `ChooseType` | Auswahl einfach/ausführlich. |
| `DateTime` | Datum und Uhrzeit. |
| `Company` | Alleine oder mit anderer Person. |
| `Partners` | Personen-Mehrfachauswahl (angezeigte Personen + ausgewählte Indizes). |
| `Location` | Ort (mit Vorschlägen). |
| `Quality` | Qualität 1–10. |
| `Keywords` | Stichwort-Mehrfachauswahl (eigene Stichworte + ausgewählte Indizes). |
| `Description` | Notiz. |
| `DeleteConfirm` | Aktive Sicherheitsabfrage von `/liste` mit den exakten Eintrags-IDs. |
| `AdminDeleteConfirm` | Aktive letzte Bestätigung (Schritt 2) zum Löschen aller Daten eines Nutzers, mit dessen ID. |

Jeder Zustand mit Keyboard merkt sich die ID der Nachricht, die das aktuelle Keyboard trägt. Darüber werden alte Buttons entfernt und Klicks auf veraltete Nachrichten erkannt. Buttons übertragen nur Indizes oder IDs, nie Namen oder Texte.

### Ablauf eines Updates

1. **Chat-Prüfung zuerst:** Nachrichten und Buttons aus Gruppen, Supergruppen und Kanälen werden vor allem anderen abgefangen und nur mit dem Gruppen-Hinweis beantwortet. Sie erreichen weder den Dialog-Speicher noch die Datenbank.
2. **Dialog laden** für den privaten Chat.
3. **Zugriff prüfen:** Admin laut `ALLOWED_USER_IDS`, sonst Status aus der Tabelle `users` (unbekannt, Anfrage offen, aktiv, pausiert, abgelehnt). Das gespeicherte Telegram-Profil bekannter Nutzer wird dabei aktualisiert. Kann die Datenbank nicht gelesen werden, wird das Update verworfen (kein Zugriff aus Versehen).
4. **Ohne Lesezugriff** (unbekannt, offen, abgelehnt) gibt es nur den Freischaltungs-Ablauf.
5. **Verarbeiten:** Admin-Buttons gehen in den Adminbereich, der die Admin-Rolle noch einmal prüft. Pausierte Nutzer erreichen Befehle (nur lesend) und die Buttons zum Blättern in `/liste`, alle anderen Buttons und Dialog-Nachrichten werden abgewiesen. Sonst haben Befehle Vorrang, und der Dialog-Zustand entscheidet, welcher Handler eine Textnachricht bekommt; Buttons laufen über `handle_callback_query`, die von `/liste` über `handle_list_callback`.
6. Zusätzlich gibt es einen Zweig für `my_chat_member`-Updates (Bot wurde einer Gruppe hinzugefügt).

**Telegram-Limit:** Lehnt Telegram eine Anfrage mit „429 Too Many Requests“ ab, wartet der Bot so lange wie verlangt und sendet sie erneut (bis zu 3-mal, zusammen höchstens 30 Sekunden). Andere Fehler werden nicht wiederholt, weil die Anfrage dann schon ausgeführt sein könnte. Antworten an Nutzer ohne Zugriff werden ebenfalls nicht wiederholt, damit Fremde den Bot nicht ausbremsen können.

**Kein doppeltes Speichern:** Nach dem Speichern wird der Dialog beendet, bevor die Bestätigung gesendet wird. Ein zweiter Klick auf „Einfach“ oder „Fertigstellen“ speichert deshalb nichts mehr, auch wenn die Bestätigung nicht ankam.

---

## 💻 Lokale Entwicklung und Tests

### Voraussetzungen

- Rust (stable, Edition 2021) mit `rustfmt` und `clippy`
- ein C-Linker (`cc`, z.B. aus `gcc`), den einige Abhängigkeiten brauchen

### Bot lokal starten

```bash
cp .env.example .env
# in der .env: Token und eigene ID eintragen, DB_PATH auf einen lokalen Pfad setzen:
#   DB_PATH=./data/tracker.db
cargo run --release
```

Die `.env` wird beim Start automatisch gelesen; bereits gesetzte Umgebungsvariablen haben Vorrang.

### Tests und Prüfungen

Dieselben drei Prüfungen wie in der CI:

```bash
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

Ohne lokalen C-Linker laufen sie im offiziellen Rust-Image:

```bash
docker run --rm -v "$PWD":/work -w /work rust:1-slim sh -c \
  'rustup component add rustfmt clippy && cargo fmt --all -- --check \
   && cargo clippy --locked --all-targets -- -D warnings && cargo test --locked'
```

Die Testsuite umfasst **280 Tests** in acht Dateien:

| Datei | Tests | Schwerpunkt |
| :--- | ---: | :--- |
| `tests/config_and_keyboards_tests.rs` | 27 | Konfiguration (`KEYWORDS`, `ALLOWED_USER_IDS`, Zeitzone, Commit-SHA) und Aufbau aller Keyboards |
| `tests/database_tests.rs` | 63 | Speichern, Seiten der Liste, Löschen, Migrationen und Nachträge, Vorschläge, Statistiken, Trennung der Nutzer |
| `tests/handler_tests.rs` | 66 | Dialog-Zustände, Mehrfachauswahl, Fertigstellen, Löschabfrage, Gruppen-Schutz, Hilfetext |
| `tests/utils_tests.rs` | 36 | Datums-Parsing, Zusammenfassung, Liste (auch Kürzen auf die maximale Nachrichtenlänge), Statistik-Text, CSV |
| `tests/list_tests.rs` | 24 | `/liste`: Blättern, Löschen auf jeder Seite, veraltete Listen, Doppeltipps, Rechte; vergleicht vor und nach jedem Schritt alle Datenbankzeilen, auch bei zufälliger Bedienung |
| `tests/access_tests.rs` | 20 | Nutzerverwaltung in der Datenbank (Anfragen, Statuswechsel, Übersicht, Löschen, Übernahme bestehender Daten) und Admin-Ansichten |
| `tests/bot_flow_tests.rs` | 30 | **End-to-End:** echter Handler-Baum gegen eine simulierte Telegram-API: Anfrage, Annehmen/Ablehnen, Adminbereich, Pausemodus, Löschen mit Bestätigungen, gefälschte Buttons, Telegram-Limits und fehlgeschlagene Bestätigungen, nicht zugestellte Nachrichten, Migration einer v1.4-Datenbank |
| `tests/runtime_tests.rs` | 14 | Laufender Bot gegen die simulierte Telegram-API: Abrufen von Updates, Befehlsmenü, Log ohne Nachrichteninhalte, geordnetes Beenden bei `SIGTERM` und `SIGINT`, Neustart |

Datenbanktests laufen gegen temporäre SQLite-Dateien bzw. In-Memory-Datenbanken; es wird keine echte Telegram-Verbindung gebraucht. Die End-to-End-Tests (`tests/common/mod.rs`) starten einen lokalen HTTP-Mock-Server (`wiremock`) als Bot-API, schicken Nachrichten und Button-Klicks als verschiedene Nutzer und prüfen, was der Bot an wen geschickt hat. Buttons werden dabei wie in Telegram nur gedrückt, wenn der Bot sie gerade anzeigt; für Angriffsszenarien gibt es zusätzlich gefälschte Callback-Daten.

### Mitarbeit

- Jede Änderung auf einem eigenen Branch (`feature/…`, `fix/…`, `docs/…`) und per Pull Request nach `main`.
- Vor dem Pull Request die drei Prüfungen oben ausführen.
- Releases: Version in `Cargo.toml` (und `Cargo.lock`) erhöhen, nach dem Merge ein GitHub-Release mit Tag `vX.Y.Z` anlegen.

---

## 🔄 CI/CD mit GitHub Actions

Der Workflow [`.github/workflows/docker-publish.yml`](.github/workflows/docker-publish.yml) läuft bei Pushes auf `main`, bei Tags `v*` und bei Pull Requests nach `main`.

1. **Job „Run Rust Tests“:** `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings` und `cargo test --verbose`.
2. **Job „Build & Publish Container Image“** (nur wenn die Tests grün sind): baut das Image mit dem `Dockerfile` (Build-Cache über GitHub Actions, `GIT_HASH` = Commit) und veröffentlicht es auf `ghcr.io/nilsee1/orgasmustracker`. Bei Pull Requests wird nur gebaut, nicht veröffentlicht. Das Image wird für `linux/amd64` gebaut.

| Image-Tag | Wann |
| :--- | :--- |
| `latest` | bei Pushes auf `main`; außerdem bei Release-Tags, weil `docker/metadata-action` für Versions-Tags standardmäßig auch `latest` setzt |
| `X.Y.Z` und `X.Y` (z.B. `1.4.0`, `1.4`) | bei Release-Tags `vX.Y.Z` |
| `main` | bei Pushes auf `main` |
| `<sha>` und `sha-<sha>` (z.B. `e1da133`) | bei jedem veröffentlichten Build |

Die Anmeldung an der Registry nutzt das eingebaute `GITHUB_TOKEN` mit der Berechtigung `packages: write`.

---

## 🩺 Fehlerbehebung und FAQ

**Der Bot antwortet mit „🔒 Dieser Bot ist privat.“**
Der Nutzer ist noch nicht freigeschaltet. Normale Nutzer tippen auf **📨 Freischaltung anfragen**, ein Admin nimmt die Anfrage an. Für einen Admin: die angezeigte ID in `ALLOWED_USER_IDS` eintragen und den Bot neu starten (`docker compose up -d`).

**Ich bekomme als Admin keine Freischaltungsanfragen.**
Der Admin muss dem Bot einmal selbst geschrieben haben (z.B. `/start`); vorher darf ein Bot ihm keine Nachrichten schicken. Im Log steht dann „Konnte Admin … nicht über eine neue Anfrage benachrichtigen“. Offene Anfragen sind unabhängig davon unter `/admin` → **📨 Offene Anfragen** zu sehen.

**`/admin` fehlt im Telegram-Menü.**
Gewollt: Das Menü ist für alle Nutzer gleich. Admins tippen `/admin` ein oder tippen es in `/hilfe` an.

**Ein Nutzer sieht `/admin` im Telegram-Menü.**
Die Versionen 1.5.0 bis 1.5.4 haben jedem Admin ein eigenes Menü gesetzt, und Telegram behält es, auch wenn der Nutzer kein Admin mehr ist. Ab 1.6.0 entfernt der Bot diese Menüs bei jedem Start. Zugriff auf den Adminbereich hatte der Nutzer dadurch nie.

**Ein abgelehnter Nutzer soll doch Zugriff bekommen.**
`/admin` → **👥 Nutzerliste** → Nutzer antippen → **✅ Doch freischalten**.

**Ein früherer Nutzer ist nach dem Update auf 1.5 „pausiert“.**
Er stand nicht mehr in `ALLOWED_USER_IDS`, hatte aber Einträge. Seine Daten sind vollständig erhalten. Im Adminbereich mit **▶️ Wieder aktivieren** freischalten oder mit **🗑️ Alle Daten löschen** entfernen.

**Der Bot startet nicht: „TELEGRAM_BOT_TOKEN ist nicht gesetzt oder leer“.**
In der `.env` fehlt der Token oder ist leer. (Fehlt die `.env` ganz, bricht schon `docker compose up` mit „env file … not found“ ab; sie muss neben der `docker-compose.yml` liegen.)

**Im Log steht „Konnte Bot-Befehle nicht registrieren“.**
Der Bot hatte beim Start keine Verbindung zu Telegram oder der Token ist ungültig. Netzwerk und Token prüfen.

**Der Container stoppt mit einem Fehler beim Öffnen der Datenbank.**
Der Ordner `data/` gehört nicht UID 10001 bzw. ist nicht beschreibbar: `sudo chown -R 10001:10001 data`.

**In einer Gruppe passiert nichts.**
Gewollt: Der Bot funktioniert nur im privaten Chat.

**Ein Button meldet „⚠️ Diese Auswahl ist nicht mehr aktiv“.**
Der Button gehört zu einer älteren Nachricht. Die neueste Nachricht verwenden oder mit `/orgasmus` neu beginnen. Nach einem Neustart des Bots sind alle laufenden Dialoge beendet.

**Ein Button meldet „⚠️ Dieser Eintrag ist nicht mehr aktiv“.**
Der Eintrag wurde schon gespeichert (z.B. bei einem Doppelklick oder wenn die Bestätigung nicht ankam), oder der Bot wurde zwischendurch neu gestartet. Mit `/liste` nachsehen und bei Bedarf mit `/orgasmus` neu beginnen.

**Im Log steht „Telegram-Limit erreicht“.**
Der Bot hat in kurzer Zeit zu viele Anfragen gesendet. Er wartet und versucht es selbst noch einmal; es ist nichts zu tun.

**Im Log steht „Fehler beim Abrufen neuer Nachrichten“.**
Telegram oder die Internetverbindung war kurz gestört (z.B. `TimedOut`, `Bad Gateway`). Der Bot verbindet sich selbst wieder, und Telegram hebt Nachrichten bis zu 24 Stunden auf. Nur wenn die Meldung dauerhaft kommt, Netzwerk und Token prüfen.

**Im Adminbereich steht „Nachricht nicht zugestellt“.**
Der Nutzer hat den Bot blockiert oder sein Telegram-Konto gelöscht. Freischalten, Ablehnen, Pausieren oder Löschen hat trotzdem funktioniert. Bei anderen Gründen steht die genaue Meldung im Log („Konnte Nutzer … nicht benachrichtigen“).

**Mein angefangener Eintrag ist nach einem Update weg.**
Laufende Dialoge liegen nur im Arbeitsspeicher. Gespeicherte Einträge bleiben erhalten.

**Der Stichwort-Schritt erscheint nicht.**
`KEYWORDS` ist leer oder enthält nur ungültige Einträge (Log prüfen).

**Zeiten sind um eine oder zwei Stunden verschoben.**
`TZ` in der `.env` prüfen und neu starten. Bereits gespeicherte Zeitpunkte werden dabei nicht umgerechnet.

**Eine Person bzw. ein Ort soll nicht mehr vorgeschlagen werden.**
Vorschläge kommen aus den eigenen Einträgen. Sie verschwinden, wenn die Einträge mit diesem Namen gelöscht werden, oder sie rutschen nach hinten, sobald andere häufiger verwendet werden.

**Ich habe früher „Julia, Alex“ als einen Namen eingetragen.**
Solche alten Einträge bleiben eine Person „Julia, Alex“. Neue Einträge mit beiden Personen einfach über die Mehrfachauswahl anlegen.

**Das Image startet auf dem Raspberry Pi nicht („exec format error“).**
Das veröffentlichte Image gibt es nur für `linux/amd64`. Das Image selbst bauen, siehe [Eigenes Image bauen](#eigenes-image-bauen-zb-für-arm).

---

## 📦 Versionshistorie

| Version | Datum | Änderungen |
| :--- | :--- | :--- |
| **1.6.0** | 02.01.2027 | **`/admin` nicht mehr im Telegram-Menü:** Das Menü ist jetzt für alle gleich. Alte Admin-Menüs, die auch normale Nutzer noch sehen konnten, werden beim Start entfernt. In `/hilfe` steht `/admin` weiterhin für Admins. |
| **1.5.4** | 01.01.2027 | **Log ohne Nachrichteninhalte:** Nicht verarbeitete oder nicht lesbare Nachrichten standen bisher mit Text und Absender im Log, jetzt nur noch mit ihrer Art. **Nicht zugestellte Nachrichten:** Der Adminbereich zeigt an, ob der Nutzer benachrichtigt wurde oder z.B. den Bot blockiert hat. **Schnelles Stoppen:** Der Bot beendet sich bei `docker stop` und Updates geordnet, statt nach 10 Sekunden von Docker abgebrochen zu werden. |
| **1.5.3** | 01.01.2027 | **Neue Hilfe:** `/hilfe` zeigt genau die Befehle, die der Nutzer verwenden kann, direkt zum Antippen, erklärt den ausführlichen Eintrag Schritt für Schritt und nennt Speicherort und Ansprechpartner. **`/liste` mit Seiten:** alle Einträge zum Blättern mit durchlaufenden Nummern, Löschen auf jeder Seite; pausierte Nutzer können blättern. |
| **1.5.2** | 17.12.2026 | **Telegram-Limits:** `/liste` antwortet auch bei vielen langen Angaben (sie werden gekürzt, bisher blieb die Antwort aus). Lehnt Telegram wegen zu vieler Anfragen ab, sendet der Bot nach der Wartezeit erneut. Ein Eintrag wird nicht mehr doppelt gespeichert, wenn die Bestätigung nicht ankam oder der Button zweimal gedrückt wurde. |
| **1.5.1** | 17.12.2026 | **Nutzerliste im Adminbereich nach Anzahl der Einträge sortiert:** meiste zuerst, bei Gleichstand alphabetisch. |
| **1.5.0** | 17.12.2026 | **Mehrere Nutzer und Adminbereich:** `ALLOWED_USER_IDS` sind jetzt Admins; neue Nutzer fragen ihre Freischaltung im Bot an (Annehmen/Ablehnen, abgelehnt = keine neue Anfrage). `/admin` mit Nutzerliste (nur Name, Username, Anzahl, letzter Eintrag), offenen Anfragen, Pausemodus (nur lesen, nichts wird gelöscht) und Löschen aller Daten eines Nutzers nach doppelter Bestätigung. Neue Tabelle `users`; bestehende Daten bleiben ihren Nutzern zugeordnet. End-to-End-Tests gegen eine simulierte Telegram-API. |
| **1.4.0** | 13.12.2026 | **Mehrere Personen pro Eintrag:** Personen-Mehrfachauswahl nach „Mit anderer Person“, neue Namen per Nachricht, Tabelle `entry_partners` mit automatischem Nachtrag, „Top Partner“ zählt jede Person einzeln. |
| **1.3.0** | 12.12.2026 | **Eigene Stichworte** per Nachricht, die bei neuen Einträgen wieder angeboten werden; `KEYWORDS` auf 5 begrenzt, insgesamt bis zu 15 Stichwort-Buttons. |
| **1.2.2** | 06.12.2026 | Löschen exakt nach Eintrags-ID mit aktiver Sicherheitsabfrage; Bot arbeitet nur noch in privaten Chats; `latest`-Image nur noch von `main`. |
| **1.2.1** | 04.12.2026 | Verbesserte Stichwort-Auswahl, Tabelle `entry_keywords` mit Nachtrag, Stichwort-Statistik in `/statistik`. |
| **1.2** | 04.12.2026 | Stichwort-Schritt im ausführlichen Eintrag (`KEYWORDS`). |
| **1.1** | 10.11.2026 | Feste Ort-Vorgaben entfernt (Orte kommen aus den eigenen Einträgen), Logging überarbeitet. |
| **1.0** | 06.11.2026 | Vollständige Neuentwicklung in Rust (teloxide, SQLx, Tokio, Docker, CI/CD). |

Alle Releases mit Details: [GitHub Releases](https://github.com/nilsee1/OrgasmusTracker/releases).

---

## 📜 Lizenz

MIT License.

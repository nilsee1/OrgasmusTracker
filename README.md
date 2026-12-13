# 📊 Orgasmus Tracker Telegram Bot (Rust Edition 🦀)

Ein robuster, produktionsreifer, speichereffizienter und privater Telegram-Bot in **Rust** zur Erfassung und Auswertung persönlicher Orgasmus-Protokolle. Entwickelt mit **teloxide (v0.17)**, asynchronem **Tokio**-Runtime, zustandsbehafteten Konversationen (**Dialogue State Machine**), lokaler **SQLite**-Persistenz via **SQLx**, vollständiger **Docker**-Containerisierung (Multi-Stage-Build) und automatisierter CI/CD-Pipeline zur **GitHub Container Registry (ghcr.io)** via GitHub Actions.

---

## ✨ Features & Highlights

- **⚡ Maximale Performance & minimale Ressourcen (Rust):**
  - Kompiliert zu einem einzigen statisch gelinkten Native-Binary mit minimalem RAM-Verbrauch (< 15 MB).
  - Volle Typsicherheit, Speichersicherheit ohne Garbage Collection und unübertroffene Stabilität.
- **🔒 Höchste Privatsphäre & Sicherheit:**
  - Strenger Whitelist-Schutz über `ALLOWED_USER_IDS`: Nur explizit autorisierte Telegram-User-IDs können mit dem Bot interagieren.
  - Nur private Chats: In Gruppen zeigt der Bot keine Daten an, sondern antwortet auf Befehle (und beim Hinzufügen) nur mit einem Hinweis, dass er dort nicht funktioniert.
  - Alle Daten verbleiben lokal in deiner eigenen SQLite-Datenbank (keine Drittanbieter-Cloud, kein externes Tracking).
- **💬 Intuitiver Konversations-Flow auf Deutsch (`/orgasmus`):**
  - **⚡ Einfacher Modus:** Speichert sofort mit einem Klick mit aktuellem Zeitstempel.
  - **📝 Ausführlicher Modus:** Erfasst schrittweise Datum/Uhrzeit (mit Schnellauswahl *Jetzt* und Zukunftsvalidierung), Begleitung (*Alleine* oder *Mit anderer Person*, auch mit mehreren Personen), Qualität (Skala *1 bis 10*), Stichworte und Notizen (max. 300 Zeichen).
  - **👥 Mehrere Personen:** Nach `👥 Mit anderer Person` werden beliebig viele Personen per Button an- und abgewählt (`⬜` / `☑️`), z.B. für einen Dreier, und mit `➡️ Weiter` übernommen. Angeboten werden die 10 häufigsten Personen des Nutzers (bei Gleichstand die zuletzt verwendeten zuerst); jede Person einer Begegnung zählt dabei einzeln. Ein neuer Name wird einfach als Nachricht geschickt (mehrere mit Komma getrennt, je max. 100 Zeichen): Er erscheint sofort als Button und ist schon ausgewählt. Entspricht er (ohne Beachtung der Groß-/Kleinschreibung) einer angezeigten Person, wird diese ausgewählt. Sind bereits 10 Personen angezeigt, macht die letzte nicht ausgewählte Platz; sind alle ausgewählt, wird der neue Name abgelehnt. Weiter geht es nur mit `➡️ Weiter`; `✅ Fertigstellen` speichert sofort mit den ausgewählten Personen. Jeder Nutzer sieht ausschließlich seine eigenen Personen.
  - **🏷️ Stichworte:** Nach der Qualität können beliebig viele Stichworte per Button an- und abgewählt (`⬜` / `☑️`) und mit `➡️ Weiter` übernommen werden. Angeboten werden bis zu 5 vordefinierte Stichworte (`KEYWORDS`) und bis zu 10 eigene Stichworte, also höchstens 15 Buttons. Ohne konfigurierte Stichworte entfällt der Schritt. Wird schon vor dem Stichwort-Schritt `✅ Fertigstellen` gewählt, zeigt die Zusammenfassung keine Stichwort-Zeile (statt *Keine*).
  - **✏️ Eigene Stichworte:** Im Stichwort-Schritt kann ein neues Stichwort einfach als Nachricht geschickt werden (mehrere mit Komma getrennt, je max. 20 Zeichen). Es erscheint sofort als Button und ist schon ausgewählt. Entspricht es (ohne Beachtung der Groß-/Kleinschreibung) einem angezeigten Stichwort, wird dieses ausgewählt. Wie bei Orten und Partnern werden die eigenen Stichworte aus den gespeicherten Einträgen ermittelt und bei jedem neuen Eintrag wieder angeboten: die 10 häufigsten, bei Gleichstand die zuletzt verwendeten zuerst. Jeder Nutzer sieht ausschließlich seine eigenen Stichworte. Sind bereits 10 eigene Stichworte angezeigt, macht das letzte nicht ausgewählte Platz; sind alle ausgewählt, wird das neue abgelehnt. Ein eingetipptes Stichwort wird erst mit dem Eintrag gespeichert, beim Abbruch entfällt es.
  - **Globale Navigation:** In jedem Schritt stehen `✅ Fertigstellen` (speichert alle bisherigen Angaben) und `❌ Abbruch` (verwirft den Entwurf) bereit.
  - **Saubere UI:** Vorherige Inline-Keyboards werden bei Texteingaben automatisch entfernt.
- **📜 Verlauf, Historie & Löschen (`/liste` oder `/letzte`):**
  - Listet die letzten 10 Einträge des anfragenden Nutzers chronologisch sortiert mit allen Details auf.
  - **Interaktive Löschfunktion:** Über den Button `🗑️ Einträge löschen` können Einträge mit Checkboxen (`⬜` / `☑️`) markiert und nach einer Sicherheitsabfrage per Batch-Delete in einer einzigen Transaktion gelöscht werden.
- **📈 Statistiken (`/statistik` oder `/stats`):**
  - Einträge nach Zeitraum (7/30/365 Tage, laufendes Jahr, Vorjahr), Begleitung, Ø Qualität, Serien & Abstände, Zeit-Muster sowie Top Orte und Top Partner. Bei Einträgen mit mehreren Personen zählt jede Person einzeln (der Eintrag selbst zählt bei *Mit anderer Person* einmal).
  - **🏷️ Top Stichworte:** Die 5 häufigsten Stichworte mit Anzahl, Anteil an allen Einträgen mit Stichworten, Ø Qualität und Abweichung vom Gesamtschnitt (z.B. `+0.6`, `−0.5`, `±0.0`), dazu das Stichwort mit der besten Ø Qualität unter allen, die mindestens 3-mal verwendet wurden. Stichworte, die nicht mehr in `KEYWORDS` stehen, zählen weiterhin mit.
- **🐳 DevOps & Container-Ready:**
  - Schlankes Multi-Stage `Dockerfile` basierend auf `rust:1-slim` und `debian:12-slim`.
  - Ausführung unter dediziertem Non-Root-Benutzer (`appuser:10001`).
  - `docker-compose.yml` für 1-Klick-Bereitstellung mit persistentem Volume `./data:/app/data`.
  - Automatische GitHub Actions CI/CD Pipeline für Build, Test & Push zu `ghcr.io`.

---

## 🛠️ Tech Stack

- **Programmiersprache:** Rust (Edition 2021)
- **Telegram Bot Framework:** `teloxide` v0.17 (asynchron, `dptree`, `Dialogue`, `InlineKeyboardMarkup`, Rustls TLS)
- **Async Runtime:** `tokio` v1.43
- **Datenbank:** `sqlx` v0.8 mit SQLite-Treiber, WAL-Modus (Write-Ahead-Logging) und Foreign Keys
- **Zeitzonen:** `chrono` und `chrono-tz` (Standard: `Europe/Berlin`)
- **Containerisierung:** Docker (Multi-Stage-Build) & Docker Compose
- **CI/CD:** GitHub Actions mit GHCR-Integration

---

## 📋 Datenbank-Schema (`entries`)

Die SQLite-Tabelle wird beim Start automatisch initialisiert:

| Spalte | Typ | Beschreibung |
| :--- | :--- | :--- |
| `id` | `INTEGER PRIMARY KEY AUTOINCREMENT` | Eindeutige Eintrags-ID |
| `user_id` | `INTEGER NOT NULL` | Telegram-ID des Nutzers |
| `type` | `TEXT NOT NULL` | `'simple'` oder `'detailed'` |
| `timestamp` | `TEXT NOT NULL` | Datum & Uhrzeit (`YYYY-MM-DD HH:MM`) |
| `company` | `TEXT NULL` | `'Alleine'` oder `'Mit anderer Person'` |
| `partner_name` | `TEXT NULL` | Namen der Begleitung, mit `", "` verbunden (`NULL`, wenn keine) |
| `quality` | `INTEGER NULL` | Bewertung von `1` bis `10` |
| `keywords` | `TEXT NULL` | Ausgewählte Stichworte, mit `", "` verbunden (`NULL`, wenn keine) |
| `description` | `TEXT NULL` | Optionale Notiz/Beschreibung |
| `created_at` | `TEXT NOT NULL` | ISO-8601 Zeitstempel der Erstellung |

Ein Index auf `(user_id, timestamp DESC, id DESC)` garantiert schnelle Abfragen für die Historie.

### Stichwort-Tabelle (`entry_keywords`)

Für die Stichwort-Statistiken und die eigenen Stichworte im Stichwort-Schritt wird jedes ausgewählte Stichwort zusätzlich als eigene Zeile gespeichert:

| Spalte | Typ | Beschreibung |
| :--- | :--- | :--- |
| `entry_id` | `INTEGER NOT NULL` | Verweis auf `entries(id)` (`ON DELETE CASCADE`) |
| `keyword` | `TEXT NOT NULL` | Das Stichwort |
| `position` | `INTEGER NOT NULL` | Reihenfolge in der Auswahl (ab `0`) |

Primärschlüssel ist `(entry_id, keyword)`, ein Index auf `keyword` beschleunigt die Auswertung. Neue Einträge schreiben die Stichworte in einer Transaktion in beide Tabellen; `entries.keywords` bleibt die Quelle für `/liste` und den CSV-Export, sodass ein Rollback auf v1.2.0 möglich bleibt. Beim Start werden Einträge mit gefüllter `keywords`-Spalte, aber ohne Zeilen in `entry_keywords` automatisch nachgetragen (idempotent).

Die Tabelle hat keine eigene Nutzer-Spalte: Wem ein Stichwort gehört, ergibt sich immer aus dem verknüpften Eintrag (`JOIN entries … WHERE entries.user_id = ?`). So liefern Statistiken und eigene Stichworte nur Stichworte aus den Einträgen des anfragenden Nutzers.

### Personen-Tabelle (`entry_partners`)

Für die Personen-Auswahl und die Top Partner wird jede ausgewählte Person zusätzlich als eigene Zeile gespeichert:

| Spalte | Typ | Beschreibung |
| :--- | :--- | :--- |
| `entry_id` | `INTEGER NOT NULL` | Verweis auf `entries(id)` (`ON DELETE CASCADE`) |
| `name` | `TEXT NOT NULL` | Name der Person |
| `position` | `INTEGER NOT NULL` | Reihenfolge in der Auswahl (ab `0`) |

Primärschlüssel ist `(entry_id, name)`. Neue Einträge schreiben die Personen in einer Transaktion in beide Tabellen; `entries.partner_name` bleibt die Quelle für `/liste` und den CSV-Export, sodass ein Rollback auf v1.3.0 möglich bleibt. Beim Start werden Einträge mit gefüllter `partner_name`-Spalte, aber ohne Zeilen in `entry_partners` automatisch nachgetragen (idempotent). Ältere Versionen haben genau einen Namen pro Eintrag gespeichert; er wird unverändert als eine Person übernommen, auch wenn er ein Komma enthält. Wie bei den Stichworten ergibt sich der Nutzer immer aus dem verknüpften Eintrag.

---

## 🚀 Schnellstart & Einrichtung

### 1. Bot bei Telegram anlegen (@BotFather)

1. Öffne Telegram und starte einen Chat mit [@BotFather](https://t.me/BotFather).
2. Sende den Befehl `/newbot` und vergib einen Namen und Benutzernamen (z.B. `MeinTrackerBot`).
3. Kopiere den erhaltenen **HTTP API Token** (z.B. `123456789:ABCdefGhIJKlmNoPQRsTUVwxyZ`).
4. *(Empfohlen)* Befehlsmenü bei BotFather einrichten:
   - Sende `/setcommands` an BotFather.
   - Wähle deinen Bot aus und sende folgende Zeilen:
     ```text
     orgasmus - Neuen Orgasmus erfassen (Einfach oder Ausführlich)
     liste - Die letzten 10 Einträge anzeigen
     hilfe - Befehlsübersicht und Hilfe
     abbrechen - Aktuellen Dialog abbrechen
     ```

### 2. Eigene Telegram User-ID herausfinden

Der Bot antwortet aus Sicherheitsgründen nur Nutzern in `ALLOWED_USER_IDS`. Du kannst deine ID auf zwei Wegen ermitteln:
- Schreibe dem Bot [@userinfobot](https://t.me/userinfobot) auf Telegram (er nennt dir deine ID sofort).
- **Oder:** Starte den Bot später und sende `/start`. Der Bot weist unberechtigten Zugriff ab und zeigt dir dabei direkt deine Telegram-ID im Chat an.

### 3. Umgebungskonfiguration (`.env`)

Erstelle eine `.env`-Datei basierend auf `.env.example`:

```bash
cp .env.example .env
```

Passe die Variablen an:

```env
# Dein Bot Token von @BotFather
TELEGRAM_BOT_TOKEN=123456789:ABCdefGhIJKlmNoPQRsTUVwxyZ

# Erlaubte User-IDs (kommagetrennt für mehrere Nutzer)
ALLOWED_USER_IDS=123456789

# Pfad zur SQLite-Datenbank (Standard für Docker: /app/data/tracker.db)
DB_PATH=/app/data/tracker.db

# Zeitzone (Standard: Europe/Berlin)
TZ=Europe/Berlin

# Stichworte für den ausführlichen Modus (optional, kommagetrennt)
KEYWORDS=Entspannt,Intensiv,Spontan,Romantisch,Morgens

# Log-Level (Standard: info)
RUST_LOG=info
```

**`KEYWORDS`** ist optional. Es werden höchstens 5 Stichworte verwendet, jedes darf höchstens 20 Zeichen lang sein. Stichworte mit bis zu 12 Zeichen stehen zu zweit in einer Button-Zeile, längere bekommen eine eigene Zeile. Leere Einträge und Duplikate (ohne Beachtung der Groß-/Kleinschreibung) werden entfernt, zu lange oder überzählige Einträge mit einer Warnung im Log ignoriert. Fehlt die Variable oder ist sie leer, wird der Stichwort-Schritt übersprungen (dann gibt es auch keine eigenen Stichworte). Da Kommas als Trennzeichen dienen, können Stichworte selbst keine Kommas enthalten. Früher verwendete Stichworte, die nicht mehr in `KEYWORDS` stehen (oder über die ersten 5 hinausgehen), erscheinen als eigene Stichworte, sofern sie zu den 10 häufigsten gehören.

---

## 🐳 Deployment mit Docker Compose (Empfohlen)

### 1. Datenverzeichnis vorbereiten
Erstelle das lokale Verzeichnis für die SQLite-Datenbank und stelle sicher, dass der Container Schreibrechte besitzt:

```bash
mkdir -p data
# Schreibrechte für den Non-Root-Container-User (UID 10001) vergeben:
chmod 777 data
```

### 2. Container starten
Starte den Bot im Hintergrund:

```bash
docker compose up -d
```

### 3. Logs einsehen & Status prüfen
```bash
docker compose logs -f
```

### 4. Container stoppen oder neustarten
```bash
# Stoppen
docker compose down

# Neustarten
docker compose restart
```

---

## 💻 Lokale Entwicklung & Tests (Ohne Docker)

Falls du den Bot direkt mit Rust ausführen möchtest:

### 1. Tests ausführen
Das Projekt enthält eine umfassende Testsuite mit 181 Unit- und Integrationstests:

```bash
cargo test
```

### 2. Bot lokal kompilieren und starten
```bash
cargo run --release
```

---

## 🔄 CI/CD mit GitHub Actions & GitHub Container Registry (ghcr.io)

Die im Repository enthaltene Workflow-Datei [`.github/workflows/docker-publish.yml`](.github/workflows/docker-publish.yml) übernimmt vollautomatisch:
1. **Automatisierte Prüfungen:** Prüft bei jedem Push und Pull Request die Formatierung (`cargo fmt --all -- --check`) und Lints (`cargo clippy --all-targets -- -D warnings`) und führt die gesamte Rust-Testsuite (`cargo test`) aus.
2. **Multi-Arch Docker Build & Push:**
   - Baut das schlanke Produktions-Image via Multi-Stage-Build und veröffentlicht es auf `ghcr.io`.
   - Tags: `:latest` (nur vom Branch `main`), Branch-Tags (z.B. `:rust`), `:sha-...` und semantische Versionen (`:v*`).
3. **Sicherheit:** Verwendet das eingebaute `GITHUB_TOKEN` mit `packages: write` Berechtigung.

---

## 📜 Lizenz
MIT License.

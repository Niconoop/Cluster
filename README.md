# Cluster (`Cluster.dll`) — Eigenständiges Offline-Digital-Tacho-Plugin von Niconoop

**Cluster** (von **Niconoop**) ist ein eigenständiges ETS2-/ATS-Plugin (`Cluster.dll`), das **ohne externe `.exe`-App** und **zu 100 % offline ohne Server-Verbindung** direkt im Spielprozess läuft.

## Features
- **Alle 6 Tacho-Designs**: GT Linie, Zeiger, Werksuhr, Ziffer, Kombi, Fahrerhaus (Direct2D + DirectWrite, 1280×480).
- **2D-Vektorkarte & 3D-Fahransicht** direkt im Kombiinstrument (Direct3D 11), inkl. Außenspiegel beim Blinken, Blitzer-Warnungen, Ampelphasen, KI- und Multiplayer-Fahrzeugen (Convoy, TruckersMP, TrucklineMP).
- **Spurgenaue Navigation** aus dem lokalen Straßengraph.
- **Lokales Musik-Widget** über Windows SMTC (Spotify, Browser, VLC, YouTube Music usw. — ohne Internet/API).
- **Lenkrad- & Tastatursteuerung** anhand deiner Spiel-Belegung (`controls.sii`: `mix display` & `mix dashmapzoom`) — **ausschließlich über DirectInput 8**, komplett ohne `winmm.lib` / `joyGetPosEx`.
- **In-Game-Einstellungsmenü** via **`Strg+F9`** (ImGui über DX11 — kollidiert nicht mit `OPCImmersion` auf `Strg+F8`).
- **Automatischer Dashboard-Mod**: Erzeugt beim ersten Spielstart automatisch `Dokumente\<Spiel>\Cluster\cluster.scs` aus deinen lokalen Spielarchiven (patcht nur die digitalen Kombiinstrumente; der normale GPS-Bildschirm bleibt unberührt).
- **RAM-Wächter**: Gibt 3D-/Karten-Ressourcen nach 90 s Nichtnutzung oder bei < 900 MB freiem RAM automatisch frei.

## Installation (Fertiges Paket in `Cluster\dist\`)
1. Kopiere aus `Cluster\dist\` **beide Einträge** in den `plugins`-Ordner deines Spiels:
   - `Cluster.dll`
   - Ordner `Cluster\` (enthält in v1.0.0 bereits die fertigen Offline-Kartendaten unter `Cluster\maps-data\`)
   - Beispielpfad ETS2: `C:\Program Files (x86)\Steam\steamapps\common\Euro Truck Simulator 2\bin\win_x64\plugins\`
2. **Hinweis zu `OPCPlugin.dll`**: Wenn bereits `OPCPlugin.dll` im `plugins`-Ordner liegt, bleibt `Cluster.dll` automatisch inaktiv, damit sich beide Plugins nicht um die Dashboard-Textur streiten. Um `Cluster.dll` eigenständig zu nutzen, entferne/verschiebe `OPCPlugin.dll` aus dem `plugins`-Ordner.
3. Spiel starten, im SDK-Hinweis auf **OK** klicken und in einen LKW mit digitalem Display (z. B. Scania 2025, Volvo FH 2021/2024, DAF 2021/XD, MAN TGX 2020, Renault T 2024, Iveco S-Way) setzen.
4. Mit **`Strg+F9`** das Einstellungsmenü öffnen.

## Steuerung
| Aktion | Taste |
|---|---|
| Einstellungsmenü öffnen/schließen | **`Strg+F9`** |
| Menü schließen | `Esc` |
| Fokus kurz ans Spiel abgeben (z. B. Kamera drehen) | Rechtsklick außerhalb des Menüs (erneuter Rechtsklick holt Fokus zurück) |
| Mittel-Widget umschalten (Musik / Karte / 3D / LKW / Auftrag / Leer) | Spieltaste `mix display` (Tastatur oder Lenkrad) |
| Karten-Zoom umschalten | Spieltaste `mix dashmapzoom` (Tastatur oder Lenkrad) |

## Offline-Kartendaten (v1.0.0 mitgeliefert & selbst generierbar)
In Version **1.0.0** sind alle Offline-Kartendaten direkt unter `dist\Cluster\maps-data\` mitgeliefert:
- **Straßengraph & 3D-Szene**: `europe-graph.json.gz`, `europe-nodes.json.gz`, `europe-roads.json.gz`, `europe-roadLooks.json.gz`, `europe-prefabs.json.gz`, `europe-prefabDescriptions.json.gz`, `europe-sceneAreas.json.gz`, `europe-sceneBuildings.json.gz`, `truckline-*.json.gz`, `truckersmp-hq-*.json.gz`
- **Vektorkacheln & Symbole**: `world.pmtiles`, `ets2.pmtiles`, `ets2-footprints.pmtiles`, `ets2-truckline-hq.pmtiles`, `ets2-truckersmp-hq.pmtiles`, `sprites@2x.json`, `sprites@2x.png`
- **ProMods (optional)**: `promods.pmtiles` (~208 MB) + `promods-scene.json.gz` (~29 MB) — können gelöscht werden, wenn du kein ProMods spielst.

### Suchreihenfolge für Kartendaten
1. Benutzerdefinierter Pfad im `Strg+F9`-Menü (**Offline & System → Eigener Kartenordner**)
2. `<Spiel>\bin\win_x64\plugins\Cluster\maps-data\`
3. `Dokumente\<Spiel>\Cluster\maps-data\`

### Eigene Kartendaten für neue Spiel-/DLC-Versionen erzeugen
Wenn SCS ein großes Karten-Update oder DLC veröffentlicht, kannst du die Dateien komplett lokal aus deinen eigenen Spielarchiven (`.scs`) neu generieren (z. B. mit `ts-map` / `map-parser` → `europe-*.json.gz`, `tippecanoe` / `pmtiles` → `ets2.pmtiles`, `ets2-footprints.pmtiles`) und einfach in einen der oben genannten `maps-data`-Ordner legen. Sowohl unkomprimierte `.json` als auch `.json.gz` werden automatisch unterstützt.

## Gespeicherte Benutzerdaten
Alle Einstellungen und automatisch erzeugten Dateien landen lokal unter:
- `Dokumente\<Spiel>\Cluster\settings.json` — Einstellungen
- `Dokumente\<Spiel>\Cluster\cluster.scs` — automatisch erzeugte Dashboard-Mod
- `Dokumente\<Spiel>\Cluster\Cluster.log` — Diagnose-Log

## Selber bauen
Voraussetzungen: Rust (`rustup`, MSVC x64 Toolchain) und Visual Studio 2022 (C++ Desktop / MSBuild v143).
```powershell
.\build.ps1
```
Das Skript führt alle Rust-Unit-Tests aus, baut `core\target\release\cluster_core.lib` (statische `/MT`-CRT), baut `plugin\x64\Release\Cluster.dll` und aktualisiert `dist\Cluster.dll`.

## Lizenz & Credits
Dieses Projekt steht unter der **GNU General Public License v3.0 or later (`GPL-3.0-or-later`)** — siehe [LICENSE](LICENSE).

**Cluster** (von **Niconoop**) nutzt und portiert Open-Source-Komponenten bzw. Konzepte u. a. aus:
- **WestPlay** (≤ v2.4.1, `GPL-3.0-or-later`)
- **truckermudgeon/maps** (`GPL-3.0`)
- **ETS2LA** (`MIT` / `GPL-3.0`)
- **SCS Telemetry SDK** (`MIT`), **TruckersMP GameClientSDK** (`MIT`), **Dear ImGui** (`MIT`), **MinHook** (`BSD-2-Clause`), **CityHash** (`MIT`) sowie SIL-OFL-/Apache-2.0-Schriften.

Alle Einzelheiten und Copyright-Hinweise stehen in [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).

> **Hinweis zu Kartendaten & Dritt-Mods:** Dieses Git-Repository enthält **keine** Spieldateien und **keine** ProMods- oder Multiplayer-Kartendaten. Insbesondere ProMods-Dateien (`promods.pmtiles`, `promods-scene.json.gz`) dürfen laut ProMods-EULA nicht weiterverbreitet werden und müssen von jedem Nutzer lokal aus den eigenen Spieldateien generiert werden.

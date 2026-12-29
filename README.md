# Cluster (`Cluster.dll`) — Offline-Digital-Tacho-Plugin von Niconoop

[![Build Cluster.dll](https://github.com/Niconoop/Cluster/actions/workflows/build.yml/badge.svg)](https://github.com/Niconoop/Cluster/actions/workflows/build.yml)
[![License: GPL v3](https://img.shields.io/badge/License-GPLv3-blue.svg)](LICENSE)

**Cluster** (von **Niconoop**) ist ein eigenständiges ETS2-/ATS-Plugin (`Cluster.dll`), das **ohne externe `.exe`-App** und **offline** direkt im Spielprozess läuft. Ins Internet geht nur die Suche nach Updates (beim Spielstart, unter „Info & Menü“ abschaltbar).

---

## Vorschau

| 2D-Offline-Karte im Kombiinstrument | Lokales Musik-Widget (Windows SMTC) |
|---|---|
| ![Cluster 2D-Offline-Karte im Cockpit](docs/preview-map.jpg) | ![Cluster Musik-Widget im Cockpit](docs/preview-music.jpg) |

---

## Vorschau

| 2D-Offline-Karte im Kombiinstrument | Lokales Musik-Widget (Windows SMTC) |
|---|---|
| ![Cluster 2D-Offline-Karte im Cockpit](docs/preview-map.jpg) | ![Cluster Musik-Widget im Cockpit](docs/preview-music.jpg) |

---

## Features
- **6 Tacho-Designs**: GT Linie, Zeiger, Werksuhr, Ziffer, Kombi, Fahrerhaus (Direct2D + DirectWrite, 1280×480).
- **2D-Vektorkarte & 3D-Fahransicht** direkt im Kombiinstrument (Direct3D 11), inkl. Routenlinie in frei wählbarer Akzentfarbe, 3D-Außenspiegel beim Blinken, Blitzer-Warnungen, Ampelphasen sowie KI- und Multiplayer-Fahrzeugen (Convoy, TruckersMP, TrucklineMP).
- **Spurhaltewarnung**: Ab 60 km/h meldet der Tacho in der Mitte „Spur verlassen“, wenn du ohne Blinker auf eine Fahrbahnmarkierung zudriftest (Spurlage aus den lokalen Kartendaten; abschaltbar im Menü).
- **Trip-Kilometer** unten links neben Tank und Ø-Verbrauch, im Menü auf 0 stellbar.
- **Spurgenaue Navigation** aus lokal generierten Kartendaten ([Anleitung: MAPS_GUIDE.md](MAPS_GUIDE.md)).
- **Lokales Musik-Widget** über Windows SMTC (Spotify, Browser, VLC, YouTube Music usw. — ohne Internet/API).
- **Lenkrad- & Tastatursteuerung** anhand deiner Spiel-Belegung (`controls.sii`: `mix display` & `mix dashmapzoom`) — **ausschließlich über DirectInput 8**, komplett ohne `winmm.lib` / `joyGetPosEx` (vermeidet `DINPUT.DLL`/`fmod.dll`-Heap-Crashes).
- **In-Game-Einstellungsmenü** via **`Strg+F9`** (ImGui über DX11).
- **Automatischer Dashboard-Mod**: Erzeugt beim ersten Spielstart automatisch `Dokumente\<Spiel>\Cluster\cluster.scs` aus deinen lokalen Spielarchiven (patcht nur die digitalen Kombiinstrumente; das normale Spiel-GPS bleibt unberührt).
- **RAM-Wächter**: Gibt 3D-/Karten-Ressourcen nach 90 s Nichtnutzung oder bei < 900 MB freiem RAM automatisch frei.

---

## Unterstützte LKWs (Digitale Kombiinstrumente)

Cluster patcht automatisch alle modernen LKWs mit digitalem 8:3-Kombiinstrument (`ui/dashboard/*.sii`, Gruppe `950`):

- **DAF**: XG / XG+ / XF 2021 (`daf_2021`, `daf_2021_mph`), XD (`daf_xd`, `daf_xd_mph`), XF Electric (`daf_xf_electric`, `daf_xf_electric_uk`)
- **Iveco**: S-Way (`iveco_sway_ic10`, `iveco_sway_ic10_mph`)
- **MAN**: TGX 2020 (`man_tgx_2020`, `man_tgx_2020_mph`)
- **Renault**: T 2024 (`renault_t_2024`, `renault_t_2024_uk`), E-Tech T (`renault_etech_t`)
- **Scania**: S / R Smart Dash 2025 (`scania_2025`), S BEV (`scania_s_2024e`)
- **Volvo**: FH 2021 (`volvo_fh_2021`, `volvo_fh_2021_mph`), FH Aero / 2024 (`volvo_fh_2024`, `volvo_fh_2024_mph`)

*(Ältere LKWs mit rein analogen Zeigerinstrumenten besitzen kein digitales Dashboard-Canvas und zeigen das normale Spiel-Cockpit unverändert an.)*

---

## Installation

1. Lade die neueste **`Cluster-vX.Y.Z.zip`** aus den [GitHub Releases](https://github.com/Niconoop/Cluster/releases) herunter (oder baue `Cluster.dll` selbst mit `.\build.ps1`).
2. Kopiere `Cluster.dll` in den `plugins`-Ordner deines Spiels:
   ```text
   C:\Program Files (x86)\Steam\steamapps\common\Euro Truck Simulator 2\bin\win_x64\plugins\Cluster.dll
   ```
3. *(Optional für 2D-Karte, 3D-Ansicht & spurgenaue Navigation)* Lege deine lokal erzeugten Offline-Kartendaten in `plugins\Cluster\maps-data\` (oder `Dokumente\<Spiel>\Cluster\maps-data\`) ab — siehe **[MAPS_GUIDE.md](MAPS_GUIDE.md)**.
4. Spiel starten, im SDK-Hinweis auf **OK** klicken und in einen unterstützten LKW setzen.
5. Mit **`Strg+F9`** das Einstellungsmenü öffnen.

---

## Steuerung

| Aktion | Taste |
|---|---|
| Einstellungsmenü öffnen / schließen | **`Strg+F9`** |
| Menü schließen | `Esc` |
| Fokus kurz ans Spiel abgeben (z. B. Kamera drehen) | Rechtsklick außerhalb des Menüs (erneuter Rechtsklick holt Fokus zurück) |
| Mittel-Widget umschalten (Musik / Karte / 3D / LKW / Auftrag / Leer) | Spieltaste `mix display` (Tastatur oder Lenkrad) |
| Karten-Zoom umschalten | Spieltaste `mix dashmapzoom` (Tastatur oder Lenkrad) |

---

## Häufige Fragen (FAQ)

- **Warum erscheint der Tacho in meinem LKW nicht?**  
  Prüfe, ob du einen der oben gelisteten LKWs mit digitalem Display fährst, ob die Zündung/Elektrik eingeschaltet ist und ob `Dokumente\<Spiel>\Cluster\Cluster.log` meldet `mod mount: ... erfolgreich eingebunden`.
- **Ich nutze `OPCPlugin.dll` — gibt es Konflikte?**  
  Falls `OPCPlugin.dll` im selben `plugins`-Ordner liegt, bleibt `Cluster.dll` automatisch inaktiv, um Textur-Konflikte zu vermeiden. Entferne `OPCPlugin.dll` vorübergehend, wenn du `Cluster.dll` eigenständig nutzen möchtest. `OPCImmersion.dll` (`Strg+F8`) und `ts-fmod-plugin-v2.dll` laufen problemlos parallel.
- **Warum sind keine Kartendaten im Git-Repository?**  
  Kartendaten werden aus deinen eigenen Spielarchiven (bzw. ProMods) extrahiert und dürfen insbesondere bei ProMods laut EULA nicht weiterverbreitet werden. In [MAPS_GUIDE.md](MAPS_GUIDE.md) findest du die Schritt-für-Schritt-Anleitung, um sie lokal selbst zu erzeugen.
- **Wo speichert Cluster meine Einstellungen?**  
  Lokal unter `Dokumente\<Spiel>\Cluster\`: `settings.json` (Einstellungen), `cluster.scs` (automatisch erzeugte Dashboard-Mod) und `Cluster.log` (Diagnose-Log).

---

## Selber bauen

Voraussetzungen:
- **Rust** (`rustup`, Toolchain `x86_64-pc-windows-msvc`)
- **Visual Studio 2022** (Workload *Desktopentwicklung mit C++*, Toolset `v143`, Windows 10/11 SDK)

```powershell
.\build.ps1
```

Das Skript führt alle Rust-Unit-Tests aus, baut `core\target\release\cluster_core.lib` (statische `/MT`-CRT), baut `plugin\x64\Release\Cluster.dll` und kopiert das Ergebnis nach `dist\Cluster.dll`.

---

## Lizenz & Credits

Dieses Projekt steht unter der **GNU General Public License v3.0 or later (`GPL-3.0-or-later`)** — siehe [LICENSE](LICENSE).

**Cluster** (von **Niconoop**, entwickelt mit KI-Unterstützung durch **Claude**) nutzt und portiert Open-Source-Komponenten bzw. Konzepte u. a. aus:
- **WestPlay** (≤ v2.4.1, `GPL-3.0-or-later`)
- **truckermudgeon/maps** (`GPL-3.0`)
- **ETS2LA** (`MIT` / `GPL-3.0`)
- **SCS Telemetry SDK** (`MIT`), **TruckersMP GameClientSDK** (`MIT`), **Dear ImGui** (`MIT`), **MinHook** (`BSD-2-Clause`), **CityHash** (`MIT`) sowie SIL-OFL-/Apache-2.0-Schriften.

Alle Einzelheiten und Copyright-Hinweise stehen in [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).

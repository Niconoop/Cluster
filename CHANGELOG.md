# Changelog — Cluster (`Cluster.dll`)

## [1.2.0] - 2026-12-29

### Added
- **Automatische Updates (`plugin/src/selfupdate.cpp`)**: Beim Spielstart fragt Cluster auf plugins.openpipeclub.com nach einer neuen Version, lädt nur geänderte Dateien im Hintergrund und tauscht sie beim Beenden des Spiels aus. Eigene Kartendaten und selbst gebaute DLLs bleiben unberührt. Schalter und Status unter „Info & Menü“.

## [1.1.1] - 2026-12-19

### Fixed
- **Frachtgewicht zeigte immer 0 t** (`core/src/tacho/draw.rs`): Das Gewicht kommt in Tonnen, wurde aber nochmal durch 1000 geteilt.
- **Spieluhr im Mehrspieler** (`plugin/src/telemetry.cpp`): Der Zeitversatz zur Server-Uhr wurde als s64 angemeldet, das Spiel lehnt das ab; jetzt s32, umgeschrieben ins 64-Bit-Feld.

## [1.1.0] - 2026-12-05

### Added
- **Spurhaltewarnung (`core/src/tacho/lane.rs`, `routing::roads_near`)**: Ab 60 km/h zeigt der Tacho in der Mitte „Spur verlassen“, wenn der Lkw ohne Blinker auf eine Fahrbahnmarkierung (Leitlinie, Mittellinie, Fahrbahnrand) zudriftet und sie mit der Außenkante berührt; die überfahrene Linie pulsiert orange. Spurlage aus den lokalen Kartendaten (Straßen im Umkreis von 220 m, im Hintergrund geladen), keine Warnung in Kreuzungen, beim Blinken, mit Warnblinker und 2,5 s danach. Braucht Kartendaten und den Straßengraphen. Schalter „Spurhaltewarnung“ im Menü (`showLaneAssist`, belegt das bisherige Füllbyte von `ClusterSettingsC`).
- **Trip-Kilometer**: Unten links stehen jetzt Tank, Ø-Verbrauch und Trip in festen Spalten. Der Trip zählt ab der letzten Rückstellung (Knopf „Trip auf 0 stellen“ im Menü, `cluster_core_reset_trip`), gespeichert in `Dokumente\<Spiel>\Cluster	rip.json`; bei Lkw-Wechsel beginnt er neu.

### Fixed
- **Ø-Verbrauch flackerte**: Der Spielwert pendelt zwischen Nachbarwerten und meldet kurz 0 – jetzt geglättet, neue Zahl erst bei deutlicher Änderung und höchstens alle 2 s.
- **Übergänge der Straßenstücke in Karte/3D nicht in einer Linie (`scene3d/mesh.rs`)**: Die Querkante am Ende eines Stücks folgte dem letzten Polylinien-Teilstück statt der Straßenrichtung am Knoten (bis 0,8 m Versatz am Fahrbahnrand). Die Richtung an den Enden wird jetzt exakt aus der Hermite-Kurve bestimmt. Test `scene3d::tests::road_joints_line_up`.

## [1.0.0] - 2026-12-04

### Added
- **GitHub- & GPLv3-Release-Vorbereitung**:
  - Offizieller Lizenztext in `Cluster/LICENSE` (`GPL-3.0-or-later`) sowie vollständige Drittanbieter-Credits in `Cluster/THIRD_PARTY_LICENSES.md` (WestPlay, truckermudgeon/maps, ETS2LA, SCS SDK MIT, TruckersMP SDK MIT, Dear ImGui MIT, MinHook BSD-2, CityHash MIT, OFL-Schriften).
  - `Cluster/.gitignore` angelegt (schließt `core/target/`, `plugin/x64/` und `dist/` inkl. Kartendaten/Binaries sauber aus).
  - Lizenz- und Ursprungs-Credits in `Cargo.toml`, Quellcode-Headern (`game_image.h`, `mod_mount.cpp`, `screen_mod.rs`), `menu.cpp` (`Info & Menü`) und `README.md` ergänzt sowie `plugin/Include/scs_sdk/LICENSE` übernommen.
  - Ausführliche Kartendaten-Anleitung (`Cluster/MAPS_GUIDE.md`), Liste aller 19 unterstützten digitalen LKW-Dashboards & FAQ in `Cluster/README.md` sowie automatischer GitHub-Actions-Build-/Release-Workflow (`Cluster/.github/workflows/build.yml` inkl. PE-Import-Prüfung) hinzugefügt.
  - Zwei In-Game-Vorschaubilder (`Cluster/docs/preview-map.jpg` & `Cluster/docs/preview-music.jpg`) in `Cluster/README.md` eingebunden.
  - **Claude** als Contributor (`Co-Authored-By: Claude <noreply@anthropic.com>`) sowie in `Cluster/README.md` vermerkt.

### Fixed
- **Routenfarbe folgt jetzt live der Akzentfarbe (`tacho/mod.rs`, `scene3d/render.rs`, `scene3d/mod.rs`)**: Die 2D-Kartenroute nutzt jetzt `self.settings.accent` statt festem Orange (`#f5a524`), und der Routen-Mesh-Cache (`RouteDraw`) prüft `d.color == color`, sodass ein Farbwechsel im `Strg+F9`-Menü die Route auf Karte und in der 3D-Ansicht sofort live umfärbt.

### Changed
- **In-Game-Menü im Graphit-Design (`OPCImmersion`-Stil) (`Cluster/plugin/src/menu.cpp`)**:
  - Komplette Umstellung auf das „Graphit“-Designsystem von `OPCImmersion`: abgerundetes schwebendes Fenster (22 px) mit weichem 6-Stufen-Schatten und sanftem Einblenden, Kopfzeile mit weißer `CL`-Marke, Status-Chip, animiertem Master-Pill-Schalter und Schließen-Button, schwebende Sidebar-Rail mit Gruppenüberschriften, Segoe Fluent Icons und aktivem Bernstein-Punkt.
  - 6 Seiten (`Übersicht`, `Darstellung`, `Mitte & Widgets`, `Karte & 3D`, `Offline & Karten`, `Info & Menü`) mit klickbaren 2-Spalten-Design- und Widget-Karten, Live-Telemetrie-Balken (`meter`), animierten Pill-Switches (`toggleRow`), Immersion-Slidern (Standardwert-Markierung, Rechtsklick-Reset, Shift-Feineinstellung) und `segmented`-Auswahlleisten sowie deutscher AltGr-Tastaturunterstützung (`ToUnicodeEx`).
- **Urhebervermerk „von Niconoop“**:
  - Hinterlegt im In-Game-Menü (Kopfzeile, Sidebar-Fußzeile, Info-Seite), im Tacho-Wartebildschirm (`draw.rs`), in den Plugin-Metadaten & Logs (`dllmain.cpp`), im automatisch erzeugten Dashboard-Mod-Manifest (`screen_mod.rs`, `MOD_FORMAT` auf `2` erhöht) sowie in `README.md` und `dist/README.txt`.
  - Neu gebaut (`Cluster.dll`, 6,38 MB, SHA-256 `6F9010735AC8EF875135A3820A1507D5E3909DD87E3FE6B7686349AAB59C6ECF`) und im ETS2-`plugins`-Ordner aktualisiert.

### Added
- **Projekt-Grundgerüst (`Cluster/`)**: Separater, eigenständiger Ordner für das offline laufende ETS2-/ATS-Digital-Tacho-Plugin (`Cluster.dll`) ohne `.exe` und ohne Server-Abhängigkeit.
  - `Cluster/core/`: Eingebettete Schriften (`Barlow`, `Barlow Condensed`, `JetBrains Mono`, `Inter Tight`, `Roboto Condensed`) sowie lokale Geo-/Blitzer-Daten (`landPatches.json`, `promodsIslands.json`, `ets2Speedcams.ts`).
  - `Cluster/plugin/`: SCS-SDK, MinHook, ImGui (`ImGuiR.lib`) und TruckersMP-SDK übernommen.
- **Offline-Rust-Kern (`Cluster/core/`)**:
  - Eigenständige statische Bibliothek (`cluster_core.lib`, kompiliert mit `+crt-static` passend zu MSVC `/MT`, ohne `reqwest`/`tauri`/`winmm`).
  - Vollständiger Tacho-Renderer (`NativeTacho` mit Direct2D/DirectWrite + `scene3d` Direct3D 11 für 2D-Vektorkarte und 3D-Fahransicht), alle 6 Designs (`gt`, `zeiger`, `werksuhr`, `ziffer`, `kombi`, `fahrerhaus`), SMTC-Musik-Widget, spurgenaue Navigation (`routing` + `tacho/nav`), Blitzer, Ampeln, Totwinkel-Warnung und RAM-Wächter (< 900/1200 MB + 90-s-Idle-Freigabe).
  - Lokaler Dashboard-Mod-Generator (`screen_mod.rs`), der `Dokumente\<Spiel>\Cluster\cluster.scs` direkt aus den Spielarchiven erzeugt (nur Kombiinstrument-Gruppe `950`, GPS-Bildschirm bleibt unberührt).
  - Typensichere C-ABI (`ffi.rs`) mit flacher `ClusterSettingsC`-Struktur für das In-Game-Menü sowie 12 bestandenen Unit-Tests inkl. Offline-Direct2D-Render-Test.
- **C++-Plugin-Hülle (`Cluster/plugin/`)**:
  - Reine In-Prozess-Puffer für Telemetrie (`telemetry.cpp`), GPS-Route (`routedata.cpp`), KI-/MP-Verkehr und Ampeln (`traffic.cpp`) — keine globalen Shared-Memory-Konflikte.
  - Automatischer Dashboard-Mod-Build und Einbindung über `mod_mount.cpp` (`Local\Cluster.ModMounted.<pid>`).
  - DirectInput-8-Hook (`input.cpp`) für Lenkradtasten (`display_joy` / `zoom_joy`), Tastatur (`controls.sii`) und Menü-Maussteuerung — komplett ohne `winmm.lib` / `joyGetPosEx`.
  - DX11-Upload (`screen.cpp`) exklusiv für Dash-Texturen (`1280×760..767`, GPS bleibt unberührt) sowie ImGui-Einstellungsmenü (`menu.cpp`) auf **`Strg+F9`**.
  - Koexistenz-Schutz in `dllmain.cpp`: Bleibt automatisch inaktiv, falls `OPCPlugin.dll` bereits geladen ist.
- **Release-Build, Verifikation & Auslieferung (`Cluster/dist/`, `build.ps1`, `README.md`)**:
  - `Cluster.dll` (6,35 MB, MSVC `/MT` statisch gelinkt, SHA-256 `8B97CA347C6DE772AC1C4213A31BA22AEE07385EA99E2151F30272E7A17D2094`) erfolgreich gebaut und geprüft: **kein `WINMM.dll`**, **kein `DINPUT.DLL`**, **kein `VCRUNTIME140.dll`**, **keine Netzwerk-/HTTP-Imports (`WS2_32`/`WINHTTP`/`WININET`)**, **keine Server-URLs**, Live-`LoadLibraryW`-Test erfolgreich.
  - 14/14 Core-Tests bestanden inkl. Live-Dashboard-Mod-Test gegen lokale ETS2-Spieldateien (19 digitale Dashboards automatisch gepatcht).
  - Fertiges Auslieferungspaket in `Cluster/dist/` erstellt (`Cluster.dll`, `README.txt` sowie alle v1.0.0-Offline-Kartendaten unter `Cluster/dist/Cluster/maps-data/` — 24 Dateien, 406,03 MB inkl. Standard-Europa, TrucklineMP, TruckersMP, ProMods, Gebäude-Footprints und Sprites).
  - Ein-Befehl-Build-Skript (`Cluster/build.ps1`) und ausführliche deutsche Dokumentation (`Cluster/README.md`) erstellt.

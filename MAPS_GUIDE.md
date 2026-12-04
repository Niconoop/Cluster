# Offline-Kartendaten selbst erzeugen (`maps-data`)

**Cluster** funktioniert zu **100 % offline ohne Server**.  
Für die **Tacho-Grundfunktionen** (Geschwindigkeit, Drehzahl, Gang, Tempolimit, Tempomat, Blinker, Warnmeldungen, Musik-Widget, LKW- & Auftrags-Widget) werden **keine Kartendaten** benötigt.

Wenn du zusätzlich die **2D-Vektorkarte**, die **3D-Fahransicht** und die **spurgenaue Abbiegenavigation** nutzen möchtest, legt Cluster die benötigten Kartendaten lokal aus einem `maps-data`-Ordner ab.

> **Wichtig zu Urheberrecht & ProMods:**  
> Dieses Repository enthält keine aus Spielarchiven extrahierten Dateien und keine ProMods-Daten. Die ProMods-EULA verbietet die Weiterverbreitung von ProMods-Karten — erzeuge alle Kartendaten immer **lokal aus deinen eigenen Spiel- und Mod-Dateien**.

---

## 1. Wo sucht Cluster nach `maps-data`?

Cluster sucht in dieser Reihenfolge (der erste Ordner mit `europe-graph.json[.gz]` oder `europe-nodes.json[.gz]` wird verwendet):

1. **Eigener Ordner** im In-Game-Menü (`Strg+F9` → **Offline & Karten → Eigener Pfad zu maps-data**)
2. `<Spiel>\bin\win_x64\plugins\Cluster\maps-data\`
3. `Dokumente\<Spiel>\Cluster\maps-data\`

Sowohl unkomprimierte `.json`-Dateien als auch Gzip-komprimierte `.json.gz`-Dateien werden automatisch gelesen (`.json.gz` spart ca. 85 % Speicherplatz).

---

## 2. Benötigte Dateien im Ordner `maps-data\`

### Basis (Navigation, Straßennetz & 3D-Fahransicht)
| Datei | Zweck |
|---|---|
| `europe-graph.json` *(oder `.json.gz`)* | Straßengraph für Routing & spurgenaue Abbiegehinweise |
| `europe-nodes.json` *(oder `.json.gz`)* | Straßenknoten & Koordinaten |
| `europe-roads.json` *(oder `.json.gz`)* | Straßenstücke, Spuren & Geometrie |
| `europe-roadLooks.json` *(oder `.json.gz`)* | Fahrbahntypen & Spurbreiten |
| `europe-prefabs.json` *(oder `.json.gz`)* | Kreuzungen, Kreisverkehre, Ausfahrten |
| `europe-prefabDescriptions.json` *(oder `.json.gz`)* | Prefab-Spurverläufe |

*(Für ATS analog mit Präfix `usa-` statt `europe-`.)*

### 2D-Kartenkacheln, Wasser, Gebäude & POI-Symbole
| Datei | Zweck |
|---|---|
| `ets2.pmtiles` | Vektorkacheln (Straßen, Städte, POIs, Fähren, Schienen) |
| `world.pmtiles` | Wasserflächen & Küstenlinien |
| `ets2-footprints.pmtiles` *(optional)* | 3D-Gebäudeumrisse auf der Karte |
| `sprites@2x.json` & `sprites@2x.png` | POI-Symbole (Tankstelle, Werkstatt, Rastplatz, Maut, Fähre usw.) |

### Optional (Szene / Dritt-Mods)
| Datei | Zweck |
|---|---|
| `europe-sceneAreas.json.gz` / `europe-sceneBuildings.json.gz` | Zusätzliche 3D-Flächen & Gebäude entlang der Strecke |
| `promods.pmtiles` + `promods-scene.json.gz` | ProMods-Kartenkacheln & 3D-Szene (**nur lokal für dich selbst erzeugen, nie weitergeben!**) |

---

## 3. Schritt-für-Schritt-Erzeugung mit `truckermudgeon/maps`

Voraussetzungen:
- **Node.js** (≥ 20/24) + **npm** + **node-gyp** (für das native SCS-Parser-Modul)
- **[tippecanoe](https://github.com/felt/tippecanoe)** (unter Windows am einfachsten über **WSL2 / Ubuntu**: `sudo apt install tippecanoe` oder selbst kompiliert)
- Deine lokale **ETS2**- bzw. **ATS**-Installation

### Schritt 1: `truckermudgeon/maps` klonen & bauen
```bash
git clone --recurse-submodules https://github.com/truckermudgeon/maps.git
cd maps
npm install
npm run build -w packages/clis/parser
```

### Schritt 2: Spielarchive lokal parsen
Ersetze den Pfad ggf. durch dein eigenes ETS2-Installationsverzeichnis:
```bash
npx parser -i "C:\Program Files (x86)\Steam\steamapps\common\Euro Truck Simulator 2" -o out/parser
```
*(Dauert je nach CPU und installierten Map-DLCs ca. 2–5 Minuten.)*

### Schritt 3: Routing-Graph, PMTiles-Kacheln & Sprites erzeugen
```bash
# 1. Routing-Graph (erzeugt europe-graph.json)
npx generator graph -m europe -i out/parser -o out/maps-data

# 2. 2D-Vektorkacheln (erzeugt ets2.pmtiles — benötigt tippecanoe)
npx generator map -m europe -i out/parser -o out/maps-data

# 3. 3D-Gebäude-Footprints (optional, erzeugt ets2-footprints.pmtiles)
npx generator footprints -m europe -i out/parser -o out/maps-data

# 4. POI-Spritesheet (erzeugt sprites@2x.json und sprites@2x.png)
npx generator spritesheet -m europe -i out/parser -o out/maps-data

# 5. Wasser-/Welt-Basiskarte (erzeugt world.pmtiles)
tippecanoe -Z4 -z8 -b 10 -X -o out/maps-data/world.pmtiles \
  packages/clis/generator/resources/countries.geojson \
  packages/clis/generator/resources/states.geojson \
  packages/clis/generator/resources/water.geojson
```

### Schritt 4: Parser-JSONs übernehmen (optional als `.json.gz` komprimieren)
Kopiere diese Dateien aus `out/parser/` ebenfalls nach `out/maps-data/`:
- `europe-nodes.json`
- `europe-roads.json`
- `europe-roadLooks.json`
- `europe-prefabs.json`
- `europe-prefabDescriptions.json`

Optional kannst du in PowerShell alle `.json`-Kartendaten (außer `sprites@2x.json`!) zu `.json.gz` packen, um mehrere Hundert MB Platz zu sparen:
```powershell
Get-ChildItem "out\maps-data\europe-*.json" | ForEach-Object {
    $in = [IO.File]::OpenRead($_.FullName)
    $out = [IO.File]::Create("$($_.FullName).gz")
    $gz = New-Object IO.Compression.GZipStream($out, [IO.Compression.CompressionLevel]::Optimal)
    $in.CopyTo($gz)
    $gz.Dispose(); $out.Dispose(); $in.Dispose()
    Remove-Item $_.FullName
}
```

### Schritt 5: In Cluster einbinden
Kopiere den fertigen Inhalt von `out\maps-data\` in deinen Ordner:
```text
<ETS2>\bin\win_x64\plugins\Cluster\maps-data\
```
*(oder wähle den Pfad direkt im Spiel unter `Strg+F9` → **Offline & Karten**).*

---

## 4. RAM-Hinweis (Geräte mit 16 GB RAM / Handhelds)
Wenn dein System wenig freien Arbeitsspeicher hat:
- Cluster entlädt Karte/3D automatisch nach **90 s Nichtnutzung** oder bei **< 900 MB freiem RAM**.
- Im Menü (`Strg+F9` → **Karte & 3D**) kannst du **2D-Karte & 3D-Ansicht** oder den **Straßengraph** jederzeit einzeln abschalten oder mit einem Klick auf **„Straßengraph jetzt freigeben“** sofort RAM zurückholen.

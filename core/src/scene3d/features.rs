//! Was die Karte außer den Straßen zeigt (wie die MapLibre-Karte des Tachos): Wasser (world.pmtiles), Land- und
//! Wasser-Flicken (Island, ProMods-Inseln), Städtenamen, Symbole (Tankstellen, Werkstätten, Firmen, Ampeln …) aus
//! ets2.pmtiles bzw. promods.pmtiles, und die Blitzer. Gelesen auf einem Hilfs-Thread, Lagen in Spielkoordinaten.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

use parking_lot::Mutex;

use crate::native_gfx::Image;
use crate::logic::{game_to_lat_lng, lat_lng_to_game, speed_cameras};
use crate::pmtiles::{self, PmTiles};

/// Ring in Spielkoordinaten (x, z)
pub type Ring = Vec<[f64; 2]>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconKind {
    Poi,
    Company,
    Traffic,
}

#[derive(Clone, Debug)]
pub struct Icon {
    pub x: f64,
    pub z: f64,
    pub sprite: String,
    pub kind: IconKind,
}

#[derive(Clone, Debug)]
pub struct Label {
    pub x: f64,
    pub z: f64,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct Camera {
    pub x: f64,
    pub z: f64,
    pub limit: i32,
}

/// Ringe, die zusammen eine Fläche ergeben (Löcher und Inseln über gerade/ungerade); je Kachel bzw. Flicken eine
/// Gruppe, damit sich die Puffer benachbarter Kacheln nicht gegenseitig auslöschen
pub type Group = Vec<Ring>;

#[derive(Default)]
pub struct Features {
    pub water: Vec<Group>,
    pub water_mask: Vec<Group>,
    pub land: Vec<Group>,
    pub icons: Vec<Icon>,
    pub labels: Vec<Label>,
    pub cameras: Vec<Camera>,
}

// Geöffnete Kartendateien bleiben offen (Verzeichnisse im Speicher, Kacheln im Zwischenspeicher)
static FILES: LazyLock<Mutex<HashMap<String, Arc<Mutex<PmTiles>>>>> = LazyLock::new(Default::default);

pub fn open(name: &str) -> Option<Arc<Mutex<PmTiles>>> {
    if let Some(f) = FILES.lock().get(name) {
        return Some(f.clone());
    }
    match PmTiles::open(name) {
        Ok(pm) => {
            let f = Arc::new(Mutex::new(pm));
            FILES.lock().insert(name.to_string(), f.clone());
            Some(f)
        }
        Err(e) => {
            crate::log!("[Karte] {name} nicht verfügbar: {e}");
            None
        }
    }
}

/// Wie variantFilter: `only` = nur in diesem Modus, `hide` = in diesen Modi nicht
fn in_variant(f: &pmtiles::Feature, v: &str) -> bool {
    if let Some(only) = f.str("only") {
        if only != v {
            return false;
        }
    }
    !f.str("hide").is_some_and(|h| h.split(',').any(|x| x.trim() == v))
}

/// Kacheln der Zoomstufe z, die den Kreis (x, z, r) in Spielkoordinaten abdecken
fn tiles(x: f64, z: f64, r: f64, tz: u8) -> Vec<(u64, u64)> {
    let corners = [(x - r, z - r), (x + r, z - r), (x - r, z + r), (x + r, z + r)];
    let ll: Vec<(f64, f64)> = corners.iter().filter_map(|&(a, b)| game_to_lat_lng(a, b)).collect();
    if ll.is_empty() {
        return Vec::new();
    }
    let n = (1u64 << tz) as f64;
    let (mut x0, mut x1, mut y0, mut y1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
    for (lat, lng) in ll {
        let (tx, ty) = (pmtiles::tile_x(lng, tz), pmtiles::tile_y(lat, tz));
        x0 = x0.min(tx);
        x1 = x1.max(tx);
        y0 = y0.min(ty);
        y1 = y1.max(ty);
    }
    let cl = |v: f64| v.floor().clamp(0.0, n - 1.0) as u64;
    let mut out = Vec::new();
    for tx in cl(x0)..=cl(x1) {
        for ty in cl(y0)..=cl(y1) {
            out.push((tx, ty));
        }
    }
    out
}

fn to_game(tz: u8, tx: u64, ty: u64, p: (f64, f64), extent: f64) -> [f64; 2] {
    let (lng, lat) = pmtiles::tile_to_lng_lat(tz, tx, ty, p.0, p.1, extent);
    let (gx, gz) = lat_lng_to_game(lat, lng);
    [gx, gz]
}

fn geojson_rings(src: &str, wanted: &str) -> Vec<Group> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(src) else { return Vec::new() };
    let mut out = Vec::new();
    for f in v["features"].as_array().into_iter().flatten() {
        if f["properties"]["type"].as_str() != Some(wanted) {
            continue;
        }
        let polys: Vec<&serde_json::Value> = match f["geometry"]["type"].as_str() {
            Some("Polygon") => vec![&f["geometry"]["coordinates"]],
            Some("MultiPolygon") => f["geometry"]["coordinates"].as_array().map(|a| a.iter().collect()).unwrap_or_default(),
            _ => continue,
        };
        for poly in polys {
            let mut group = Vec::new();
            for ring in poly.as_array().into_iter().flatten() {
                let r: Ring = ring
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|c| {
                        let (lng, lat) = (c.get(0)?.as_f64()?, c.get(1)?.as_f64()?);
                        let (x, z) = lat_lng_to_game(lat, lng);
                        Some([x, z])
                    })
                    .collect();
                if r.len() >= 3 {
                    group.push(r);
                }
            }
            if !group.is_empty() {
                out.push(group);
            }
        }
    }
    out
}

const LAND_PATCHES: &str = include_str!("../../data/landPatches.json");
const PROMODS_ISLANDS: &str = include_str!("../../data/promodsIslands.json");

/// Alles im Kreis (x, z, r) laden. `zoom`: Kartenzoom (wählt die Kachelstufe wie MapLibre)
pub fn load(x: f64, z: f64, r: f64, zoom: f32, promods: bool, variant: &str) -> Features {
    let mut out = Features::default();
    let near = |px: f64, pz: f64| (px - x).abs() <= r && (pz - z).abs() <= r;

    // Wasser (world.pmtiles bis Stufe 8)
    if let Some(world) = open("world.pmtiles") {
        let mut pm = world.lock();
        let tz = (zoom.floor() as u8).clamp(pm.h.min_zoom, pm.h.max_zoom);
        for (tx, ty) in tiles(x, z, r, tz) {
            let Ok(Some(t)) = pm.tile(tz, tx, ty) else { continue };
            let Ok(layers) = pmtiles::decode(&t, &["water"]) else { continue };
            let mut group = Vec::new();
            for l in layers {
                for f in l.features.iter().filter(|f| f.kind == 3) {
                    for ring in &f.parts {
                        group.push(ring.iter().map(|&p| to_game(tz, tx, ty, p, l.extent)).collect());
                    }
                }
            }
            if !group.is_empty() {
                out.water.push(group);
            }
        }
    }
    // Flicken: Land an der Spiel-Lage, Wasser über der echten Lage (Island usw.)
    let patches = if promods { PROMODS_ISLANDS } else { LAND_PATCHES };
    out.water_mask = geojson_rings(patches, "water-mask");
    out.land = geojson_rings(patches, "land");

    // Punkte der Spielkarte
    let base = if promods { "promods.pmtiles" } else { "ets2.pmtiles" };
    if let Some(ets2) = open(base) {
        let mut pm = ets2.lock();
        // Punkte stehen nur bis Stufe 10 in den Kacheln (MapLibre vergrößert die von 10)
        let tz = (zoom.floor() as u8).clamp(pm.h.min_zoom, pm.h.max_zoom.min(10));
        for (tx, ty) in tiles(x, z, r, tz) {
            let Ok(Some(t)) = pm.tile(tz, tx, ty) else { continue };
            let Ok(layers) = pmtiles::decode(&t, &["ets2"]) else { continue };
            for l in layers {
                for f in l.features.iter().filter(|f| f.kind == 1 && in_variant(f, variant)) {
                    for p in &f.parts {
                        // Punkte im Kachelpuffer stehen auch in der Nachbarkachel
                        if p[0].0 < 0.0 || p[0].1 < 0.0 || p[0].0 >= l.extent || p[0].1 >= l.extent {
                            continue;
                        }
                        let g = to_game(tz, tx, ty, p[0], l.extent);
                        if !near(g[0], g[1]) {
                            continue;
                        }
                        match f.str("type") {
                            Some("poi") if f.get("secret") != Some(&pmtiles::Val::Bool(true)) => {
                                if let Some(sprite) = f.str("sprite") {
                                    let kind = if f.str("poiType") == Some("company") { IconKind::Company } else { IconKind::Poi };
                                    out.icons.push(Icon { x: g[0], z: g[1], sprite: sprite.to_string(), kind });
                                }
                            }
                            Some("traffic") => {
                                if let Some(sprite) = f.str("sprite") {
                                    out.icons.push(Icon { x: g[0], z: g[1], sprite: sprite.to_string(), kind: IconKind::Traffic });
                                }
                            }
                            Some("city") => {
                                if let Some(name) = f.str("name:de").or_else(|| f.str("name")) {
                                    out.labels.push(Label { x: g[0], z: g[1], text: name.to_string() });
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    }
    // Blitzer
    for c in speed_cameras() {
        let (gx, gz) = lat_lng_to_game(c.lat, c.lng);
        if near(gx, gz) {
            out.cameras.push(Camera { x: gx, z: gz, limit: c.speed_limit.round() as i32 });
        }
    }
    out
}

// ── Symbole (sprites@2x) ─────────────────────────────────────────────────────────────────────────────────────────

/// Fertig ausgeschnittene Symbole: Name → Bild (in Bildpunkten der Karte: halbe Größe, pixelRatio 2)
static ICONS: LazyLock<Mutex<HashMap<String, Option<Arc<Image>>>>> = LazyLock::new(Default::default);

pub fn icon(name: &str) -> Option<Arc<Image>> {
    ICONS.lock().get(name).cloned().flatten()
}

/// Symbolbogen ausschließlich lokal aus dem Kartenordner (100 % offline).
fn read_asset(name: &str) -> Option<Vec<u8>> {
    crate::routing::map_dir().map(|d| d.join(name)).filter(|p| p.is_file()).and_then(|p| std::fs::read(p).ok())
}

/// Fehlende Symbole aus dem Bogen ausschneiden (der Bogen selbst wird danach wieder freigegeben)
pub fn ensure_icons(names: &[&str]) {
    let missing: Vec<String> = {
        let have = ICONS.lock();
        let mut m: Vec<String> = names.iter().filter(|n| !have.contains_key(**n)).map(|n| n.to_string()).collect();
        m.sort();
        m.dedup();
        m
    };
    if missing.is_empty() {
        return;
    }
    let Some(json) = read_asset("sprites@2x.json").and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) else { return };
    let Some(sheet) = read_asset("sprites@2x.png").and_then(|b| image::load_from_memory(&b).ok()).map(|i| i.to_rgba8()) else { return };
    let mut have = ICONS.lock();
    for name in missing {
        let e = &json[&name];
        let (Some(x), Some(y), Some(w), Some(h)) = (e["x"].as_u64(), e["y"].as_u64(), e["width"].as_u64(), e["height"].as_u64()) else {
            have.insert(name, None);
            continue;
        };
        if x + w > sheet.width() as u64 || y + h > sheet.height() as u64 || w == 0 || h == 0 {
            have.insert(name, None);
            continue;
        }
        let part = image::imageops::crop_imm(&sheet, x as u32, y as u32, w as u32, h as u32).to_image();
        use std::hash::{Hash, Hasher};
        let mut hs = std::collections::hash_map::DefaultHasher::new();
        ("sprite", &name).hash(&mut hs);
        have.insert(name, Some(Arc::new(Image::from_rgba(hs.finish(), w as u32, h as u32, part.as_raw()))));
    }
}


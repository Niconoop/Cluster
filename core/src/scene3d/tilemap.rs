//! Die Karte aus den Vektorkacheln (ets2.pmtiles / promods.pmtiles) – für die TruckPlay-Karte, die man bis auf ganz
//! Europa herauszoomen kann (dort reichen die Straßendaten der Szene nicht). Wie der MapLibre-Stil: Kartenflächen,
//! Kreuzungsflächen, Straßen mit Rand (Breite nach Zoom, in Bildpunkten), dazu Wasser über `features`.
//! Die Kacheln baut ein Hilfs-Thread (Spielkoordinaten relativ zur Kachelmitte), die Grafikkarte bekommt sie fertig.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc;

use super::gpu::{Gpu, Mesh, Vertex};
use super::mesh::{triangulate, Geo};
use crate::logic::{game_to_lat_lng, lat_lng_to_game};
use crate::pmtiles;

type Key = (u8, u64, u64);

/// Straßenfarben je Art (freeway, divided, local, sonst, rail), Kreuzungen, Fähren und Gebäude
pub struct RoadColors {
    pub kinds: [[f32; 4]; 5],
    pub junction: [f32; 4],
    pub ferry: [f32; 4],
    pub wall: [f32; 4],
    pub roof: [f32; 4],
    pub edge: [f32; 4],
}

pub struct Built {
    key: Key,
    file: String,
    variant: String,
    origin: (f64, f64),
    areas: Geo,
    prefabs: Geo,
    roads: Geo,
    ferries: Geo,
    buildings: Geo,
    building_edges: Vec<Vertex>,
}

pub struct Tile {
    pub origin: (f64, f64),
    pub areas: Option<Mesh>,
    pub prefabs: Option<Mesh>,
    pub roads: Option<Mesh>,
    pub ferries: Option<Mesh>,
    pub buildings: Option<Mesh>,
    pub building_edges: Option<Mesh>,
    used: u64,
}

pub struct TileSet {
    tx: mpsc::Sender<Vec<Built>>,
    rx: mpsc::Receiver<Vec<Built>>,
    tiles: HashMap<Key, Tile>,
    pending: HashSet<Key>,
    busy: bool,
    file: String,
    variant: String,
    light: bool,
    buildings_3d: bool,
    tick: u64,
    /// Was das letzte `update` zum Zeichnen gewählt hat
    draw: Vec<Key>,
}

fn road_kind(t: Option<&str>) -> usize {
    match t {
        Some("freeway") => 0,
        Some("divided") => 1,
        Some("local") => 2,
        Some("train" | "tram") => 4,
        _ => 3,
    }
}

fn in_variant(f: &pmtiles::Feature, v: &str) -> bool {
    if let Some(only) = f.str("only") {
        if only != v {
            return false;
        }
    }
    !f.str("hide").is_some_and(|h| h.split(',').any(|x| x.trim() == v))
}

/// Linie als Band ohne Breite: je Punkt zwei Ecken, Normale = Gehrung (der Vertex-Shader schiebt sie um die halbe
/// Breite hinaus, so bleibt die Breite in Bildpunkten fest)
pub(super) fn line(g: &mut Geo, pts: &[[f32; 2]], col: [f32; 4]) {
    let n = pts.len();
    if n < 2 {
        return;
    }
    let seg_n = |a: [f32; 2], b: [f32; 2]| {
        let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
        let l = dx.hypot(dz).max(1e-6);
        [-dz / l, dx / l]
    };
    let base = g.v.len() as u32;
    for i in 0..n {
        let na = if i > 0 { seg_n(pts[i - 1], pts[i]) } else { seg_n(pts[0], pts[1]) };
        let nb = if i + 1 < n { seg_n(pts[i], pts[i + 1]) } else { na };
        let (mx, mz) = (na[0] + nb[0], na[1] + nb[1]);
        let ml = mx.hypot(mz);
        let (mx, mz) = if ml < 1e-4 { (na[0], na[1]) } else { (mx / ml, mz / ml) };
        // Gehrung: so lang, dass die Kante parallel bleibt (bei spitzen Winkeln begrenzt, keine Zacken)
        let k = (1.0 / (mx * na[0] + mz * na[1]).max(0.5)).min(1.5);
        let p = [pts[i][0], 0.0, pts[i][1]];
        // Enden um die halbe Breite verlängern (eckige Kappe): sonst klaffen Lücken, wo Straßenstücke, Kachelränder
        // und Kreuzungen aneinanderstoßen
        let (tx, tz) = if i == 0 { (-na[1], na[0]) } else if i + 1 == n { (nb[1], -nb[0]) } else { (0.0, 0.0) };
        g.v.push(Vertex { pos: p, nor: [mx * k + tx, 0.0, mz * k + tz], col, ext: [-1.0, 0.0, 0.0] });
        g.v.push(Vertex { pos: p, nor: [-mx * k + tx, 0.0, -mz * k + tz], col, ext: [1.0, 0.0, 0.0] });
        if i > 0 {
            let a = base + (i as u32 - 1) * 2;
            g.i.extend_from_slice(&[a, a + 2, a + 1, a + 1, a + 2, a + 3]);
        }
    }
}

/// Linie in Striche zerlegen (`on` Strich, `off` Lücke, in Metern)
fn dashed(pts: &[[f32; 2]], on: f32, off: f32) -> Vec<Vec<[f32; 2]>> {
    let mut out: Vec<Vec<[f32; 2]>> = Vec::new();
    if pts.len() < 2 || on <= 0.0 {
        return out;
    }
    let mut drawing = true;
    let mut left = on;
    let mut cur: Vec<[f32; 2]> = vec![pts[0]];
    for w in pts.windows(2) {
        let (mut a, b) = (w[0], w[1]);
        let mut len = (b[0] - a[0]).hypot(b[1] - a[1]);
        while len > 1e-4 {
            let step = left.min(len);
            let t = step / len;
            let p = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
            if drawing {
                cur.push(p);
            }
            left -= step;
            len -= step;
            a = p;
            if left <= 1e-4 {
                if drawing {
                    if cur.len() >= 2 {
                        out.push(std::mem::take(&mut cur));
                    }
                    cur.clear();
                } else {
                    cur = vec![p];
                }
                drawing = !drawing;
                left = if drawing { on } else { off };
            }
        }
    }
    if drawing && cur.len() >= 2 {
        out.push(cur);
    }
    out
}

fn polygon(g: &mut Geo, ring: &[[f32; 2]], col: [f32; 4]) {
    let r: Vec<[f64; 2]> = ring.iter().map(|p| [p[0] as f64, p[1] as f64]).collect();
    let tris = triangulate(&r);
    if tris.is_empty() {
        return;
    }
    let base = g.v.len() as u32;
    for p in ring {
        g.v.push(Vertex { pos: [p[0], 0.0, p[1]], nor: [0.0; 3], col, ext: [0.0; 3] });
    }
    for t in tris {
        g.i.extend_from_slice(&[base + t[0] as u32, base + t[1] as u32, base + t[2] as u32]);
    }
}

fn extrude_building(g: &mut Geo, edges: &mut Vec<Vertex>, ring: &[[f32; 2]], h: f32, wall: [f32; 4], roof: [f32; 4], edge: [f32; 4], raised: bool) {
    let mut pts: Vec<[f32; 2]> = ring.to_vec();
    if pts.len() >= 2 && (pts[0][0] - pts[pts.len() - 1][0]).hypot(pts[0][1] - pts[pts.len() - 1][1]) < 1e-3 {
        pts.pop();
    }
    let n = pts.len();
    if n < 3 {
        return;
    }
    let area: f32 = (0..n).map(|i| pts[i][0] * pts[(i + 1) % n][1] - pts[(i + 1) % n][0] * pts[i][1]).sum();
    if area < 0.0 {
        pts.reverse();
    }
    let y1 = if raised { h.clamp(2.0, 40.0) } else { 0.0 };
    let v = |p: [f32; 3], nor: [f32; 3], col: [f32; 4]| Vertex { pos: p, nor, col, ext: [0.0; 3] };
    // Dach (oder Grundriss)
    let r64: Vec<[f64; 2]> = pts.iter().map(|p| [p[0] as f64, p[1] as f64]).collect();
    let tris = triangulate(&r64);
    if !tris.is_empty() {
        let base = g.v.len() as u32;
        for p in &pts {
            g.v.push(v([p[0], y1, p[1]], [0.0, 1.0, 0.0], roof));
        }
        for t in tris {
            g.i.extend_from_slice(&[base + t[0] as u32, base + t[1] as u32, base + t[2] as u32]);
        }
    }
    // Wände und Dachkanten
    for i in 0..n {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        let (a1, b1) = ([a[0], y1, a[1]], [b[0], y1, b[1]]);
        edges.push(v(a1, [0.0, 1.0, 0.0], edge));
        edges.push(v(b1, [0.0, 1.0, 0.0], edge));
        if raised {
            let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
            let l = dx.hypot(dz).max(1e-6);
            let nor = [dz / l, 0.0, -dx / l];
            let s = 1.0 + 0.16 * (0.6 * nor[0] + 0.8 * nor[2]);
            let wc = [(wall[0] * s).min(1.0), (wall[1] * s).min(1.0), (wall[2] * s).min(1.0), 1.0];
            let (a0, b0) = ([a[0], 0.0, a[1]], [b[0], 0.0, b[1]]);
            g.tri(v(a0, nor, wc), v(b0, nor, wc), v(b1, nor, wc));
            g.tri(v(a0, nor, wc), v(b1, nor, wc), v(a1, nor, wc));
        }
    }
}

fn build(key: Key, file: &str, variant: &str, areas_col: [[f32; 4]; 4], roads: &RoadColors, buildings_3d: bool) -> Option<Built> {
    let (z, tx, ty) = key;
    let f = super::features::open(file)?;
    let mut pm = f.lock();
    let tile = pm.tile(z, tx, ty).ok()??;
    let layers = pmtiles::decode(&tile, &["ets2"]).ok()?;
    drop(pm);
    let (clng, clat) = pmtiles::tile_to_lng_lat(z, tx, ty, 0.5, 0.5, 1.0);
    let origin = lat_lng_to_game(clat, clng);
    let mut out = Built {
        key,
        file: file.to_string(),
        variant: variant.to_string(),
        origin,
        areas: Geo::default(),
        prefabs: Geo::default(),
        roads: Geo::default(),
        ferries: Geo::default(),
        buildings: Geo::default(),
        building_edges: Vec::new(),
    };
    for l in layers {
        let conv = |p: (f64, f64)| {
            let (lng, lat) = pmtiles::tile_to_lng_lat(z, tx, ty, p.0, p.1, l.extent);
            let (gx, gz) = lat_lng_to_game(lat, lng);
            [(gx - origin.0) as f32, (gz - origin.1) as f32]
        };
        // Kartenflächen nach zIndex
        let mut areas: Vec<&pmtiles::Feature> = l.features.iter().filter(|f| f.kind == 3 && f.str("type") == Some("mapArea") && in_variant(f, variant)).collect();
        areas.sort_by_key(|f| f.get("zIndex").and_then(|v| match v { pmtiles::Val::Num(n) => Some(*n as i64), _ => None }).unwrap_or(0));
        for f in areas {
            let c = f.get("color").and_then(|v| match v { pmtiles::Val::Num(n) => Some(*n as usize), _ => None }).unwrap_or(0).min(3);
            for ring in &f.parts {
                let r: Vec<[f32; 2]> = ring.iter().map(|&p| conv(p)).collect();
                polygon(&mut out.areas, &r, areas_col[c]);
            }
        }
        for f in l.features.iter().filter(|f| in_variant(f, variant) && f.get("hidden") != Some(&pmtiles::Val::Bool(true))) {
            match (f.kind, f.str("type")) {
                (3, Some("prefab")) => {
                    for ring in &f.parts {
                        let r: Vec<[f32; 2]> = ring.iter().map(|&p| conv(p)).collect();
                        polygon(&mut out.prefabs, &r, roads.junction);
                    }
                }
                (2, Some("road")) => {
                    let col = roads.kinds[road_kind(f.str("roadType"))];
                    for part in &f.parts {
                        let pts: Vec<[f32; 2]> = part.iter().map(|&p| conv(p)).collect();
                        line(&mut out.roads, &pts, col);
                    }
                }
                (2, Some("ferry")) => {
                    // Gestrichelt (6 px Strich, 6 px Lücke bei dieser Kachelstufe), wie die Fährlinien der alten Karte
                    let dash = (6.0 * super::metres_per_px(z as f32 + 0.5, origin.1, false)) as f32;
                    for part in &f.parts {
                        let pts: Vec<[f32; 2]> = part.iter().map(|&p| conv(p)).collect();
                        for piece in dashed(&pts, dash, dash) {
                            line(&mut out.ferries, &piece, roads.ferry);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    // Gebäude aus ets2-footprints.pmtiles (ab Kachelstufe 9)
    if z >= 9 {
        if let Some(fp) = super::features::open("ets2-footprints.pmtiles") {
            let mut pm = fp.lock();
            let fz = z.clamp(pm.h.min_zoom, pm.h.max_zoom);
            let shift = z.saturating_sub(fz);
            let (fx, fy) = (tx >> shift, ty >> shift);
            let tile = pm.tile(fz, fx, fy).ok().flatten();
            drop(pm);
            if let Some(tile) = tile {
                if let Ok(layers) = pmtiles::decode(&tile, &["footprints"]) {
                    for l in layers {
                        let conv = |p: (f64, f64)| {
                            let (lng, lat) = pmtiles::tile_to_lng_lat(fz, fx, fy, p.0, p.1, l.extent);
                            let (gx, gz) = lat_lng_to_game(lat, lng);
                            [(gx - origin.0) as f32, (gz - origin.1) as f32]
                        };
                        for f in l.features.iter().filter(|f| f.kind == 3 && f.str("type") == Some("footprint")) {
                            let h = f.get("height").and_then(|v| match v { pmtiles::Val::Num(n) => Some(*n as f32), _ => None }).unwrap_or(6.0);
                            if let Some(ring) = f.parts.first() {
                                let r: Vec<[f32; 2]> = ring.iter().map(|&p| conv(p)).collect();
                                extrude_building(&mut out.buildings, &mut out.building_edges, &r, h, roads.wall, roads.roof, roads.edge, buildings_3d);
                            }
                        }
                    }
                }
            }
        }
    }
    Some(out)
}

impl Default for TileSet {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        TileSet { tx, rx, tiles: HashMap::new(), pending: HashSet::new(), busy: false, file: String::new(), variant: String::new(), light: false, buildings_3d: true, tick: 0, draw: Vec::new() }
    }
}

impl TileSet {
    /// Alle geladenen Kacheln freigeben (z. B. sobald ab Zoom 11,5 die 3D-Szene übernimmt)
    pub fn clear(&mut self) {
        if !self.tiles.is_empty() || !self.pending.is_empty() || !self.draw.is_empty() {
            self.tiles.clear();
            self.pending.clear();
            self.draw.clear();
        }
    }

    /// Werden gerade Kacheln geladen?
    pub fn loading(&self) -> bool {
        self.busy || !self.pending.is_empty()
    }

    /// Die Kacheln, die `update` zuletzt gewählt hat
    pub fn current(&self) -> Vec<&Tile> {
        self.draw.iter().filter_map(|k| self.tiles.get(k)).collect()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update(&mut self, gpu: &Gpu, x: f64, z: f64, r: f64, zoom: f32, file: &str, variant: &str, light: bool, buildings_3d: bool, areas_col: [[f32; 4]; 4], roads: RoadColors) {
        if self.file != file || self.variant != variant || self.light != light || self.buildings_3d != buildings_3d {
            self.tiles.clear();
            self.pending.clear();
            self.file = file.to_string();
            self.variant = variant.to_string();
            self.light = light;
            self.buildings_3d = buildings_3d;
        }
        // Fertige Kacheln hochladen
        while let Ok(list) = self.rx.try_recv() {
            self.busy = false;
            for b in list {
                self.pending.remove(&b.key);
                if b.file != self.file || b.variant != self.variant {
                    continue;
                }
                self.tiles.insert(
                    b.key,
                    Tile {
                        origin: b.origin,
                        areas: gpu.mesh(&b.areas.v, &b.areas.i),
                        prefabs: gpu.mesh(&b.prefabs.v, &b.prefabs.i),
                        roads: gpu.mesh(&b.roads.v, &b.roads.i),
                        ferries: gpu.mesh(&b.ferries.v, &b.ferries.i),
                        buildings: gpu.mesh(&b.buildings.v, &b.buildings.i),
                        building_edges: gpu.lines(&b.building_edges),
                        used: self.tick,
                    },
                );
            }
        }
        self.tick += 1;
        // Kachelstufe wie MapLibre (512er Kacheln: Stufe = Zoom abgerundet), höchstens 13
        let tz = (zoom.floor() as i32).clamp(4, 13) as u8;
        let corners = [(x - r, z - r), (x + r, z - r), (x - r, z + r), (x + r, z + r)];
        let ll: Vec<(f64, f64)> = corners.iter().filter_map(|&(a, b)| game_to_lat_lng(a, b)).collect();
        let mut want: Vec<Key> = Vec::new();
        if !ll.is_empty() {
            let n = (1u64 << tz) as f64;
            let (mut x0, mut x1, mut y0, mut y1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
            for (lat, lng) in ll {
                let (a, b) = (pmtiles::tile_x(lng, tz), pmtiles::tile_y(lat, tz));
                x0 = x0.min(a);
                x1 = x1.max(a);
                y0 = y0.min(b);
                y1 = y1.max(b);
            }
            let cl = |v: f64| v.floor().clamp(0.0, n - 1.0) as u64;
            for tx in cl(x0)..=cl(x1) {
                for ty in cl(y0)..=cl(y1) {
                    want.push((tz, tx, ty));
                }
            }
            // Große Bilder (Routenbild in 4K) brauchen mehr Kacheln: die mittleren zuerst, höchstens 160
            let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
            want.sort_by(|a, b| {
                let d = |k: &Key| (k.1 as f64 + 0.5 - cx).powi(2) + (k.2 as f64 + 0.5 - cy).powi(2);
                d(a).partial_cmp(&d(b)).unwrap_or(std::cmp::Ordering::Equal)
            });
            want.truncate(160);
        }
        let missing: Vec<Key> = want.iter().copied().filter(|k| !self.tiles.contains_key(k) && !self.pending.contains(k)).collect();
        if !missing.is_empty() && !self.busy {
            self.busy = true;
            for k in &missing {
                self.pending.insert(*k);
            }
            let (tx, file, variant) = (self.tx.clone(), self.file.clone(), self.variant.clone());
            let _ = std::thread::Builder::new().name("opc-map-tiles".into()).spawn(move || {
                let built: Vec<Built> = missing.iter().filter_map(|k| build(*k, &file, &variant, areas_col, &roads, buildings_3d)).collect();
                // Kacheln ohne Inhalt (Meer) trotzdem als erledigt melden
                let mut list = built;
                for k in &missing {
                    if !list.iter().any(|b| b.key == *k) {
                        list.push(Built { key: *k, file: file.clone(), variant: variant.clone(), origin: (0.0, 0.0), areas: Geo::default(), prefabs: Geo::default(), roads: Geo::default(), ferries: Geo::default(), buildings: Geo::default(), building_edges: Vec::new() });
                    }
                }
                let _ = tx.send(list);
            });
        }
        // Zu zeichnen: die gewünschten; fehlen welche, die vorhandenen anderer Stufen im Bereich als Ersatz
        let have_all = want.iter().all(|k| self.tiles.contains_key(k));
        let tick = self.tick;
        for k in &want {
            if let Some(t) = self.tiles.get_mut(k) {
                t.used = tick;
            }
        }
        // Speicher: lange nicht gebrauchte Kacheln frühzeitig freigeben
        if self.tiles.len() > 48 {
            self.tiles.retain(|_, t| tick - t.used < 120);
        }
        self.draw = if have_all {
            want
        } else {
            let (lo_x, hi_x, lo_z, hi_z) = (x - r, x + r, z - r, z + r);
            let mut list: Vec<Key> = self
                .tiles
                .iter()
                .filter(|(k, t)| k.0 != tz && t.origin.0 > lo_x - 5000.0 && t.origin.0 < hi_x + 5000.0 && t.origin.1 > lo_z - 5000.0 && t.origin.1 < hi_z + 5000.0)
                .map(|(k, _)| *k)
                .collect();
            // gröbere Stufen zuerst (darunter), die gewünschten zuletzt
            list.sort_by_key(|k| k.0);
            list.extend(want.iter().filter(|k| self.tiles.contains_key(k)));
            list
        };
    }
}

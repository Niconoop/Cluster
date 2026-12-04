//! Der Straßengraph (maps-data/*.json): laden, Knoten-Index, räumlicher Index, Prioritätswarteschlange.
//! Port aus electron/route-service.ts. Unterschied: UIDs sind `u64`, Knoten haben fortlaufende Indizes – der Graph
//! liegt in Arrays statt in String-Maps (Bruchteil des Speichers, A* ohne String-Schlüssel).

use serde::Deserialize;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::log;

pub type Idx = u32;

#[derive(Clone, Copy, Debug)]
pub struct NodeInfo {
    pub uid: u64,
    pub x: f64,
    pub y: f64,
    /// Höhe (Spiel-y), für die 3D-Fahransicht
    pub z: f32,
    /// Steigung in Richtung `rotation` (Höhe je Meter), aus der Drehung des Knotens – für weiche Höhenverläufe
    pub slope: f32,
    pub rotation: f64,
    pub fwd_item: u64,
    pub bwd_item: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct Edge {
    pub to: Idx,
    pub distance: f64,
    pub duration: f64,
    /// Richtung des Zustands nach der Kante (`direction` in den Kartendaten)
    pub forward: bool,
}

#[derive(Default, Debug)]
pub struct Neighbors {
    pub forward: Vec<Edge>,
    pub backward: Vec<Edge>,
}

#[derive(Clone, Copy, Debug)]
pub struct RoadInfo {
    pub start: u64,
    pub end: u64,
    pub lanes_left: u32,
    pub lanes_right: u32,
    pub offset: f64,
    pub lane_offset: f64,
    pub maybe_divided: bool,
    /// Kennung der Fahrbahnart (roadLookToken), für die gemessenen Spurlagen der 3D-Ansicht
    pub look: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PrefabKind {
    Roundabout,
    HighwayExit,
    HighwayEntry,
    Turn,
    Road,
}

impl PrefabKind {
    #[allow(dead_code)]
    pub fn as_str(self) -> &'static str {
        match self {
            PrefabKind::Roundabout => "roundabout",
            PrefabKind::HighwayExit => "highway-exit",
            PrefabKind::HighwayEntry => "highway-entry",
            PrefabKind::Turn => "turn",
            PrefabKind::Road => "road",
        }
    }
}

pub struct PrefabItem {
    pub token: String,
    pub kind: PrefabKind,
    pub origin_node_index: usize,
    pub node_uids: Vec<u64>,
}

#[derive(Clone, Copy, Debug)]
pub struct Pose {
    pub x: f64,
    pub y: f64,
    pub rotation: f64,
}

pub struct DescNode {
    pub input_lanes: Vec<i64>,
    pub output_lanes: Vec<i64>,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub rotation: f64,
}

pub struct NavCurve {
    pub start: Pose,
    pub end: Pose,
    pub next_lines: Vec<i64>,
    /// Höhe und Steigung an Anfang und Ende (im Prefab): [z0, z1, Steigung0, Steigung1]
    pub heights: [f32; 4],
}

/// Steigung (Höhe je Meter) der Vorwärtsrichtung eines Quaternions [w, x, y, z] (vorwärts = −z wie in TruckLib)
pub fn quat_slope(q: &[f64]) -> f32 {
    if q.len() < 4 {
        return 0.0;
    }
    let (w, x, y, z) = (q[0], q[1], q[2], q[3]);
    let vx = -2.0 * w * y - 2.0 * x * z;
    let vy = 2.0 * w * x - 2.0 * y * z;
    let vz = -1.0 + 2.0 * x * x + 2.0 * y * y;
    let h = vx.hypot(vz);
    if h < 1e-6 { 0.0 } else { (vy / h).clamp(-1.0, 1.0) as f32 }
}

#[derive(Default)]
pub struct PrefabDesc {
    pub nodes: Vec<DescNode>,
    pub nav_curves: Vec<NavCurve>,
    /// Flächen aus den mapPoints (Firmenhof, Parkplatz, Tankstelle …) im Prefab-Raum: [x, y, Höhe]
    pub polys: Vec<MapPoly>,
    /// Straßenstücke aus den mapPoints (Fahrbahnfläche der Kreuzung wie auf der Karte), im Prefab-Raum
    pub map_roads: Vec<MapRoad>,
}

/// Kartenfläche: 0 Straße, 1 hell, 2 dunkel, 3 grün (Spielfarben der Karte); `z` = Zeichenreihenfolge
pub struct MapPoly {
    pub color: u8,
    pub z: u8,
    pub pts: Vec<[f64; 3]>,
}

/// Straßenstück der Karte im Prefab: von a nach b, halbe Breite in Metern
pub struct MapRoad {
    pub a: [f64; 3],
    pub b: [f64; 3],
    pub half: f64,
}

/// Kartenfläche (mapArea-Item) der Welt: Punkte [x, z, Höhe]
pub struct SceneArea {
    pub uid: u64,
    pub color: u8,
    pub z: u8,
    pub pts: Vec<[f64; 3]>,
    pub min: [f64; 2],
    pub max: [f64; 2],
}

/// Alle Kartenflächen mit Rasterindex (500-m-Zellen)
#[derive(Default)]
pub struct SceneAreas {
    pub areas: Vec<SceneArea>,
    cells: HashMap<(i64, i64), Vec<u32>>,
}

const AREA_CELL: f64 = 500.0;

impl SceneAreas {
    pub fn from_vec(areas: Vec<SceneArea>) -> Self {
        let mut cells: HashMap<(i64, i64), Vec<u32>> = HashMap::new();
        for (i, a) in areas.iter().enumerate() {
            let (x0, y0) = ((a.min[0] / AREA_CELL).floor() as i64, (a.min[1] / AREA_CELL).floor() as i64);
            let (x1, y1) = ((a.max[0] / AREA_CELL).floor() as i64, (a.max[1] / AREA_CELL).floor() as i64);
            for cx in x0..=x1 {
                for cy in y0..=y1 {
                    cells.entry((cx, cy)).or_default().push(i as u32);
                }
            }
        }
        SceneAreas { areas, cells }
    }

    /// Flächen, deren Umriss-Rechteck den Kreis um (x, y) berührt
    pub fn near(&self, x: f64, y: f64, radius: f64) -> Vec<&SceneArea> {
        let (x0, y0) = (((x - radius) / AREA_CELL).floor() as i64, ((y - radius) / AREA_CELL).floor() as i64);
        let (x1, y1) = (((x + radius) / AREA_CELL).floor() as i64, ((y + radius) / AREA_CELL).floor() as i64);
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for cx in x0..=x1 {
            for cy in y0..=y1 {
                for &i in self.cells.get(&(cx, cy)).into_iter().flatten() {
                    if !seen.insert(i) {
                        continue;
                    }
                    let a = &self.areas[i as usize];
                    let dx = (a.min[0] - x).max(x - a.max[0]).max(0.0);
                    let dy = (a.min[1] - y).max(y - a.max[1]).max(0.0);
                    if dx * dx + dy * dy <= radius * radius {
                        out.push(a);
                    }
                }
            }
        }
        out
    }
}

/// Flächen im Format von europe-sceneAreas.json / `mapAreas` der Overlays: { u, c, o?, p: [[x, z, Höhe], …] }
fn parse_scene_areas(v: &[serde_json::Value]) -> Vec<SceneArea> {
    let mut out = Vec::with_capacity(v.len());
    for a in v {
        let uid = a.get("u").and_then(|u| u.as_str()).and_then(|s| u64::from_str_radix(s.trim_start_matches("0x"), 16).ok()).unwrap_or(0);
        let color = a.get("c").and_then(|c| c.as_u64()).unwrap_or(0).min(8) as u8;
        let z = if a.get("o").is_some_and(truthy_value) { 1 } else { 0 };
        let pts: Vec<[f64; 3]> = a
            .get("p")
            .and_then(|p| p.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|q| {
                        let q = q.as_array()?;
                        Some([q.first()?.as_f64()?, q.get(1)?.as_f64()?, q.get(2).and_then(|h| h.as_f64()).unwrap_or(0.0)])
                    })
                    .collect()
            })
            .unwrap_or_default();
        if pts.len() < 3 {
            continue;
        }
        let mut min = [f64::MAX; 2];
        let mut max = [f64::MIN; 2];
        for p in &pts {
            min = [min[0].min(p[0]), min[1].min(p[1])];
            max = [max[0].max(p[0]), max[1].max(p[1])];
        }
        out.push(SceneArea { uid, color, z, pts, min, max });
    }
    out
}

/// Kartenflächen der Grundkarte (europe-sceneAreas.json[.gz], tools/variants/build-scene-areas.mts)
pub fn load_scene_areas(dir: &Path, map: &str) -> Result<SceneAreas, String> {
    let bytes = read_map_bytes(&dir.join(format!("{map}-sceneAreas.json")))?;
    let raw: Vec<serde_json::Value> = parse(&bytes, "sceneAreas")?;
    Ok(SceneAreas::from_vec(parse_scene_areas(&raw)))
}

/// Gebäude der 3D-Fahransicht: Grundriss (4 Ecken x, z), Grundhöhe, Höhe – mit Rasterindex (250-m-Zellen)
#[derive(Default)]
pub struct SceneBuildings {
    pub b: Vec<[f32; 10]>,
    cells: HashMap<(i32, i32), Vec<u32>>,
}

const BUILDING_CELL: f32 = 250.0;

#[derive(Deserialize)]
struct RawBuildings {
    #[serde(default)]
    b: Vec<f32>,
    #[serde(default)]
    removed: Vec<f32>,
}

impl SceneBuildings {
    fn center(v: &[f32; 10]) -> (f32, f32) {
        ((v[0] + v[2] + v[4] + v[6]) / 4.0, (v[1] + v[3] + v[5] + v[7]) / 4.0)
    }

    fn index(b: Vec<[f32; 10]>) -> Self {
        let mut cells: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
        for (i, v) in b.iter().enumerate() {
            let (cx, cz) = Self::center(v);
            cells.entry(((cx / BUILDING_CELL).floor() as i32, (cz / BUILDING_CELL).floor() as i32)).or_default().push(i as u32);
        }
        SceneBuildings { b, cells }
    }

    /// Gebäude, deren Mitte im Kreis um (x, z) liegt
    pub fn near(&self, x: f64, z: f64, radius: f64) -> impl Iterator<Item = &[f32; 10]> {
        let (x, z, r) = (x as f32, z as f32, radius as f32);
        let (x0, z0) = (((x - r) / BUILDING_CELL).floor() as i32, ((z - r) / BUILDING_CELL).floor() as i32);
        let (x1, z1) = (((x + r) / BUILDING_CELL).floor() as i32, ((z + r) / BUILDING_CELL).floor() as i32);
        (x0..=x1)
            .flat_map(move |cx| (z0..=z1).map(move |cz| (cx, cz)))
            .filter_map(|k| self.cells.get(&k))
            .flatten()
            .map(|&i| &self.b[i as usize])
            .filter(move |v| {
                let (cx, cz) = Self::center(v);
                (cx - x).powi(2) + (cz - z).powi(2) <= r * r
            })
    }
}

/// Gebäude der Grundkarte laden, optional mit den Unterschieden einer Karten-Variante (Datei `variant_file`)
pub fn load_scene_buildings(dir: &Path, variant_file: Option<&str>) -> Result<SceneBuildings, String> {
    let chunks = |v: &[f32]| v.chunks_exact(10).map(|c| <[f32; 10]>::try_from(c).unwrap()).collect::<Vec<_>>();
    let base: RawBuildings = parse(&read_map_bytes(&dir.join("europe-sceneBuildings.json"))?, "sceneBuildings")?;
    let mut b = chunks(&base.b);
    if let Some(f) = variant_file {
        match read_map_bytes(&dir.join(f)).and_then(|bytes| parse::<RawBuildings>(&bytes, f)) {
            Ok(v) => {
                let key = |x: f32, z: f32| ((x * 10.0).round() as i64, (z * 10.0).round() as i64);
                let removed: HashSet<(i64, i64)> = v.removed.chunks_exact(2).map(|c| key(c[0], c[1])).collect();
                if !removed.is_empty() {
                    b.retain(|g| {
                        let (cx, cz) = SceneBuildings::center(g);
                        // Mitte im Generator auf 0,1 m gerundet: Nachbarwerte mitprüfen
                        let (kx, kz) = key(cx, cz);
                        !(-1..=1).any(|dx| (-1..=1).any(|dz| removed.contains(&(kx + dx, kz + dz))))
                    });
                }
                b.extend(chunks(&v.b));
            }
            Err(e) => log!("[3D] Gebäude der Variante {f} nicht verfügbar: {e}"),
        }
    }
    Ok(SceneBuildings::index(b))
}

/// Ein Eintrag im räumlichen Index (eigene Lage – bei doppelten UIDs kann sie von nodeLUT abweichen)
#[derive(Clone, Copy, Debug)]
pub struct SectorNode {
    pub idx: Idx,
    pub x: f64,
    pub y: f64,
    pub rotation: f64,
}

const SECTOR_SIZE: f64 = 2000.0;

pub struct Graph {
    uids: Vec<u64>,
    index: HashMap<u64, Idx>,
    /// nodeLUT: Lage, Drehung, Objekte davor/danach (letzter Eintrag gewinnt, wie Map.set)
    pub nodes: Vec<Option<NodeInfo>>,
    /// Kanten je Knoten; None = Knoten nicht im Routing-Graphen
    pub adj: Vec<Option<Neighbors>>,
    pub roads: HashMap<u64, RoadInfo>,
    pub prefabs: HashMap<u64, PrefabItem>,
    pub descs: HashMap<String, PrefabDesc>,
    /// Knoten-UID → Prefab-UID (nodePrefabMap)
    pub node_prefab: HashMap<u64, u64>,
    sectors: HashMap<(i64, i64), Vec<SectorNode>>,
    /// UIDs, die kein schlichtes Hex sind (Ausgabe wie gelesen)
    odd_uids: HashMap<u64, String>,
    pub(super) reached: OnceLock<Vec<bool>>,
    /// Gemessene Spurlagen je Fahrbahnart: (von, bis, Spuren) je Fahrbahnseite, rechts positiv (geometry.rs)
    pub(super) lane_profiles: OnceLock<HashMap<u32, Vec<(f64, f64, u32)>>>,
    /// Fahrbahnarten aus roadLooks.json (für 3D-Overlays wie Truckline HQ, TruckersMP HQ, ProMods)
    pub look_specs: HashMap<String, (u32, u32, f64, f64)>,
    /// Token → numerische look-ID (damit Overlay-Straßen die gemessenen lane_profiles des Basisgraphen nutzen)
    pub look_ids: HashMap<String, u32>,
}

/// Kompaktes 3D-Szenen-Overlay für Karten-Varianten (Truckline HQ, TruckersMP HQ, ProMods)
pub struct SceneOverlay {
    pub nodes: HashMap<u64, NodeInfo>,
    sectors: HashMap<(i64, i64), Vec<u64>>,
    pub roads: HashMap<u64, RoadInfo>,
    pub prefabs: HashMap<u64, PrefabItem>,
    pub descs: HashMap<String, PrefabDesc>,
    pub removed_roads: HashSet<u64>,
    pub removed_prefabs: HashSet<u64>,
    /// Ganze ETS2-Sektoren (4000×4000 m), die vom Overlay ersetzt werden (z. B. ProMods)
    pub replaced_sectors: HashSet<(i32, i32)>,
    /// Eigene Kartenflächen (Parkplätze, Höfe) und ausgeblendete der Grundkarte
    pub areas: SceneAreas,
    pub removed_areas: HashSet<u64>,
}

impl SceneOverlay {
    pub fn node_by_uid(&self, uid: u64) -> Option<&NodeInfo> {
        self.nodes.get(&uid)
    }

    pub fn replaces_coord(&self, x: f64, y: f64) -> bool {
        if self.replaced_sectors.is_empty() {
            return false;
        }
        let sx = (x / 4000.0).floor() as i32;
        let sy = (y / 4000.0).floor() as i32;
        self.replaced_sectors.contains(&(sx, sy))
    }

    pub fn within_radius(&self, x: f64, y: f64, max_dist: f64) -> Vec<&NodeInfo> {
        let (cx, cy) = Graph::key(x, y);
        let r = (max_dist / SECTOR_SIZE).ceil() as i64;
        let max_sq = max_dist * max_dist;
        let mut out = Vec::new();
        for dx in -r..=r {
            for dy in -r..=r {
                if let Some(uids) = self.sectors.get(&(cx + dx, cy + dy)) {
                    for &uid in uids {
                        if let Some(n) = self.nodes.get(&uid) {
                            if (n.x - x) * (n.x - x) + (n.y - y) * (n.y - y) <= max_sq {
                                out.push(n);
                            }
                        }
                    }
                }
            }
        }
        out
    }
}

impl Graph {
    pub fn len(&self) -> usize {
        self.uids.len()
    }

    pub fn idx_of(&self, uid: u64) -> Option<Idx> {
        self.index.get(&uid).copied()
    }

    pub fn uid(&self, idx: Idx) -> u64 {
        self.uids[idx as usize]
    }

    pub fn uid_str(&self, uid: u64) -> String {
        self.odd_uids.get(&uid).cloned().unwrap_or_else(|| format!("{uid:x}"))
    }

    pub fn node(&self, idx: Idx) -> Option<&NodeInfo> {
        self.nodes.get(idx as usize).and_then(Option::as_ref)
    }

    pub fn node_by_uid(&self, uid: u64) -> Option<&NodeInfo> {
        self.idx_of(uid).and_then(|i| self.node(i))
    }

    pub fn neighbors(&self, idx: Idx) -> Option<&Neighbors> {
        self.adj.get(idx as usize).and_then(Option::as_ref)
    }

    pub fn in_graph(&self, idx: Idx) -> bool {
        self.neighbors(idx).is_some()
    }

    pub fn prefab_of_node(&self, uid: u64) -> Option<(u64, &PrefabItem)> {
        let pf = *self.node_prefab.get(&uid)?;
        self.prefabs.get(&pf).map(|p| (pf, p))
    }

    // ── räumlicher Index (SpatialIndex in route-service.ts) ──

    fn key(x: f64, y: f64) -> (i64, i64) {
        ((x / SECTOR_SIZE).floor() as i64, (y / SECTOR_SIZE).floor() as i64)
    }

    fn around(&self, x: f64, y: f64, max_dist: f64) -> impl Iterator<Item = &SectorNode> {
        let (cx, cy) = Self::key(x, y);
        let r = (max_dist / SECTOR_SIZE).ceil() as i64;
        (-r..=r)
            .flat_map(move |dx| (-r..=r).map(move |dy| (cx + dx, cy + dy)))
            .filter_map(|k| self.sectors.get(&k))
            .flatten()
    }

    pub fn within_radius(&self, x: f64, y: f64, max_dist: f64) -> Vec<SectorNode> {
        let max_sq = max_dist * max_dist;
        self.around(x, y, max_dist)
            .filter(|n| (n.x - x) * (n.x - x) + (n.y - y) * (n.y - y) <= max_sq)
            .copied()
            .collect()
    }

    pub fn nearest(&self, x: f64, y: f64, max_dist: f64) -> Option<SectorNode> {
        let mut best = None;
        let mut best_d = max_dist * max_dist;
        for n in self.around(x, y, max_dist) {
            let d = (n.x - x) * (n.x - x) + (n.y - y) * (n.y - y);
            if d < best_d {
                best_d = d;
                best = Some(*n);
            }
        }
        best
    }

    /// Nächster Knoten im Graphen; Knoten in Prefabs (Kreuzungen) zählen 40 m weiter weg
    pub fn nearest_in_graph(&self, x: f64, y: f64, max_dist: f64, allowed: Option<&[bool]>) -> Option<SectorNode> {
        let mut best = None;
        let mut best_d = max_dist * max_dist;
        for n in self.around(x, y, max_dist) {
            if !self.in_graph(n.idx) || allowed.is_some_and(|a| !a[n.idx as usize]) {
                continue;
            }
            let mut d = (n.x - x) * (n.x - x) + (n.y - y) * (n.y - y);
            if self.node_prefab.contains_key(&self.uid(n.idx)) {
                d += 40.0 * 40.0;
            }
            if d < best_d {
                best_d = d;
                best = Some(*n);
            }
        }
        best
    }

    /// Nächster Knoten in Fahrtrichtung (Gegenfahrbahn stark bestraft)
    pub fn nearest_with_heading(&self, x: f64, y: f64, heading: f64, max_dist: f64) -> Option<SectorNode> {
        let mut seen = std::collections::HashSet::new();
        let mut candidates: Vec<(SectorNode, f64)> = Vec::new();
        for n in self.around(x, y, max_dist) {
            if !seen.insert(n.idx) || !self.in_graph(n.idx) {
                continue;
            }
            let d = ((n.x - x).powi(2) + (n.y - y).powi(2)).sqrt();
            if d <= max_dist {
                candidates.push((*n, d));
            }
        }
        match candidates.len() {
            0 => return None,
            1 => return Some(candidates[0].0),
            _ => {}
        }
        candidates.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
        let truck = scs_heading_to_cartesian_angle(heading);
        let mut best = None;
        let mut best_score = f64::INFINITY;
        for (n, dist) in candidates.iter().take(10) {
            let delta = angle_delta(n.rotation - truck);
            let alignment = if delta > std::f64::consts::FRAC_PI_2 { 10000.0 + delta * 3000.0 } else { delta * 600.0 };
            let prefab = if self.node_prefab.contains_key(&self.uid(n.idx)) { 50.0 } else { 0.0 };
            let score = dist + alignment + prefab;
            if score < best_score {
                best_score = score;
                best = Some(*n);
            }
        }
        best.or(Some(candidates[0].0))
    }
}

/// |((a % 2π) + 3π) % 2π − π| wie in route-service.ts (JS-% behält das Vorzeichen)
pub fn angle_delta(a: f64) -> f64 {
    use std::f64::consts::PI;
    (((a % (PI * 2.0)) + PI * 3.0) % (PI * 2.0) - PI).abs()
}

/// SCS-Telemetrie-Kurs (0..1, 0 = Norden) → Winkel in der Kartenebene (−π..π)
pub fn scs_heading_to_cartesian_angle(h: f64) -> f64 {
    use std::f64::consts::PI;
    if h.is_nan() {
        return 0.0;
    }
    if h.abs() <= 1.0 {
        let norm = ((h % 1.0) + 1.0) % 1.0;
        let theta = (0.5 - norm) * PI * 2.0 + PI / 2.0;
        return ((theta % (PI * 2.0)) + PI * 3.0) % (PI * 2.0) - PI;
    }
    ((h % (PI * 2.0)) + PI * 3.0) % (PI * 2.0) - PI
}

// ── Binärer Heap wie in route-service.ts ─────────────────────────────────────────────────────────────────────────
// Bewusst dieselbe Implementierung: der Vergleich liest die Prioritäten zum Zeitpunkt des Vergleichs (die JS-Fassung
// fragt fScore live ab). Nur so kommen bei Gleichständen dieselben Routen heraus.

pub struct JsHeap<T: Copy> {
    data: Vec<T>,
}

impl<T: Copy> JsHeap<T> {
    pub fn new() -> Self {
        JsHeap { data: Vec::new() }
    }
    pub fn len(&self) -> usize {
        self.data.len()
    }
    pub fn push(&mut self, v: T, less: &impl Fn(T, T) -> bool) {
        self.data.push(v);
        let mut idx = self.data.len() - 1;
        while idx > 0 {
            let parent = (idx - 1) >> 1;
            if less(self.data[idx], self.data[parent]) {
                self.data.swap(idx, parent);
                idx = parent;
            } else {
                break;
            }
        }
    }
    pub fn pop(&mut self, less: &impl Fn(T, T) -> bool) -> Option<T> {
        if self.data.is_empty() {
            return None;
        }
        let top = self.data[0];
        let last = self.data.pop().unwrap();
        if !self.data.is_empty() {
            self.data[0] = last;
            let len = self.data.len();
            let mut idx = 0;
            loop {
                let mut smallest = idx;
                let (l, r) = (idx * 2 + 1, idx * 2 + 2);
                if l < len && less(self.data[l], self.data[smallest]) {
                    smallest = l;
                }
                if r < len && less(self.data[r], self.data[smallest]) {
                    smallest = r;
                }
                if smallest == idx {
                    break;
                }
                self.data.swap(idx, smallest);
                idx = smallest;
            }
        }
        Some(top)
    }
}

// ── Laden ────────────────────────────────────────────────────────────────────────────────────────────────────────

/// Kartendatei roh oder als `.gz` (installierte App: gepackt)
pub fn map_file(file: &Path) -> Option<PathBuf> {
    if file.exists() {
        return Some(file.to_path_buf());
    }
    let gz = PathBuf::from(format!("{}.gz", file.display()));
    gz.exists().then_some(gz)
}

pub fn read_map_bytes(file: &Path) -> Result<Vec<u8>, String> {
    let found = map_file(file).ok_or_else(|| format!("nicht gefunden: {}", file.display()))?;
    let raw = std::fs::read(&found).map_err(|e| e.to_string())?;
    if found.extension().is_some_and(|e| e == "gz") {
        let mut out = Vec::with_capacity(raw.len() * 6);
        flate2::read::GzDecoder::new(&raw[..]).read_to_end(&mut out).map_err(|e| e.to_string())?;
        Ok(out)
    } else {
        Ok(raw)
    }
}

/// UID aus den Kartendaten: Text (Hex) oder Zahl. Eigener Visitor statt `untagged` – bei Millionen Feldern schneller.
enum RawUid<'a> {
    Str(Cow<'a, str>),
    Num(f64),
}

impl RawUid<'_> {
    /// JS-Wahrheitswert (pf.uid && …): leerer Text und 0 sind falsch, "0" ist wahr
    fn truthy(&self) -> bool {
        match self {
            RawUid::Str(s) => !s.is_empty(),
            RawUid::Num(n) => *n != 0.0 && !n.is_nan(),
        }
    }
}

impl<'de: 'a, 'a> Deserialize<'de> for RawUid<'a> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = RawUid<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("UID (Text oder Zahl)")
            }
            fn visit_borrowed_str<E>(self, v: &'de str) -> Result<Self::Value, E> {
                Ok(RawUid::Str(Cow::Borrowed(v)))
            }
            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(RawUid::Str(Cow::Owned(v.to_string())))
            }
            fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
                Ok(RawUid::Str(Cow::Owned(v)))
            }
            fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
                Ok(RawUid::Num(v as f64))
            }
            fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
                Ok(RawUid::Num(v as f64))
            }
            fn visit_f64<E>(self, v: f64) -> Result<Self::Value, E> {
                Ok(RawUid::Num(v))
            }
        }
        d.deserialize_any(V)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawNode<'a> {
    #[serde(borrow)]
    uid: Option<RawUid<'a>>,
    #[serde(default)]
    x: f64,
    #[serde(default)]
    y: f64,
    #[serde(default)]
    z: f64,
    #[serde(default)]
    rotation: Option<serde_json::Value>,
    #[serde(default)]
    rotation_quat: Option<Vec<f64>>,
    #[serde(borrow, default)]
    forward_item_uid: Option<RawUid<'a>>,
    #[serde(borrow, default)]
    backward_item_uid: Option<RawUid<'a>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawEdge<'a> {
    #[serde(borrow)]
    node_uid: RawUid<'a>,
    #[serde(default)]
    distance: f64,
    #[serde(default)]
    duration: f64,
    #[serde(borrow, default)]
    direction: Option<Cow<'a, str>>,
}

#[derive(Deserialize, Default)]
struct RawNeighbors<'a> {
    #[serde(borrow, default)]
    forward: Vec<RawEdge<'a>>,
    #[serde(borrow, default)]
    backward: Vec<RawEdge<'a>>,
}

#[derive(Deserialize)]
struct RawGraph<'a> {
    #[serde(borrow, default)]
    graph: Vec<(RawUid<'a>, RawNeighbors<'a>)>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawRoad<'a> {
    #[serde(borrow)]
    uid: Option<RawUid<'a>>,
    #[serde(default)]
    road_look_token: Option<serde_json::Value>,
    #[serde(borrow)]
    start_node_uid: Option<RawUid<'a>>,
    #[serde(borrow)]
    end_node_uid: Option<RawUid<'a>>,
    #[serde(default)]
    maybe_divided: Option<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawLook {
    #[serde(default)]
    token: Option<serde_json::Value>,
    #[serde(default)]
    lanes_left: Option<serde_json::Value>,
    #[serde(default)]
    lanes_right: Option<serde_json::Value>,
    #[serde(default)]
    offset: Option<serde_json::Value>,
    #[serde(default)]
    lane_offset: Option<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawPrefab<'a> {
    #[serde(borrow)]
    uid: Option<RawUid<'a>>,
    #[serde(default)]
    token: Option<serde_json::Value>,
    #[serde(borrow, default)]
    node_uids: Option<Vec<RawUid<'a>>>,
    #[serde(default)]
    origin_node_index: Option<serde_json::Value>,
}

/// `String(v)` aus JavaScript für Tokens (Zahl oder Text)
fn js_string(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Null => None,
        other => Some(other.to_string()),
    }
}

/// `Number(v) || 0`
fn js_number(v: &Option<serde_json::Value>) -> f64 {
    match v {
        Some(serde_json::Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(serde_json::Value::String(s)) => s.trim().parse().unwrap_or(0.0),
        Some(serde_json::Value::Bool(b)) => *b as u8 as f64,
        _ => 0.0,
    }
}

fn truthy(v: &Option<serde_json::Value>) -> bool {
    match v {
        None | Some(serde_json::Value::Null) => false,
        Some(serde_json::Value::Bool(b)) => *b,
        Some(serde_json::Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0),
        Some(serde_json::Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

struct Builder {
    g: Graph,
    next_odd: u64,
    odd_by_str: HashMap<String, u64>,
}

impl Builder {
    /// normalizeUid: Text bleibt (hier als u64, wenn es schlichtes Hex ist), Zahl → Hex
    fn uid(&mut self, raw: &RawUid) -> u64 {
        match raw {
            RawUid::Num(n) => *n as u64,
            RawUid::Str(s) => {
                if let Ok(v) = u64::from_str_radix(s, 16) {
                    if format!("{v:x}") == *s {
                        return v;
                    }
                }
                if let Some(&v) = self.odd_by_str.get(s.as_ref()) {
                    return v;
                }
                // Eigene Nummern weit oben für UIDs, die kein schlichtes Hex sind
                self.next_odd -= 1;
                let v = self.next_odd;
                self.odd_by_str.insert(s.to_string(), v);
                self.g.odd_uids.insert(v, s.to_string());
                v
            }
        }
    }

    fn opt_uid(&mut self, raw: &Option<RawUid>) -> u64 {
        raw.as_ref().map(|r| self.uid(r)).unwrap_or(0)
    }

    fn intern(&mut self, uid: u64) -> Idx {
        if let Some(&i) = self.g.index.get(&uid) {
            return i;
        }
        let i = self.g.uids.len() as Idx;
        self.g.uids.push(uid);
        self.g.index.insert(uid, i);
        self.g.nodes.push(None);
        self.g.adj.push(None);
        i
    }

    fn add_nodes(&mut self, raw: Vec<RawNode>, only_new: bool) -> usize {
        let mut added = 0;
        for n in raw {
            let uid = self.opt_uid(&n.uid);
            if only_new && self.g.index.get(&uid).is_some_and(|&i| self.g.nodes[i as usize].is_some()) {
                continue;
            }
            let info = NodeInfo {
                uid,
                x: n.x,
                y: n.y,
                z: n.z as f32,
                slope: n.rotation_quat.as_deref().map(quat_slope).unwrap_or(0.0),
                rotation: n.rotation.and_then(|v| v.as_f64()).unwrap_or(0.0),
                fwd_item: self.opt_uid(&n.forward_item_uid),
                bwd_item: self.opt_uid(&n.backward_item_uid),
            };
            let idx = self.intern(uid);
            self.g.sectors.entry(Graph::key(info.x, info.y)).or_default().push(SectorNode {
                idx,
                x: info.x,
                y: info.y,
                rotation: info.rotation,
            });
            self.g.nodes[idx as usize] = Some(info);
            added += 1;
        }
        added
    }

    fn edge(&mut self, e: &RawEdge, default_forward: bool) -> Edge {
        let to_uid = self.uid(&e.node_uid);
        Edge {
            to: self.intern(to_uid),
            distance: e.distance,
            duration: e.duration,
            forward: match e.direction.as_deref() {
                Some("forward") => true,
                Some("backward") => false,
                // Hauptgraph: fehlende Richtung zählt in der JS-Fassung als „nicht forward“
                _ => default_forward,
            },
        }
    }
}

fn classify_prefab_path(p: &str) -> PrefabKind {
    let p = p.to_lowercase();
    let any = |xs: &[&str]| xs.iter().any(|x| p.contains(x));
    if p.contains("roundabout") {
        PrefabKind::Roundabout
    } else if any(&["highway_exit", "hw_exit", "exit", "offramp", "fork"]) {
        PrefabKind::HighwayExit
    } else if any(&["ramp", "onramp", "entry", "join", "merge"]) {
        PrefabKind::HighwayEntry
    } else if any(&["junction", "crossroad", "t_junc", "x_junc", "y_junc", "/cross_", "_cross_", "intersection"]) {
        PrefabKind::Turn
    } else {
        PrefabKind::Road
    }
}

fn parse<'a, T: Deserialize<'a>>(bytes: &'a [u8], what: &str) -> Result<T, String> {
    serde_json::from_slice(bytes).map_err(|e| format!("{what}: {e}"))
}

/// Lädt den Graphen einer Karte (`europe`) aus `dir`. Fehlen Graph oder Knoten, ist das ein Fehler;
/// fehlende Zusatzdateien (Straßen, Prefabs, Truckline) nur eine Meldung im Log.
pub fn load(dir: &Path, map: &str) -> Result<Graph, String> {
    let started = std::time::Instant::now();
    let graph_path = dir.join(format!("{map}-graph.json"));
    let nodes_path = dir.join(format!("{map}-nodes.json"));
    if map_file(&graph_path).is_none() {
        return Err(format!("Graph file not found: {}", graph_path.display()));
    }
    if map_file(&nodes_path).is_none() {
        return Err(format!("Nodes file not found: {}", nodes_path.display()));
    }
    let mut b = Builder {
        g: Graph {
            uids: Vec::new(),
            index: HashMap::new(),
            nodes: Vec::new(),
            adj: Vec::new(),
            roads: HashMap::new(),
            prefabs: HashMap::new(),
            descs: HashMap::new(),
            node_prefab: HashMap::new(),
            sectors: HashMap::new(),
            odd_uids: HashMap::new(),
            reached: OnceLock::new(),
            lane_profiles: OnceLock::new(),
            look_specs: HashMap::new(),
            look_ids: HashMap::new(),
        },
        next_odd: u64::MAX,
        odd_by_str: HashMap::new(),
    };

    {
        let bytes = read_map_bytes(&graph_path)?;
        let raw: RawGraph = parse(&bytes, "graph")?;
        b.g.uids.reserve(raw.graph.len() * 2);
        for (nid, nb) in &raw.graph {
            let uid = b.uid(nid);
            let idx = b.intern(uid);
            let n = Neighbors {
                forward: nb.forward.iter().map(|e| b.edge(e, false)).collect(),
                backward: nb.backward.iter().map(|e| b.edge(e, false)).collect(),
            };
            b.g.adj[idx as usize] = Some(n);
        }
    }
    {
        let bytes = read_map_bytes(&nodes_path)?;
        let raw: Vec<RawNode> = parse(&bytes, "nodes")?;
        b.add_nodes(raw, false);
    }

    // Truckline HQ: eigene Knoten und Kanten, an den Übergängen in beide Richtungen verbunden
    if let Ok(bytes) = read_map_bytes(&dir.join("truckline-nodes.json")) {
        match parse::<Vec<RawNode>>(&bytes, "truckline-nodes") {
            Ok(raw) => log!("[Routen] {} Truckline-HQ-Knoten geladen", b.add_nodes(raw, true)),
            Err(e) => log!("[Routen] truckline-nodes.json: {e}"),
        }
    }
    if let Ok(bytes) = read_map_bytes(&dir.join("truckline-graph.json")) {
        match parse::<Vec<(RawUid, RawNeighbors)>>(&bytes, "truckline-graph") {
            Ok(raw) => {
                let base: Vec<bool> = b.g.adj.iter().map(Option::is_some).collect();
                let mut added = 0;
                for (nid, nb) in &raw {
                    let uid = b.uid(nid);
                    let idx = b.intern(uid);
                    if b.g.adj[idx as usize].is_none() {
                        b.g.adj[idx as usize] = Some(Neighbors::default());
                    }
                    for (side_fwd, list) in [(true, &nb.forward), (false, &nb.backward)] {
                        for e in list {
                            let edge = b.edge(e, side_fwd);
                            let own = b.g.adj[idx as usize].as_mut().unwrap();
                            let target = if side_fwd { &mut own.forward } else { &mut own.backward };
                            if !target.iter().any(|x| x.to == edge.to) {
                                target.push(edge);
                                added += 1;
                            }
                        }
                    }
                }
                added += bridge_overlay(&mut b, &base, &raw);
                log!("[Routen] Truckline HQ: {} Knoten, {added} Kanten eingebunden", raw.len());
            }
            Err(e) => log!("[Routen] truckline-graph.json: {e}"),
        }
    }

    // Straßen + Fahrbahnen (roadLooks)
    let mut looks: HashMap<String, (u32, u32, f64, f64)> = HashMap::new();
    let mut look_ids: HashMap<String, u32> = HashMap::new();
    let looks_path = [format!("{map}-roadLooks.json"), format!("{map}-road-looks.json")]
        .into_iter()
        .map(|f| dir.join(f))
        .find(|p| map_file(p).is_some());
    if let Some(p) = looks_path {
        if let Ok(raw) = read_map_bytes(&p).and_then(|bytes| parse::<Vec<RawLook>>(&bytes, "roadLooks")) {
            for l in raw {
                let Some(token) = l.token.as_ref().and_then(js_string) else { continue };
                let count = |v: &Option<serde_json::Value>| v.as_ref().and_then(|v| v.as_array()).map_or(0, |a| a.len() as u32);
                let num = |v: &Option<serde_json::Value>| v.as_ref().and_then(|v| v.as_f64()).unwrap_or(0.0);
                looks.insert(token, (count(&l.lanes_left), count(&l.lanes_right), num(&l.offset), num(&l.lane_offset)));
            }
        }
    }
    match read_map_bytes(&dir.join(format!("{map}-roads.json"))).and_then(|bytes| {
        let raw: Vec<RawRoad> = parse(&bytes, "roads")?;
        for r in raw {
            let uid = b.opt_uid(&r.uid);
            let token = r.road_look_token.as_ref().and_then(js_string);
            let look = token.as_ref().and_then(|t| looks.get(t).copied());
            let next_id = look_ids.len() as u32 + 1;
            let look_id = token.map_or(0, |t| *look_ids.entry(t).or_insert(next_id));
            let (start, end) = (b.opt_uid(&r.start_node_uid), b.opt_uid(&r.end_node_uid));
            b.g.roads.insert(uid, RoadInfo {
                start,
                end,
                lanes_left: look.map_or(1, |l| l.0),
                lanes_right: look.map_or(1, |l| l.1),
                offset: look.map_or(0.0, |l| l.2),
                lane_offset: look.map_or(0.0, |l| l.3),
                maybe_divided: truthy(&r.maybe_divided),
                look: look_id,
            });
        }
        Ok(())
    }) {
        Ok(()) => {}
        Err(e) => log!("[Routen] Straßen nicht geladen: {e}"),
    }

    // Prefab-Beschreibungen (navCurves) und Prefabs
    let mut desc_paths: HashMap<String, String> = HashMap::new();
    let desc_path = [format!("{map}-prefabDescriptions.json"), format!("{map}-prefab-descriptions.json")]
        .into_iter()
        .map(|f| dir.join(f))
        .find(|p| map_file(p).is_some());
    if let Some(p) = desc_path {
        match read_map_bytes(&p).and_then(|bytes| parse::<Vec<serde_json::Value>>(&bytes, "prefabDescriptions")) {
            Ok(raw) => {
                for d in raw {
                    let Some((token, path, desc)) = parse_prefab_desc_value(&d) else { continue };
                    if d.get("path").is_some_and(truthy_value) {
                        desc_paths.insert(token.clone(), path);
                    }
                    b.g.descs.insert(token, desc);
                }
            }
            Err(e) => log!("[Routen] Prefab-Beschreibungen nicht geladen: {e}"),
        }
    }
    match read_map_bytes(&dir.join(format!("{map}-prefabs.json"))).and_then(|bytes| {
        let raw: Vec<RawPrefab> = parse(&bytes, "prefabs")?;
        for pf in raw {
            let (Some(uid_raw), Some(token), Some(node_uids)) = (&pf.uid, pf.token.as_ref().and_then(js_string), &pf.node_uids) else {
                continue;
            };
            if token.is_empty() || !uid_raw.truthy() {
                continue;
            }
            let uid = b.uid(uid_raw);
            let node_uids: Vec<u64> = node_uids.iter().map(|u| b.uid(u)).collect();
            let path = desc_paths.get(&token).cloned().unwrap_or_else(|| token.clone());
            for &n in &node_uids {
                b.g.node_prefab.insert(n, uid);
            }
            b.g.prefabs.insert(uid, PrefabItem {
                kind: classify_prefab_path(&path),
                token,
                origin_node_index: js_number(&pf.origin_node_index).max(0.0) as usize,
                node_uids,
            });
        }
        Ok(())
    }) {
        Ok(()) => {}
        Err(e) => log!("[Routen] Prefabs nicht geladen: {e}"),
    }

    let mut g = b.g;
    g.look_specs = looks;
    g.look_ids = look_ids;
    log!(
        "[Routen] Straßengraph geladen in {:.1} s: {} Knoten, {} im Graphen, {} Straßen, {} Prefabs, {} Beschreibungen",
        started.elapsed().as_secs_f64(),
        g.nodes.iter().filter(|n| n.is_some()).count(),
        g.adj.iter().filter(|n| n.is_some()).count(),
        g.roads.len(),
        g.prefabs.len(),
        g.descs.len()
    );
    Ok(g)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawSceneOverlay<'a> {
    #[serde(borrow, default)]
    nodes: Vec<RawNode<'a>>,
    #[serde(borrow, default)]
    roads: Vec<RawRoad<'a>>,
    #[serde(borrow, default)]
    prefabs: Vec<RawPrefab<'a>>,
    #[serde(default)]
    prefab_descriptions: Vec<serde_json::Value>,
    #[serde(default)]
    road_looks: Vec<RawLook>,
    #[serde(borrow, default)]
    removed_roads: Vec<RawUid<'a>>,
    #[serde(borrow, default)]
    removed_prefabs: Vec<RawUid<'a>>,
    #[serde(default)]
    replaced_sectors: Vec<[i32; 2]>,
    #[serde(default)]
    map_areas: Vec<serde_json::Value>,
    #[serde(default)]
    removed_map_areas: Vec<String>,
}

fn parse_overlay_uid(raw: &RawUid) -> u64 {
    match raw {
        RawUid::Num(n) => *n as u64,
        RawUid::Str(s) => {
            let trimmed = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
            u64::from_str_radix(trimmed, 16)
                .or_else(|_| trimmed.parse::<u64>())
                .unwrap_or(0)
        }
    }
}

fn parse_prefab_desc_value(d: &serde_json::Value) -> Option<(String, String, PrefabDesc)> {
    let token = d.get("token").and_then(js_string).filter(|t| !t.is_empty())?;
    let path = d.get("path").and_then(js_string).unwrap_or_default();
    let num = |v: Option<&serde_json::Value>| js_number(&v.cloned());
    let lanes = |v: Option<&serde_json::Value>| {
        v.and_then(|v| v.as_array())
            .map(|a| a.iter().map(|x| x.as_f64().map_or(-1, |f| f as i64)).collect())
            .unwrap_or_default()
    };
    let pose = |v: Option<&serde_json::Value>| Pose {
        x: num(v.and_then(|v| v.get("x"))),
        y: num(v.and_then(|v| v.get("y"))),
        rotation: num(v.and_then(|v| v.get("rotation"))),
    };
    let nodes = d
        .get("nodes")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .map(|n| DescNode {
                    input_lanes: lanes(n.get("inputLanes")),
                    output_lanes: lanes(n.get("outputLanes")),
                    x: num(n.get("x")),
                    y: num(n.get("y")),
                    z: num(n.get("z")),
                    rotation: num(n.get("rotation")),
                })
                .collect()
        })
        .unwrap_or_default();
    let nav_curves = d
        .get("navCurves")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .map(|c| {
                    let quat = |v: Option<&serde_json::Value>| {
                        v.and_then(|v| v.get("rotationQuat"))
                            .and_then(|q| q.as_array())
                            .map(|a| a.iter().filter_map(|x| x.as_f64()).collect::<Vec<f64>>())
                            .unwrap_or_default()
                    };
                    let (s, e) = (c.get("start"), c.get("end"));
                    NavCurve {
                        start: pose(s),
                        end: pose(e),
                        next_lines: lanes(c.get("nextLines")),
                        heights: [
                            num(s.and_then(|v| v.get("z"))) as f32,
                            num(e.and_then(|v| v.get("z"))) as f32,
                            quat_slope(&quat(s)),
                            quat_slope(&quat(e)),
                        ],
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let (polys, map_roads) = parse_map_points(d);
    Some((token, path, PrefabDesc { nodes, nav_curves, polys, map_roads }))
}

/// mapPoints eines Prefabs: Flächen (Ringe über `neighbors`, wie maps-main toRoadStringsAndPolygons) und
/// Straßenstücke (Paare benachbarter road-Punkte, Breite aus lanesLeft/lanesRight/offset; "auto" = eine Spur je Seite)
fn parse_map_points(d: &serde_json::Value) -> (Vec<MapPoly>, Vec<MapRoad>) {
    const LANE_W: f64 = 4.5;
    let Some(points) = d.get("mapPoints").and_then(|v| v.as_array()) else { return (Vec::new(), Vec::new()) };
    let f = |p: &serde_json::Value, k: &str| p.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
    let is = |p: &serde_json::Value, t: &str| p.get("type").and_then(|v| v.as_str()) == Some(t);
    let neighbors = |p: &serde_json::Value| -> Vec<usize> {
        p.get("neighbors").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_u64()).map(|x| x as usize).collect()).unwrap_or_default()
    };
    let lanes = |p: &serde_json::Value, k: &str| p.get(k).and_then(|v| v.as_f64()).unwrap_or(1.0).clamp(0.0, 8.0);
    let pos = |p: &serde_json::Value| [f(p, "x"), f(p, "y"), f(p, "z")];

    let mut polys = Vec::new();
    let mut visited = vec![false; points.len()];
    for (i, p) in points.iter().enumerate() {
        if visited[i] || !is(p, "polygon") {
            continue;
        }
        let mut ring: Vec<usize> = Vec::new();
        let mut cur = i;
        loop {
            ring.push(cur);
            visited[cur] = true;
            let next = neighbors(&points[cur]).into_iter().find(|&n| n < points.len() && !ring.contains(&n) && is(&points[n], "polygon"));
            match next {
                Some(n) if ring.len() < 512 => cur = n,
                _ => break,
            }
        }
        if ring.len() < 3 {
            continue;
        }
        let color = p.get("color").and_then(|v| v.as_u64()).unwrap_or(0).min(8) as u8;
        let road_over = p.get("roadOver").is_some_and(truthy_value);
        // Zeichenreihenfolge wie die Karte: hell < grün < dunkel < Straße, roadOver obenauf
        let rank = match color { 1 => 0, 3 => 1, 2 => 2, 0 => 3, _ => 4 };
        polys.push(MapPoly { color, z: rank + if road_over { 10 } else { 0 }, pts: ring.into_iter().map(|k| pos(&points[k])).collect() });
    }

    let half = |p: &serde_json::Value| f(p, "offset").max(0.0) / 2.0 + lanes(p, "lanesLeft").max(lanes(p, "lanesRight")).max(1.0) * LANE_W;
    let mut map_roads = Vec::new();
    for (i, p) in points.iter().enumerate() {
        if !is(p, "road") {
            continue;
        }
        for j in neighbors(p) {
            if j <= i || j >= points.len() || !is(&points[j], "road") {
                continue;
            }
            let q = &points[j];
            map_roads.push(MapRoad { a: pos(p), b: pos(q), half: half(p).min(half(q)).min(20.0) });
        }
    }
    (polys, map_roads)
}

/// Lädt ein 3D-Szenen-Overlay (z. B. `truckline-hq-scene.json`, `truckersmp-hq-scene.json`, `promods-scene.json[.gz]`).
pub fn load_scene_overlay(dir: &Path, filename: &str, base: &Graph) -> Result<SceneOverlay, String> {
    let started = std::time::Instant::now();
    let path = dir.join(filename);
    let bytes = read_map_bytes(&path)?;
    let raw: RawSceneOverlay = parse(&bytes, filename)?;

    let mut nodes = HashMap::with_capacity(raw.nodes.len());
    let mut sectors: HashMap<(i64, i64), Vec<u64>> = HashMap::new();
    for n in raw.nodes {
        let uid = n.uid.as_ref().map(parse_overlay_uid).unwrap_or(0);
        if uid == 0 {
            continue;
        }
        let info = NodeInfo {
            uid,
            x: n.x,
            y: n.y,
            z: n.z as f32,
            slope: n.rotation_quat.as_deref().map(quat_slope).unwrap_or(0.0),
            rotation: n.rotation.and_then(|v| v.as_f64()).unwrap_or(0.0),
            fwd_item: n.forward_item_uid.as_ref().map(parse_overlay_uid).unwrap_or(0),
            bwd_item: n.backward_item_uid.as_ref().map(parse_overlay_uid).unwrap_or(0),
        };
        sectors.entry(Graph::key(info.x, info.y)).or_default().push(uid);
        nodes.insert(uid, info);
    }

    let mut extra_looks: HashMap<String, (u32, u32, f64, f64)> = HashMap::new();
    for l in raw.road_looks {
        let Some(token) = l.token.as_ref().and_then(js_string) else { continue };
        let count = |v: &Option<serde_json::Value>| v.as_ref().and_then(|v| v.as_array()).map_or(0, |a| a.len() as u32);
        let num = |v: &Option<serde_json::Value>| v.as_ref().and_then(|v| v.as_f64()).unwrap_or(0.0);
        extra_looks.insert(token, (count(&l.lanes_left), count(&l.lanes_right), num(&l.offset), num(&l.lane_offset)));
    }

    let mut roads = HashMap::with_capacity(raw.roads.len());
    for r in raw.roads {
        let uid = r.uid.as_ref().map(parse_overlay_uid).unwrap_or(0);
        if uid == 0 {
            continue;
        }
        let token = r.road_look_token.as_ref().and_then(js_string);
        let look = token
            .as_ref()
            .and_then(|t| extra_looks.get(t).or_else(|| base.look_specs.get(t)).copied());
        let look_id = token.as_ref().and_then(|t| base.look_ids.get(t).copied()).unwrap_or(0);
        let start = r.start_node_uid.as_ref().map(parse_overlay_uid).unwrap_or(0);
        let end = r.end_node_uid.as_ref().map(parse_overlay_uid).unwrap_or(0);
        roads.insert(
            uid,
            RoadInfo {
                start,
                end,
                lanes_left: look.map_or(1, |l| l.0),
                lanes_right: look.map_or(1, |l| l.1),
                offset: look.map_or(0.0, |l| l.2),
                lane_offset: look.map_or(0.0, |l| l.3),
                maybe_divided: truthy(&r.maybe_divided),
                look: look_id,
            },
        );
    }

    let mut desc_paths: HashMap<String, String> = HashMap::new();
    let mut descs = HashMap::with_capacity(raw.prefab_descriptions.len());
    for d in raw.prefab_descriptions {
        if let Some((token, path, desc)) = parse_prefab_desc_value(&d) {
            if !path.is_empty() {
                desc_paths.insert(token.clone(), path);
            }
            descs.insert(token, desc);
        }
    }

    let mut prefabs = HashMap::with_capacity(raw.prefabs.len());
    for pf in raw.prefabs {
        let (Some(uid_raw), Some(token), Some(node_uids)) = (&pf.uid, pf.token.as_ref().and_then(js_string), &pf.node_uids) else {
            continue;
        };
        if token.is_empty() || !uid_raw.truthy() {
            continue;
        }
        let uid = parse_overlay_uid(uid_raw);
        let node_uids: Vec<u64> = node_uids.iter().map(parse_overlay_uid).collect();
        let path = desc_paths.get(&token).cloned().unwrap_or_else(|| token.clone());
        prefabs.insert(
            uid,
            PrefabItem {
                kind: classify_prefab_path(&path),
                token,
                origin_node_index: js_number(&pf.origin_node_index).max(0.0) as usize,
                node_uids,
            },
        );
    }

    let removed_roads: HashSet<u64> = raw.removed_roads.iter().map(parse_overlay_uid).filter(|&u| u != 0).collect();
    let removed_prefabs: HashSet<u64> = raw.removed_prefabs.iter().map(parse_overlay_uid).filter(|&u| u != 0).collect();
    let replaced_sectors: HashSet<(i32, i32)> = raw.replaced_sectors.into_iter().map(|[sx, sy]| (sx, sy)).collect();
    let areas = SceneAreas::from_vec(parse_scene_areas(&raw.map_areas));
    let removed_areas: HashSet<u64> = raw
        .removed_map_areas
        .iter()
        .filter_map(|s| u64::from_str_radix(s.trim_start_matches("0x"), 16).ok())
        .collect();

    log!(
        "[3D] Szenen-Overlay {filename} geladen in {:.2} s: {} Knoten, {} Straßen, {} Prefabs, {} Beschreibungen, {} Sektoren, {} Flächen",
        started.elapsed().as_secs_f64(),
        nodes.len(),
        roads.len(),
        prefabs.len(),
        descs.len(),
        replaced_sectors.len(),
        areas.areas.len()
    );

    Ok(SceneOverlay {
        nodes,
        sectors,
        roads,
        prefabs,
        descs,
        removed_roads,
        removed_prefabs,
        replaced_sectors,
        areas,
        removed_areas,
    })
}

fn truthy_value(v: &serde_json::Value) -> bool {
    truthy(&Some(v.clone()))
}

/// Übergänge zwischen Spielnetz und Truckline-Karte in beide Richtungen befahrbar (bridgeOverlayGraph)
fn bridge_overlay(b: &mut Builder, base: &[bool], overlay: &[(RawUid, RawNeighbors)]) -> usize {
    let mut added = 0;
    let is_base = |b: &Builder, idx: Idx| base.get(idx as usize).copied().unwrap_or(false) && b.g.adj[idx as usize].is_some();
    for (raw_uid, nb) in overlay {
        let uid = b.uid(raw_uid);
        let Some(idx) = b.g.idx_of(uid) else { continue };
        if b.g.adj[idx as usize].is_none() {
            continue;
        }
        for (side_fwd, list) in [(true, &nb.forward), (false, &nb.backward)] {
            for e in list {
                let target_uid = b.uid(&e.node_uid);
                let target = b.intern(target_uid);
                let direction_fwd = match e.direction.as_deref() {
                    Some("forward") => true,
                    Some("backward") => false,
                    _ => side_fwd,
                };
                let (own_base, target_base) = (is_base(b, idx), is_base(b, target));
                let push = |b: &mut Builder, into_forward: bool, forward: bool| {
                    let own = b.g.adj[idx as usize].as_mut().unwrap();
                    let list = if into_forward { &mut own.forward } else { &mut own.backward };
                    if list.iter().any(|x| x.to == target && x.forward == forward) {
                        return 0;
                    }
                    list.push(Edge { to: target, distance: e.distance, duration: e.duration, forward });
                    1
                };
                if own_base && !target_base {
                    added += push(b, !side_fwd, direction_fwd);
                } else if !own_base && target_base {
                    added += push(b, side_fwd, !direction_fwd);
                }
            }
        }
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heading_and_heap() {
        use std::f64::consts::PI;
        assert!((scs_heading_to_cartesian_angle(0.0) - (-PI / 2.0)).abs() < 1e-9); // Norden = −Z
        assert!((scs_heading_to_cartesian_angle(0.75) - 0.0).abs() < 1e-9); // Osten = +X
        let mut h = JsHeap::new();
        let less = |a: i32, b: i32| a < b;
        for v in [5, 1, 4, 2, 3] {
            h.push(v, &less);
        }
        let out: Vec<i32> = std::iter::from_fn(|| h.pop(&less)).collect();
        assert_eq!(out, vec![1, 2, 3, 4, 5]);
    }
}

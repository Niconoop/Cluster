//! Lokales Offline-Routing & 3D-Straßengeometrie für Cluster.
//! Lädt Kartendaten ausschließlich lokal (`maps-data`), lazy bei Bedarf, mit automatischer RAM-Freigabe.

pub mod geometry;
pub mod graph;
pub mod maneuver;
pub mod search;

use parking_lot::{Mutex, RwLock};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::log;
use geometry::{build_route_geometry, nodes_share_road_or_prefab, Options, Pt, TurnPoint};
use graph::{map_file, Graph, Idx};
use search::find_local_sub_path;

static GRAPH: RwLock<Option<Arc<Graph>>> = RwLock::new(None);
static LOADING: Mutex<()> = Mutex::new(());
static LAST_USE: Mutex<Option<Instant>> = Mutex::new(None);
static MAP_DIR: RwLock<Option<PathBuf>> = RwLock::new(None);
static LAST_RECONSTRUCT: Mutex<Option<(u64, Option<RouteResult>)>> = Mutex::new(None);
static SCENE_OVERLAYS: RwLock<Option<HashMap<String, Option<Arc<graph::SceneOverlay>>>>> = RwLock::new(None);
static OVERLAY_LOADING: Mutex<()> = Mutex::new(());
static SCENE_BUILDINGS: RwLock<Option<HashMap<String, Option<Arc<graph::SceneBuildings>>>>> = RwLock::new(None);
static SCENE_AREAS: RwLock<Option<Option<Arc<graph::SceneAreas>>>> = RwLock::new(None);
const IDLE_RELEASE: Duration = Duration::from_secs(10 * 60);

#[derive(Clone)]
pub struct RouteResult {
    pub success: bool,
    pub coordinates: Vec<Pt>,
    pub distance_meters: f64,
    pub duration_seconds: f64,
    pub turn_points: Option<Vec<TurnPoint>>,
    pub segment_lanes: Option<Vec<u32>>,
}

fn hash_reconstruct(raw: &[[f64; 2]], vehicle: Option<(f64, f64)>) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    let mut mix = |v: u64| {
        h ^= v;
        h = h.wrapping_mul(0x100000001b3);
    };
    mix(raw.len() as u64);
    for &[x, z] in raw {
        mix((x.round() as i64) as u64);
        mix((z.round() as i64) as u64);
    }
    if let Some((vx, vz)) = vehicle {
        mix(1);
        mix(((vx / 5.0).round() as i64) as u64);
        mix(((vz / 5.0).round() as i64) as u64);
    } else {
        mix(0);
    }
    h
}

pub fn has_map(dir: &Path) -> bool {
    ["europe-graph.json", "europe-nodes.json", "usa-graph.json", "usa-nodes.json"]
        .iter()
        .any(|f| map_file(&dir.join(f)).is_some())
}

pub fn resolve_map_dir(custom: Option<&str>) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(c) = custom.map(str::trim).filter(|c| !c.is_empty()) {
        candidates.push(PathBuf::from(c));
    }
    // 1. Neben Cluster.dll: plugins/Cluster/maps-data bzw. plugins/maps-data
    if let Some(pdir) = crate::plugin_dir() {
        candidates.push(pdir.join("Cluster").join("maps-data"));
        candidates.push(pdir.join("maps-data"));
    }
    // 2. Benutzerordner: Dokumente/<Spiel>/Cluster/maps-data
    let user_dir = crate::cluster_data_dir().join("maps-data");
    candidates.push(user_dir.clone());
    // 3. Fallback für lokale Entwicklung
    if let Ok(cwd) = std::env::current_dir() {
        for anc in cwd.ancestors().take(5) {
            candidates.push(anc.join("Cluster").join("dist").join("Cluster").join("maps-data"));
            candidates.push(anc.join("maps-data"));
        }
    }
    candidates.into_iter().find(|d| d.is_dir() && has_map(d))
}

pub fn init(custom: Option<&str>) {
    let dir = resolve_map_dir(custom);
    match &dir {
        Some(d) => log!("[Cluster/Map] Lokale Kartendaten: {}", d.display()),
        None => log!("[Cluster/Map] Keine lokalen Kartendaten gefunden (Karte/3D/Spur-Navi deaktiviert, bis maps-data vorliegt)"),
    }
    *MAP_DIR.write() = dir;
}

pub fn set_map_dir_for_tests(dir: PathBuf) {
    *MAP_DIR.write() = Some(dir);
}

pub fn map_dir() -> Option<PathBuf> {
    MAP_DIR.read().clone()
}

pub fn is_loaded() -> bool {
    GRAPH.read().is_some()
}

pub fn check_idle_release() {
    let idle = LAST_USE.lock().is_some_and(|t| t.elapsed() >= IDLE_RELEASE);
    if idle && GRAPH.read().is_some() {
        log!("[Cluster/Map] Straßengraph nach Inaktivität freigegeben");
        clear();
    }
}

pub fn graph() -> Result<Arc<Graph>, String> {
    *LAST_USE.lock() = Some(Instant::now());
    if let Some(g) = GRAPH.read().clone() {
        return Ok(g);
    }
    let _loading = LOADING.lock();
    if let Some(g) = GRAPH.read().clone() {
        return Ok(g);
    }
    let dir = map_dir().ok_or("Kein lokaler maps-data-Ordner vorhanden")?;
    let g = Arc::new(graph::load(&dir, "europe")?);
    *GRAPH.write() = Some(g.clone());
    Ok(g)
}

pub fn clear() {
    *LAST_RECONSTRUCT.lock() = None;
    *SCENE_OVERLAYS.write() = None;
    *SCENE_AREAS.write() = None;
    *SCENE_BUILDINGS.write() = None;
    if GRAPH.write().take().is_some() {
        log!("[Cluster/Map] Straßengraph freigegeben");
    }
}

pub fn reconstruct(raw: &[[f64; 2]], vehicle: Option<(f64, f64)>) -> Option<RouteResult> {
    if raw.len() < 2 {
        return None;
    }
    let key = hash_reconstruct(raw, vehicle);
    if let Some((cached_key, cached)) = LAST_RECONSTRUCT.lock().as_ref() {
        if *cached_key == key {
            return cached.clone();
        }
    }
    let result = reconstruct_uncached(raw, vehicle);
    *LAST_RECONSTRUCT.lock() = Some((key, result.clone()));
    result
}

fn reconstruct_uncached(raw: &[[f64; 2]], vehicle: Option<(f64, f64)>) -> Option<RouteResult> {
    if raw.len() < 2 {
        return None;
    }
    let g = graph().ok()?;
    enum Step {
        Node(Idx),
        Raw(Pt),
    }
    let mut steps: Vec<(Step, Pt)> = Vec::new();
    for &[wx, wz] in raw {
        if wx.is_nan() || wz.is_nan() {
            continue;
        }
        let mut cands = g.within_radius(wx, wz, 18.0);
        if !cands.is_empty() {
            let d2 = |c: &graph::SectorNode| (c.x - wx).powi(2) + (c.y - wz).powi(2);
            cands.sort_by(|a, b| d2(a).partial_cmp(&d2(b)).unwrap_or(std::cmp::Ordering::Equal));
            let mut best = cands[0];
            let best_d = (best.x - wx).hypot(best.y - wz);
            if !g.in_graph(best.idx) {
                if let Some(c) = cands.iter().find(|c| (c.x - wx).hypot(c.y - wz) <= best_d + 1.5 && g.in_graph(c.idx)) {
                    best = *c;
                }
            }
            if g.node(best.idx).is_some() {
                if matches!(steps.last(), Some((Step::Node(i), _)) if *i == best.idx) {
                    continue;
                }
                steps.push((Step::Node(best.idx), [wx, wz]));
                continue;
            }
        }
        if steps.last().is_none_or(|(_, p)| (wx - p[0]).hypot(wz - p[1]) > 0.5) {
            steps.push((Step::Raw([wx, wz]), [wx, wz]));
        }
    }
    if steps.len() < 2 || steps.iter().filter(|(s, _)| matches!(s, Step::Node(_))).count() < 2 {
        return None;
    }

    let mut coords: Vec<Pt> = Vec::new();
    let mut lanes: Vec<u32> = Vec::new();
    let mut turns: Vec<TurnPoint> = Vec::new();
    let mut total = 0.0;
    let mut cache: HashMap<(Idx, Idx), Option<Vec<Idx>>> = HashMap::new();
    let mut push = |pts: &[Pt], lane_of: &dyn Fn(usize) -> u32, coords: &mut Vec<Pt>, lanes: &mut Vec<u32>| {
        for (i, &pt) in pts.iter().enumerate() {
            match coords.last() {
                Some(l) if (pt[0] - l[0]).hypot(pt[1] - l[1]) <= 0.08 => {}
                last => {
                    if let Some(l) = last {
                        let d = (pt[0] - l[0]).hypot(pt[1] - l[1]);
                        if d <= 500.0 {
                            total += d;
                        }
                    }
                    coords.push(pt);
                    lanes.push(lane_of(i));
                }
            }
        }
    };

    let mut i = 0;
    while i < steps.len() {
        if let (Step::Raw(p), _) = &steps[i] {
            push(&[*p], &|_| 2, &mut coords, &mut lanes);
            i += 1;
            continue;
        }
        let mut run: Vec<Idx> = Vec::new();
        while let Some((Step::Node(n), _)) = steps.get(i) {
            run.push(*n);
            i += 1;
        }
        if run.len() == 1 {
            if let Some(n) = g.node(run[0]) {
                push(&[[n.x, n.y]], &|_| 2, &mut coords, &mut lanes);
            }
            continue;
        }
        let mut expanded = vec![run[0]];
        for w in run.windows(2) {
            let (u, v) = (w[0], w[1]);
            if let (Some(un), Some(vn)) = (g.node(u), g.node(v)) {
                if !nodes_share_road_or_prefab(un, vn, &g) {
                    let direct = (vn.x - un.x).hypot(vn.y - un.y);
                    if direct > 0.5 && direct < 1800.0 {
                        let sub = cache
                            .entry((u, v))
                            .or_insert_with(|| find_local_sub_path(&g, u, v, (direct * 1.6).clamp(350.0, 1000.0)));
                        if let Some(sub) = sub.as_ref().filter(|s| s.len() > 2) {
                            expanded.extend_from_slice(&sub[1..sub.len() - 1]);
                        }
                    }
                }
            }
            expanded.push(v);
        }
        let first_run = coords.is_empty();
        let built = build_route_geometry(
            &expanded,
            &g,
            &Options {
                source: if first_run { vehicle } else { None },
                dest: None,
                project_start: first_run && vehicle.is_some(),
                append_dest: false,
            },
        );
        let base = coords.len();
        let seg_lanes = built.segment_lanes.clone();
        push(&built.coordinates, &|k| seg_lanes.get(k).copied().unwrap_or(2), &mut coords, &mut lanes);
        turns.extend(built.turn_points.into_iter().map(|mut t| {
            t.coord_idx += base;
            t.end_coord_idx = t.end_coord_idx.map(|i| i + base);
            t
        }));
    }
    if coords.len() < 2 {
        return None;
    }
    Some(RouteResult {
        success: true,
        coordinates: coords,
        distance_meters: total,
        duration_seconds: total / 15.0,
        turn_points: Some(turns),
        segment_lanes: Some(lanes),
    })
}

fn overlay_filename(variant: &str) -> Option<&'static str> {
    match variant {
        "tl" | "truckline" => Some("truckline-hq-scene.json"),
        "tmp" | "truckersmp" => Some("truckersmp-hq-scene.json"),
        "promods" => Some("promods-scene.json"),
        _ => None,
    }
}

fn scene_overlay(variant: &str, base: &Graph) -> Option<Arc<graph::SceneOverlay>> {
    let filename = overlay_filename(variant)?;
    if let Some(map) = SCENE_OVERLAYS.read().as_ref() {
        if let Some(entry) = map.get(filename) {
            return entry.clone();
        }
    }
    let _guard = OVERLAY_LOADING.lock();
    if let Some(map) = SCENE_OVERLAYS.read().as_ref() {
        if let Some(entry) = map.get(filename) {
            return entry.clone();
        }
    }
    let dir = map_dir()?;
    let loaded = match graph::load_scene_overlay(&dir, filename, base) {
        Ok(ov) => Some(Arc::new(ov)),
        Err(e) => {
            log!("[Cluster/3D] Szenen-Overlay {filename} nicht verfügbar: {e}");
            None
        }
    };
    let mut w = SCENE_OVERLAYS.write();
    let map = w.get_or_insert_with(HashMap::new);
    map.insert(filename.to_string(), loaded.clone());
    loaded
}

fn scene_areas() -> Option<Arc<graph::SceneAreas>> {
    if let Some(a) = SCENE_AREAS.read().as_ref() {
        return a.clone();
    }
    let _guard = OVERLAY_LOADING.lock();
    if let Some(a) = SCENE_AREAS.read().as_ref() {
        return a.clone();
    }
    let loaded = map_dir()
        .and_then(|d| graph::load_scene_areas(&d, "europe").ok())
        .map(Arc::new);
    *SCENE_AREAS.write() = Some(loaded.clone());
    loaded
}

fn scene_buildings(variant: &str) -> Option<Arc<graph::SceneBuildings>> {
    let file = match variant {
        "tl" | "truckline" => Some("truckline-hq-sceneBuildings.json"),
        "tmp" | "truckersmp" => Some("truckersmp-hq-sceneBuildings.json"),
        "promods" => return None,
        _ => None,
    };
    let key = file.unwrap_or("sp").to_string();
    if let Some(m) = SCENE_BUILDINGS.read().as_ref() {
        if let Some(e) = m.get(&key) {
            return e.clone();
        }
    }
    let _guard = OVERLAY_LOADING.lock();
    if let Some(m) = SCENE_BUILDINGS.read().as_ref() {
        if let Some(e) = m.get(&key) {
            return e.clone();
        }
    }
    let loaded = map_dir()
        .and_then(|d| graph::load_scene_buildings(&d, file).ok())
        .map(Arc::new);
    let mut w = SCENE_BUILDINGS.write();
    let map = w.get_or_insert_with(HashMap::new);
    map.clear();
    map.insert(key, loaded.clone());
    loaded
}

pub fn scene_near(x: f64, z: f64, radius: f64, variant: &str) -> Result<Vec<geometry::ScenePiece>, String> {
    let g = graph()?;
    let ov = scene_overlay(variant, &g);
    let areas = scene_areas();
    let buildings = scene_buildings(variant);
    Ok(geometry::scene_pieces_all(&g, ov.as_deref(), areas.as_deref(), buildings.as_deref(), x, z, radius.clamp(50.0, 1500.0)))
}

/// Nur Straßen (mit Spuren) um (x, z), ohne Flächen und Gebäude – für die Spurhaltewarnung des Tachos
pub fn roads_near(x: f64, z: f64, radius: f64, variant: &str) -> Result<Vec<geometry::ScenePiece>, String> {
    let g = graph()?;
    let ov = scene_overlay(variant, &g);
    let mut pieces = geometry::scene_pieces_with_overlay(&g, ov.as_deref(), x, z, radius.clamp(50.0, 1500.0));
    pieces.retain(|p| p.kind == "road" && p.points.len() >= 2 && !p.sides.is_empty());
    Ok(pieces)
}

pub fn route_lanes(wps: &[[f64; 3]], truck: (f64, f64), variant: &str) -> Option<Vec<[f64; 4]>> {
    let g = graph().ok()?;
    let ov = scene_overlay(variant, &g);
    geometry::route_lanes(&g, ov.as_deref(), wps, truck)
}

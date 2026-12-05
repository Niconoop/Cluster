//! Native Karte und 3D-Fahransicht für den Tacho (ersetzt MapLibre und Three.js in der unsichtbaren WebView).
//!
//! Beide zeichnen dieselbe Szene aus dem Routing-Graph (`routing::scene_near`: Straßen mit Spuren, Kreuzungsspuren,
//! Kartenflächen, Gebäude) mit Direct3D 11 (`gpu`): die 3D-Ansicht aus Verfolgersicht wie Drive3DView.tsx, die
//! Karte von schräg oben in Fahrtrichtung (Neigung 38° wie die MapLibre-Karte des Tachos) in den Kartenfarben.
//! Straßendaten und Spur-Route rechnen Hilfs-Threads; gezeichnet wird auf dem Tacho-Thread.

pub mod gpu;
mod features;
pub mod marks;
mod math;
mod mesh;
mod models;
mod render;
mod tilemap;
mod tracks;

use std::collections::HashMap;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Instant;

use gpu::{Bias, Blend, DrawConst, FrameConst, Gpu, Mesh, Shade};
use math::{look_at, mul, perspective, transform, yaw_translate, Mat4};
use mesh::{Buildings, Geo, LaneIndex, Origin, Roads};
use crate::native_gfx::Color;
use crate::telemetry::Telemetry;

/// Was gezeichnet wird
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum View {
    /// 3D-Fahransicht
    Drive,
    /// Karte (MapLibre-Zoomstufe, helle Farben)
    Map { zoom: f32, light: bool },
}

pub struct Input<'a> {
    pub t: &'a Telemetry,
    pub view: View,
    pub accent: Color,
    /// Farbe der Route auf der Karte
    pub route_color: Color,
    /// Kartenvariante: sp, tl, tmp, promods
    pub variant: &'a str,
    /// Außenspiegel beim Blinken
    pub mirrors: bool,
    /// Karte: andere Fahrzeuge zeigen
    pub nearby: bool,
    /// Karte: auch KI-Verkehr (nicht nur Multiplayer) zeigen
    pub ai_traffic: bool,
    /// Karte: Blitzer-Symbole zeigen
    pub speedcams: bool,
    /// TruckPlay-Karte: aus den Vektorkacheln (bis ganz Europa), eigene Farben, frei bewegbare Kamera
    pub atlas: Option<Atlas>,
}

/// Die TruckPlay-Karte: frei (Mitte, Drehung, Neigung) oder dem Lkw folgend
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Atlas {
    pub free: Option<FreeCam>,
    /// ProMods-Grundkarte
    pub promods: bool,
    /// Eigenen Lkw zeigen (ohne Spiel nicht)
    pub own: bool,
    /// 3D-Gebäude (aus ets2-footprints.pmtiles)
    pub buildings_3d: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FreeCam {
    /// Mitte in Spielkoordinaten
    pub x: f64,
    pub z: f64,
    /// Blickrichtung wie die Kamera der Karte (atan2(z, x) der Vorwärtsrichtung)
    pub yaw: f64,
}

/// Was der Tacho über das Bild legt (Bildpunkte in der Fläche)
#[derive(Default, Debug)]
pub struct Output {
    /// Abstand zum Fahrzeug vor uns: x, y (über dem Fahrzeug), Meter
    pub lead: Option<(f32, f32, i32)>,
    /// Außenspiegel: −1 links, 1 rechts, 0 aus
    pub mirror: i32,
    /// Karte: eigener Lkw (x, y, Drehung in Grad im Bild)
    pub own: Option<(f32, f32, f32)>,
    /// Karte: andere Fahrzeuge (x, y, Drehung)
    pub others: Vec<(f32, f32, f32)>,
    /// Karte: Symbole (Mitte x, y, Bild, Breite, Höhe in Bildpunkten)
    pub icons: Vec<(f32, f32, Arc<crate::native_gfx::Image>, f32, f32)>,
    /// Karte: Blitzer (x, y, Größe, Tempolimit)
    pub cameras: Vec<(f32, f32, f32, i32)>,
    /// Karte: Städtenamen (x, y, Text)
    pub labels: Vec<(f32, f32, String)>,
    /// Kartenfarben hell (Beschriftung dunkel auf hellem Rand)
    pub light: bool,
    /// Karte: Bildpunkte je Spielmeter in der Mitte, Mitte und Drehung der Kamera (für Gesten in der Seite)
    pub view: Option<(f64, f64, f64, f64)>,
    /// Karte: Konvoi-Mitglieder (x, y, Name)
    pub convoy: Vec<(f32, f32, String)>,
}

// ── Farben ───────────────────────────────────────────────────────────────────────────────────────────────────────

fn c(s: &str) -> [f32; 4] {
    models::hex(s)
}

struct Palette {
    ground: &'static str,
    water: &'static str,
    areas: [&'static str; 4],
    wall: &'static str,
    roof: &'static str,
    edge: &'static str,
    road: &'static str,
    casing: &'static str,
}

/// 0: 3D-Ansicht, 1: Karte dunkel (Tacho: reines Schwarz), 2: Karte hell
const PALETTES: [Palette; 3] = [
    Palette { ground: "#000000", water: "#000000", areas: ["#22252b", "#1a1c21", "#16181c", "#111612"], wall: "#3c414b", roof: "#2e323a", edge: "#5c626d", road: "#262930", casing: "#80868f" },
    Palette { ground: "#000000", water: "#060b16", areas: ["#2c3a4d", "#324257", "#3a4b62", "#003d3c"], wall: "#3c4e66", roof: "#43566f", edge: "#5a6e8a", road: "#4b5b71", casing: "#1f2b3a" },
    Palette { ground: "#f4f1eb", water: "#8fdaf8", areas: ["#d8d6ce", "#dedcd4", "#cfcdc4", "#bee89c"], wall: "#bcbbb2", roof: "#c6c5bc", edge: "#a9a89f", road: "#ffffff", casing: "#bbb5a8" },
];
/// TruckPlay-Karte dunkel (mapPalette.ts › dark): blaugrauer Grund statt Schwarz
const TP_DARK: Palette = Palette { ground: "#1b2533", water: "#0f1e4a", areas: ["#2c3a4d", "#324257", "#3a4b62", "#003d3c"], wall: "#3c4e66", roof: "#43566f", edge: "#5a6e8a", road: "#4b5b71", casing: "#1f2b3a" };
const LINE_3D: &str = "#626873";
const EDGE_3D: &str = "#80868f";
const SKY: &str = "#d8dee8";
const BG: &str = "#0b0c0e";

const ROAD_RADIUS: f64 = 450.0;
const FOG_START: f32 = 220.0;
const FOG_END: f32 = 620.0;
const DETAIL_DIST: f64 = 160.0;
const ROUTE_AHEAD: f64 = 520.0;
const ROUTE_SPARE: f64 = 200.0;
const PLAN_AHEAD: f64 = 560.0;
const LANE_AHEAD: f64 = PLAN_AHEAD + 400.0;
/// Karte: so weit hinter der Spur-Route die Wegpunkte noch anhängen (sonst endet die Route am Rand der Spur-Route)
const ROUTE_EXT: f64 = 12_000.0;
const OWN_ID: i64 = -1;

/// Spielmeter je Bildpunkt bei MapLibre-Zoom `zoom` (512er-Kacheln, Karte im Maßstab ~1:19, Breite nach Lage)
pub(crate) fn metres_per_px(zoom: f32, z: f64, ats: bool) -> f64 {
    let lat: f64 = if ats { 38.0 } else { (50.0 - (z - 4150.0) * 0.000_171_6).clamp(30.0, 72.0) };
    40_075_016.0 * lat.to_radians().cos() / 512.0 / 19.23 / 2f64.powf(zoom as f64)
}

fn own_heading_rad(h: f64) -> f64 {
    if h.abs() <= 1.0 {
        h * std::f64::consts::TAU
    } else {
        h
    }
}

fn fwd(h: f64) -> (f64, f64) {
    (-h.sin(), -h.cos())
}

fn yaw(fx: f64, fz: f64) -> f32 {
    (-fz).atan2(fx) as f32
}

// ── Hilfs-Threads ────────────────────────────────────────────────────────────────────────────────────────────────

struct Built {
    origin: Origin,
    at: (f64, f64),
    radius: f64,
    variant: String,
    pi: usize,
    lanes: Arc<LaneIndex>,
    roads: Roads,
    areas: Geo,
    buildings: Buildings,
}

enum Done {
    Scene(Box<Built>),
    SceneFailed,
    Features(Box<FeatureBuilt>),
    Route { gen: u64, pts: Option<Vec<[f64; 4]>> },
}

/// Kartendetails, auf dem Hilfs-Thread geladen: Flächen als Dreiecksfächer + Rechteck je Gruppe (Schablone)
struct FeatureBuilt {
    key: FeatureKey,
    at: (f64, f64, f64),
    radius: f64,
    /// je Art (Wasser, Wasser-Maske, Land): (Fächer, Rechteck) je Gruppe
    fills: [Vec<(Geo, Geo)>; 3],
    f: features::Features,
}

#[derive(Clone, PartialEq, Debug)]
struct FeatureKey {
    zoom: i32,
    promods: bool,
    variant: String,
}

/// Ringe einer Gruppe als Fächer (für die Schablone) und das umschließende Rechteck, relativ zu (ox, oz)
fn stencil_geo(group: &[features::Ring], ox: f64, oz: f64) -> Option<(Geo, Geo)> {
    let mut fan = Geo::default();
    let (mut x0, mut z0, mut x1, mut z1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    let v = |x: f64, z: f64| gpu::Vertex { pos: [(x - ox) as f32, 0.0, (z - oz) as f32], col: [1.0; 4], ..Default::default() };
    for ring in group {
        if ring.len() < 3 {
            continue;
        }
        let base = fan.v.len() as u32;
        for p in ring {
            fan.v.push(v(p[0], p[1]));
            x0 = x0.min(p[0]);
            z0 = z0.min(p[1]);
            x1 = x1.max(p[0]);
            z1 = z1.max(p[1]);
        }
        for k in 1..ring.len() as u32 - 1 {
            fan.i.extend_from_slice(&[base, base + k, base + k + 1]);
        }
    }
    if fan.i.is_empty() {
        return None;
    }
    let mut quad = Geo::default();
    quad.v.extend_from_slice(&[v(x0, z0), v(x1, z0), v(x1, z1), v(x0, z1)]);
    quad.i.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    Some((fan, quad))
}

fn build_scene(x: f64, z: f64, y: f64, radius: f64, variant: String, pi: usize) -> Option<Built> {
    let pieces = crate::routing::scene_near(x, z, radius, &variant).ok()?;
    let origin = Origin { x, z, y };
    let lanes = LaneIndex::build(&pieces);
    let roads = mesh::build_roads(&pieces, origin);
    let p = &PALETTES[pi.min(2)];
    let areas = mesh::build_areas(&pieces, origin, &p.areas.map(c));
    let buildings = mesh::build_buildings(&pieces, origin, c(p.wall), c(p.roof), c(p.edge), 1.0);
    Some(Built { origin, at: (x, z), radius, variant, pi, lanes: Arc::new(lanes), roads, areas, buildings })
}

/// Route glätten (ohne Spurdaten): auf 2,5 m verdichten, achtmal mitteln
fn smooth_route(pts: &[[f64; 3]]) -> Vec<[f64; 3]> {
    let mut dense: Vec<[f64; 3]> = Vec::new();
    for i in 0..pts.len() {
        if i > 0 {
            let (a, b) = (pts[i - 1], pts[i]);
            let n = (((b[0] - a[0]).hypot(b[1] - a[1])) / 2.5).ceil().max(1.0) as usize;
            for k in 1..n {
                let t = k as f64 / n as f64;
                dense.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]);
            }
        }
        dense.push(pts[i]);
    }
    for _ in 0..8 {
        let prev = dense.clone();
        for i in 1..dense.len().saturating_sub(1) {
            for k in 0..3 {
                dense[i][k] = (prev[i - 1][k] + 2.0 * prev[i][k] + prev[i + 1][k]) / 4.0;
            }
        }
    }
    dense
}

// ── Auf der Grafikkarte ──────────────────────────────────────────────────────────────────────────────────────────

struct World {
    origin: Origin,
    at: (f64, f64),
    radius: f64,
    variant: String,
    pi: usize,
    lanes: Arc<LaneIndex>,
    surface: Option<Mesh>,
    curve_marks: Option<Mesh>,
    edge_marks: Option<Mesh>,
    areas: Option<Mesh>,
    buildings: Option<Mesh>,
    building_edges: Option<Mesh>,
}

struct GpuModel {
    body: Option<Mesh>,
    fixed: Option<Mesh>,
    lamps: [Option<Mesh>; 5],
    glows: [Option<Mesh>; models::GLOWS],
    shadow: Option<Mesh>,
}

fn upload_model(gpu: &Gpu, m: &models::ModelGeo, shadow: Option<Geo>) -> GpuModel {
    GpuModel {
        body: gpu.mesh(&m.body.v, &m.body.i),
        fixed: gpu.mesh(&m.fixed.v, &m.fixed.i),
        lamps: std::array::from_fn(|i| gpu.mesh(&m.lamps[i].v, &m.lamps[i].i)),
        glows: std::array::from_fn(|i| gpu.mesh(&m.glows[i].v, &m.glows[i].i)),
        shadow: shadow.and_then(|s| gpu.mesh(&s.v, &s.i)),
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Lights {
    brake: bool,
    left: bool,
    right: bool,
    head: bool,
    reverse: bool,
}

struct Car {
    key: String,
    last_t: f64,
    last_h: f64,
    last_x: f64,
    last_z: f64,
    speed: f64,
    accel: f64,
    yaw_rate: f64,
    brake_until: f64,
    blink_until: f64,
    blink_dir: i32,
}

struct Plan {
    /// Spur-Route, danach (ab `lanes_end`) die geglätteten Wegpunkte des Plans bis `ROUTE_EXT` weiter (nur Karte)
    pts: Vec<[f64; 4]>,
    lanes_end: usize,
    cum: Vec<f64>,
    idx: usize,
    complete: bool,
    gen: u64,
}

fn cum_of(pts: &[[f64; 4]]) -> Vec<f64> {
    let mut c = vec![0.0];
    for k in 1..pts.len() {
        c.push(c[k - 1] + (pts[k][0] - pts[k - 1][0]).hypot(pts[k][1] - pts[k - 1][1]));
    }
    c
}

fn nearest_on(pts: &[[f64; 4]], x: f64, z: f64, from: usize, to: usize) -> Option<(usize, f64)> {
    let mut best: Option<(usize, f64)> = None;
    for (k, q) in pts.iter().enumerate().take(to.min(pts.len())).skip(from) {
        let d = (q[0] - x).powi(2) + (q[1] - z).powi(2);
        if best.is_none_or(|b| d < b.1) {
            best = Some((k, d));
        }
    }
    best.map(|(k, d)| (k, d.sqrt()))
}

/// Seitlicher Abstand (rechts positiv) von (x, z) zur Linie am Punkt k
fn lat_on(pts: &[[f64; 4]], k: usize, x: f64, z: f64) -> (f64, f64, f64) {
    let (a, b) = (pts[k.saturating_sub(1)], pts[(k + 1).min(pts.len() - 1)]);
    let l = (b[0] - a[0]).hypot(b[1] - a[1]);
    let l = if l > 0.0 { l } else { 1.0 };
    let (tx, tz) = ((b[0] - a[0]) / l, (b[1] - a[1]) / l);
    ((x - pts[k][0]) * -tz + (z - pts[k][1]) * tx, tx, tz)
}

/// Linie ab Punkt k um e seitlich versetzen und über `len` m weich auf 0 zurückführen
fn blend_from(pts: &[[f64; 4]], k: usize, e: f64, len: f64) -> Vec<[f64; 4]> {
    if e.abs() < 0.05 {
        return pts.to_vec();
    }
    let cum = cum_of(pts);
    pts.iter()
        .enumerate()
        .map(|(m, q)| {
            let s = if m <= k { 0.0 } else { (cum[m] - cum[k]) / len };
            if s >= 1.0 {
                return *q;
            }
            let w = 1.0 - s * s * (3.0 - 2.0 * s);
            let (_, tx, tz) = lat_on(pts, m, q[0], q[1]);
            [q[0] - tz * e * w, q[1] + tx * e * w, q[2], 1.0]
        })
        .collect()
}

/// Gebaute Route (Ausschnitt des Plans), gezeichnet ab unserer Lage
struct RouteDraw {
    gen: u64,
    origin: Origin,
    a: usize,
    b: usize,
    map: bool,
    color: [f32; 4],
    route: Option<Mesh>,
    fill: Option<Mesh>,
}

pub struct Scene {
    gpu: Gpu,
    started: Instant,
    tx: mpsc::Sender<Done>,
    rx: mpsc::Receiver<Done>,
    scene_busy: bool,
    world: Option<World>,
    models: HashMap<String, GpuModel>,
    own: Option<(GpuModel, GpuModel)>,
    tracks: tracks::Tracks,
    last_traffic: Option<(usize, f64, f64, f64)>,
    cars: HashMap<i64, Car>,
    // Route
    route_src: usize,
    route3d: Vec<[f64; 3]>,
    route_idx: usize,
    plan: Option<Plan>,
    plan_gen: u64,
    route_busy: bool,
    route_queued: bool,
    route_full_from_truck: bool,
    pending_complete: bool,
    pending_anchor: (f64, f64),
    off_ticks: u32,
    last_route_check: f64,
    drawn: Option<RouteDraw>,
    fitted: Vec<[f64; 4]>,
    // Kamera
    cam_yaw: Option<f64>,
    cam_y: Option<f64>,
    own_y: Option<f64>,
    hitch: f64,
    last_frame: f64,
    /// Lage des eigenen Lkw im letzten Bild
    pos: (f64, f64),
    tiles: tilemap::TileSet,
    /// TruckPlay-Karte: die ganze Route (Spielkoordinaten) und die angebotenen Routen vor dem Start
    route_line: Option<Line>,
    previews: Vec<Line>,
    picked: usize,
    convoy: Vec<(f64, f64, String)>,
    features: Option<FeatureSet>,
    features_busy: bool,
    using_world: bool,
    /// Overlay-Karte: Deckkraft des Untergrunds (Grund, Flächen, Wasser, Gebäude); 0 = nur Straßen und Route
    ground: Option<f32>,
    /// Karten im Hauptfenster: nur Vektorkacheln, nie die 3D-Szene aus dem Straßengraphen (spart ~300 MB)
    tiles_only: bool,
    /// Karten im Hauptfenster: die Route ganz zeigen (kein Lkw, der sie abfährt)
    whole_route: bool,
}

/// Eine Linie der TruckPlay-Karte (Route, angebotene Route): Band ohne Breite um ihren ersten Punkt
pub(crate) struct Line {
    origin: (f64, f64),
    pts: Vec<[f64; 2]>,
    /// Start-Index im Index-Puffer je Punkt in `pts` (stimmt auch nach Fähren-/Zug-Sprüngen)
    idx_to_i: Vec<u32>,
    mesh: Option<Mesh>,
    /// Bis hierhin gefahren (Index), nur für die Route
    idx: usize,
}

impl Scene {
    /// Werden für die TruckPlay-Karte gerade Kacheln, 3D-Straßen oder Kartendetails nachgeladen?
    pub fn atlas_loading(&self) -> bool {
        (!self.using_world && self.tiles.loading()) || self.features_busy || self.scene_busy
    }

    /// TruckPlay-Karte: die Route, der sie folgt (leer = keine)
    pub fn set_route_line(&mut self, pts: Vec<[f64; 2]>) {
        self.route_line = self.make_line(pts);
    }

    /// TruckPlay-Karte: die Routen zur Auswahl, `picked` hervorgehoben (leer = weg)
    pub fn set_previews(&mut self, routes: Vec<Vec<[f64; 2]>>, picked: usize) {
        self.previews = routes.into_iter().filter_map(|r| self.make_line(r)).collect();
        self.picked = picked;
    }

    /// Overlay-Karte: Untergrund mit dieser Deckkraft (dunkle TruckPlay-Farben, Bild mit Alphakanal); None = deckend
    pub fn set_ground(&mut self, alpha: Option<f32>) {
        self.ground = alpha.map(|a| a.clamp(0.0, 1.0));
    }

    /// Karte nur aus Vektorkacheln, auch nah herangezoomt (kein Straßengraph)
    pub fn set_tiles_only(&mut self, on: bool) {
        self.tiles_only = on;
    }

    #[cfg(test)]
    pub fn debug_state(&self) -> String {
        format!("world={} using_world={} scene_busy={} tiles={} loading={} features={} origin={:?} at={:?} h={:?} surf={}", self.world.is_some(), self.using_world, self.scene_busy, self.tiles.current().len(), self.tiles.loading(), self.features.is_some(), self.world.as_ref().map(|w| (w.origin.x, w.origin.z, w.origin.y)), self.world.as_ref().map(|w| w.at), self.world.as_ref().and_then(|w| w.lanes.height_at(w.at.0, w.at.1, None)), self.world.as_ref().is_some_and(|w| w.surface.is_some()))
    }

    /// Route immer ganz zeigen (Karten im Hauptfenster)
    pub fn set_whole_route(&mut self, on: bool) {
        self.whole_route = on;
    }

    /// TruckPlay-Karte: Konvoi-Mitglieder (x, z, Name)
    pub fn set_convoy(&mut self, members: Vec<(f64, f64, String)>) {
        self.convoy = members;
    }

    fn make_line(&self, pts: Vec<[f64; 2]>) -> Option<Line> {
        if pts.len() < 2 {
            return None;
        }
        let origin = (pts[0][0], pts[0][1]);
        let mut g = Geo::default();
        // An Fähren/Zügen (Sprung > 500 m) trennen; je Punkt merken, wo sein Segment im Index-Puffer beginnt
        let mut idx_to_i = vec![0u32; pts.len()];
        let mut part: Vec<[f32; 2]> = Vec::new();
        let mut part_start = 0usize;
        let flush = |g: &mut Geo, part: &mut Vec<[f32; 2]>, start: usize, idx_to_i: &mut [u32]| {
            let base_i = g.i.len() as u32;
            if part.len() >= 2 {
                for k in 0..part.len() {
                    let seg = k.min(part.len() - 1) as u32;
                    idx_to_i[start + k] = base_i + seg * 6;
                }
                tilemap::line(g, part, [1.0; 4]);
            } else {
                for k in 0..part.len() {
                    idx_to_i[start + k] = base_i;
                }
            }
            part.clear();
        };
        for (i, p) in pts.iter().enumerate() {
            if i > 0 && (p[0] - pts[i - 1][0]).hypot(p[1] - pts[i - 1][1]) > 500.0 {
                flush(&mut g, &mut part, part_start, &mut idx_to_i);
                part_start = i;
            }
            part.push([(p[0] - origin.0) as f32, (p[1] - origin.1) as f32]);
        }
        flush(&mut g, &mut part, part_start, &mut idx_to_i);
        Some(Line { origin, mesh: self.gpu.mesh(&g.v, &g.i), pts, idx_to_i, idx: 0 })
    }
}

struct FeatureSet {
    key: FeatureKey,
    at: (f64, f64, f64),
    radius: f64,
    fills: [Vec<(Mesh, Mesh)>; 3],
    f: features::Features,
}

impl Scene {
    pub fn new() -> gpu::Result<Scene> {
        let gpu = Gpu::new()?;
        crate::log!("[3D] nativer Renderer bereit ({})", gpu.adapter);
        let (tx, rx) = mpsc::channel();
        Ok(Scene {
            gpu,
            started: Instant::now(),
            tx,
            rx,
            scene_busy: false,
            world: None,
            models: HashMap::new(),
            own: None,
            tracks: tracks::Tracks::new(),
            last_traffic: None,
            cars: HashMap::new(),
            route_src: 0,
            route3d: Vec::new(),
            route_idx: 0,
            plan: None,
            plan_gen: 0,
            route_busy: false,
            route_queued: false,
            route_full_from_truck: true,
            pending_complete: false,
            pending_anchor: (0.0, 0.0),
            off_ticks: 0,
            last_route_check: 0.0,
            drawn: None,
            fitted: Vec::new(),
            cam_yaw: None,
            cam_y: None,
            own_y: None,
            hitch: 0.0,
            last_frame: 0.0,
            pos: (0.0, 0.0),
            tiles: tilemap::TileSet::default(),
            route_line: None,
            previews: Vec::new(),
            picked: 0,
            convoy: Vec::new(),
            features: None,
            features_busy: false,
            using_world: false,
            ground: None,
            tiles_only: false,
            whole_route: false,
        })
    }

    fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64() * 1000.0
    }

    // ── Daten ────────────────────────────────────────────────────────────────────────────────────────────────

    fn take_results(&mut self) {
        while let Ok(done) = self.rx.try_recv() {
            match done {
                Done::Scene(b) => {
                    self.scene_busy = false;
                    let b = *b;
                    let g = &self.gpu;
                    let up = |geo: &Geo| g.mesh(&geo.v, &geo.i);
                    self.world = Some(World {
                        origin: b.origin,
                        at: b.at,
                        radius: b.radius,
                        variant: b.variant,
                        pi: b.pi,
                        lanes: b.lanes,
                        surface: up(&b.roads.surface),
                        curve_marks: up(&b.roads.curve_marks),
                        edge_marks: up(&b.roads.edge_marks),
                        areas: up(&b.areas),
                        buildings: up(&b.buildings.mesh),
                        building_edges: g.lines(&b.buildings.edges),
                    });
                    self.drawn = None;
                    // neue Spurdaten: Route neu auf die Spuren legen
                    if self.plan.is_some() {
                        self.route_full_from_truck = false;
                        self.request_route();
                    }
                }
                Done::SceneFailed => self.scene_busy = false,
                Done::Features(b) => {
                    self.features_busy = false;
                    let b = *b;
                    let g = &self.gpu;
                    let up = |list: &Vec<(Geo, Geo)>| list.iter().filter_map(|(f, q)| Some((g.mesh(&f.v, &f.i)?, g.mesh(&q.v, &q.i)?))).collect::<Vec<_>>();
                    self.features = Some(FeatureSet { key: b.key, at: b.at, radius: b.radius, fills: [up(&b.fills[0]), up(&b.fills[1]), up(&b.fills[2])], f: b.f });
                }
                Done::Route { gen, pts } => {
                    self.route_busy = false;
                    if gen == self.plan_gen {
                        self.apply_route(pts);
                    }
                    if self.route_queued {
                        self.route_queued = false;
                        self.request_route();
                    }
                }
            }
        }
    }

    fn maybe_fetch(&mut self, x: f64, z: f64, y: f64, radius: f64, variant: &str, pi: usize) {
        if self.scene_busy || crate::routing::map_dir().is_none() {
            return;
        }
        if let Some(w) = &self.world {
            let moved = (x - w.at.0).hypot(z - w.at.1);
            if w.variant == variant && w.pi == pi && w.radius >= radius - 1.0 && moved < (w.radius * 0.42).max(150.0) {
                return;
            }
        }
        self.scene_busy = true;
        let tx = self.tx.clone();
        let variant = variant.to_string();
        let r = radius;
        let _ = std::thread::Builder::new().name("opc-3d-scene".into()).spawn(move || {
            let built = build_scene(x, z, y, r, variant, pi);
            match built {
                Some(b) => {
                    let _ = tx.send(Done::Scene(Box::new(b)));
                }
                None => {
                    // ohne Kartendaten: später noch einmal
                    std::thread::sleep(std::time::Duration::from_secs(5));
                    let _ = tx.send(Done::SceneFailed);
                }
            }
        });
    }

    /// Kartendetails (Wasser, Namen, Symbole, Blitzer) für die Karte nachladen
    fn maybe_fetch_features(&mut self, x: f64, z: f64, y: f64, radius: f64, zoom: f32, promods: bool, variant: &str) {
        if self.features_busy {
            return;
        }
        let key = FeatureKey { zoom: zoom.floor() as i32, promods, variant: variant.to_string() };
        if let Some(fs) = &self.features {
            let moved = (x - fs.at.0).hypot(z - fs.at.1);
            if fs.key == key && radius <= fs.radius * 1.15 && radius >= fs.radius * 0.4 && moved < fs.radius * 0.4 {
                return;
            }
        }
        self.features_busy = true;
        let tx = self.tx.clone();
        let _ = std::thread::Builder::new().name("opc-map-details".into()).spawn(move || {
            // etwas weiter laden als sichtbar: beim Fahren ist der Rand schon da
            let f = features::load(x, z, radius * 1.6, zoom, key.promods, &key.variant);
            let names: Vec<&str> = f.icons.iter().map(|i| i.sprite.as_str()).collect();
            features::ensure_icons(&names);
            let fills = [
                f.water.iter().filter_map(|g| stencil_geo(g, x, z)).collect(),
                f.water_mask.iter().filter_map(|g| stencil_geo(g, x, z)).collect(),
                f.land.iter().filter_map(|g| stencil_geo(g, x, z)).collect(),
            ];
            let _ = tx.send(Done::Features(Box::new(FeatureBuilt { key, at: (x, z, y), radius, fills, f })));
        });
    }

    // ── Route ────────────────────────────────────────────────────────────────────────────────────────────────

    fn nearest_route_idx(&mut self, x: f64, z: f64) -> usize {
        let mut best = (self.route_idx, f64::INFINITY);
        let scan = |a: usize, b: usize, best: &mut (usize, f64), r: &[[f64; 3]]| {
            for (i, q) in r.iter().enumerate().take(b.min(r.len())).skip(a) {
                let d = (q[0] - x).powi(2) + (q[1] - z).powi(2);
                if d < best.1 {
                    *best = (i, d);
                }
            }
        };
        scan(self.route_idx.saturating_sub(20), self.route_idx + 200, &mut best, &self.route3d);
        if best.1 > 200.0 * 200.0 {
            scan(0, self.route3d.len(), &mut best, &self.route3d);
        }
        self.route_idx = best.0;
        best.0
    }

    /// Spur-Route für das Stück ab unserer Lage anfragen
    fn request_route(&mut self) {
        if self.route_busy {
            self.route_queued = true;
            return;
        }
        let (x, z) = self.pos;
        if self.route3d.len() < 2 {
            return;
        }
        let best = self.nearest_route_idx(x, z);
        let mut slice: Vec<[f64; 3]> = Vec::new();
        let mut dist = 0.0;
        let mut i = best.saturating_sub(1);
        while i < self.route3d.len() && dist < LANE_AHEAD {
            let q = self.route3d[i];
            if let Some(l) = slice.last() {
                dist += (q[0] - l[0]).hypot(q[1] - l[1]);
            }
            // Wegpunkte: [x, z, Höhe]
            slice.push(q);
            i += 1;
        }
        let complete = i >= self.route3d.len();
        if slice.len() < 2 {
            return;
        }
        // Spurwahl: unser Lkw (neu) oder wo die alte Linie an unserer Stelle lag (kein Sprung)
        let (mut ax, mut az) = (x, z);
        if !self.route_full_from_truck {
            if let Some(p) = &self.plan {
                if let Some((k, d)) = nearest_on(&p.pts, x, z, p.idx.saturating_sub(20), p.idx + 200) {
                    if d < 12.0 {
                        ax = p.pts[k][0];
                        az = p.pts[k][1];
                    }
                }
            }
        }
        self.plan_gen += 1;
        let gen = self.plan_gen;
        self.route_busy = true;
        self.pending_complete = complete;
        self.pending_anchor = (ax, az);
        let tx = self.tx.clone();
        let variant = self.world.as_ref().map(|w| w.variant.clone()).unwrap_or_else(|| "sp".into());
        let _ = std::thread::Builder::new().name("opc-3d-route".into()).spawn(move || {
            let lanes = crate::routing::route_lanes(&slice, (ax, az), &variant).filter(|r| r.len() >= 2);
            let pts = lanes.or_else(|| {
                // keine Kartenknoten (eigene Route der App): Wegpunkte glätten
                Some(smooth_route(&slice).into_iter().map(|q| [q[0], q[1], q[2], 0.0]).collect())
            });
            let _ = tx.send(Done::Route { gen, pts });
        });
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::telemetry::{Live, Telemetry};

    /// Übergänge zwischen Straßenstücken: Fahrbahnränder zweier aneinanderstoßender Stücke müssen sich treffen
    /// (`cargo test --lib scene3d::tests::road_joints_line_up -- --ignored --nocapture`)
    #[test]
    #[ignore]
    fn road_joints_line_up() {
        let t = hamburg();
        let l = t.live.as_ref().unwrap();
        let pieces = crate::routing::scene_near(l.pos_x, l.pos_z, 1500.0, "sp").unwrap();
        let o = mesh::Origin { x: l.pos_x, z: l.pos_z, y: 0.0 };
        let roads: Vec<_> = pieces.iter().filter(|p| matches!(p.kind, "road") && p.points.len() >= 4).collect();
        for cubic in [false, true] {
            let polys: Vec<_> = roads.iter().map(|p| mesh::prep_with(&p.points, o, cubic)).collect();
            let (mut worst, mut sum, mut count) = (0.0f64, 0.0, 0);
            for (a, pa) in polys.iter().enumerate() {
                for (b, pb) in polys.iter().enumerate().skip(a + 1) {
                    for ia in [0, pa.p.len() - 1] {
                        for ib in [0, pb.p.len() - 1] {
                            if (pa.p[ia][0] - pb.p[ib][0]).hypot(pa.p[ia][1] - pb.p[ib][1]) > 0.05 {
                                continue;
                            }
                            // gleiche oder umgekehrte Laufrichtung: Normalen gleich oder entgegengesetzt
                            let dot = pa.n[ia][0] * pb.n[ib][0] + pa.n[ia][1] * pb.n[ib][1];
                            if dot.abs() < 0.9 {
                                continue;
                            }
                            let d = roads[a].sides.iter().fold(0.0f64, |m, s| m.max(s.from.abs()).max(s.to.abs()));
                            let sb = dot.signum();
                            let ea = [pa.p[ia][0] + pa.n[ia][0] * d, pa.p[ia][1] + pa.n[ia][1] * d];
                            let eb = [pb.p[ib][0] + pb.n[ib][0] * d * sb, pb.p[ib][1] + pb.n[ib][1] * d * sb];
                            let gap = (ea[0] - eb[0]).hypot(ea[1] - eb[1]);
                            worst = worst.max(gap);
                            sum += gap;
                            count += 1;
                        }
                    }
                }
            }
            println!("exakte Enden {cubic}: {count} Übergänge, Versatz am Rand Ø {:.3} m, max {:.3} m", sum / count.max(1) as f64, worst);
            if cubic {
                assert!(worst < 0.05, "Ränder treffen sich nicht: {worst:.3} m");
            }
        }
    }

    /// Lkw auf einer Route bei Hamburg (Autobahn), mit Kartendaten aus maps-data
    pub fn hamburg() -> Telemetry {
        let dir = std::env::current_dir().unwrap().ancestors().map(|a| a.join("maps-data")).find(|d| d.join("europe-nodes.json").exists()).expect("maps-data");
        crate::routing::set_map_dir_for_tests(dir);
        let g = crate::routing::graph().unwrap();
        let (s, d) = ((-2200.0, -15800.0), (-2373.0, -16447.0));
        let a = g.nearest_in_graph(s.0, s.1, 500.0, None).unwrap();
        let b = g.nearest_in_graph(d.0, d.1, 500.0, None).unwrap();
        let r = crate::routing::search::find_route_path(&g, a.idx, b.idx, None, crate::routing::search::Cost::Time, None).unwrap();
        let wps: Vec<[f32; 3]> = r.path.iter().filter_map(|&i| g.node(i)).map(|n| [n.x as f32, n.z, n.y as f32]).collect();
        let k = 6.min(wps.len() - 2);
        let (p, q) = (wps[k], wps[k + 1]);
        let h = (-(q[0] - p[0]) as f64).atan2(-(q[2] - p[2]) as f64) / std::f64::consts::TAU;
        let mut t = Telemetry { connected: true, job_active: true, route_waypoints: Some(Arc::new(wps.clone())), ..Default::default() };
        t.live = Some(Live {
            pos_x: p[0] as f64,
            pos_y: p[1] as f64,
            pos_z: p[2] as f64,
            heading: h,
            nav_distance: 4000.0,
            trailer_attached: true,
            lights_beam_low: true,
            speed: 72.0,
            gear: 11,
            rpm: 1300.0,
            ..Default::default()
        });
        t
    }

    /// Karte: die Route reicht über die Spur-Route (~1 km) hinaus bis an den Bildrand (Hamburg → Bremen, braucht
    /// maps-data): `cargo test --lib scene3d::tests::map_route_reaches_past_lanes -- --ignored`
    /// (mit `OPC_SCENE_SNAPSHOTS=<ordner>` auch als Bild)
    #[test]
    #[ignore]
    fn map_route_reaches_past_lanes() {
        let mut t = hamburg();
        let g = crate::routing::graph().unwrap();
        let l = t.live.as_ref().unwrap();
        let a = g.nearest_in_graph(l.pos_x, l.pos_z, 500.0, None).unwrap();
        let b = g.nearest_in_graph(-5184.0, -14018.0, 500.0, None).unwrap();
        let r = crate::routing::search::find_route_path(&g, a.idx, b.idx, None, crate::routing::search::Cost::Time, None).unwrap();
        let wps: Vec<[f32; 3]> = r.path.iter().filter_map(|&i| g.node(i)).map(|n| [n.x as f32, n.z, n.y as f32]).collect();
        t.route_waypoints = Some(Arc::new(wps));
        let accent = Color::hex("#a855f7").unwrap();
        let input = Input { t: &t, view: View::Map { zoom: 9.5, light: false }, accent, route_color: accent, variant: "sp", mirrors: false, nearby: true, ai_traffic: true, speedcams: true, atlas: None };
        let mut sc = Scene::new().unwrap();
        let (w, h) = (900, 600);
        settle(&mut sc, &input, w, h);
        let (len, lanes_end, ahead) = {
            let p = sc.plan.as_ref().expect("Route");
            (p.pts.len(), p.lanes_end, p.cum[p.pts.len() - 1] - p.cum[p.idx])
        };
        assert!(len > lanes_end, "keine Wegpunkte hinter der Spur-Route ({len} / {lanes_end})");
        assert!(ahead > 5_000.0, "Route endet nach {ahead:.0} m");
        let (px, _) = sc.render(&input, w, h).unwrap();
        if let Ok(dir) = std::env::var("OPC_SCENE_SNAPSHOTS") {
            let rgba: Vec<u8> = px.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], 255]).collect();
            image::RgbaImage::from_raw(w, h, rgba).unwrap().save(format!("{dir}/map-route-long.png")).unwrap();
        }
        let drawn = sc.drawn.as_ref().unwrap();
        assert!(drawn.b > lanes_end, "gezeichnet nur bis zum Ende der Spur-Route");
    }

    /// So lange zeichnen, bis Straßen und Route da sind
    pub fn settle(sc: &mut Scene, input: &Input, w: u32, h: u32) {
        let started = Instant::now();
        while started.elapsed().as_secs() < 60 {
            let map = matches!(input.view, View::Map { .. });
            if sc.render(input, w, h).is_some() && sc.world.is_some() && (sc.plan.is_some() || input.t.route_waypoints.is_none()) && (!map || sc.features.is_some()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    /// Bilder der 3D-Ansicht und der Karte in Hamburg nach OPC_SCENE_SNAPSHOTS (zum Anschauen):
    /// `OPC_SCENE_SNAPSHOTS=<ordner> cargo test --lib scene3d::tests::snapshots -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn snapshots() {
        let Ok(out) = std::env::var("OPC_SCENE_SNAPSHOTS") else { return };
        let mut t = hamburg();
        let accent = Color::rgb(0x38, 0xbd, 0xf8);
        let route_color = Color::hex("#f5a524").unwrap();
        let save = |px: &[u8], name: &str| {
            let rgba: Vec<u8> = px.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], 255]).collect();
            image::RgbaImage::from_raw(1280, 370, rgba).unwrap().save(format!("{out}/scene-{name}.png")).unwrap();
        };
        for (name, view) in [("drive", View::Drive), ("map-dark", View::Map { zoom: 14.5, light: false }), ("map-far", View::Map { zoom: 12.0, light: false }), ("map-light", View::Map { zoom: 14.5, light: true })] {
            let mut sc = Scene::new().unwrap();
            let input = Input { t: &t, view, accent, route_color, variant: "sp", mirrors: true, nearby: true, ai_traffic: true, speedcams: true, atlas: None };
            settle(&mut sc, &input, 1280, 370);
            let t0 = Instant::now();
            let (px, o) = sc.render(&input, 1280, 370).unwrap();
            println!("{name}: {:?} je Bild, Ausgabe {o:?}", t0.elapsed());
            save(px, name);
        }
        // Verkehr: ein Lkw 45 m vor uns auf der Route, ein Pkw daneben; dann Blinker links (Spiegel)
        let mut sc = Scene::new().unwrap();
        settle(&mut sc, &Input { t: &t, view: View::Drive, accent, route_color, variant: "sp", mirrors: true, nearby: true, ai_traffic: true, speedcams: true, atlas: None }, 1280, 370);
        let plan = sc.plan.as_ref().unwrap();
        let at = |d: f64| {
            let k = (plan.idx..plan.pts.len()).find(|&k| plan.cum[k] - plan.cum[plan.idx] >= d).unwrap_or(plan.pts.len() - 1);
            let (a, b) = (plan.pts[k], plan.pts[(k + 1).min(plan.pts.len() - 1)]);
            (a[0], a[1], a[2], (-(b[0] - a[0])).atan2(-(b[1] - a[1])))
        };
        let (x1, z1, y1, h1) = at(45.0);
        let (x2, z2, y2, h2) = at(25.0);
        let v = |id: u32, x: f64, z: f64, y: f64, h: f64, len: f32, side: f64| crate::telemetry::data::Vehicle {
            id, x: (x - h.cos() * side) as f32, z: (z + h.sin() * side) as f32, y: y as f32 + 1.5, heading: h as f32, speed: 70.0, width: 2.5, height: 3.6, length: len, ..Default::default()
        };
        let list = vec![v(7, x1, z1, y1, h1, 16.0, 0.0), v(8, x2, z2, y2, h2, 4.4, -4.5)];
        if let Some(l) = t.live.as_mut() {
            l.nearby_vehicles = Some(Arc::new(list));
        }
        for k in 0..30 {
            let input = Input { t: &t, view: View::Drive, accent, route_color, variant: "sp", mirrors: true, nearby: true, ai_traffic: true, speedcams: true, atlas: None };
            let r = sc.render(&input, 1280, 370);
            if k == 29 {
                let (px, o) = r.unwrap();
                println!("traffic: {o:?}");
                save(px, "drive-traffic");
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        if let Some(l) = t.live.as_mut() {
            l.blinker_left_active = true;
        }
        let input = Input { t: &t, view: View::Drive, accent, route_color, variant: "sp", mirrors: true, nearby: true, ai_traffic: true, speedcams: true, atlas: None };
        let (px, o) = sc.render(&input, 1280, 370).unwrap();
        println!("mirror: {o:?}");
        save(px, "drive-mirror");
    }
}

#[cfg(test)]
mod mem_tests {
    use super::*;

    fn private_mb() -> f64 {
        use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
        use windows::Win32::System::Threading::GetCurrentProcess;
        // SAFETY: eigene Struktur, eigener Prozess
        unsafe {
            let mut c: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
            let _ = K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c as *mut _ as *mut _, std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32);
            c.PrivateUsage as f64 / 1048576.0
        }
    }

    /// Speicher der 3D-Ansicht: `cargo test --lib scene3d::mem_tests -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn scene_memory() {
        let t = tests::hamburg();
        let before = private_mb();
        println!("Graph geladen: {before:.0} MB");
        for variant in ["sp", "tl"] {
            let mut sc = Scene::new().unwrap();
            let input = Input { t: &t, view: View::Drive, accent: Color::rgb(0x38, 0xbd, 0xf8), route_color: Color::rgb(0xf5, 0xa5, 0x24), variant, mirrors: true, nearby: true, ai_traffic: true, speedcams: true, atlas: None };
            tests::settle(&mut sc, &input, 1280, 370);
            println!("{variant}: 3D bereit: {:.0} MB (+{:.0})", private_mb(), private_mb() - before);
            let input = Input { view: View::Map { zoom: 11.5, light: false }, ..input };
            tests::settle(&mut sc, &input, 1280, 370);
            println!("{variant}: Karte 11.5 bereit: {:.0} MB (+{:.0})", private_mb(), private_mb() - before);
        }
    }
}

#[cfg(test)]
mod atlas_tests {
    use super::*;

    /// TruckPlay-Karte aus Kacheln: `OPC_SCENE_SNAPSHOTS=<ordner> cargo test --lib scene3d::atlas_tests -- --ignored`
    #[test]
    #[ignore]
    fn atlas_snapshots() {
        let Ok(out) = std::env::var("OPC_SCENE_SNAPSHOTS") else { return };
        let t = tests::hamburg();
        let l = t.live.as_ref().unwrap();
        let route: Vec<[f64; 2]> = t.route_waypoints.as_ref().unwrap().iter().map(|p| [p[0] as f64, p[2] as f64]).collect();
        let accent = Color::hex("#f5a524").unwrap();
        let gfx = crate::native_gfx::Gfx::new().unwrap();
        let mut surface = crate::native_gfx::Surface::offscreen(&gfx).unwrap();
        for (name, zoom, light, free) in [
            ("atlas-follow-14", 14.0f32, false, None),
            ("atlas-follow-11", 11.0, false, None),
            ("atlas-free-8", 8.0, false, Some(FreeCam { x: l.pos_x, z: l.pos_z, yaw: -std::f64::consts::FRAC_PI_2 })),
            ("atlas-free-6-light", 6.0, true, Some(FreeCam { x: l.pos_x, z: l.pos_z, yaw: -std::f64::consts::FRAC_PI_2 })),
        ] {
            let mut sc = Scene::new().unwrap();
            sc.set_route_line(route.clone());
            let input = Input { t: &t, view: View::Map { zoom, light }, accent, route_color: accent, variant: "sp", mirrors: false, nearby: true, ai_traffic: true, speedcams: true, atlas: Some(Atlas { free, promods: false, own: true, buildings_3d: true }) };
            let started = Instant::now();
            while started.elapsed().as_secs() < 40 {
                let _ = sc.render(&input, 1288, 725);
                let world_ok = zoom < 11.5 || (sc.world.is_some() && sc.plan.is_some());
                if world_ok && sc.features.is_some() && !sc.tiles.current().is_empty() && !sc.tiles.loading() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            let t0 = Instant::now();
            let (px, o) = sc.render(&input, 1288, 725).unwrap();
            println!("{name}: {:?}, {} Symbole, {} Namen", t0.elapsed(), o.icons.len(), o.labels.len());
            surface.draw(&gfx, 0, 0, 1288, 725, 1.0, |c| {
                c.frame(0x3a9, px, 1288, 725, 0.0, 0.0);
                marks::draw_styled(c, &o, 0.0, 0.0, accent, marks::OwnMarker::Edge, marks::PlayerMarker::DotNose, 0.95);
            });
            let rgba: Vec<u8> = surface.pixel_slice().chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], 255]).collect();
            image::RgbaImage::from_raw(1288, 725, rgba).unwrap().save(format!("{out}/{name}.png")).unwrap();
        }
    }
}

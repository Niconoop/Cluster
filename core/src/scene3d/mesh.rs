//! Flächen der Szene aus den Straßendaten (routing::geometry::ScenePiece) – Port von buildRoads, buildAreas,
//! buildBuildings und buildRouteFill aus Drive3DView.tsx, dazu der Spur-Index (buildLaneIndex, snapToLane,
//! onRoad, roadHeightAt, laneOffsetsAt).

use std::collections::HashMap;

use super::gpu::Vertex;
use crate::routing::geometry::ScenePiece;

pub const LANE_W: f64 = 4.5;

/// Ecken und Dreiecke einer Fläche (CPU), wird auf dem Zeichen-Thread hochgeladen
#[derive(Default, Clone)]
pub struct Geo {
    pub v: Vec<Vertex>,
    pub i: Vec<u32>,
}

impl Geo {
    /// Band zwischen zwei Punktreihen [x, y, z] (gleiche Länge), je Ecke Zusatzwerte
    pub fn strip(&mut self, left: &[[f32; 3]], right: &[[f32; 3]], ex_l: &[[f32; 3]], ex_r: &[[f32; 3]], col: [f32; 4]) {
        let base = self.v.len() as u32;
        for k in 0..left.len() {
            // Normale = seitlich nach außen (für den Kartenrand: der Vertex-Shader schiebt die Kanten hinaus)
            let (dx, dz) = (left[k][0] - right[k][0], left[k][2] - right[k][2]);
            let l = dx.hypot(dz).max(1e-6);
            let (nx, nz) = (dx / l, dz / l);
            self.v.push(Vertex { pos: left[k], nor: [nx, 0.0, nz], col, ext: ex_l[k] });
            self.v.push(Vertex { pos: right[k], nor: [-nx, 0.0, -nz], col, ext: ex_r[k] });
            if k > 0 {
                let a = base + (k as u32 - 1) * 2;
                self.i.extend_from_slice(&[a, a + 2, a + 1, a + 1, a + 2, a + 3]);
            }
        }
    }

    pub fn disc(&mut self, x: f32, y: f32, z: f32, r: f32, seg: u32, col: [f32; 4]) {
        let base = self.v.len() as u32;
        self.v.push(Vertex { pos: [x, y, z], nor: [0.0; 3], col, ext: [0.0; 3] });
        for k in 0..=seg {
            let a = k as f32 / seg as f32 * std::f32::consts::TAU;
            self.v.push(Vertex { pos: [x + a.cos() * r, y, z + a.sin() * r], nor: [a.cos(), 0.0, a.sin()], col, ext: [0.0; 3] });
            if k > 0 {
                self.i.extend_from_slice(&[base, base + k, base + k + 1]);
            }
        }
    }

    pub fn tri(&mut self, a: Vertex, b: Vertex, c: Vertex) {
        let base = self.v.len() as u32;
        self.v.extend_from_slice(&[a, b, c]);
        self.i.extend_from_slice(&[base, base + 1, base + 2]);
    }
}

/// Ursprung der Szene [x, z, Höhe] in Spielkoordinaten: die Zahlen auf der Grafikkarte bleiben klein
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Origin {
    pub x: f64,
    pub z: f64,
    pub y: f64,
}

/// Polylinie relativ zum Ursprung mit Höhen, Normalen (rechts = (−tz, tx)) und Bogenlänge
pub struct Poly {
    pub p: Vec<[f64; 2]>,
    pub h: Vec<f64>,
    pub n: Vec<[f64; 2]>,
    pub cum: Vec<f64>,
}

pub fn prep(points: &[[f64; 3]], o: Origin) -> Poly {
    prep_with(points, o, false)
}

/// Wie `prep`; `cubic`: die Punkte sind gleichmäßig im Parameter abgetastete kubische Kurven (Straßen und
/// Kreuzungsspuren aus routing::geometry). Dann wird die Richtung an den Enden exakt aus vier Punkten bestimmt statt
/// aus dem letzten Teilstück – sonst steht die Querkante am Ende um den halben Knickwinkel schief, und zwei
/// aneinanderstoßende Stücke liegen am Übergang nicht in einer Linie (Versatz wächst mit dem Abstand zur Mitte).
pub fn prep_with(points: &[[f64; 3]], o: Origin, cubic: bool) -> Poly {
    let p: Vec<[f64; 2]> = points.iter().map(|q| [q[0] - o.x, q[1] - o.z]).collect();
    let h: Vec<f64> = points.iter().map(|q| if q[2].is_finite() { q[2] - o.y } else { 0.0 }).collect();
    let mut n = Vec::with_capacity(p.len());
    let mut cum = vec![0.0];
    for i in 0..p.len() {
        let a = p[i.saturating_sub(1)];
        let b = p[(i + 1).min(p.len() - 1)];
        let (mut tx, mut tz) = (b[0] - a[0], b[1] - a[1]);
        let l = tx.hypot(tz);
        let l = if l > 0.0 { l } else { 1.0 };
        tx /= l;
        tz /= l;
        if cubic && p.len() >= 4 && (i == 0 || i == p.len() - 1) {
            // einseitige Ableitung 3. Ordnung (exakt für kubische Kurven): (−11 p0 + 18 p1 − 9 p2 + 2 p3) / 6h
            let k = |j: usize| if i == 0 { p[j] } else { p[p.len() - 1 - j] };
            let mut d = [0.0; 2];
            for c in 0..2 {
                d[c] = -11.0 * k(0)[c] + 18.0 * k(1)[c] - 9.0 * k(2)[c] + 2.0 * k(3)[c];
            }
            if i != 0 {
                d = [-d[0], -d[1]];
            }
            let dl = d[0].hypot(d[1]);
            // nur übernehmen, wenn plausibel (gleiche Richtung wie das Endstück, höchstens ~25° daneben)
            if dl > 1e-9 && (d[0] * tx + d[1] * tz) / dl > 0.9 {
                tx = d[0] / dl;
                tz = d[1] / dl;
            }
        }
        n.push([-tz, tx]);
        if i > 0 {
            cum.push(cum[i - 1] + (p[i][0] - p[i - 1][0]).hypot(p[i][1] - p[i - 1][1]));
        }
    }
    Poly { p, h, n, cum }
}

/// Punkt i, seitlich um d versetzt, als [x, y, z]
pub fn at3(pl: &Poly, i: usize, d: f64, lift: f64) -> [f32; 3] {
    [(pl.p[i][0] + pl.n[i][0] * d) as f32, (pl.h[i] + lift) as f32, (pl.p[i][1] + pl.n[i][1] * d) as f32]
}

pub struct Roads {
    pub surface: Geo,
    pub curve_marks: Geo,
    pub edge_marks: Geo,
}

const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];

pub fn build_roads(pieces: &[ScenePiece], o: Origin) -> Roads {
    let mut surface = Geo::default();
    let mut curve_marks = Geo::default();
    let mut edge_marks = Geo::default();
    for pc in pieces {
        if pc.points.is_empty() || pc.kind == "area" || pc.kind == "building" {
            continue;
        }
        if pc.kind == "cap" {
            let q = pc.points[0];
            let radius = pc.sides.first().map(|s| s.to).unwrap_or(0.0) + 0.3;
            if radius > 0.5 && radius <= 21.0 {
                let y = if q[2].is_finite() { q[2] } else { o.y };
                surface.disc((q[0] - o.x) as f32, (y - o.y - 0.06) as f32, (q[1] - o.z) as f32, radius as f32, 24, WHITE);
            }
            continue;
        }
        if pc.points.len() < 2 {
            continue;
        }
        let pl = prep_with(&pc.points, o, matches!(pc.kind, "road" | "curve"));
        let lift = if pc.kind == "road" { 0.0 } else { -0.06 };
        let n = pl.p.len();
        for sd in &pc.sides {
            let (d0, d1) = (sd.from - 0.3, sd.to + 0.3);
            let lanes = if pc.kind == "road" { sd.lanes as f32 } else { 0.0 };
            let ex_l: Vec<[f32; 3]> = (0..n).map(|i| [((d0 - sd.from) / LANE_W) as f32, lanes, pl.cum[i] as f32]).collect();
            let ex_r: Vec<[f32; 3]> = (0..n).map(|i| [((d1 - sd.from) / LANE_W) as f32, lanes, pl.cum[i] as f32]).collect();
            let mut l: Vec<[f32; 3]> = (0..n).map(|i| at3(&pl, i, d0, lift)).collect();
            let mut r: Vec<[f32; 3]> = (0..n).map(|i| at3(&pl, i, d1, lift)).collect();
            // Enden etwas verlängern: zwischen zwei Stücken bleibt sonst eine feine Fuge
            // (entlang der Richtung am Ende, nicht des letzten Teilstücks)
            for (i, sign) in [(0, -1.0), (n - 1, 1.0)] {
                let (dx, dz) = (pl.n[i][1] * sign, -pl.n[i][0] * sign);
                let len = dx.hypot(dz);
                if len > 1e-6 {
                    let (ex, ez) = ((dx / len * 0.3) as f32, (dz / len * 0.3) as f32);
                    for a in [&mut l[i], &mut r[i]] {
                        a[0] += ex;
                        a[2] += ez;
                    }
                }
            }
            surface.strip(&l, &r, &ex_l, &ex_r, WHITE);
            if pc.kind == "curve" {
                if let Some(edges) = &pc.edges {
                    for (bit, s) in [(1u8, -1.0), (2u8, 1.0)] {
                        let mut i = 0;
                        while i < edges.len() {
                            if edges[i] & bit == 0 {
                                i += 1;
                                continue;
                            }
                            let a = i;
                            while i < edges.len() && edges[i] & bit != 0 {
                                i += 1;
                            }
                            let ids: Vec<usize> = (a.saturating_sub(1)..(i + 1).min(edges.len()).min(n)).collect();
                            if ids.len() < 2 {
                                continue;
                            }
                            let c = s * (LANE_W / 2.0 - 0.1);
                            let l: Vec<[f32; 3]> = ids.iter().map(|&k| at3(&pl, k, c - 0.3, -0.015)).collect();
                            let r: Vec<[f32; 3]> = ids.iter().map(|&k| at3(&pl, k, c + 0.3, -0.015)).collect();
                            let el: Vec<[f32; 3]> = ids.iter().map(|&k| [0.0, 0.0, pl.cum[k] as f32]).collect();
                            let er: Vec<[f32; 3]> = ids.iter().map(|&k| [1.0, 0.0, pl.cum[k] as f32]).collect();
                            edge_marks.strip(&l, &r, &el, &er, WHITE);
                        }
                    }
                }
                if pc.marks != Some(false) {
                    let l: Vec<[f32; 3]> = (0..n).map(|i| at3(&pl, i, d0, -0.02)).collect();
                    let r: Vec<[f32; 3]> = (0..n).map(|i| at3(&pl, i, d1, -0.02)).collect();
                    curve_marks.strip(&l, &r, &ex_l, &ex_r, WHITE);
                }
            }
        }
    }
    Roads { surface, curve_marks, edge_marks }
}

/// Einfache Ohrenschneide-Zerlegung eines Rings (ohne Löcher); Ergebnis: Indizes in den Ring
pub fn triangulate(ring: &[[f64; 2]]) -> Vec<[usize; 3]> {
    let n = ring.len();
    if n < 3 {
        return Vec::new();
    }
    let area: f64 = (0..n).map(|i| ring[i][0] * ring[(i + 1) % n][1] - ring[(i + 1) % n][0] * ring[i][1]).sum();
    let ccw = area > 0.0;
    let mut idx: Vec<usize> = (0..n).collect();
    let mut out = Vec::with_capacity(n - 2);
    let cross = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    let inside = |p: [f64; 2], a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        let (d1, d2, d3) = (cross(a, b, p), cross(b, c, p), cross(c, a, p));
        let neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
        let pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
        !(neg && pos)
    };
    let mut guard = 0;
    while idx.len() > 3 && guard < n * n {
        guard += 1;
        let m = idx.len();
        let mut cut = None;
        for k in 0..m {
            let (ia, ib, ic) = (idx[(k + m - 1) % m], idx[k], idx[(k + 1) % m]);
            let (a, b, c) = (ring[ia], ring[ib], ring[ic]);
            let cr = cross(a, b, c);
            if (ccw && cr <= 1e-9) || (!ccw && cr >= -1e-9) {
                continue;
            }
            if idx.iter().any(|&j| j != ia && j != ib && j != ic && inside(ring[j], a, b, c)) {
                continue;
            }
            cut = Some((k, [ia, ib, ic]));
            break;
        }
        match cut {
            Some((k, t)) => {
                out.push(t);
                idx.remove(k);
            }
            // entartet (Selbstüberschneidung): als Fächer zu Ende bringen
            None => break,
        }
    }
    if idx.len() >= 3 {
        for k in 1..idx.len() - 1 {
            out.push([idx[0], idx[k], idx[k + 1]]);
        }
    }
    out
}

/// Kartenflächen mit Eckfarben, von unten nach oben sortiert
pub fn build_areas(pieces: &[ScenePiece], o: Origin, colors: &[[f32; 4]; 4]) -> Geo {
    let mut g = Geo::default();
    let mut areas: Vec<&ScenePiece> = pieces.iter().filter(|p| p.kind == "area" && p.points.len() >= 3).collect();
    areas.sort_by_key(|p| p.z.unwrap_or(0));
    for pc in areas {
        let pts = &pc.points;
        let ring: Vec<[f64; 3]> = pts
            .iter()
            .enumerate()
            .filter(|(i, q)| {
                let n = pts[(i + 1) % pts.len()];
                (q[0] - n[0]).hypot(q[1] - n[1]) > 0.05
            })
            .map(|(_, q)| *q)
            .collect();
        if ring.len() < 3 {
            continue;
        }
        let flat: Vec<[f64; 2]> = ring.iter().map(|q| [q[0] - o.x, q[1] - o.z]).collect();
        let faces = triangulate(&flat);
        if faces.is_empty() {
            continue;
        }
        let col = colors[(pc.color.unwrap_or(1) as usize).min(3)];
        let base = g.v.len() as u32;
        for q in &ring {
            let y = if q[2].is_finite() { q[2] } else { o.y };
            g.v.push(Vertex { pos: [(q[0] - o.x) as f32, (y - o.y - 0.12) as f32, (q[1] - o.z) as f32], nor: [0.0, 1.0, 0.0], col, ext: [0.0; 3] });
        }
        for f in faces {
            g.i.extend_from_slice(&[base + f[0] as u32, base + f[1] as u32, base + f[2] as u32]);
        }
    }
    g
}

pub struct Buildings {
    pub mesh: Geo,
    /// Dachkanten und senkrechte Kanten als Linien (je zwei Ecken)
    pub edges: Vec<Vertex>,
}

/// Gebäude als Quader aus dem Grundriss: Wände je Richtung heller/dunkler, Dach, Kanten.
/// `flat`: nur der Grundriss (Karte von oben ohne Höhe)
pub fn build_buildings(pieces: &[ScenePiece], o: Origin, wall: [f32; 4], roof: [f32; 4], edge: [f32; 4], height_scale: f32) -> Buildings {
    let mut mesh = Geo::default();
    let mut edges = Vec::new();
    let v = |p: [f32; 3], n: [f32; 3], c: [f32; 4]| Vertex { pos: p, nor: n, col: c, ext: [0.0; 3] };
    for pc in pieces {
        let Some(height) = pc.height.filter(|h| *h > 0.0) else { continue };
        if pc.kind != "building" || pc.points.len() < 4 {
            continue;
        }
        let gy = if pc.points[0][2].is_finite() { pc.points[0][2] } else { o.y };
        let y0 = (gy - o.y - 0.2) as f32;
        let y1 = y0 + 0.2 + height * height_scale;
        let mut q: Vec<[f32; 2]> = pc.points[..4].iter().map(|p| [(p[0] - o.x) as f32, (p[1] - o.z) as f32]).collect();
        let area: f32 = (0..4).map(|i| q[i][0] * q[(i + 1) % 4][1] - q[(i + 1) % 4][0] * q[i][1]).sum();
        if area < 0.0 {
            q.reverse();
        }
        for i in 0..4 {
            let (a, b) = (q[i], q[(i + 1) % 4]);
            let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
            let l = dx.hypot(dz).max(1e-6);
            let n = [dz / l, 0.0, -dx / l];
            let s = 1.15 + 0.35 * (0.6 * n[0] + 0.8 * n[2]);
            let c = [wall[0] * s, wall[1] * s, wall[2] * s, 1.0];
            let (a0, b0, a1, b1) = ([a[0], y0, a[1]], [b[0], y0, b[1]], [a[0], y1, a[1]], [b[0], y1, b[1]]);
            if height_scale > 0.0 {
                mesh.tri(v(a0, n, c), v(b0, n, c), v(b1, n, c));
                mesh.tri(v(a0, n, c), v(b1, n, c), v(a1, n, c));
                edges.push(v([a1[0], y1 + 0.02, a1[2]], n, edge));
                edges.push(v([b1[0], y1 + 0.02, b1[2]], n, edge));
                edges.push(v([a[0], y0 + 0.2, a[1]], n, edge));
                edges.push(v([a[0], y1, a[1]], n, edge));
            }
        }
        let up = [0.0, 1.0, 0.0];
        let r: Vec<[f32; 3]> = q.iter().map(|p| [p[0], y1, p[1]]).collect();
        mesh.tri(v(r[0], up, roof), v(r[2], up, roof), v(r[1], up, roof));
        mesh.tri(v(r[0], up, roof), v(r[3], up, roof), v(r[2], up, roof));
    }
    Buildings { mesh, edges }
}

// ── Spur-Index ───────────────────────────────────────────────────────────────────────────────────────────────────

#[derive(Clone)]
pub struct LaneSeg {
    pub ax: f64,
    pub az: f64,
    pub bx: f64,
    pub bz: f64,
    pub ah: f64,
    pub bh: f64,
    pub centers: Vec<f64>,
}

const CELL: f64 = 25.0;

#[derive(Default)]
pub struct LaneIndex {
    cells: HashMap<(i64, i64), Vec<usize>>,
    segs: Vec<LaneSeg>,
}

impl LaneIndex {
    pub fn build(pieces: &[ScenePiece]) -> LaneIndex {
        let mut idx = LaneIndex::default();
        for pc in pieces {
            if pc.points.len() < 2 || matches!(pc.kind, "junction" | "cap" | "area" | "building") {
                continue;
            }
            let directed = pc.kind == "curve";
            let centers: Vec<f64> = if directed {
                vec![0.0]
            } else {
                pc.sides.iter().flat_map(|sd| (0..sd.lanes.max(1)).map(move |k| sd.from + LANE_W / 2.0 + k as f64 * LANE_W)).collect()
            };
            for w in pc.points.windows(2) {
                let (a, b) = (w[0], w[1]);
                let si = idx.segs.len();
                idx.segs.push(LaneSeg { ax: a[0], az: a[1], bx: b[0], bz: b[1], ah: a[2], bh: b[2], centers: centers.clone() });
                let (cx0, cx1) = ((a[0].min(b[0]) / CELL).floor() as i64, (a[0].max(b[0]) / CELL).floor() as i64);
                let (cz0, cz1) = ((a[1].min(b[1]) / CELL).floor() as i64, (a[1].max(b[1]) / CELL).floor() as i64);
                for cx in cx0..=cx1 {
                    for cz in cz0..=cz1 {
                        idx.cells.entry((cx, cz)).or_default().push(si);
                    }
                }
            }
        }
        idx
    }

    fn near(&self, x: f64, z: f64) -> impl Iterator<Item = &LaneSeg> {
        let (cx, cz) = ((x / CELL).floor() as i64, (z / CELL).floor() as i64);
        (-1..=1)
            .flat_map(move |i| (-1..=1).map(move |j| (cx + i, cz + j)))
            .filter_map(|k| self.cells.get(&k))
            .flatten()
            .map(|&si| &self.segs[si])
    }

    fn same_level(sg: &LaneSeg, ref_h: Option<f64>) -> bool {
        match ref_h {
            None => true,
            Some(h) => !sg.ah.is_finite() || ((sg.ah + sg.bh) / 2.0 - h).abs() < 4.5,
        }
    }

    /// Liegt (x, z) auf einer gezeichneten Fahrbahn unserer Ebene?
    pub fn on_road(&self, x: f64, z: f64, ref_h: Option<f64>) -> bool {
        for sg in self.near(x, z) {
            if !Self::same_level(sg, ref_h) {
                continue;
            }
            let (sx, sz) = (sg.bx - sg.ax, sg.bz - sg.az);
            let l2 = sx * sx + sz * sz;
            if l2 < 1e-4 {
                continue;
            }
            let t = (((x - sg.ax) * sx + (z - sg.az) * sz) / l2).clamp(0.0, 1.0);
            let d = (sg.ax + sx * t - x).hypot(sg.az + sz * t - z);
            let half = sg.centers.iter().fold(0.0f64, |m, c| m.max(c.abs())) + LANE_W / 2.0 + 0.5;
            if d <= half {
                return true;
            }
        }
        false
    }

    /// Höhe der nächsten Fahrbahn unter (x, z), falls eine in der Nähe ist
    pub fn height_at(&self, x: f64, z: f64, ref_h: Option<f64>) -> Option<f64> {
        let mut best = None;
        let mut best_d = 15.0;
        for sg in self.near(x, z) {
            if !Self::same_level(sg, ref_h) {
                continue;
            }
            let (sx, sz) = (sg.bx - sg.ax, sg.bz - sg.az);
            let l2 = sx * sx + sz * sz;
            if l2 < 1e-4 || !sg.ah.is_finite() || !sg.bh.is_finite() {
                continue;
            }
            let t = (((x - sg.ax) * sx + (z - sg.az) * sz) / l2).clamp(0.0, 1.0);
            let d = (sg.ax + sx * t - x).hypot(sg.az + sz * t - z);
            if d < best_d {
                best_d = d;
                best = Some(sg.ah + (sg.bh - sg.ah) * t);
            }
        }
        best
    }
}

/// Fahrbahn unter Routenstücken ohne gezeichnete Straße (Firmenhöfe, Terminals …)
pub fn build_route_fill(idx: &LaneIndex, vis: &[[f64; 3]], o: Origin) -> Geo {
    const FILL_HALF: f64 = 3.5;
    let mut g = Geo::default();
    if vis.len() < 2 {
        return g;
    }
    let covered: Vec<bool> = vis.iter().map(|q| idx.on_road(q[0], q[1], q[2].is_finite().then_some(q[2]))).collect();
    let pl = prep(vis, o);
    let mut k = 0;
    while k < vis.len() {
        if covered[k] {
            k += 1;
            continue;
        }
        let a = k;
        while k < vis.len() && !covered[k] {
            k += 1;
        }
        if k - a < 2 {
            continue;
        }
        let (from, to) = (a.saturating_sub(2), (k + 2).min(vis.len()));
        let ids: Vec<usize> = (from..to).collect();
        let l: Vec<[f32; 3]> = ids.iter().map(|&m| at3(&pl, m, -FILL_HALF, -0.1)).collect();
        let r: Vec<[f32; 3]> = ids.iter().map(|&m| at3(&pl, m, FILL_HALF, -0.1)).collect();
        let el: Vec<[f32; 3]> = ids.iter().map(|&m| [0.0, 0.0, pl.cum[m] as f32]).collect();
        let er: Vec<[f32; 3]> = ids.iter().map(|&m| [(2.0 * FILL_HALF / LANE_W) as f32, 0.0, pl.cum[m] as f32]).collect();
        g.strip(&l, &r, &el, &er, WHITE);
    }
    g
}

/// Route als Band ±half (Seite −1..1 für den Shader)
pub fn build_route(win: &[[f64; 3]], o: Origin, half: f64, lift: f64, col: [f32; 4]) -> Geo {
    let mut g = Geo::default();
    if win.len() < 2 {
        return g;
    }
    let pl = prep(win, o);
    let n = pl.p.len();
    let l: Vec<[f32; 3]> = (0..n).map(|i| at3(&pl, i, -half, lift)).collect();
    let r: Vec<[f32; 3]> = (0..n).map(|i| at3(&pl, i, half, lift)).collect();
    g.strip(&l, &r, &vec![[-1.0, 0.0, 0.0]; n], &vec![[1.0, 0.0, 0.0]; n], col);
    g
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triangulates_concave_ring() {
        // L-Form, beide Umlaufrichtungen
        let ring = [[0.0, 0.0], [4.0, 0.0], [4.0, 1.0], [1.0, 1.0], [1.0, 4.0], [0.0, 4.0]];
        for r in [ring.to_vec(), ring.iter().rev().copied().collect()] {
            let t = triangulate(&r);
            assert_eq!(t.len(), 4);
            let area: f64 = t
                .iter()
                .map(|f| {
                    let (a, b, c) = (r[f[0]], r[f[1]], r[f[2]]);
                    ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs() / 2.0
                })
                .sum();
            assert!((area - 7.0).abs() < 1e-9, "Fläche {area}");
        }
    }
}

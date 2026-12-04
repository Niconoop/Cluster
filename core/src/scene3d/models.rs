//! Fahrzeugmodelle der 3D-Ansicht – Port von drive3d/vehicleModels.ts: Pkw, Lkw (Zugmaschine / Solo-Lkw),
//! Auflieger und der eigene Lkw, mit Scheinwerfern, Rück-/Bremslichtern, Blinkern und Rückfahrlicht.
//! Lage im Modell: +x nach vorn, +y nach oben, +z nach rechts.

use super::gpu::Vertex;
use super::mesh::{triangulate, Geo};

pub const PAINT: [&str; 3] = ["#e8eaec", "#c8ccd2", "#a4a9b1"];
pub const TRAILER: &str = "#b9bdc3";
const GLASS: &str = "#1c2027";
const DARK: &str = "#15171b";
const WHEEL: &str = "#07080a";

pub fn hex(s: &str) -> [f32; 4] {
    let c = crate::native_gfx::Color::hex(s).unwrap_or(crate::native_gfx::Color::rgb(255, 255, 255));
    [c.r, c.g, c.b, 1.0]
}

/// Lampen: Rück/Brems, Scheinwerfer, Blinker links, Blinker rechts, Rückfahrlicht
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lamp {
    Tail = 0,
    Head = 1,
    BlinkL = 2,
    BlinkR = 3,
    Reverse = 4,
}

/// Leuchten: Bremse, links, rechts, Scheinwerfer
pub const GLOWS: usize = 4;

pub struct ModelGeo {
    /// lackierte Teile (Eckfarbe = Lack; für das Fahrzeug vor uns umgefärbt)
    pub body: Geo,
    /// feste Farben (Glas, Räder, Rahmen)
    pub fixed: Geo,
    /// je Lampe (Farbe beim Zeichnen)
    pub lamps: [Geo; 5],
    /// je Leuchten-Art: Flächen mit u, v für den Glow-Shader
    pub glows: [Geo; GLOWS],
}

impl ModelGeo {
    fn new() -> Self {
        ModelGeo { body: Geo::default(), fixed: Geo::default(), lamps: Default::default(), glows: Default::default() }
    }
}

fn quad(g: &mut Geo, p: [[f32; 3]; 4], n: [f32; 3], col: [f32; 4]) {
    let base = g.v.len() as u32;
    for q in p {
        g.v.push(Vertex { pos: q, nor: n, col, ext: [0.0; 3] });
    }
    g.i.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

/// Quader (Größe sx, sy, sz um die Mitte x, y, z)
pub fn cuboid(g: &mut Geo, s: [f32; 3], c: [f32; 3], col: [f32; 4]) {
    let (hx, hy, hz) = (s[0] / 2.0, s[1] / 2.0, s[2] / 2.0);
    let p = |dx: f32, dy: f32, dz: f32| [c[0] + dx * hx, c[1] + dy * hy, c[2] + dz * hz];
    quad(g, [p(1.0, -1.0, -1.0), p(1.0, 1.0, -1.0), p(1.0, 1.0, 1.0), p(1.0, -1.0, 1.0)], [1.0, 0.0, 0.0], col);
    quad(g, [p(-1.0, -1.0, 1.0), p(-1.0, 1.0, 1.0), p(-1.0, 1.0, -1.0), p(-1.0, -1.0, -1.0)], [-1.0, 0.0, 0.0], col);
    quad(g, [p(-1.0, 1.0, -1.0), p(-1.0, 1.0, 1.0), p(1.0, 1.0, 1.0), p(1.0, 1.0, -1.0)], [0.0, 1.0, 0.0], col);
    quad(g, [p(-1.0, -1.0, 1.0), p(-1.0, -1.0, -1.0), p(1.0, -1.0, -1.0), p(1.0, -1.0, 1.0)], [0.0, -1.0, 0.0], col);
    quad(g, [p(-1.0, -1.0, 1.0), p(1.0, -1.0, 1.0), p(1.0, 1.0, 1.0), p(-1.0, 1.0, 1.0)], [0.0, 0.0, 1.0], col);
    quad(g, [p(1.0, -1.0, -1.0), p(-1.0, -1.0, -1.0), p(-1.0, 1.0, -1.0), p(1.0, 1.0, -1.0)], [0.0, 0.0, -1.0], col);
}

/// Seitenansicht [x, y] in die Breite `width` ziehen, mittig um z = 0
fn profile(g: &mut Geo, pts: &[[f32; 2]], width: f32, col: [f32; 4]) {
    let mut p: Vec<[f32; 2]> = pts.to_vec();
    let area: f32 = (0..p.len()).map(|i| p[i][0] * p[(i + 1) % p.len()][1] - p[(i + 1) % p.len()][0] * p[i][1]).sum();
    if area < 0.0 {
        p.reverse();
    }
    let hz = width / 2.0;
    let ring: Vec<[f64; 2]> = p.iter().map(|q| [q[0] as f64, q[1] as f64]).collect();
    let tris = triangulate(&ring);
    for (z, n) in [(hz, [0.0, 0.0, 1.0]), (-hz, [0.0, 0.0, -1.0])] {
        let base = g.v.len() as u32;
        for q in &p {
            g.v.push(Vertex { pos: [q[0], q[1], z], nor: n, col, ext: [0.0; 3] });
        }
        for t in &tris {
            g.i.extend_from_slice(&[base + t[0] as u32, base + t[1] as u32, base + t[2] as u32]);
        }
    }
    for i in 0..p.len() {
        let (a, b) = (p[i], p[(i + 1) % p.len()]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let l = dx.hypot(dy).max(1e-6);
        let n = [dy / l, -dx / l, 0.0];
        quad(g, [[a[0], a[1], -hz], [b[0], b[1], -hz], [b[0], b[1], hz], [a[0], a[1], hz]], n, col);
    }
}

/// Räder: [x, z] je Rad, Achse quer
fn wheels(g: &mut Geo, list: &[[f32; 2]], r: f32, w: f32) {
    const SEG: usize = 14;
    let col = hex(WHEEL);
    for &[x, z] in list {
        let ring: Vec<[f32; 2]> = (0..SEG).map(|k| {
            let a = k as f32 / SEG as f32 * std::f32::consts::TAU;
            [x + a.cos() * r, r + a.sin() * r]
        }).collect();
        for (zz, n) in [(z + w / 2.0, [0.0, 0.0, 1.0]), (z - w / 2.0, [0.0, 0.0, -1.0])] {
            let base = g.v.len() as u32;
            for q in &ring {
                g.v.push(Vertex { pos: [q[0], q[1], zz], nor: n, col, ext: [0.0; 3] });
            }
            for k in 1..SEG as u32 - 1 {
                g.i.extend_from_slice(&[base, base + k, base + k + 1]);
            }
        }
        for k in 0..SEG {
            let (a, b) = (ring[k], ring[(k + 1) % SEG]);
            let mid = ((a[0] + b[0]) / 2.0 - x, (a[1] + b[1]) / 2.0 - r);
            let l = mid.0.hypot(mid.1).max(1e-6);
            quad(g, [[a[0], a[1], z - w / 2.0], [b[0], b[1], z - w / 2.0], [b[0], b[1], z + w / 2.0], [a[0], a[1], z + w / 2.0]], [mid.0 / l, mid.1 / l, 0.0], col);
        }
    }
}

/// Leuchtfläche vor/hinter einer Lampe (Ebene quer zur Fahrtrichtung)
fn glow(g: &mut Geo, x: f32, y: f32, z: f32, s: f32, dir: f32) {
    let (hw, hh) = (s / 2.0, s * 0.75 / 2.0);
    let base = g.v.len() as u32;
    for (u, v) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        g.v.push(Vertex { pos: [x, y + v * hh, z + u * hw], nor: [dir, 0.0, 0.0], col: [1.0; 4], ext: [u, v, 0.0] });
    }
    g.i.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

const WHITE: [f32; 4] = [1.0; 4];

/// Lampen an einem Ende: x = Fahrzeugende, dir = −1 hinten / +1 vorn
fn lamps(m: &mut ModelGeo, x: f32, y: f32, w: f32, dir: f32, size: f32) {
    let hw = w / 2.0;
    let out = x + dir * 0.02;
    let lw = (w * 0.17).min(0.42) * size;
    let lh = 0.14 * size;
    if dir < 0.0 {
        for z in [-hw + lw / 2.0 + 0.12, hw - lw / 2.0 - 0.12] {
            cuboid(&mut m.lamps[Lamp::Tail as usize], [0.05, lh, lw], [out, y, z], WHITE);
            glow(&mut m.glows[0], out - 0.03, y, z, 1.1 * size, -1.0);
        }
        let (rz, rw) = (hw - lw - 0.24, 0.12 * size);
        if rz > rw {
            for z in [-rz, rz] {
                cuboid(&mut m.lamps[Lamp::Reverse as usize], [0.05, lh * 0.8, rw], [out, y, z], WHITE);
            }
        }
    } else {
        for z in [-hw + lw * 0.6 + 0.1, hw - lw * 0.6 - 0.1] {
            cuboid(&mut m.lamps[Lamp::Head as usize], [0.05, lh * 0.9, lw * 1.15], [out, y, z], WHITE);
            glow(&mut m.glows[3], out + 0.03, y, z, 1.3 * size, 1.0);
        }
    }
    let by = if dir < 0.0 { y } else { y - lh * 0.9 };
    let bw = 0.1 * size;
    cuboid(&mut m.lamps[Lamp::BlinkL as usize], [0.06, lh * 0.7, bw], [out, by, -hw + bw / 2.0 + 0.02], WHITE);
    cuboid(&mut m.lamps[Lamp::BlinkR as usize], [0.06, lh * 0.7, bw], [out, by, hw - bw / 2.0 - 0.02], WHITE);
    glow(&mut m.glows[1], out + dir * 0.03, by, -hw + 0.08, 0.9 * size, dir);
    glow(&mut m.glows[2], out + dir * 0.03, by, hw - 0.08, 0.9 * size, dir);
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Car,
    Truck,
    Rigid,
    Trailer,
}

pub fn kind(len: f32, trailer: bool) -> Kind {
    if trailer {
        Kind::Trailer
    } else if len > 8.6 {
        Kind::Rigid
    } else if len > 5.5 {
        Kind::Truck
    } else {
        Kind::Car
    }
}

fn r1(v: f32) -> f32 {
    (v * 10.0).round() / 10.0
}

/// Schlüssel für den Zwischenspeicher der Modelle (Maße auf 10 cm gerundet)
pub fn key(kind: Kind, len: f32, wid: f32, hei: f32, paint: usize) -> String {
    format!("{kind:?}|{}|{}|{}|{paint}", r1(len), r1(wid), r1(hei))
}

pub fn car(len: f32, wid: f32, hei: f32, paint: [f32; 4]) -> ModelGeo {
    let (l, w, h) = (r1(len), r1(wid), r1(hei.clamp(1.2, 2.2)));
    let mut m = ModelGeo::new();
    let (x0, x1) = (-l / 2.0, l / 2.0);
    let wr = (h * 0.22).min(0.36);
    let belt = h * 0.58;
    profile(&mut m.body, &[[x0 + 0.05, wr * 0.75], [x1 - 0.05, wr * 0.75], [x1, h * 0.3], [x1 - 0.02, h * 0.42], [x1 - l * 0.06, belt - 0.04], [x1 - l * 0.3, belt], [x0 + l * 0.1, belt], [x0 + 0.02, belt - 0.06], [x0, h * 0.32]], w, paint);
    let (g_front, g_top) = (x1 - l * 0.31, h * 0.94);
    profile(&mut m.fixed, &[[g_front, belt - 0.02], [g_front - l * 0.19, g_top], [x0 + l * 0.26, g_top], [x0 + l * 0.1, belt - 0.02]], w * 0.86, hex(GLASS));
    profile(&mut m.body, &[[g_front - l * 0.2, g_top - 0.02], [x0 + l * 0.265, g_top - 0.02], [x0 + l * 0.275, h], [g_front - l * 0.21, h]], w * 0.82, paint);
    wheels(&mut m.fixed, &[[x1 - l * 0.18, -w / 2.0 + 0.14], [x1 - l * 0.18, w / 2.0 - 0.14], [x0 + l * 0.19, -w / 2.0 + 0.14], [x0 + l * 0.19, w / 2.0 - 0.14]], wr, 0.24);
    lamps(&mut m, x0, h * 0.45, w, -1.0, 0.85);
    lamps(&mut m, x1, h * 0.36, w, 1.0, 0.85);
    m
}

fn cab(m: &mut ModelGeo, xf: f32, cab_l: f32, w: f32, h: f32, paint: [f32; 4]) {
    let floor = 1.0;
    profile(&mut m.body, &[[xf - cab_l, floor], [xf, floor], [xf + 0.04, floor + (h - floor) * 0.42], [xf - 0.12, h - 0.18], [xf - 0.3, h], [xf - cab_l, h]], w, paint);
    profile(&mut m.fixed, &[[xf + 0.17, floor + (h - floor) * 0.42 + 0.15], [xf + 0.03, h - 0.3], [xf - 0.9, h - 0.3], [xf - 0.9, floor + (h - floor) * 0.42 + 0.15]], w + 0.02, hex(GLASS));
    cuboid(&mut m.fixed, [0.12, 0.5, w * 0.96], [xf + 0.02, floor + 0.15, 0.0], hex(DARK));
    cuboid(&mut m.fixed, [0.06, 0.55, w * 0.5], [xf + 0.07, floor + 0.75, 0.0], hex(DARK));
}

pub fn truck(len: f32, wid: f32, hei: f32, rigid: bool, paint: [f32; 4]) -> ModelGeo {
    let (l, w, h) = (r1(len), r1(wid.max(2.2)), r1(hei.clamp(2.8, 4.1)));
    let mut m = ModelGeo::new();
    let (x0, x1) = (-l / 2.0, l / 2.0);
    let cab_l = (l * 0.38).min(2.4);
    let cab_h = if rigid { h.min(3.3) } else { h };
    cab(&mut m, x1 - 0.05, cab_l, w, cab_h, paint);
    cuboid(&mut m.fixed, [l - 0.3, 0.45, w * 0.78], [0.0, 0.85, 0.0], hex(DARK));
    if rigid {
        profile(&mut m.body, &[[x0, 1.15], [x1 - cab_l - 0.25, 1.15], [x1 - cab_l - 0.25, h], [x0, h]], w, hex(TRAILER));
    } else {
        cuboid(&mut m.fixed, [1.3, 0.12, 1.3], [x0 + l * 0.3, 1.12, 0.0], hex(DARK));
    }
    let axles: Vec<f32> = if rigid {
        if l > 10.5 { vec![x1 - 1.4, x0 + 1.5, x0 + 2.85] } else { vec![x1 - 1.4, x0 + 1.6] }
    } else {
        vec![x1 - 1.3, x0 + 1.1]
    };
    let wl: Vec<[f32; 2]> = axles.iter().flat_map(|&ax| [[ax, -w / 2.0 + 0.2], [ax, w / 2.0 - 0.2]]).collect();
    wheels(&mut m.fixed, &wl, 0.52, 0.4);
    lamps(&mut m, x0, 0.95, w * 0.94, -1.0, 1.0);
    lamps(&mut m, x1 + 0.02, 1.25, w * 0.95, 1.0, 1.0);
    m
}

fn trailer_body(m: &mut ModelGeo, x0: f32, x1: f32, w: f32, h: f32) {
    let l = x1 - x0;
    let floor = 1.3;
    profile(&mut m.body, &[[x0, floor], [x1, floor], [x1, h], [x0, h]], w, hex(TRAILER));
    let dark = hex(DARK);
    cuboid(&mut m.fixed, [l - 0.4, 0.32, w * 0.7], [(x0 + x1) / 2.0, floor - 0.18, 0.0], dark);
    cuboid(&mut m.fixed, [0.14, 0.16, w * 0.92], [x0 + 0.12, 0.6, 0.0], dark);
    cuboid(&mut m.fixed, [l * 0.45, 0.32, 0.06], [x0 + l * 0.55, 0.95, -w / 2.0 + 0.06], dark);
    cuboid(&mut m.fixed, [l * 0.45, 0.32, 0.06], [x0 + l * 0.55, 0.95, w / 2.0 - 0.06], dark);
    cuboid(&mut m.fixed, [0.03, h - floor - 0.25, 0.05], [x0 - 0.075, (floor + h) / 2.0, 0.0], dark);
    let wl: Vec<[f32; 2]> = [x0 + 1.25, x0 + 2.6, x0 + 3.95].into_iter().filter(|ax| *ax <= x1 - 2.0).flat_map(|ax| [[ax, -w / 2.0 + 0.22], [ax, w / 2.0 - 0.22]]).collect();
    if !wl.is_empty() {
        wheels(&mut m.fixed, &wl, 0.5, 0.42);
    }
    lamps(m, x0 - 0.02, 0.92, w * 0.95, -1.0, 1.0);
}

pub fn trailer(len: f32, wid: f32, hei: f32) -> ModelGeo {
    let (l, w, h) = (r1(len), r1(wid.max(2.2)), r1(hei.clamp(2.2, 4.2)));
    let mut m = ModelGeo::new();
    trailer_body(&mut m, -l / 2.0, l / 2.0, w, h);
    m
}

/// Lage des Königszapfens am eigenen Lkw (Sattelplatte)
pub const OWN_KINGPIN: f32 = -2.3;

/// Eigener Lkw: Zugmaschine und Auflieger (Auflieger in Koordinaten der Zugmaschine bei Knickwinkel 0)
pub fn own(paint: [f32; 4]) -> (ModelGeo, ModelGeo) {
    let mut t = ModelGeo::new();
    let (w, h) = (2.5, 3.8);
    cab(&mut t, 2.4, 2.35, w, h, paint);
    let dark = hex(DARK);
    cuboid(&mut t.fixed, [5.9, 0.42, w * 0.74], [-0.55, 0.85, 0.0], dark);
    cuboid(&mut t.fixed, [0.9, 0.5, 0.55], [-0.6, 0.75, -w / 2.0 + 0.3], dark);
    cuboid(&mut t.fixed, [1.3, 0.12, 1.3], [-2.3, 1.12, 0.0], dark);
    wheels(&mut t.fixed, &[[1.35, -w / 2.0 + 0.2], [1.35, w / 2.0 - 0.2], [-2.3, -w / 2.0 + 0.2], [-2.3, w / 2.0 - 0.2], [-3.3, -w / 2.0 + 0.2], [-3.3, w / 2.0 - 0.2]], 0.53, 0.42);
    lamps(&mut t, -3.55, 0.95, w * 0.94, -1.0, 1.0);
    lamps(&mut t, 2.47, 1.25, w * 0.95, 1.0, 1.0);
    let mut a = ModelGeo::new();
    trailer_body(&mut a, -14.5, -0.9, 2.55, 4.0);
    (t, a)
}

/// Aufgemalter Schatten unter einem Fahrzeug (Länge, Breite, Versatz nach vorn)
pub fn shadow(len: f32, wid: f32, dx: f32) -> Geo {
    let mut g = Geo::default();
    let (hl, hw) = ((len + 2.4) / 2.0, (wid + 2.2) / 2.0);
    let base = 0;
    for (u, v) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        g.v.push(Vertex { pos: [dx + u * hl, 0.04, v * hw], nor: [0.0, 1.0, 0.0], col: [0.0, 0.0, 0.0, 0.6], ext: [u, v, 0.0] });
    }
    g.i.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    g
}

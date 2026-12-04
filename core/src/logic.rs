//! Projektion (Spielkoordinaten ↔ WGS84), Blitzer-Datenbank, Ampel-Erkennung und Ampel-Grafik.

use serde::Deserialize;
use std::sync::LazyLock;

use crate::native_gfx::{Canvas, Color, Family, Font};
use crate::telemetry::Semaphore;

// ── Projektion (Lambert, Kugel wie proj4 mit +R) ─────────────────────────────────────────────────────────────────

const EARTH_R: f64 = 6_370_997.0;
const MAP_OFFSET: [f64; 2] = [16660.0, 4150.0];
const MAP_FACTOR: [f64; 2] = [-0.000171570875, 0.0001729241463];

struct Lcc {
    n: f64,
    f: f64,
    rho0: f64,
    lon0: f64,
}

static LCC: LazyLock<Lcc> = LazyLock::new(|| {
    let rad = std::f64::consts::PI / 180.0;
    let (p1, p2, p0) = (37.0 * rad, 65.0 * rad, 50.0 * rad);
    let t = |p: f64| (std::f64::consts::FRAC_PI_4 + p / 2.0).tan();
    let n = (p1.cos() / p2.cos()).ln() / (t(p2) / t(p1)).ln();
    let f = p1.cos() * t(p1).powf(n) / n;
    let rho0 = EARTH_R * f / t(p0).powf(n);
    Lcc { n, f, rho0, lon0: 15.0 * rad }
});

fn length_of_degree() -> f64 {
    EARTH_R * std::f64::consts::PI / 180.0
}

pub fn game_to_lat_lng(gx: f64, gz: f64) -> Option<(f64, f64)> {
    if !gx.is_finite() || !gz.is_finite() {
        return None;
    }
    let (mut x, mut y) = (gx, gz);
    let sx = (x / 4000.0).floor();
    let sy = (y / 4000.0).floor();
    x -= MAP_OFFSET[0];
    y -= MAP_OFFSET[1];
    let is_uk = sx <= -8.0 && sy <= -2.0 && !(sx == -8.0 && sy == -2.0);
    if is_uk {
        x = (x + -31100.0 / 2.0) * 0.75;
        y = (y + -5500.0 / 2.0) * 0.75;
    }
    let px = x * MAP_FACTOR[1] * length_of_degree();
    let py = y * MAP_FACTOR[0] * length_of_degree();
    let l = &*LCC;
    let dy = l.rho0 - py;
    let rho = l.n.signum() * (px * px + dy * dy).sqrt();
    let theta = if l.n > 0.0 { px.atan2(dy) } else { (-px).atan2(-dy) };
    let lat = 2.0 * (EARTH_R * l.f / rho).powf(1.0 / l.n).atan() - std::f64::consts::FRAC_PI_2;
    let lng = l.lon0 + theta / l.n;
    let (lat, lng) = (lat.to_degrees(), lng.to_degrees());
    (lat.is_finite() && lng.is_finite() && (-85.0..=85.0).contains(&lat) && (-180.0..=180.0).contains(&lng))
        .then_some((lat, lng))
}

pub fn lat_lng_to_game(lat: f64, lng: f64) -> (f64, f64) {
    let l = &*LCC;
    let rad = std::f64::consts::PI / 180.0;
    let t = (std::f64::consts::FRAC_PI_4 + lat * rad / 2.0).tan();
    let rho = EARTH_R * l.f / t.powf(l.n);
    let theta = l.n * (lng * rad - l.lon0);
    let (px, py) = (rho * theta.sin(), l.rho0 - rho * theta.cos());
    let x = px / MAP_FACTOR[1] / length_of_degree();
    let y = py / MAP_FACTOR[0] / length_of_degree();
    let (ux, uy) = (x / 0.75 - -31100.0 / 2.0 + MAP_OFFSET[0], y / 0.75 - -5500.0 / 2.0 + MAP_OFFSET[1]);
    let (sx, sy) = ((ux / 4000.0).floor(), (uy / 4000.0).floor());
    let is_uk = sx <= -8.0 && sy <= -2.0 && !(sx == -8.0 && sy == -2.0);
    if is_uk {
        (ux, uy)
    } else {
        (x + MAP_OFFSET[0], y + MAP_OFFSET[1])
    }
}

// ── Blitzer ──────────────────────────────────────────────────────────────────────────────────────────────────────

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SpeedCamera {
    pub lat: f64,
    pub lng: f64,
    pub speed_limit: f64,
    pub country: String,
    pub road: String,
    pub direction_deg: Option<f64>,
    #[serde(default)]
    pub bidirectional: bool,
}

static CAMERAS: LazyLock<Vec<SpeedCamera>> = LazyLock::new(|| {
    const SRC: &str = include_str!("../data/ets2Speedcams.ts");
    const START: &str = "ETS2_SPEED_CAMERAS: SpeedCamera[] = ";
    let parse = || -> Option<Vec<SpeedCamera>> {
        let a = SRC.find(START)? + START.len();
        let b = a + SRC[a..].find("\n];")? + 2;
        serde_json::from_str(&SRC[a..b]).ok()
    };
    parse().unwrap_or_default()
});

pub fn speed_cameras() -> &'static [SpeedCamera] {
    &CAMERAS
}

// ── Ampel ────────────────────────────────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LightColor {
    Red,
    Yellow,
    RedYellow,
    Green,
    BlinkingYellow,
    Off,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TrafficLight {
    pub color: LightColor,
    pub label: &'static str,
    pub distance: i32,
    pub time_remaining: Option<i32>,
}

pub fn parse_light(state: i32) -> (LightColor, &'static str) {
    match state {
        2 => (LightColor::Red, "Rot"),
        1 => (LightColor::Yellow, "Gelb"),
        4 => (LightColor::RedYellow, "Rot-Gelb"),
        8 => (LightColor::Green, "Grün"),
        32 => (LightColor::BlinkingYellow, "Blinkend"),
        _ => (LightColor::Off, "Aus"),
    }
}

pub fn approaching_light(semaphores: &[Semaphore], x: f64, z: f64, heading: f64, max: f64) -> Option<TrafficLight> {
    if semaphores.is_empty() || !heading.is_finite() {
        return None;
    }
    let rad = -heading * std::f64::consts::TAU;
    let (fx, fz) = (rad.sin(), -rad.cos());
    let mut best: Option<(f64, &Semaphore)> = None;
    for sem in semaphores {
        if sem.kind != 1 {
            continue;
        }
        let dx = sem.x as f64 - x;
        let dz = sem.z as f64 - z;
        let d2 = dx * dx + dz * dz;
        if d2 <= 0.0 || d2 > max * max {
            continue;
        }
        let dist = d2.sqrt();
        let dot = dx * fx + dz * fz;
        if dot < -2.0 {
            continue;
        }
        let sh = sem.heading as f64;
        if sh.is_finite() {
            let sr = -sh;
            if fx * sr.sin() + fz * -sr.cos() < 0.60 {
                continue;
            }
        }
        let lat = (-dx * fz + dz * fx).abs();
        let cos = dot / dist;
        let ok = if dist > 25.0 {
            cos >= 0.70 && lat <= 14f64.max(dist * 0.35)
        } else if dist > 10.0 {
            cos >= 0.45 && lat <= 14.0
        } else {
            lat <= 10.0
        };
        if ok && best.is_none_or(|(d, _)| dist < d) {
            best = Some((dist, sem));
        }
    }
    let (dist, sem) = best?;
    let (color, label) = parse_light(sem.state);
    Some(TrafficLight {
        color,
        label,
        distance: dist.round() as i32,
        time_remaining: (sem.time_remaining > 0.0).then(|| sem.time_remaining.round() as i32).filter(|t| *t > 0),
    })
}

pub fn draw_traffic_light(c: &Canvas, l: &TrafficLight, large: bool, w: f32, h: f32, blink: f32) {
    let (bw, lens, pad, gap, rad, border) = if large { (76.0, 44.0, 10.0, 10.0, 24.0, 2.5) } else { (58.0, 28.0, 8.0, 8.0, 18.0, 2.0) };
    let housing_h = pad * 2.0 + lens * 3.0 + gap * 2.0 + border * 2.0;
    let badge_h = if large { 24.0 } else { 30.0 };
    let total = housing_h + if large { 8.0 } else { 6.0 } + badge_h;
    let x0 = (w - bw) / 2.0;
    let y0 = ((h - total) / 2.0).max(1.0);
    let chassis = Color::rgb(0x20, 0x22, 0x27);
    let edge = Color::rgb(0x33, 0x37, 0x42);
    c.rrect(x0, y0, bw, housing_h, rad, chassis);
    c.stroke_rrect(x0, y0, bw, housing_h, rad, border, edge, false);
    let red_on = matches!(l.color, LightColor::Red | LightColor::RedYellow);
    let yellow_on = matches!(l.color, LightColor::Yellow | LightColor::RedYellow | LightColor::BlinkingYellow);
    let green_on = l.color == LightColor::Green;
    let lenses = [
        (Color::rgb(0xef, 0x44, 0x44), Color::rgb(0xfe, 0xca, 0xca), red_on, 1.0),
        (Color::rgb(0xea, 0xb3, 0x08), Color::rgb(0xfe, 0xf0, 0x8a), yellow_on, if l.color == LightColor::BlinkingYellow { 0.5 + 0.5 * blink } else { 1.0 }),
        (Color::rgb(0x22, 0xc5, 0x5e), Color::rgb(0xbb, 0xf7, 0xd0), green_on, 1.0),
    ];
    let cx = x0 + bw / 2.0;
    for (i, (col, ring, on, pulse)) in lenses.iter().enumerate() {
        let cy = y0 + border + pad + lens / 2.0 + i as f32 * (lens + gap);
        let r = lens / 2.0;
        if *on {
            for k in 1..=4 {
                c.circle(cx, cy, r + k as f32 * 3.0, col.alpha(0.12 * pulse / k as f32));
            }
            c.circle(cx, cy, r, col.alpha(*pulse));
            c.stroke_circle(cx, cy, r - 1.0, 2.0, ring.alpha(*pulse));
        } else {
            c.circle(cx, cy, r, col.alpha(0.25));
            c.stroke_circle(cx, cy, r - 0.5, 1.0, col.alpha(0.4));
        }
    }
    let by = y0 + housing_h + if large { 8.0 } else { 6.0 };
    c.rrect(x0, by, bw, badge_h, 12.0, chassis);
    c.stroke_rrect(x0, by, bw, badge_h, 12.0, 1.0, edge, false);
    let state_col = if red_on {
        Color::rgb(0xf8, 0x71, 0x71)
    } else if green_on {
        Color::rgb(0x34, 0xd3, 0x99)
    } else if yellow_on {
        Color::rgb(0xfb, 0xbf, 0x24)
    } else {
        Color::rgb(0xa1, 0xa1, 0xaa)
    };
    let state = match l.time_remaining {
        Some(t) => format!("{t}s"),
        None => l.label.to_string(),
    };
    let dist = format!("{}m", l.distance);
    let sf = Font::new(Family::Mono, 800, 12.0);
    if large {
        let df = Font::new(Family::Mono, 800, 12.0);
        let dot = Font::new(Family::Mono, 800, 10.0);
        let sw = c.g.text_width(&state, &sf);
        let dw = c.g.text_width(&dist, &df);
        let ow = c.g.text_width("•", &dot);
        let total = sw + 4.0 + ow + 4.0 + dw;
        let mut x = cx - total / 2.0;
        let base = by + badge_h / 2.0 + 4.0;
        x += c.label(&state, &sf, x, base, 0.0, state_col) + 4.0;
        x += c.label("•", &dot, x, base, 0.0, Color::rgb(0x71, 0x71, 0x7a)) + 4.0;
        c.label(&dist, &df, x, base, 0.0, Color::rgb(0xe4, 0xe4, 0xe7));
    } else {
        let sw = c.g.text_width(&state, &sf);
        c.label(&state, &sf, cx - sw / 2.0, by + 4.0 + 9.0, 0.0, state_col);
        let df = Font::new(Family::Mono, 700, 9.0);
        let dw = c.g.text_width(&dist, &df);
        c.label(&dist, &df, cx - dw / 2.0, by + 4.0 + 12.0 + 2.0 + 7.0, 0.0, Color::rgb(0xd4, 0xd4, 0xd8));
    }
}

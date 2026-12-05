//! Der Tacho gezeichnet wie src/components/tacho/TachoCluster.tsx (1280 × 480, sechs Designs). Winkel wie dort:
//! 0° = oben, im Uhrzeigersinn. Karte und 3D-Ansicht zeichnet `scene3d` (Direct3D), sie liegen hier unter den Uhren.

use super::nav::{Dir, Instruction, Kind};
use crate::native_gfx::{Canvas, Color, Family, Font, Image, PathMode};
use crate::logic::TrafficLight;

pub const W: f32 = 1280.0;
pub const H: f32 = 480.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Design {
    Gt,
    Zeiger,
    Werksuhr,
    Ziffer,
    Kombi,
    Fahrerhaus,
}

impl Design {
    pub fn parse(s: &str) -> Design {
        match s {
            "zeiger" | "scania" => Design::Zeiger,
            "werksuhr" | "classic" => Design::Werksuhr,
            "ziffer" => Design::Ziffer,
            "kombi" => Design::Kombi,
            "fahrerhaus" => Design::Fahrerhaus,
            _ => Design::Gt,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Widget {
    Music,
    Map,
    Drive3d,
    Truck,
    Job,
    Clean,
}

impl Widget {
    pub fn parse(s: &str) -> Option<Widget> {
        Some(match s {
            "music" => Widget::Music,
            "map" => Widget::Map,
            "drive3d" => Widget::Drive3d,
            "truck" => Widget::Truck,
            "job" => Widget::Job,
            "clean" => Widget::Clean,
            _ => return None,
        })
    }
    fn label(self) -> &'static str {
        match self {
            Widget::Music => "Musik",
            Widget::Map => "Karte",
            Widget::Drive3d => "3D",
            Widget::Truck => "LKW",
            Widget::Job => "Auftrag",
            Widget::Clean => "Leer",
        }
    }
    /// Karte oder 3D-Ansicht (vollflächig hinter den Uhren, gezeichnet von `scene3d`)
    pub fn is_scene(self) -> bool {
        matches!(self, Widget::Map | Widget::Drive3d)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub design: Design,
    pub accent: Color,
    pub active: Widget,
    pub enabled: Vec<Widget>,
    /// "auto" | "kmh" | "mph"
    pub unit: String,
    pub show_limit: bool,
    pub rpm_warning: bool,
    pub blinkers: bool,
    pub cruise: bool,
    /// Spurhaltewarnung (showLaneAssist)
    pub lane_assist: bool,
    pub brightness: f32,
    pub scale: f32,
    /// Karte: MapLibre-Zoomstufe (Spieltaste `mix dashmapzoom`)
    pub map_zoom: f32,
    /// Karte/3D: Kartenquelle (carPlayMapSource: auto, standard, promods, truckline, truckersmp)
    pub map_source: String,
    /// Karte: andere Fahrzeuge zeigen
    pub nearby: bool,
    /// 3D: beim Blinken den Außenspiegel einblenden (carPlayDrive3dMirrors)
    pub mirrors: bool,
    /// Trip auf 0 gestellt um (ms seit 1970, tripResetAt); neuer Wert = jetzt zurückstellen
    pub trip_reset_at: f64,
}

/// Was der Tacho aus der Telemetrie braucht
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Data {
    pub connected: bool,
    pub ats: bool,
    pub speed: f32,
    pub speed_limit: f32,
    pub cruise: f32,
    pub rpm: f32,
    pub gear: i32,
    pub fuel: f32,
    pub fuel_range: f32,
    pub avg_consumption: f32,
    pub nav_distance: f32,
    pub nav_time: f32,
    pub wear_truck: f32,
    pub cargo: String,
    pub cargo_mass: f32,
    pub source: String,
    pub dest: String,
    pub dest_company: String,
    pub income: u64,
    pub game_minutes: Option<i64>,
    pub blinker_left: bool,
    pub blinker_right: bool,
    pub low: bool,
    pub high: bool,
    pub wipers: bool,
    pub park: bool,
    pub fuel_warn: bool,
    pub oil: bool,
    pub water: bool,
    pub air: bool,
    pub air_emergency: bool,
    pub battery: bool,
    pub adblue: bool,
    pub electric: bool,
    pub engine: bool,
    /// Trip-Kilometer (auf 0,1 km gerundet); None ohne Kilometerstand
    pub trip: Option<f32>,
}

// ── Meldungen vom Lkw ────────────────────────────────────────────────────────────────────────────────────────────
// Wie im Serien-Cockpit: eine neue Störung erscheint groß in der Mitte (Symbol, Text, was zu tun ist) und bleibt
// danach als Kontrollleuchte oben stehen. Die gefährlichen (Bremsdruck kritisch, Feststellbremse beim Fahren)
// bleiben in der Mitte, solange sie anliegen. Gleiche Liste in src/components/tacho/truckAlerts.ts.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Alert {
    AirEmergency,
    Air,
    ParkMoving,
    Oil,
    Water,
    Battery,
    Adblue,
    Fuel,
    Damage,
}

impl Alert {
    /// Nach Dringlichkeit
    pub const ALL: [Alert; 9] =
        [Alert::AirEmergency, Alert::Air, Alert::ParkMoving, Alert::Oil, Alert::Water, Alert::Battery, Alert::Adblue, Alert::Fuel, Alert::Damage];

    pub fn active(self, d: &Data) -> bool {
        if !d.connected || !d.electric {
            return false;
        }
        match self {
            Alert::AirEmergency => d.air_emergency,
            Alert::Air => d.air && !d.air_emergency,
            Alert::ParkMoving => d.park && d.speed.abs() > 3.0,
            // Öldruck und Ladekontrolle leuchten bei stehendem Motor immer (Zündung an): erst mit Motor eine Störung
            Alert::Oil => d.oil && d.engine,
            Alert::Water => d.water,
            Alert::Battery => d.battery && d.engine,
            Alert::Adblue => d.adblue,
            Alert::Fuel => d.fuel_warn,
            Alert::Damage => d.wear_truck >= 25.0,
        }
    }

    /// Bleibt in der Mitte, solange sie anliegt
    pub fn sticky(self) -> bool {
        matches!(self, Alert::AirEmergency | Alert::ParkMoving)
    }

    fn red(self) -> bool {
        !matches!(self, Alert::Adblue | Alert::Fuel | Alert::Damage)
    }

    fn color(self) -> Color {
        if self.red() { RED } else { AMBER }
    }

    fn icon(self) -> &'static str {
        match self {
            Alert::AirEmergency | Alert::Air => "brake",
            Alert::ParkMoving => "park",
            Alert::Oil => "oil",
            Alert::Water => "temp",
            Alert::Battery => "battery",
            Alert::Adblue => "adblue",
            Alert::Fuel => "fuel",
            Alert::Damage => "wrench",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Alert::AirEmergency => "Bremsdruck kritisch",
            Alert::Air => "Bremsdruck zu niedrig",
            Alert::ParkMoving => "Feststellbremse angezogen",
            Alert::Oil => "Öldruck zu niedrig",
            Alert::Water => "Kühlmittel zu heiß",
            Alert::Battery => "Batteriespannung niedrig",
            Alert::Adblue => "AdBlue-Reserve",
            Alert::Fuel => "Kraftstoff-Reserve",
            Alert::Damage => "Lkw beschädigt",
        }
    }

    fn hint(self, d: &Data, u: &Units) -> String {
        match self {
            Alert::AirEmergency => "Sofort sicher anhalten".into(),
            Alert::Air => {
                if d.speed.abs() > 3.0 { "Vorsichtig bremsen, Druck baut sich auf".into() } else { "Warten, bis der Druck aufgebaut ist".into() }
            }
            Alert::ParkMoving => "Feststellbremse lösen".into(),
            Alert::Oil => "Motor abstellen".into(),
            Alert::Water => "Motor schonen, bald anhalten".into(),
            Alert::Battery => "Lichtmaschine prüfen lassen".into(),
            Alert::Adblue => "Bald nachfüllen".into(),
            Alert::Fuel => {
                if u.range > 0.0 { format!("Reichweite {} {}", de_int(u.range), u.dist_unit) } else { "Bald tanken".into() }
            }
            Alert::Damage => format!("Zustand {} % · Werkstatt aufsuchen", (100.0 - d.wear_truck.round()).max(0.0) as i32),
        }
    }
}

/// Meldung in der Mitte: Symbol, Text, Hinweis (eingeblendet über `k` 0..1)
fn message(c: &Canvas, f: &Frame, th: &Theme, u: &Units, a: Alert, k: f32, x: f32, y: f32, w: f32, h: f32) {
    let k = k.clamp(0.0, 1.0);
    let lift = (1.0 - k) * 10.0;
    let size = 64.0;
    let total = size + 18.0 + 30.0 + 12.0 + 18.0;
    let top = y + (h - total) / 2.0 + lift;
    let col = a.color().alpha(k);
    if let Some((_, paths)) = TELLTALES.iter().find(|(n, _)| *n == a.icon()) {
        for p in *paths {
            c.svg_path(p, 24.0, x + w / 2.0 - size / 2.0, top, size, PathMode::Stroke(1.6), col);
        }
    }
    let title = Font::new(th.font, 600, 30.0);
    if let Some(t) = c.g.layout(a.title(), &title, w - 20.0, 1) {
        c.text(&t, x + w / 2.0 - t.width / 2.0, top + size + 18.0 + 30.0 * 0.8, th.fg.alpha(k));
    }
    let hint = Font::new(th.font, 400, 16.0);
    if let Some(t) = c.g.layout(&a.hint(f.d, u), &hint, w - 20.0, 1) {
        c.text(&t, x + w / 2.0 - t.width / 2.0, top + size + 18.0 + 30.0 + 12.0 + 16.0 * 0.85, th.dim.alpha(k));
    }
}

/// Spurhaltewarnung in der Mitte: zwei Fahrbahnlinien, die überfahrene pulsiert orange, der Lkw ist zu ihr versetzt
fn lane_message(c: &Canvas, f: &Frame, th: &Theme, x: f32, y: f32, w: f32, h: f32) {
    let left = f.lane.0 > 0.0;
    let pulse = f.lane.0.max(f.lane.1).clamp(0.0, 1.0);
    let size = 64.0;
    let total = size + 18.0 + 30.0 + 12.0 + 18.0;
    let top = y + (h - total) / 2.0;
    let ix = x + w / 2.0 - size / 2.0;
    let (warn, calm) = (LANE.alpha(0.25 + 0.75 * pulse), th.dim);
    let (lc, rc) = if left { (warn, calm) } else { (calm, warn) };
    c.svg_path("M3 21 7 3", 24.0, ix, top, size, PathMode::Stroke(2.2), lc);
    c.svg_path("M21 21 17 3", 24.0, ix, top, size, PathMode::Stroke(2.2), rc);
    let truck: [&str; 2] = if left { ["M7.5 18h5v-8h-5z", "M8.5 10V8h3v2"] } else { ["M11.5 18h5v-8h-5z", "M12.5 10V8h3v2"] };
    for p in truck {
        c.svg_path(p, 24.0, ix, top, size, PathMode::Stroke(1.6), th.fg);
    }
    let title = Font::new(th.font, 600, 30.0);
    if let Some(t) = c.g.layout("Spur verlassen", &title, w - 20.0, 1) {
        c.text(&t, x + w / 2.0 - t.width / 2.0, top + size + 18.0 + 30.0 * 0.8, th.fg);
    }
    let hint = Font::new(th.font, 400, 16.0);
    let text = if left { "Linie links ohne Blinker überfahren" } else { "Linie rechts ohne Blinker überfahren" };
    if let Some(t) = c.g.layout(text, &hint, w - 20.0, 1) {
        c.text(&t, x + w / 2.0 - t.width / 2.0, top + size + 18.0 + 30.0 + 12.0 + 16.0 * 0.85, th.dim);
    }
}

pub struct Media {
    pub title: String,
    pub artist: String,
    pub source: String,
    pub playing: bool,
    pub progress_ms: i64,
    pub duration_ms: i64,
    pub cover: Option<std::sync::Arc<Image>>,
}

pub struct Frame<'a> {
    pub d: &'a Data,
    pub s: &'a Settings,
    pub media: Option<&'a Media>,
    pub nav: &'a Instruction,
    pub has_nav: bool,
    pub light: Option<&'a TrafficLight>,
    pub spot: (f32, f32),
    /// Spurhaltewarnung links/rechts (0..1, pulsiert)
    pub lane: (f32, f32),
    /// Geglättete Anzeige (Zeiger gleiten wie im CSS 260 ms zum neuen Wert)
    pub speed_s: f32,
    pub rpm_s: f32,
    /// 0..1: Mitte nach einem Wechsel einblenden
    pub widget_in: f32,
    /// Meldung vom Lkw in der Mitte und wie weit sie eingeblendet ist (0..1)
    pub message: Option<(Alert, f32)>,
    /// Karte oder 3D-Ansicht (Bild und was darüber gehört)
    pub scene: Option<SceneLayer<'a>>,
}

#[derive(Clone, Copy)]
pub struct SceneLayer<'a> {
    pub bgra: &'a [u8],
    pub w: u32,
    pub h: u32,
    pub out: &'a crate::scene3d::Output,
    pub map: bool,
}

/// Wo Karte und 3D-Ansicht liegen (x, Breite; oben 66, Höhe 370) und wie sie zu den Uhren hin ausblenden:
/// Stufen der Maske in Anteilen der Breite (deckend zwischen b und c; davor/danach weich zu 0)
pub const SCENE_TOP: f32 = 66.0;
pub const SCENE_H: u32 = 370;
pub fn scene_rect(d: Design) -> (f32, u32, [f32; 4]) {
    match d {
        Design::Ziffer => (0.0, 1280, [0.26, 0.38, 0.62, 0.74]),
        Design::Kombi => (540.0, 740, [0.0, 0.16, 1.0, 1.0]),
        _ => (0.0, 1280, [0.22, 0.35, 0.65, 0.78]),
    }
}

/// Was über Karte/3D-Ansicht gehört: Symbole, Blitzer, Namen, Fahrzeuge (Karte) bzw. Abstand und Spiegel (3D)
fn scene_marks(c: &mut Canvas, f: &Frame, l: &SceneLayer, x0: f32, w: f32, m: [f32; 4]) {
    let accent = f.s.accent;
    if l.map {
        crate::scene3d::marks::draw(c, l.out, x0, SCENE_TOP, accent);
    } else {
        if let Some((x, y, gap)) = l.out.lead {
            if l.out.mirror == 0 {
                let font = Font::new(Family::Inter, 600, 13.0);
                let text = format!("{gap} m");
                let tw = c.g.text_width(&text, &font);
                let (bw, bh) = (tw + 16.0, 23.0);
                let (bx, by) = (x0 + x - bw / 2.0, SCENE_TOP + y - bh);
                c.rrect(bx, by, bw, bh, 5.0, accent);
                c.text_at(&text, &font, bx + 8.0, by + 16.0, 0.0, Color::rgb(0x0b, 0x0c, 0x0e));
            }
        }
        if l.out.mirror != 0 {
            let font = Font::new(Family::Inter, 600, 12.0).tracked(0.08);
            let text = if l.out.mirror < 0 { "SPIEGEL LINKS" } else { "SPIEGEL RECHTS" };
            let tw = c.g.text_width(text, &font);
            let (bw, bh) = (tw + 18.0, 24.0);
            let bx = if l.out.mirror < 0 { x0 + w * m[1] + 14.0 } else { x0 + w * m[2] - 14.0 - bw };
            c.rrect(bx, SCENE_TOP + 12.0, bw, bh, 5.0, Color::rgba(11, 12, 14, 0.8));
            c.stroke_rrect(bx, SCENE_TOP + 12.0, bw, bh, 5.0, 1.0, Color::rgba(255, 255, 255, 0.18), false);
            c.text_at(text, &font, bx + 9.0, SCENE_TOP + 12.0 + 16.5, 0.0, Color::rgb(0xf4, 0xf4, 0xf5));
        }
    }
}

/// Karte/3D-Ansicht unter die Uhren: Bild, Symbole, weiches Ausblenden, Scheiben hinter den Uhren
fn scene_layer(c: &mut Canvas, f: &Frame, th: &Theme, l: &SceneLayer) {
    let (x0, w, m) = scene_rect(f.s.design);
    c.frame(0x5ce7e, l.bgra, l.w, l.h, x0, SCENE_TOP);
    let (w, hh) = (w as f32, l.h as f32);
    c.clipped(x0, SCENE_TOP, w, hh, |c| scene_marks(c, f, l, x0, w, m));
    // Zu den Uhren hin in die Hintergrundfarbe ausblenden (4-px-Streifen)
    let step = 4.0;
    let mut x = 0.0;
    while x < w {
        let p = (x + step / 2.0) / w;
        let a = if p < m[0] {
            1.0
        } else if p < m[1] {
            1.0 - (p - m[0]) / (m[1] - m[0]).max(1e-6)
        } else if p <= m[2] {
            0.0
        } else if p < m[3] {
            (p - m[2]) / (m[3] - m[2]).max(1e-6)
        } else {
            1.0
        };
        if a > 0.0 {
            c.rect(x0 + x, SCENE_TOP, step, hh, th.bg.alpha(a));
        }
        x += step;
    }
    // Scheiben hinter den Uhren (die Karte läuft nicht unter die Skalen)
    let disks: &[(f32, f32, f32)] = match f.s.design {
        Design::Gt => &[(210.0, 262.0, 186.0), (1070.0, 262.0, 186.0)],
        Design::Zeiger => &[(215.0, 258.0, 191.0), (1065.0, 258.0, 191.0)],
        Design::Fahrerhaus => &[(225.0, 262.0, 196.0), (1055.0, 262.0, 196.0)],
        _ => &[],
    };
    for &(cx, cy, r) in disks {
        c.circle(cx, cy, r, th.bg);
    }
}

// ── Farben ───────────────────────────────────────────────────────────────────────────────────────────────────────

struct Theme {
    bg: Color,
    fg: Color,
    dim: Color,
    faint: Color,
    line: Color,
    font: Family,
    num: Family,
}

fn theme(d: Design) -> Theme {
    let h = |s: &str| Color::hex(s).unwrap_or(Color::rgb(0, 0, 0));
    match d {
        Design::Gt => Theme { bg: Color::rgb(0, 0, 0), fg: h("#eceef0"), dim: h("#8b9199"), faint: h("#43474e"), line: h("#25282d"), font: Family::Inter, num: Family::Inter },
        Design::Zeiger => Theme { bg: Color::rgb(0, 0, 0), fg: h("#eef0f2"), dim: h("#8a9098"), faint: h("#40444b"), line: h("#2a2d33"), font: Family::Inter, num: Family::Inter },
        Design::Werksuhr => Theme { bg: Color::rgb(0, 0, 0), fg: h("#f1f1f1"), dim: h("#8e9399"), faint: h("#45494f"), line: h("#2c2e33"), font: Family::Barlow, num: Family::Condensed },
        Design::Ziffer => Theme { bg: Color::rgb(0, 0, 0), fg: h("#efeff0"), dim: h("#878c93"), faint: h("#40444a"), line: h("#26282c"), font: Family::Inter, num: Family::Inter },
        Design::Kombi => Theme { bg: Color::rgb(0, 0, 0), fg: h("#eceef0"), dim: h("#878d95"), faint: h("#41454c"), line: h("#26292e"), font: Family::Barlow, num: Family::Barlow },
        Design::Fahrerhaus => Theme { bg: Color::rgb(0, 0, 0), fg: h("#f2f3f5"), dim: h("#8a9097"), faint: h("#41454b"), line: h("#2a2d33"), font: Family::RobotoCond, num: Family::RobotoCond },
    }
}

const RED: Color = Color::rgb(0xef, 0x44, 0x44);
const AMBER: Color = Color::rgb(0xf5, 0xa5, 0x24);
/// Spurhaltewarnung in der Mitte (orange)
const LANE: Color = Color::rgb(0xf9, 0x73, 0x16);
const GREEN: Color = Color::rgb(0x3c, 0xcf, 0x6e);
const ECO: Color = Color::rgb(0x3f, 0x9a, 0x5f);
const REDZONE: Color = Color::rgb(0xc4, 0x45, 0x3c);
const RPM_MAX: f32 = 2500.0;

fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

fn polar(cx: f32, cy: f32, r: f32, deg: f32) -> (f32, f32) {
    let a = (deg - 90.0).to_radians();
    (cx + r * a.cos(), cy + r * a.sin())
}

fn rotate((x, y): (f32, f32), cx: f32, cy: f32, deg: f32) -> (f32, f32) {
    let a = deg.to_radians();
    let (dx, dy) = (x - cx, y - cy);
    (cx + dx * a.cos() - dy * a.sin(), cy + dx * a.sin() + dy * a.cos())
}

fn de_int(n: f32) -> String {
    let v = n.round() as i64;
    let s = v.abs().to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(ch);
    }
    if v < 0 {
        format!("-{out}")
    } else {
        out
    }
}

fn format_eta(seconds: f32) -> String {
    if !seconds.is_finite() || seconds <= 0.0 {
        return "--:--".into();
    }
    let total = (seconds / 60.0).round() as i64;
    let (h, m) = (total / 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02} h")
    } else {
        format!("{m} min")
    }
}

fn format_duration(ms: i64) -> String {
    if ms <= 0 {
        return "0:00".into();
    }
    let t = ms / 1000;
    let (h, m, s) = (t / 3600, (t % 3600) / 60, t % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

fn gear_label(g: i32) -> String {
    match g {
        g if g > 0 => format!("D{g}"),
        g if g < 0 => format!("R{}", -g),
        _ => "N".into(),
    }
}

/// Text wie SVG <text>: x, Grundlinie y, Ausrichtung, Größe, Gewicht, Zeichenabstand (px)
fn svg_text(c: &Canvas, s: &str, fam: Family, x: f32, y: f32, anchor: f32, size: f32, weight: u16, spacing: f32, col: Color) -> f32 {
    let f = Font::new(fam, weight, size).tracked(spacing / size);
    c.text_at(s, &f, x, y, anchor, col)
}

// ── Einheiten ────────────────────────────────────────────────────────────────────────────────────────────────────

struct Units {
    mph: bool,
    speed_unit: &'static str,
    dist_unit: &'static str,
    speed: i32,
    limit: i32,
    cruise: i32,
    range: f32,
    nav_dist: f32,
    /// geglättet, in Anzeige-Einheit
    speed_s: f32,
}

fn units(f: &Frame) -> Units {
    let mph = f.s.unit == "mph" || (f.s.unit == "auto" && f.d.ats);
    let mul = if mph { 0.621371 } else { 1.0 };
    Units {
        mph,
        speed_unit: if mph { "mph" } else { "km/h" },
        dist_unit: if mph { "mi" } else { "km" },
        speed: (f.d.speed * mul).round().max(0.0) as i32,
        limit: if f.d.speed_limit > 0.0 { (f.d.speed_limit * mul).round() as i32 } else { 0 },
        cruise: if f.d.cruise > 0.0 { (f.d.cruise * mul).round() as i32 } else { 0 },
        range: if f.d.fuel_range > 0.0 { (f.d.fuel_range * mul).round() } else { 0.0 },
        nav_dist: if f.d.nav_distance > 0.0 { f.d.nav_distance / 1000.0 * mul } else { 0.0 },
        speed_s: (f.speed_s * mul).max(0.0),
    }
}

struct Scale {
    max: f32,
    minor: f32,
    major: f32,
    label: f32,
}

fn speed_scale(mph: bool, fine: bool, truck: bool) -> Scale {
    if truck {
        return if mph { Scale { max: 80.0, minor: 5.0, major: 10.0, label: 10.0 } } else { Scale { max: 125.0, minor: 5.0, major: 10.0, label: 20.0 } };
    }
    if mph {
        return Scale { max: 90.0, minor: 5.0, major: 10.0, label: 10.0 };
    }
    if fine {
        Scale { max: 140.0, minor: 5.0, major: 10.0, label: 20.0 }
    } else {
        Scale { max: 140.0, minor: 10.0, major: 20.0, label: 20.0 }
    }
}

// ── Bausteine ────────────────────────────────────────────────────────────────────────────────────────────────────

fn arc(c: &Canvas, cx: f32, cy: f32, r: f32, a: f32, b: f32, col: Color, w: f32) {
    c.arc_ex(cx, cy, r, a - 90.0, b - 90.0, w, col, false);
}

fn value_arc(c: &Canvas, cx: f32, cy: f32, r: f32, a0: f32, a1: f32, frac: f32, col: Color, w: f32) {
    let f = clamp01(frac);
    if f > 0.001 {
        arc(c, cx, cy, r, a0, a0 + (a1 - a0) * f, col, w);
    }
}

struct Ticks {
    cx: f32,
    cy: f32,
    r: f32,
    a0: f32,
    a1: f32,
    max: f32,
    minor: f32,
    major: f32,
    l_min: f32,
    l_maj: f32,
    w_min: f32,
    w_maj: f32,
    c_min: Color,
    c_maj: Color,
    label: f32,
    lr: f32,
    fs: f32,
    c_lab: Color,
    hundreds: bool,
    weight: u16,
}

fn ticks(c: &Canvas, o: &Ticks, fam: Family) {
    let n = (o.max / o.minor).round() as i32;
    for i in 0..=n {
        let v = i as f32 * o.minor;
        let d = o.a0 + (o.a1 - o.a0) * v / o.max;
        let maj = ((v / o.major) - (v / o.major).round()).abs() < 1e-4;
        let (x1, y1) = polar(o.cx, o.cy, o.r, d);
        let (x2, y2) = polar(o.cx, o.cy, o.r - if maj { o.l_maj } else { o.l_min }, d);
        c.line(x1, y1, x2, y2, if maj { o.w_maj } else { o.w_min }, if maj { o.c_maj } else { o.c_min }, false);
        if o.label > 0.0 && o.fs > 0.0 && ((v / o.label) - (v / o.label).round()).abs() < 1e-4 {
            let (lx, ly) = polar(o.cx, o.cy, o.lr, d);
            let txt = if o.hundreds { format!("{}", (v / 100.0).round() as i32) } else { format!("{}", v.round() as i32) };
            svg_text(c, &txt, fam, lx, ly + o.fs * 0.36, 0.5, o.fs, o.weight, 0.0, o.c_lab);
        }
    }
}

fn needle(c: &Canvas, cx: f32, cy: f32, deg: f32, len: f32, tail: f32, w: f32, col: Color) {
    let pts = [(cx - w / 2.0, cy + tail), (cx + w / 2.0, cy + tail), (cx + w * 0.2, cy - len), (cx - w * 0.2, cy - len)];
    let r: Vec<(f32, f32)> = pts.iter().map(|p| rotate(*p, cx, cy, deg)).collect();
    c.polygon(&r, col);
}

fn pointer_bar(c: &Canvas, cx: f32, cy: f32, r1: f32, r2: f32, deg: f32, col: Color, w: f32) {
    let a = rotate((cx, cy - r1), cx, cy, deg);
    let b = rotate((cx, cy - r2), cx, cy, deg);
    c.line(a.0, a.1, b.0, b.1, w, col, false);
}

fn radial_mark(c: &Canvas, cx: f32, cy: f32, r1: f32, r2: f32, deg: f32, col: Color, w: f32) {
    let (a, b) = (polar(cx, cy, r1, deg), polar(cx, cy, r2, deg));
    c.line(a.0, a.1, b.0, b.1, w, col, false);
}

fn cruise_bug(c: &Canvas, cx: f32, cy: f32, r: f32, deg: f32, col: Color) {
    c.polygon(&[polar(cx, cy, r, deg), polar(cx, cy, r + 11.0, deg - 2.6), polar(cx, cy, r + 11.0, deg + 2.6)], col);
}

fn limit_sign(c: &Canvas, x: f32, y: f32, r: f32, v: i32) {
    c.circle(x, y, r, Color::rgb(255, 255, 255));
    let sw = r * 0.2;
    c.stroke_circle(x, y, r - sw / 2.0 + sw / 2.0, sw, Color::hex("#d7262e").unwrap());
    svg_text(c, &v.to_string(), Family::Condensed, x, y + r * 0.34, 0.5, r * 0.92, 700, 0.0, Color::rgb(0x11, 0x11, 0x11));
}

fn seg_bar(c: &Canvas, th: &Theme, cx: f32, y: f32, pct: f32, on: Color, label: &str) {
    let lit = (clamp01(pct) * 8.0).round() as i32;
    svg_text(c, label, th.font, cx - 50.0, y + 9.0, 1.0, 12.0, 400, 0.0, th.dim);
    for i in 0..8 {
        c.rect(cx - 42.0 + i as f32 * 11.0, y, 9.0, 9.0, if i < lit { on } else { Color::hex("#25282d").unwrap() });
    }
}

const TELLTALES: &[(&str, &[&str])] = &[
    ("low", &["M14 5c4.5 0 7 3.2 7 7s-2.5 7-7 7c-1.2 0-1.8-2.8-1.8-7S12.8 5 14 5z", "M10 8.5 3 10.5M10 12 3 14M10 15.5 3 17.5"]),
    ("high", &["M14 5c4.5 0 7 3.2 7 7s-2.5 7-7 7c-1.2 0-1.8-2.8-1.8-7S12.8 5 14 5z", "M10 8H3M10 12H3M10 16H3"]),
    ("park", &["M5 12a7 7 0 1 0 14 0a7 7 0 1 0 -14 0", "M10 15.5v-7h2.6a2 2 0 0 1 0 4H10", "M4.5 6.5a8.5 8.5 0 0 0 0 11M19.5 6.5a8.5 8.5 0 0 1 0 11"]),
    ("fuel", &["M5 20V5.5A1.5 1.5 0 0 1 6.5 4h6A1.5 1.5 0 0 1 14 5.5V20M3.5 20h12M7 8h5M14 10h2a1.5 1.5 0 0 1 1.5 1.5V16a1.5 1.5 0 0 0 3 0V8l-3-3"]),
    ("warn", &["M12 4 21 19H3z", "M12 10v4M12 16.5v.5"]),
    ("wipers", &["M4 18a11 11 0 0 1 16 0", "M12 18 7 9M12 18l5-9"]),
    ("cruise", &["M4 17a8 8 0 1 1 16 0", "M12 17l4.5-5"]),
    // Bremse: Kreis mit Ausrufezeichen zwischen zwei Bögen
    ("brake", &["M5 12a7 7 0 1 0 14 0a7 7 0 1 0 -14 0", "M12 8v4.5M12 15.5v.5", "M4.5 6.5a8.5 8.5 0 0 0 0 11M19.5 6.5a8.5 8.5 0 0 1 0 11"]),
    // Ölkanne mit Tropfen
    ("oil", &["M6 10h9l6-3-5 8H6z", "M9 10V8h3v2", "M6 12H3v-2l3 1", "M21 13.5C21 13.5 20 14.7 20 15.5a1 1 0 0 0 2 0C22 14.7 21 13.5 21 13.5z"]),
    // Thermometer über Wellen
    ("temp", &["M13.5 13.5V4.5a1.5 1.5 0 0 0-3 0v9a3.2 3.2 0 1 0 3 0z", "M15.5 6.5h2.5M15.5 9.5h2.5", "M3 21c1.5 0 1.5-1 3-1s1.5 1 3 1M15 21c1.5 0 1.5-1 3-1s1.5 1 3 1"]),
    ("battery", &["M3.5 8h17v11h-17z", "M7 8V6h2.5v2M14.5 8V6H17v2", "M6.5 13.5h3.5M14 13.5h3.5M15.75 11.75v3.5"]),
    // AdBlue: Tropfen mit Welle
    ("adblue", &["M12 3.5C12 3.5 18 10 18 14a6 6 0 0 1-12 0C6 10 12 3.5 12 3.5z", "M9 14.5c1 .8 2 .8 3 0c1-.8 2-.8 3 0"]),
    ("wrench", &["M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.77-3.77a6 6 0 0 1-7.94 7.94l-6.91 6.91a2.12 2.12 0 0 1-3-3l6.91-6.91a6 6 0 0 1 7.94-7.94l-3.76 3.76z"]),
];

fn icon(c: &Canvas, k: &str, x: f32, y: f32, size: f32, col: Color) {
    if let Some((_, paths)) = TELLTALES.iter().find(|(n, _)| *n == k) {
        for p in *paths {
            c.svg_path(p, 24.0, x, y, size, PathMode::Stroke(1.8), col);
        }
    }
}

fn blinker(c: &Canvas, left: bool, x: f32, y: f32, on: bool, off: Color) {
    let d = if left { "M1 11 10 2v5h15v8H10v5z" } else { "M27 11 18 2v5H3v8h15v5z" };
    let size = 34.0;
    if on {
        c.svg_path(d, 28.0, x, y, size, PathMode::Fill, GREEN);
    }
    c.svg_path(d, 28.0, x, y, size, PathMode::Stroke(1.5), if on { GREEN } else { off });
}

fn top_bar(c: &Canvas, f: &Frame, th: &Theme, u: &Units) {
    let d = f.d;
    if f.s.blinkers {
        blinker(c, true, 392.0, 17.0, d.blinker_left, th.faint);
        blinker(c, false, 854.0, 17.0, d.blinker_right, th.faint);
    }
    let mut active: Vec<(&str, Color)> = Vec::new();
    // Störungen zuerst (Feststellbremse und Tank haben ihre eigene Leuchte)
    for a in Alert::ALL {
        if a.active(d) && !matches!(a, Alert::ParkMoving | Alert::Fuel) && !active.iter().any(|(k, _)| *k == a.icon()) {
            active.push((a.icon(), a.color()));
        }
    }
    if d.park {
        active.push(("park", RED));
    }
    if d.fuel_warn {
        active.push(("fuel", AMBER));
    }
    if d.low {
        active.push(("low", GREEN));
    }
    if d.high {
        active.push(("high", Color::hex("#4c8dff").unwrap()));
    }
    if d.wipers {
        active.push(("wipers", Color::hex("#7dd3fc").unwrap()));
    }
    active.truncate(4);
    let mut x = 590.0 - active.len() as f32 * 38.0 + 10.0;
    for (k, col) in &active {
        icon(c, k, x, 19.0, 28.0, *col);
        x += 38.0;
    }
    let clock = d.game_minutes.map(|m| {
        let m = m.rem_euclid(1440);
        format!("{:02}:{:02}", m / 60, m % 60)
    });
    svg_text(c, clock.as_deref().unwrap_or("--:--"), th.font, 640.0, 44.0, 0.5, 27.0, 500, 0.0, th.fg);
    if f.s.cruise && u.cruise > 0 {
        icon(c, "cruise", 694.0, 20.0, 26.0, f.s.accent);
        svg_text(c, &u.cruise.to_string(), th.font, 726.0, 43.0, 0.0, 22.0, 600, 0.0, f.s.accent);
    }
}

fn bottom_bar(c: &Canvas, f: &Frame, th: &Theme, u: &Units) {
    let font = |w: u16| Font::new(th.font, w, 15.0);
    // feste Spalten: Tank, Verbrauch, Trip (springen nicht, wenn sich die Breite einer Zahl ändert)
    let x = 40.0 + c.text_at("Tank ", &font(400), 40.0, 464.0, 0.0, th.dim);
    c.text_at(&format!("{} L", de_int(f.d.fuel)), &font(400), x, 464.0, 0.0, th.fg);
    if f.d.avg_consumption > 0.0 {
        let s = format!("{:.1}", f.d.avg_consumption * 100.0).replace('.', ",");
        c.text_at(&format!("Ø {s} L/100 km"), &font(400), 150.0, 464.0, 0.0, th.dim);
    }
    if let Some(trip) = f.d.trip {
        let v = trip * if u.mph { 0.621371 } else { 1.0 };
        let tenths = (v as f64 * 10.0 + 1e-3).floor() as i64;
        let s = format!("{},{} {}", de_int((tenths / 10) as f32), tenths % 10, u.dist_unit);
        let x = 292.0 + c.text_at("Trip ", &font(400), 292.0, 464.0, 0.0, th.dim);
        c.text_at(&s, &font(400), x, 464.0, 0.0, th.fg);
    }
    // rechtsbündig: Teile von rechts nach links
    let parts: Vec<(String, Color)> = if f.has_nav && u.nav_dist > 0.0 {
        vec![("Ziel in ".into(), th.dim), (format_eta(f.d.nav_time), th.fg), (format!(" · {} {}", de_int(u.nav_dist), u.dist_unit), th.dim)]
    } else {
        vec![("Reichweite ".into(), th.dim), (format!("{} {}", de_int(u.range), u.dist_unit), th.fg)]
    };
    let widths: Vec<f32> = parts.iter().map(|(s, _)| c.g.text_width(s, &font(400))).collect();
    let mut x = 1240.0 - widths.iter().sum::<f32>();
    for ((s, col), w) in parts.iter().zip(widths) {
        c.text_at(s, &font(400), x, 464.0, 0.0, *col);
        x += w;
    }
}

fn widget_tabs(c: &Canvas, f: &Frame, th: &Theme) {
    let font = Font::new(th.font, 400, 12.0).tracked(0.14).upper();
    let widths: Vec<f32> = f.s.enabled.iter().map(|w| c.g.text_width(w.label(), &font)).collect();
    let total = widths.iter().sum::<f32>() + 26.0 * (widths.len().saturating_sub(1)) as f32;
    let mut x = 440.0 + (400.0 - total) / 2.0;
    for (w, tw) in f.s.enabled.iter().zip(widths) {
        let active = *w == f.s.active;
        c.text_at(w.label(), &font, x, 446.0 + 13.0, 0.0, if active { th.fg } else { th.faint });
        if active {
            c.rect(x, 446.0 + 18.0 + 5.0 - 2.0, tw - 12.0 * 0.14, 2.0, f.s.accent);
        }
        x += tw + 26.0;
    }
}

// ── Navi ─────────────────────────────────────────────────────────────────────────────────────────────────────────

/// Abbiegesymbol (renderManeuverIcon in CarPlayNavOverlay.tsx)
fn maneuver_icon(c: &Canvas, kind: Kind, dir: Dir, exit: Option<u8>, x: f32, y: f32, size: f32, col: Color) {
    let st = |d: &str, vb: f32, w: f32, colr: Color| c.svg_path(d, vb, x, y, size, PathMode::Stroke(w), colr);
    match kind {
        Kind::Roundabout => {
            // Kreis mit Lücke (stroke-dasharray 48, offset 10), Zufahrt unten, Pfeil oben rechts, Nummer
            let k = size / 32.0;
            // SVG-Kreis beginnt rechts, im Uhrzeigersinn; Strich 48 ab Versatz 10 → Lücke von 217,7° bis 302,5°
            c.arc(x + 16.0 * k, y + 16.0 * k, 10.0 * k, 302.5, 577.7, 2.8 * k, col);
            st("M16 28v-4", 32.0, 2.8, col);
            st("M23 9l4-2-1 4", 32.0, 2.8, col);
            let f = Font::new(Family::Barlow, 800, 12.0 * k);
            c.text_at(&exit.unwrap_or(1).to_string(), &f, x + 16.0 * k, y + 20.0 * k, 0.5, col);
        }
        Kind::UTurn => {
            st("M9 14L5 10l4-4", 24.0, 3.0, col);
            st("M5 10h10a5 5 0 0 1 5 5v5", 24.0, 3.0, col);
        }
        Kind::HighwayExit => {
            let r = matches!(dir, Dir::Right | Dir::SlightRight);
            st(if r { "M7 20V4" } else { "M17 20V4" }, 24.0, 2.5, col.alpha(0.35));
            if r {
                st("M7 14c0-4 4-6 9-8", 24.0, 3.0, col);
                st("M12 6h4v4", 24.0, 3.0, col);
            } else {
                st("M17 14c0-4-4-6-9-8", 24.0, 3.0, col);
                st("M12 6H8v4", 24.0, 3.0, col);
            }
        }
        _ => {
            let paths: &[&str] = match dir {
                Dir::Left => &["M9 11L5 7l4-4", "M5 7h11a4 4 0 0 1 4 4v7"],
                Dir::SlightLeft => &["M9 6L4 8l2 5", "M4 8h10a4 4 0 0 1 4 4v6"],
                Dir::Right => &["M15 11l4-4-4-4", "M19 7H8a4 4 0 0 0-4 4v7"],
                Dir::SlightRight => &["M15 6l5 2-2 5", "M20 8H10a4 4 0 0 0-4 4v6"],
                Dir::Straight => &["M12 19V5M5 12l7-7 7 7"],
            };
            for p in paths {
                st(p, 24.0, 3.0, col);
            }
        }
    }
}

/// Spurpfeil (renderLaneArrow)
fn lane_arrow(c: &Canvas, kind: &str, x: f32, y: f32, size: f32, col: Color) {
    let (w, paths): (f32, &[&str]) = match kind {
        "slight-right" => (2.7, &["M8 20v-5c0-4 4-7 9-9l2-1", "M14 4 20 4 20 10"]),
        "slight-left" => (2.7, &["M16 20v-5c0-4-4-7-9-9l-2-1", "M10 4 4 4 4 10"]),
        "straight-right" => (2.5, &["M8 20 8 4", "M4 8 8 4 12 8", "M8 13c3-1 7-2 11-5", "M15 7 20 8 19 13"]),
        "straight-left" => (2.5, &["M16 20 16 4", "M12 8 16 4 20 8", "M16 13c-3-1-7-2-11-5", "M9 7 4 8 5 13"]),
        "straight-turn-right" => (2.5, &["M7 20 7 4", "M3 8 7 4 11 8", "M7 16c0-2.5 1.5-4 4-4h8", "M15 8.5 19 12 15 15.5"]),
        "straight-turn-left" => (2.5, &["M17 20 17 4", "M13 8 17 4 21 8", "M17 16c0-2.5-1.5-4-4-4H5", "M9 8.5 5 12 9 15.5"]),
        "right" => (2.7, &["M7 20v-7c0-3 2-5 5-5h7", "M15 4 20 8 15 12"]),
        "left" => (2.7, &["M17 20v-7c0-3-2-5-5-5H5", "M9 4 4 8 9 12"]),
        "u-turn" => (2.6, &["M18 20V11a6 6 0 0 0-12 0v9", "M2 15 6 20 10 15"]),
        _ => (2.7, &["M12 20 12 4", "M6 10 12 4 18 10"]),
    };
    for p in paths {
        c.svg_path(p, 24.0, x, y, size, PathMode::Stroke(w), col);
    }
}

fn lanes_width(n: usize, size: f32) -> f32 {
    if n == 0 {
        0.0
    } else {
        n as f32 * size + (n - 1) as f32 * 6.0
    }
}

fn draw_lanes(c: &Canvas, f: &Frame, th: &Theme, x: f32, y: f32, size: f32) {
    let Some(p) = &f.nav.primary else { return };
    let mut lx = x;
    for l in &p.lanes {
        lane_arrow(c, l.kind, lx, y, size, if l.active { th.fg } else { th.faint });
        lx += size + 6.0;
    }
}

fn nav_center(c: &Canvas, f: &Frame, th: &Theme, x: f32, y: f32) {
    let accent = f.s.accent;
    c.scaled_at(x, y, f.s.scale, |c| {
        match &f.nav.primary {
            Some(p) => {
                let has_lanes = !p.lanes.is_empty();
                let total = 60.0 + 8.0 + 40.0 + if has_lanes { 10.0 + 20.0 } else { 0.0 } + if f.nav.next.is_some() { 8.0 + 19.5 } else { 0.0 };
                let mut top = y - total / 2.0;
                maneuver_icon(c, p.kind, p.dir, p.roundabout_exit, x - 30.0, top, 60.0, accent);
                top += 60.0 + 8.0;
                svg_text(c, &p.distance_text, th.font, x, top + 40.0 * 0.8, 0.5, 40.0, 500, 0.0, th.fg);
                top += 40.0;
                if has_lanes {
                    top += 10.0;
                    draw_lanes(c, f, th, x - lanes_width(p.lanes.len(), 20.0) / 2.0, top, 20.0);
                    top += 20.0;
                }
                if let Some((dir, dist)) = &f.nav.next {
                    top += 8.0;
                    let font = Font::new(th.font, 400, 13.0);
                    let w1 = c.g.text_width("Danach", &font);
                    let w3 = c.g.text_width(dist, &font);
                    let total_w = w1 + 6.0 + 13.0 + 6.0 + w3;
                    let mut lx = x - total_w / 2.0;
                    let base = top + 14.0;
                    lx += c.text_at("Danach", &font, lx, base, 0.0, th.dim) + 6.0;
                    maneuver_icon(c, Kind::Turn, *dir, None, lx, base - 11.0, 13.0, th.dim);
                    lx += 13.0 + 6.0;
                    c.text_at(dist, &font, lx, base, 0.0, th.dim);
                }
            }
            None => {
                let top = y - (52.0 + 8.0 + 22.0) / 2.0;
                maneuver_icon(c, Kind::Straight, Dir::Straight, None, x - 26.0, top, 52.0, accent);
                let font = Font::new(th.font, 400, 15.0);
                let dest = if f.d.dest.is_empty() { "Route folgen".to_string() } else { f.d.dest.clone() };
                if let Some(t) = c.g.layout(&dest, &font, 220.0, 1) {
                    c.text(&t, x - t.width / 2.0, top + 52.0 + 8.0 + 16.0, th.dim);
                }
            }
        }
    });
}

fn nav_row(c: &Canvas, f: &Frame, th: &Theme, x: f32, width: f32) {
    let y = 80.0;
    let h = 60.0;
    c.rect(x, y + h - 1.0, width, 1.0, th.line);
    let accent = f.s.accent;
    let cy = y + h / 2.0;
    let p = f.nav.primary.as_ref();
    let isz = if p.is_some() { 44.0 } else { 40.0 };
    match p {
        Some(p) => maneuver_icon(c, p.kind, p.dir, p.roundabout_exit, x, cy - isz / 2.0, isz, accent),
        None => maneuver_icon(c, Kind::Straight, Dir::Straight, None, x, cy - isz / 2.0, isz, accent),
    }
    let lanes_w = p.map(|p| lanes_width(p.lanes.len(), 20.0)).unwrap_or(0.0);
    let tx = x + isz + 14.0;
    let tw = (width - isz - 14.0 - if lanes_w > 0.0 { lanes_w + 14.0 } else { 0.0 }).max(40.0);
    let big = Font::new(th.font, 600, 32.0);
    let small = Font::new(th.font, 400, 13.0);
    let block = 32.0 + 6.0 + 19.5;
    let top = cy - block / 2.0;
    let title = p.map(|p| p.distance_text.clone()).unwrap_or_else(|| "Route folgen".into());
    if let Some(t) = c.g.layout(&title, &big, tw, 1) {
        c.text(&t, tx, top + 32.0 * 0.8, th.fg);
    }
    let sub = match p {
        Some(p) => p.sub.clone().unwrap_or_else(|| p.action.clone()),
        None => {
            if f.d.dest.is_empty() {
                "Route".into()
            } else {
                f.d.dest.clone()
            }
        }
    };
    if let Some(t) = c.g.layout(&sub, &small, tw, 1) {
        c.text(&t, tx, top + 32.0 + 6.0 + 14.0, th.dim);
    }
    if lanes_w > 0.0 {
        draw_lanes(c, f, th, x + width - lanes_w, cy - 10.0, 20.0);
    }
}

// ── Mitte ────────────────────────────────────────────────────────────────────────────────────────────────────────

struct Look {
    cover: f32,
    title: f32,
}

fn label_font(th: &Theme) -> Font {
    Font::new(th.font, 400, 12.0).tracked(0.14).upper()
}

fn music(c: &mut Canvas, f: &Frame, th: &Theme, x: f32, y: f32, w: f32, h: f32, look: &Look) {
    let m = f.media;
    let cy = y + h / 2.0;
    let cover = look.cover;
    let cov_y = cy - cover / 2.0;
    c.rrect(x, cov_y, cover, cover, 4.0, Color::hex("#1b1d21").unwrap());
    match m.and_then(|m| m.cover.clone()) {
        Some(img) => c.image(&img, x, cov_y, cover, cover, 4.0, 1.0),
        None => {
            let s = cover * 0.36;
            for p in ["M9 18V5l12-2v13", "M3 18a3 3 0 1 0 6 0a3 3 0 1 0 -6 0", "M15 16a3 3 0 1 0 6 0a3 3 0 1 0 -6 0"] {
                c.svg_path(p, 24.0, x + (cover - s) / 2.0, cy - s / 2.0, s, PathMode::Stroke(1.6), th.faint);
            }
        }
    }
    let tx = x + cover + 26.0;
    let tw = (w - cover - 26.0).max(40.0);
    let has_progress = m.is_some_and(|m| m.duration_ms > 0);
    let label_h = 18.0;
    let title_h = look.title * 1.25;
    let artist_h = 27.0;
    let prog_h = if has_progress { 14.0 + 22.5 } else { 0.0 };
    let total = label_h + 4.0 + title_h + artist_h + if has_progress { 4.0 + prog_h } else { 0.0 };
    let mut top = cy - total / 2.0;
    let label = match m {
        Some(m) => format!("{}{}", if m.source.is_empty() { "Medien" } else { &m.source }, if m.playing { "" } else { " · Pause" }),
        None => "Medien".into(),
    };
    let lf = label_font(th);
    if let Some(t) = c.g.layout(&label, &lf, tw, 1) {
        c.text(&t, tx, top + 13.5, th.dim);
    }
    top += label_h + 4.0;
    let title = m.map(|m| m.title.as_str()).filter(|s| !s.is_empty()).unwrap_or("Keine Wiedergabe");
    let tf = Font::new(th.font, 600, look.title);
    if let Some(t) = c.g.layout(title, &tf, tw, 1) {
        c.text(&t, tx, top + look.title * 1.0, th.fg);
    }
    top += title_h;
    let artist = m.map(|m| m.artist.as_str()).filter(|s| !s.is_empty()).unwrap_or("Starte Musik in Spotify, YouTube oder Windows");
    let af = Font::new(th.font, 400, 18.0);
    if let Some(t) = c.g.layout(artist, &af, tw, 1) {
        c.text(&t, tx, top + 19.5, th.dim);
    }
    top += artist_h;
    if let Some(m) = m.filter(|m| m.duration_ms > 0) {
        top += 4.0 + 14.0;
        let pf = Font::new(th.font, 400, 15.0);
        let cur = format_duration(m.progress_ms);
        let dur = format_duration(m.duration_ms);
        let base = top + 16.0;
        let w1 = c.text_at(&cur, &pf, tx, base, 0.0, th.dim);
        let w2 = c.g.text_width(&dur, &pf);
        c.text_at(&dur, &pf, tx + tw - w2, base, 0.0, th.dim);
        let bx = tx + w1 + 14.0;
        let bw = (tw - w1 - w2 - 28.0).max(10.0);
        let by = top + 11.25 - 5.0;
        c.rrect(bx, by, bw, 10.0, 5.0, Color::rgba(255, 255, 255, 0.3));
        let pct = (m.progress_ms as f32 / m.duration_ms as f32).clamp(0.02, 1.0);
        c.rrect(bx, by, bw * pct, 10.0, 5.0, Color::rgb(255, 255, 255));
    }
}

fn truck(c: &Canvas, f: &Frame, th: &Theme, u: &Units, x: f32, y: f32, w: f32, h: f32) {
    let d = f.d;
    let health = (100.0 - d.wear_truck.round()).max(0.0) as i32;
    let cons = if d.avg_consumption > 0.0 { format!("{:.1}", d.avg_consumption * 100.0).replace('.', ",") } else { "--".into() };
    let col_w = (w - 26.0) / 2.0;
    let kv_h = 18.0 + 29.0 * 1.25;
    let total = kv_h * 2.0 + 18.0 * 2.0 + 12.0 + 19.5;
    let top = y + (h - total) / 2.0;
    let lf = label_font(th);
    let kv = |i: usize, label: &str, value: String, unit: &str, col: Color| {
        let kx = x + (i % 2) as f32 * (col_w + 26.0);
        let ky = top + (i / 2) as f32 * (kv_h + 18.0);
        c.text_at(label, &lf, kx, ky + 13.5, 0.0, th.dim);
        let vf = Font::new(th.font, 600, 29.0);
        let vw = c.text_at(&value, &vf, kx, ky + 18.0 + 29.0 * 0.95, 0.0, col);
        c.text_at(&format!(" {unit}"), &Font::new(th.font, 500, 15.0), kx + vw, ky + 18.0 + 29.0 * 0.95, 0.0, th.dim);
    };
    kv(0, "Tank", de_int(d.fuel), "L", th.fg);
    kv(1, "Reichweite", de_int(u.range), u.dist_unit, th.fg);
    kv(2, "Verbrauch", cons, "L/100 km", th.fg);
    kv(3, "Zustand", health.to_string(), "%", if health < 90 { Color::hex("#f5a524").unwrap() } else { th.fg });
    let wy = top + kv_h * 2.0 + 18.0 * 2.0;
    c.rect(x, wy, w, 1.0, th.line);
    let font = Font::new(th.font, 400, 13.0);
    let mut wx = x;
    for (label, bad) in [("Öl", d.oil), ("Wasser", d.water), ("Luft", d.air), ("Batterie", d.battery)] {
        let col = if bad { RED } else { GREEN };
        c.circle(wx + 3.5, wy + 12.0 + 9.75, 3.5, col);
        wx += 7.0 + 7.0;
        wx += c.text_at(label, &font, wx, wy + 12.0 + 14.0, 0.0, if bad { RED } else { th.dim }) + 20.0;
    }
}

fn job(c: &Canvas, f: &Frame, th: &Theme, u: &Units, x: f32, y: f32, w: f32, h: f32, look: &Look) {
    let d = f.d;
    let lf = label_font(th);
    let has = !d.cargo.is_empty() && !d.cargo.eq_ignore_ascii_case("none");
    if !has {
        let total = 18.0 + 6.0 + 36.0;
        let top = y + (h - total) / 2.0;
        c.text_at("Auftrag", &lf, x, top + 13.5, 0.0, th.dim);
        c.text_at("Kein aktiver Auftrag", &Font::new(th.font, 600, 24.0), x, top + 24.0 + 26.0, 0.0, th.dim);
        return;
    }
    let total = 18.0 + 6.0 + look.title * 1.25 + 6.0 + 31.5 + 14.0 + 31.25 + 18.0;
    let mut top = y + (h - total) / 2.0;
    let label = if d.dest_company.is_empty() { "Auftrag".to_string() } else { format!("Auftrag · {}", d.dest_company) };
    if let Some(t) = c.g.layout(&label, &lf, w, 1) {
        c.text(&t, x, top + 13.5, th.dim);
    }
    top += 18.0 + 6.0;
    let mass = if d.cargo_mass > 0.0 { format!(" · {} t", format!("{:.1}", d.cargo_mass / 1000.0).replace('.', ",")) } else { String::new() };
    if let Some(t) = c.g.layout(&format!("{}{mass}", d.cargo), &Font::new(th.font, 600, look.title), w, 1) {
        c.text(&t, x, top + look.title, th.fg);
    }
    top += look.title * 1.25 + 6.0;
    let rf = Font::new(th.font, 400, 21.0);
    let mut rx = x;
    let src = if d.source.is_empty() { "?" } else { &d.source };
    let dst = if d.dest.is_empty() { "?" } else { &d.dest };
    rx += c.text_at(src, &rf, rx, top + 22.0, 0.0, th.fg) + 4.0;
    rx += c.text_at("→", &rf, rx, top + 22.0, 0.0, th.dim) + 4.0;
    if let Some(t) = c.g.layout(dst, &rf, (x + w - rx).max(20.0), 1) {
        c.text(&t, rx, top + 22.0, th.fg);
    }
    top += 31.5 + 14.0;
    let mut sx = x;
    let mut stat = |value: String, label: &str| {
        let vf = Font::new(th.font, 600, 25.0);
        let vw = c.text_at(&value, &vf, sx, top + 25.0, 0.0, th.fg);
        let lw = c.text_at(label, &lf, sx, top + 31.25 + 13.5, 0.0, th.dim);
        sx += vw.max(lw) + 30.0;
    };
    stat(format!("{} {}", de_int(u.nav_dist), u.dist_unit), "Rest");
    stat(format_eta(d.nav_time), "Ankunft in");
    if d.income > 0 {
        stat(format!("{} €", de_int(d.income as f32)), "Lohn");
    }
}

// ── Designs ──────────────────────────────────────────────────────────────────────────────────────────────────────

enum NavPlace {
    Center(f32, f32),
    Row(f32, f32),
}

struct Layout {
    nav: NavPlace,
    widget: (f32, f32, f32, f32),
    sign: (f32, f32, f32),
    look: Look,
}

struct Ctx<'a> {
    th: &'a Theme,
    accent: Color,
    s: f32,
    u: &'a Units,
    sp: Scale,
    speed_warn: bool,
    rpm: f32,
    rpm_s: f32,
    rpm_warn: bool,
    gear: String,
    gear_num: i32,
    nav: bool,
    fuel_pct: f32,
    health: f32,
    /// Karte/3D dahinter: Trennlinien weglassen
    map: bool,
}

fn middle_with_row(c: &Ctx, x: f32, width: f32) -> (NavPlace, (f32, f32, f32, f32)) {
    let top = if c.nav { 162.0 } else { 88.0 };
    (NavPlace::Row(x, width), (x, top, width, 424.0 - top))
}

fn gt(cv: &Canvas, c: &Ctx) -> Layout {
    let (th, u) = (c.th, c.u);
    let (lx, ly, r) = (210.0, 262.0, 160.0);
    let (rx, ry) = (1070.0, 262.0);
    let col = if c.speed_warn { RED } else { c.accent };
    let sa = |v: f32| 225.0 + 270.0 * clamp01(v / c.sp.max);
    let ra = |v: f32| 225.0 + 270.0 * clamp01(v / RPM_MAX);
    cv.scaled_at(lx, ly, c.s, |cv| {
        arc(cv, lx, ly, r, 225.0, 495.0, th.line, 1.5);
        value_arc(cv, lx, ly, r, 225.0, 495.0, u.speed_s / c.sp.max, col, 3.5);
        ticks(cv, &Ticks { cx: lx, cy: ly, r: r - 7.0, a0: 225.0, a1: 495.0, max: c.sp.max, minor: c.sp.minor, major: c.sp.major, l_min: 5.0, l_maj: 10.0, w_min: 1.0, w_maj: 1.6, c_min: th.faint, c_maj: th.dim, label: c.sp.label, lr: r - 34.0, fs: 13.0, c_lab: th.dim, hundreds: false, weight: 400 }, th.num);
        if u.limit > 0 {
            radial_mark(cv, lx, ly, r + 6.0, r + 15.0, sa(u.limit as f32), RED, 3.0);
        }
        if u.cruise > 0 {
            cruise_bug(cv, lx, ly, r + 18.0, sa(u.cruise as f32), c.accent);
        }
        svg_text(cv, &u.speed.to_string(), th.num, lx, ly + 26.0, 0.5, 96.0, 300, -2.0, if c.speed_warn { RED } else { th.fg });
        svg_text(cv, u.speed_unit, th.num, lx, ly + 54.0, 0.5, 14.0, 400, 1.0, th.dim);
        cv.stroke_rrect(lx - 32.0, ly + 82.0, 64.0, 28.0, 4.0, 1.5, th.line, false);
        svg_text(cv, &c.gear, th.num, lx, ly + 101.0, 0.5, 15.0, 600, 0.0, th.fg);
    });
    cv.scaled_at(rx, ry, c.s, |cv| {
        arc(cv, rx, ry, r + 9.0, ra(1000.0), ra(1500.0), ECO, 2.5);
        arc(cv, rx, ry, r + 9.0, ra(2100.0), ra(2500.0), REDZONE, 2.5);
        arc(cv, rx, ry, r, 225.0, 495.0, th.line, 1.5);
        value_arc(cv, rx, ry, r, 225.0, 495.0, c.rpm_s / RPM_MAX, if c.rpm_warn { RED } else { c.accent }, 3.5);
        ticks(cv, &Ticks { cx: rx, cy: ry, r: r - 7.0, a0: 225.0, a1: 495.0, max: RPM_MAX, minor: 250.0, major: 500.0, l_min: 5.0, l_maj: 10.0, w_min: 1.0, w_maj: 1.6, c_min: th.faint, c_maj: th.dim, label: 500.0, lr: r - 34.0, fs: 13.0, c_lab: th.dim, hundreds: true, weight: 400 }, th.num);
        if c.nav {
            svg_text(cv, &format!("{} U/min", de_int(c.rpm)), th.num, rx, ry + 104.0, 0.5, 14.0, 400, 0.0, th.dim);
        } else {
            svg_text(cv, &(((c.rpm / 10.0).round() * 10.0) as i32).to_string(), th.num, rx, ry + 18.0, 0.5, 64.0, 300, -1.0, if c.rpm_warn { RED } else { th.fg });
            svg_text(cv, "U/min", th.num, rx, ry + 46.0, 0.5, 14.0, 400, 1.0, th.dim);
        }
    });
    Layout { nav: NavPlace::Center(rx, ry - 4.0), widget: (426.0, 88.0, 428.0, 336.0), sign: (394.0, 104.0, 26.0), look: Look { cover: 150.0, title: 30.0 } }
}

fn zeiger(cv: &Canvas, c: &Ctx) -> Layout {
    let (th, u) = (c.th, c.u);
    let (lx, ly, r) = (215.0, 258.0, 165.0);
    let (rx, ry) = (1065.0, 258.0);
    let col = if c.speed_warn { RED } else { c.accent };
    let rcol = if c.rpm_warn { RED } else { c.accent };
    let sa = |v: f32| 225.0 + 270.0 * clamp01(v / c.sp.max);
    let ra = |v: f32| 225.0 + 270.0 * clamp01(v / RPM_MAX);
    let scale_line = |cv: &Canvas, cx: f32, cy: f32, max: f32, minor: f32, major: f32, label: f32, hundreds: bool| {
        arc(cv, cx, cy, r, 225.0, 495.0, th.line, 1.5);
        ticks(cv, &Ticks { cx, cy, r: r - 3.0, a0: 225.0, a1: 495.0, max, minor, major, l_min: 6.0, l_maj: 12.0, w_min: 1.2, w_maj: 2.2, c_min: th.faint, c_maj: th.fg, label, lr: r - 32.0, fs: 18.0, c_lab: th.fg, hundreds, weight: 500 }, th.num);
    };
    let pointer = |cv: &Canvas, cx: f32, cy: f32, deg: f32, colr: Color| {
        value_arc(cv, cx, cy, r - 22.0, 225.0, 495.0, (deg - 225.0) / 270.0, colr.alpha(0.14), 44.0);
        pointer_bar(cv, cx, cy, r + 7.0, r - 48.0, deg, colr, 5.0);
    };
    cv.scaled_at(lx, ly, c.s, |cv| {
        pointer(cv, lx, ly, sa(u.speed_s), col);
        scale_line(cv, lx, ly, c.sp.max, c.sp.minor, c.sp.major, c.sp.label, false);
        if u.limit > 0 {
            radial_mark(cv, lx, ly, r + 6.0, r + 15.0, sa(u.limit as f32), RED, 3.0);
        }
        if u.cruise > 0 {
            cruise_bug(cv, lx, ly, r + 18.0, sa(u.cruise as f32), c.accent);
        }
        svg_text(cv, &u.speed.to_string(), th.num, lx, ly + 24.0, 0.5, 76.0, 500, -2.0, if c.speed_warn { RED } else { th.fg });
        svg_text(cv, u.speed_unit, th.num, lx, ly + 52.0, 0.5, 14.0, 400, 0.0, th.dim);
        seg_bar(cv, th, lx, ly + 126.0, c.health, th.fg, "LKW");
    });
    cv.scaled_at(rx, ry, c.s, |cv| {
        arc(cv, rx, ry, r + 8.0, ra(1000.0), ra(1500.0), ECO, 3.0);
        arc(cv, rx, ry, r + 8.0, ra(2100.0), ra(2500.0), REDZONE, 3.0);
        pointer(cv, rx, ry, ra(c.rpm_s), rcol);
        scale_line(cv, rx, ry, RPM_MAX, 100.0, 500.0, 500.0, true);
        if c.nav {
            svg_text(cv, &format!("{} · {} U/min", c.gear, de_int(c.rpm)), th.num, rx, ry + 104.0, 0.5, 14.0, 400, 0.0, th.dim);
        } else {
            svg_text(cv, &c.gear, th.num, rx, ry + 24.0, 0.5, 64.0, 500, 0.0, th.fg);
            svg_text(cv, &format!("{} U/min", de_int(c.rpm)), th.num, rx, ry + 52.0, 0.5, 14.0, 400, 0.0, th.dim);
        }
        seg_bar(cv, th, rx, ry + 126.0, c.fuel_pct, th.fg, "Tank");
    });
    Layout { nav: NavPlace::Center(rx, ry - 6.0), widget: (426.0, 88.0, 428.0, 336.0), sign: (410.0, 100.0, 24.0), look: Look { cover: 140.0, title: 28.0 } }
}

fn werksuhr(cv: &Canvas, c: &Ctx) -> Layout {
    let (th, u) = (c.th, c.u);
    let (lx, ly) = (215.0, 262.0);
    let (rx, ry) = (1065.0, 262.0);
    let bezel = Color::hex("#2c2e33").unwrap();
    let col = if c.speed_warn { RED } else { c.accent };
    let sa = |v: f32| 220.0 + 280.0 * clamp01(v / c.sp.max);
    let ra = |v: f32| 220.0 + 280.0 * clamp01(v / RPM_MAX);
    let tk = |cv: &Canvas, cx: f32, cy: f32, max: f32, minor: f32, major: f32, label: f32, hundreds: bool| {
        ticks(cv, &Ticks { cx, cy, r: 160.0, a0: 220.0, a1: 500.0, max, minor, major, l_min: 9.0, l_maj: 18.0, w_min: 1.6, w_maj: 3.4, c_min: Color::hex("#9ea3a9").unwrap(), c_maj: Color::hex("#f4f4f4").unwrap(), label, lr: 118.0, fs: 24.0, c_lab: Color::hex("#f4f4f4").unwrap(), hundreds, weight: 600 }, th.num);
    };
    let lcd = |cv: &Canvas, cx: f32, cy: f32, text: &str| {
        cv.rrect(cx - 50.0, cy + 58.0, 100.0, 36.0, 3.0, Color::hex("#0b0c0d").unwrap());
        cv.stroke_rrect(cx - 50.0, cy + 58.0, 100.0, 36.0, 3.0, 1.5, bezel, false);
        svg_text(cv, text, th.num, cx, cy + 83.0, 0.5, 19.0, 500, 0.0, Color::hex("#cfd3d7").unwrap());
    };
    let hub = |cv: &Canvas, cx: f32, cy: f32, colr: Color| {
        cv.circle(cx, cy, 15.0, Color::hex("#26282c").unwrap());
        cv.stroke_circle(cx, cy, 15.0, 2.0, Color::hex("#3a3d42").unwrap());
        cv.circle(cx, cy, 4.0, colr);
    };
    let dial = |cv: &Canvas, cx: f32, cy: f32| {
        cv.circle(cx, cy, 170.0, Color::hex("#16171a").unwrap());
        cv.stroke_circle(cx, cy, 170.0, 6.0, bezel);
    };
    cv.scaled_at(lx, ly, c.s, |cv| {
        dial(cv, lx, ly);
        tk(cv, lx, ly, c.sp.max, c.sp.minor, c.sp.major, c.sp.label, false);
        svg_text(cv, u.speed_unit, th.num, lx, ly - 56.0, 0.5, 15.0, 400, 0.0, th.dim);
        lcd(cv, lx, ly, &format!("{} {}", u.speed, u.speed_unit));
        if u.limit > 0 {
            radial_mark(cv, lx, ly, 164.0, 172.0, sa(u.limit as f32), RED, 4.0);
        }
        needle(cv, lx, ly, sa(u.speed_s), 152.0, 32.0, 9.0, col);
        hub(cv, lx, ly, col);
    });
    cv.scaled_at(rx, ry, c.s, |cv| {
        dial(cv, rx, ry);
        arc(cv, rx, ry, 164.0, ra(1000.0), ra(1500.0), ECO, 6.0);
        arc(cv, rx, ry, 164.0, ra(2100.0), ra(2500.0), REDZONE, 6.0);
        tk(cv, rx, ry, RPM_MAX, 100.0, 500.0, 500.0, true);
        svg_text(cv, "×100 1/min", th.num, rx, ry - 56.0, 0.5, 15.0, 400, 0.0, th.dim);
        lcd(cv, rx, ry, &format!("{}  ·  {}", c.gear, ((c.rpm / 10.0).round() * 10.0) as i32));
        let rc = if c.rpm_warn { RED } else { c.accent };
        needle(cv, rx, ry, ra(c.rpm_s), 152.0, 32.0, 9.0, rc);
        hub(cv, rx, ry, rc);
    });
    let (nav, widget) = middle_with_row(c, 426.0, 428.0);
    Layout { nav, widget, sign: (386.0, 92.0, 23.0), look: Look { cover: 124.0, title: 28.0 } }
}

fn ziffer(cv: &Canvas, c: &Ctx) -> Layout {
    let (th, u) = (c.th, c.u);
    let col = if c.speed_warn { RED } else { c.accent };
    let xs = |v: f32| 56.0 + 324.0 * clamp01(v / c.sp.max);
    let xr = |v: f32| 900.0 + 324.0 * clamp01(v / RPM_MAX);
    let label = |cv: &Canvas, x: f32, y: f32, t: &str| {
        svg_text(cv, t, th.num, x, y, 0.0, 12.0, 400, 1.8, th.dim);
    };
    if !c.map {
        cv.line(404.0, 76.0, 404.0, 428.0, 1.0, th.line, false);
        cv.line(876.0, 76.0, 876.0, 428.0, 1.0, th.line, false);
    }
    cv.scaled_at(212.0, 260.0, c.s, |cv| {
        label(cv, 56.0, 112.0, &u.speed_unit.to_uppercase());
        svg_text(cv, &u.speed.to_string(), th.num, 44.0, 310.0, 0.0, 210.0, 600, -8.0, if c.speed_warn { RED } else { th.fg });
        cv.rect(56.0, 349.0, 324.0, 2.0, th.line);
        cv.rect(56.0, 347.0, 324.0 * clamp01(u.speed_s / c.sp.max), 6.0, col);
        if u.limit > 0 {
            cv.line(xs(u.limit as f32), 340.0, xs(u.limit as f32), 360.0, 2.0, RED, false);
        }
        if u.cruise > 0 {
            let x = xs(u.cruise as f32);
            cv.polygon(&[(x - 6.0, 328.0), (x + 6.0, 328.0), (x, 337.0)], c.accent);
        }
        svg_text(cv, "0", th.num, 56.0, 380.0, 0.0, 11.0, 400, 0.0, th.faint);
        svg_text(cv, &(c.sp.max as i32).to_string(), th.num, 380.0, 380.0, 1.0, 11.0, 400, 0.0, th.faint);
    });
    cv.scaled_at(1062.0, 260.0, c.s, |cv| {
        label(cv, 900.0, 112.0, "GANG");
        let prefix = if c.gear_num > 0 { "D" } else if c.gear_num < 0 { "R" } else { "" };
        svg_text(cv, prefix, th.num, 900.0, 258.0, 0.0, 44.0, 500, 0.0, th.dim);
        let g = if c.gear_num == 0 { "N".to_string() } else { c.gear_num.abs().to_string() };
        svg_text(cv, &g, th.num, 938.0, 258.0, 0.0, 150.0, 600, -5.0, th.fg);
        let rw = svg_text(cv, &(((c.rpm / 10.0).round() * 10.0) as i32).to_string(), th.num, 900.0, 316.0, 0.0, 30.0, 500, 0.0, if c.rpm_warn { RED } else { th.fg });
        svg_text(cv, "U/min", th.num, 900.0 + rw + 8.0, 316.0, 0.0, 14.0, 400, 0.0, th.dim);
        cv.rect(900.0, 349.0, 324.0, 2.0, th.line);
        cv.rect(900.0, 347.0, 324.0 * clamp01(c.rpm_s / RPM_MAX), 6.0, if c.rpm_warn { RED } else { c.accent });
        cv.rect(xr(1000.0), 357.0, xr(1500.0) - xr(1000.0), 2.0, ECO);
        cv.rect(xr(2100.0), 357.0, xr(2500.0) - xr(2100.0), 2.0, REDZONE);
        svg_text(cv, "0", th.num, 900.0, 380.0, 0.0, 11.0, 400, 0.0, th.faint);
        svg_text(cv, &(RPM_MAX as i32).to_string(), th.num, 1224.0, 380.0, 1.0, 11.0, 400, 0.0, th.faint);
    });
    let (nav, widget) = middle_with_row(c, 428.0, 424.0);
    Layout { nav, widget, sign: (358.0, 108.0, 22.0), look: Look { cover: 136.0, title: 30.0 } }
}

fn kombi(cv: &Canvas, c: &Ctx) -> Layout {
    let (th, u) = (c.th, c.u);
    let (bx, by, br) = (250.0, 262.0, 168.0);
    let (dx, dy, dr) = (482.0, 378.0, 54.0);
    let col = if c.speed_warn { RED } else { c.accent };
    let sa = |v: f32| 225.0 + 270.0 * clamp01(v / c.sp.max);
    let ra = |v: f32| 225.0 + 270.0 * clamp01(v / RPM_MAX);
    cv.scaled_at(bx, by, c.s, |cv| {
        arc(cv, bx, by, br, 225.0, 495.0, th.line, 2.0);
        value_arc(cv, bx, by, br, 225.0, 495.0, u.speed_s / c.sp.max, col, 5.0);
        ticks(cv, &Ticks { cx: bx, cy: by, r: br - 10.0, a0: 225.0, a1: 495.0, max: c.sp.max, minor: c.sp.minor, major: c.sp.major, l_min: 6.0, l_maj: 12.0, w_min: 1.0, w_maj: 1.8, c_min: th.faint, c_maj: th.dim, label: c.sp.label, lr: br - 36.0, fs: 15.0, c_lab: th.dim, hundreds: false, weight: 500 }, th.num);
        if u.limit > 0 {
            radial_mark(cv, bx, by, br + 6.0, br + 16.0, sa(u.limit as f32), RED, 3.0);
        }
        if u.cruise > 0 {
            cruise_bug(cv, bx, by, br + 19.0, sa(u.cruise as f32), c.accent);
        }
        svg_text(cv, &u.speed.to_string(), th.num, bx, by + 24.0, 0.5, 104.0, 600, -2.0, if c.speed_warn { RED } else { th.fg });
        svg_text(cv, u.speed_unit, th.num, bx, by + 52.0, 0.5, 14.0, 400, 1.0, th.dim);
        svg_text(cv, &c.gear, th.num, bx, by + 100.0, 0.5, 24.0, 600, 0.0, th.fg);
        cv.circle(dx, dy, dr, th.bg);
        cv.stroke_circle(dx, dy, dr, 1.5, th.line);
        arc(cv, dx, dy, dr - 7.0, ra(1000.0), ra(1500.0), ECO, 2.0);
        value_arc(cv, dx, dy, dr - 7.0, 225.0, 495.0, c.rpm_s / RPM_MAX, if c.rpm_warn { RED } else { c.accent }, 3.0);
        svg_text(cv, &(((c.rpm / 10.0).round() * 10.0) as i32).to_string(), th.num, dx, dy + 7.0, 0.5, 21.0, 600, 0.0, if c.rpm_warn { RED } else { th.fg });
        svg_text(cv, "U/min", th.num, dx, dy + 24.0, 0.5, 11.0, 400, 0.0, th.dim);
    });
    let (nav, widget) = middle_with_row(c, 600.0, 616.0);
    Layout { nav, widget, sign: (452.0, 112.0, 26.0), look: Look { cover: 176.0, title: 34.0 } }
}

fn fahrerhaus(cv: &Canvas, c: &Ctx) -> Layout {
    let (th, u) = (c.th, c.u);
    let sp = speed_scale(u.mph, true, true);
    let (lx, ly) = (225.0, 262.0);
    let (rx, ry) = (1055.0, 262.0);
    let rmax = 3000.0;
    let col = if c.speed_warn { RED } else { c.accent };
    let sa = |v: f32| 232.0 + 256.0 * clamp01(v / sp.max);
    let ra = |v: f32| 232.0 + 256.0 * clamp01(v / rmax);
    let light = Color::hex("#f2f3f5").unwrap();
    let tk = |cv: &Canvas, cx: f32, cy: f32, max: f32, minor: f32, major: f32, label: f32, hundreds: bool| {
        ticks(cv, &Ticks { cx, cy, r: 160.0, a0: 232.0, a1: 488.0, max, minor, major, l_min: 8.0, l_maj: 16.0, w_min: 1.4, w_maj: 3.0, c_min: Color::hex("#aeb3b9").unwrap(), c_maj: light, label, lr: 122.0, fs: 22.0, c_lab: light, hundreds, weight: 500 }, th.num);
    };
    let hub = |cv: &Canvas, cx: f32, cy: f32| {
        cv.circle(cx, cy, 16.0, Color::hex("#1a1c20").unwrap());
        cv.stroke_circle(cx, cy, 16.0, 3.0, Color::hex("#3a3e44").unwrap());
    };
    cv.scaled_at(lx, ly, c.s, |cv| {
        arc(cv, lx, ly, 170.0, 232.0, 488.0, Color::hex("#2d3036").unwrap(), 2.0);
        tk(cv, lx, ly, sp.max, sp.minor, sp.major, sp.label, false);
        if u.limit > 0 {
            radial_mark(cv, lx, ly, 164.0, 174.0, sa(u.limit as f32), RED, 4.0);
        }
        if u.cruise > 0 {
            cruise_bug(cv, lx, ly, 176.0, sa(u.cruise as f32), c.accent);
        }
        svg_text(cv, &u.speed.to_string(), th.num, lx, ly + 80.0, 0.5, 34.0, 700, 0.0, if c.speed_warn { RED } else { th.fg });
        svg_text(cv, u.speed_unit, th.num, lx, ly + 100.0, 0.5, 12.0, 400, 0.0, th.dim);
        seg_bar(cv, th, lx, ly + 128.0, c.health, th.fg, "LKW");
        needle(cv, lx, ly, sa(u.speed_s), 156.0, 26.0, 8.0, col);
        hub(cv, lx, ly);
    });
    cv.scaled_at(rx, ry, c.s, |cv| {
        arc(cv, rx, ry, 170.0, 232.0, 488.0, Color::hex("#2d3036").unwrap(), 2.0);
        arc(cv, rx, ry, 156.0, ra(1000.0), ra(1500.0), ECO, 8.0);
        arc(cv, rx, ry, 156.0, ra(2200.0), ra(3000.0), REDZONE, 8.0);
        tk(cv, rx, ry, rmax, 100.0, 500.0, 500.0, true);
        svg_text(cv, "×100 1/min", th.num, rx, ry - 54.0, 0.5, 13.0, 400, 0.0, th.dim);
        svg_text(cv, &c.gear, th.num, rx, ry + 80.0, 0.5, 34.0, 700, 0.0, th.fg);
        svg_text(cv, &format!("{} U/min", de_int(c.rpm)), th.num, rx, ry + 100.0, 0.5, 12.0, 400, 0.0, if c.rpm_warn { RED } else { th.dim });
        seg_bar(cv, th, rx, ry + 128.0, c.fuel_pct, th.fg, "Tank");
        needle(cv, rx, ry, ra(c.rpm_s), 156.0, 26.0, 8.0, if c.rpm_warn { RED } else { c.accent });
        hub(cv, rx, ry);
    });
    let (nav, widget) = middle_with_row(c, 426.0, 428.0);
    Layout { nav, widget, sign: (384.0, 90.0, 22.0), look: Look { cover: 120.0, title: 27.0 } }
}

// ── Ganzer Tacho ─────────────────────────────────────────────────────────────────────────────────────────────────

pub fn draw(c: &mut Canvas, f: &Frame) {
    let th = theme(f.s.design);
    let accent = f.s.accent;
    c.rect(0.0, 0.0, W, H, th.bg);
    let dim = if f.s.brightness < 100.0 { (1.0 - f.s.brightness / 100.0).clamp(0.0, 1.0) } else { 0.0 };
    if !f.d.connected {
        // Lkw-Symbol (lucide „truck“), Titel, Hinweis
        for p in [
            "M14 18V6a2 2 0 0 0-2-2H4a2 2 0 0 0-2 2v11a1 1 0 0 0 1 1h2",
            "M15 18H9",
            "M19 18h2a1 1 0 0 0 1-1v-3.65a1 1 0 0 0-.22-.624l-3.48-4.35A1 1 0 0 0 17.52 8H14",
            "M15 18a2 2 0 1 0 4 0a2 2 0 1 0 -4 0",
            "M5 18a2 2 0 1 0 4 0a2 2 0 1 0 -4 0",
        ] {
            c.svg_path(p, 24.0, 640.0 - 24.0, 240.0 - 70.0, 48.0, PathMode::Stroke(2.0), accent.alpha(0.6));
        }
        c.text_at("Cluster  ·  von Niconoop", &Font::new(th.font, 600, 24.0).tracked(-0.01), 640.0, 240.0 + 8.0, 0.5, th.fg);
        c.text_at("Warte auf ETS2 / ATS Telemetrie…", &Font::new(th.font, 400, 14.0), 640.0, 240.0 + 34.0, 0.5, th.dim);
        if dim > 0.0 {
            c.rect(0.0, 0.0, W, H, Color::rgba(0, 0, 0, dim));
        }
        return;
    }
    let u = units(f);
    let rpm = f.d.rpm.round().max(0.0);
    let ctx = Ctx {
        th: &th,
        accent,
        s: f.s.scale,
        u: &Units { limit: if f.s.show_limit { u.limit } else { 0 }, cruise: if f.s.cruise { u.cruise } else { 0 }, ..u },
        sp: speed_scale(u.mph, matches!(f.s.design, Design::Zeiger | Design::Werksuhr), false),
        speed_warn: f.s.show_limit && u.limit > 0 && u.speed > u.limit + 3,
        rpm,
        rpm_s: f.rpm_s.max(0.0),
        rpm_warn: f.s.rpm_warning && rpm >= 2100.0,
        gear: gear_label(f.d.gear),
        gear_num: f.d.gear,
        nav: f.has_nav,
        fuel_pct: clamp01(f.d.fuel / 800.0),
        health: (100.0 - f.d.wear_truck.round()).max(0.0) / 100.0,
        map: f.scene.is_some(),
    };
    if let Some(l) = &f.scene {
        scene_layer(c, f, &th, l);
    }
    let u = units(f);
    let layout = match f.s.design {
        Design::Gt => gt(c, &ctx),
        Design::Zeiger => zeiger(c, &ctx),
        Design::Werksuhr => werksuhr(c, &ctx),
        Design::Ziffer => ziffer(c, &ctx),
        Design::Kombi => kombi(c, &ctx),
        Design::Fahrerhaus => fahrerhaus(c, &ctx),
    };
    top_bar(c, f, &th, &u);
    bottom_bar(c, f, &th, &u);
    if f.s.show_limit && u.limit > 0 {
        limit_sign(c, layout.sign.0, layout.sign.1, layout.sign.2, u.limit);
    }
    // Mitte (eingeblendet nach einem Wechsel: steigt 16 px von unten auf)
    let lane_on = (f.lane.0 > 0.0 || f.lane.1 > 0.0) && !f.message.is_some_and(|(a, _)| a.sticky());
    if lane_on {
        let (x, y, w, h) = layout.widget;
        if f.scene.is_some() {
            c.rrect(x + 10.0, y + h / 2.0 - 95.0, w - 20.0, 190.0, 8.0, th.bg.alpha(0.9));
        }
        lane_message(c, f, &th, x, y, w, h);
    } else if let Some((a, k)) = f.message {
        let (x, y, w, h) = layout.widget;
        if f.scene.is_some() {
            // über Karte/3D mit dunklem Grund
            c.rrect(x + 10.0, y + h / 2.0 - 95.0, w - 20.0, 190.0, 8.0, th.bg.alpha(0.9 * k.clamp(0.0, 1.0)));
        }
        message(c, f, &th, &u, a, k, x, y, w, h);
    } else if f.s.active != Widget::Clean && f.scene.is_none() {
        let (x, y, w, h) = layout.widget;
        let k = f.widget_in.clamp(0.0, 1.0);
        let lift = (1.0 - k) * 16.0;
        c.set_fade(k);
        match f.s.active {
            Widget::Music => music(c, f, &th, x, y + lift, w, h, &layout.look),
            Widget::Truck => truck(c, f, &th, &u, x, y + lift, w, h),
            Widget::Job => job(c, f, &th, &u, x, y + lift, w, h, &layout.look),
            _ => {}
        }
        c.set_fade(1.0);
    }
    if f.has_nav {
        match layout.nav {
            NavPlace::Center(x, y) => nav_center(c, f, &th, x, y),
            NavPlace::Row(x, w) => nav_row(c, f, &th, x, w),
        }
    }
    if let Some(l) = f.light {
        let (sx, sy, sr) = layout.sign;
        let (bw, bh) = (58.0, 156.0);
        // Wie im TSX: unter dem Schild, mittig, auf 90 % verkleinert
        c.placed(sx - bw * 0.9 / 2.0, sy + sr + 12.0, 0.9, |c| {
            crate::logic::draw_traffic_light(c, l, false, bw, bh, 1.0);
        });
    }
    widget_tabs(c, f, &th);
    // Totwinkel: Ränder leuchten gelb
    for (side, on) in [(0, f.spot.0), (1, f.spot.1)] {
        if on <= 0.0 {
            continue;
        }
        for i in 0..110 {
            let x = i as f32;
            let a = if x < 12.0 { 0.95 } else if x < 26.0 { 0.95 - (x - 12.0) / 14.0 * 0.6 } else { 0.35 * (1.0 - (x - 26.0) / 84.0) };
            let px = if side == 0 { x } else { W - 1.0 - x };
            c.rect(px, 0.0, 1.0, H, Color::rgba(250, 204, 21, a * on));
        }
    }
    if dim > 0.0 {
        c.rect(0.0, 0.0, W, H, Color::rgba(0, 0, 0, dim));
    }
}

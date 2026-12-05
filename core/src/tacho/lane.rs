//! Spurhaltewarnung: warnt, wenn der Lkw ohne Blinker auf eine Fahrbahnmarkierung zufährt und sie berührt.
//! Spurlage aus den Kartendaten (routing::roads_near, dieselben Straßen wie Karte/3D-Ansicht), Lage des Lkw aus
//! der Telemetrie. Wie echte Systeme nur auf Straßen (nicht in Kreuzungen) und erst ab 60 km/h.

use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::telemetry::Telemetry;

/// Erst ab dieser Geschwindigkeit (km/h)
const MIN_SPEED: f32 = 60.0;
/// Halbe Breite von Lkw/Auflieger (2,55 m)
const HALF_WIDTH: f64 = 1.28;
/// So nah (m) muss die Außenkante der Linie kommen; bei schnellem Abdriften entsprechend früher
const MARGIN: f64 = 0.12;
/// Mindestens so schnell (m/s) muss der Lkw seitlich auf die Linie zudriften (Kartendaten sind nicht zentimetergenau)
const MIN_DRIFT: f64 = 0.12;
/// Nach dem Blinken (Spurwechsel läuft noch aus) so lange keine Warnung
const AFTER_BLINKER: Duration = Duration::from_millis(2500);
/// So lange bleibt eine Warnung sichtbar
const HOLD: Duration = Duration::from_millis(1400);
/// Straßen in diesem Umkreis laden, neu ab dieser Entfernung zur letzten Mitte
const RADIUS: f64 = 220.0;
const REFRESH: f64 = 90.0;
const CELL: f64 = 25.0;

/// Geladene Straßen: Mitte, Variante, Ergebnis
type Loaded = (f64, f64, String, Option<Roads>);

struct Seg {
    ax: f64,
    az: f64,
    bx: f64,
    bz: f64,
    h: f64,
    /// Linien quer zur Straße (rechts positiv, in Laufrichtung a→b): Fahrbahnränder und Spurgrenzen
    lines: Arc<Vec<f64>>,
    /// Breite der Fahrbahn (kleinstes/größtes Seitenmaß) zum Prüfen, ob der Lkw überhaupt darauf fährt
    span: (f64, f64),
}

#[derive(Default)]
struct Roads {
    segs: Vec<Seg>,
    cells: HashMap<(i64, i64), Vec<usize>>,
}

impl Roads {
    fn build(pieces: Vec<crate::routing::geometry::ScenePiece>) -> Roads {
        let mut r = Roads::default();
        for pc in pieces {
            let mut lines = Vec::new();
            let (mut lo, mut hi) = (f64::MAX, f64::MIN);
            for sd in &pc.sides {
                let n = sd.lanes.max(1);
                let w = (sd.to - sd.from) / n as f64;
                for k in 0..=n {
                    lines.push(sd.from + w * k as f64);
                }
                lo = lo.min(sd.from);
                hi = hi.max(sd.to);
            }
            lines.sort_by(|a, b| a.total_cmp(b));
            lines.dedup_by(|a, b| (*a - *b).abs() < 0.3);
            let lines = Arc::new(lines);
            for w in pc.points.windows(2) {
                let (a, b) = (w[0], w[1]);
                if (b[0] - a[0]).hypot(b[1] - a[1]) < 0.05 {
                    continue;
                }
                let si = r.segs.len();
                let h = if a[2].is_finite() && b[2].is_finite() { (a[2] + b[2]) / 2.0 } else { f64::NAN };
                r.segs.push(Seg { ax: a[0], az: a[1], bx: b[0], bz: b[1], h, lines: lines.clone(), span: (lo, hi) });
                let (cx0, cx1) = ((a[0].min(b[0]) / CELL).floor() as i64, (a[0].max(b[0]) / CELL).floor() as i64);
                let (cz0, cz1) = ((a[1].min(b[1]) / CELL).floor() as i64, (a[1].max(b[1]) / CELL).floor() as i64);
                for cx in cx0..=cx1 {
                    for cz in cz0..=cz1 {
                        r.cells.entry((cx, cz)).or_default().push(si);
                    }
                }
            }
        }
        r
    }
}

pub struct LaneAssist {
    roads: Option<Arc<Roads>>,
    /// Mitte und Variante der geladenen Straßen
    at: Option<(f64, f64, String)>,
    rx: Option<Receiver<Loaded>>,
    blinker_at: Option<Instant>,
    drift: f64,
    last: Option<Instant>,
    until: (Option<Instant>, Option<Instant>),
}

impl LaneAssist {
    pub fn new() -> Self {
        LaneAssist { roads: None, at: None, rx: None, blinker_at: None, drift: 0.0, last: None, until: (None, None) }
    }

    /// Warnung links/rechts (0 oder 1)
    pub fn update(&mut self, t: &Telemetry, variant: &str, enabled: bool, now: Instant) -> (f32, f32) {
        let dt = self.last.map(|l| now.duration_since(l).as_secs_f64()).unwrap_or(0.0).min(0.5);
        self.last = Some(now);
        let side = self.detect(t, variant, enabled, now, dt);
        if side.0 {
            self.until.0 = Some(now + HOLD);
        }
        if side.1 {
            self.until.1 = Some(now + HOLD);
        }
        let on = |u: Option<Instant>| if u.is_some_and(|u| u > now) { 1.0 } else { 0.0 };
        (on(self.until.0), on(self.until.1))
    }

    fn detect(&mut self, t: &Telemetry, variant: &str, enabled: bool, now: Instant, dt: f64) -> (bool, bool) {
        let Some(l) = t.live.as_ref().filter(|_| t.connected && enabled) else {
            self.drift = 0.0;
            self.until = (None, None);
            return (false, false);
        };
        if l.blinker_left_active || l.blinker_right_active || l.lights_hazard {
            self.blinker_at = Some(now);
            self.until = (None, None);
            return (false, false);
        }
        if l.speed < MIN_SPEED || self.blinker_at.is_some_and(|b| now.duration_since(b) < AFTER_BLINKER) {
            self.drift = 0.0;
            return (false, false);
        }
        self.load(l.pos_x, l.pos_z, variant);
        let Some(roads) = self.roads.clone() else { return (false, false) };

        let h = if l.heading.abs() <= 1.0 { l.heading * std::f64::consts::TAU } else { l.heading };
        let (fx, fz) = (-h.sin(), -h.cos());
        let (px, pz) = (l.pos_x, l.pos_z);
        // Straßenstück, dem der Lkw folgt: gleiche Ebene, ähnliche Richtung, Lkw auf der Fahrbahn
        let (cx, cz) = ((px / CELL).floor() as i64, (pz / CELL).floor() as i64);
        let mut best: Option<(f64, f64, f64, bool, &Seg)> = None; // (Güte, Querlage im Lkw-Sinn, Drift-Anteil, gegen Laufrichtung, Stück)
        for i in -1..=1 {
            for j in -1..=1 {
                let Some(list) = roads.cells.get(&(cx + i, cz + j)) else { continue };
                for &si in list {
                    let sg = &roads.segs[si];
                    if sg.h.is_finite() && (sg.h - l.pos_y).abs() > 4.5 {
                        continue;
                    }
                    let (sx, sz) = (sg.bx - sg.ax, sg.bz - sg.az);
                    let len = sx.hypot(sz);
                    let (ux, uz) = (sx / len, sz / len);
                    let along = (px - sg.ax) * ux + (pz - sg.az) * uz;
                    if along < -0.5 || along > len + 0.5 {
                        continue;
                    }
                    let align = ux * fx + uz * fz;
                    if align.abs() < 0.94 {
                        continue;
                    }
                    let lat = (px - sg.ax) * -uz + (pz - sg.az) * ux;
                    if lat < sg.span.0 - 0.5 || lat > sg.span.1 + 0.5 {
                        continue;
                    }
                    // seitliche Bewegung zur Straße (rechts positiv, im Sinn der Fahrtrichtung): sin des Winkels
                    let cross = fx * -uz + fz * ux;
                    let (lat_t, drift) = if align > 0.0 { (lat, cross) } else { (-lat, -cross) };
                    let score = (along.clamp(0.0, len) - along).abs() + (1.0 - align.abs()) * 10.0;
                    if best.as_ref().is_none_or(|b| score < b.0) {
                        best = Some((score, lat_t, drift, align < 0.0, sg));
                    }
                }
            }
        }
        let Some((_, lat, drift, flip, sg)) = best else {
            self.drift = 0.0;
            return (false, false);
        };
        let rev = sg.lines.iter().map(|&b| if flip { -b } else { b });
        // nächste Linie links und rechts der Lkw-Mitte
        let (mut left, mut right) = (None::<f64>, None::<f64>);
        for b in rev {
            if b <= lat {
                left = Some(left.map_or(b, |x: f64| x.max(b)));
            } else {
                right = Some(right.map_or(b, |x: f64| x.min(b)));
            }
        }
        let v = l.speed as f64 / 3.6 * drift;
        let k = (dt / 0.25).min(1.0);
        self.drift += (v - self.drift) * k;
        let reach = MARGIN + (self.drift.abs() * 0.4).min(0.5);
        let l_hit = left.is_some_and(|b| lat - b - HALF_WIDTH < reach) && self.drift < -MIN_DRIFT;
        let r_hit = right.is_some_and(|b| b - lat - HALF_WIDTH < reach) && self.drift > MIN_DRIFT;
        (l_hit, r_hit)
    }

    /// Straßen um den Lkw im Hintergrund laden (Kartendaten), wenn er sich weit genug entfernt hat
    fn load(&mut self, x: f64, z: f64, variant: &str) {
        if let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok((ax, az, v, roads)) => {
                    self.rx = None;
                    self.roads = roads.map(Arc::new);
                    self.at = Some((ax, az, v));
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(_) => self.rx = None,
            }
        }
        let fresh = self.at.as_ref().is_some_and(|(ax, az, v)| v == variant && (x - ax).hypot(z - az) < REFRESH);
        if fresh || self.rx.is_some() {
            return;
        }
        let (tx, rx) = channel();
        self.rx = Some(rx);
        let v = variant.to_string();
        std::thread::spawn(move || {
            let roads = crate::routing::roads_near(x, z, RADIUS, &v).ok().map(Roads::build);
            let _ = tx.send((x, z, v, roads));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routing::geometry::{ScenePiece, Side};

    fn road(two_way: bool) -> Roads {
        // gerade Straße nach Norden (z sinkt), je Richtung 2 Spuren à 4,5 m
        let sides = if two_way {
            vec![Side { from: 0.0, to: 9.0, lanes: 2 }, Side { from: -9.0, to: 0.0, lanes: 2 }]
        } else {
            vec![Side { from: -4.5, to: 4.5, lanes: 2 }]
        };
        let pc = ScenePiece { kind: "road", points: vec![[0.0, 0.0, 0.0], [0.0, -500.0, 0.0]], sides, two_way, color: None, z: None, marks: None, edges: None, height: None };
        Roads::build(vec![pc])
    }

    /// `deg`: Fahrtrichtung in Grad im Uhrzeigersinn ab Norden (0 = Norden = -z, Spiel-heading als Anteil einer Drehung)
    fn telem(x: f64, deg: f64, speed: f32) -> Telemetry {
        let mut t = Telemetry { connected: true, ..Default::default() };
        t.live = Some(crate::telemetry::Live { pos_x: x, pos_z: -250.0, heading: -deg / 360.0, speed, ..Default::default() });
        t
    }

    fn run(la: &mut LaneAssist, t: &Telemetry) -> (f32, f32) {
        let mut out = (0.0, 0.0);
        let mut now = Instant::now();
        for _ in 0..20 {
            now += Duration::from_millis(50);
            out = la.update(t, "sp", true, now);
        }
        out
    }

    fn assist(two_way: bool) -> LaneAssist {
        let mut la = LaneAssist::new();
        la.roads = Some(Arc::new(road(two_way)));
        la.at = Some((0.0, -250.0, "sp".into()));
        la
    }

    #[test]
    fn warns_only_when_drifting_onto_line() {
        // Spurmitte rechte Fahrspur der Gegenverkehrsstraße: x = 6,75 (rechts = +x bei Fahrt nach Norden)
        assert_eq!(run(&mut assist(true), &telem(6.75, 0.0, 80.0)), (0.0, 0.0), "mittig, gerade");
        assert_eq!(run(&mut assist(true), &telem(6.0, 0.0, 80.0)), (0.0, 0.0), "versetzt, aber parallel");
        // linke Außenkante nahe der Leitlinie bei 4,5, driftet nach links
        assert_eq!(run(&mut assist(true), &telem(5.85, -2.0, 80.0)), (1.0, 0.0), "driftet links auf die Linie");
        assert_eq!(run(&mut assist(true), &telem(7.6, 2.0, 80.0)), (0.0, 1.0), "driftet rechts auf den Rand");
        assert_eq!(run(&mut assist(true), &telem(5.85, 2.0, 80.0)), (0.0, 0.0), "nah an der Linie, fährt aber weg");
        assert_eq!(run(&mut assist(true), &telem(5.85, -2.0, 50.0)), (0.0, 0.0), "zu langsam");
        // Gegenrichtung (Süden): Spurmitte x = -6,75, nach links (aus Fahrersicht) = +x
        let t = telem(-5.85, 178.0, 80.0);
        assert_eq!(run(&mut assist(true), &t), (1.0, 0.0), "Gegenrichtung, driftet zur Mittellinie");
        // Einbahn: Mittellinie bei 0
        assert_eq!(run(&mut assist(false), &telem(-1.0, 2.0, 80.0)), (0.0, 1.0), "Einbahn, driftet rechts auf Leitlinie");
    }

    #[test]
    fn blinker_suppresses() {
        let mut t = telem(5.85, -2.0, 80.0);
        t.live.as_mut().unwrap().blinker_left_active = true;
        assert_eq!(run(&mut assist(true), &t), (0.0, 0.0));
        let mut la = assist(true);
        run(&mut la, &t);
        t.live.as_mut().unwrap().blinker_left_active = false;
        assert_eq!(run(&mut la, &t), (0.0, 0.0), "kurz nach dem Blinken noch still");
    }

    /// Echte Kartendaten (Hamburg): Lkw wird einer Straße zugeordnet, Querlage liegt in einer Spur
    #[test]
    #[ignore]
    fn real_roads_hamburg() {
        let t = crate::scene3d::tests::hamburg();
        let l = t.live.as_ref().unwrap();
        let roads = Roads::build(crate::routing::roads_near(l.pos_x, l.pos_z, RADIUS, "sp").unwrap());
        println!("{} Stücke", roads.segs.len());
        let mut la = LaneAssist::new();
        la.roads = Some(Arc::new(roads));
        la.at = Some((l.pos_x, l.pos_z, "sp".into()));
        let mut t2 = t.clone();
        t2.live.as_mut().unwrap().speed = 80.0;
        let out = la.detect(&t2, "sp", true, Instant::now(), 0.05);
        println!("Warnung {out:?}, Drift {:.2} m/s", la.drift);
    }
}

//! Weiche Bewegung der Fahrzeuge – Port von utils/vehicleTracks.ts. Jede Meldung kommt mit ihrer Zeit (Spieluhr,
//! sonst Ankunft) in einen kleinen Puffer; gezeichnet wird die Lage um eine Spanne zurück, zwischen den Meldungen
//! davor und danach gerechnet. Bleibt eine Meldung aus, fährt das Fahrzeug noch kurz weiter und bleibt dann stehen.

use std::collections::HashMap;

#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub t: f64,
    pub x: f64,
    pub z: f64,
    pub y: Option<f64>,
    pub heading: f64,
}

/// Eingang: id, Lage, Kurs (Bogenmaß), Spieluhr (ms) falls bekannt
#[derive(Clone, Copy, Debug)]
pub struct In {
    pub id: i64,
    pub x: f64,
    pub z: f64,
    pub y: Option<f64>,
    pub heading: f64,
    pub t: Option<f64>,
}

const DEFAULT_GAP: f64 = 66.0;
const MIN_DELAY: f64 = 50.0;
const MAX_DELAY: f64 = 220.0;
const MIN_DELAY_GAME: f64 = 50.0;
const MAX_AHEAD: f64 = 60.0;
const JUMP: f64 = 400.0;
const CLOCK_RESET: f64 = 1500.0;
const HISTORY_MS: f64 = 2000.0;
const MAX_SAMPLES: usize = 64;

fn lerp_angle(a: f64, b: f64, t: f64) -> f64 {
    let tau = std::f64::consts::TAU;
    let mut d = (b - a) % tau;
    if d > std::f64::consts::PI {
        d -= tau;
    }
    if d < -std::f64::consts::PI {
        d += tau;
    }
    a + d * t
}

#[derive(Default)]
pub struct Tracks {
    samples: HashMap<i64, Vec<Sample>>,
    gap: f64,
    last_change: f64,
    offset: Option<f64>,
    late: f64,
    stream_lag: f64,
    last_max_game: f64,
    render_t: Option<f64>,
    last_at: Option<f64>,
}

impl Tracks {
    pub fn new() -> Self {
        Tracks { gap: DEFAULT_GAP, ..Default::default() }
    }

    pub fn push(&mut self, list: &[In], now: f64) {
        let mut changed = false;
        let (mut max_game, mut min_game, mut max_step) = (0.0f64, f64::INFINITY, 0.0f64);
        let mut seen = std::collections::HashSet::new();
        for v in list {
            if !v.x.is_finite() || !v.z.is_finite() {
                continue;
            }
            seen.insert(v.id);
            let game = v.t.filter(|t| t.is_finite() && *t > 0.0);
            if let Some(g) = game {
                max_game = max_game.max(g);
                min_game = min_game.min(g);
            }
            let time = game.unwrap_or(now);
            let s = Sample { t: time, x: v.x, z: v.z, y: v.y, heading: v.heading };
            let entry = self.samples.entry(v.id).or_default();
            if let Some(last) = entry.last().copied() {
                if last.x == v.x && last.z == v.z && last.heading == v.heading {
                    continue;
                }
                changed = true;
                if (v.x - last.x).hypot(v.z - last.z) > JUMP || time <= last.t {
                    *entry = vec![s];
                } else {
                    if game.is_some() {
                        let dt = time - last.t;
                        if dt > max_step && dt < 1000.0 {
                            max_step = dt;
                        }
                    }
                    entry.push(s);
                    let cutoff = time - HISTORY_MS;
                    while entry.len() > MAX_SAMPLES || (entry.len() > 3 && entry[1].t < cutoff) {
                        entry.remove(0);
                    }
                }
            } else {
                changed = true;
                entry.push(s);
            }
        }
        if max_game > 0.0 {
            if max_game != self.last_max_game {
                self.last_max_game = max_game;
                self.observe(now, max_game);
            }
            if min_game < max_game {
                self.stream_lag = (max_game - min_game).min(400.0).max(self.stream_lag * 0.995);
            } else {
                self.stream_lag *= 0.995;
            }
        }
        if max_step > 4.0 {
            self.measure_gap(max_step);
        }
        self.samples.retain(|id, _| seen.contains(id));
        if changed && self.offset.is_none() {
            if self.last_change > 0.0 {
                self.measure_gap(now - self.last_change);
            }
            self.last_change = now;
        }
    }

    fn measure_gap(&mut self, d: f64) {
        if d > 4.0 && d < 3000.0 {
            self.gap = self.gap * 0.9 + d * 0.1;
        }
    }

    fn observe(&mut self, now: f64, game: f64) {
        let o = now - game;
        match self.offset {
            Some(off) if (o - off).abs() <= CLOCK_RESET => {
                if o < off {
                    self.offset = Some(off + (o - off) * 0.15);
                    return;
                }
                let late = (o - off).min(80.0);
                self.late = late.max(self.late * 0.99);
                self.offset = Some(off + late * 0.01);
            }
            _ => {
                self.offset = Some(o);
                self.late = 0.0;
                self.render_t = None;
            }
        }
    }

    fn delay(&self) -> f64 {
        if self.offset.is_some() {
            (self.late + self.stream_lag + self.gap * 1.15 + 15.0).clamp(MIN_DELAY_GAME, MAX_DELAY)
        } else {
            (self.gap * 1.1).clamp(MIN_DELAY, MAX_DELAY)
        }
    }

    /// Die Fahrzeuge zur Zeit `now`
    pub fn at(&mut self, now: f64) -> Vec<(i64, Sample)> {
        let target = self.offset.map(|o| now - o).unwrap_or(now) - self.delay();
        let t = if self.offset.is_some() {
            let rt = match (self.render_t, self.last_at) {
                (Some(rt), Some(la)) if now >= la && now - la <= 2000.0 && (target - rt).abs() <= 400.0 => {
                    let dt = now - la;
                    let next = rt + dt;
                    let err = target - next;
                    next + (err * (dt / 250.0).min(0.12)).clamp(-dt * 0.15, dt * 0.15)
                }
                _ => target,
            };
            self.render_t = Some(rt);
            self.last_at = Some(now);
            rt
        } else {
            target
        };
        let mut out = Vec::with_capacity(self.samples.len());
        for (&id, list) in &self.samples {
            let (Some(first), Some(last)) = (list.first(), list.last()) else { continue };
            let s = if list.len() == 1 || t <= first.t {
                *first
            } else if t >= last.t {
                let before = list[list.len() - 2];
                let span = last.t - before.t;
                let k = if span > 0.0 { (t - last.t).min(MAX_AHEAD) / span } else { 0.0 };
                Sample { t, x: last.x + (last.x - before.x) * k, z: last.z + (last.z - before.z) * k, y: last.y, heading: last.heading }
            } else {
                let mut i = 1;
                while i < list.len() - 1 && list[i].t < t {
                    i += 1;
                }
                let (a, b) = (list[i - 1], list[i]);
                let k = if b.t > a.t { (t - a.t) / (b.t - a.t) } else { 1.0 };
                Sample {
                    t,
                    x: a.x + (b.x - a.x) * k,
                    z: a.z + (b.z - a.z) * k,
                    y: match (a.y, b.y) {
                        (Some(ay), Some(by)) => Some(ay + (by - ay) * k),
                        _ => b.y,
                    },
                    heading: lerp_angle(a.heading, b.heading, k),
                }
            };
            out.push((id, s));
        }
        out
    }
}

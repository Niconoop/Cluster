//! Navi-Anweisungen für den nativen Tacho (Port von src/utils/navInstructionEngine.ts: buildLanes, formatDist,
//! extractTurnsFromRouteCoords, generateNextInstruction). Die Route kommt wie in der Karte aus dem GPS des Spiels,
//! nachgebaut mit dem Router (`routing::reconstruct`: genaue Linie, Abbiegepunkte aus den Fahrspuren der Kreuzungen).

use parking_lot::Mutex;
use std::sync::Arc;

pub type Pt = [f64; 2];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Left,
    SlightLeft,
    Straight,
    SlightRight,
    Right,
}

impl Dir {
    fn parse(s: &str) -> Dir {
        match s {
            "left" => Dir::Left,
            "slight-left" => Dir::SlightLeft,
            "slight-right" => Dir::SlightRight,
            "right" => Dir::Right,
            _ => Dir::Straight,
        }
    }
    fn is_right(self) -> bool {
        matches!(self, Dir::Right | Dir::SlightRight)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Turn,
    Straight,
    Roundabout,
    HighwayExit,
    HighwayEntry,
    UTurn,
}

impl Kind {
    fn parse(s: &str) -> Kind {
        match s {
            "roundabout" => Kind::Roundabout,
            "highway-exit" => Kind::HighwayExit,
            "highway-entry" => Kind::HighwayEntry,
            "u-turn" => Kind::UTurn,
            "straight" => Kind::Straight,
            _ => Kind::Turn,
        }
    }
}

/// Spurpfeil (Name wie im TypeScript, für die Symbole)
#[derive(Clone, Debug, PartialEq)]
pub struct Lane {
    pub kind: &'static str,
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Maneuver {
    pub action: String,
    pub sub: Option<String>,
    pub distance_text: String,
    pub kind: Kind,
    pub dir: Dir,
    pub lanes: Vec<Lane>,
    pub roundabout_exit: Option<u8>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Instruction {
    pub primary: Option<Maneuver>,
    /// Nächste Abbiegung danach: links/geradeaus/rechts und Abstand
    pub next: Option<(Dir, String)>,
}

#[derive(Clone, Debug)]
pub struct TurnPoint {
    pub x: f64,
    pub y: f64,
    pub kind: Kind,
    pub dir: Dir,
    pub abs_angle: f64,
    pub coord_idx: Option<usize>,
    pub end_coord_idx: Option<usize>,
    pub dist_along: Option<f64>,
    pub end_dist_along: Option<f64>,
    pub roundabout_exit: Option<u8>,
    pub maneuver: Option<&'static str>,
}

fn lane(kind: &'static str, active: bool) -> Lane {
    Lane { kind, active }
}

/// buildLanes: Spurpfeile je nach Spurzahl, Richtung und Art
fn build_lanes(count: u32, dir: Dir, kind: Kind, dist: Option<f64>, speed_limit: f64, abs_angle: Option<f64>) -> Vec<Lane> {
    let mut n = count as i32;
    if n <= 0 {
        n = if kind == Kind::HighwayExit {
            if speed_limit >= 90.0 { 3 } else { 2 }
        } else if speed_limit >= 90.0 {
            3
        } else if speed_limit > 80.0 {
            2
        } else {
            1
        };
    }
    let n = n.clamp(1, 5) as usize;
    let mut out = Vec::new();
    let far = dist.is_some_and(|d| {
        (kind == Kind::HighwayExit && d > 850.0) || (kind == Kind::Turn && d > 450.0) || (kind == Kind::Roundabout && d > 300.0)
    });
    if dir == Dir::Straight || kind == Kind::Straight || far {
        return vec![lane("straight", true); n];
    }
    if n == 1 {
        let k = if kind == Kind::HighwayExit || dir == Dir::SlightRight {
            "slight-right"
        } else {
            match dir {
                Dir::SlightLeft => "slight-left",
                Dir::Right => "right",
                Dir::Left => "left",
                _ => "straight",
            }
        };
        return vec![lane(k, true)];
    }
    if kind == Kind::HighwayExit || matches!(dir, Dir::SlightRight | Dir::SlightLeft) {
        let two = n >= 3 && abs_angle.is_none_or(|a| a >= 22.0);
        if dir.is_right() {
            match n {
                2 => out.extend([lane("straight", false), lane("slight-right", true)]),
                3 if two => out.extend([lane("straight", false), lane("straight-right", true), lane("slight-right", true)]),
                3 => out.extend([lane("straight", false), lane("straight", false), lane("slight-right", true)]),
                _ => {
                    out.extend(std::iter::repeat_n(lane("straight", false), n - 2));
                    out.extend([lane("straight-right", true), lane("slight-right", true)]);
                }
            }
        } else {
            match n {
                2 => out.extend([lane("slight-left", true), lane("straight", false)]),
                3 if two => out.extend([lane("slight-left", true), lane("straight-left", true), lane("straight", false)]),
                3 => out.extend([lane("slight-left", true), lane("straight", false), lane("straight", false)]),
                _ => {
                    out.extend([lane("slight-left", true), lane("straight-left", true)]);
                    out.extend(std::iter::repeat_n(lane("straight", false), n - 2));
                }
            }
        }
        return out;
    }
    if kind == Kind::Roundabout {
        return match n {
            2 => vec![lane("straight-left", true), lane("straight-right", true)],
            _ => vec![lane("left", false), lane("straight", true), lane("straight-right", true)],
        };
    }
    if kind == Kind::UTurn || abs_angle.is_some_and(|a| a >= 135.0) {
        out.push(lane("u-turn", true));
        out.extend(std::iter::repeat_n(lane("straight", false), n - 1));
        return out;
    }
    let two_turn = abs_angle.is_some_and(|a| a >= 55.0);
    match dir {
        Dir::Right => match n {
            2 => out.extend([lane("straight", false), lane("straight-turn-right", true)]),
            3 if two_turn => out.extend([lane("straight", false), lane("straight-turn-right", true), lane("right", true)]),
            3 => out.extend([lane("straight-turn-left", false), lane("straight", false), lane("straight-turn-right", true)]),
            _ => {
                out.push(lane("left", false));
                out.extend(std::iter::repeat_n(lane("straight", false), n - 3));
                out.extend([lane("straight-turn-right", true), lane("right", true)]);
            }
        },
        Dir::Left => match n {
            2 => out.extend([lane("straight-turn-left", true), lane("straight", false)]),
            3 if two_turn => out.extend([lane("left", true), lane("straight-turn-left", true), lane("straight", false)]),
            3 => out.extend([lane("straight-turn-left", true), lane("straight", false), lane("straight-turn-right", false)]),
            _ => {
                out.extend([lane("left", true), lane("straight-left", true)]);
                out.extend(std::iter::repeat_n(lane("straight", false), n - 3));
                out.push(lane("straight-turn-right", false));
            }
        },
        _ => out = vec![lane("straight", true); n],
    }
    out
}

pub fn format_dist(d: f64) -> String {
    if d <= 25.0 {
        "Jetzt".into()
    } else if d < 200.0 {
        format!("{} m", ((d / 10.0).round() * 10.0) as i64)
    } else if d < 1000.0 {
        format!("{} m", ((d / 50.0).round() * 50.0) as i64)
    } else {
        format!("{:.1} km", d / 1000.0)
    }
}

/// extractTurnsFromRouteCoords: Abbiegungen aus der Krümmung der Linie (nur ohne Router-Daten)
pub fn extract_turns(route: &[Pt]) -> Vec<TurnPoint> {
    let n = route.len();
    if n < 4 {
        return Vec::new();
    }
    let mut cum = vec![0.0; n];
    for i in 1..n {
        cum[i] = cum[i - 1] + (route[i][0] - route[i - 1][0]).hypot(route[i][1] - route[i - 1][1]);
    }
    let total = cum[n - 1];
    if total < 20.0 {
        return Vec::new();
    }
    let point_at = |d: f64| -> Pt {
        if d <= 0.0 {
            return route[0];
        }
        if d >= total {
            return route[n - 1];
        }
        let idx = cum.partition_point(|&c| c < d).max(1);
        let (d0, d1) = (cum[idx - 1], cum[idx]);
        if d1 - d0 <= 0.001 {
            return route[idx];
        }
        let t = (d - d0) / (d1 - d0);
        [route[idx - 1][0] + t * (route[idx][0] - route[idx - 1][0]), route[idx - 1][1] + t * (route[idx][1] - route[idx - 1][1])]
    };
    let delta_at = |d: f64, w: f64| -> f64 {
        let (b, c, f) = (point_at(d - w), point_at(d), point_at(d + w));
        let hin = (c[1] - b[1]).atan2(c[0] - b[0]).to_degrees();
        let hout = (f[1] - c[1]).atan2(f[0] - c[0]).to_degrees();
        let mut delta = hout - hin;
        while delta > 180.0 {
            delta -= 360.0;
        }
        while delta < -180.0 {
            delta += 360.0;
        }
        delta
    };
    // Kreisel: anhaltende Krümmung nach links
    struct Rb {
        start: f64,
        end: f64,
        entry: Pt,
        exit: u8,
        angle: f64,
    }
    let mut rbs: Vec<Rb> = Vec::new();
    let mut cur: Vec<(f64, f64)> = Vec::new();
    let mut d = 10.0;
    while d < total - 10.0 {
        let delta = delta_at(d, 8.0);
        let rate = delta.abs() / 16.0;
        if delta < -6.0 && (0.65..=4.5).contains(&rate) {
            cur.push((d, rate));
        } else {
            if cur.len() >= 6 {
                let (start, end) = (cur[0].0, cur[cur.len() - 1].0);
                let span = end - start;
                if (16.0..=180.0).contains(&span) {
                    let avg = cur.iter().map(|c| c.1).sum::<f64>() / cur.len() as f64;
                    let arc = avg * span;
                    let exit = if arc >= 145.0 { 4 } else if arc >= 100.0 { 3 } else if arc >= 55.0 { 2 } else { 1 };
                    rbs.push(Rb { start, end, entry: point_at(start), exit, angle: arc.round() });
                }
            }
            cur.clear();
        }
        d += 2.5;
    }
    struct Raw {
        idx: usize,
        dist: f64,
        dmed: f64,
        rt: f64,
        rm: f64,
        sharp: bool,
    }
    let mut raws: Vec<Raw> = Vec::new();
    #[allow(clippy::needless_range_loop)]
    for i in 1..n - 1 {
        let dc = cum[i];
        if dc < 10.0 || dc > total - 10.0 || rbs.iter().any(|r| dc >= r.start - 10.0 && dc <= r.end + 20.0) {
            continue;
        }
        let dt = delta_at(dc, 8.0);
        let dm = delta_at(dc, 16.0);
        let (rt, rm) = (dt.abs() / 16.0, dm.abs() / 32.0);
        let sharp = dt.abs() >= 38.0 && rt >= 1.25;
        let exit = dm.abs() >= 24.0 && (0.45..1.35).contains(&rm);
        if sharp || exit {
            raws.push(Raw { idx: i, dist: dc, dmed: dm, rt, rm, sharp });
        }
    }
    let mut out: Vec<TurnPoint> = rbs
        .iter()
        .map(|r| TurnPoint {
            x: r.entry[0],
            y: r.entry[1],
            kind: Kind::Roundabout,
            dir: Dir::Left,
            abs_angle: r.angle,
            coord_idx: None,
            end_coord_idx: None,
            dist_along: Some(r.start),
            end_dist_along: Some(r.end),
            roundabout_exit: Some(r.exit),
            maneuver: None,
        })
        .collect();
    let flush = |c: &[Raw], out: &mut Vec<TurnPoint>| {
        let Some(apex) = c.iter().max_by(|a, b| a.rt.max(a.rm).total_cmp(&b.rt.max(b.rm))) else { return };
        let ang = delta_at(apex.dist, 14.0);
        let abs = ang.abs();
        if abs < 24.0 {
            return;
        }
        let right = ang > 0.0;
        let (kind, dir) = if abs >= 140.0 {
            (Kind::UTurn, Dir::Left)
        } else if abs >= 42.0 && apex.sharp {
            (Kind::Turn, if right { Dir::Right } else { Dir::Left })
        } else if abs < 45.0 {
            (Kind::HighwayExit, if right { Dir::SlightRight } else { Dir::SlightLeft })
        } else {
            (Kind::Turn, if right { Dir::Right } else { Dir::Left })
        };
        out.push(TurnPoint {
            x: route[apex.idx][0],
            y: route[apex.idx][1],
            kind,
            dir,
            abs_angle: abs.round(),
            coord_idx: Some(apex.idx),
            end_coord_idx: None,
            dist_along: Some(apex.dist),
            end_dist_along: None,
            roundabout_exit: None,
            maneuver: None,
        });
    };
    let mut cluster: Vec<Raw> = Vec::new();
    for m in raws {
        if let Some(prev) = cluster.last() {
            let same = (prev.dmed > 0.0) == (m.dmed > 0.0) && prev.dmed != 0.0 && m.dmed != 0.0;
            if !(same && m.dist - prev.dist < 35.0) {
                flush(&cluster, &mut out);
                cluster.clear();
            }
        }
        cluster.push(m);
    }
    flush(&cluster, &mut out);
    out.sort_by(|a, b| a.dist_along.unwrap_or(0.0).total_cmp(&b.dist_along.unwrap_or(0.0)));
    out
}

/// generateNextInstruction
pub fn next_instruction(route: &[Pt], px: f64, py: f64, dest: Option<&str>, lanes: &[u32], turns: &[TurnPoint], heading: f64, speed_limit: f64) -> Instruction {
    let mut result = Instruction::default();
    let n = route.len();
    if n < 2 {
        return result;
    }
    // Nächster Punkt, Gegenrichtung bestraft (sonst springt es auf die andere Fahrbahn)
    let heading_deg = ((0.5 - heading) * 360.0 % 360.0 + 360.0) % 360.0;
    let mut best = 0;
    let mut min = f64::INFINITY;
    for i in 0..n {
        let (dx, dy) = (route[i][0] - px, route[i][1] - py);
        let mut d2 = dx * dx + dy * dy;
        if i < n - 1 {
            let (sx, sy) = (route[i + 1][0] - route[i][0], route[i + 1][1] - route[i][1]);
            let seg = (sx.atan2(-sy).to_degrees() + 360.0) % 360.0;
            let mut diff = (seg - heading_deg).abs();
            while diff > 180.0 {
                diff = 360.0 - diff;
            }
            if diff > 90.0 {
                d2 += 2500.0;
            }
        }
        if d2 < min {
            min = d2;
            best = i;
        }
    }
    let mut cum = vec![0.0; n];
    for i in 1..n {
        cum[i] = cum[i - 1] + (route[i][0] - route[i - 1][0]).hypot(route[i][1] - route[i - 1][1]);
    }
    let along = cum[best];
    let rem = (cum[n - 1] - along).max(0.0);
    let lane_count = lanes.get(best).copied().unwrap_or(0);
    let toward = dest.map(|d| format!("Richtung {d}"));
    if rem <= 35.0 {
        result.primary = Some(Maneuver {
            action: "Ziel erreicht".into(),
            sub: Some(dest.map(|d| format!("Sie haben {d} erreicht")).unwrap_or_else(|| "Sie haben Ihr Ziel erreicht".into())),
            distance_text: "Jetzt".into(),
            kind: Kind::Straight,
            dir: Dir::Straight,
            lanes: build_lanes(lane_count, Dir::Straight, Kind::Straight, Some(rem), speed_limit, None),
            roundabout_exit: None,
        });
        return result;
    }
    struct Det<'a> {
        dist: f64,
        tp: &'a TurnPoint,
    }
    let mut det: Vec<Det> = Vec::new();
    for tp in turns {
        let idx = match tp.coord_idx.filter(|i| *i < n) {
            Some(i) => i,
            None => (0..n)
                .min_by(|&a, &b| {
                    let da = (route[a][0] - tp.x).powi(2) + (route[a][1] - tp.y).powi(2);
                    let db = (route[b][0] - tp.x).powi(2) + (route[b][1] - tp.y).powi(2);
                    da.total_cmp(&db)
                })
                .unwrap_or(0),
        };
        let tp_along = tp.dist_along.unwrap_or(cum[idx]);
        let rel = tp_along - along;
        let end_idx = tp.end_coord_idx.filter(|i| *i < n);
        let cleared = match tp.kind {
            Kind::Roundabout => {
                let end = tp.end_dist_along.or(end_idx.map(|i| cum[i])).unwrap_or(tp_along + 40.0);
                along > end + 18.0
            }
            Kind::HighwayExit => rel < -30.0,
            _ => rel < -22.0,
        };
        if !cleared {
            det.push(Det { dist: rel.max(0.0), tp });
        }
    }
    det.sort_by(|a, b| a.dist.total_cmp(&b.dist));
    let Some(next) = det.first() else {
        result.primary = Some(Maneuver {
            action: "Dem Straßenverlauf folgen".into(),
            sub: toward,
            distance_text: format_dist(rem),
            kind: Kind::Straight,
            dir: Dir::Straight,
            lanes: build_lanes(lane_count, Dir::Straight, Kind::Straight, Some(rem), speed_limit, None),
            roundabout_exit: None,
        });
        return result;
    };
    let dist = next.dist;
    let tp = next.tp;
    let now = dist < 25.0;
    let is_right = tp.dir.is_right();
    let (word, word_cap) = if is_right { ("rechts", "Rechts") } else { ("links", "Links") };
    let (action, kind, dir) = match tp.maneuver.filter(|m| *m != "roundabout") {
        Some(m) => {
            let r = m.contains("right");
            let (side, cap) = if r { ("rechts", "Rechts") } else { ("links", "Links") };
            let slight = if r { Dir::SlightRight } else { Dir::SlightLeft };
            let full = if r { Dir::Right } else { Dir::Left };
            if m == "u-turn" {
                ((if now { "Jetzt wenden" } else { "Bitte wenden" }).to_string(), Kind::UTurn, Dir::Left)
            } else if m.starts_with("exit-") {
                (if now { format!("Jetzt Ausfahrt {side} nehmen") } else { format!("Ausfahrt {side} nehmen") }, Kind::HighwayExit, slight)
            } else if m.starts_with("keep-") {
                (if now { format!("Jetzt {side} halten") } else { format!("{cap} halten") }, Kind::HighwayExit, slight)
            } else if m.starts_with("slight-") {
                (if now { format!("Jetzt leicht {side} abbiegen") } else { format!("Leicht {side} abbiegen") }, Kind::Turn, slight)
            } else if m.starts_with("sharp-") {
                (if now { format!("Jetzt scharf {side} abbiegen") } else { format!("Scharf {side} abbiegen") }, Kind::Turn, full)
            } else {
                (if now { format!("Jetzt {side} abbiegen") } else { format!("{cap} abbiegen") }, Kind::Turn, full)
            }
        }
        None => {
            let slight = if is_right { Dir::SlightRight } else { Dir::SlightLeft };
            let full = if is_right { Dir::Right } else { Dir::Left };
            if tp.kind == Kind::Roundabout {
                let exit = tp.roundabout_exit.map(|e| format!("{e}.")).unwrap_or_else(|| "nächste".into());
                (if now { format!("Jetzt die {exit} Ausfahrt nehmen") } else { format!("Im Kreisverkehr die {exit} Ausfahrt nehmen") }, Kind::Roundabout, Dir::Left)
            } else if tp.kind == Kind::HighwayExit {
                (if now { format!("Jetzt Ausfahrt {word} nehmen") } else { format!("Ausfahrt {word} nehmen") }, Kind::HighwayExit, slight)
            } else if tp.kind == Kind::HighwayEntry {
                ((if now { "Jetzt auf Autobahn auffahren" } else { "Auf Autobahn auffahren" }).to_string(), Kind::HighwayEntry, slight)
            } else if tp.abs_angle >= 135.0 {
                ((if now { "Jetzt wenden" } else { "Bitte wenden" }).to_string(), Kind::UTurn, Dir::Left)
            } else if tp.abs_angle >= 115.0 {
                (if now { format!("Jetzt scharf {word} abbiegen") } else { format!("Scharf {word} abbiegen") }, Kind::Turn, full)
            } else if tp.abs_angle >= 28.0 {
                (if now { format!("Jetzt {word} abbiegen") } else { format!("{word_cap} abbiegen") }, Kind::Turn, full)
            } else {
                (if now { format!("Jetzt {word} halten") } else { format!("{word_cap} halten") }, Kind::HighwayExit, slight)
            }
        }
    };
    result.primary = Some(Maneuver {
        action,
        sub: toward,
        distance_text: format_dist(dist),
        kind,
        dir,
        lanes: build_lanes(lane_count, dir, kind, Some(dist), speed_limit, Some(tp.abs_angle)),
        roundabout_exit: tp.roundabout_exit,
    });
    result.next = det.get(1).map(|t| {
        let d = match t.tp.dir {
            Dir::SlightLeft | Dir::Left => Dir::Left,
            Dir::SlightRight | Dir::Right => Dir::Right,
            Dir::Straight => Dir::Straight,
        };
        (d, format_dist(t.dist))
    });
    result
}

// ── Route aus dem Spiel-GPS (einmal je Route nachgebaut, im Hintergrund) ─────────────────────────────────────────

pub struct Route {
    pub coords: Vec<Pt>,
    pub turns: Vec<TurnPoint>,
    pub lanes: Vec<u32>,
}

struct Cache {
    key: u64,
    route: Option<Arc<Route>>,
    building: bool,
    built_at: Option<std::time::Instant>,
    /// Ziel der gemerkten Route (letzter Wegpunkt) und ob sie vom Router nachgebaut ist
    dest: Option<[f32; 2]>,
    rebuilt: bool,
}

static CACHE: Mutex<Cache> = Mutex::new(Cache { key: 0, route: None, building: false, built_at: None, dest: None, rebuilt: false });
/// Der Nachbau mit dem Router ist teuer (Straßengraph, Suche): höchstens so oft. Die GPS-Linie des Spiels ändert sich
/// beim Fahren laufend (vorne fallen Punkte weg) – ohne Grenze lief er fast ununterbrochen neben dem Spiel.
const REBUILD_EVERY: std::time::Duration = std::time::Duration::from_secs(15);

fn key_of(wps: &[[f32; 3]]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    wps.len().hash(&mut h);
    for w in wps.iter().step_by((wps.len() / 32).max(1)) {
        w[0].to_bits().hash(&mut h);
        w[2].to_bits().hash(&mut h);
    }
    h.finish()
}

fn turn_from_router(t: &crate::routing::geometry::TurnPoint) -> TurnPoint {
    TurnPoint {
        x: t.x,
        y: t.y,
        kind: Kind::parse(t.kind),
        dir: Dir::parse(t.dir),
        abs_angle: t.abs_angle,
        coord_idx: Some(t.coord_idx),
        end_coord_idx: t.end_coord_idx,
        dist_along: None,
        end_dist_along: None,
        roundabout_exit: t.roundabout_exit,
        maneuver: t.maneuver,
    }
}

/// Route zur GPS-Linie des Spiels: sofort die einfache (Linie + Krümmung), der Nachbau mit dem Router folgt im Hintergrund
pub fn route_for(wps: &[[f32; 3]], vehicle: (f64, f64)) -> Option<Arc<Route>> {
    if wps.len() < 2 {
        return None;
    }
    let key = key_of(wps);
    let mut c = CACHE.lock();
    if c.key == key {
        return c.route.clone();
    }
    let last = wps[wps.len() - 1];
    let dest = [last[0], last[2]];
    let may_build = !c.building && c.built_at.is_none_or(|t| t.elapsed() >= REBUILD_EVERY) && crate::routing::map_dir().is_some();
    // Gleiches Ziel, nur die Linie hat sich beim Fahren verkürzt: die nachgebaute Route bleibt, bis wieder gebaut
    // werden darf (der Schlüssel bleibt alt, dann wird neu gebaut).
    let same_dest = c.dest.is_some_and(|d| (d[0] - dest[0]).hypot(d[1] - dest[1]) < 50.0);
    if !may_build && same_dest && c.rebuilt {
        return c.route.clone();
    }
    let raw: Vec<Pt> = wps.iter().map(|w| [w[0] as f64, w[2] as f64]).collect();
    let simple = Arc::new(Route { turns: extract_turns(&raw), coords: raw.clone(), lanes: Vec::new() });
    c.key = key;
    c.dest = Some(dest);
    c.rebuilt = false;
    c.route = Some(simple.clone());
    if may_build {
        c.building = true;
        c.built_at = Some(std::time::Instant::now());
        std::thread::Builder::new()
            .name("cluster-nav-route".into())
            .spawn(move || {
                let r = crate::routing::reconstruct(&raw, Some(vehicle));
                let mut c = CACHE.lock();
                c.building = false;
                if c.key != key {
                    return;
                }
                if let Some(r) = r.filter(|r| r.success && r.coordinates.len() >= 2) {
                    let turns = r.turn_points.as_ref().map(|t| t.iter().map(turn_from_router).collect()).unwrap_or_default();
                    c.route = Some(Arc::new(Route { coords: r.coordinates.clone(), turns, lanes: r.segment_lanes.clone().unwrap_or_default() }));
                    c.rebuilt = true;
                }
            })
            .ok();
    }
    Some(simple)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn right_turn_is_found_and_announced() {
        // 300 m geradeaus nach Osten (+x), dann 300 m nach Süden (+z): in ETS2 eine Rechtskurve
        let mut route: Vec<Pt> = (0..=60).map(|i| [i as f64 * 5.0, 0.0]).collect();
        route.extend((1..=60).map(|i| [300.0, i as f64 * 5.0]));
        let turns = extract_turns(&route);
        assert_eq!(turns.len(), 1, "{turns:?}");
        assert_eq!(turns[0].dir, Dir::Right);
        // Lkw bei x = 100 Richtung Osten (Kurs 0.75 = Osten)
        let inst = next_instruction(&route, 100.0, 0.0, Some("Hamburg"), &[], &turns, 0.75, 50.0);
        let p = inst.primary.unwrap();
        assert_eq!(p.kind, Kind::Turn);
        assert_eq!(p.dir, Dir::Right);
        assert_eq!(p.action, "Rechts abbiegen");
        assert_eq!(p.distance_text, "200 m");
    }
}

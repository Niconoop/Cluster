//! Routen-Geometrie aus einem Knotenpfad (buildRouteGeometryFromNodePath in route-service.ts):
//! Hermite-Splines der Straßen, Fahrbahnversatz geteilter Straßen, Prefab-navCurves durch Kreuzungen/Kreisel/Rampen,
//! glatte Übergänge (w(u) = 3u² − 2u³) und Abbiegepunkte, die nur an echten Kreuzungen entstehen.

use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::f64::consts::PI;

use super::graph::{Graph, Idx, NodeInfo, Pose, PrefabDesc, PrefabItem, RoadInfo, SceneAreas, SceneOverlay};
use super::maneuver::Turn;

pub type Pt = [f64; 2];

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TurnPoint {
    pub x: f64,
    pub y: f64,
    pub bearing: f64,
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub dir: &'static str,
    pub abs_angle: f64,
    pub coord_idx: usize,
    /// Anweisung nach den Fahrspuren der Kreuzung (maneuver.rs): left, slight-right, keep-left, exit-right,
    /// u-turn, roundabout …
    #[serde(skip_serializing_if = "Option::is_none")]
    pub maneuver: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub roundabout_exit: Option<u8>,
    /// Letzter Koordinatenindex im Prefab (Ende des Kreisels/der Kreuzung)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_coord_idx: Option<usize>,
}

fn hypot(a: f64, b: f64) -> f64 {
    a.hypot(b)
}

fn is_uk_coord(x: f64, y: f64) -> bool {
    let sx = (x / 4000.0).floor();
    let sy = (y / 4000.0).floor();
    sx <= -8.0 && sy <= -2.0 && !(sx == -8.0 && sy == -2.0)
}

/// Seitlicher Abstand der Fahrbahn einer geteilten Straße von ihrer Mittellinie (wie maps-main map.ts)
fn road_half_offset(r: &RoadInfo) -> f64 {
    let offset = if r.maybe_divided && r.lane_offset != 0.0 { r.lane_offset } else { r.offset };
    if offset.is_nan() || offset <= 0.0 {
        return 0.0;
    }
    offset / 2.0 + ((r.lanes_left + r.lanes_right) as f64 / 4.0) * 4.5
}

/// Verschiebt eine Linie um `shift` m nach rechts (in Fahrtrichtung), entlang der Winkelhalbierenden
fn offset_polyline(pts: &[Pt], shift: f64) -> Vec<Pt> {
    if pts.len() < 2 || shift.abs() < 1e-3 {
        return pts.to_vec();
    }
    let n = pts.len();
    (0..n)
        .map(|i| {
            let pt = pts[i];
            let (mut ux, mut uy) = (0.0, 0.0);
            if i > 0 {
                let (dx, dy) = (pt[0] - pts[i - 1][0], pt[1] - pts[i - 1][1]);
                let len = hypot(dx, dy);
                if len > 1e-6 {
                    ux += dx / len;
                    uy += dy / len;
                }
            }
            if i + 1 < n {
                let (dx, dy) = (pts[i + 1][0] - pt[0], pts[i + 1][1] - pt[1]);
                let len = hypot(dx, dy);
                if len > 1e-6 {
                    ux += dx / len;
                    uy += dy / len;
                }
            }
            let ul = hypot(ux, uy);
            if ul > 1e-6 {
                ux /= ul;
                uy /= ul;
            }
            [pt[0] - uy * shift, pt[1] + ux * shift]
        })
        .collect()
}

fn normalize_angle_delta(delta: f64) -> f64 {
    let mut d = delta % (PI * 2.0);
    if d > PI {
        d -= PI * 2.0;
    }
    if d < -PI {
        d += PI * 2.0;
    }
    d
}

/// Kubischer Hermite-Spline wie im Spiel (Tangenten = Richtung × Abstand)
fn spline(start: Pose, end: Pose, steps: Option<usize>) -> Vec<Pt> {
    let (p0, p1) = ([start.x, start.y], [end.x, end.y]);
    let (dx, dy) = (p1[0] - p0[0], p1[1] - p0[1]);
    let dist = (dx * dx + dy * dy).sqrt();
    if dist < 0.1 {
        return vec![p0, p1];
    }
    let steps = steps
        .unwrap_or_else(|| {
            let delta_rot = normalize_angle_delta(end.rotation - start.rotation).abs();
            let dist_steps = (dist / 6.0).ceil() as usize;
            let curve_steps = (delta_rot * 16.0).ceil() as usize;
            40.min(8.max(dist_steps).max(curve_steps))
        })
        .max(1);
    let m0 = [start.rotation.cos() * dist, start.rotation.sin() * dist];
    let m1 = [end.rotation.cos() * dist, end.rotation.sin() * dist];
    (0..=steps)
        .map(|i| {
            let t = i as f64 / steps as f64;
            let (t2, t3) = (t * t, t * t * t);
            let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
            let h10 = t3 - 2.0 * t2 + t;
            let h01 = -2.0 * t3 + 3.0 * t2;
            let h11 = t3 - t2;
            [
                h00 * p0[0] + h10 * m0[0] + h01 * p1[0] + h11 * m1[0],
                h00 * p0[1] + h10 * m0[1] + h01 * p1[1] + h11 * m1[1],
            ]
        })
        .collect()
}

/// Spline für Abschnitte ohne Straße/Prefab: Drehungen an der Sehne ausgerichtet (höchstens 75° Abweichung)
fn fallback_spline(start: Pose, end: Pose) -> Vec<Pt> {
    let (dx, dy) = (end.x - start.x, end.y - start.y);
    if hypot(dx, dy) < 0.5 {
        return vec![[start.x, start.y], [end.x, end.y]];
    }
    let chord = dy.atan2(dx);
    let align = |rot: f64| {
        let mut r = rot;
        if normalize_angle_delta(r - chord).abs() > PI / 2.0 {
            r += PI;
        }
        let delta = normalize_angle_delta(r - chord);
        let max_dev = 75.0 * PI / 180.0;
        if delta > max_dev {
            chord + max_dev
        } else if delta < -max_dev {
            chord - max_dev
        } else {
            r
        }
    };
    spline(
        Pose { x: start.x, y: start.y, rotation: align(start.rotation) },
        Pose { x: end.x, y: end.y, rotation: align(end.rotation) },
        None,
    )
}

fn pose(n: &NodeInfo) -> Pose {
    Pose { x: n.x, y: n.y, rotation: n.rotation }
}

// ── Prefabs ──────────────────────────────────────────────────────────────────────────────────────────────────────

fn rotate_right(arr: &[u64], count: usize) -> Vec<u64> {
    if arr.is_empty() || count == 0 {
        return arr.to_vec();
    }
    let c = count % arr.len();
    if c == 0 {
        return arr.to_vec();
    }
    [&arr[arr.len() - c..], &arr[..arr.len() - c]].concat()
}

fn to_map_position_with<'a>(px: f64, py: f64, item: &PrefabItem, desc: &PrefabDesc, node_of: impl Fn(u64) -> Option<&'a NodeInfo>) -> Pt {
    let (Some(origin), Some(node)) = (desc.nodes.get(item.origin_node_index), item.node_uids.first().and_then(|u| node_of(*u)))
    else {
        return [px, py];
    };
    let (sx, sy) = (node.x - origin.x, node.y - origin.y);
    let rot = node.rotation - origin.rotation;
    let (cos, sin) = (rot.cos(), rot.sin());
    let (dx, dy) = (px + sx - node.x, py + sy - node.y);
    [node.x + dx * cos - dy * sin, node.y + dx * sin + dy * cos]
}

fn to_map_position(px: f64, py: f64, item: &PrefabItem, desc: &PrefabDesc, g: &Graph) -> Pt {
    to_map_position_with(px, py, item, desc, |u| g.node_by_uid(u))
}

/// Alle Kurvenketten ab einer Eingangsspur: (Endknoten des Prefabs, Kurvenindizes)
pub(super) fn curve_paths(desc: &PrefabDesc, input_lane: i64) -> Vec<(usize, Vec<i64>)> {
    let mut ending: HashMap<i64, usize> = HashMap::new();
    for (ni, node) in desc.nodes.iter().enumerate() {
        for &lane in &node.output_lanes {
            ending.insert(lane, ni);
        }
    }
    fn paths(desc: &PrefabDesc, ending: &HashMap<i64, usize>, curve: i64, visited: &HashSet<i64>) -> Vec<(usize, Vec<i64>)> {
        if visited.contains(&curve) {
            return Vec::new();
        }
        let mut next_visited = visited.clone();
        next_visited.insert(curve);
        let mut out = Vec::new();
        if let Some(&n) = ending.get(&curve) {
            out.push((n, Vec::new()));
        }
        if let Some(c) = usize::try_from(curve).ok().and_then(|i| desc.nav_curves.get(i)) {
            for &next in &c.next_lines {
                for (end, mut chain) in paths(desc, ending, next, &next_visited) {
                    chain.insert(0, next);
                    out.push((end, chain));
                }
            }
        }
        out
    }
    paths(desc, &ending, input_lane, &HashSet::new())
        .into_iter()
        .map(|(end, mut chain)| {
            chain.insert(0, input_lane);
            (end, chain)
        })
        .collect()
}

/// Das Prefab, dessen Enden `s` und `e` sind, seine Beschreibung und die Knoten-Indizes von `s` und `e` darin
fn prefab_span<'g>(s: &NodeInfo, e: &NodeInfo, shared: Option<u64>, g: &'g Graph) -> Option<(&'g PrefabItem, &'g PrefabDesc, usize, usize)> {
    let fits = |pf: &PrefabItem| pf.node_uids.contains(&s.uid) && pf.node_uids.contains(&e.uid);
    let item = shared
        .and_then(|u| g.prefabs.get(&u))
        .filter(|pf| fits(pf))
        .or_else(|| {
            [s.fwd_item, s.bwd_item, e.fwd_item, e.bwd_item]
                .into_iter()
                .filter(|&u| u != 0)
                .filter_map(|u| g.prefabs.get(&u))
                .find(|pf| fits(pf))
        })?;
    let desc = g.descs.get(&item.token)?;
    if desc.nav_curves.is_empty() {
        return None;
    }
    let targets = rotate_right(&item.node_uids, item.origin_node_index);
    let start_i = targets.iter().position(|&u| u == s.uid)?;
    let end_i = targets.iter().position(|&u| u == e.uid)?;
    Some((item, desc, start_i, end_i))
}

fn prefab_curve_points(s: &NodeInfo, e: &NodeInfo, shared: Option<u64>, g: &Graph) -> Option<Vec<Pt>> {
    let (item, desc, start_i, end_i) = prefab_span(s, e, shared, g)?;
    let s_desc = desc.nodes.get(start_i)?;
    if s_desc.input_lanes.is_empty() {
        return None;
    }
    let mut chains: Vec<Vec<i64>> = Vec::new();
    for &lane in &s_desc.input_lanes {
        let mut matches: Vec<Vec<i64>> =
            curve_paths(desc, lane).into_iter().filter(|(end, c)| *end == end_i && !c.is_empty()).map(|(_, c)| c).collect();
        if !matches.is_empty() {
            matches.sort_by_key(|c| c.len());
            chains.push(matches.swap_remove(0));
        }
    }
    if chains.is_empty() {
        return None;
    }

    let sample = |chain: &[i64]| -> Vec<Pt> {
        let mut pts: Vec<Pt> = Vec::new();
        for &ci in chain {
            let Some(curve) = usize::try_from(ci).ok().and_then(|i| desc.nav_curves.get(i)) else { continue };
            for p in spline(curve.start, curve.end, None) {
                let mapped = to_map_position(p[0], p[1], item, desc, g);
                match pts.last() {
                    Some(last) if hypot(mapped[0] - last[0], mapped[1] - last[1]) <= 0.08 => {}
                    _ => pts.push(mapped),
                }
            }
        }
        pts
    };

    // Mehrere parallele Spuren: äußere und innere nach Bogenlänge mitteln, damit die Linie mittig liegt
    if chains.len() >= 2 {
        let first = sample(&chains[0]);
        let last = sample(&chains[chains.len() - 1]);
        if first.len() >= 2 && last.len() >= 2 {
            let cum = |poly: &[Pt]| {
                let mut c = vec![0.0];
                for i in 1..poly.len() {
                    c.push(c[i - 1] + hypot(poly[i][0] - poly[i - 1][0], poly[i][1] - poly[i - 1][1]));
                }
                c
            };
            let resample = |poly: &[Pt], u: f64| -> Pt {
                if u <= 0.0 {
                    return poly[0];
                }
                if u >= 1.0 {
                    return poly[poly.len() - 1];
                }
                let c = cum(poly);
                let total = c[c.len() - 1];
                if total < 1e-6 {
                    return poly[0];
                }
                let target = u * total;
                for i in 0..c.len() - 1 {
                    if target >= c[i] && target <= c[i + 1] {
                        let seg = c[i + 1] - c[i];
                        let t = if seg > 1e-6 { (target - c[i]) / seg } else { 0.0 };
                        return [poly[i][0] + t * (poly[i + 1][0] - poly[i][0]), poly[i][1] + t * (poly[i + 1][1] - poly[i][1])];
                    }
                }
                poly[poly.len() - 1]
            };
            let cf = cum(&first);
            let total = cf[cf.len() - 1];
            if total > 0.1 {
                return Some(
                    first
                        .iter()
                        .enumerate()
                        .map(|(i, p)| {
                            let q = resample(&last, cf[i] / total);
                            [0.5 * (p[0] + q[0]), 0.5 * (p[1] + q[1])]
                        })
                        .collect(),
                );
            }
        }
    }
    let pts = sample(&chains[chains.len() / 2]);
    (pts.len() >= 2).then_some(pts)
}

/// Fahrbahnpunkt einer am Knoten hängenden Straße (Anker für Prefab-Anfang/-Ende)
fn attached_road_point(node: &NodeInfo, exclude: Option<u64>, incoming: bool, g: &Graph) -> Option<Pt> {
    for item in [node.fwd_item, node.bwd_item] {
        if item == 0 || Some(item) == exclude {
            continue;
        }
        let Some(road) = g.roads.get(&item) else { continue };
        let other_uid = if road.start == node.uid { road.end } else { road.start };
        let Some(other) = g.node_by_uid(other_uid) else { continue };
        let (s, e) = if incoming { (other, node) } else { (node, other) };
        let forward = road.start == s.uid;
        let (cs, ce) = if forward { (s, e) } else { (e, s) };
        let mut pts = spline(pose(cs), pose(ce), Some(8));
        if !forward {
            pts.reverse();
        }
        let half = road_half_offset(road);
        if half > 0.0 {
            pts = offset_polyline(&pts, if is_uk_coord(s.x, s.y) { -half } else { half });
        }
        return Some(if incoming { pts[pts.len() - 1] } else { pts[0] });
    }
    None
}

pub fn nodes_share_road_or_prefab(s: &NodeInfo, e: &NodeInfo, g: &Graph) -> bool {
    let s_items: Vec<u64> = [s.fwd_item, s.bwd_item].into_iter().filter(|&u| u != 0).collect();
    let e_items: Vec<u64> = [e.fwd_item, e.bwd_item].into_iter().filter(|&u| u != 0).collect();
    if let Some(shared) = s_items.iter().find(|u| e_items.contains(u)) {
        if g.roads.contains_key(shared) || g.prefabs.contains_key(shared) {
            return true;
        }
    }
    s_items.iter().chain(e_items.iter()).filter_map(|u| g.prefabs.get(u)).any(|pf| pf.node_uids.contains(&s.uid) && pf.node_uids.contains(&e.uid))
}

/// Echte Kreuzung: ≥ 3 Nachbarn im Graphen, oder Knoten eines Prefabs mit ≥ 3 Anschlüssen
pub fn is_node_intersection(idx: Option<Idx>, uid: u64, g: &Graph) -> bool {
    if let Some(nb) = idx.and_then(|i| g.neighbors(i)) {
        let unique: HashSet<Idx> = nb.forward.iter().chain(nb.backward.iter()).map(|e| e.to).collect();
        if unique.len() >= 3 {
            return true;
        }
    }
    g.prefab_of_node(uid).is_some_and(|(_, pf)| pf.node_uids.len() >= 3)
}

// ── Geometrie aus einem Knotenpfad ───────────────────────────────────────────────────────────────────────────────

#[derive(PartialEq, Clone, Copy)]
enum Kind {
    Road,
    Prefab,
    Fallback,
}

struct Segment {
    kind: Kind,
    points: Vec<Pt>,
    lane_count: u32,
    s: NodeInfo,
    e: NodeInfo,
    shared: Option<u64>,
    road: Option<RoadInfo>,
}

#[derive(Default)]
pub struct Options {
    pub source: Option<(f64, f64)>,
    pub dest: Option<(f64, f64)>,
    pub project_start: bool,
    pub append_dest: bool,
}

pub struct Built {
    pub coordinates: Vec<Pt>,
    pub segment_lanes: Vec<u32>,
    pub turn_points: Vec<TurnPoint>,
    pub distance: f64,
}

fn smooth_join(a: &mut [Pt], b: &mut [Pt], d_a: Pt, d_b: Pt) {
    let na = a.len();
    for (k, p) in a.iter_mut().enumerate() {
        let u = if na > 1 { k as f64 / (na - 1) as f64 } else { 1.0 };
        let w = u * u * (3.0 - 2.0 * u);
        *p = [p[0] + w * d_a[0], p[1] + w * d_a[1]];
    }
    let nb = b.len();
    for (k, p) in b.iter_mut().enumerate() {
        let u = if nb > 1 { k as f64 / (nb - 1) as f64 } else { 0.0 };
        let w = 1.0 - u * u * (3.0 - 2.0 * u);
        *p = [p[0] + w * d_b[0], p[1] + w * d_b[1]];
    }
}

/// Mitte der Lücke zwischen dem Ende von `a` und dem Anfang von `b` (Verschiebung je Seite), falls `min < Lücke ≤ max`
fn gap_shift(a: &[Pt], b: &[Pt], min: f64, max: f64) -> Option<(Pt, Pt)> {
    let (end_a, start_b) = (a[a.len() - 1], b[0]);
    let gap = hypot(start_b[0] - end_a[0], start_b[1] - end_a[1]);
    if gap > min && gap <= max {
        let mid = [0.5 * (end_a[0] + start_b[0]), 0.5 * (end_a[1] + start_b[1])];
        Some(([mid[0] - end_a[0], mid[1] - end_a[1]], [mid[0] - start_b[0], mid[1] - start_b[1]]))
    } else {
        None
    }
}

pub fn build_route_geometry(path: &[Idx], g: &Graph, opts: &Options) -> Built {
    let mut segs: Vec<Segment> = Vec::new();

    // 1: Geometrie jedes Abschnitts
    for w in path.windows(2) {
        let (si, ei) = (w[0], w[1]);
        if si == ei {
            continue;
        }
        let (Some(&s), Some(&e)) = (g.node(si), g.node(ei)) else { continue };
        let s_items: Vec<u64> = [s.fwd_item, s.bwd_item].into_iter().filter(|&u| u != 0).collect();
        let e_items: Vec<u64> = [e.fwd_item, e.bwd_item].into_iter().filter(|&u| u != 0).collect();
        let shared = s_items.iter().copied().find(|u| e_items.contains(u));
        let road = shared.and_then(|u| g.roads.get(&u)).copied();
        if let Some(r) = road {
            let forward = r.start == s.uid;
            // Math.max(1, lanes || 1)
            let lane_count = (if forward { r.lanes_right } else { r.lanes_left }).max(1);
            let (cs, ce) = if forward { (s, e) } else { (e, s) };
            let mut pts = spline(pose(&cs), pose(&ce), None);
            if !forward {
                pts.reverse();
            }
            let half = road_half_offset(&r);
            if half > 0.0 {
                pts = offset_polyline(&pts, if is_uk_coord(s.x, s.y) { -half } else { half });
            }
            segs.push(Segment { kind: Kind::Road, points: pts, lane_count, s, e, shared, road });
        } else if let Some(pts) = prefab_curve_points(&s, &e, shared, g).filter(|p| p.len() >= 2) {
            segs.push(Segment { kind: Kind::Prefab, points: pts, lane_count: 2, s, e, shared, road: None });
        } else {
            let dist = hypot(e.x - s.x, e.y - s.y);
            let pts = if dist > 2.0 && dist < 500.0 { fallback_spline(pose(&s), pose(&e)) } else { vec![[s.x, s.y], [e.x, e.y]] };
            segs.push(Segment { kind: Kind::Fallback, points: pts, lane_count: 2, s, e, shared, road: None });
        }
    }

    // 2a: Sprünge zwischen Straßen (andere Fahrbahn-Breite) glätten
    for i in 0..segs.len().saturating_sub(1) {
        if segs[i].kind == Kind::Road && segs[i + 1].kind == Kind::Road && segs[i].e.uid == segs[i + 1].s.uid {
            if let Some((da, db)) = gap_shift(&segs[i].points, &segs[i + 1].points, 0.05, 12.0) {
                let (left, right) = segs.split_at_mut(i + 1);
                smooth_join(&mut left[i].points, &mut right[0].points, da, db);
            }
        }
    }

    // 2b: Prefab-/Fallback-Ketten an die Fahrbahnen davor und danach anschließen
    let mut idx = 0;
    while idx < segs.len() {
        if segs[idx].kind == Kind::Road {
            idx += 1;
            continue;
        }
        let run_start = idx;
        while idx + 1 < segs.len()
            && segs[idx + 1].kind != Kind::Road
            && segs[idx].e.uid == segs[idx + 1].s.uid
            && hypot(segs[idx].e.x - segs[idx].s.x, segs[idx].e.y - segs[idx].s.y) < 500.0
        {
            idx += 1;
        }
        let run_end = idx;
        for k in run_start..run_end {
            if let Some((da, db)) = gap_shift(&segs[k].points, &segs[k + 1].points, 0.02, 10.0) {
                let (left, right) = segs.split_at_mut(k + 1);
                smooth_join(&mut left[k].points, &mut right[0].points, da, db);
            }
        }
        let start_anchor = if run_start > 0 && segs[run_start - 1].kind == Kind::Road && segs[run_start - 1].e.uid == segs[run_start].s.uid {
            segs[run_start - 1].points.last().copied()
        } else {
            attached_road_point(&segs[run_start].s, segs[run_start].shared, true, g)
        };
        let end_anchor = if run_end + 1 < segs.len() && segs[run_end + 1].kind == Kind::Road && segs[run_end].e.uid == segs[run_end + 1].s.uid {
            segs[run_end + 1].points.first().copied()
        } else {
            attached_road_point(&segs[run_end].e, segs[run_end].shared, false, g)
        };
        let first = segs[run_start].points[0];
        let last = *segs[run_end].points.last().unwrap();
        let shift = |anchor: Option<Pt>, p: Pt| match anchor {
            Some(a) if hypot(a[0] - p[0], a[1] - p[1]) <= 15.0 => [a[0] - p[0], a[1] - p[1]],
            _ => [0.0, 0.0],
        };
        let (d_start, d_end) = (shift(start_anchor, first), shift(end_anchor, last));
        if hypot(d_start[0], d_start[1]) > 1e-3 || hypot(d_end[0], d_end[1]) > 1e-3 {
            let seg_len = |pts: &[Pt]| (1..pts.len()).map(|j| hypot(pts[j][0] - pts[j - 1][0], pts[j][1] - pts[j - 1][1])).sum::<f64>();
            let lens: Vec<f64> = (run_start..=run_end).map(|k| seg_len(&segs[k].points)).collect();
            let total: f64 = lens.iter().sum();
            if total > 0.1 && total < 1000.0 {
                let mut before = 0.0;
                for k in run_start..=run_end {
                    let pts = &mut segs[k].points;
                    let mut local = 0.0;
                    for j in 0..pts.len() {
                        if j > 0 {
                            local += hypot(pts[j][0] - pts[j - 1][0], pts[j][1] - pts[j - 1][1]);
                        }
                        let u = ((before + local) / total).clamp(0.0, 1.0);
                        let w = u * u * (3.0 - 2.0 * u);
                        pts[j] = [pts[j][0] + (1.0 - w) * d_start[0] + w * d_end[0], pts[j][1] + (1.0 - w) * d_start[1] + w * d_end[1]];
                    }
                    before += lens[k - run_start];
                }
            }
        }
        idx = run_end + 1;
    }

    // 3: Koordinaten, Spuren, Abbiegepunkte
    let mut coords: Vec<Pt> = Vec::new();
    let mut lanes: Vec<u32> = Vec::new();
    let mut turns: Vec<TurnPoint> = Vec::new();
    let project = opts.project_start.then_some(opts.source).flatten();

    let push_if_apart = |coords: &mut Vec<Pt>, lanes: &mut Vec<u32>, pt: Pt, lane: u32| match coords.last() {
        Some(l) if hypot(pt[0] - l[0], pt[1] - l[1]) <= 0.08 => {}
        _ => {
            coords.push(pt);
            lanes.push(lane);
        }
    };

    for i in 0..segs.len() {
        let seg = &segs[i];
        let (s, e) = (seg.s, seg.e);
        // Anweisung nur an Prefabs, an denen die Route eine Wahl hat (maneuver.rs, Ansatz wie WestPlay)
        let mut turn_here: Option<usize> = None;
        if seg.road.is_none() {
            if let Some((item, desc, from, to)) = prefab_span(&s, &e, seg.shared, g) {
                if let Some(m) = super::maneuver::maneuver(desc, item.kind, from, to) {
                    let p = seg.points.first().copied().unwrap_or([s.x, s.y]);
                    let (dx_out, dy_out) = (e.x - s.x, e.y - s.y);
                    let math_deg = dy_out.atan2(dx_out) * (180.0 / PI);
                    let right = m.angle > 0.0;
                    let (kind, dir) = match m.turn {
                        Turn::Roundabout(_) => ("roundabout", if right { "right" } else { "left" }),
                        Turn::ExitLeft => ("highway-exit", "slight-left"),
                        Turn::ExitRight => ("highway-exit", "slight-right"),
                        Turn::KeepLeft => ("turn", "slight-left"),
                        Turn::KeepRight => ("turn", "slight-right"),
                        Turn::SlightLeft => ("turn", "slight-left"),
                        Turn::SlightRight => ("turn", "slight-right"),
                        Turn::UTurn => ("u-turn", "left"),
                        _ => ("turn", if right { "right" } else { "left" }),
                    };
                    turns.push(TurnPoint {
                        x: p[0],
                        y: p[1],
                        bearing: (90.0 - math_deg + 360.0) % 360.0,
                        kind,
                        dir,
                        abs_angle: m.angle.abs(),
                        coord_idx: coords.len().saturating_sub(1),
                        maneuver: Some(m.turn.name()),
                        roundabout_exit: match m.turn {
                            Turn::Roundabout(n) => Some(n),
                            _ => None,
                        },
                        end_coord_idx: None,
                    });
                    turn_here = Some(turns.len() - 1);
                }
            }
        }

        // Punkte anhängen; beim ersten Abschnitt den Start auf die Linie projizieren
        let pts = &seg.points;
        if pts.is_empty() {
            continue;
        }
        match (coords.is_empty(), project) {
            (true, Some((sx, sz))) => {
                let (mut best_d, mut best_k, mut best_p) = (f64::INFINITY, 0, pts[0]);
                for k in 0..pts.len() - 1 {
                    let (a, b) = (pts[k], pts[k + 1]);
                    let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
                    let len_sq = dx * dx + dz * dz;
                    let t = if len_sq > 1e-6 { (((sx - a[0]) * dx + (sz - a[1]) * dz) / len_sq).clamp(0.0, 1.0) } else { 0.0 };
                    let p = [a[0] + t * dx, a[1] + t * dz];
                    let d = (sx - p[0]).powi(2) + (sz - p[1]).powi(2);
                    if d < best_d {
                        best_d = d;
                        best_k = k;
                        best_p = p;
                    }
                }
                if best_d > 45.0 * 45.0 {
                    coords.push([sx, sz]);
                    lanes.push(seg.lane_count);
                }
                coords.push(best_p);
                lanes.push(seg.lane_count);
                for &pt in &pts[best_k + 1..] {
                    push_if_apart(&mut coords, &mut lanes, pt, seg.lane_count);
                }
            }
            (true, None) => {
                for &pt in pts {
                    push_if_apart(&mut coords, &mut lanes, pt, seg.lane_count);
                }
            }
            (false, _) => {
                for &pt in &pts[1..] {
                    push_if_apart(&mut coords, &mut lanes, pt, seg.lane_count);
                }
            }
        }
        if let Some(t) = turn_here {
            turns[t].end_coord_idx = Some(coords.len().saturating_sub(1));
        }
    }

    if opts.append_dest {
        if let Some((dx, dz)) = opts.dest {
            if coords.last().is_none_or(|l| hypot(dx - l[0], dz - l[1]) > 0.5) {
                coords.push([dx, dz]);
                lanes.push(2);
            }
        }
    }
    let distance = coords.windows(2).map(|w| hypot(w[1][0] - w[0][0], w[1][1] - w[0][1])).filter(|d| *d <= 500.0).sum();
    Built { coordinates: coords, segment_lanes: lanes, turn_points: turns, distance }
}

// ── Straßen um eine Position (3D-Fahransicht) ────────────────────────────────────────────────────────────────────

/// Eine Fahrbahnseite: seitlicher Bereich `from..to` (m, positiv = rechts in Laufrichtung der Punkte) und Spuren
#[derive(Serialize, Clone, Debug)]
pub struct Side {
    pub from: f64,
    pub to: f64,
    pub lanes: u32,
}

/// Straße oder Kreuzungsspur für die 3D-Fahransicht
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ScenePiece {
    /// "road" (mit Spuren und Markierungen) oder "curve" (eine Fahrspur durch eine Kreuzung, wie bei ETS2LA als
    /// Fläche aus den navCurves des Prefabs; legt auch die Route auf die Spur)
    pub kind: &'static str,
    /// [x, z, Höhe] in Spielkoordinaten
    pub points: Vec<[f64; 3]>,
    pub sides: Vec<Side>,
    /// true bei Gegenverkehrsstraßen (Spuren in beide Richtungen), false bei Einbahnstraßen/Rampen/Kreuzungsspuren
    pub two_way: bool,
    /// "area": Kartenfarbe (0 Straße, 1 hell, 2 dunkel, 3 grün)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<u8>,
    /// "area": Zeichenreihenfolge (größer = darüber)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub z: Option<u8>,
    /// "curve": false = ohne gestrichelte Leitlinien (Spur kreuzt/überlagert andere Spuren derselben Kreuzung)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub marks: Option<bool>,
    /// "curve": je Punkt Außenkante der Kreuzung (Bit 0 links, Bit 1 rechts) – dort zeichnet die Ansicht eine Randlinie
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edges: Option<Vec<u8>>,
    /// "building": Höhe über dem Grund (Grundriss = 4 Punkte mit Grundhöhe)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<f32>,
}

impl ScenePiece {
    fn new(kind: &'static str, points: Vec<[f64; 3]>, sides: Vec<Side>, two_way: bool) -> Self {
        ScenePiece { kind, points, sides, two_way, color: None, z: None, marks: None, edges: None, height: None }
    }
}

/// Je Kreuzungsspur: verläuft sie (abseits ihrer ersten/letzten 6 m) frei von anderen Spuren desselben Prefabs?
/// Nur solche Spuren bekommen Leitlinien – sonst ergeben die vielen sich kreuzenden Striche ein Gewirr.
fn free_curves(curves: &[Vec<[f64; 3]>]) -> Vec<bool> {
    const CELL: f64 = 3.0;
    let key = |p: &[f64; 3]| ((p[0] / CELL).floor() as i64, (p[1] / CELL).floor() as i64);
    let mut grid: HashMap<(i64, i64), Vec<(usize, usize)>> = HashMap::new();
    for (ci, c) in curves.iter().enumerate() {
        for (pi, p) in c.iter().enumerate() {
            grid.entry(key(p)).or_default().push((ci, pi));
        }
    }
    curves
        .iter()
        .enumerate()
        .map(|(ci, c)| {
            let mut along = 0.0;
            let total: f64 = c.windows(2).map(|w| hypot(w[1][0] - w[0][0], w[1][1] - w[0][1])).sum();
            for (pi, p) in c.iter().enumerate() {
                if pi > 0 {
                    along += hypot(p[0] - c[pi - 1][0], p[1] - c[pi - 1][1]);
                }
                if along < 6.0 || total - along < 6.0 {
                    continue;
                }
                let (kx, ky) = key(p);
                for dx in -1..=1 {
                    for dy in -1..=1 {
                        for &(oc, op) in grid.get(&(kx + dx, ky + dy)).into_iter().flatten() {
                            if oc != ci && hypot(curves[oc][op][0] - p[0], curves[oc][op][1] - p[1]) < 3.0 && (curves[oc][op][2] - p[2]).abs() < 3.0 {
                                return false;
                            }
                        }
                    }
                }
            }
            true
        })
        .collect()
}


/// Außenkanten der Kreuzungsfläche: Liegt neben einer Spur (gut eine halbe Spur über ihren Rand hinaus) keine andere
/// Spur desselben Prefabs, ist dort der Rand der Fahrbahn – wie im Spiel, wo der Bordstein den äußeren Spuren folgt.
/// Je Punkt Bit 0 = linker Rand, Bit 1 = rechter Rand; kurze Stücke (unter ~6 m) fallen weg, damit es nicht flimmert.
fn curve_edges(curves: &[Vec<[f64; 3]>]) -> Vec<Vec<u8>> {
    const CELL: f64 = 4.0;
    const PROBE: f64 = LANE_W / 2.0 + 1.15;
    const NEAR: f64 = LANE_W / 2.0 + 0.25;
    let key = |x: f64, y: f64| ((x / CELL).floor() as i64, (y / CELL).floor() as i64);
    let mut grid: HashMap<(i64, i64), Vec<(usize, usize)>> = HashMap::new();
    for (ci, c) in curves.iter().enumerate() {
        for si in 0..c.len().saturating_sub(1) {
            let (a, b) = (c[si], c[si + 1]);
            let (k0, k1) = (key(a[0].min(b[0]), a[1].min(b[1])), key(a[0].max(b[0]), a[1].max(b[1])));
            for kx in k0.0..=k1.0 {
                for ky in k0.1..=k1.1 {
                    grid.entry((kx, ky)).or_default().push((ci, si));
                }
            }
        }
    }
    let covered = |ci: usize, q: [f64; 3]| -> bool {
        let (kx, ky) = key(q[0], q[1]);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for &(oc, si) in grid.get(&(kx + dx, ky + dy)).into_iter().flatten() {
                    if oc == ci {
                        continue;
                    }
                    let (a, b) = (curves[oc][si], curves[oc][si + 1]);
                    let (sx, sy) = (b[0] - a[0], b[1] - a[1]);
                    let l2 = (sx * sx + sy * sy).max(1e-6);
                    let t = (((q[0] - a[0]) * sx + (q[1] - a[1]) * sy) / l2).clamp(0.0, 1.0);
                    let (px, py, pz) = (a[0] + sx * t, a[1] + sy * t, a[2] + (b[2] - a[2]) * t);
                    if hypot(px - q[0], py - q[1]) < NEAR && (pz - q[2]).abs() < 3.0 {
                        return true;
                    }
                }
            }
        }
        false
    };
    curves
        .iter()
        .enumerate()
        .map(|(ci, c)| {
            let n = c.len();
            let mut flags = vec![0u8; n];
            for i in 0..n {
                let (a, b) = (c[i.saturating_sub(1)], c[(i + 1).min(n - 1)]);
                let l = hypot(b[0] - a[0], b[1] - a[1]).max(1e-6);
                let (tx, ty) = ((b[0] - a[0]) / l, (b[1] - a[1]) / l);
                // rechts = (−ty, tx)
                for (bit, s) in [(1u8, -1.0), (2u8, 1.0)] {
                    let q = [c[i][0] - ty * PROBE * s, c[i][1] + tx * PROBE * s, c[i][2]];
                    if !covered(ci, q) {
                        flags[i] |= bit;
                    }
                }
            }
            // zu kurze Stücke entfernen
            for bit in [1u8, 2u8] {
                let mut i = 0;
                while i < n {
                    if flags[i] & bit == 0 {
                        i += 1;
                        continue;
                    }
                    let start = i;
                    while i < n && flags[i] & bit != 0 {
                        i += 1;
                    }
                    if i - start < 3 {
                        for f in &mut flags[start..i] {
                            *f &= !bit;
                        }
                    }
                }
            }
            flags
        })
        .collect()
}

const LANE_W: f64 = 4.5;

/// Höhenverlauf entlang gleichmäßig verteilter Spline-Punkte: kubisch (Hermite) mit den Steigungen an beiden Enden,
/// wie die Straßen im Spiel – statt Knicken an jedem Knoten ein weicher Verlauf über Kuppen und Senken
fn hermite_heights(pts: &[Pt], h0: f64, h1: f64, s0: f64, s1: f64) -> Vec<[f64; 3]> {
    let n = pts.len();
    let len = hypot(pts[n - 1][0] - pts[0][0], pts[n - 1][1] - pts[0][1]).max(0.01);
    let (m0, m1) = (s0 * len, s1 * len);
    pts.iter()
        .enumerate()
        .map(|(i, p)| {
            let t = if n > 1 { i as f64 / (n - 1) as f64 } else { 0.0 };
            let (t2, t3) = (t * t, t * t * t);
            let h = (2.0 * t3 - 3.0 * t2 + 1.0) * h0 + (t3 - 2.0 * t2 + t) * m0 + (-2.0 * t3 + 3.0 * t2) * h1 + (t3 - t2) * m1;
            [p[0], p[1], h]
        })
        .collect()
}

/// Feine Unterteilung für die 3D-Ansicht: alle ~3 m ein Punkt (12 bis 60)
fn fine_steps(a: Pose, b: Pose, every: f64) -> usize {
    ((hypot(b.x - a.x, b.y - a.y) / every).ceil() as usize).clamp(12, 60)
}

/// Wo die Spuren einer Fahrbahnart wirklich liegen, gemessen an allen Kreuzungen der Karte: Die Fahrspuren der
/// Prefabs (navCurves) beginnen und enden genau auf den Spurmitten der angeschlossenen Straße. Je Fahrbahnart
/// (roadLook) werden diese Lagen gesammelt, zu Spurmitten gebündelt und zu Fahrbahnseiten zusammengefasst.
/// Die Formel aus den roadLooks (Versatz, Spuren) trifft das bei Einbahnstraßen und geteilten Straßen nicht.
fn lane_profiles(g: &Graph) -> &HashMap<u32, Vec<(f64, f64, u32)>> {
    g.lane_profiles.get_or_init(|| {
        let mut hist: HashMap<u32, HashMap<i64, usize>> = HashMap::new();
        for pf in g.prefabs.values() {
            let Some(desc) = g.descs.get(&pf.token) else { continue };
            if desc.nav_curves.is_empty() {
                continue;
            }
            let targets = rotate_right(&pf.node_uids, pf.origin_node_index);
            for (k, dn) in desc.nodes.iter().enumerate() {
                let Some(n) = targets.get(k).and_then(|u| g.node_by_uid(*u)) else { continue };
                let Some(r) = [n.fwd_item, n.bwd_item].into_iter().find_map(|u| g.roads.get(&u)) else { continue };
                if r.look == 0 {
                    continue;
                }
                // Lage quer zur Straße am Knoten (Knotenrichtung = Laufrichtung start→end)
                let (nx, ny) = (-n.rotation.sin(), n.rotation.cos());
                let ends = dn
                    .input_lanes
                    .iter()
                    .filter_map(|&i| desc.nav_curves.get(i as usize).map(|c| c.start))
                    .chain(dn.output_lanes.iter().filter_map(|&i| desc.nav_curves.get(i as usize).map(|c| c.end)));
                let h = hist.entry(r.look).or_default();
                for p in ends {
                    let w = to_map_position(p.x, p.y, pf, desc, g);
                    let lat = (w[0] - n.x) * nx + (w[1] - n.y) * ny;
                    if lat.abs() < 40.0 {
                        *h.entry((lat * 4.0).round() as i64).or_insert(0) += 1;
                    }
                }
            }
        }
        let mut out = HashMap::new();
        for (look, h) in hist {
            let total: usize = h.values().sum();
            if total < 12 {
                continue;
            }
            // Häufungen bündeln (benachbarte Viertelmeter), Spurmitte = gewichtetes Mittel
            let mut keys: Vec<(i64, usize)> = h.into_iter().collect();
            keys.sort();
            let mut clusters: Vec<(f64, usize)> = Vec::new();
            let (mut sum, mut cnt, mut last) = (0.0, 0usize, i64::MIN);
            for (k, c) in keys {
                if last != i64::MIN && k - last > 2 {
                    clusters.push((sum / cnt as f64, cnt));
                    sum = 0.0;
                    cnt = 0;
                }
                sum += k as f64 / 4.0 * c as f64;
                cnt += c;
                last = k;
            }
            if cnt > 0 {
                clusters.push((sum / cnt as f64, cnt));
            }
            let max = clusters.iter().map(|c| c.1).max().unwrap_or(0);
            let centers: Vec<f64> = clusters.into_iter().filter(|c| c.1 * 4 >= max && c.1 >= 3).map(|c| c.0).collect();
            if centers.is_empty() {
                continue;
            }
            // Spurmitten im Abstand einer Spur gehören zur selben Fahrbahn, größere Abstände sind Mittelstreifen
            let mut sides = Vec::new();
            let (mut first, mut prev, mut lanes) = (centers[0], centers[0], 1u32);
            for &c in &centers[1..] {
                if c - prev < LANE_W * 1.3 {
                    lanes += 1;
                } else {
                    sides.push((first - LANE_W / 2.0, prev + LANE_W / 2.0, lanes));
                    first = c;
                    lanes = 1;
                }
                prev = c;
            }
            sides.push((first - LANE_W / 2.0, prev + LANE_W / 2.0, lanes));
            out.insert(look, sides);
        }
        out
    })
}

/// Spurlagen im Voraus messen (dauert einmalig einen Moment), damit die 3D-Ansicht nicht beim ersten Bild wartet
pub fn warm_scene(g: &Graph) {
    let t = std::time::Instant::now();
    let n = lane_profiles(g).len();
    crate::log!("[3D] Spurlagen von {n} Fahrbahnarten gemessen in {:?}", t.elapsed());
}

/// Fahrbahnseiten einer Straße: gemessen (lane_profiles), sonst nach der Formel aus den roadLooks
fn scene_sides(g: &Graph, r: &RoadInfo, uk: bool) -> Vec<Side> {
    match lane_profiles(g).get(&r.look) {
        Some(p) => p.iter().map(|&(from, to, lanes)| Side { from, to, lanes }).collect(),
        None => road_sides(r, uk),
    }
}

/// Fahrbahnseiten einer Straße relativ zu ihrer Linie in Laufrichtung start→end (rechts positiv)
fn road_sides(r: &RoadInfo, uk: bool) -> Vec<Side> {
    let half = road_half_offset(r);
    let (fwd, bwd) = (r.lanes_right, r.lanes_left);
    // Seite der Fahrtrichtung start→end: rechts (Linksverkehr in UK: links)
    let sign = if uk { -1.0 } else { 1.0 };
    // Einbahnstraße ohne Versatz: die Fahrbahn liegt mittig auf der Linie
    let one_way = (fwd == 0) != (bwd == 0) && half <= 0.0;
    let mut sides = Vec::new();
    for (lanes, dir) in [(fwd, sign), (bwd, -sign)] {
        if lanes == 0 {
            continue;
        }
        let w = lanes as f64 * LANE_W;
        let (a, b) = if half > 0.0 { (half - w / 2.0, half + w / 2.0) } else { (0.0, w) };
        let (from, to) = if one_way { (-w / 2.0, w / 2.0) } else if dir > 0.0 { (a, b) } else { (-b, -a) };
        sides.push(Side { from, to, lanes });
    }
    if sides.is_empty() {
        sides.push(Side { from: -LANE_W / 2.0, to: LANE_W / 2.0, lanes: 1 });
    }
    sides
}

/// Straßen und Kreuzungsspuren mit einem Knoten im Umkreis `radius` um (x, z) – Geometrie wie bei der Route
#[allow(dead_code)]
pub fn scene_pieces(g: &Graph, x: f64, z: f64, radius: f64) -> Vec<ScenePiece> {
    scene_pieces_with_overlay(g, None, x, z, radius)
}

/// Wie `scene_pieces`, aber mit optionalem Karten-Overlay (Truckline HQ, TruckersMP HQ, ProMods) und den
/// Kartenflächen der Grundkarte (Parkplätze, Firmenhöfe: mapAreas)
pub fn scene_pieces_with_overlay(g: &Graph, overlay: Option<&SceneOverlay>, x: f64, z: f64, radius: f64) -> Vec<ScenePiece> {
    scene_pieces_full(g, overlay, None, x, z, radius)
}

pub fn scene_pieces_full(g: &Graph, overlay: Option<&SceneOverlay>, areas: Option<&SceneAreas>, x: f64, z: f64, radius: f64) -> Vec<ScenePiece> {
    scene_pieces_all(g, overlay, areas, None, x, z, radius)
}

/// Wie `scene_pieces_full`, dazu Gebäude (Grundriss-Quader)
pub fn scene_pieces_all(g: &Graph, overlay: Option<&SceneOverlay>, areas: Option<&SceneAreas>, buildings: Option<&super::graph::SceneBuildings>, x: f64, z: f64, radius: f64) -> Vec<ScenePiece> {
    let node_of = |uid: u64| overlay.and_then(|o| o.node_by_uid(uid)).or_else(|| g.node_by_uid(uid));
    let road_of = |uid: u64| {
        if let Some(o) = overlay {
            if let Some(r) = o.roads.get(&uid) {
                return Some(r);
            }
            if o.removed_roads.contains(&uid) {
                return None;
            }
        }
        g.roads.get(&uid)
    };
    let prefab_of = |uid: u64| {
        if let Some(o) = overlay {
            if let Some(pf) = o.prefabs.get(&uid) {
                return Some(pf);
            }
            if o.removed_prefabs.contains(&uid) {
                return None;
            }
        }
        g.prefabs.get(&uid)
    };
    let desc_of = |token: &str| overlay.and_then(|o| o.descs.get(token)).or_else(|| g.descs.get(token));

    let mut roads_seen: HashSet<u64> = HashSet::new();
    let mut prefabs_seen: HashSet<u64> = HashSet::new();
    let mut out = Vec::new();

    // Alle relevanten Knoten sammeln: zuerst Overlay-Knoten, dann Basis-Knoten (außerhalb ersetzter Sektoren)
    let mut nearby_nodes: Vec<&NodeInfo> = Vec::new();
    if let Some(o) = overlay {
        nearby_nodes.extend(o.within_radius(x, z, radius));
    }
    for sn in g.within_radius(x, z, radius) {
        let Some(n) = g.node(sn.idx) else { continue };
        if let Some(o) = overlay {
            if o.nodes.contains_key(&n.uid) || o.replaces_coord(n.x, n.y) {
                continue;
            }
        }
        nearby_nodes.push(n);
    }

    for n in nearby_nodes {
        for item in [n.fwd_item, n.bwd_item] {
            if item == 0 {
                continue;
            }
            if let Some(r) = road_of(item) {
                if !roads_seen.insert(item) {
                    continue;
                }
                let (Some(s), Some(e)) = (node_of(r.start), node_of(r.end)) else { continue };
                let pts = spline(pose(s), pose(e), Some(fine_steps(pose(s), pose(e), 3.0)));
                if pts.len() < 2 {
                    continue;
                }
                let sides = scene_sides(g, r, is_uk_coord(s.x, s.y));
                let points = hermite_heights(&pts, s.z as f64, e.z as f64, s.slope as f64, e.slope as f64);
                let two_way = r.lanes_right > 0 && r.lanes_left > 0;
                out.push(ScenePiece::new("road", points, sides, two_way));
            } else if let Some(pf) = prefab_of(item) {
                if !prefabs_seen.insert(item) {
                    continue;
                }
                let Some(desc) = desc_of(&pf.token) else { continue };
                // Höhe in der Kreuzung: aus den Höhen ihrer Knoten, nach Entfernung gewichtet
                let ends: Vec<(f64, f64, f64)> = pf.node_uids.iter().filter_map(|u| node_of(*u)).map(|n| (n.x, n.y, n.z as f64)).collect();
                let height = |x: f64, y: f64| -> f64 {
                    let (mut sw, mut sh) = (0.0, 0.0);
                    for &(nx, ny, nz) in &ends {
                        let d = hypot(nx - x, ny - y);
                        if d < 0.5 {
                            return nz;
                        }
                        let w = 1.0 / (d * d);
                        sw += w;
                        sh += w * nz;
                    }
                    if sw > 0.0 { sh / sw } else { n.z as f64 }
                };

                // Fahrspuren durch die Kreuzung: als Fläche gezeichnet und für die Route genutzt. Höhe = Höhe der
                // Anschlüsse (gewichtet) + eigener Höhenverlauf der Spur im Prefab (Rampen, Brücken in Kreuzungen)
                let local_ref = |px: f64, py: f64| -> f64 {
                    let (mut sw, mut sh) = (0.0, 0.0);
                    for dn in &desc.nodes {
                        let d = hypot(dn.x - px, dn.y - py);
                        if d < 0.5 {
                            return dn.z;
                        }
                        let w = 1.0 / (d * d);
                        sw += w;
                        sh += w * dn.z;
                    }
                    if sw > 0.0 { sh / sw } else { 0.0 }
                };
                let to_world = |p: [f64; 3]| -> [f64; 3] {
                    let m = to_map_position_with(p[0], p[1], pf, desc, node_of);
                    [m[0], m[1], height(m[0], m[1]) + (p[2] - local_ref(p[0], p[1]))]
                };
                let mut curves: Vec<Vec<[f64; 3]>> = Vec::with_capacity(desc.nav_curves.len());
                for curve in &desc.nav_curves {
                    let [z0, z1, s0, s1] = curve.heights;
                    let local = spline(curve.start, curve.end, Some(fine_steps(curve.start, curve.end, 2.0)));
                    let local_h = hermite_heights(&local, z0 as f64, z1 as f64, s0 as f64, s1 as f64);
                    let pts: Vec<[f64; 3]> = local_h.into_iter().map(to_world).collect();
                    if pts.len() >= 2 {
                        curves.push(pts);
                    }
                }
                let free = free_curves(&curves);
                let edges = curve_edges(&curves);
                for ((pts, marks), edge) in curves.into_iter().zip(free).zip(edges) {
                    let mut pc = ScenePiece::new("curve", pts, vec![Side { from: -LANE_W / 2.0, to: LANE_W / 2.0, lanes: 1 }], false);
                    pc.marks = Some(marks);
                    if edge.iter().any(|&e| e != 0) {
                        pc.edges = Some(edge);
                    }
                    out.push(pc);
                }

                // Fahrbahnfläche der Kreuzung wie auf der Karte (mapPoints vom Typ road): füllt die Lücken zwischen
                // den einzelnen Spuren zu einer geschlossenen Asphaltfläche. Nur bei echten Kreuzungen (ab 3 Anschlüssen),
                // bei Rampen/Geraden würde sie Mittelstreifen zuschütten.
                if desc.nodes.len() >= 3 {
                    let mut caps: HashMap<(i64, i64), ([f64; 3], f64, usize)> = HashMap::new();
                    for mr in &desc.map_roads {
                        let (a, b) = (to_world(mr.a), to_world(mr.b));
                        if hypot(b[0] - a[0], b[1] - a[1]) < 0.5 {
                            continue;
                        }
                        out.push(ScenePiece::new("junction", vec![a, b], vec![Side { from: -mr.half, to: mr.half, lanes: 0 }], false));
                        for p in [a, b] {
                            let e = caps.entry(((p[0] * 2.0).round() as i64, (p[1] * 2.0).round() as i64)).or_insert((p, mr.half, 0));
                            e.1 = e.1.min(mr.half);
                            e.2 += 1;
                        }
                    }
                    // runde Übergänge an Knickpunkten (nicht an den offenen Enden, dort geht die Straße weiter)
                    for (_, (p, half, n)) in caps {
                        if n >= 2 {
                            out.push(ScenePiece::new("cap", vec![p], vec![Side { from: 0.0, to: half, lanes: 0 }], false));
                        }
                    }
                }
                // Flächen im Prefab (Firmenhof, Parkplatz, Tankstelle)
                for poly in &desc.polys {
                    let mut pc = ScenePiece::new("area", poly.pts.iter().map(|&p| to_world(p)).collect(), Vec::new(), false);
                    pc.color = Some(poly.color);
                    pc.z = Some(poly.z);
                    out.push(pc);
                }
            }
        }
    }

    // Kartenflächen (mapAreas: Parkplätze, Firmenhöfe, Rasen) der Grundkarte und des Overlays
    let mut push_area = |a: &super::graph::SceneArea| {
        let mut pc = ScenePiece::new("area", a.pts.clone(), Vec::new(), false);
        pc.color = Some(a.color);
        // mapAreas liegen unter den Prefab-Flächen derselben Farbe, „drawOver“ darüber
        pc.z = Some(if a.z > 0 { 20 } else { 0 });
        out.push(pc);
    };
    // Kartenflächen & Gebäude nur bis 280 m (Nebel beginnt bei 220 m): spart ~60 % JSON-, Triangulations- und GPU-Last
    let detail_radius = radius.min(280.0);
    if let Some(areas) = areas {
        for a in areas.near(x, z, detail_radius) {
            if let Some(o) = overlay {
                let (cx, cz) = ((a.min[0] + a.max[0]) / 2.0, (a.min[1] + a.max[1]) / 2.0);
                if o.removed_areas.contains(&a.uid) || o.replaces_coord(cx, cz) {
                    continue;
                }
            }
            push_area(a);
        }
    }
    if let Some(o) = overlay {
        for a in o.areas.near(x, z, detail_radius) {
            push_area(a);
        }
    }
    if let Some(b) = buildings {
        for v in b.near(x, z, detail_radius) {
            let base = v[8] as f64;
            let points = (0..4).map(|k| [v[k * 2] as f64, v[k * 2 + 1] as f64, base]).collect();
            let mut pc = ScenePiece::new("building", points, Vec::new(), false);
            pc.height = Some(v[9]);
            out.push(pc);
        }
    }
    out
}


// ── Route auf den Fahrspuren (3D-Fahransicht, wie ETS2LA) ────────────────────────────────────────────────────────
//
// Die Route des Spiels ist eine Folge von Knoten. Je zwei aufeinanderfolgende Knoten teilen sich eine Straße oder ein
// Prefab. Die Linie entsteht direkt aus deren Fahrspuren – dieselbe Geometrie, aus der die 3D-Ansicht die Straßen
// zeichnet: auf Straßen die Spurmitten in Fahrtrichtung, in Prefabs die navCurves-Ketten von der Einfahrt zur
// Ausfahrt. Welche Spur, entscheidet eine Kostenrechnung über die ganze Strecke (Spur des Lkw am Anfang, passende
// Anschlüsse, Spurwechsel nur auf Straßen und möglichst spät, aber nicht auf kurzen Stücken). Nichts wird geglättet
// oder abgeschnitten: die Linie liegt immer auf einer gezeichneten Spur. Nur wo die Karte keine Spuren hat
// (Firmenhöfe, Prefabs ohne navCurves) verbindet eine einfache Kurve die Knoten.

type P3 = [f64; 3];

enum RouteSeg {
    /// Spuren einer Straße in Fahrtrichtung, von links nach rechts (gleich viele Punkte je Spur)
    Road(Vec<Vec<P3>>),
    /// Mögliche Wege durch ein Prefab (navCurves-Ketten von der Einfahrt zur Ausfahrt)
    Prefab(Vec<Vec<P3>>),
    /// Ohne Spurdaten: Kurve zwischen den Knoten, schließt an alles an
    Free(Vec<P3>),
}

#[derive(Clone, Copy)]
struct Choice {
    /// Spur am Anfang und am Ende (Straße), Kette (Prefab), 0 (frei)
    a: usize,
    b: usize,
}

fn len3(p: &[P3]) -> f64 {
    p.windows(2).map(|w| hypot(w[1][0] - w[0][0], w[1][1] - w[0][1])).sum()
}

fn d2(a: &P3, b: &P3) -> f64 {
    hypot(a[0] - b[0], a[1] - b[1])
}

/// Linie der Route auf den Fahrspuren: [x, z, Höhe, 1 = Spurwechsel] in Spielkoordinaten, oder None, wenn die
/// Wegpunkte keine Kartenknoten sind (eigene Routen der App) – dann rechnet die 3D-Ansicht wie bisher.
/// `wps` = Knoten der Spielroute ab unserer Lage [x, z, Höhe], `truck` = Lage des Lkw (für die Startspur).
pub fn route_lanes(g: &Graph, overlay: Option<&SceneOverlay>, wps: &[P3], truck: (f64, f64)) -> Option<Vec<[f64; 4]>> {
    let node_of = |uid: u64| overlay.and_then(|o| o.node_by_uid(uid)).or_else(|| g.node_by_uid(uid));
    let road_of = |uid: u64| {
        if let Some(o) = overlay {
            if let Some(r) = o.roads.get(&uid) {
                return Some(r);
            }
            if o.removed_roads.contains(&uid) {
                return None;
            }
        }
        g.roads.get(&uid)
    };
    let prefab_of = |uid: u64| {
        if let Some(o) = overlay {
            if let Some(pf) = o.prefabs.get(&uid) {
                return Some(pf);
            }
            if o.removed_prefabs.contains(&uid) {
                return None;
            }
        }
        g.prefabs.get(&uid)
    };
    let desc_of = |token: &str| overlay.and_then(|o| o.descs.get(token)).or_else(|| g.descs.get(token));

    // Kartenknoten an einem Wegpunkt (das Plugin liest die Knoten der Spielroute: gleiche Lage, auf 1/256 m)
    let find = |w: &P3| -> Option<&NodeInfo> {
        let score = |n: &NodeInfo| hypot(n.x - w[0], n.y - w[1]) + if w[2].is_finite() { (n.z as f64 - w[2]).abs() * 0.5 } else { 0.0 };
        let mut best: Option<&NodeInfo> = None;
        if let Some(o) = overlay {
            for n in o.within_radius(w[0], w[1], 1.5) {
                if best.is_none_or(|b| score(n) < score(b)) {
                    best = Some(n);
                }
            }
        }
        for sn in g.within_radius(w[0], w[1], 1.5) {
            let Some(n) = g.node(sn.idx) else { continue };
            if overlay.is_some_and(|o| o.nodes.contains_key(&n.uid) || o.replaces_coord(n.x, n.y)) {
                continue;
            }
            if best.is_none_or(|b| score(n) < score(b)) {
                best = Some(n);
            }
        }
        best
    };
    let mut nodes: Vec<&NodeInfo> = Vec::new();
    let mut misses = 0;
    for w in wps {
        match find(w) {
            Some(n) if nodes.last().is_none_or(|l| l.uid != n.uid) => nodes.push(n),
            Some(_) => {}
            None => misses += 1,
        }
    }
    if nodes.len() < 2 || misses * 3 > wps.len() {
        return None;
    }

    // Abschnitte mit ihren Spuren
    let mut segs: Vec<RouteSeg> = Vec::new();
    let mut free = 0;
    for w in nodes.windows(2) {
        let (s, e) = (w[0], w[1]);
        let shared = [s.fwd_item, s.bwd_item].into_iter().filter(|&u| u != 0).find(|u| *u == e.fwd_item || *u == e.bwd_item);
        let mut seg: Option<RouteSeg> = None;
        if let Some(r) = shared.and_then(|u| road_of(u)) {
            let forward = r.start == s.uid;
            let (cs, ce) = if forward { (s, e) } else { (e, s) };
            let base = spline(pose(cs), pose(ce), Some(fine_steps(pose(cs), pose(ce), 3.0)));
            if base.len() >= 2 {
                let heights = hermite_heights(&base, cs.z as f64, ce.z as f64, cs.slope as f64, ce.slope as f64);
                let uk = is_uk_coord(s.x, s.y);
                let all: Vec<f64> = scene_sides(g, r, uk)
                    .iter()
                    .flat_map(|sd| (0..sd.lanes.max(1)).map(move |k| sd.from + LANE_W / 2.0 + k as f64 * LANE_W))
                    .collect();
                let sign = if uk { -1.0 } else { 1.0 };
                let two_way = r.lanes_right > 0 && r.lanes_left > 0;
                // Spuren unserer Richtung: bei Gegenverkehr die rechte Seite (UK: linke), sonst alle
                let mut ours: Vec<f64> = if two_way {
                    all.iter().copied().filter(|c| if forward { c * sign > 0.0 } else { c * sign < 0.0 }).collect()
                } else {
                    all.clone()
                };
                if ours.is_empty() {
                    ours = all;
                }
                // von links nach rechts in Fahrtrichtung
                let lat = |c: f64| if forward { c } else { -c };
                ours.sort_by(|a, b| lat(*a).total_cmp(&lat(*b)));
                let lanes: Vec<Vec<P3>> = ours
                    .iter()
                    .map(|&c| {
                        let mut pts: Vec<P3> = offset_polyline(&base, c).iter().zip(&heights).map(|(p, h)| [p[0], p[1], h[2]]).collect();
                        if !forward {
                            pts.reverse();
                        }
                        pts
                    })
                    .collect();
                if !lanes.is_empty() {
                    seg = Some(RouteSeg::Road(lanes));
                }
            }
        } else if let Some(pf) = shared.and_then(|u| prefab_of(u)).or_else(|| {
            [s.fwd_item, s.bwd_item, e.fwd_item, e.bwd_item]
                .into_iter()
                .filter(|&u| u != 0)
                .filter_map(|u| prefab_of(u))
                .find(|pf| pf.node_uids.contains(&s.uid) && pf.node_uids.contains(&e.uid))
        }) {
            if let Some(desc) = desc_of(&pf.token).filter(|d| !d.nav_curves.is_empty()) {
                let targets = rotate_right(&pf.node_uids, pf.origin_node_index);
                if let (Some(si), Some(ei)) = (targets.iter().position(|&u| u == s.uid), targets.iter().position(|&u| u == e.uid)) {
                    // Höhe wie in der Szene: Anschlüsse gewichtet + eigener Höhenverlauf der Spur
                    let ends: Vec<(f64, f64, f64)> = pf.node_uids.iter().filter_map(|u| node_of(*u)).map(|n| (n.x, n.y, n.z as f64)).collect();
                    let weighted = |pts: &[(f64, f64, f64)], x: f64, y: f64| -> f64 {
                        let (mut sw, mut sh) = (0.0, 0.0);
                        for &(nx, ny, nz) in pts {
                            let d = hypot(nx - x, ny - y);
                            if d < 0.5 {
                                return nz;
                            }
                            sw += 1.0 / (d * d);
                            sh += nz / (d * d);
                        }
                        if sw > 0.0 { sh / sw } else { 0.0 }
                    };
                    let local: Vec<(f64, f64, f64)> = desc.nodes.iter().map(|n| (n.x, n.y, n.z)).collect();
                    let to_world = |p: P3| -> P3 {
                        let m = to_map_position_with(p[0], p[1], pf, desc, node_of);
                        [m[0], m[1], weighted(&ends, m[0], m[1]) + (p[2] - weighted(&local, p[0], p[1]))]
                    };
                    let mut chains: Vec<Vec<P3>> = Vec::new();
                    for &lane in desc.nodes.get(si).map(|n| n.input_lanes.as_slice()).unwrap_or(&[]) {
                        for (end, chain) in curve_paths(desc, lane) {
                            if end != ei {
                                continue;
                            }
                            let mut pts: Vec<P3> = Vec::new();
                            for ci in chain {
                                let Some(c) = usize::try_from(ci).ok().and_then(|i| desc.nav_curves.get(i)) else { continue };
                                let [z0, z1, s0, s1] = c.heights;
                                let loc = spline(c.start, c.end, Some(fine_steps(c.start, c.end, 2.0)));
                                for p in hermite_heights(&loc, z0 as f64, z1 as f64, s0 as f64, s1 as f64) {
                                    let q = to_world(p);
                                    if pts.last().is_none_or(|l| d2(l, &q) > 0.08) {
                                        pts.push(q);
                                    }
                                }
                            }
                            if pts.len() >= 2 {
                                chains.push(pts);
                            }
                        }
                    }
                    if !chains.is_empty() {
                        seg = Some(RouteSeg::Prefab(chains));
                    }
                }
            }
        }
        segs.push(seg.unwrap_or_else(|| {
            free += 1;
            let pts = fallback_spline(pose(s), pose(e));
            let n = pts.len().max(2) - 1;
            RouteSeg::Free(pts.iter().enumerate().map(|(i, p)| {
                let t = i as f64 / n as f64;
                [p[0], p[1], s.z as f64 + (e.z as f64 - s.z as f64) * t]
            }).collect())
        }));
    }
    if segs.is_empty() || free * 2 > segs.len() {
        return None;
    }

    // Wahlmöglichkeiten je Abschnitt
    let choices: Vec<Vec<Choice>> = segs
        .iter()
        .map(|sg| match sg {
            RouteSeg::Road(l) => (0..l.len()).flat_map(|a| (0..l.len()).map(move |b| Choice { a, b })).collect(),
            RouteSeg::Prefab(c) => (0..c.len()).map(|a| Choice { a, b: a }).collect(),
            RouteSeg::Free(_) => vec![Choice { a: 0, b: 0 }],
        })
        .collect();
    let start_of = |sg: &RouteSeg, c: Choice| -> P3 {
        match sg {
            RouteSeg::Road(l) => l[c.a][0],
            RouteSeg::Prefab(ch) => ch[c.a][0],
            RouteSeg::Free(p) => p[0],
        }
    };
    let end_of = |sg: &RouteSeg, c: Choice| -> P3 {
        match sg {
            RouteSeg::Road(l) => *l[c.b].last().unwrap(),
            RouteSeg::Prefab(ch) => *ch[c.a].last().unwrap(),
            RouteSeg::Free(p) => *p.last().unwrap(),
        }
    };
    let n = segs.len();
    let own_cost = |i: usize, c: Choice| -> f64 {
        match &segs[i] {
            RouteSeg::Road(l) => {
                let k = c.a.abs_diff(c.b) as f64;
                if k == 0.0 {
                    return 0.0;
                }
                // Spurwechsel: kosten etwas, auf kurzen Stücken viel, früh etwas mehr als spät
                let len = len3(&l[c.a]);
                k * (6.0 + if len < 45.0 { 25.0 } else { 0.0 } + 2.0 * (n - i) as f64 / n as f64)
            }
            RouteSeg::Prefab(_) | RouteSeg::Free(_) => 0.0,
        }
    };
    let join_cost = |i: usize, p: Choice, c: Choice| -> f64 {
        let d = d2(&end_of(&segs[i - 1], p), &start_of(&segs[i], c));
        let free = matches!(segs[i - 1], RouteSeg::Free(_)) || matches!(segs[i], RouteSeg::Free(_));
        if free { d * 0.5 } else { d * 4.0 }
    };
    // Startspur: die, auf der der Lkw fährt
    let first_cost = |c: Choice| -> f64 {
        let pts: &[P3] = match &segs[0] {
            RouteSeg::Road(l) => &l[c.a],
            RouteSeg::Prefab(ch) => &ch[c.a],
            RouteSeg::Free(p) => p,
        };
        let d = pts.iter().map(|q| hypot(q[0] - truck.0, q[1] - truck.1)).fold(f64::INFINITY, f64::min);
        d * 5.0
    };

    let mut cost: Vec<Vec<f64>> = Vec::with_capacity(n);
    let mut from: Vec<Vec<usize>> = Vec::with_capacity(n);
    cost.push(choices[0].iter().map(|&c| first_cost(c) + own_cost(0, c)).collect());
    from.push(vec![0; choices[0].len()]);
    for i in 1..n {
        let (mut ci, mut fi) = (Vec::with_capacity(choices[i].len()), Vec::with_capacity(choices[i].len()));
        for &c in &choices[i] {
            let (mut best, mut arg) = (f64::INFINITY, 0);
            for (pi, &p) in choices[i - 1].iter().enumerate() {
                let v = cost[i - 1][pi] + join_cost(i, p, c);
                if v < best {
                    best = v;
                    arg = pi;
                }
            }
            ci.push(best + own_cost(i, c));
            fi.push(arg);
        }
        cost.push(ci);
        from.push(fi);
    }
    let mut pick = vec![0usize; n];
    pick[n - 1] = (0..choices[n - 1].len()).min_by(|&a, &b| cost[n - 1][a].total_cmp(&cost[n - 1][b]))?;
    for i in (1..n).rev() {
        pick[i - 1] = from[i][pick[i]];
    }

    // Linie zusammensetzen
    let mut out: Vec<[f64; 4]> = Vec::new();
    let mut push = |p: P3, change: bool| {
        if out.last().is_none_or(|l| hypot(l[0] - p[0], l[1] - p[1]) > 0.3) {
            out.push([p[0], p[1], p[2], if change { 1.0 } else { 0.0 }]);
        }
    };
    for (i, sg) in segs.iter().enumerate() {
        let c = choices[i][pick[i]];
        match sg {
            RouteSeg::Road(l) if c.a != c.b => {
                // Spurwechsel im hinteren Teil des Stücks (bis 90 m, endet 10 m vor dem Ende)
                let (la, lb) = (&l[c.a], &l[c.b]);
                let mut cum = vec![0.0];
                for k in 1..la.len() {
                    cum.push(cum[k - 1] + d2(&la[k], &la[k - 1]));
                }
                let total = *cum.last().unwrap();
                let end = (total - 10.0).max(total * 0.7);
                let begin = (end - 90.0).max(0.0);
                for k in 0..la.len().min(lb.len()) {
                    let u = if end > begin { ((cum[k] - begin) / (end - begin)).clamp(0.0, 1.0) } else { 1.0 };
                    let w = u * u * (3.0 - 2.0 * u);
                    let p = [la[k][0] + (lb[k][0] - la[k][0]) * w, la[k][1] + (lb[k][1] - la[k][1]) * w, la[k][2] + (lb[k][2] - la[k][2]) * w];
                    push(p, u > 0.0 && u < 1.0);
                }
            }
            RouteSeg::Road(l) => l[c.a].iter().for_each(|&p| push(p, false)),
            RouteSeg::Prefab(ch) => ch[c.a].iter().for_each(|&p| push(p, false)),
            RouteSeg::Free(p) => p.iter().for_each(|&q| push(q, false)),
        }
    }
    (out.len() >= 2).then_some(out)
}

#[cfg(test)]
mod align_tests {
    use super::*;

    /// Wie gut passen die Spuren der Straßen an die Fahrspuren der Kreuzungen? (Abstand Spurmitte ↔ Kurvenende)
    /// `cargo test --release -- --ignored lane_alignment --nocapture`
    #[test]
    #[ignore]
    fn lane_alignment() {
        let dir = std::env::current_dir().unwrap().ancestors().map(|a| a.join("maps-data")).find(|d| d.join("europe-nodes.json").exists()).expect("maps-data");
        let g = crate::routing::graph::load(&dir, "europe").unwrap();
        let mut errs: Vec<f64> = Vec::new();
        let mut cats: HashMap<String, (usize, usize)> = HashMap::new();
        let mut lats: HashMap<String, HashMap<i64, usize>> = HashMap::new();
        for pf in g.prefabs.values().take(5000) {
            let Some(desc) = g.descs.get(&pf.token) else { continue };
            let targets = rotate_right(&pf.node_uids, pf.origin_node_index);
            for (k, dn) in desc.nodes.iter().enumerate() {
                let Some(n) = targets.get(k).and_then(|u| g.node_by_uid(*u)) else { continue };
                let Some(r) = [n.fwd_item, n.bwd_item].into_iter().find_map(|u| g.roads.get(&u)) else { continue };
                let sides = scene_sides(&g, r, is_uk_coord(n.x, n.y));
                let (s0, e0) = (g.node_by_uid(r.start).unwrap(), g.node_by_uid(r.end).unwrap());
                let pts = spline(pose(s0), pose(e0), None);
                let (p, q) = if r.start == n.uid { (pts[0], pts[1]) } else { (pts[pts.len() - 2], pts[pts.len() - 1]) };
                let at = if r.start == n.uid { pts[0] } else { pts[pts.len() - 1] };
                let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
                let l = hypot(dx, dy).max(1e-6);
                let (nx, ny) = (-dy / l, dx / l);
                let ends: Vec<Pose> = dn.input_lanes.iter().filter_map(|&i| desc.nav_curves.get(i as usize).map(|c| c.start))
                    .chain(dn.output_lanes.iter().filter_map(|&i| desc.nav_curves.get(i as usize).map(|c| c.end))).collect();
                for pl in ends {
                    let w = to_map_position(pl.x, pl.y, pf, desc, &g);
                    let mut best = f64::MAX;
                    for sd in &sides {
                        for kk in 0..sd.lanes.max(1) {
                            let c = sd.from + LANE_W / 2.0 + kk as f64 * LANE_W;
                            best = best.min(hypot(at[0] + nx * c - w[0], at[1] + ny * c - w[1]));
                        }
                    }
                    errs.push(best);
                    let lat = (w[0] - at[0]) * nx + (w[1] - at[1]) * ny;
                    let sgn = if r.start == n.uid { 1.0 } else { 1.0 };
                    let key2 = format!("L{} R{} off{:.1}", r.lanes_left, r.lanes_right, r.offset);
                    *lats.entry(key2).or_insert_with(HashMap::new).entry(((lat * sgn) * 4.0).round() as i64).or_insert(0usize) += 1;
                    let key = format!("L{} R{} half{:.1} off{:.1} lo{:.1} div{}", r.lanes_left, r.lanes_right, road_half_offset(r), r.offset, r.lane_offset, r.maybe_divided);
                    let e = cats.entry(key).or_insert((0usize, 0usize));
                    e.0 += 1;
                    if best > 1.0 { e.1 += 1; }
                }
            }
        }
        let mut cv: Vec<_> = cats.into_iter().collect();
        cv.sort_by(|a, b| b.1 .1.cmp(&a.1 .1));
        for (k, (n, bad)) in cv.iter().take(15) { println!("{k}: {n} / schlecht {bad}"); }
        for key in ["L0 R3 off0.0", "L0 R1 off0.0", "L1 R1 off0.0", "L2 R2 off5.8", "L2 R2 off2.0", "L3 R3 off2.0", "L1 R1 off6.5"] {
            if let Some(m) = lats.get(key) { let mut v: Vec<_> = m.iter().filter(|(_, c)| **c > 3).map(|(k, c)| (*k as f64 / 4.0, *c)).collect(); v.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap()); println!("{key}: {:?}", v); }
        }
        errs.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let p = |q: f64| errs[((errs.len() as f64 - 1.0) * q) as usize];
        println!("n={} median={:.2} p75={:.2} p90={:.2} p99={:.2}", errs.len(), p(0.5), p(0.75), p(0.9), p(0.99));
    }
}

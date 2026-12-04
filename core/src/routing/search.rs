//! Wegsuche auf dem Straßengraphen (findRoutePath, findRoutePathFallback, findLocalSubPath, reachedFromNetwork).
//! Verhaltensgleich zur JS-Fassung: gleiche Kosten, gleiche Heuristik, gleiche Warteschlange.

use std::cell::Cell;
use std::collections::HashMap;

use super::graph::{angle_delta, scs_heading_to_cartesian_angle, Graph, Idx, JsHeap, NodeInfo};

/// Wonach geplant wird (WestPlays `Plan`): wenigste Meter, schnellste nach Straßenart, kleine Straßen
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cost {
    Distance,
    Time,
    SmallRoads,
}

/// Die schnellste Kante (m/s): was eine Route über eine Luftlinie nicht unterbieten kann (A*-Schätzung)
const TOP_SPEED: f64 = 90.0 / 3.6;
const MAX_ITERATIONS: usize = 500_000;

#[derive(Clone, Debug)]
pub struct RoutePath {
    pub path: Vec<Idx>,
    pub distance: f64,
    pub duration: f64,
    /// Fahrzeit nach Straßenart (Summe der Kanten-Fahrzeiten), Sekunden
    pub drive_seconds: Option<f64>,
}

fn edge_seconds(distance: f64, duration: f64) -> f64 {
    if duration > 0.0 {
        duration
    } else {
        distance / 15.0
    }
}

fn edge_cost(distance: f64, duration: f64, cost: Cost) -> f64 {
    match cost {
        Cost::Distance => distance,
        Cost::Time => edge_seconds(distance, duration),
        Cost::SmallRoads => {
            let seconds = edge_seconds(distance, duration);
            let kmh = if duration > 0.0 { distance / duration * 3.6 } else { 50.0 };
            seconds * if kmh >= 78.0 { 1.8 } else if kmh >= 68.0 { 1.4 } else { 1.0 }
        }
    }
}

/// Zustand = Knoten + Fahrtrichtung (vorwärts/rückwärts über den Knoten)
#[inline]
fn state(idx: Idx, forward: bool) -> u32 {
    idx * 2 + if forward { 0 } else { 1 }
}
#[inline]
fn state_node(s: u32) -> Idx {
    s / 2
}
#[inline]
fn state_forward(s: u32) -> bool {
    s % 2 == 0
}

/// Richtungstreue A*-Suche. `penalty`: Faktor je Kante (von, nach) – Straßen schon angebotener Routen teurer.
pub fn find_route_path(
    g: &Graph,
    start: Idx,
    end: Idx,
    heading: Option<f64>,
    cost: Cost,
    penalty: Option<&HashMap<(Idx, Idx), f64>>,
) -> Option<RoutePath> {
    if !g.in_graph(start) || !g.in_graph(end) {
        return None;
    }
    let (start_node, end_node) = (*g.node(start)?, *g.node(end)?);
    let h = |n: &NodeInfo| {
        let straight = ((n.x - end_node.x).powi(2) + (n.y - end_node.y).powi(2)).sqrt();
        if cost == Cost::Distance {
            straight
        } else {
            straight / TOP_SPEED
        }
    };

    let states = g.len() * 2;
    let mut g_score = vec![f64::INFINITY; states];
    // Cell: der Vergleich in der Warteschlange liest fScore live, gesetzt wird zwischen den Vergleichen
    let f_score: Vec<Cell<f64>> = vec![Cell::new(f64::INFINITY); states];
    // Vorgänger: Zustand und Index der Kante in dessen Liste (für Strecke/Fahrzeit beim Zurückverfolgen)
    let mut came: Vec<(u32, u32)> = vec![(u32::MAX, 0); states];

    let h0 = h(&start_node);
    let backward_aligned = heading.is_some_and(|hd| angle_delta(start_node.rotation - scs_heading_to_cartesian_angle(hd)) > std::f64::consts::FRAC_PI_2);
    let wrong_way = if cost == Cost::Distance { 50000.0 } else { 50000.0 / TOP_SPEED };
    let (fwd, bwd) = (state(start, true), state(start, false));
    g_score[fwd as usize] = if backward_aligned { wrong_way } else { 0.0 };
    g_score[bwd as usize] = if backward_aligned { 0.0 } else { wrong_way };
    f_score[fwd as usize].set(g_score[fwd as usize] + h0);
    f_score[bwd as usize].set(g_score[bwd as usize] + h0);

    let mut open: JsHeap<u32> = JsHeap::new();
    let less = |a: u32, b: u32| f_score[a as usize].get() < f_score[b as usize].get();
    open.push(fwd, &less);
    open.push(bwd, &less);

    let mut iterations = 0;
    while open.len() > 0 && iterations < MAX_ITERATIONS {
        iterations += 1;
        let current = open.pop(&less).unwrap();
        let cur_node = state_node(current);
        if cur_node == end {
            let mut path = vec![end];
            let (mut total_dist, mut total_secs) = (0.0, 0.0);
            let mut s = current;
            while came[s as usize].0 != u32::MAX {
                let (prev, edge_i) = came[s as usize];
                let nb = g.neighbors(state_node(prev)).unwrap();
                let list = if state_forward(prev) { &nb.forward } else { &nb.backward };
                let e = list[edge_i as usize];
                total_dist += e.distance;
                total_secs += edge_seconds(e.distance, e.duration);
                path.push(state_node(prev));
                s = prev;
            }
            path.reverse();
            return Some(RoutePath { path, distance: total_dist, duration: total_dist / 15.0, drive_seconds: Some(total_secs) });
        }
        let Some(nb) = g.neighbors(cur_node) else { continue };
        let list = if state_forward(current) { &nb.forward } else { &nb.backward };
        let current_g = g_score[current as usize];
        for (i, e) in list.iter().enumerate() {
            let ns = state(e.to, e.forward);
            let factor = penalty.and_then(|p| p.get(&(cur_node, e.to))).copied().unwrap_or(1.0);
            let tentative = current_g + edge_cost(e.distance, e.duration, cost) * factor;
            if tentative < g_score[ns as usize] {
                came[ns as usize] = (current, i as u32);
                g_score[ns as usize] = tentative;
                f_score[ns as usize].set(tentative + g.node(e.to).map_or(0.0, h));
                open.push(ns, &less);
            }
        }
    }
    crate::log!("[Routen] Richtungstreue Suche ohne Ergebnis nach {iterations} Schritten");
    if cost != Cost::Distance || penalty.is_some() {
        return None;
    }
    find_route_path_fallback(g, start, end, heading)
}

/// A* ohne Fahrtrichtung (beide Kantenlisten), mit abgeschlossenen Knoten
pub fn find_route_path_fallback(g: &Graph, start: Idx, end: Idx, heading: Option<f64>) -> Option<RoutePath> {
    let (start_node, end_node) = (*g.node(start)?, *g.node(end)?);
    let h = |n: &NodeInfo| ((n.x - end_node.x).powi(2) + (n.y - end_node.y).powi(2)).sqrt();
    let n = g.len();
    let mut g_score = vec![f64::INFINITY; n];
    let mut came = vec![u32::MAX; n];
    let mut closed = vec![false; n];
    let less = |a: (Idx, f64), b: (Idx, f64)| a.1 < b.1;
    let mut open: JsHeap<(Idx, f64)> = JsHeap::new();
    g_score[start as usize] = 0.0;
    open.push((start, h(&start_node)), &less);
    let truck = heading.map(scs_heading_to_cartesian_angle);

    let mut iterations = 0;
    while open.len() > 0 && iterations < MAX_ITERATIONS {
        iterations += 1;
        let (cur, _) = open.pop(&less).unwrap();
        if cur == end {
            let mut path = vec![end];
            let mut c = end;
            while came[c as usize] != u32::MAX {
                c = came[c as usize];
                path.push(c);
            }
            path.reverse();
            return Some(RoutePath { path, distance: g_score[end as usize], duration: 0.0, drive_seconds: None });
        }
        if closed[cur as usize] {
            continue;
        }
        closed[cur as usize] = true;
        let Some(nb) = g.neighbors(cur) else { continue };
        let (first, second): (&[_], &[_]) = match truck {
            Some(t) if cur == start => {
                if angle_delta(start_node.rotation - t) <= std::f64::consts::FRAC_PI_2 {
                    (&nb.forward, &[])
                } else {
                    (&nb.backward, &[])
                }
            }
            _ => (&nb.forward, &nb.backward),
        };
        for &e in first.iter().chain(second) {
            if closed[e.to as usize] {
                continue;
            }
            let tentative = g_score[cur as usize] + e.distance;
            if tentative < g_score[e.to as usize] {
                came[e.to as usize] = cur;
                g_score[e.to as usize] = tentative;
                open.push((e.to, tentative + g.node(e.to).map_or(0.0, h)), &less);
            }
        }
    }
    None
}

/// Kurze Suche (höchstens 350 Schritte, `max_dist` m), um Lücken zwischen Wegpunkten zu schließen:
/// zuerst richtungstreu, sonst ohne Richtung. Dünn besetzt (HashMap), weil sie oft und lokal läuft.
pub fn find_local_sub_path(g: &Graph, start: Idx, end: Idx, max_dist: f64) -> Option<Vec<Idx>> {
    if start == end {
        return Some(vec![start]);
    }
    let (start_node, end_node) = (*g.node(start)?, *g.node(end)?);
    let h = |n: &NodeInfo| (n.x - end_node.x).hypot(n.y - end_node.y);

    // Richtungstreu
    {
        let mut g_score: HashMap<u32, f64> = HashMap::new();
        let f_score: std::cell::RefCell<HashMap<u32, f64>> = Default::default();
        let mut came: HashMap<u32, u32> = HashMap::new();
        let less = |a: u32, b: u32| {
            let f = f_score.borrow();
            f.get(&a).copied().unwrap_or(f64::INFINITY) < f.get(&b).copied().unwrap_or(f64::INFINITY)
        };
        let mut open: JsHeap<u32> = JsHeap::new();
        let h0 = h(&start_node);
        for fwd in [true, false] {
            let s = state(start, fwd);
            g_score.insert(s, 0.0);
            f_score.borrow_mut().insert(s, h0);
            open.push(s, &less);
        }
        let mut it = 0;
        while open.len() > 0 && it < 350 {
            it += 1;
            let cur = open.pop(&less).unwrap();
            if state_node(cur) == end {
                let mut path = vec![end];
                let mut s = cur;
                while let Some(&prev) = came.get(&s) {
                    path.push(state_node(prev));
                    s = prev;
                }
                path.reverse();
                return Some(path);
            }
            let cur_g = g_score.get(&cur).copied().unwrap_or(f64::INFINITY);
            if cur_g > max_dist {
                continue;
            }
            let Some(nb) = g.neighbors(state_node(cur)) else { continue };
            let list = if state_forward(cur) { &nb.forward } else { &nb.backward };
            for e in list {
                let tentative = cur_g + e.distance;
                if tentative > max_dist {
                    continue;
                }
                let ns = state(e.to, e.forward);
                if tentative < g_score.get(&ns).copied().unwrap_or(f64::INFINITY) {
                    came.insert(ns, cur);
                    g_score.insert(ns, tentative);
                    f_score.borrow_mut().insert(ns, tentative + g.node(e.to).map_or(0.0, h));
                    open.push(ns, &less);
                }
            }
        }
    }
    // Ohne Richtung
    let mut g_score: HashMap<Idx, f64> = HashMap::new();
    let mut came: HashMap<Idx, Idx> = HashMap::new();
    let mut closed = std::collections::HashSet::new();
    let less = |a: (Idx, f64), b: (Idx, f64)| a.1 < b.1;
    let mut open: JsHeap<(Idx, f64)> = JsHeap::new();
    g_score.insert(start, 0.0);
    open.push((start, h(&start_node)), &less);
    let mut it = 0;
    while open.len() > 0 && it < 350 {
        it += 1;
        let (cur, _) = open.pop(&less).unwrap();
        if cur == end {
            let mut path = vec![end];
            let mut c = end;
            while let Some(&p) = came.get(&c) {
                c = p;
                path.push(c);
            }
            path.reverse();
            return Some(path);
        }
        if !closed.insert(cur) {
            continue;
        }
        let cur_g = g_score.get(&cur).copied().unwrap_or(f64::INFINITY);
        if cur_g > max_dist {
            continue;
        }
        let Some(nb) = g.neighbors(cur) else { continue };
        for e in nb.forward.iter().chain(nb.backward.iter()) {
            if closed.contains(&e.to) {
                continue;
            }
            let tentative = cur_g + e.distance;
            if tentative > max_dist {
                continue;
            }
            if tentative < g_score.get(&e.to).copied().unwrap_or(f64::INFINITY) {
                came.insert(e.to, cur);
                g_score.insert(e.to, tentative);
                open.push((e.to, tentative + g.node(e.to).map_or(0.0, h)), &less);
            }
        }
    }
    None
}

/// So viele Knoten hat ein Straßennetz mindestens (WestPlay access.rs `NETWORK`)
const NETWORK_NODES: usize = 200;

/// Knoten, zu denen eine Route aus einem Straßennetz kommt (≥ 200 Knoten, die einander alle erreichen; dann alles,
/// was von dort erreichbar ist). Kosaraju, einmal je geladenem Graphen.
pub fn reached_from_network(g: &Graph) -> &[bool] {
    g.reached.get_or_init(|| {
        let n = g.len();
        let out = |i: usize| -> Box<dyn Iterator<Item = usize> + '_> {
            match g.neighbors(i as Idx) {
                Some(nb) => Box::new(nb.forward.iter().chain(nb.backward.iter()).map(|e| e.to as usize)),
                None => Box::new(std::iter::empty()),
            }
        };
        let mut into: Vec<Vec<u32>> = vec![Vec::new(); n];
        for from in 0..n {
            for to in out(from) {
                into[to].push(from as u32);
            }
        }
        // Reihenfolge, in der eine Tiefensuche die Knoten abschließt …
        let mut seen = vec![false; n];
        let mut finished = Vec::with_capacity(n);
        for first in 0..n {
            if seen[first] {
                continue;
            }
            seen[first] = true;
            let mut stack: Vec<(usize, Vec<usize>, usize)> = vec![(first, out(first).collect(), 0)];
            while let Some(top) = stack.last_mut() {
                if top.2 < top.1.len() {
                    let next = top.1[top.2];
                    top.2 += 1;
                    if !seen[next] {
                        seen[next] = true;
                        stack.push((next, out(next).collect(), 0));
                    }
                } else {
                    finished.push(top.0);
                    stack.pop();
                }
            }
        }
        // … dann rückwärts: jede so gefundene Gruppe erreicht einander gegenseitig
        let mut placed = vec![false; n];
        let mut hubs = Vec::new();
        for &first in finished.iter().rev() {
            if placed[first] {
                continue;
            }
            placed[first] = true;
            let mut stack = vec![first];
            let mut size = 0;
            while let Some(node) = stack.pop() {
                size += 1;
                for &prev in &into[node] {
                    if !placed[prev as usize] {
                        placed[prev as usize] = true;
                        stack.push(prev as usize);
                    }
                }
            }
            if size >= NETWORK_NODES {
                hubs.push(first);
            }
        }
        // Alles, was von einem Netz aus erreichbar ist
        let mut reached = vec![false; n];
        let mut queue = hubs.clone();
        for &h in &hubs {
            reached[h] = true;
        }
        while let Some(node) = queue.pop() {
            for next in out(node) {
                if !reached[next] {
                    reached[next] = true;
                    queue.push(next);
                }
            }
        }
        crate::log!(
            "[Routen] Straßennetz: {} Netz(e), {} von {n} Knoten erreichbar",
            hubs.len(),
            reached.iter().filter(|r| **r).count()
        );
        reached
    })
}

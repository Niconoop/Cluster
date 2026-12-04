//! Abbiege-Anweisungen an Kreuzungen, nach dem Ansatz von WestPlay (crates/mapdata/src/junctions.rs, eigene
//! Umsetzung): Eine Anweisung gibt es nur dort, wo die Route in einem Prefab (Kreuzung, Kreisel, Ausfahrt) eine
//! Wahl hat – nicht an jeder Kurve. Grundlage sind die Fahrspuren des Prefabs (navCurves) statt der Krümmung der
//! Linie: welche Ausgänge vom Eingang aus erreichbar sind, wie weit der genommene abknickt, wie viele Spuren er hat.
//!
//! - Kreisel (Spuren im Ring): die n-te Ausfahrt, gezählt nach den kürzeren Wegen vom Eingang aus.
//! - Gabelung (ein anderer Weg geht fast geradeaus weiter): Ausfahrt, wenn der genommene weniger Spuren hat
//!   (Autobahnausfahrt), nichts, wenn er mehr hat (weiter auf der Autobahn), sonst links/rechts halten.
//! - Sonst nach dem Winkel: leicht, normal, scharf abbiegen oder wenden; geradeaus ist keine Anweisung.

use std::collections::HashMap;

use super::graph::{DescNode, NavCurve, Pose, PrefabDesc, PrefabKind};

type Vec2 = [f64; 2];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    SlightLeft,
    Left,
    SharpLeft,
    SlightRight,
    Right,
    SharpRight,
    UTurn,
    KeepLeft,
    KeepRight,
    ExitLeft,
    ExitRight,
    /// n-te Ausfahrt im Kreisel
    Roundabout(u8),
}

impl Turn {
    pub fn name(self) -> &'static str {
        match self {
            Turn::SlightLeft => "slight-left",
            Turn::Left => "left",
            Turn::SharpLeft => "sharp-left",
            Turn::SlightRight => "slight-right",
            Turn::Right => "right",
            Turn::SharpRight => "sharp-right",
            Turn::UTurn => "u-turn",
            Turn::KeepLeft => "keep-left",
            Turn::KeepRight => "keep-right",
            Turn::ExitLeft => "exit-left",
            Turn::ExitRight => "exit-right",
            Turn::Roundabout(_) => "roundabout",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Maneuver {
    pub turn: Turn,
    /// Grad vom Weg hinein zum Weg hinaus, rechts positiv
    pub angle: f64,
}

/// Darunter (Grad, beide Richtungen) geht ein Weg geradeaus weiter
const STRAIGHT: f64 = 20.0;
/// Gabelung: der nicht genommene Weg geht innerhalb davon geradeaus weiter, der genommene innerhalb `FORK_TAKEN`
const FORK_OTHER: f64 = 25.0;
const FORK_TAKEN: f64 = 50.0;
const SLIGHT: f64 = 45.0;
const TURN: f64 = 135.0;
const SHARP: f64 = 165.0;

fn dir(p: &Pose) -> Vec2 {
    [p.rotation.cos(), p.rotation.sin()]
}

/// Winkel von `from` nach `to` in Grad, rechts positiv (x Osten, z Süden)
fn signed_angle(from: Vec2, to: Vec2) -> f64 {
    let cross = from[0] * to[1] - from[1] * to[0];
    let dot = from[0] * to[0] + from[1] * to[1];
    cross.atan2(dot).to_degrees()
}

/// Ein Weg durch das Prefab zu einem Ausgang: Länge (Summe der Sehnen) und Fahrtrichtung am Anfang und am Ende
#[derive(Clone, Copy, Debug)]
struct Way {
    length: f64,
    dir_in: Vec2,
    dir_out: Vec2,
}

fn curve(desc: &PrefabDesc, i: i64) -> Option<&NavCurve> {
    usize::try_from(i).ok().and_then(|i| desc.nav_curves.get(i))
}

/// Kürzester Weg vom Knoten `from` zu jedem anderen Knoten des Prefabs (über alle Eingangsspuren)
fn ways_from(desc: &PrefabDesc, from: usize) -> HashMap<usize, Way> {
    let mut out: HashMap<usize, Way> = HashMap::new();
    let Some(node) = desc.nodes.get(from) else { return out };
    for &lane in &node.input_lanes {
        for (end, chain) in super::geometry::curve_paths(desc, lane) {
            if end == from || chain.is_empty() {
                continue;
            }
            let curves: Vec<&NavCurve> = chain.iter().filter_map(|&c| curve(desc, c)).collect();
            let (Some(first), Some(last)) = (curves.first(), curves.last()) else { continue };
            let length: f64 = curves.iter().map(|c| (c.end.x - c.start.x).hypot(c.end.y - c.start.y)).sum();
            let way = Way { length, dir_in: dir(&first.start), dir_out: dir(&last.end) };
            match out.get(&end) {
                Some(w) if w.length <= length => {}
                _ => {
                    out.insert(end, way);
                }
            }
        }
    }
    out
}

/// Läuft eine Spur im Kreis (Kreisel)?
fn has_ring(desc: &PrefabDesc) -> bool {
    // 0 = unbesucht, 1 = auf dem Stapel, 2 = fertig
    fn visit(desc: &PrefabDesc, i: usize, state: &mut [u8]) -> bool {
        state[i] = 1;
        for &n in &desc.nav_curves[i].next_lines {
            let Ok(n) = usize::try_from(n) else { continue };
            if n >= state.len() {
                continue;
            }
            if state[n] == 1 || (state[n] == 0 && visit(desc, n, state)) {
                return true;
            }
        }
        state[i] = 2;
        false
    }
    let mut state = vec![0u8; desc.nav_curves.len()];
    (0..state.len()).any(|i| state[i] == 0 && visit(desc, i, &mut state))
}

/// Die Anweisung, wenn die Route das Prefab an seinem Knoten `from` betritt und an `to` verlässt (Knoten-Indizes
/// der Prefab-Beschreibung); `None`, wo nichts zu tun ist: keine Wahl, oder es geht einfach weiter.
pub fn maneuver(desc: &PrefabDesc, kind: PrefabKind, from: usize, to: usize) -> Option<Maneuver> {
    let ways = ways_from(desc, from);
    let taken = *ways.get(&to)?;
    let others: Vec<(usize, Way)> = ways.iter().filter(|(&end, _)| end != to).map(|(&e, &w)| (e, w)).collect();
    if others.is_empty() {
        return None;
    }
    let way_in = taken.dir_in;
    let turn_to = |w: &Way| signed_angle(way_in, w.dir_out);
    let angle = turn_to(&taken);

    if kind == PrefabKind::Roundabout || has_ring(desc) {
        let nearer = others.iter().filter(|(_, w)| w.length < taken.length).count();
        return Some(Maneuver { turn: Turn::Roundabout((nearer + 1).min(u8::MAX as usize) as u8), angle });
    }

    let other = others
        .iter()
        .map(|(end, w)| (*end, turn_to(w)))
        .filter(|(_, a)| a.abs() < FORK_OTHER)
        .min_by(|a, b| a.1.abs().total_cmp(&b.1.abs()));
    let side = |right: bool, l: Turn, r: Turn| if right { r } else { l };
    let turn = match other {
        Some((other, other_angle)) if angle.abs() < FORK_TAKEN => {
            let (a, b): (&DescNode, &DescNode) = (desc.nodes.get(to)?, desc.nodes.get(other)?);
            // Auf welcher Seite des anderen Wegs der Ausgang liegt, quer zum Weg hinein
            let across = (a.x - b.x) * -way_in[1] + (a.y - b.y) * way_in[0];
            let right = if across.abs() > 0.5 { across > 0.0 } else { angle > other_angle };
            match a.output_lanes.len().cmp(&b.output_lanes.len()) {
                std::cmp::Ordering::Less => side(right, Turn::ExitLeft, Turn::ExitRight),
                std::cmp::Ordering::Greater => return None,
                std::cmp::Ordering::Equal => side(right, Turn::KeepLeft, Turn::KeepRight),
            }
        }
        _ => {
            let a = angle.abs();
            let right = angle > 0.0;
            if a < STRAIGHT {
                return None;
            } else if a < SLIGHT {
                side(right, Turn::SlightLeft, Turn::SlightRight)
            } else if a < TURN {
                side(right, Turn::Left, Turn::Right)
            } else if a < SHARP {
                side(right, Turn::SharpLeft, Turn::SharpRight)
            } else {
                Turn::UTurn
            }
        }
    };
    Some(Maneuver { turn, angle })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pose(x: f64, y: f64, deg: f64) -> Pose {
        Pose { x, y, rotation: deg.to_radians() }
    }

    /// Prefab aus Knoten (x, y) und Spuren (Start, Ende, Folgespuren); Ein-/Ausgangsspuren aus der Lage abgeleitet
    fn prefab(nodes: &[(f64, f64)], curves: Vec<(Pose, Pose, Vec<i64>)>) -> PrefabDesc {
        let near = |x: f64, y: f64| nodes.iter().position(|&(nx, ny)| (nx - x).hypot(ny - y) < 1.0);
        let mut desc_nodes: Vec<DescNode> =
            nodes.iter().map(|&(x, y)| DescNode { input_lanes: vec![], output_lanes: vec![], x, y, z: 0.0, rotation: 0.0 }).collect();
        let feeds: Vec<i64> = curves.iter().flat_map(|c| c.2.clone()).collect();
        for (i, (s, e, next)) in curves.iter().enumerate() {
            if !feeds.contains(&(i as i64)) {
                if let Some(n) = near(s.x, s.y) {
                    desc_nodes[n].input_lanes.push(i as i64);
                }
            }
            if next.is_empty() {
                if let Some(n) = near(e.x, e.y) {
                    desc_nodes[n].output_lanes.push(i as i64);
                }
            }
        }
        PrefabDesc {
            nodes: desc_nodes,
            nav_curves: curves.into_iter().map(|(start, end, next_lines)| NavCurve { start, end, next_lines, heights: [0.0; 4] }).collect(),
            ..Default::default()
        }
    }

    // Kreuzung: Süden (0,20) hinein nach Norden, Ausgänge Norden (0,-20), Osten (20,0), Westen (-20,0).
    // Norden ist −y, Fahrtrichtung Norden = −90°, Osten 0°, Westen 180°.
    fn crossing() -> PrefabDesc {
        prefab(
            &[(0.0, 20.0), (0.0, -20.0), (20.0, 0.0), (-20.0, 0.0)],
            vec![
                (pose(0.0, 20.0, -90.0), pose(0.0, -20.0, -90.0), vec![]),
                (pose(0.0, 20.0, -90.0), pose(20.0, 0.0, 0.0), vec![]),
                (pose(0.0, 20.0, -90.0), pose(-20.0, 0.0, 180.0), vec![]),
            ],
        )
    }

    #[test]
    fn an_der_kreuzung_nach_dem_winkel() {
        let d = crossing();
        assert_eq!(maneuver(&d, PrefabKind::Turn, 0, 2).map(|m| m.turn), Some(Turn::Right));
        assert_eq!(maneuver(&d, PrefabKind::Turn, 0, 3).map(|m| m.turn), Some(Turn::Left));
        // geradeaus über die Kreuzung: keine Anweisung
        assert_eq!(maneuver(&d, PrefabKind::Turn, 0, 1), None);
    }

    #[test]
    fn ohne_wahl_keine_anweisung() {
        // Kurve: nur ein Weg weiter
        let d = prefab(&[(0.0, 20.0), (20.0, 0.0)], vec![(pose(0.0, 20.0, -90.0), pose(20.0, 0.0, 0.0), vec![])]);
        assert_eq!(maneuver(&d, PrefabKind::Road, 0, 1), None);
    }

    #[test]
    fn ausfahrt_hat_weniger_spuren_als_die_autobahn() {
        // Autobahn nach Norden mit zwei Spuren, Ausfahrt leicht rechts mit einer Spur
        let d = prefab(
            &[(0.0, 50.0), (0.0, -50.0), (20.0, -50.0)],
            vec![
                (pose(0.0, 50.0, -90.0), pose(0.0, -50.0, -90.0), vec![]),
                (pose(0.0, 50.0, -90.0), pose(0.0, -50.0, -90.0), vec![]),
                (pose(0.0, 50.0, -90.0), pose(20.0, -50.0, -70.0), vec![]),
            ],
        );
        assert_eq!(maneuver(&d, PrefabKind::HighwayExit, 0, 2).map(|m| m.turn), Some(Turn::ExitRight));
        // weiter auf der Autobahn: nichts
        assert_eq!(maneuver(&d, PrefabKind::HighwayExit, 0, 1), None);
    }

    #[test]
    fn gleich_viele_spuren_heisst_halten() {
        let d = prefab(
            &[(0.0, 50.0), (-10.0, -50.0), (10.0, -50.0)],
            vec![
                (pose(0.0, 50.0, -90.0), pose(-10.0, -50.0, -100.0), vec![]),
                (pose(0.0, 50.0, -90.0), pose(10.0, -50.0, -80.0), vec![]),
            ],
        );
        assert_eq!(maneuver(&d, PrefabKind::Turn, 0, 1).map(|m| m.turn), Some(Turn::KeepLeft));
        assert_eq!(maneuver(&d, PrefabKind::Turn, 0, 2).map(|m| m.turn), Some(Turn::KeepRight));
    }

    #[test]
    fn kreisel_zaehlt_die_ausfahrten() {
        // Eingang Süden, Ring gegen den Uhrzeigersinn (Rechtsverkehr): Osten, Norden, Westen
        let d = prefab(
            &[(0.0, 30.0), (30.0, 0.0), (0.0, -30.0), (-30.0, 0.0)],
            vec![
                (pose(0.0, 30.0, -90.0), pose(10.0, 10.0, -45.0), vec![1]),   // 0: Einfahrt
                (pose(10.0, 10.0, -45.0), pose(10.0, -10.0, -135.0), vec![2, 4]), // 1: Ring SO→NO
                (pose(10.0, -10.0, -135.0), pose(-10.0, -10.0, 135.0), vec![3, 5]), // 2: Ring NO→NW
                (pose(-10.0, -10.0, 135.0), pose(-10.0, 10.0, 45.0), vec![1, 6]), // 3: Ring NW→SW (zurück)
                (pose(10.0, 10.0, -45.0), pose(30.0, 0.0, 0.0), vec![]),     // 4: Ausfahrt Osten
                (pose(10.0, -10.0, -135.0), pose(0.0, -30.0, -90.0), vec![]), // 5: Ausfahrt Norden
                (pose(-10.0, -10.0, 135.0), pose(-30.0, 0.0, 180.0), vec![]), // 6: Ausfahrt Westen
            ],
        );
        assert_eq!(maneuver(&d, PrefabKind::Roundabout, 0, 1).map(|m| m.turn), Some(Turn::Roundabout(1)));
        assert_eq!(maneuver(&d, PrefabKind::Roundabout, 0, 2).map(|m| m.turn), Some(Turn::Roundabout(2)));
        assert_eq!(maneuver(&d, PrefabKind::Roundabout, 0, 3).map(|m| m.turn), Some(Turn::Roundabout(3)));
    }
}

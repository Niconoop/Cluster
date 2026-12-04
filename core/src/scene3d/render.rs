//! Ein Bild der Szene: Route führen, Verkehr setzen, Kamera, zeichnen (Port der Bildschleife von Drive3DView.tsx).

use super::*;

const LAMP_OFF: [&str; 5] = ["#5a1616", "#7d7f84", "#4d3510", "#4d3510", "#3a3c40"];
const LAMP_ON: [&str; 5] = ["#ff2b20", "#fff4d6", "#ffad1f", "#ffad1f", "#f4f6ff"];
/// Leuchten: Bremse (rot), links/rechts (gelb), Scheinwerfer (weiß) – Farbe, Deckkraft
const GLOW: [(&str, f32); 4] = [("#ff2a1a", 0.9), ("#ffa21a", 0.9), ("#ffa21a", 0.9), ("#fff2d0", 0.55)];

fn draw_with(world: Mat4, color: Option<[f32; 4]>, opacity: f32) -> DrawConst {
    DrawConst { world, color: color.unwrap_or([0.0, 0.0, 0.0, -1.0]), params: [opacity, 0.0, 0.0, 0.0] }
}

fn col(c: Color) -> [f32; 4] {
    [c.r, c.g, c.b, 1.0]
}

impl Scene {
    pub(super) fn apply_route(&mut self, pts: Option<Vec<[f64; 4]>>) {
        let Some(pts) = pts.filter(|p| p.len() >= 2) else {
            self.plan = None;
            self.drawn = None;
            return;
        };
        let (x, z) = self.pos;
        let (ax, az) = self.pending_anchor;
        let k = nearest_on(&pts, x, z, 0, 60).map(|n| n.0).unwrap_or(0);
        let e = lat_on(&pts, k, ax, az).0.clamp(-6.0, 6.0);
        let mut pts = blend_from(&pts, k, e, if self.route_full_from_truck { 35.0 } else { 60.0 });
        let lanes_end = pts.len();
        if !self.pending_complete {
            pts.extend(self.route_beyond(pts[lanes_end - 1]));
        }
        let cum = cum_of(&pts);
        let idx = nearest_on(&pts, x, z, 0, 200).map(|n| n.0).unwrap_or(0);
        self.plan = Some(Plan { pts, lanes_end, cum, idx, complete: self.pending_complete, gen: self.plan_gen });
        self.off_ticks = 0;
        self.drawn = None;
    }

    /// Wegpunkte der Route nach `end` (letzter Punkt der Spur-Route), geglättet, bis `ROUTE_EXT` weit
    fn route_beyond(&self, end: [f64; 4]) -> Vec<[f64; 4]> {
        let r = &self.route3d;
        let from = self.route_idx.saturating_sub(5).min(r.len());
        let Some((j, d)) = r.iter().enumerate().skip(from).take(4000).map(|(i, q)| (i, (q[0] - end[0]).hypot(q[1] - end[1]))).min_by(|a, b| a.1.total_cmp(&b.1)) else {
            return Vec::new();
        };
        if d > 60.0 {
            return Vec::new();
        }
        let mut rest: Vec<[f64; 3]> = vec![[end[0], end[1], end[2]]];
        let mut dist = 0.0;
        // den Wegpunkt am Ende der Spur-Route überspringen, wenn er hinter ihr liegt
        for q in r.iter().skip(j + 1) {
            let l = rest[rest.len() - 1];
            dist += (q[0] - l[0]).hypot(q[1] - l[1]);
            rest.push(*q);
            if dist >= ROUTE_EXT {
                break;
            }
        }
        if rest.len() < 2 {
            return Vec::new();
        }
        smooth_route(&rest).into_iter().skip(1).map(|q| [q[0], q[1], q[2], 0.0]).collect()
    }

    /// Weicht die neue Route ab unserer Lage (500 m) mehr als 3 m von der alten ab?
    fn diverges(next: &[[f64; 3]], old: &[[f64; 3]], x: f64, z: f64) -> bool {
        if old.len() < 2 || next.len() < 2 {
            return true;
        }
        let near = |r: &[[f64; 3]]| {
            r.iter().enumerate().min_by(|a, b| {
                let da = (a.1[0] - x).powi(2) + (a.1[1] - z).powi(2);
                let db = (b.1[0] - x).powi(2) + (b.1[1] - z).powi(2);
                da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
            }).map(|p| p.0).unwrap_or(0)
        };
        let (ni, oi) = (near(next), near(old));
        let mut dist = 0.0;
        for k in ni..next.len() {
            if k > ni {
                dist += (next[k][0] - next[k - 1][0]).hypot(next[k][1] - next[k - 1][1]);
            }
            if dist >= 500.0 {
                break;
            }
            let mut m = f64::INFINITY;
            for j in oi.saturating_sub(5)..(oi + 400).min(old.len() - 1) {
                let (a, b) = (old[j], old[j + 1]);
                let (sx, sz) = (b[0] - a[0], b[1] - a[1]);
                let l2 = (sx * sx + sz * sz).max(1e-9);
                let t = (((next[k][0] - a[0]) * sx + (next[k][1] - a[1]) * sz) / l2).clamp(0.0, 1.0);
                m = m.min((a[0] + sx * t - next[k][0]).hypot(a[1] + sz * t - next[k][1]));
                if m < 3.0 {
                    break;
                }
            }
            if m > 3.0 {
                return true;
            }
        }
        false
    }

    fn update_route(&mut self, t: &Telemetry, x: f64, z: f64, now: f64) {
        let l = t.live.as_ref();
        let active = t.job_active || l.is_some_and(|l| l.nav_distance > 0.0);
        let wps = t.route_waypoints.as_ref().filter(|w| w.len() >= 2);
        match wps {
            Some(w) if active => {
                let src = Arc::as_ptr(w) as usize;
                if src != self.route_src {
                    self.route_src = src;
                    let next: Vec<[f64; 3]> = w.iter().map(|p| [p[0] as f64, p[2] as f64, p[1] as f64]).collect();
                    let changed = self.plan.is_none() || Self::diverges(&next, &self.route3d, x, z);
                    self.route3d = next;
                    self.route_idx = 0;
                    if changed {
                        self.route_full_from_truck = true;
                        self.request_route();
                    }
                }
            }
            _ => {
                if !self.route3d.is_empty() || self.plan.is_some() {
                    self.route3d.clear();
                    self.route_src = 0;
                    self.plan = None;
                    self.drawn = None;
                    self.fitted.clear();
                    self.plan_gen += 1;
                }
                return;
            }
        }
        if now - self.last_route_check < 180.0 {
            return;
        }
        self.last_route_check = now;
        let Some(p) = self.plan.as_mut() else { return };
        match nearest_on(&p.pts, x, z, p.idx.saturating_sub(10), p.idx + 120) {
            Some((i, d)) if d <= 25.0 => {
                p.idx = i;
                let (lat, _, _) = lat_on(&p.pts, i, x, z);
                let limit = if p.pts[i][3] > 0.0 { 6.5 } else { 2.75 };
                self.off_ticks = if lat.abs() > limit { self.off_ticks + 1 } else { 0 };
                let remaining = p.cum[p.lanes_end - 1] - p.cum[i];
                if self.off_ticks >= 3 {
                    // Fahrer hat die Spur gewechselt
                    self.off_ticks = 0;
                    self.route_full_from_truck = true;
                    self.request_route();
                } else if !p.complete && remaining < PLAN_AHEAD - 160.0 {
                    self.route_full_from_truck = false;
                    self.request_route();
                }
            }
            _ => {
                self.route_full_from_truck = true;
                self.request_route();
            }
        }
    }

    /// Routenstück bauen (ein längeres Stück, gezeichnet wird nur ab unserer Lage). Karte: `map` = (halbe Breite,
    /// wie weit voraus); dort auch über die Spur-Route hinaus, so weit man sieht
    fn route_draw(&mut self, map: Option<(f64, f64)>, color: [f32; 4]) -> Option<(u32, u32)> {
        let (p, w) = (self.plan.as_ref()?, self.world.as_ref()?);
        let a = p.idx.saturating_sub(2);
        let (last, ahead) = match map {
            Some((_, ahead)) => (p.pts.len() - 1, ahead.max(ROUTE_AHEAD)),
            None => (p.lanes_end.min(p.pts.len()) - 1, ROUTE_AHEAD),
        };
        if a >= last {
            return None;
        }
        let mut b = p.idx;
        while b < last && p.cum[b] - p.cum[p.idx] < ahead {
            b += 1;
        }
        let map_half = map.map(|m| m.0);
        let is_map = map.is_some();
        let reuse = self.drawn.as_ref().is_some_and(|d| d.gen == p.gen && d.origin == w.origin && d.map == is_map && d.color == color && a >= d.a && b <= d.b);
        if !reuse {
            let mut b2 = b;
            while b2 < last && p.cum[b2] - p.cum[p.idx] < ahead + ROUTE_SPARE.max(ahead * 0.4) {
                b2 += 1;
            }
            let win: Vec<[f64; 3]> = p.pts[a..=b2].iter().map(|q| [q[0], q[1], q[2]]).collect();
            let route = mesh::build_route(&win, w.origin, map_half.unwrap_or(1.5), if is_map { 0.12 } else { 0.06 }, color);
            // Fahrbahn unter der Route nur, wo es Spurdaten gibt
            let lanes_win = &win[..win.len().min(p.lanes_end.saturating_sub(a))];
            let fill = mesh::build_route_fill(&w.lanes, lanes_win, w.origin);
            self.drawn = Some(RouteDraw {
                gen: p.gen,
                origin: w.origin,
                a,
                b: b2,
                map: is_map,
                color,
                route: self.gpu.mesh(&route.v, &route.i),
                fill: self.gpu.mesh(&fill.v, &fill.i),
            });
        }
        self.fitted = p.pts[a..=b.min(p.lanes_end.saturating_sub(1)).max(a)].to_vec();
        let d = self.drawn.as_ref()?;
        Some((((a - d.a) * 6) as u32, ((b - a) * 6) as u32))
    }

    fn model(&mut self, key: &str, build: impl FnOnce() -> (models::ModelGeo, Geo)) -> &GpuModel {
        if !self.models.contains_key(key) {
            if self.models.len() > 120 {
                self.models.clear();
            }
            let (m, s) = build();
            let up = upload_model(&self.gpu, &m, Some(s));
            self.models.insert(key.to_string(), up);
        }
        &self.models[key]
    }

    fn draw_model(gpu: &Gpu, m: &GpuModel, world: Mat4, lights: Lights, detail: bool, body: Option<[f32; 4]>, shadows: bool) {
        if let Some(b) = &m.body {
            gpu.draw(b, Shade::Lit, Blend::Opaque, Bias::Zero, &draw_with(world, body, 1.0));
        }
        if let Some(f) = &m.fixed {
            gpu.draw(f, Shade::Lit, Blend::Opaque, Bias::Zero, &draw_with(world, None, 1.0));
        }
        if shadows {
            if let Some(s) = &m.shadow {
                gpu.draw(s, Shade::Shadow, Blend::Alpha, Bias::M1, &draw_with(world, None, 1.0));
            }
        }
        if !detail {
            return;
        }
        let on = [lights.brake, lights.head, lights.left, lights.right, lights.reverse];
        for (i, lamp) in m.lamps.iter().enumerate() {
            if let Some(l) = lamp {
                let colr = super::c(if on[i] { LAMP_ON[i] } else { LAMP_OFF[i] });
                gpu.draw(l, Shade::Flat, Blend::Opaque, Bias::Zero, &draw_with(world, Some(colr), 1.0));
            }
        }
    }

    fn draw_glows(gpu: &Gpu, m: &GpuModel, world: Mat4, lights: Lights) {
        let on = [lights.brake, lights.left, lights.right, lights.head];
        for (i, g) in m.glows.iter().enumerate() {
            if let (Some(g), true) = (g, on[i]) {
                gpu.draw(g, Shade::Glow, Blend::Add, Bias::M1, &draw_with(world, Some(super::c(GLOW[i].0)), GLOW[i].1));
            }
        }
    }

    /// Ein Bild in `w` × `h` zeichnen; Ergebnis BGRA (oberste Zeile zuerst) und was darüber gehört
    pub fn render(&mut self, input: &Input, w: u32, h: u32) -> Option<(&[u8], Output)> {
        self.take_results();
        let now = self.now();
        let dt = ((now - self.last_frame) / 1000.0).clamp(0.0, 0.5);
        self.last_frame = now;
        let t = input.t;
        let l = t.live.as_ref().filter(|_| t.connected)?;
        let map = match input.view {
            View::Map { zoom, light } => Some((zoom, light)),
            View::Drive => None,
        };
        let ats = l.game_type == 2;
        let atlas = input.atlas.filter(|_| map.is_some());
        let mpp = map.map(|(zoom, _)| metres_per_px(zoom, atlas.and_then(|a| a.free).map(|f| f.z).unwrap_or(l.pos_z), ats));
        let radius = match mpp {
            // Karte: sichtbarer Bereich (schräg, bis ~1,5 Bildhöhen voraus) plus Rand
            Some(m) => (m * w.max(h) as f64 * 1.05).clamp(ROAD_RADIUS, 1500.0),
            None => ROAD_RADIUS,
        };

        // Verkehr und eigener Lkw in die Glättung
        let traffic_t = t.live.as_ref().and_then(|l| l.traffic_time).filter(|v| *v > 0.0);
        let own_t = Some(l.sample_time).filter(|v| *v > 0.0);
        let list = l.nearby_vehicles.as_ref().map(|v| v.as_slice()).unwrap_or(&[]);
        let key = (list.as_ptr() as usize, l.pos_x, l.pos_z, l.heading);
        if self.last_traffic != Some(key) {
            self.last_traffic = Some(key);
            let mut ins: Vec<tracks::In> = list
                .iter()
                .filter(|v| (v.y as f64 - l.pos_y).abs() < 40.0)
                .map(|v| tracks::In { id: v.id as i64, x: v.x as f64, z: v.z as f64, y: Some(v.y as f64), heading: v.heading as f64, t: traffic_t.filter(|_| own_t.is_some()) })
                .collect();
            ins.push(tracks::In {
                id: OWN_ID,
                x: l.pos_x,
                z: l.pos_z,
                y: None,
                heading: own_heading_rad(l.heading),
                t: own_t.filter(|_| traffic_t.is_some() || ins.is_empty()),
            });
            self.tracks.push(&ins, now);
        }
        let all = self.tracks.at(now);
        let me = all.iter().find(|(id, _)| *id == OWN_ID).map(|(_, s)| *s);
        // 2D-Karte: eigenen Lkw direkt und weich aus der Live-Telemetrie führen (kein variabler Traffic-Puffer,
        // kein Extrapolations-Rücksprung / Rubberbanding); in der 3D-Ansicht synchron mit dem Verkehr über `tracks`
        let (px, pz) = if map.is_some() {
            let (ox, oz) = self.pos;
            let dist = (l.pos_x - ox).hypot(l.pos_z - oz);
            if dist > 200.0 || (ox == 0.0 && oz == 0.0) {
                (l.pos_x, l.pos_z)
            } else {
                let k = 1.0 - (1.0 - 0.45f64).powf(dt * 30.0);
                (ox + (l.pos_x - ox) * k, oz + (l.pos_z - oz) * k)
            }
        } else {
            me.map(|s| (s.x, s.z)).unwrap_or((l.pos_x, l.pos_z))
        };
        let ph = if map.is_some() {
            own_heading_rad(l.heading)
        } else {
            me.map(|s| s.heading).unwrap_or_else(|| own_heading_rad(l.heading))
        };
        let (fx, fz) = fwd(ph);
        self.pos = (px, pz);

        let k_own = 1.0 - (1.0 - 0.3f64).powf(dt * 30.0);
        let raw_y = if l.pos_y.is_finite() { l.pos_y } else { 0.0 };
        let own_y = match self.own_y {
            Some(y) => y + (raw_y - y) * k_own,
            None => raw_y,
        };
        self.own_y = Some(own_y);
        // TruckPlay-Karte: ab Zoom 11,5 echte 3D-Straßen aus dem Graphen (wie im Tacho: echte Spurbreiten,
        // Überführungen, saubere Rastplätze); weiter herausgezoomt oder bei Routen-Vorschau die Europa-Kacheln
        let pi = match map {
            Some((_, true)) => 2,
            Some((_, false)) => 1,
            None => 0,
        };
        let free = atlas.and_then(|a| a.free);
        let (ccx, ccz) = free.map(|f| (f.x, f.z)).unwrap_or((px, pz));
        let want_world = match (atlas, map) {
            (Some(_), Some((zoom, _))) => zoom >= 11.5 && self.previews.is_empty() && !self.tiles_only,
            _ => true,
        };
        // Echte 3D-Szene nutzen, sobald sie geladen ist und den aktuellen Bildausschnitt abdeckt
        let use_world = want_world
            && self.world.as_ref().is_some_and(|wd| {
                atlas.is_none() || ((ccx - wd.at.0).hypot(ccz - wd.at.1) < wd.radius * 0.85 && wd.variant == input.variant)
            });
        self.using_world = use_world;
        if let (Some(a), Some((zoom, light)), Some(m)) = (atlas, map, mpp) {
            let r = (m * w.max(h) as f64 * if free.is_some() { 0.8 } else { 1.6 }).max(200.0);
            let fy = if want_world { own_y } else { 0.0 };
            self.maybe_fetch_features(ccx, ccz, fy, r.min(150_000.0), zoom, a.promods || input.variant == "promods", input.variant);
            if want_world {
                self.maybe_fetch(ccx, ccz, own_y, radius, input.variant, pi);
                if free.is_none() {
                    self.update_route(t, px, pz, now);
                }
            }
            // Vektorkacheln nur laden/aktualisieren, wenn sie tatsächlich gezeichnet werden (Zoom < 11,5 oder Szene lädt noch)
            if use_world {
                self.tiles.clear();
            } else {
                let p = if light { &PALETTES[2] } else { &TP_DARK };
                let roads = road_colors(light);
                let file = if a.promods { "promods.pmtiles" } else { "ets2.pmtiles" };
                self.tiles.update(&self.gpu, ccx, ccz, r, zoom, file, input.variant, light, a.buildings_3d, p.areas.map(c), roads);
            }
        } else {
            self.maybe_fetch(px, pz, own_y, radius, input.variant, pi);
            if let Some((zoom, _)) = map {
                self.maybe_fetch_features(px, pz, own_y, radius, zoom, input.variant == "promods", input.variant);
            }
            self.update_route(t, px, pz, now);
        }

        let own_y = if atlas.is_some() && !use_world { 0.0 } else { own_y };

        let origin = if use_world {
            self.world.as_ref().map(|w| w.origin).unwrap_or(Origin { x: ccx, z: ccz, y: own_y })
        } else if atlas.is_some() {
            // auf 1 km gerundet: die Zahlen bleiben klein, ohne dass sich der Ursprung jedes Bild bewegt
            Origin { x: (ccx / 1000.0).round() * 1000.0, z: (ccz / 1000.0).round() * 1000.0, y: 0.0 }
        } else {
            self.world.as_ref().map(|w| w.origin).unwrap_or(Origin { x: px, z: pz, y: own_y })
        };
        let (lx, ly, lz) = ((px - origin.x) as f32, (own_y - origin.y) as f32, (pz - origin.z) as f32);

        // Kamera
        let target_yaw = fz.atan2(fx);
        let cam_yaw = match self.cam_yaw {
            Some(cy) => {
                let mut d = target_yaw - cy;
                while d > std::f64::consts::PI {
                    d -= std::f64::consts::TAU;
                }
                while d < -std::f64::consts::PI {
                    d += std::f64::consts::TAU;
                }
                cy + d * (1.0 - (1.0 - 0.12f64).powf(dt * 30.0))
            }
            None => target_yaw,
        };
        self.cam_yaw = Some(cam_yaw);
        let cam_y = match self.cam_y {
            Some(y) => y + (ly as f64 - y) * (1.0 - (1.0 - 0.1f64).powf(dt * 30.0)),
            None => ly as f64,
        };
        self.cam_y = Some(cam_y);
        let view_yaw = free.map(|f| f.yaw).unwrap_or(cam_yaw);
        let (cx, cz) = (view_yaw.cos() as f32, view_yaw.sin() as f32);
        // Blickpunkt der Karte: Lkw oder die freie Mitte; frei von oben (keine Neigung)
        let (tx, tz) = ((ccx - origin.x) as f32, (ccz - origin.z) as f32);
        let pitch_deg: f32 = if free.is_some() { 0.0 } else { 38.0 };
        let aspect = w as f32 / h.max(1) as f32;

        let blink_l = l.blinker_left_active || l.blinker_left_on;
        let blink_r = l.blinker_right_active || l.blinker_right_on;
        let mirror = if map.is_none() && input.mirrors && !l.lights_hazard && blink_l != blink_r { if blink_l { -1 } else { 1 } } else { 0 };

        let (view, proj) = if let Some((_, _)) = map {
            let m = mpp.unwrap_or(0.1) as f32;
            let fov = 36.87f32;
            let dist = 0.5 * h as f32 / (fov.to_radians() / 2.0).tan() * m;
            let pitch = pitch_deg.to_radians();
            let gy = if !use_world {
                0.0
            } else if free.is_some() {
                self.world.as_ref().and_then(|wd| wd.lanes.height_at(ccx, ccz, None)).map(|y| (y - origin.y) as f32).unwrap_or(cam_y as f32)
            } else {
                cam_y as f32
            };
            let eye = [tx - cx * dist * pitch.sin(), gy + dist * pitch.cos(), tz - cz * dist * pitch.sin()];
            // senkrecht von oben: „oben“ im Bild ist die Blickrichtung
            let up = if pitch_deg < 1.0 { [cx, 0.0, cz] } else { [0.0, 1.0, 0.0] };
            (look_at(eye, [tx, gy, tz], up), perspective(fov, aspect, dist * 0.05, dist * 6.0))
        } else if mirror != 0 {
            let side = mirror as f32;
            let (fxf, fzf) = (fx as f32, fz as f32);
            let (rx, rz) = (-fzf, fxf);
            let eye = [lx + fxf * 1.6 + rx * 1.5 * side, ly + 2.6, lz + fzf * 1.6 + rz * 1.5 * side];
            let look = [eye[0] - fxf * 40.0 + rx * 3.2 * side, eye[1] - 1.6, eye[2] - fzf * 40.0 + rz * 3.2 * side];
            let fov = (2.0 * ((62f32 / 2.0).to_radians().tan() / aspect).atan()).to_degrees().min(55.0);
            (look_at(eye, look, [0.0, 1.0, 0.0]), math::flip_x(&perspective(fov, aspect, 0.5, 320.0)))
        } else {
            let eye = [lx - cx * 40.0, cam_y as f32 + 19.0, lz - cz * 40.0];
            (look_at(eye, [lx + cx * 46.0, cam_y as f32, lz + cz * 46.0], [0.0, 1.0, 0.0]), perspective(38.0, aspect, 2.0, 800.0))
        };
        let view_proj = mul(&proj, &view);
        let project = |p: [f32; 3]| -> Option<(f32, f32)> {
            let q = transform(&view_proj, p);
            if q[3] <= 0.01 {
                return None;
            }
            Some(((q[0] / q[3] + 1.0) / 2.0 * w as f32, (1.0 - q[1] / q[3]) / 2.0 * h as f32))
        };

        // Overlay-Karte: Untergrund mit eigener Deckkraft (Straßen und Route bleiben deckend)
        let ground_a = self.ground.filter(|_| map.is_some());
        let ga = ground_a.unwrap_or(1.0);
        let pal = match map {
            Some((_, true)) => &PALETTES[2],
            Some((_, false)) if atlas.is_some() || ground_a.is_some() => &TP_DARK,
            Some((_, false)) => &PALETTES[1],
            None => &PALETTES[0],
        };
        let frame = FrameConst {
            view_proj,
            view,
            fog: [FOG_START, FOG_END, if map.is_some() { 0.0 } else { 1.0 }, if map.is_some() { 1.0 } else { 0.0 }],
            road: c(pal.road),
            line: c(LINE_3D),
            edge: c(EDGE_3D),
            casing: c(pal.casing),
            sky: c(SKY),
            ground: c(BG),
            sun: [-30.0, 80.0, -40.0, 0.45],
            misc: [0.95, 0.0, 0.0, 0.0],
        };
        let mut clear = c(pal.ground);
        clear[3] = ga;
        self.gpu.begin(w, h, clear, &frame).ok()?;

        // Route (vor dem Zeichnen bauen: braucht &mut self)
        let route_color = if map.is_some() { col(input.route_color) } else { col(input.accent) };
        // Karte: Route bis über den Bildrand hinaus (geneigte Kamera: voraus etwa anderthalb Bildhöhen)
        let route_range = if use_world && free.is_none() { self.route_draw(mpp.map(|m| ((m * 5.0).max(1.6), m * w.max(h) as f64 * 1.6)), route_color) } else { None };
        // TruckPlay-Karte: wie weit wir auf der Route sind (ab da wird sie gezeichnet)
        // (Karten im Hauptfenster zeigen die ganze Route: kein Lkw, der sie abfährt)
        if let (Some(rl), true) = (self.route_line.as_mut(), atlas.is_some() && !self.whole_route) {
            let (from, to) = (rl.idx.saturating_sub(30), (rl.idx + 400).min(rl.pts.len()));
            let mut best = (rl.idx, f64::MAX);
            for i in from..to {
                let d = (rl.pts[i][0] - px).powi(2) + (rl.pts[i][1] - pz).powi(2);
                if d < best.1 {
                    best = (i, d);
                }
            }
            if best.1 > 300.0 * 300.0 {
                for (i, p) in rl.pts.iter().enumerate() {
                    let d = (p[0] - px).powi(2) + (p[1] - pz).powi(2);
                    if d < best.1 {
                        best = (i, d);
                    }
                }
            }
            rl.idx = best.0;
        }

        let gpu = &self.gpu;
        let id = draw_with(math_identity(), None, 1.0);
        // Karte: Wasser, Wasser-Masken und Land-Flicken unter allem (Schablone: Löcher und Inseln stimmen)
        if let (Some(fs), true) = (&self.features, map.is_some()) {
            let world = yaw_translate(0.0, [(fs.at.0 - origin.x) as f32, (fs.at.2 - origin.y - 0.4) as f32, (fs.at.1 - origin.z) as f32]);
            for (i, list) in fs.fills.iter().enumerate() {
                let colr = c(if i == 2 { pal.ground } else { pal.water });
                for (fan, quad) in list {
                    gpu.draw(fan, Shade::Flat, Blend::StencilMark, Bias::Zero, &draw_with(world, None, 1.0));
                    gpu.draw(quad, Shade::Flat, Blend::StencilFill, Bias::Zero, &draw_with(world, Some(colr), ga));
                }
            }
        }
        if let (Some((zoom, light)), Some(m), true) = (map, mpp, atlas.is_some() && !use_world) {
            // Kacheln: Flächen, Fähren, Straßenrand, Kreuzungen, Fahrbahn – Breiten in Bildpunkten wie der MapLibre-Stil
            let fill_px = interp_exp(zoom, 1.4, &[(3.0, 1.5), (7.0, 5.0), (10.0, 16.0), (12.0, 32.0), (14.0, 52.0), (16.0, 220.0)]);
            let casing_px = interp_exp(zoom, 1.4, &[(8.0, 1.5), (11.0, 2.5), (14.0, 4.0), (16.0, 6.0)]);
            let half = (fill_px / 2.0) as f64 * m;
            let edge = half + casing_px as f64 * m;
            let tiles = self.tiles.current();
            let at = |t: &tilemap::Tile| yaw_translate(0.0, [(t.origin.0 - origin.x) as f32, 0.0, (t.origin.1 - origin.z) as f32]);
            // Untergrund ganz aus (nur Straßen, z. B. fürs Routenbild): keine Flächen und Gebäude
            let ground_on = ga > 0.01;
            for t in tiles.iter().filter(|_| ground_on) {
                if let Some(a) = &t.areas {
                    gpu.draw(a, Shade::Flat, Blend::Under, Bias::Zero, &draw_with(at(t), None, 1.0));
                }
            }
            let ferry_half = (0.9 * m) as f32;
            for t in &tiles {
                if let Some(f) = &t.ferries {
                    gpu.draw(f, Shade::Flat, Blend::Alpha, Bias::Zero, &DrawConst { params: [0.65, ferry_half, 0.0, 0.0], ..draw_with(at(t), None, 0.65) });
                }
            }
            let casing = c(if light { "#b8b2a6" } else { "#1f2b3a" });
            for t in &tiles {
                if let Some(r) = &t.roads {
                    gpu.draw(r, Shade::Flat, Blend::Under, Bias::Zero, &DrawConst { params: [1.0, edge as f32, 0.0, 0.0], ..draw_with(at(t), Some(casing), 1.0) });
                }
            }
            for t in &tiles {
                if let Some(p) = &t.prefabs {
                    gpu.draw(p, Shade::Flat, Blend::Under, Bias::Zero, &draw_with(at(t), None, 1.0));
                }
            }
            for t in &tiles {
                if let Some(r) = &t.roads {
                    gpu.draw(r, Shade::Flat, Blend::Under, Bias::Zero, &DrawConst { params: [1.0, half as f32, 0.0, 0.0], ..draw_with(at(t), None, 1.0) });
                }
            }
            // Gebäude (ab Kachelstufe 9): 3D-Quader oder flacher Grundriss + Dachkanten
            for t in tiles.iter().filter(|_| ground_on) {
                if let Some(b) = &t.buildings {
                    gpu.draw(b, Shade::Flat, Blend::Opaque, Bias::Zero, &draw_with(at(t), None, 1.0));
                }
                if let Some(e) = &t.building_edges {
                    gpu.draw(e, Shade::Flat, Blend::Opaque, Bias::M1, &draw_with(at(t), None, 1.0));
                }
            }
            // Angebotene Routen (die gewählte zuletzt, darüber), dann die Route ab unserer Lage
            let (pick_fill, offer_fill) = if light { ("#2f7cf6", "#a9c7f5") } else { ("#3d8bff", "#7f9bcb") };
            let line_at = |l: &Line| yaw_translate(0.0, [(l.origin.0 - origin.x) as f32, 0.0, (l.origin.1 - origin.z) as f32]);
            let route_half = (5.5 * m) as f32;
            let mut order: Vec<usize> = (0..self.previews.len()).filter(|i| *i != self.picked).collect();
            if self.picked < self.previews.len() {
                order.push(self.picked);
            }
            for i in order {
                let l = &self.previews[i];
                if let Some(mesh) = &l.mesh {
                    let colr = c(if i == self.picked { pick_fill } else { offer_fill });
                    gpu.draw(mesh, Shade::Route, Blend::Alpha, Bias::Zero, &DrawConst { params: [1.0, route_half, 0.0, 0.0], ..draw_with(line_at(l), Some(colr), 1.0) });
                }
            }
            if let Some(l) = &self.route_line {
                if let Some(mesh) = &l.mesh {
                    let start = l.idx_to_i.get(l.idx).copied().unwrap_or(0);
                    gpu.draw_range(mesh, Shade::Route, Blend::Alpha, Bias::Zero, &DrawConst { params: [1.0, route_half, 0.0, 0.0], ..draw_with(line_at(l), Some(route_color), 1.0) }, start, u32::MAX);
                }
            }
        }
        if let (Some(wd), true) = (&self.world, use_world) {
            let show_b3d = atlas.is_none_or(|a| a.buildings_3d);
            // Untergrund (Flächen, Gebäude) mit der Deckkraft der Overlay-Karte; ohne sie deckend wie bisher
            let under = DrawConst { params: [ga, 0.0, 0.0, 0.0], ..id };
            if let Some(a) = &wd.areas {
                gpu.draw(a, Shade::Flat, Blend::Under, Bias::P2, &under);
            }
            if let Some(s) = &wd.surface {
                if let Some(m) = mpp {
                    // Karte: erst alle Straßen etwas breiter in der Randfarbe ohne Tiefenschreiben (sonst zeichnen
                    // sich die inneren Ränder von Kreuzungsspuren und Kappen durch die Kreuzungsfläche)
                    let casing = DrawConst { color: c(pal.casing), params: [1.0, (m * 1.6) as f32, 0.0, 0.0], ..id };
                    gpu.draw(s, Shade::Flat, Blend::Under, Bias::P2, &casing);
                }
                gpu.draw(s, Shade::Road, Blend::Opaque, Bias::P1, &id);
            }
            if let Some(d) = &self.drawn {
                if let Some(f) = &d.fill {
                    gpu.draw(f, Shade::Road, Blend::Opaque, Bias::P1, &id);
                }
            }
            if show_b3d {
                if let Some(b) = &wd.buildings {
                    gpu.draw(b, if map.is_some() { Shade::Flat } else { Shade::Lit }, Blend::Opaque, Bias::Zero, &under);
                }
                if let Some(e) = &wd.building_edges {
                    gpu.draw(e, Shade::Flat, Blend::Opaque, Bias::M1, &under);
                }
            }
            if map.is_none() {
                if let Some(m) = &wd.curve_marks {
                    gpu.draw(m, Shade::CurveMark, Blend::Alpha, Bias::M1, &id);
                }
                if let Some(m) = &wd.edge_marks {
                    gpu.draw(m, Shade::EdgeMark, Blend::Alpha, Bias::M1, &id);
                }
            }
        }
        if let (Some(d), Some((start, count))) = (&self.drawn, route_range) {
            if let Some(r) = &d.route {
                gpu.draw_range(r, Shade::Route, Blend::Alpha, Bias::M2, &id, start, count);
            }
        } else if let (true, Some(m), Some(l)) = (use_world && atlas.is_some(), mpp, &self.route_line) {
            // Eigene App-Route (ohne Spiel-GPS): Linie über der 3D-Szene zeichnen
            if let Some(mesh) = &l.mesh {
                let start = l.idx_to_i.get(l.idx).copied().unwrap_or(0);
                let line_at = yaw_translate(0.0, [(l.origin.0 - origin.x) as f32, ly + 0.25, (l.origin.1 - origin.z) as f32]);
                let route_half = (5.5 * m) as f32;
                gpu.draw_range(mesh, Shade::Route, Blend::Alpha, Bias::M2, &DrawConst { params: [1.0, route_half, 0.0, 0.0], ..draw_with(line_at, Some(route_color), 1.0) }, start, u32::MAX);
            }
        }

        let mut out = Output { mirror, light: matches!(map, Some((_, true))), ..Default::default() };
        if let Some(m) = mpp {
            out.view = Some((1.0 / m, ccx, ccz, view_yaw));
        }
        let lanes = self.world.as_ref().map(|w| w.lanes.clone());

        if let Some((_, _)) = map {
            // Karte: eigener Lkw und andere Fahrzeuge als Symbole (zeichnet der Tacho)
            if let Some(p) = project([lx, ly, lz]).filter(|_| atlas.is_none_or(|a| a.own)) {
                let rel = (target_yaw - view_yaw).to_degrees() as f32;
                out.own = Some((p.0, p.1, rel));
            }
            for (x, z, name) in &self.convoy {
                if let Some(p) = project([(x - origin.x) as f32, 0.0, (z - origin.z) as f32]) {
                    if p.0 > -40.0 && p.1 > -40.0 && p.0 < w as f32 + 40.0 && p.1 < h as f32 + 40.0 {
                        out.convoy.push((p.0, p.1, name.clone()));
                    }
                }
            }
            // Symbole, Blitzer, Städtenamen (aufrecht, Größe nach Zoom wie in der MapLibre-Karte)
            if let (Some(fs), Some((zoom, _))) = (&self.features, map) {
                let flat = !use_world;
                let ground = |x: f64, z: f64| if flat { 0.0 } else { lanes.as_deref().and_then(|ix| ix.height_at(x, z, None)).unwrap_or(own_y) - origin.y };
                let inside = |p: (f32, f32), m: f32| p.0 > -m && p.1 > -m && p.0 < w as f32 + m && p.1 < h as f32 + m;
                let size = |stops: &[(f32, f32)]| interp(zoom, stops);
                let (s_poi, s_company, s_traffic, s_cam) = (
                    size(&[(8.0, 0.65), (11.0, 1.0), (14.0, 1.4)]),
                    size(&[(9.0, 0.6), (12.0, 0.95), (15.0, 1.35)]),
                    size(&[(10.0, 0.55), (12.0, 0.85), (14.0, 1.2)]),
                    size(&[(6.5, 0.45), (9.0, 0.75), (12.0, 1.05)]),
                );
                for ic in &fs.f.icons {
                    let (min_zoom, k) = match ic.kind {
                        features::IconKind::Poi => (8.0, s_poi),
                        features::IconKind::Company => (9.0, s_company),
                        features::IconKind::Traffic => (10.0, s_traffic),
                    };
                    if zoom < min_zoom {
                        continue;
                    }
                    let Some(img) = features::icon(&ic.sprite) else { continue };
                    let p = project([(ic.x - origin.x) as f32, ground(ic.x, ic.z) as f32, (ic.z - origin.z) as f32]);
                    if let Some(p) = p.filter(|p| inside(*p, 60.0)) {
                        let (iw, ih) = (img.w as f32 / 2.0 * k, img.h as f32 / 2.0 * k);
                        out.icons.push((p.0, p.1, img, iw, ih));
                    }
                }
                if input.speedcams && zoom >= 6.5 {
                    for cam in &fs.f.cameras {
                        if let Some(p) = project([(cam.x - origin.x) as f32, ground(cam.x, cam.z) as f32, (cam.z - origin.z) as f32]).filter(|p| inside(*p, 60.0)) {
                            out.cameras.push((p.0, p.1, 48.0 * s_cam, if zoom >= 8.5 { cam.limit } else { 0 }));
                        }
                    }
                }
                for l in &fs.f.labels {
                    if let Some(p) = project([(l.x - origin.x) as f32, ground(l.x, l.z) as f32, (l.z - origin.z) as f32]).filter(|p| inside(*p, 100.0)) {
                        out.labels.push((p.0, p.1, l.text.clone()));
                    }
                }
            }
            if input.nearby && all.len() > 1 && !list.is_empty() {
                let by_id: HashMap<i64, &crate::telemetry::data::Vehicle> = list.iter().map(|v| (v.id as i64, v)).collect();
                for (id, s) in &all {
                    if *id == OWN_ID {
                        continue;
                    }
                    if let Some(v) = by_id.get(id) {
                        if v.is_trailer || (!v.is_tmp && !input.ai_traffic) {
                            continue;
                        }
                    }
                    let vy = if !use_world { 0.0 } else { s.y.unwrap_or(own_y) - origin.y };
                    if let Some(p) = project([(s.x - origin.x) as f32, vy as f32, (s.z - origin.z) as f32]) {
                        if p.0 > -20.0 && p.1 > -20.0 && p.0 < w as f32 + 20.0 && p.1 < h as f32 + 20.0 {
                            let (vx, vz) = fwd(s.heading);
                            out.others.push((p.0, p.1, (vz.atan2(vx) - view_yaw).to_degrees() as f32));
                        }
                    }
                }
            }
        } else {
            self.draw_traffic(t, &all, origin, (px, pz, ph), (lx, ly, lz), lanes.as_deref(), now, input, &project, &mut out);
        }

        let px_out = self.gpu.finish()?;
        Some((px_out, out))
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_traffic(
        &mut self,
        t: &Telemetry,
        all: &[(i64, tracks::Sample)],
        origin: Origin,
        (px, pz, ph): (f64, f64, f64),
        (lx, ly, lz): (f32, f32, f32),
        lanes: Option<&LaneIndex>,
        now: f64,
        input: &Input,
        project: &dyn Fn([f32; 3]) -> Option<(f32, f32)>,
        out: &mut Output,
    ) {
        let Some(l) = t.live.as_ref() else { return };
        let (fx, fz) = fwd(ph);
        let blink_phase = ((now / 370.0).floor() as i64) % 2 == 0;
        let list = l.nearby_vehicles.as_ref().map(|v| v.as_slice()).unwrap_or(&[]);
        let by_id: HashMap<i64, &crate::telemetry::data::Vehicle> = list.iter().map(|v| (v.id as i64, v)).collect();
        let accent = col(input.accent);

        // Eigener Lkw
        if self.own.is_none() {
            let (tr, tl) = models::own(c(models::PAINT[0]));
            let own_t = upload_model(&self.gpu, &tr, Some(models::shadow(6.0, 2.5, -0.6)));
            let own_a = upload_model(&self.gpu, &tl, Some(models::shadow(14.0, 2.6, -7.7 - models::OWN_KINGPIN)));
            self.own = Some((own_t, own_a));
        }
        let rel = if l.trailer_attached && l.trailer_heading.is_finite() {
            let mut r = (l.trailer_heading - l.heading) * std::f64::consts::TAU;
            while r > std::f64::consts::PI {
                r -= std::f64::consts::TAU;
            }
            while r < -std::f64::consts::PI {
                r += std::f64::consts::TAU;
            }
            if r.abs() > 1.75 { 0.0 } else { r }
        } else {
            0.0
        };
        self.hitch += (rel - self.hitch) * 0.35;
        let own_world = yaw_translate(yaw(fx, fz), [lx, ly, lz]);
        let kp = models::OWN_KINGPIN;
        let hitch_m = mul(&yaw_translate(self.hitch as f32, [kp, 0.0, 0.0]), &yaw_translate(0.0, [-kp, 0.0, 0.0]));
        let trailer_world = mul(&own_world, &hitch_m);
        let own_lights = Lights {
            brake: l.lights_brake,
            left: l.blinker_left_on,
            right: l.blinker_right_on,
            head: l.lights_beam_low || l.lights_beam_high || l.lights_parking,
            reverse: l.lights_reverse,
        };

        // Fahrzeug vor uns in unserer Spur
        let mut lead: Option<(i64, f64, f64)> = None;
        let mut seen = std::collections::HashSet::new();
        let mut drawn: Vec<(String, Mat4, Lights, bool, i64)> = Vec::new();
        for (id, s) in all {
            if *id == OWN_ID {
                continue;
            }
            let Some(v) = by_id.get(id) else { continue };
            seen.insert(*id);
            let len = if v.length > 0.5 { v.length } else { 4.5 };
            let wid = if v.width > 0.5 { v.width } else { 1.9 };
            let hei = if v.height > 0.5 { v.height } else { 1.5 };
            let kind = models::kind(len, v.is_trailer);
            let paint = (v.id % 3) as usize;
            let key = models::key(kind, len, wid, hei, paint);
            let car = self.cars.entry(*id).or_insert_with(|| Car {
                key: key.clone(),
                last_t: now,
                last_h: s.heading,
                last_x: s.x,
                last_z: s.z,
                speed: if v.speed.is_finite() { v.speed as f64 / 3.6 } else { 0.0 },
                accel: 0.0,
                yaw_rate: 0.0,
                brake_until: 0.0,
                blink_until: 0.0,
                blink_dir: 0,
            });
            car.key = key.clone();
            // Brems- und Blinklicht aus der Bewegung schätzen
            let dts = (now - car.last_t) / 1000.0;
            if dts >= 0.05 {
                let sp = if v.speed.is_finite() { v.speed as f64 / 3.6 } else { (s.x - car.last_x).hypot(s.z - car.last_z) / dts };
                let mut dh = s.heading - car.last_h;
                while dh > std::f64::consts::PI {
                    dh -= std::f64::consts::TAU;
                }
                while dh < -std::f64::consts::PI {
                    dh += std::f64::consts::TAU;
                }
                let k = (dts / 0.35).min(1.0);
                car.accel += ((sp - car.speed) / dts - car.accel) * k;
                car.yaw_rate += (dh / dts - car.yaw_rate) * k;
                car.speed = sp;
                car.last_t = now;
                car.last_h = s.heading;
                car.last_x = s.x;
                car.last_z = s.z;
                if car.accel < -1.1 || car.speed < 0.6 {
                    car.brake_until = now + 450.0;
                }
                if car.yaw_rate.abs() > 0.14 && car.speed > 0.8 {
                    car.blink_until = now + 1400.0;
                    car.blink_dir = if car.yaw_rate > 0.0 { -1 } else { 1 };
                }
            }
            let blinking = now < car.blink_until;
            let lights = Lights {
                brake: now < car.brake_until,
                left: blinking && car.blink_dir < 0 && blink_phase,
                right: blinking && car.blink_dir > 0 && blink_phase,
                head: true,
                reverse: false,
            };
            // Boden unter dem Fahrzeug (das Plugin meldet die Mitte des Kastens)
            let y = s.y.unwrap_or(l.pos_y);
            let bottom = y - hei as f64 / 2.0;
            let road = lanes.and_then(|ix| ix.height_at(s.x, s.z, Some(bottom)));
            let gy = match road {
                Some(r) if r > bottom - 2.5 && r < y + 1.0 => r,
                _ => if v.is_tmp { y } else { bottom },
            } - origin.y;
            let (vx, vz) = fwd(s.heading);
            let world = yaw_translate(yaw(vx, vz), [(s.x - origin.x) as f32, gy as f32, (s.z - origin.z) as f32]);
            let cam_dist = (s.x - px).hypot(s.z - pz);
            if cam_dist >= FOG_END as f64 {
                continue;
            }
            // vor uns in unserer Spur?
            let (dx, dz) = (s.x - px, s.z - pz);
            let dist = dx.hypot(dz);
            let ahead = dx * fx + dz * fz;
            let side = dx * -fz + dz * fx;
            let mut in_lane = ahead > 4.0 && ahead < 300.0 && side.abs() < 2.4 && vx * fx + vz * fz > 0.7;
            let mut along = ahead;
            if !in_lane && self.fitted.len() >= 4 && ahead > 4.0 && dist < 300.0 {
                let mut best = (2.4f64 * 2.4, None);
                for ri in (0..self.fitted.len()).step_by(2) {
                    let d2 = (s.x - self.fitted[ri][0]).powi(2) + (s.z - self.fitted[ri][1]).powi(2);
                    if d2 < best.0 {
                        best = (d2, Some(ri));
                    }
                }
                if let Some(ri) = best.1 {
                    let (p0, p1) = (self.fitted[ri.saturating_sub(1)], self.fitted[(ri + 1).min(self.fitted.len() - 1)]);
                    let rl = (p1[0] - p0[0]).hypot(p1[1] - p0[1]).max(1e-9);
                    if vx * (p1[0] - p0[0]) / rl + vz * (p1[1] - p0[1]) / rl > 0.65 {
                        in_lane = true;
                        along = dist;
                    }
                }
            }
            if in_lane {
                let gap = along - len as f64 / 2.0 - 3.5;
                if lead.is_none_or(|l| gap < l.1) {
                    lead = Some((*id, gap, gy + hei as f64 + 1.2));
                }
            }
            drawn.push((key, world, lights, cam_dist < DETAIL_DIST, *id));
            let _ = (kind, wid);
        }
        self.cars.retain(|id, _| seen.contains(id));

        // Modelle bereitstellen (brauchen &mut self), dann zeichnen
        for (key, _, _, _, id) in &drawn {
            let Some(v) = by_id.get(id) else { continue };
            let len = if v.length > 0.5 { v.length } else { 4.5 };
            let wid = if v.width > 0.5 { v.width } else { 1.9 };
            let hei = if v.height > 0.5 { v.height } else { 1.5 };
            let paint = c(models::PAINT[(v.id % 3) as usize]);
            let kind = models::kind(len, v.is_trailer);
            self.model(key, || {
                let m = match kind {
                    models::Kind::Trailer => models::trailer(len, wid, hei),
                    models::Kind::Car => models::car(len, wid, hei, paint),
                    k => models::truck(len, wid, hei, k == models::Kind::Rigid, paint),
                };
                (m, models::shadow(len, wid, 0.0))
            });
        }
        let gpu = &self.gpu;
        if let Some((tr, ta)) = &self.own {
            Self::draw_model(gpu, tr, own_world, own_lights, true, None, true);
            if l.trailer_attached {
                Self::draw_model(gpu, ta, trailer_world, own_lights, true, None, true);
            }
        }
        for (key, world, lights, detail, id) in &drawn {
            if let Some(m) = self.models.get(key) {
                let body = (lead.is_some_and(|l| l.0 == *id)).then_some(accent);
                Self::draw_model(gpu, m, *world, *lights, *detail, body, true);
            }
        }
        // Leuchten zuletzt (additiv)
        if let Some((tr, ta)) = &self.own {
            Self::draw_glows(gpu, tr, own_world, own_lights);
            if l.trailer_attached {
                Self::draw_glows(gpu, ta, trailer_world, own_lights);
            }
        }
        for (key, world, lights, detail, _) in &drawn {
            if let (Some(m), true) = (self.models.get(key), *detail) {
                Self::draw_glows(gpu, m, *world, *lights);
            }
        }

        if let (Some((id, gap, top)), 0) = (lead, out.mirror) {
            if let Some((_, s)) = all.iter().find(|(i, _)| *i == id) {
                if let Some(p) = project([(s.x - origin.x) as f32, top as f32, (s.z - origin.z) as f32]) {
                    out.lead = Some((p.0, p.1, gap.round().max(1.0) as i32));
                }
            }
        }
    }
}

/// Wie ['interpolate', ['exponential', base], ['zoom'], …]
fn interp_exp(z: f32, base: f32, stops: &[(f32, f32)]) -> f32 {
    if z <= stops[0].0 {
        return stops[0].1;
    }
    for w in stops.windows(2) {
        if z <= w[1].0 {
            let (span, t) = (w[1].0 - w[0].0, z - w[0].0);
            let k = if (base - 1.0).abs() < 1e-6 { t / span } else { (base.powf(t) - 1.0) / (base.powf(span) - 1.0) };
            return w[0].1 + (w[1].1 - w[0].1) * k;
        }
    }
    stops[stops.len() - 1].1
}

/// Straßenfarben der TruckPlay-Karte (mapPalette.ts): dunkel „von weitem“, hell je Art
pub(super) fn road_colors(light: bool) -> tilemap::RoadColors {
    if light {
        let p = &PALETTES[2];
        tilemap::RoadColors {
            kinds: [c("#b3b5b9"), c("#c9cbcf"), c("#ffffff"), c("#ffffff"), c("#c4c2bb")],
            junction: c("#ffffff"),
            ferry: c("#0ea5e9"),
            wall: c(p.wall),
            roof: c(p.roof),
            edge: c(p.edge),
        }
    } else {
        let p = &TP_DARK;
        tilemap::RoadColors {
            kinds: [c("#58687e"), c("#4e5d72"), c("#4b5b71"), c("#46566c"), c("#3a475a")],
            junction: c("#4b5b71"),
            ferry: c("#38bdf8"),
            wall: c(p.wall),
            roof: c(p.roof),
            edge: c(p.edge),
        }
    }
}

/// Wert nach Zoom wie MapLibres ['interpolate', ['linear'], ['zoom'], …]
fn interp(z: f32, stops: &[(f32, f32)]) -> f32 {
    if z <= stops[0].0 {
        return stops[0].1;
    }
    for w in stops.windows(2) {
        if z <= w[1].0 {
            return w[0].1 + (w[1].1 - w[0].1) * (z - w[0].0) / (w[1].0 - w[0].0);
        }
    }
    stops[stops.len() - 1].1
}

fn math_identity() -> Mat4 {
    gpu::IDENTITY
}

//! In-Prozess-Telemetrie für Cluster: liest direkt aus den C++-Puffern des Plugins
//! (`scsTelemetryMap_t`, `OPCRouteData`, `OPCTrafficData`, `ETS2LASemaphore`), ohne Shared Memory.

use parking_lot::RwLock;
use std::sync::Arc;

#[derive(Clone, Default, Debug)]
pub struct Telemetry {
    pub connected: bool,
    pub live: Option<Live>,
    pub job_active: bool,
    pub is_truckers_mp: bool,
    pub is_truckline_mp: bool,
    pub is_promods: bool,
    pub route_waypoints: Option<Arc<Vec<[f32; 3]>>>,
    pub route_count: Option<u32>,
}

#[derive(Clone, Default, Debug)]
pub struct Live {
    pub multiplayer_time_offset: i64,
    pub game_time: u32,
    pub game_type: u32,
    pub speed: f32,
    pub rpm: f32,
    pub fuel: f32,
    pub cargo_mass: f32,
    pub fuel_range: f32,
    pub wear_truck: f32,
    pub gear: i32,
    pub cruise_control: f32,
    pub nav_time: f32,
    pub nav_distance: f32,
    pub speed_limit: f32,
    pub avg_consumption: f32,
    /// Kilometerstand des Lkw (km)
    pub odometer: f32,
    pub paused: bool,
    pub cargo: String,
    pub dest: String,
    pub dest_company: String,
    pub source: String,
    pub pos_x: f64,
    pub pos_y: f64,
    pub pos_z: f64,
    pub heading: f64,
    pub trailer_heading: f64,
    pub income: u64,
    pub on_job: bool,
    pub trailer_attached: bool,
    pub wipers: bool,
    pub park_brake: bool,
    pub blinker_left_active: bool,
    pub blinker_right_active: bool,
    pub blinker_left_on: bool,
    pub blinker_right_on: bool,
    pub lights_parking: bool,
    pub lights_beam_low: bool,
    pub lights_beam_high: bool,
    pub lights_hazard: bool,
    pub lights_brake: bool,
    pub lights_reverse: bool,
    pub electric_enabled: bool,
    pub engine_enabled: bool,
    pub fuel_warning: bool,
    pub air_pressure_warning: bool,
    pub oil_pressure_warning: bool,
    pub water_temperature_warning: bool,
    pub battery_voltage_warning: bool,
    pub air_pressure_emergency: bool,
    pub adblue_warning: bool,
    pub sample_time: f64,
    pub traffic_time: Option<f64>,
    pub nearby_vehicles: Option<Arc<Vec<Vehicle>>>,
    pub semaphores: Arc<Vec<Semaphore>>,
}

#[derive(Clone, Default, Debug)]
pub struct Vehicle {
    pub id: u32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub heading: f32,
    pub speed: f32,
    pub width: f32,
    pub height: f32,
    pub length: f32,
    pub is_trailer: bool,
    pub is_tmp: bool,
}

#[derive(Clone, Default, Debug)]
pub struct Semaphore {
    pub id: i32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub heading: f32,
    pub kind: i32,
    pub state: i32,
    pub time_remaining: f32,
}

pub mod data {
    pub use super::{Live, Semaphore, Telemetry, Vehicle};
}

const ROUTE_MAGIC: u32 = 0x4F50_5243;
const TRAFFIC_MAGIC: u32 = 0x4F50_5452;

fn finite32(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

fn finite64(v: f64) -> f64 {
    if v.is_finite() { v } else { 0.0 }
}

pub struct Raw<'a>(pub &'a [u8]);

impl Raw<'_> {
    fn arr<const N: usize>(&self, off: usize) -> [u8; N] {
        let mut a = [0u8; N];
        if let Some(s) = self.0.get(off..off + N) {
            a.copy_from_slice(s);
        }
        a
    }
    pub fn b(&self, off: usize) -> bool {
        self.0.get(off).copied().unwrap_or(0) > 0
    }
    pub fn u8(&self, off: usize) -> u8 {
        self.0.get(off).copied().unwrap_or(0)
    }
    pub fn i16(&self, off: usize) -> i16 {
        i16::from_le_bytes(self.arr(off))
    }
    pub fn u32(&self, off: usize) -> u32 {
        u32::from_le_bytes(self.arr(off))
    }
    pub fn i32(&self, off: usize) -> i32 {
        i32::from_le_bytes(self.arr(off))
    }
    pub fn u64(&self, off: usize) -> u64 {
        u64::from_le_bytes(self.arr(off))
    }
    pub fn i64(&self, off: usize) -> i64 {
        i64::from_le_bytes(self.arr(off))
    }
    pub fn f32(&self, off: usize) -> f32 {
        finite32(f32::from_le_bytes(self.arr(off)))
    }
    pub fn f64(&self, off: usize) -> f64 {
        finite64(f64::from_le_bytes(self.arr(off)))
    }
    pub fn string(&self, off: usize, max: usize) -> String {
        let Some(slice) = self.0.get(off..self.0.len().min(off + max)) else { return String::new() };
        let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        let bytes = &slice[..end];
        let s = match std::str::from_utf8(bytes) {
            Ok(u) => u.to_string(),
            Err(_) => encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned(),
        };
        s.trim().to_string()
    }
}

struct SnapshotCache {
    latest: Telemetry,
    last_route_seq: u32,
    cached_route: Option<Arc<Vec<[f32; 3]>>>,
    cached_route_count: Option<u32>,
    last_traffic_seq: u32,
    cached_traffic: Option<Arc<Vec<Vehicle>>>,
    cached_traffic_time: f64,
}

impl Default for SnapshotCache {
    fn default() -> Self {
        Self {
            latest: Telemetry::default(),
            last_route_seq: u32::MAX,
            cached_route: None,
            cached_route_count: None,
            last_traffic_seq: u32::MAX,
            cached_traffic: None,
            cached_traffic_time: 0.0,
        }
    }
}

static STATE: RwLock<Option<SnapshotCache>> = RwLock::new(None);

pub fn latest() -> Option<Telemetry> {
    STATE.read().as_ref().map(|s| s.latest.clone())
}

pub fn reset() {
    *STATE.write() = None;
}

pub fn push_raw(
    scs: &[u8],
    route: Option<&[u8]>,
    traffic: Option<&[u8]>,
    semaphores: Option<&[u8]>,
    is_tmp: bool,
    is_tlmp: bool,
    is_promods: bool,
) {
    let mut guard = STATE.write();
    let cache = guard.get_or_insert_with(SnapshotCache::default);
    let r = Raw(scs);
    let sdk_active = r.b(0);
    let major = r.u32(44);
    if major == 0 || !sdk_active {
        cache.latest.connected = false;
        cache.latest.live = None;
        return;
    }

    let mut mass = r.f32(748) / 1000.0;
    if mass <= 0.0 {
        let unit_mass = r.f32(944) / 1000.0;
        let unit_count = r.u32(96); // config_ui.unitCount (92 ist maxTrailerCount)
        if unit_mass > 0.0 && unit_count > 0 {
            mass = unit_mass * unit_count as f32;
        }
    }
    let mut range = r.f32(1008);
    let avg_cons = r.f32(1004);
    if range <= 0.0 && avg_cons > 0.0 {
        range = r.f32(1000) / avg_cons;
    }
    let raw_limit = r.f32(1068);
    let mut speed_limit = if raw_limit > 0.0 { (raw_limit * 3.6).round() } else { 0.0 };
    let trailer_id = r.string(6920, 64);

    let mut l = Live {
        multiplayer_time_offset: r.i64(32),
        game_time: r.u32(64),
        game_type: r.u32(52),
        speed: r.f32(948) * 3.6,
        rpm: r.f32(952),
        fuel: r.f32(1000),
        cargo_mass: mass,
        fuel_range: finite32(range),
        wear_truck: r.f32(1048) * 100.0,
        gear: r.i32(508),
        cruise_control: if r.b(1589) { r.f32(988) * 3.6 } else { 0.0 },
        nav_time: r.f32(1064),
        nav_distance: r.f32(1060),
        speed_limit,
        avg_consumption: avg_cons,
        odometer: r.f32(1056),
        paused: r.b(4),
        cargo: r.string(2620, 64),
        dest: r.string(2748, 64),
        dest_company: r.string(2876, 64),
        source: r.string(3004, 64),
        pos_x: r.f64(2200),
        pos_y: r.f64(2208),
        pos_z: r.f64(2216),
        heading: r.f64(2224),
        trailer_heading: r.f64(6896),
        income: r.u64(4000),
        on_job: r.b(4300),
        trailer_attached: r.b(6080) || !trailer_id.is_empty() || r.b(1611) || r.b(1564),
        wipers: r.b(1577),
        park_brake: r.b(1566),
        blinker_left_active: r.b(1578),
        blinker_right_active: r.b(1579),
        blinker_left_on: r.b(1580),
        blinker_right_on: r.b(1581),
        lights_parking: r.b(1582),
        lights_beam_low: r.b(1583),
        lights_beam_high: r.b(1584),
        lights_hazard: r.b(1588),
        lights_brake: r.b(1586),
        lights_reverse: r.b(1587),
        electric_enabled: r.b(1575),
        engine_enabled: r.b(1576),
        fuel_warning: r.b(1570),
        air_pressure_warning: r.b(1568),
        oil_pressure_warning: r.b(1572),
        water_temperature_warning: r.b(1573),
        battery_voltage_warning: r.b(1574),
        air_pressure_emergency: r.b(1569),
        adblue_warning: r.b(1571),
        sample_time: r.u64(24) as f64 / 1000.0,
        ..Default::default()
    };

    if let Some(rb) = route {
        let rr = Raw(rb);
        if rb.len() >= 68 && rr.u32(0) == ROUTE_MAGIC {
            if speed_limit <= 0.0 {
                let v = rr.f32(48);
                if v > 0.0 && v.is_finite() {
                    speed_limit = (v * 3.6).round();
                    l.speed_limit = speed_limit;
                }
            }
            let seq = rr.u32(12);
            if seq != cache.last_route_seq {
                cache.last_route_seq = seq;
                let count = rr.u32(8).min(4000);
                let mut pts = Vec::with_capacity(count as usize);
                for i in 0..count as usize {
                    let o = 68 + i * 12;
                    if o + 12 > rb.len() {
                        break;
                    }
                    pts.push([rr.f32(o), rr.f32(o + 4), rr.f32(o + 8)]);
                }
                cache.cached_route = Some(Arc::new(pts));
                cache.cached_route_count = Some(count);
            }
        }
    }

    let mut tmp_hint = is_tmp;
    let mut tlmp_hint = is_tlmp;
    if let Some(tb) = traffic {
        let tr = Raw(tb);
        if tb.len() >= 64 && tr.u32(0) == TRAFFIC_MAGIC {
            let mp_type = tr.u8(24);
            if mp_type == 3 {
                tmp_hint = true;
            } else if mp_type == 4 {
                tlmp_hint = true;
            }
            let seq = tr.u32(12);
            if seq != cache.last_traffic_seq || cache.cached_traffic.is_none() {
                cache.last_traffic_seq = seq;
                let count = tr.u32(8).min(1024);
                let mut vehicles = Vec::with_capacity(count as usize);
                for i in 0..count as usize {
                    let o = 64 + i * 48;
                    if o + 48 > tb.len() {
                        break;
                    }
                    let is_tmp_v = tr.u8(o + 37) == 1;
                    if is_tmp_v {
                        tmp_hint = true;
                    }
                    vehicles.push(Vehicle {
                        id: tr.u32(o),
                        x: tr.f32(o + 4),
                        y: tr.f32(o + 8),
                        z: tr.f32(o + 12),
                        heading: tr.f32(o + 16),
                        speed: tr.f32(o + 20),
                        width: tr.f32(o + 24),
                        height: tr.f32(o + 28),
                        length: tr.f32(o + 32),
                        is_trailer: tr.u8(o + 36) == 1,
                        is_tmp: is_tmp_v,
                    });
                }
                cache.cached_traffic = Some(Arc::new(vehicles));
                let stamp = tr.u32(16) as u64 | ((tr.u32(20) as u64) << 32);
                cache.cached_traffic_time = if tr.u32(4) >= 2 && stamp > 0 {
                    stamp as f64 / 1000.0
                } else {
                    l.sample_time
                };
            }
            l.traffic_time = Some(cache.cached_traffic_time);
            l.nearby_vehicles = cache.cached_traffic.clone();
        }
    }

    if let Some(sb) = semaphores {
        let sr = Raw(sb);
        let mut sems = Vec::new();
        for i in 0..40usize {
            let o = i * 48;
            if o + 48 > sb.len() {
                break;
            }
            let kind = sr.i32(o + 32);
            if kind <= 0 {
                continue;
            }
            let (px, py, pz) = (sr.f32(o), sr.f32(o + 4), sr.f32(o + 8));
            let (cx, cz) = (sr.i16(o + 12), sr.i16(o + 14));
            let (rw, rx, ry, rz) = (sr.f32(o + 16), sr.f32(o + 20), sr.f32(o + 24), sr.f32(o + 28));
            let x = px + cx as f32 * 512.0;
            let z = pz + cz as f32 * 512.0;
            if !x.is_finite() || x.abs() > 2_000_000.0 {
                continue;
            }
            let siny = 2.0 * (rw * ry + rx * rz);
            let cosy = 1.0 - 2.0 * (ry * ry + rz * rz);
            sems.push(Semaphore {
                id: sr.i32(o + 44),
                x,
                y: py,
                z,
                heading: siny.atan2(cosy),
                kind,
                state: sr.i32(o + 40),
                time_remaining: finite32(sr.f32(o + 36)),
            });
        }
        l.semaphores = Arc::new(sems);
    }

    let job_active = l.on_job || !l.cargo.is_empty();
    cache.latest = Telemetry {
        connected: true,
        live: Some(l),
        job_active,
        is_truckers_mp: tmp_hint,
        is_truckline_mp: tlmp_hint,
        is_promods,
        route_waypoints: cache.cached_route.clone(),
        route_count: cache.cached_route_count,
    };
}

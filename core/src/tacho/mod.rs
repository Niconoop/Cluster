//! Nativer Cluster-Tacho-Renderer: Direct2D + DirectWrite + Direct3D 11 (`scene3d`).
//! Läuft auf einem eigenen Hintergrund-Thread und liefert fertige 1280×480-BGRA-Bilder
//! per Zero-Copy-Double-Buffer an den DX11-Present-Hook von `Cluster.dll`.

pub mod draw;
mod lane;
pub mod nav;

use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::config::{self, ClusterSettings};
use crate::logic;
use crate::native_gfx::{Color, Gfx, Image, Surface};
use crate::telemetry::Telemetry;
pub use draw::Widget;
use draw::{Alert, Data, Design, Frame, Media, Settings, H, W};

pub const TACHO_WIDTH: u32 = 1280;
pub const TACHO_HEIGHT: u32 = 480;

const MESSAGE_FOR: Duration = Duration::from_secs(7);
const MESSAGE_FORGET: Duration = Duration::from_secs(10);
const SCENE_IDLE_CLOSE: Duration = Duration::from_secs(90);

/// Menüknopf „Trip auf 0 stellen“ (cluster_core_reset_trip); der Render-Thread übernimmt ihn beim nächsten Bild
static TRIP_RESET: AtomicBool = AtomicBool::new(false);

pub fn request_trip_reset() {
    TRIP_RESET.store(true, Ordering::SeqCst);
}

/// Trip-Zähler aus dem Kilometerstand; gespeichert in `Dokumente\<Spiel>\Cluster	rip.json`
struct Trip {
    start: f64,
    last: f64,
    saved_last: f64,
}

impl Trip {
    fn path() -> std::path::PathBuf {
        crate::cluster_data_dir().join("trip.json")
    }

    fn load() -> Trip {
        let v: serde_json::Value = std::fs::read_to_string(Self::path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let f = |k: &str| v[k].as_f64().unwrap_or(0.0);
        Trip { start: f("start"), last: f("last"), saved_last: f("last") }
    }

    /// Trip-Kilometer zum Kilometerstand `odo` (km) und ob der Stand gespeichert werden soll
    fn update(&mut self, odo: f64, reset: bool) -> (f32, bool) {
        let mut changed = false;
        if reset || self.start <= 0.0 || odo < self.start || (self.last > 0.0 && (odo - self.last).abs() > 3.0) {
            // Rückstellung, erster Start, anderer Lkw (Stand springt) oder Stand kleiner als der Beginn: neu ab hier
            self.start = odo;
            changed = true;
        }
        self.last = odo;
        let save = changed || (odo - self.saved_last).abs() >= 1.0;
        if save {
            self.saved_last = odo;
        }
        ((((odo - self.start).max(0.0) * 10.0).floor() / 10.0) as f32, save)
    }

    fn save(&self) {
        let path = Self::path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, serde_json::json!({ "start": self.start, "last": self.last }).to_string());
    }
}

/// Durchschnittsverbrauch ruhig anzeigen: Spielwert geglättet, neue Zahl erst bei deutlicher Änderung und
/// höchstens alle 2 s (der Spielwert springt sonst zwischen zwei Nachbarwerten hin und her); 0 = letzten behalten
struct SteadyConsumption {
    filt: f32,
    shown: f32,
    at: Option<Instant>,
}

impl SteadyConsumption {
    fn update(&mut self, raw: f32, dt: f32, now: Instant) -> f32 {
        if !(raw.is_finite() && raw > 0.0) {
            return self.shown;
        }
        if self.shown <= 0.0 {
            self.filt = raw;
            self.shown = (raw * 1000.0).round() / 1000.0;
            self.at = Some(now);
            return self.shown;
        }
        self.filt += (raw - self.filt) * (dt / 3.0).min(1.0);
        let away = ((self.filt - self.shown) * 100.0).abs() >= 0.08;
        if away && self.at.is_none_or(|a| now.duration_since(a) >= Duration::from_secs(2)) {
            self.shown = (self.filt * 1000.0).round() / 1000.0;
            self.at = Some(now);
        }
        self.shown
    }
}

fn settings_from(c: &ClusterSettings) -> Settings {
    let mut enabled: Vec<Widget> = c.enabled_widgets.iter().filter_map(|s| Widget::parse(s)).collect();
    if enabled.is_empty() {
        enabled = vec![Widget::Music, Widget::Map, Widget::Drive3d, Widget::Truck, Widget::Job, Widget::Clean];
    }
    let active = Widget::parse(&c.active_widget).unwrap_or(enabled[0]);
    Settings {
        design: Design::parse(&c.design),
        accent: Color::hex(&c.accent_color).unwrap_or(Color::rgb(0x38, 0xbd, 0xf8)),
        active,
        enabled,
        unit: c.unit.clone(),
        show_limit: c.show_speed_limit,
        rpm_warning: c.show_rpm_warning,
        blinkers: c.show_blinkers,
        cruise: c.show_cruise,
        brightness: c.brightness.clamp(40.0, 100.0),
        scale: c.scale.clamp(0.7, 1.4),
        map_zoom: c.map_zoom.clamp(8.0, 18.0),
        map_source: c.map_source.clone(),
        nearby: c.show_nearby,
        mirrors: c.show_mirrors,
        lane_assist: c.show_lane_assist,
        trip_reset_at: 0.0,
    }
}

fn data_of(t: &Telemetry) -> Data {
    let Some(l) = t.live.as_ref().filter(|_| t.connected) else { return Data::default() };
    let hazard = l.lights_hazard && (l.blinker_left_on || l.blinker_right_on);
    Data {
        connected: true,
        ats: l.game_type == 2,
        speed: l.speed,
        speed_limit: l.speed_limit,
        cruise: l.cruise_control,
        rpm: l.rpm,
        gear: l.gear,
        fuel: l.fuel,
        fuel_range: l.fuel_range,
        avg_consumption: l.avg_consumption,
        nav_distance: l.nav_distance,
        nav_time: l.nav_time,
        wear_truck: l.wear_truck,
        cargo: l.cargo.clone(),
        cargo_mass: l.cargo_mass,
        source: l.source.clone(),
        dest: l.dest.clone(),
        dest_company: l.dest_company.clone(),
        income: l.income,
        game_minutes: (l.game_time > 0).then(|| l.game_time as i64 + l.multiplayer_time_offset),
        blinker_left: l.blinker_left_on || hazard,
        blinker_right: l.blinker_right_on || hazard,
        low: l.lights_beam_low,
        high: l.lights_beam_high,
        wipers: l.wipers,
        park: l.park_brake,
        fuel_warn: l.fuel_warning,
        oil: l.oil_pressure_warning,
        water: l.water_temperature_warning,
        air: l.air_pressure_warning,
        air_emergency: l.air_pressure_emergency,
        battery: l.battery_voltage_warning,
        adblue: l.adblue_warning,
        electric: l.electric_enabled,
        engine: l.engine_enabled,
        trip: None,
    }
}

fn blind_spot(t: &Telemetry) -> (bool, bool) {
    let Some(l) = t.live.as_ref() else { return (false, false) };
    let Some(list) = l.nearby_vehicles.as_ref().filter(|v| !v.is_empty()) else { return (false, false) };
    if l.speed.abs() < 8.0 {
        return (false, false);
    }
    let rad = |h: f64| if h.abs() <= 1.0 { h * std::f64::consts::TAU } else { h };
    let fwd = |h: f64| (-h.sin(), -h.cos());
    let h = rad(l.heading);
    let (fx, fz) = fwd(h);
    let behind = if l.trailer_attached { 17.5 } else { 6.0 };
    let th = if l.trailer_attached && l.trailer_heading.is_finite() { rad(l.trailer_heading) } else { h };
    let (tx, tz) = fwd(th);
    let (hx, hz) = (l.pos_x - fx * 2.5, l.pos_z - fz * 2.5);
    let (mut left, mut right) = (false, false);
    for v in list.iter() {
        let (vx, vz) = (v.x as f64, v.z as f64);
        if ((v.y as f64) - l.pos_y).abs() > 5.0 {
            continue;
        }
        let (hx2, hz2) = fwd(v.heading as f64);
        if hx2 * fx + hz2 * fz < 0.75 {
            continue;
        }
        let half = ((if v.length > 0.0 { v.length } else { 4.5 }) as f64 / 2.0).max(1.0);
        let (mut dx, mut dz) = (vx - l.pos_x, vz - l.pos_z);
        let mut along = dx * fx + dz * fz;
        let mut lat = dx * -fz + dz * fx;
        if along < -2.5 {
            dx = vx - hx;
            dz = vz - hz;
            along = -2.5 + (dx * tx + dz * tz);
            lat = dx * -tz + dz * tx;
        }
        if along - half > 3.5 || along + half < -behind {
            continue;
        }
        let a = lat.abs();
        if !(1.9..=6.5).contains(&a) {
            continue;
        }
        if lat < 0.0 {
            left = true;
        } else {
            right = true;
        }
    }
    (left, right)
}

fn variant_of(source: &str, t: &Telemetry) -> &'static str {
    match source {
        "promods" => "promods",
        "truckline" => "tl",
        "truckersmp" => "tmp",
        "standard" => "sp",
        _ if t.is_promods => "promods",
        _ if t.is_truckline_mp && !t.is_truckers_mp => "tl",
        _ if t.is_truckers_mp => "tmp",
        _ => "sp",
    }
}

fn decode_cover(bytes: &[u8]) -> Option<Image> {
    let img = image::load_from_memory(bytes).ok()?.resize(256, 256, image::imageops::FilterType::Triangle).to_rgba8();
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.len().hash(&mut h);
    bytes[..bytes.len().min(512)].hash(&mut h);
    Some(Image::from_rgba(h.finish(), img.width(), img.height(), img.as_raw()))
}

pub struct NativeTacho {
    gfx: Gfx,
    surface: Surface,
    cfg: ClusterSettings,
    cfg_ver: u64,
    settings: Settings,
    media: Option<Media>,
    media_at: Instant,
    cover_key: u64,
    cover_img: Option<Arc<Image>>,
    nav: nav::Instruction,
    nav_at: Option<Instant>,
    speed_s: f32,
    rpm_s: f32,
    last_tick: Instant,
    spot_until: (Option<Instant>, Option<Instant>),
    lane: lane::LaneAssist,
    trip: Trip,
    consumption: SteadyConsumption,
    widget_since: Instant,
    last_key: u64,
    alerts: Vec<(Alert, Instant, Instant)>,
    scene: Option<crate::scene3d::Scene>,
    scene_unused_since: Option<Instant>,
    scene_failed: bool,
}

impl NativeTacho {
    pub fn new() -> windows::core::Result<Self> {
        let gfx = Gfx::new()?;
        let surface = Surface::offscreen(&gfx)?;
        let cfg = config::get();
        let settings = settings_from(&cfg);
        Ok(NativeTacho {
            gfx,
            surface,
            cfg_ver: config::version(),
            cfg,
            settings,
            media: None,
            media_at: Instant::now(),
            cover_key: 0,
            cover_img: None,
            nav: nav::Instruction::default(),
            nav_at: None,
            speed_s: 0.0,
            rpm_s: 0.0,
            last_tick: Instant::now(),
            spot_until: (None, None),
            lane: lane::LaneAssist::new(),
            trip: Trip::load(),
            consumption: SteadyConsumption { filt: 0.0, shown: 0.0, at: None },
            widget_since: Instant::now() - Duration::from_secs(5),
            last_key: 0,
            alerts: Vec::new(),
            scene: None,
            scene_unused_since: None,
            scene_failed: false,
        })
    }

    fn sync_config(&mut self) {
        let v = config::version();
        if v == self.cfg_ver {
            return;
        }
        self.cfg_ver = v;
        let next = config::get();
        let next_s = settings_from(&next);
        if next_s.active != self.settings.active {
            self.widget_since = Instant::now();
        }
        if !next.map_3d_enabled && self.scene.is_some() {
            self.scene = None;
            crate::log!("[Cluster] Karte/3D per Einstellung freigegeben");
        }
        if !next.map_3d_enabled && !next.nav_graph_enabled {
            crate::routing::clear();
        }
        self.cfg = next;
        self.settings = next_s;
    }

    fn sync_smtc(&mut self, now: Instant) {
        if let Some(m) = crate::smtc::latest() {
            let key = {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                if let Some(b) = &m.cover_bytes {
                    b.len().hash(&mut h);
                    b[..b.len().min(256)].hash(&mut h);
                }
                h.finish()
            };
            if key != self.cover_key {
                self.cover_key = key;
                self.cover_img = m.cover_bytes.as_deref().and_then(decode_cover).map(Arc::new);
            }
            let prev = self.media.as_ref();
            let same_track = prev.is_some_and(|p| p.title == m.title && p.artist == m.artist);
            let progress_ms = if same_track && m.playing && m.duration_ms > 0 {
                let old = prev.unwrap().progress_ms;
                // Wenn SMTC stehenbleibt, lokal weiterzählen; bei Sprüngen > 3 s übernehmen
                if (m.progress_ms - old).abs() > 3000 {
                    m.progress_ms
                } else {
                    (old + now.duration_since(self.media_at).as_millis() as i64).min(m.duration_ms)
                }
            } else {
                m.progress_ms
            };
            self.media = Some(Media {
                title: m.title,
                artist: m.artist,
                source: m.source,
                playing: m.playing,
                progress_ms,
                duration_ms: m.duration_ms,
                cover: self.cover_img.clone(),
            });
            self.media_at = now;
        } else {
            self.media = None;
            self.cover_key = 0;
            self.cover_img = None;
        }
    }

    pub fn render(&mut self, force: bool) -> Option<&[u8]> {
        self.sync_config();
        let now = Instant::now();
        self.sync_smtc(now);

        let t = crate::telemetry::latest().unwrap_or_default();
        let mut d = data_of(&t);
        let dt = now.duration_since(self.last_tick).as_secs_f32().min(0.5);
        self.last_tick = now;

        let k = (dt / 0.12).min(1.0);
        self.speed_s += (d.speed.max(0.0) - self.speed_s) * k;
        self.rpm_s += (d.rpm.max(0.0) - self.rpm_s) * k;
        if (self.speed_s - d.speed).abs() < 0.05 {
            self.speed_s = d.speed.max(0.0);
        }
        if (self.rpm_s - d.rpm).abs() < 1.0 {
            self.rpm_s = d.rpm.max(0.0);
        }
        if d.connected {
            d.avg_consumption = self.consumption.update(d.avg_consumption, dt, now);
            if let Some(l) = t.live.as_ref().filter(|l| l.odometer > 0.0) {
                let (km, save) = self.trip.update(l.odometer as f64, TRIP_RESET.swap(false, Ordering::SeqCst));
                if save {
                    self.trip.save();
                }
                d.trip = Some(km);
            }
        }

        // Navi (nur mit Straßengraph, falls aktiviert und Kartendaten lokal vorhanden)
        let has_nav = (!d.dest.is_empty() && d.dest != "None") || d.nav_distance > 0.0;
        if d.connected && has_nav && self.cfg.nav_graph_enabled && crate::routing::map_dir().is_some()
            && self.nav_at.is_none_or(|a| a.elapsed().as_millis() >= 280)
        {
            self.nav_at = Some(now);
            let wps = t.route_waypoints.as_ref().filter(|w| !w.is_empty() && (t.job_active || d.nav_distance > 0.0));
            let dest = Some(d.dest.as_str()).filter(|s| !s.is_empty());
            self.nav = match (wps, t.live.as_ref()) {
                (Some(w), Some(l)) => match nav::route_for(w, (l.pos_x, l.pos_z)) {
                    Some(r) => nav::next_instruction(&r.coords, l.pos_x, l.pos_z, dest, &r.lanes, &r.turns, l.heading, d.speed_limit as f64),
                    None => nav::Instruction::default(),
                },
                _ => nav::Instruction::default(),
            };
        } else if !has_nav || !self.cfg.nav_graph_enabled {
            self.nav = nav::Instruction::default();
        }

        let light = t.live.as_ref().filter(|_| d.connected).and_then(|l| logic::approaching_light(&l.semaphores, l.pos_x, l.pos_z, l.heading, 100.0));
        let (sl, sr) = blind_spot(&t);
        let hold = Duration::from_millis(600);
        if sl {
            self.spot_until.0 = Some(now + hold);
        }
        if sr {
            self.spot_until.1 = Some(now + hold);
        }
        let spot = (
            if self.spot_until.0.is_some_and(|u| u > now) { 1.0 } else { 0.0 },
            if self.spot_until.1.is_some_and(|u| u > now) { 1.0 } else { 0.0 },
        );
        // Spurhaltewarnung (ohne Blinker auf die Markierung): in der Mitte, die überfahrene Linie pulsiert 2,5× pro Sekunde.
        // Braucht den Straßengraphen (nur wenn er erlaubt ist und Kartendaten da sind)
        let lane_on = self.settings.lane_assist && d.connected && self.cfg.nav_graph_enabled && crate::routing::map_dir().is_some();
        let (ll, lr) = self.lane.update(&t, variant_of(&self.settings.map_source, &t), lane_on, now);
        let lane = if ll > 0.0 || lr > 0.0 {
            let ph = (now.duration_since(self.widget_since).as_secs_f32() * 2.5).fract();
            let k = ((0.55 + 0.45 * (ph * std::f32::consts::TAU).cos()) * 10.0).round() / 10.0;
            (ll * k, lr * k)
        } else {
            (0.0, 0.0)
        };

        let widget_in = (self.widget_since.elapsed().as_secs_f32() / 0.32).min(1.0);

        let active: Vec<Alert> = Alert::ALL.into_iter().filter(|a| a.active(&d)).collect();
        for a in &active {
            match self.alerts.iter_mut().find(|(b, _, _)| b == a) {
                Some(e) => e.2 = now,
                None => self.alerts.push((*a, now, now)),
            }
        }
        self.alerts.retain(|(_, _, last)| now.duration_since(*last) < MESSAGE_FORGET);
        let message = active.iter().find_map(|a| {
            let since = self.alerts.iter().find(|(b, _, _)| b == a)?.1;
            let age = now.duration_since(since);
            (a.sticky() || age < MESSAGE_FOR).then(|| (*a, (age.as_secs_f32() / 0.3).min(1.0)))
        });

        let wants_scene = d.connected && self.cfg.map_3d_enabled && self.settings.active.is_scene() && crate::routing::map_dir().is_some();
        if wants_scene {
            self.scene_unused_since = None;
            if self.scene.is_none() && !self.scene_failed {
                if crate::free_ram_mb() >= 900 {
                    match crate::scene3d::Scene::new() {
                        Ok(sc) => self.scene = Some(sc),
                        Err(e) => {
                            crate::log!("[Cluster] Karte/3D nicht verfügbar: {e}");
                            self.scene_failed = true;
                        }
                    }
                }
            }
        } else if self.scene.is_some() {
            let since = *self.scene_unused_since.get_or_insert(now);
            if now.duration_since(since) >= SCENE_IDLE_CLOSE || crate::free_ram_mb() < 900 {
                self.scene = None;
                crate::log!("[Cluster] Karte/3D-Renderer freigegeben");
                if !self.cfg.nav_graph_enabled || crate::free_ram_mb() < 1200 {
                    crate::routing::clear();
                }
            }
        }

        let scene_out = if wants_scene {
            let (_, w, _) = draw::scene_rect(self.settings.design);
            let view = if self.settings.active == Widget::Map {
                crate::scene3d::View::Map { zoom: self.settings.map_zoom, light: !d.low }
            } else {
                crate::scene3d::View::Drive
            };
            let input = crate::scene3d::Input {
                t: &t,
                view,
                accent: self.settings.accent,
                route_color: self.settings.accent,
                variant: variant_of(&self.settings.map_source, &t),
                mirrors: self.settings.mirrors,
                nearby: self.settings.nearby,
                ai_traffic: self.cfg.show_ai_traffic,
                speedcams: self.cfg.show_speedcams,
                atlas: None,
            };
            self.scene.as_mut().and_then(|sc| sc.render(&input, w, draw::SCENE_H)).map(|(px, out)| (px, out, w, view != crate::scene3d::View::Drive))
        } else {
            None
        };

        let key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            format!("{d:?}{:?}{:?}{spot:?}{lane:?}", self.settings, self.nav).hash(&mut h);
            ((self.speed_s * 10.0) as i64, self.rpm_s as i64, (widget_in * 30.0) as i32).hash(&mut h);
            message.map(|(a, k)| (a, (k * 30.0) as i32)).hash(&mut h);
            light.as_ref().map(|l| format!("{l:?}")).hash(&mut h);
            if let Some(m) = &self.media {
                (&m.title, &m.artist, &m.source, m.playing, m.progress_ms / 1000, m.duration_ms, m.cover.is_some()).hash(&mut h);
            }
            h.finish()
        };
        if key == self.last_key && !force && scene_out.is_none() {
            return None;
        }
        self.last_key = key;
        let frame = Frame {
            d: &d,
            s: &self.settings,
            media: self.media.as_ref(),
            nav: &self.nav,
            has_nav,
            light: light.as_ref(),
            spot,
            lane,
            speed_s: self.speed_s,
            rpm_s: self.rpm_s,
            widget_in,
            message,
            scene: scene_out.as_ref().map(|(px, out, w, map)| draw::SceneLayer { bgra: px, w: *w, h: draw::SCENE_H, out, map: *map }),
        };
        let gfx = &self.gfx;
        self.surface.draw(gfx, 0, 0, W as i32, H as i32, 1.0, |c| draw::draw(c, &frame));
        Some(self.surface.pixel_slice())
    }
}

// ── Double-Buffer + Hintergrund-Thread ───────────────────────────────────────────────────────────────────────────

pub struct SharedFrame {
    pub id: u64,
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl Default for SharedFrame {
    fn default() -> Self {
        Self { id: 0, width: TACHO_WIDTH, height: TACHO_HEIGHT, bgra: Vec::new() }
    }
}

pub static READY_FRAME: Mutex<SharedFrame> = Mutex::new(SharedFrame {
    id: 0,
    width: TACHO_WIDTH,
    height: TACHO_HEIGHT,
    bgra: Vec::new(),
});

static RENDER_RUNNING: AtomicBool = AtomicBool::new(false);
static RENDER_THREAD: Mutex<Option<std::thread::JoinHandle<()>>> = Mutex::new(None);
static DASH_PRESENT: AtomicBool = AtomicBool::new(false);

pub fn set_dash_present(present: bool) {
    DASH_PRESENT.store(present, Ordering::Relaxed);
}

pub fn start_render_thread() {
    if RENDER_RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let handle = std::thread::Builder::new()
        .name("cluster-render".into())
        .spawn(|| {
            let mut tacho = match NativeTacho::new() {
                Ok(t) => t,
                Err(e) => {
                    crate::log!("[Cluster] Direct2D-Renderer fehlgeschlagen: {e}");
                    RENDER_RUNNING.store(false, Ordering::SeqCst);
                    return;
                }
            };
            crate::log!("[Cluster] Renderer aktiv ({TACHO_WIDTH}x{TACHO_HEIGHT}, 100 % offline)");
            let mut next_id = 1u64;
            let mut last_cfg_ver = 0u64;
            let mut last_idle_check = Instant::now();
            let mut staging: Vec<u8> = vec![0u8; (TACHO_WIDTH * TACHO_HEIGHT * 4) as usize];

            while RENDER_RUNNING.load(Ordering::Relaxed) && !crate::is_quitting() {
                let cfg = config::get();
                let cv = config::version();
                let cfg_changed = cv != last_cfg_ver;
                if cfg_changed {
                    last_cfg_ver = cv;
                }
                if !cfg.enabled || !DASH_PRESENT.load(Ordering::Relaxed) {
                    if last_idle_check.elapsed() >= Duration::from_secs(30) {
                        last_idle_check = Instant::now();
                        crate::routing::check_idle_release();
                    }
                    std::thread::sleep(Duration::from_millis(80));
                    continue;
                }
                let paused = crate::telemetry::latest().and_then(|t| t.live).is_some_and(|l| l.paused);
                let interval = if paused { Duration::from_millis(200) } else { Duration::from_millis(50) };
                let tick_start = Instant::now();
                if let Some(px) = tacho.render(cfg_changed) {
                    if staging.len() != px.len() {
                        staging.resize(px.len(), 0);
                    }
                    staging.copy_from_slice(px);
                    let mut ready = READY_FRAME.lock();
                    std::mem::swap(&mut ready.bgra, &mut staging);
                    ready.width = TACHO_WIDTH;
                    ready.height = TACHO_HEIGHT;
                    ready.id = next_id;
                    next_id += 1;
                }
                if last_idle_check.elapsed() >= Duration::from_secs(30) {
                    last_idle_check = Instant::now();
                    crate::routing::check_idle_release();
                }
                if let Some(rem) = interval.checked_sub(tick_start.elapsed()) {
                    std::thread::sleep(rem);
                }
            }
            // Alles sauber abbauen vor Thread-Ende
            drop(tacho);
            crate::routing::clear();
            RENDER_RUNNING.store(false, Ordering::SeqCst);
        })
        .ok();
    *RENDER_THREAD.lock() = handle;
}

pub fn stop_render_thread() {
    RENDER_RUNNING.store(false, Ordering::SeqCst);
    if let Some(h) = RENDER_THREAD.lock().take() {
        let _ = h.join();
    }
}

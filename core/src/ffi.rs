//! C-ABI-Schnittstelle zwischen `Cluster.dll` (C++) und `cluster_core.lib` (Rust).

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int};
use std::path::PathBuf;

use crate::{config, routing, screen_mod, smtc, tacho, telemetry, truck_controls, LogCallback};

unsafe fn cstr_to_string(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    CStr::from_ptr(ptr).to_string_lossy().into_owned()
}

fn write_c_string(src: &str, dst: *mut c_char, dst_cap: usize) -> usize {
    if dst.is_null() || dst_cap == 0 {
        return 0;
    }
    let clean = src.replace('\0', "");
    let bytes = clean.as_bytes();
    let n = bytes.len().min(dst_cap - 1);
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst as *mut u8, n);
        *dst.add(n) = 0;
    }
    n
}

#[repr(C)]
pub struct ClusterBindings {
    pub display_vk: u32,
    pub display_joy: u32,
    pub zoom_vk: u32,
    pub zoom_joy: u32,
}

#[repr(C)]
pub struct ClusterStatus {
    pub enabled: u8,
    pub has_map_data: u8,
    pub graph_loaded: u8,
    pub smtc_active: u8,
    pub free_ram_mb: u64,
}

/// Flache C-Struktur für das ImGui-Einstellungsmenü (ohne JSON-Parser in C++).
///
/// Indizes:
/// - `design`: 0=gt, 1=zeiger, 2=werksuhr, 3=ziffer, 4=kombi, 5=fahrerhaus
/// - `active_widget`: 0=music, 1=map, 2=drive3d, 3=truck, 4=job, 5=clean
/// - `enabled_widgets_mask`: Bit 0=music, 1=map, 2=drive3d, 3=truck, 4=job, 5=clean
/// - `unit`: 0=auto, 1=kmh, 2=mph
/// - `map_source`: 0=auto, 1=standard, 2=promods, 3=truckline, 4=truckersmp
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ClusterSettingsC {
    pub enabled: u8,
    pub design: u8,
    pub active_widget: u8,
    pub enabled_widgets_mask: u8,
    pub unit: u8,
    pub map_source: u8,
    pub show_speed_limit: u8,
    pub show_rpm_warning: u8,
    pub show_blinkers: u8,
    pub show_cruise: u8,
    pub show_nearby: u8,
    pub show_ai_traffic: u8,
    pub show_speedcams: u8,
    pub show_mirrors: u8,
    pub map_3d_enabled: u8,
    pub nav_graph_enabled: u8,
    pub accent_r: u8,
    pub accent_g: u8,
    pub accent_b: u8,
    /// früher Füllbyte; 1 = Spurhaltewarnung an
    pub show_lane_assist: u8,
    pub brightness: f32,
    pub scale: f32,
    pub map_zoom: f32,
    pub custom_map_dir: [c_char; 512],
}

const DESIGNS: [&str; 6] = ["gt", "zeiger", "werksuhr", "ziffer", "kombi", "fahrerhaus"];
const WIDGETS: [&str; 6] = ["music", "map", "drive3d", "truck", "job", "clean"];
const UNITS: [&str; 3] = ["auto", "kmh", "mph"];
const MAP_SOURCES: [&str; 5] = ["auto", "standard", "promods", "truckline", "truckersmp"];

fn settings_to_c(s: &config::ClusterSettings) -> ClusterSettingsC {
    let design = DESIGNS.iter().position(|&d| d == s.design).unwrap_or(0) as u8;
    let active_widget = WIDGETS.iter().position(|&w| w == s.active_widget).unwrap_or(0) as u8;
    let mut mask = 0u8;
    for (i, &w) in WIDGETS.iter().enumerate() {
        if s.enabled_widgets.iter().any(|x| x == w) {
            mask |= 1u8 << i;
        }
    }
    if mask == 0 {
        mask = 0x3F;
    }
    let unit = UNITS.iter().position(|&u| u == s.unit).unwrap_or(0) as u8;
    let map_source = MAP_SOURCES.iter().position(|&m| m == s.map_source).unwrap_or(0) as u8;
    let c = crate::native_gfx::Color::hex(&s.accent_color).unwrap_or(crate::native_gfx::Color::rgb(0x38, 0xbd, 0xf8));
    let mut out = ClusterSettingsC {
        enabled: u8::from(s.enabled),
        design,
        active_widget,
        enabled_widgets_mask: mask,
        unit,
        map_source,
        show_speed_limit: u8::from(s.show_speed_limit),
        show_rpm_warning: u8::from(s.show_rpm_warning),
        show_blinkers: u8::from(s.show_blinkers),
        show_cruise: u8::from(s.show_cruise),
        show_nearby: u8::from(s.show_nearby),
        show_ai_traffic: u8::from(s.show_ai_traffic),
        show_speedcams: u8::from(s.show_speedcams),
        show_mirrors: u8::from(s.show_mirrors),
        map_3d_enabled: u8::from(s.map_3d_enabled),
        nav_graph_enabled: u8::from(s.nav_graph_enabled),
        accent_r: (c.r.clamp(0.0, 1.0) * 255.0).round() as u8,
        accent_g: (c.g.clamp(0.0, 1.0) * 255.0).round() as u8,
        accent_b: (c.b.clamp(0.0, 1.0) * 255.0).round() as u8,
        show_lane_assist: u8::from(s.show_lane_assist),
        brightness: s.brightness,
        scale: s.scale,
        map_zoom: s.map_zoom,
        custom_map_dir: [0; 512],
    };
    write_c_string(&s.custom_map_dir, out.custom_map_dir.as_mut_ptr(), out.custom_map_dir.len());
    out
}

unsafe fn settings_from_c(c: &ClusterSettingsC) -> config::ClusterSettings {
    let mut enabled_widgets = Vec::new();
    for (i, &w) in WIDGETS.iter().enumerate() {
        if (c.enabled_widgets_mask & (1u8 << i)) != 0 {
            enabled_widgets.push(w.to_string());
        }
    }
    if enabled_widgets.is_empty() {
        enabled_widgets = WIDGETS.iter().map(|s| (*s).to_string()).collect();
    }
    let mut active_widget = WIDGETS
        .get(c.active_widget as usize)
        .copied()
        .unwrap_or("music")
        .to_string();
    if !enabled_widgets.iter().any(|w| w == &active_widget) {
        active_widget = enabled_widgets[0].clone();
    }
    let custom_dir = cstr_to_string(c.custom_map_dir.as_ptr());
    let mut s = config::ClusterSettings {
        enabled: c.enabled != 0,
        design: DESIGNS.get(c.design as usize).copied().unwrap_or("gt").into(),
        accent_color: format!("#{:02x}{:02x}{:02x}", c.accent_r, c.accent_g, c.accent_b),
        active_widget,
        enabled_widgets,
        unit: UNITS.get(c.unit as usize).copied().unwrap_or("auto").into(),
        show_speed_limit: c.show_speed_limit != 0,
        show_rpm_warning: c.show_rpm_warning != 0,
        show_blinkers: c.show_blinkers != 0,
        show_cruise: c.show_cruise != 0,
        show_lane_assist: c.show_lane_assist != 0,
        brightness: c.brightness,
        scale: c.scale,
        map_zoom: c.map_zoom,
        map_source: MAP_SOURCES.get(c.map_source as usize).copied().unwrap_or("auto").into(),
        show_nearby: c.show_nearby != 0,
        show_ai_traffic: c.show_ai_traffic != 0,
        show_speedcams: c.show_speedcams != 0,
        show_mirrors: c.show_mirrors != 0,
        map_3d_enabled: c.map_3d_enabled != 0,
        nav_graph_enabled: c.nav_graph_enabled != 0,
        custom_map_dir: custom_dir,
    };
    s.sanitize();
    s
}

/// Initialisiert Pfade, Logger, Einstellungen, Kartendaten-Suche, SMTC und Render-Thread.
#[no_mangle]
pub unsafe extern "C" fn cluster_core_init(
    documents_dir: *const c_char,
    game_name: *const c_char,
    plugin_dir: *const c_char,
    log_cb: Option<LogCallback>,
) -> c_int {
    crate::set_quitting(false);
    crate::set_log_callback(log_cb);
    let docs = PathBuf::from(cstr_to_string(documents_dir));
    let game = cstr_to_string(game_name);
    let pdir = {
        let s = cstr_to_string(plugin_dir);
        (!s.is_empty()).then(|| PathBuf::from(s))
    };
    crate::set_paths(docs, game, pdir);
    let cfg = config::load();
    let custom = (!cfg.custom_map_dir.trim().is_empty()).then_some(cfg.custom_map_dir.as_str());
    routing::init(custom);
    smtc::start();
    tacho::start_render_thread();
    1
}

/// Stoppt Render-Thread, SMTC und gibt Kartendaten frei.
#[no_mangle]
pub extern "C" fn cluster_core_shutdown() {
    crate::set_quitting(true);
    tacho::stop_render_thread();
    smtc::stop();
    routing::clear();
    telemetry::reset();
    crate::set_log_callback(None);
}

/// Baut `Dokumente\<Spiel>\Cluster\cluster.scs` aus den Spielarchiven (falls fehlend/veraltet oder `force != 0`).
/// Gibt 1 bei Erfolg zurück, 0 bei Fehler; `msg_out` erhält eine Statusmeldung.
#[no_mangle]
pub unsafe extern "C" fn cluster_core_ensure_mod(
    game_dir: *const c_char,
    force: c_int,
    msg_out: *mut c_char,
    msg_cap: usize,
) -> c_int {
    let gdir = PathBuf::from(cstr_to_string(game_dir));
    match screen_mod::ensure_dash_mod(&gdir, force != 0) {
        Ok(msg) => {
            write_c_string(&msg, msg_out, msg_cap);
            1
        }
        Err(err) => {
            write_c_string(&err, msg_out, msg_cap);
            0
        }
    }
}

/// Übergibt aktuelle Roh-Telemetrie, Route, Verkehr und Ampeln aus dem Plugin-Speicher.
#[no_mangle]
pub unsafe extern "C" fn cluster_core_push_telemetry(
    scs_ptr: *const u8,
    scs_len: usize,
    route_ptr: *const u8,
    route_len: usize,
    traffic_ptr: *const u8,
    traffic_len: usize,
    sem_ptr: *const u8,
    sem_len: usize,
    is_tmp: u8,
    is_tlmp: u8,
    is_promods: u8,
) {
    if scs_ptr.is_null() || scs_len < 64 {
        return;
    }
    let scs = std::slice::from_raw_parts(scs_ptr, scs_len);
    let route = (!route_ptr.is_null() && route_len >= 68).then(|| std::slice::from_raw_parts(route_ptr, route_len));
    let traffic = (!traffic_ptr.is_null() && traffic_len >= 64).then(|| std::slice::from_raw_parts(traffic_ptr, traffic_len));
    let sem = (!sem_ptr.is_null() && sem_len >= 48).then(|| std::slice::from_raw_parts(sem_ptr, sem_len));
    telemetry::push_raw(scs, route, traffic, sem, is_tmp != 0, is_tlmp != 0, is_promods != 0);
}

#[no_mangle]
pub extern "C" fn cluster_core_set_dash_present(present: u8) {
    tacho::set_dash_present(present != 0);
}

/// Gibt 1 zurück, wenn ein neueres Bild vorliegt und kopiert es in `dst_bgra` (oder sperrt nicht, falls Renderer gerade tauscht).
/// Mit `dst_bgra` direkt in den Staging-Puffer des Render-Threads oder über Callback-Upload:
#[no_mangle]
pub unsafe extern "C" fn cluster_core_take_frame(
    last_id: *mut u64,
    dst_bgra: *mut u8,
    dst_cap: usize,
    width_out: *mut u32,
    height_out: *mut u32,
) -> c_int {
    if last_id.is_null() || dst_bgra.is_null() {
        return 0;
    }
    let Some(guard) = tacho::READY_FRAME.try_lock() else {
        return 0;
    };
    if guard.id == 0 || guard.id == *last_id || guard.bgra.is_empty() || guard.bgra.len() > dst_cap {
        return 0;
    }
    std::ptr::copy_nonoverlapping(guard.bgra.as_ptr(), dst_bgra, guard.bgra.len());
    *last_id = guard.id;
    if !width_out.is_null() {
        *width_out = guard.width;
    }
    if !height_out.is_null() {
        *height_out = guard.height;
    }
    1
}

#[no_mangle]
pub extern "C" fn cluster_core_is_enabled() -> u8 {
    u8::from(config::get().enabled)
}

#[no_mangle]
pub extern "C" fn cluster_core_cycle_widget() {
    let _ = config::cycle_widget();
}

/// Trip-Kilometer auf 0 stellen (Knopf im Menü)
#[no_mangle]
pub extern "C" fn cluster_core_reset_trip() {
    crate::tacho::request_trip_reset();
}

#[no_mangle]
pub extern "C" fn cluster_core_cycle_zoom() {
    let _ = config::cycle_zoom();
}

#[no_mangle]
pub unsafe extern "C" fn cluster_core_get_bindings(out: *mut ClusterBindings) {
    if out.is_null() {
        return;
    }
    let b = truck_controls::dash_bindings();
    *out = ClusterBindings {
        display_vk: b.display_vk,
        display_joy: b.display_joy,
        zoom_vk: b.zoom_vk,
        zoom_joy: b.zoom_joy,
    };
}

#[no_mangle]
pub unsafe extern "C" fn cluster_core_get_settings(out: *mut ClusterSettingsC) {
    if out.is_null() {
        return;
    }
    let s = config::get();
    *out = settings_to_c(&s);
}

#[no_mangle]
pub unsafe extern "C" fn cluster_core_set_settings(inp: *const ClusterSettingsC) {
    if inp.is_null() {
        return;
    }
    let s = settings_from_c(&*inp);
    config::set_and_save(s);
}

#[no_mangle]
pub unsafe extern "C" fn cluster_core_get_settings_json(dst: *mut c_char, dst_cap: usize) -> usize {
    let s = config::get();
    let json = serde_json::to_string(&s).unwrap_or_else(|_| "{}".into());
    write_c_string(&json, dst, dst_cap)
}

#[no_mangle]
pub unsafe extern "C" fn cluster_core_set_settings_json(json: *const c_char) -> c_int {
    let text = cstr_to_string(json);
    match serde_json::from_str::<config::ClusterSettings>(&text) {
        Ok(s) => {
            config::set_and_save(s);
            1
        }
        Err(_) => 0,
    }
}

#[no_mangle]
pub unsafe extern "C" fn cluster_core_get_status(
    out: *mut ClusterStatus,
    map_dir_out: *mut c_char,
    map_dir_cap: usize,
    media_out: *mut c_char,
    media_cap: usize,
) {
    let cfg = config::get();
    let mdir = routing::map_dir();
    let media = smtc::latest();
    if !out.is_null() {
        *out = ClusterStatus {
            enabled: u8::from(cfg.enabled),
            has_map_data: u8::from(mdir.is_some()),
            graph_loaded: u8::from(routing::is_loaded()),
            smtc_active: u8::from(media.is_some()),
            free_ram_mb: crate::free_ram_mb(),
        };
    }
    let mstr = mdir.map(|p| p.display().to_string()).unwrap_or_default();
    write_c_string(&mstr, map_dir_out, map_dir_cap);
    let media_str = media
        .map(|m| if m.artist.is_empty() { m.title } else { format!("{} — {}", m.artist, m.title) })
        .unwrap_or_default();
    write_c_string(&media_str, media_out, media_cap);
}

#[no_mangle]
pub extern "C" fn cluster_core_unload_map_graph() {
    routing::clear();
}

#[no_mangle]
pub unsafe extern "C" fn cluster_core_free_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        let _ = CString::from_raw(ptr);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_json_roundtrip_and_render_offline() {
        let mut s = config::ClusterSettings::default();
        s.design = "zeiger".into();
        s.scale = 1.15;
        let json = serde_json::to_string(&s).unwrap();
        let parsed: config::ClusterSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.design, "zeiger");
        assert!((parsed.scale - 1.15).abs() < 1e-5);

        let c_struct = settings_to_c(&parsed);
        assert_eq!(c_struct.design, 1);
        let back = unsafe { settings_from_c(&c_struct) };
        assert_eq!(back.design, "zeiger");
        assert_eq!(back.accent_color, parsed.accent_color);

        let mut tacho = tacho::NativeTacho::new().expect("Direct2D offscreen tacho");
        let px = tacho.render(true).expect("first rendered frame");
        assert_eq!(px.len(), (tacho::TACHO_WIDTH * tacho::TACHO_HEIGHT * 4) as usize);
        // Check opaque background pixel
        assert_eq!(px[3], 255);
    }
}

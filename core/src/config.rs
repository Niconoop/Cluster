//! Persistente Cluster-Einstellungen (`Dokumente\<Spiel>\Cluster\settings.json`).

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ClusterSettings {
    pub enabled: bool,
    pub design: String,
    pub accent_color: String,
    pub active_widget: String,
    pub enabled_widgets: Vec<String>,
    pub unit: String,
    pub show_speed_limit: bool,
    pub show_rpm_warning: bool,
    pub show_blinkers: bool,
    pub show_cruise: bool,
    /// Spurhaltewarnung: Markierung ohne Blinker überfahren
    pub show_lane_assist: bool,
    pub brightness: f32,
    pub scale: f32,
    pub map_zoom: f32,
    pub map_source: String,
    pub show_nearby: bool,
    pub show_ai_traffic: bool,
    pub show_speedcams: bool,
    pub show_mirrors: bool,
    pub map_3d_enabled: bool,
    pub nav_graph_enabled: bool,
    pub custom_map_dir: String,
}

impl Default for ClusterSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            design: "gt".into(),
            accent_color: "#38bdf8".into(),
            active_widget: "music".into(),
            enabled_widgets: vec![
                "music".into(),
                "map".into(),
                "drive3d".into(),
                "truck".into(),
                "job".into(),
                "clean".into(),
            ],
            unit: "auto".into(),
            show_speed_limit: true,
            show_rpm_warning: true,
            show_blinkers: true,
            show_cruise: true,
            show_lane_assist: true,
            brightness: 100.0,
            scale: 1.0,
            map_zoom: 14.5,
            map_source: "auto".into(),
            show_nearby: true,
            show_ai_traffic: false,
            show_speedcams: true,
            show_mirrors: true,
            map_3d_enabled: true,
            nav_graph_enabled: true,
            custom_map_dir: String::new(),
        }
    }
}

impl ClusterSettings {
    pub fn sanitize(&mut self) {
        if !matches!(self.design.as_str(), "gt" | "zeiger" | "werksuhr" | "ziffer" | "kombi" | "fahrerhaus") {
            self.design = "gt".into();
        }
        let valid = ["music", "map", "drive3d", "truck", "job", "clean"];
        self.enabled_widgets.retain(|w| valid.contains(&w.as_str()));
        if self.enabled_widgets.is_empty() {
            self.enabled_widgets = valid.iter().map(|s| (*s).to_string()).collect();
        }
        if !valid.contains(&self.active_widget.as_str()) {
            self.active_widget = self.enabled_widgets[0].clone();
        }
        if !matches!(self.unit.as_str(), "auto" | "kmh" | "mph") {
            self.unit = "auto".into();
        }
        if !matches!(self.map_source.as_str(), "auto" | "standard" | "promods" | "truckline" | "truckersmp") {
            self.map_source = "auto".into();
        }
        self.brightness = self.brightness.clamp(40.0, 100.0);
        self.scale = self.scale.clamp(0.7, 1.4);
        self.map_zoom = self.map_zoom.clamp(8.0, 18.0);
    }
}

static SETTINGS: Mutex<Option<ClusterSettings>> = Mutex::new(None);
static VERSION: AtomicU64 = AtomicU64::new(1);

fn settings_path() -> PathBuf {
    crate::cluster_data_dir().join("settings.json")
}

pub fn load() -> ClusterSettings {
    let path = settings_path();
    let mut s = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<ClusterSettings>(&t).ok())
        .unwrap_or_default();
    s.sanitize();
    *SETTINGS.lock() = Some(s.clone());
    VERSION.fetch_add(1, Ordering::SeqCst);
    s
}

pub fn get() -> ClusterSettings {
    let mut g = SETTINGS.lock();
    if let Some(s) = g.as_ref() {
        return s.clone();
    }
    let s = ClusterSettings::default();
    *g = Some(s.clone());
    s
}

pub fn version() -> u64 {
    VERSION.load(Ordering::Relaxed)
}

pub fn set_and_save(mut s: ClusterSettings) {
    s.sanitize();
    let prev_map_dir = SETTINGS.lock().as_ref().map(|p| p.custom_map_dir.clone()).unwrap_or_default();
    let dir_changed = prev_map_dir != s.custom_map_dir;
    *SETTINGS.lock() = Some(s.clone());
    VERSION.fetch_add(1, Ordering::SeqCst);
    let path = settings_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(&s) {
        let _ = std::fs::write(&path, json);
    }
    if dir_changed {
        let custom = (!s.custom_map_dir.trim().is_empty()).then_some(s.custom_map_dir.as_str());
        crate::routing::init(custom);
    }
}

pub fn cycle_widget() -> String {
    let mut s = get();
    let enabled = if s.enabled_widgets.is_empty() {
        vec!["music".into(), "map".into(), "drive3d".into(), "truck".into(), "job".into(), "clean".into()]
    } else {
        s.enabled_widgets.clone()
    };
    let next_idx = enabled
        .iter()
        .position(|w| w == &s.active_widget)
        .map(|i| (i + 1) % enabled.len())
        .unwrap_or(0);
    let next = enabled[next_idx].clone();
    s.active_widget = next.clone();
    set_and_save(s);
    crate::log!("[Cluster] Mitte umgeschaltet auf: {next}");
    next
}

const ZOOM_LEVELS: [f32; 4] = [11.5, 13.0, 14.5, 16.0];

pub fn cycle_zoom() -> f32 {
    let mut s = get();
    let idx = ZOOM_LEVELS
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| ((*a - s.map_zoom).abs()).partial_cmp(&((*b - s.map_zoom).abs())).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(i, _)| i)
        .unwrap_or(2);
    let next = ZOOM_LEVELS[(idx + 1) % ZOOM_LEVELS.len()];
    s.map_zoom = next;
    set_and_save(s);
    crate::log!("[Cluster] Karten-Zoom umgeschaltet auf: {next}");
    next
}

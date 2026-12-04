//! Cluster — eigenständiger, 100 % offline laufender Tacho-Kern für ETS2 & ATS.
//! Keine Server-Verbindung, keine WebView, keine .exe: kompiliert als `cluster_core.lib`
//! und wird direkt in `Cluster.dll` gelinkt.

pub mod config;
pub mod ffi;
pub mod hashfs;
pub mod logic;
pub mod native_gfx;
pub mod pmtiles;
pub mod routing;
pub mod scene3d;
pub mod screen_mod;
pub mod smtc;
pub mod tacho;
pub mod telemetry;
pub mod truck_controls;

use parking_lot::Mutex;
use std::ffi::CString;
use std::os::raw::{c_char, c_int};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

pub type LogCallback = extern "C" fn(level: c_int, msg: *const c_char);

static LOG_CB: Mutex<Option<LogCallback>> = Mutex::new(None);
static QUITTING: AtomicBool = AtomicBool::new(false);
static DOCS_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);
static GAME_NAME: Mutex<String> = Mutex::new(String::new());
static PLUGIN_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn set_log_callback(cb: Option<LogCallback>) {
    *LOG_CB.lock() = cb;
}

pub fn emit_log(level: i32, msg: &str) {
    let cb = *LOG_CB.lock();
    if let Some(f) = cb {
        if let Ok(c) = CString::new(msg.replace('\0', " ")) {
            f(level as c_int, c.as_ptr());
        }
    } else {
        #[cfg(test)]
        eprintln!("[Cluster] {msg}");
    }
}

#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => {{
        $crate::emit_log(0, &format!($($arg)*));
    }};
}

pub fn set_quitting(q: bool) {
    QUITTING.store(q, Ordering::SeqCst);
}

pub fn is_quitting() -> bool {
    QUITTING.load(Ordering::Relaxed)
}

pub fn set_paths(documents_dir: PathBuf, game_name: String, plugin_dir: Option<PathBuf>) {
    *DOCS_DIR.lock() = Some(documents_dir);
    *GAME_NAME.lock() = game_name;
    *PLUGIN_DIR.lock() = plugin_dir;
}

pub fn documents_dir() -> PathBuf {
    if let Some(d) = DOCS_DIR.lock().clone() {
        return d;
    }
    if let Ok(p) = std::env::var("USERPROFILE") {
        return PathBuf::from(p).join("Documents");
    }
    PathBuf::from(".")
}

pub fn game_name() -> String {
    let g = GAME_NAME.lock().clone();
    if g.is_empty() { "Euro Truck Simulator 2".to_string() } else { g }
}

pub fn plugin_dir() -> Option<PathBuf> {
    PLUGIN_DIR.lock().clone()
}

/// Datenordner für Cluster-Mod & Einstellungen: `Dokumente\<Spiel>\Cluster`
pub fn cluster_data_dir() -> PathBuf {
    documents_dir().join(game_name()).join("Cluster")
}

/// Prüft verfügbaren physischen RAM in MB (für automatischen RAM-Schutz im Spielprozess)
pub fn free_ram_mb() -> u64 {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    unsafe {
        let mut ms = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        if GlobalMemoryStatusEx(&mut ms).is_ok() {
            ms.ullAvailPhys >> 20
        } else {
            8192
        }
    }
}

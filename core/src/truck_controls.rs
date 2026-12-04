//! Liest die Tasten- und Lenkrad-Belegungen für `mix display` und `mix dashmapzoom`
//! aus der neuesten `controls.sii` des Spielers.

use parking_lot::Mutex;
use regex::Regex;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::{Duration, Instant, SystemTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DashBindings {
    pub display_vk: u32,
    pub display_joy: u32,
    pub zoom_vk: u32,
    pub zoom_joy: u32,
}

impl Default for DashBindings {
    fn default() -> Self {
        Self { display_vk: 0x49, display_joy: 0, zoom_vk: 0, zoom_joy: 0 }
    }
}

fn scs_key_to_vk(key: &str) -> Option<u32> {
    let vk = match key {
        k if k.len() == 1 && k.chars().all(|c| c.is_ascii_alphanumeric()) => {
            k.to_ascii_uppercase().as_bytes()[0] as u32
        }
        "space" => 0x20,
        "pgup" | "pageup" => 0x21,
        "pgdn" | "pagedown" => 0x22,
        "end" => 0x23,
        "home" => 0x24,
        "left" => 0x25,
        "up" => 0x26,
        "right" => 0x27,
        "down" => 0x28,
        "ins" | "insert" => 0x2D,
        "del" | "delete" => 0x2E,
        "tab" => 0x09,
        "enter" | "return" => 0x0D,
        k if k.len() == 4 && k.starts_with("num") && k.as_bytes()[3].is_ascii_digit() => {
            0x60 + (k.as_bytes()[3] - b'0') as u32
        }
        _ => return None,
    };
    Some(vk)
}

static RE_DISPLAY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)mix\s+display\s+`([^`]+)`").unwrap());
static RE_ZOOM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)mix\s+dashmapzoom\s+`([^`]+)`").unwrap());
static RE_KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)keyboard\.([a-z0-9_]+)").unwrap());
static RE_JOY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(?:joy|joy\d*|ui_joy)\.b(\d+)").unwrap());

pub fn parse_dash_bindings(content: &str) -> DashBindings {
    let parse_one = |re: &Regex, default_vk: u32| -> (u32, u32) {
        let Some(cap) = re.captures(content) else {
            return (default_vk, 0);
        };
        let raw = &cap[1];
        let vk = RE_KEY
            .captures(raw)
            .and_then(|c| scs_key_to_vk(&c[1].to_lowercase()))
            .unwrap_or(0);
        let joy = RE_JOY
            .captures(raw)
            .and_then(|c| c[1].parse::<u32>().ok())
            .unwrap_or(0);
        (vk, joy)
    };
    let (display_vk, display_joy) = parse_one(&RE_DISPLAY, 0x49);
    let (zoom_vk, zoom_joy) = parse_one(&RE_ZOOM, 0);
    DashBindings { display_vk, display_joy, zoom_vk, zoom_joy }
}

struct Cache {
    newest: Option<(PathBuf, SystemTime)>,
    scanned: Option<Instant>,
    key: String,
    bindings: DashBindings,
}

static CACHE: Mutex<Cache> = Mutex::new(Cache {
    newest: None,
    scanned: None,
    key: String::new(),
    bindings: DashBindings { display_vk: 0x49, display_joy: 0, zoom_vk: 0, zoom_joy: 0 },
});

fn newest_controls(c: &mut Cache) -> Option<(PathBuf, SystemTime)> {
    if let (Some(t), Some((file, _))) = (c.scanned, &c.newest) {
        if t.elapsed() < Duration::from_secs(15) {
            if let Ok(m) = std::fs::metadata(file).and_then(|m| m.modified()) {
                c.newest = Some((file.clone(), m));
                return c.newest.clone();
            }
        }
    }
    c.scanned = Some(Instant::now());
    let docs = crate::documents_dir();
    let game = crate::game_name();
    let mut bases = vec![docs.join(&game)];
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let p = PathBuf::from(profile);
        bases.push(p.join("Documents").join(&game));
        bases.push(p.join("OneDrive").join("Dokumente").join(&game));
        bases.push(p.join("OneDrive").join("Documents").join(&game));
    }
    let mut newest: Option<(PathBuf, SystemTime)> = None;
    for base in bases {
        for sub in ["steam_profiles", "profiles"] {
            let Ok(rd) = std::fs::read_dir(base.join(sub)) else { continue };
            for e in rd.filter_map(Result::ok) {
                let f = e.path().join("controls.sii");
                if let Ok(m) = std::fs::metadata(&f).and_then(|m| m.modified()) {
                    if newest.as_ref().is_none_or(|(_, t)| m > *t) {
                        newest = Some((f, m));
                    }
                }
            }
        }
    }
    c.newest = newest.clone();
    newest
}

pub fn dash_bindings() -> DashBindings {
    let mut c = CACHE.lock();
    let newest = newest_controls(&mut c);
    let key = newest.as_ref().map_or("default".to_string(), |(f, t)| format!("{}:{t:?}", f.display()));
    if c.key == key {
        return c.bindings;
    }
    let b = match &newest {
        Some((file, _)) => match std::fs::read(file) {
            Ok(bytes) => parse_dash_bindings(&String::from_utf8_lossy(&bytes)),
            Err(_) => DashBindings::default(),
        },
        None => DashBindings::default(),
    };
    c.key = key;
    c.bindings = b;
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_display_and_zoom_bindings() {
        let sii = r#"
 config_lines[441]: "mix display `keyboard.i?0 || short_press(joy.b10?0) | semantical.display?0`"
 config_lines[443]: "mix dashmapzoom `unbound?0 || short_press(joy.b25?0) | semantical.dashmapzoom?0`"
"#;
        let b = parse_dash_bindings(sii);
        assert_eq!(b.display_vk, 0x49);
        assert_eq!(b.display_joy, 10);
        assert_eq!(b.zoom_vk, 0);
        assert_eq!(b.zoom_joy, 25);
    }
}

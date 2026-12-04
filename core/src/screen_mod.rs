//! Erzeugt die Dashboard-Mod (`cluster.scs`) automatisch aus den Spieldateien des Nutzers.
//! Patcht ausschließlich die digitalen Kombiinstrumente (`ui/dashboard/*.sii`, Gruppe 950)
//! mit einer durchsichtigen 1280×760-Textur – der GPS-Bildschirm des Spiels bleibt komplett unberührt.
//!
//! Basiert auf dem `.scs`-Mod-Builder-Ansatz von WestPlay (`game_mod.rs`, GPL-3.0-or-later, <= v2.4.1),
//! angepasst auf reine Kombiinstrumente für Cluster von Niconoop (2026).

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::hashfs;
use crate::log;

pub const SCREEN_WIDTH: u32 = 1280;
pub const DASH_FRAME_HEIGHT: f64 = 480.0;
pub const DASH_TEXTURE_HEIGHT: u32 = 760;
const SCREEN_DIR: &str = "material/ui/cluster";
const SCREEN_LAYER: u32 = 100;
const DASH_GROUP: &str = "950";
const DASH_ELEMENT: &str = "_nameless.cluster.tacho";
const DASH_TEXTURE: &str = "tacho_wide";
const MOD_FORMAT: u32 = 2;

pub const DASH_SCRIPTS: &[&str] = &[
    "ui/dashboard/daf_2021.sii",
    "ui/dashboard/daf_2021_mph.sii",
    "ui/dashboard/daf_xd.sii",
    "ui/dashboard/daf_xd_mph.sii",
    "ui/dashboard/daf_xf_electric.sii",
    "ui/dashboard/daf_xf_electric_uk.sii",
    "ui/dashboard/iveco_sway_ic10.sii",
    "ui/dashboard/iveco_sway_ic10_mph.sii",
    "ui/dashboard/man_tgx_2020.sii",
    "ui/dashboard/man_tgx_2020_mph.sii",
    "ui/dashboard/renault_t_2024.sii",
    "ui/dashboard/renault_t_2024_uk.sii",
    "ui/dashboard/renault_etech_t.sii",
    "ui/dashboard/scania_2025.sii",
    "ui/dashboard/scania_s_2024e.sii",
    "ui/dashboard/volvo_fh_2021.sii",
    "ui/dashboard/volvo_fh_2021_mph.sii",
    "ui/dashboard/volvo_fh_2024.sii",
    "ui/dashboard/volvo_fh_2024_mph.sii",
];

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

struct Block {
    kind: String,
    name: String,
    start: usize,
    end: usize,
}

static RE_UI_KIND: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^ui::[A-Za-z0-9_]+$").unwrap());

fn block_header(line: &str) -> Option<(String, String)> {
    let t = line.trim_end();
    let rest = t.strip_suffix('{')?.trim_end();
    let at = rest.find(" : ")?;
    let (kind, name) = (&rest[..at], &rest[at + 3..]);
    if !RE_UI_KIND.is_match(kind) || name.is_empty() || name.chars().any(char::is_whitespace) {
        return None;
    }
    Some((kind.to_string(), name.to_string()))
}

fn blocks(lines: &[&str]) -> Vec<Block> {
    let mut out = Vec::new();
    let mut current: Option<(String, String, usize)> = None;
    for (i, line) in lines.iter().enumerate() {
        match &current {
            None => {
                if let Some((k, n)) = block_header(line) {
                    current = Some((k, n, i));
                }
            }
            Some(_) if line.trim() == "}" => {
                let (kind, name, start) = current.take().unwrap();
                out.push(Block { kind, name, start, end: i });
            }
            _ => {}
        }
    }
    out
}

fn field<'a>(lines: &[&'a str], b: &Block, name: &str) -> Option<&'a str> {
    for line in &lines[b.start + 1..b.end] {
        let t = line.trim();
        let (key, value) = match t.find(':') {
            Some(at) => (&t[..at], t[at + 1..].trim()),
            None => (t, ""),
        };
        if key == name {
            return Some(value);
        }
    }
    None
}

fn parse_float(s: &str) -> Option<f64> {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[+-]?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?").unwrap());
    RE.find(s.trim_start()).and_then(|m| m.as_str().parse().ok())
}
fn parse_int(s: &str) -> Option<i64> {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[+-]?\d+").unwrap());
    RE.find(s.trim_start()).and_then(|m| m.as_str().parse().ok())
}
fn js_round(x: f64) -> i64 {
    (x + 0.5).floor() as i64
}

pub fn patch_dash_script(text: &str) -> Result<String, String> {
    if text.contains(DASH_ELEMENT) {
        return Err("hat das Element schon".into());
    }
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let lines: Vec<&str> = text.split(newline).collect();
    let all = blocks(&lines);
    let group = all
        .iter()
        .find(|b| b.kind == "ui::group" && field(&lines, b, "id") == Some(DASH_GROUP))
        .ok_or_else(|| format!("keine Gruppe mit id {DASH_GROUP}"))?;
    let count = parse_int(field(&lines, group, "my_children").unwrap_or("0")).ok_or("my_children ist keine Zahl")?;
    let coord = |name: &str| {
        parse_float(field(&lines, group, name).unwrap_or("")).ok_or_else(|| format!("kein {name}"))
    };
    let (l, r, t, b) = (coord("coords_l")?, coord("coords_r")?, coord("coords_t")?, coord("coords_b")?);
    let top = t;
    let bottom = top - ((top - b) * DASH_TEXTURE_HEIGHT as f64) / DASH_FRAME_HEIGHT;
    let left = js_round(l);
    let right = js_round(r);

    let mut body: Vec<String> = Vec::new();
    for line in &lines[group.start + 1..group.end] {
        let trimmed = line.trim();
        body.push(if trimmed.starts_with("my_children:") { format!(" my_children: {}", count + 1) } else { line.to_string() });
        let after = if count == 0 {
            trimmed.starts_with("my_children:")
        } else {
            trimmed.starts_with(&format!("my_children[{}]:", count - 1))
        };
        if after {
            body.push(format!(" my_children[{count}]: {DASH_ELEMENT}"));
        }
    }
    let screen = [
        String::new(),
        format!("ui::text : {DASH_ELEMENT} {{"),
        format!(" text: \"<img src=/{SCREEN_DIR}/{DASH_TEXTURE}.mat xscale=stretch yscale=stretch>\""),
        format!(" coords_l: {left}"),
        format!(" coords_r: {right}"),
        format!(" coords_t: {}", js_round(top)),
        format!(" coords_b: {}", js_round(bottom)),
        " area_l: 1".into(),
        " area_r: 0".into(),
        " area_t: 0".into(),
        " area_b: 1".into(),
        " id: 0".into(),
        format!(" layer: {SCREEN_LAYER}"),
        " tab: -1".into(),
        " pointer: -1".into(),
        format!(" my_parent: {}", group.name),
        "}".into(),
    ];
    let last_end = all.last().map(|b| b.end).unwrap_or(0);
    let mut patched: Vec<String> = Vec::new();
    patched.extend(lines[..=group.start].iter().map(|s| s.to_string()));
    patched.extend(body);
    patched.extend(lines[group.end..=last_end].iter().map(|s| s.to_string()));
    patched.extend(screen);
    patched.extend(lines[last_end + 1..].iter().map(|s| s.to_string()));
    Ok(patched.join(newline))
}

fn material(texture: &str) -> String {
    format!(
        "effect : \"ui.rfx\" {{\n\ttexture : \"texture\" {{\n\t\tsource : \"{texture}.tobj\"\n\t\tu_address : clamp\n\t\tv_address : clamp\n\t\tmip_filter : none\n\t}}\n}}\n"
    )
}

fn tobj(dds_path: &str) -> Vec<u8> {
    let mut out = vec![
        0x01, 0x0a, 0xb1, 0x70, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x01, 0, 0, 0, 0x02, 0, 0x01, 0x01, 0x02,
        0, 0x02, 0x02, 0, 0, 0, 0, 0, 0x01, 0, 0,
    ];
    out.extend_from_slice(&(dds_path.len() as u32).to_le_bytes());
    out.extend_from_slice(&[0u8; 4]);
    out.extend_from_slice(dds_path.as_bytes());
    out
}

fn transparent_dds(width: u32, height: u32) -> Vec<u8> {
    let mut h = vec![0u8; 148];
    h[0..4].copy_from_slice(b"DDS ");
    for (at, v) in [(4, 124u32), (8, 0x1007), (12, height), (16, width), (76, 32), (80, 0x4), (108, 0x1000)] {
        h[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    h[84..88].copy_from_slice(b"DX10");
    for (at, v) in [(128, 91u32), (132, 3), (136, 0), (140, 1), (144, 0)] {
        h[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    h.resize(148 + (width * height * 4) as usize, 0);
    h
}

fn manifest() -> String {
    format!(
        "SiiNunit\n{{\nmod_package : .package_name\n{{\n\tpackage_version: \"{}\"\n\tdisplay_name: \"Cluster Digital Dashboard\"\n\tauthor: \"Niconoop\"\n\tcategory[]: \"ui\"\n\tdescription_file: \"description.txt\"\n\tmp_mod_optional: true\n}}\n}}\n",
        env!("CARGO_PKG_VERSION")
    )
}

fn zip(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut data = Vec::new();
    let mut dir = Vec::new();
    for (name, contents) in files {
        let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(contents).unwrap();
        let packed = enc.finish().unwrap();
        let mut common = Vec::with_capacity(26);
        common.extend_from_slice(&20u16.to_le_bytes());
        common.extend_from_slice(&0u16.to_le_bytes());
        common.extend_from_slice(&8u16.to_le_bytes());
        common.extend_from_slice(&0u32.to_le_bytes());
        common.extend_from_slice(&crc32fast::hash(contents).to_le_bytes());
        common.extend_from_slice(&(packed.len() as u32).to_le_bytes());
        common.extend_from_slice(&(contents.len() as u32).to_le_bytes());
        common.extend_from_slice(&(name.len() as u16).to_le_bytes());
        common.extend_from_slice(&0u16.to_le_bytes());
        let offset = data.len() as u32;
        data.extend_from_slice(b"PK\x03\x04");
        data.extend_from_slice(&common);
        data.extend_from_slice(name.as_bytes());
        data.extend_from_slice(&packed);
        dir.extend_from_slice(b"PK\x01\x02");
        dir.extend_from_slice(&[20, 0]);
        dir.extend_from_slice(&common);
        dir.extend_from_slice(&[0u8; 10]);
        dir.extend_from_slice(&offset.to_le_bytes());
        dir.extend_from_slice(name.as_bytes());
    }
    let dir_offset = data.len() as u32;
    let mut end = vec![0u8; 22];
    end[0..4].copy_from_slice(b"PK\x05\x06");
    end[8..10].copy_from_slice(&(files.len() as u16).to_le_bytes());
    end[10..12].copy_from_slice(&(files.len() as u16).to_le_bytes());
    end[12..16].copy_from_slice(&(dir.len() as u32).to_le_bytes());
    end[16..20].copy_from_slice(&dir_offset.to_le_bytes());
    data.extend(dir);
    data.extend(end);
    data
}

pub fn build_dash_mod(scripts: &BTreeMap<String, Vec<u8>>) -> Result<(Vec<u8>, usize), String> {
    let mut files: Vec<(String, Vec<u8>)> = vec![
        ("manifest.sii".into(), manifest().into_bytes()),
        ("description.txt".into(), b"Cluster Standalone Digital Dashboard Plugin von Niconoop (100 % offline).\n".to_vec()),
    ];
    let mut patched = 0usize;
    for (script, original) in scripts {
        if let Ok(text) = patch_dash_script(&String::from_utf8_lossy(original)) {
            files.push((script.clone(), text.into_bytes()));
            patched += 1;
        }
    }
    if patched == 0 {
        return Err("keine digitalen Dashboard-Skripte in den Spieldateien gefunden".into());
    }
    files.push((format!("{SCREEN_DIR}/{DASH_TEXTURE}.mat"), material(DASH_TEXTURE).into_bytes()));
    files.push((format!("{SCREEN_DIR}/{DASH_TEXTURE}.tobj"), tobj(&format!("/{SCREEN_DIR}/{DASH_TEXTURE}.dds"))));
    files.push((format!("{SCREEN_DIR}/{DASH_TEXTURE}.dds"), transparent_dds(SCREEN_WIDTH, DASH_TEXTURE_HEIGHT)));
    files.sort_by(|a, b| a.0.cmp(&b.0));
    Ok((zip(&files), patched))
}

pub fn mod_path() -> PathBuf {
    crate::cluster_data_dir().join("cluster.scs")
}

fn mtime_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| (d.as_nanos() as f64 / 1_000_000.0).round() as i64)
        .unwrap_or(0)
}

fn stamp_of(game_dir: &Path) -> String {
    let archives: Vec<String> = hashfs::game_archives(game_dir)
        .iter()
        .map(|a| match std::fs::metadata(a) {
            Ok(m) => format!("{}:{}:{}", file_name(a), m.len(), mtime_ms(&m)),
            Err(_) => file_name(a),
        })
        .collect();
    format!("{{\"format\":{MOD_FORMAT},\"ver\":\"{}\",\"archives\":{}}}", env!("CARGO_PKG_VERSION"), serde_json::to_string(&archives).unwrap())
}

pub fn ensure_dash_mod(game_dir: &Path, force: bool) -> Result<String, String> {
    let target = mod_path();
    let stamp_file = PathBuf::from(format!("{}.stamp", target.display()));
    let stamp = stamp_of(game_dir);
    if !force && target.exists() && std::fs::read_to_string(&stamp_file).is_ok_and(|s| s == stamp) {
        return Ok("aktuell".into());
    }
    let started = std::time::Instant::now();
    let scripts = hashfs::read_game_files(game_dir, DASH_SCRIPTS);
    let (bytes, count) = build_dash_mod(&scripts)?;
    if let Some(parent) = target.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let partial = PathBuf::from(format!("{}.partial", target.display()));
    std::fs::write(&partial, &bytes)
        .and_then(|_| std::fs::rename(&partial, &target))
        .map_err(|e| {
            let _ = std::fs::remove_file(&partial);
            format!("cluster.scs konnte nicht geschrieben werden: {e}")
        })?;
    let _ = std::fs::write(&stamp_file, &stamp);
    let msg = format!("{count} Dashboards gepatcht in {} ms", started.elapsed().as_millis());
    log!("[ClusterMod] {msg}");
    Ok(msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_valid_dash_mod_from_sample_script() {
        let sample = r#"SiiNunit
{
ui::window : _nameless.dash {
 coords_l: 0
 coords_r: 1280
 coords_t: 480
 coords_b: 0
}
ui::group : _nameless.shared {
 my_children: 1
 my_children[0]: _nameless.child0
 id: 950
 coords_l: 0
 coords_r: 1280
 coords_t: 480
 coords_b: 0
}
}
"#;
        let mut map = BTreeMap::new();
        map.insert("ui/dashboard/scania_2025.sii".to_string(), sample.as_bytes().to_vec());
        let (bytes, count) = build_dash_mod(&map).expect("build_dash_mod");
        assert_eq!(count, 1);
        assert!(bytes.starts_with(b"PK\x03\x04"));
        let as_str = String::from_utf8_lossy(&bytes);
        assert!(as_str.contains("material/ui/cluster/tacho_wide.dds"));
        assert!(as_str.contains("ui/dashboard/scania_2025.sii"));
    }

    #[test]
    fn real_ets2_dash_mod_if_installed() {
        let ets2 = Path::new(r"C:\Program Files (x86)\Steam\steamapps\common\Euro Truck Simulator 2");
        if !ets2.join("base.scs").exists() {
            return;
        }
        let scripts = hashfs::read_game_files(ets2, DASH_SCRIPTS);
        assert!(!scripts.is_empty(), "expected ETS2 dashboard scripts");
        let (bytes, count) = build_dash_mod(&scripts).expect("real ETS2 build_dash_mod");
        assert!(count >= 10, "expected >= 10 patched dashboards, got {count}");
        assert!(bytes.len() > 20_000);
        println!("Real ETS2 dashboard mod smoke test OK: {count} dashboards, {} bytes", bytes.len());
    }
}

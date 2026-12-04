//! Die Archive des Spiels (HashFS v1/v2) lesen: Pfad-Hashes (CityHash64), Dateien und Ordner aus einem Archiv,
//! die Archive eines Spiels in Ladereihenfolge. Port von electron/hashfs.ts (dort mit BigInt, hier native u64).
//! CityHash: Geoff Pike, Jyrki Alakuijala, Google (MIT); Aufbau nach WestPlays archive.rs / ts-map.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use crate::log;

// ── CityHash64 v1.0 ──────────────────────────────────────────────────────────────────────────────────────────────

const K0: u64 = 0xc3a5c85c97cb3127;
const K1: u64 = 0xb492b66fbe98f273;
const K2: u64 = 0x9ae16a3b2f90404f;
const K3: u64 = 0xc949d7c7509e6557;

fn f64le(s: &[u8], p: usize) -> u64 {
    u64::from_le_bytes(s[p..p + 8].try_into().unwrap())
}
fn f32le(s: &[u8], p: usize) -> u64 {
    u32::from_le_bytes(s[p..p + 4].try_into().unwrap()) as u64
}
fn rot(v: u64, s: u32) -> u64 {
    v.rotate_right(s)
}
fn shift_mix(v: u64) -> u64 {
    v ^ (v >> 47)
}

fn hash_len16(u: u64, v: u64) -> u64 {
    const MUL: u64 = 0x9ddfea08eb382d69;
    let mut a = (u ^ v).wrapping_mul(MUL);
    a ^= a >> 47;
    let mut b = (v ^ a).wrapping_mul(MUL);
    b ^= b >> 47;
    b.wrapping_mul(MUL)
}

fn hash_len0to16(s: &[u8]) -> u64 {
    let len = s.len();
    let n = len as u64;
    if len > 8 {
        let a = f64le(s, 0);
        let b = f64le(s, len - 8);
        return hash_len16(a, rot(b.wrapping_add(n), len as u32)) ^ b;
    }
    if len >= 4 {
        let a = f32le(s, 0);
        return hash_len16(n.wrapping_add(a << 3), f32le(s, len - 4));
    }
    if len > 0 {
        let (a, b, c) = (s[0] as u64, s[len >> 1] as u64, s[len - 1] as u64);
        let y = a.wrapping_add(b << 8);
        let z = n.wrapping_add(c << 2);
        return shift_mix(y.wrapping_mul(K2) ^ z.wrapping_mul(K3)).wrapping_mul(K2);
    }
    K2
}

fn hash_len17to32(s: &[u8]) -> u64 {
    let len = s.len();
    let a = f64le(s, 0).wrapping_mul(K1);
    let b = f64le(s, 8);
    let c = f64le(s, len - 8).wrapping_mul(K2);
    let d = f64le(s, len - 16).wrapping_mul(K0);
    hash_len16(
        rot(a.wrapping_sub(b), 43).wrapping_add(rot(c, 30)).wrapping_add(d),
        a.wrapping_add(rot(b ^ K3, 20)).wrapping_sub(c).wrapping_add(len as u64),
    )
}

fn hash_len33to64(s: &[u8]) -> u64 {
    let len = s.len();
    let mut z = f64le(s, 24);
    let mut a = f64le(s, 0).wrapping_add((len as u64).wrapping_add(f64le(s, len - 16)).wrapping_mul(K0));
    let mut b = rot(a.wrapping_add(z), 52);
    let mut c = rot(a, 37);
    a = a.wrapping_add(f64le(s, 8));
    c = c.wrapping_add(rot(a, 7));
    a = a.wrapping_add(f64le(s, 16));
    let vf = a.wrapping_add(z);
    let vs = b.wrapping_add(rot(a, 31)).wrapping_add(c);
    a = f64le(s, 16).wrapping_add(f64le(s, len - 32));
    z = f64le(s, len - 8);
    b = rot(a.wrapping_add(z), 52);
    c = rot(a, 37);
    a = a.wrapping_add(f64le(s, len - 24));
    c = c.wrapping_add(rot(a, 7));
    a = a.wrapping_add(f64le(s, len - 16));
    let wf = a.wrapping_add(z);
    let ws = b.wrapping_add(rot(a, 31)).wrapping_add(c);
    let r = shift_mix(vf.wrapping_add(ws).wrapping_mul(K2).wrapping_add(wf.wrapping_add(vs).wrapping_mul(K0)));
    shift_mix(r.wrapping_mul(K0).wrapping_add(vs)).wrapping_mul(K2)
}

fn weak_hash32(s: &[u8], pos: usize, a0: u64, b0: u64) -> (u64, u64) {
    let (w, x, y, z) = (f64le(s, pos), f64le(s, pos + 8), f64le(s, pos + 16), f64le(s, pos + 24));
    let mut a = a0.wrapping_add(w);
    let mut b = rot(b0.wrapping_add(a).wrapping_add(z), 21);
    let c = a;
    a = a.wrapping_add(x).wrapping_add(y);
    b = b.wrapping_add(rot(a, 44));
    (a.wrapping_add(z), b.wrapping_add(c))
}

pub fn city_hash64(s: &[u8]) -> u64 {
    let len = s.len();
    if len <= 16 {
        return hash_len0to16(s);
    }
    if len <= 32 {
        return hash_len17to32(s);
    }
    if len <= 64 {
        return hash_len33to64(s);
    }
    let n = len as u64;
    let mut x = f64le(s, len - 40);
    let mut y = f64le(s, len - 16).wrapping_add(f64le(s, len - 56));
    let mut z = hash_len16(f64le(s, len - 48).wrapping_add(n), f64le(s, len - 24));
    let mut v = weak_hash32(s, len - 64, n, z);
    let mut w = weak_hash32(s, len - 32, y.wrapping_add(K1), x);
    x = x.wrapping_mul(K1).wrapping_add(f64le(s, 0));
    for chunk in 0..(len - 1) / 64 {
        let pos = chunk * 64;
        x = rot(x.wrapping_add(y).wrapping_add(v.0).wrapping_add(f64le(s, pos + 8)), 37).wrapping_mul(K1);
        y = rot(y.wrapping_add(v.1).wrapping_add(f64le(s, pos + 48)), 42).wrapping_mul(K1);
        x ^= w.1;
        y = y.wrapping_add(v.0).wrapping_add(f64le(s, pos + 40));
        z = rot(z.wrapping_add(w.0), 33).wrapping_mul(K1);
        v = weak_hash32(s, pos, v.1.wrapping_mul(K1), x.wrapping_add(w.0));
        w = weak_hash32(s, pos + 32, z.wrapping_add(w.1), y.wrapping_add(f64le(s, pos + 16)));
        std::mem::swap(&mut z, &mut x);
    }
    hash_len16(
        hash_len16(v.0, w.0).wrapping_add(shift_mix(y).wrapping_mul(K1)).wrapping_add(z),
        hash_len16(v.1, w.1).wrapping_add(x),
    )
}

pub fn path_hash(p: &str, salt: u16) -> u64 {
    let trimmed = p.trim_matches('/');
    if salt != 0 {
        city_hash64(format!("{salt}{trimmed}").as_bytes())
    } else {
        city_hash64(trimmed.as_bytes())
    }
}

// ── HashFS v1/v2 ─────────────────────────────────────────────────────────────────────────────────────────────────

struct Stored {
    offset: u64,
    size: u32,
    stored: u32,
    compression: u32,
}

pub fn read_at(f: &mut File, offset: u64, len: usize) -> Result<Vec<u8>, String> {
    let mut buf = vec![0u8; len];
    f.seek(SeekFrom::Start(offset)).map_err(|e| e.to_string())?;
    f.read_exact(&mut buf).map_err(|_| "Archiv endet zu früh".to_string())?;
    Ok(buf)
}

fn inflate_zlib(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(data).read_to_end(&mut out).map_err(|e| e.to_string())?;
    Ok(out)
}

fn u16le(b: &[u8], p: usize) -> u16 {
    u16::from_le_bytes(b[p..p + 2].try_into().unwrap())
}
fn u32le(b: &[u8], p: usize) -> u32 {
    u32::from_le_bytes(b[p..p + 4].try_into().unwrap())
}
fn u64le(b: &[u8], p: usize) -> u64 {
    u64::from_le_bytes(b[p..p + 8].try_into().unwrap())
}

/// Liest aus dem Archiv `file` die Dateien `wanted` (Pfade). Ergebnis: Pfad → Inhalt, nur für die, die es enthält.
pub fn read_from_archive(file: &Path, wanted: &[&str], with_dirs: bool) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut f = File::open(file).map_err(|e| e.to_string())?;
    let header = read_at(&mut f, 0, 0x2c)?;
    if &header[0..4] != b"SCS#" {
        return Err("kein HashFS-Archiv".into());
    }
    let version = u16le(&header, 4);
    let salt = u16le(&header, 6);
    if &header[8..12] != b"CITY" {
        return Err("unbekannte Hash-Methode".into());
    }
    if salt != 0 && version != 1 {
        return Err(format!("gesalzenes Archiv ({salt})"));
    }
    let count = u32le(&header, 12) as usize;
    let by_hash: std::collections::HashMap<u64, &str> = wanted.iter().map(|p| (path_hash(p, salt), *p)).collect();
    let mut found: Vec<(&str, Stored)> = Vec::new();

    match version {
        2 => {
            let entries_packed = u32le(&header, 16) as usize;
            let metadata_words = u32le(&header, 20) as usize;
            let metadata_packed = u32le(&header, 24) as usize;
            let entries_offset = u64le(&header, 28);
            let metadata_offset = u64le(&header, 36);
            let table = inflate_zlib(&read_at(&mut f, entries_offset, entries_packed)?)?;
            let metadata = inflate_zlib(&read_at(&mut f, metadata_offset, metadata_packed)?)?;
            if table.len() < count * 16 || metadata.len() < metadata_words * 4 {
                return Err("Tabellen beschädigt".into());
            }
            let word = |i: usize| metadata.get(i * 4..i * 4 + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).unwrap_or(0);
            for i in 0..count {
                let at = i * 16;
                let Some(&p) = by_hash.get(&u64le(&table, at)) else { continue };
                let first = u32le(&table, at + 8) as usize;
                let words = u16le(&table, at + 12) as usize;
                let flags = u16le(&table, at + 14);
                if flags & 1 != 0 && !with_dirs {
                    continue; // Ordner
                }
                for k in first..first + words {
                    let h = word(k);
                    let kind = h >> 24;
                    let record = (h & 0x00ff_ffff) as usize;
                    if kind == 0x80 || kind == 0x81 {
                        let packed = word(record);
                        found.push((p, Stored {
                            stored: packed & 0x0fff_ffff,
                            compression: packed >> 28,
                            size: word(record + 1) & 0x0fff_ffff,
                            offset: word(record + 3) as u64 * 16,
                        }));
                        break;
                    }
                }
            }
        }
        1 => {
            let table_offset = u32le(&header, 16) as u64;
            let table = read_at(&mut f, table_offset, count * 32)?;
            for i in 0..count {
                let at = i * 32;
                let Some(&p) = by_hash.get(&u64le(&table, at)) else { continue };
                let flags = u32le(&table, at + 16);
                if flags & 1 != 0 && !with_dirs {
                    continue;
                }
                found.push((p, Stored {
                    offset: u64le(&table, at + 8),
                    compression: if flags & 2 != 0 { 1 } else { 0 },
                    size: u32le(&table, at + 24),
                    stored: u32le(&table, at + 28),
                }));
            }
        }
        v => return Err(format!("HashFS-Version {v}")),
    }

    let mut out = BTreeMap::new();
    for (p, s) in found {
        if s.size == 0 && s.stored == 0 {
            out.insert(p.to_string(), Vec::new());
            continue;
        }
        let data = read_at(&mut f, s.offset, s.stored as usize)?;
        let contents = match s.compression {
            0 => data,
            1 => inflate_zlib(&data)?,
            c => return Err(format!("{p}: Kompression {c} nicht unterstützt")),
        };
        out.insert(p.to_string(), contents);
    }
    Ok(out)
}

/// Die Archive des Spiels in Lade-Reihenfolge (spätere ersetzen frühere): Basisspiel, dann DLCs alphabetisch.
pub fn game_archives(game_dir: &Path) -> Vec<PathBuf> {
    const BASE: [&str; 8] = ["base", "base_map", "base_share", "base_vehicle", "base_cfg", "core", "def", "locale"];
    let mut out: Vec<PathBuf> =
        BASE.iter().map(|n| game_dir.join(format!("{n}.scs"))).filter(|p| p.exists()).collect();
    let mut dlcs: Vec<String> = std::fs::read_dir(game_dir)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| {
                    let l = n.to_lowercase();
                    l.starts_with("dlc_") && l.ends_with(".scs")
                })
                .collect()
        })
        .unwrap_or_default();
    dlcs.sort();
    out.extend(dlcs.into_iter().map(|n| game_dir.join(n)));
    out
}

/// Die Dateien `wanted` aus dem Spiel, jeweils aus dem letzten Archiv, das sie hat.
pub fn read_game_files(game_dir: &Path, wanted: &[&str]) -> BTreeMap<String, Vec<u8>> {
    let mut result = BTreeMap::new();
    for archive in game_archives(game_dir) {
        match read_from_archive(&archive, wanted, false) {
            Ok(files) => result.extend(files),
            Err(e) => log!("[ScreenMod] {} nicht lesbar: {e}", archive.file_name().unwrap_or_default().to_string_lossy()),
        }
    }
    result
}

pub fn archive_version(file: &Path) -> u16 {
    File::open(file)
        .ok()
        .and_then(|mut f| read_at(&mut f, 0, 8).ok())
        .filter(|h| &h[0..4] == b"SCS#")
        .map(|h| u16le(&h, 4))
        .unwrap_or(0)
}

/// Kinder eines Ordners in einem HashFS-Archiv: v2 Anzahl, Längen, Namen ('/' = Ordner); v1 Text ('*' = Ordner).
pub fn hashfs_list(file: &Path, version: u16, dir: &str) -> (Vec<String>, Vec<String>) {
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    let Some(data) = read_from_archive(file, &[dir], true).ok().and_then(|mut m| m.remove(dir)) else {
        return (files, dirs);
    };
    if data.len() < 4 {
        return (files, dirs);
    }
    if version == 1 {
        for line in String::from_utf8_lossy(&data).lines().filter(|l| !l.is_empty()) {
            match line.strip_prefix('*') {
                Some(d) => dirs.push(d.to_string()),
                None => files.push(line.to_string()),
            }
        }
        return (files, dirs);
    }
    let count = u32le(&data, 0) as usize;
    let mut at = 4 + count;
    for i in 0..count {
        let Some(&len) = data.get(4 + i) else { break };
        let Some(name) = data.get(at..at + len as usize) else { break };
        let name = String::from_utf8_lossy(name).into_owned();
        at += len as usize;
        match name.strip_prefix('/') {
            Some(d) => dirs.push(d.to_string()),
            None => files.push(name),
        }
    }
    (files, dirs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn city_hash_matches_the_game() {
        let cases: [(&str, u64); 6] = [
            ("", 0x9ae16a3b2f90404f),
            ("def", 0x2c6f469efb31c45a),
            ("def/city.sii", 0x9a5cb1ebaac98229),
            ("map/europe/sec+0000+0000.base", 0xc6c0364995a4439a),
            ("def/world/sign_board_model.mod_switzerland_reskin.sii", 0xff570adb89db74c0),
            (
                "effect/eut2/dif_spec_weight_weight_dif_spec_weight/eut2.dif.spec.weight.weight.dif.spec.weight.fmtsnmapcalc.shadow.tg0.tg1.a.heightmap.jittered.vcol2.clodblend.rfx",
                0xa2dc9dd5414de604,
            ),
        ];
        for (p, h) in cases {
            assert_eq!(city_hash64(p.as_bytes()), h, "{p}");
        }
    }
}

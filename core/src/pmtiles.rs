//! PMTiles v3 und Vektorkacheln (Mapbox Vector Tile) – rein lokal/offline aus dem Kartenordner (`routing::map_dir()`).

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
pub struct Header {
    pub root_offset: u64,
    pub root_length: u64,
    pub leaf_offset: u64,
    pub data_offset: u64,
    pub internal_compression: u8,
    pub tile_compression: u8,
    pub min_zoom: u8,
    pub max_zoom: u8,
    pub min_lon: f64,
    pub min_lat: f64,
    pub max_lon: f64,
    pub max_lat: f64,
}

#[derive(Clone, Copy)]
struct Entry {
    tile_id: u64,
    offset: u64,
    length: u64,
    run_length: u64,
}

pub struct PmTiles {
    file: File,
    pub h: Header,
    dirs: HashMap<(u64, u64), Arc<Vec<Entry>>>,
}

pub fn varint(buf: &[u8], pos: &mut usize) -> Result<u64, String> {
    let (mut result, mut shift) = (0u64, 0u32);
    loop {
        let byte = *buf.get(*pos).ok_or("Varint endet zu früh")?;
        *pos += 1;
        result |= ((byte & 0x7f) as u64) << shift;
        if byte < 0x80 {
            return Ok(result);
        }
        shift += 7;
        if shift > 63 {
            return Err("Varint zu lang".into());
        }
    }
}

fn decompress(data: Vec<u8>, compression: u8) -> Result<Vec<u8>, String> {
    match compression {
        0 | 1 => Ok(data),
        2 => {
            let mut out = Vec::with_capacity(data.len() * 4);
            flate2::read::GzDecoder::new(&data[..]).read_to_end(&mut out).map_err(|e| e.to_string())?;
            Ok(out)
        }
        c => Err(format!("Kompression {c} nicht unterstützt")),
    }
}

/// Kachel (z, x, y) → PMTiles-Kachelnummer (Hilbert-Kurve, wie zxyToTileId der Bibliothek).
/// Zwischenwerte können wie in der Bibliothek negativ werden – darum mit Vorzeichen gerechnet.
pub fn zxy_to_tile_id(z: u8, x: u64, y: u64) -> u64 {
    let mut id: i64 = ((1i64 << z) * (1i64 << z) - 1) / 3;
    let (mut x, mut y) = (x as i64, y as i64);
    let mut a: i64 = if z == 0 { 0 } else { 1 << (z - 1) };
    while a > 0 {
        let (c, u) = (x & a, y & a);
        id += ((3 * c) ^ u) * a;
        if u == 0 {
            (x, y) = if c != 0 { (a - 1 - y, a - 1 - x) } else { (y, x) };
        }
        a >>= 1;
    }
    id as u64
}

fn parse_header(b: &[u8]) -> Result<Header, String> {
    if b.len() < 127 || &b[0..7] != b"PMTiles" || b[7] != 3 {
        return Err("kein PMTiles v3".into());
    }
    let u64at = |p: usize| u64::from_le_bytes(b[p..p + 8].try_into().unwrap());
    let e7 = |p: usize| i32::from_le_bytes(b[p..p + 4].try_into().unwrap()) as f64 / 1e7;
    Ok(Header {
        root_offset: u64at(8),
        root_length: u64at(16),
        leaf_offset: u64at(40),
        data_offset: u64at(56),
        internal_compression: b[97],
        tile_compression: b[98],
        min_zoom: b[100],
        max_zoom: b[101],
        min_lon: e7(102),
        min_lat: e7(106),
        max_lon: e7(110),
        max_lat: e7(114),
    })
}

impl PmTiles {
    pub fn open_local(path: &Path) -> Result<PmTiles, String> {
        let mut file = File::open(path).map_err(|e| e.to_string())?;
        let mut b = [0u8; 127];
        file.read_exact(&mut b).map_err(|_| "kein PMTiles (zu kurz)")?;
        Ok(PmTiles { h: parse_header(&b)?, file, dirs: HashMap::new() })
    }

    /// Kartendatei `file` (z. B. "ets2.pmtiles"): ausschließlich lokal aus dem Kartenordner (100 % offline).
    pub fn open(file: &str) -> Result<PmTiles, String> {
        let local = crate::routing::map_dir()
            .map(|d| d.join(file))
            .filter(|p| p.is_file())
            .ok_or_else(|| format!("{file} nicht im lokalen Kartenordner gefunden"))?;
        Self::open_local(&local)
    }

    fn read(&mut self, offset: u64, length: u64) -> Result<Vec<u8>, String> {
        let mut buf = vec![0u8; length as usize];
        self.file.seek(SeekFrom::Start(offset)).map_err(|e| e.to_string())?;
        self.file.read_exact(&mut buf).map_err(|e| e.to_string())?;
        Ok(buf)
    }

    fn directory(&mut self, offset: u64, length: u64) -> Result<Arc<Vec<Entry>>, String> {
        if let Some(d) = self.dirs.get(&(offset, length)) {
            return Ok(d.clone());
        }
        let raw = decompress(self.read(offset, length)?, self.h.internal_compression)?;
        let mut pos = 0;
        let n = varint(&raw, &mut pos)? as usize;
        let mut entries = vec![Entry { tile_id: 0, offset: 0, length: 0, run_length: 0 }; n];
        let mut last = 0u64;
        for e in entries.iter_mut() {
            last += varint(&raw, &mut pos)?;
            e.tile_id = last;
        }
        for e in entries.iter_mut() {
            e.run_length = varint(&raw, &mut pos)?;
        }
        for e in entries.iter_mut() {
            e.length = varint(&raw, &mut pos)?;
        }
        for i in 0..n {
            let v = varint(&raw, &mut pos)?;
            entries[i].offset = if v == 0 && i > 0 { entries[i - 1].offset + entries[i - 1].length } else { v.saturating_sub(1) };
        }
        let d = Arc::new(entries);
        if self.dirs.len() >= 64 {
            let root = (self.h.root_offset, self.h.root_length);
            self.dirs.retain(|k, _| *k == root);
        }
        self.dirs.insert((offset, length), d.clone());
        Ok(d)
    }

    /// Die (entpackte) Kachel, None wenn es sie nicht gibt
    pub fn tile(&mut self, z: u8, x: u64, y: u64) -> Result<Option<Vec<u8>>, String> {
        let id = zxy_to_tile_id(z, x, y);
        let (mut off, mut len) = (self.h.root_offset, self.h.root_length);
        for _depth in 0..4 {
            let dir = self.directory(off, len)?;
            let i = dir.partition_point(|e| e.tile_id <= id);
            if i == 0 {
                return Ok(None);
            }
            let e = dir[i - 1];
            if e.run_length == 0 {
                off = self.h.leaf_offset + e.offset;
                len = e.length;
                continue;
            }
            if e.tile_id != id && id - e.tile_id >= e.run_length {
                return Ok(None);
            }
            let data = self.read(self.h.data_offset + e.offset, e.length)?;
            return decompress(data, self.h.tile_compression).map(Some);
        }
        Ok(None)
    }
}

// ── Kachelnummern ────────────────────────────────────────────────────────────────────────────────────────────────

pub fn tile_x(lng: f64, z: u8) -> f64 {
    (lng + 180.0) / 360.0 * (1u64 << z) as f64
}

pub fn tile_y(lat: f64, z: u8) -> f64 {
    let rad = lat.to_radians();
    (1.0 - (rad.tan() + 1.0 / rad.cos()).ln() / std::f64::consts::PI) / 2.0 * (1u64 << z) as f64
}

pub fn tile_to_lng_lat(z: u8, tx: u64, ty: u64, px: f64, py: f64, extent: f64) -> (f64, f64) {
    let n = (1u64 << z) as f64;
    let lng = ((tx as f64 + px / extent) / n) * 360.0 - 180.0;
    let merc = std::f64::consts::PI * (1.0 - (2.0 * (ty as f64 + py / extent)) / n);
    let lat = merc.sinh().atan().to_degrees();
    (lng, lat)
}

// ── Vektorkacheln ────────────────────────────────────────────────────────────────────────────────────────────────

struct Pb<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Pb<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Pb { buf, pos: 0 }
    }
    fn done(&self) -> bool {
        self.pos >= self.buf.len()
    }
    fn varint(&mut self) -> Result<u64, String> {
        varint(self.buf, &mut self.pos)
    }
    fn bytes(&mut self) -> Result<&'a [u8], String> {
        let len = self.varint()? as usize;
        let out = self.buf.get(self.pos..self.pos + len).ok_or("Feld zu lang")?;
        self.pos += len;
        Ok(out)
    }
    fn fixed(&mut self, n: usize) -> Result<&'a [u8], String> {
        let out = self.buf.get(self.pos..self.pos + n).ok_or("Feld zu kurz")?;
        self.pos += n;
        Ok(out)
    }
    fn skip(&mut self, wire: u64) -> Result<(), String> {
        match wire {
            0 => {
                self.varint()?;
            }
            1 => self.pos += 8,
            2 => {
                let l = self.varint()? as usize;
                self.pos += l;
            }
            5 => self.pos += 4,
            w => return Err(format!("wire type {w}")),
        }
        Ok(())
    }
    fn packed(&mut self) -> Result<Vec<u64>, String> {
        let b = self.bytes()?;
        let mut r = Pb::new(b);
        let mut out = Vec::new();
        while !r.done() {
            out.push(r.varint()?);
        }
        Ok(out)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Str(String),
    Num(f64),
    Bool(bool),
}

impl Val {
    pub fn str(&self) -> Option<&str> {
        match self {
            Val::Str(s) => Some(s),
            _ => None,
        }
    }
}

fn read_value(buf: &[u8]) -> Result<Option<Val>, String> {
    let mut r = Pb::new(buf);
    let mut v = None;
    while !r.done() {
        let key = r.varint()?;
        match key >> 3 {
            1 => v = Some(Val::Str(String::from_utf8_lossy(r.bytes()?).into_owned())),
            2 => v = Some(Val::Num(f32::from_le_bytes(r.fixed(4)?.try_into().unwrap()) as f64)),
            3 => v = Some(Val::Num(f64::from_le_bytes(r.fixed(8)?.try_into().unwrap()))),
            4 | 5 => v = Some(Val::Num(r.varint()? as i64 as f64)),
            6 => {
                let u = r.varint()?;
                v = Some(Val::Num((((u >> 1) as i64) ^ -((u & 1) as i64)) as f64));
            }
            7 => v = Some(Val::Bool(r.varint()? != 0)),
            _ => r.skip(key & 7)?,
        }
    }
    Ok(v)
}

/// Art einer Fläche: 1 Punkt, 2 Linie, 3 Fläche
#[derive(Debug)]
pub struct Feature {
    pub kind: u8,
    pub props: HashMap<String, Val>,
    /// Teile (Punkte, Linien bzw. Ringe) in Kachel-Koordinaten
    pub parts: Vec<Vec<(f64, f64)>>,
}

impl Feature {
    pub fn get(&self, k: &str) -> Option<&Val> {
        self.props.get(k)
    }
    pub fn str(&self, k: &str) -> Option<&str> {
        self.get(k).and_then(Val::str)
    }
}

pub struct Layer {
    pub extent: f64,
    pub features: Vec<Feature>,
}

fn geometry(kind: u8, cmds: &[u64]) -> Vec<Vec<(f64, f64)>> {
    let zz = |v: u64| ((v >> 1) as i64) ^ -((v & 1) as i64);
    let (mut x, mut y) = (0i64, 0i64);
    let mut parts: Vec<Vec<(f64, f64)>> = Vec::new();
    let mut cur: Vec<(f64, f64)> = Vec::new();
    let mut i = 0;
    while i < cmds.len() {
        let (cmd, count) = (cmds[i] & 7, (cmds[i] >> 3) as usize);
        i += 1;
        match cmd {
            1 | 2 => {
                for _ in 0..count {
                    let (Some(&dx), Some(&dy)) = (cmds.get(i), cmds.get(i + 1)) else { return parts };
                    i += 2;
                    x += zz(dx);
                    y += zz(dy);
                    if cmd == 1 {
                        if kind == 1 {
                            parts.push(vec![(x as f64, y as f64)]);
                            continue;
                        }
                        if cur.len() > 1 {
                            parts.push(std::mem::take(&mut cur));
                        }
                        cur.clear();
                    }
                    cur.push((x as f64, y as f64));
                }
            }
            7 => {
                if cur.len() > 2 {
                    parts.push(std::mem::take(&mut cur));
                }
                cur.clear();
            }
            _ => return parts,
        }
    }
    if cur.len() > 1 {
        parts.push(cur);
    }
    parts
}

/// Alle Ebenen einer Kachel; `want`: nur diese Ebenen (leer = alle)
pub fn decode(tile: &[u8], want: &[&str]) -> Result<Vec<Layer>, String> {
    let mut out = Vec::new();
    let mut r = Pb::new(tile);
    while !r.done() {
        let key = r.varint()?;
        if key >> 3 != 3 {
            r.skip(key & 7)?;
            continue;
        }
        let mut layer = Pb::new(r.bytes()?);
        let (mut name, mut keys, mut values, mut raw) = (String::new(), Vec::new(), Vec::new(), Vec::new());
        let mut extent = 4096.0;
        while !layer.done() {
            let lk = layer.varint()?;
            match lk >> 3 {
                1 => name = String::from_utf8_lossy(layer.bytes()?).into_owned(),
                3 => keys.push(String::from_utf8_lossy(layer.bytes()?).into_owned()),
                4 => values.push(read_value(layer.bytes()?)?),
                5 => extent = layer.varint()? as f64,
                2 => raw.push(layer.bytes()?),
                _ => layer.skip(lk & 7)?,
            }
        }
        if !want.is_empty() && !want.contains(&name.as_str()) {
            continue;
        }
        let mut features = Vec::with_capacity(raw.len());
        for fb in raw {
            let mut f = Pb::new(fb);
            let (mut tags, mut kind, mut geom) = (Vec::new(), 0u64, Vec::new());
            while !f.done() {
                let fk = f.varint()?;
                match fk >> 3 {
                    2 => tags = f.packed()?,
                    3 => kind = f.varint()?,
                    4 => geom = f.packed()?,
                    _ => f.skip(fk & 7)?,
                }
            }
            let mut props = HashMap::new();
            for pair in tags.chunks_exact(2) {
                if let (Some(k), Some(Some(v))) = (keys.get(pair[0] as usize), values.get(pair[1] as usize)) {
                    props.insert(k.clone(), v.clone());
                }
            }
            features.push(Feature { kind: kind as u8, props, parts: geometry(kind as u8, &geom) });
        }
        out.push(Layer { extent, features });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hilbert_tile_ids_like_pmtiles() {
        // Werte aus der JS-Bibliothek (zxyToTileId)
        assert_eq!(zxy_to_tile_id(0, 0, 0), 0);
        assert_eq!(zxy_to_tile_id(1, 0, 0), 1);
        assert_eq!(zxy_to_tile_id(1, 0, 1), 2);
        assert_eq!(zxy_to_tile_id(1, 1, 1), 3);
        assert_eq!(zxy_to_tile_id(1, 1, 0), 4);
        assert_eq!(zxy_to_tile_id(2, 0, 0), 5);
        assert_eq!(zxy_to_tile_id(8, 133, 85), 77533);
        assert_eq!(zxy_to_tile_id(8, 140, 80), 77647);
    }
}


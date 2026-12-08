//! Offline maps. An area of the OpenStreetMap map is copied from the
//! Protomaps daily build (one PMTiles archive of the whole world, read
//! with HTTP range requests, as `pmtiles extract` does) into a PMTiles
//! file in the app's data folder. The map view reads its tiles back from
//! those files, with no network.
//!
//! PMTiles v3: https://github.com/protomaps/PMTiles/blob/main/spec/v3/spec.md

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// List of daily builds (newest last).
pub const BUILDS_URL: &str = "https://build-metadata.protomaps.dev/builds.json";
/// Where the builds are.
pub const BUILD_BASE: &str = "https://build.protomaps.com/";
/// Refuse areas larger than this.
pub const MAX_BYTES: u64 = 4 << 30;
/// Or needing more tiles than this (the UI checks the same number).
pub const MAX_TILES: u64 = 250_000;
/// Ranges closer than this are fetched in one request.
const MERGE_GAP: u64 = 64 << 10;
/// Largest single request.
const MAX_REQUEST: u64 = 8 << 20;
const HEADER_LEN: usize = 127;
/// Header and root directory should fit in the first 16 KiB.
const ROOT_SPACE: usize = 16384;
const LEAF_ENTRIES: usize = 4096;

pub type Result<T> = std::result::Result<T, String>;

// ------------------------------------------------------------ format

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Header {
    pub root_offset: u64,
    pub root_length: u64,
    pub metadata_offset: u64,
    pub metadata_length: u64,
    pub leaf_offset: u64,
    pub leaf_length: u64,
    pub data_offset: u64,
    pub data_length: u64,
    pub addressed_tiles: u64,
    pub tile_entries: u64,
    pub tile_contents: u64,
    pub clustered: bool,
    /// 1 none, 2 gzip.
    pub internal_compression: u8,
    pub tile_compression: u8,
    /// 1 MVT.
    pub tile_type: u8,
    pub min_zoom: u8,
    pub max_zoom: u8,
    pub min_lon_e7: i32,
    pub min_lat_e7: i32,
    pub max_lon_e7: i32,
    pub max_lat_e7: i32,
    pub center_zoom: u8,
    pub center_lon_e7: i32,
    pub center_lat_e7: i32,
}

impl Header {
    pub fn parse(b: &[u8]) -> Result<Header> {
        if b.len() < HEADER_LEN || &b[..7] != b"PMTiles" {
            return Err("not a PMTiles file".into());
        }
        if b[7] != 3 {
            return Err(format!("PMTiles version {} is not supported (3 is)", b[7]));
        }
        let u = |i: usize| u64::from_le_bytes(b[i..i + 8].try_into().expect("8 bytes"));
        let i = |i: usize| i32::from_le_bytes(b[i..i + 4].try_into().expect("4 bytes"));
        Ok(Header {
            root_offset: u(8),
            root_length: u(16),
            metadata_offset: u(24),
            metadata_length: u(32),
            leaf_offset: u(40),
            leaf_length: u(48),
            data_offset: u(56),
            data_length: u(64),
            addressed_tiles: u(72),
            tile_entries: u(80),
            tile_contents: u(88),
            clustered: b[96] == 1,
            internal_compression: b[97],
            tile_compression: b[98],
            tile_type: b[99],
            min_zoom: b[100],
            max_zoom: b[101],
            min_lon_e7: i(102),
            min_lat_e7: i(106),
            max_lon_e7: i(110),
            max_lat_e7: i(114),
            center_zoom: b[118],
            center_lon_e7: i(119),
            center_lat_e7: i(123),
        })
    }

    pub fn bytes(&self) -> [u8; HEADER_LEN] {
        let mut b = [0u8; HEADER_LEN];
        b[..7].copy_from_slice(b"PMTiles");
        b[7] = 3;
        for (n, v) in [
            self.root_offset,
            self.root_length,
            self.metadata_offset,
            self.metadata_length,
            self.leaf_offset,
            self.leaf_length,
            self.data_offset,
            self.data_length,
            self.addressed_tiles,
            self.tile_entries,
            self.tile_contents,
        ]
        .iter()
        .enumerate()
        {
            b[8 + n * 8..16 + n * 8].copy_from_slice(&v.to_le_bytes());
        }
        b[96] = u8::from(self.clustered);
        b[97] = self.internal_compression;
        b[98] = self.tile_compression;
        b[99] = self.tile_type;
        b[100] = self.min_zoom;
        b[101] = self.max_zoom;
        for (at, v) in [
            (102, self.min_lon_e7),
            (106, self.min_lat_e7),
            (110, self.max_lon_e7),
            (114, self.max_lat_e7),
            (119, self.center_lon_e7),
            (123, self.center_lat_e7),
        ] {
            b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        b[118] = self.center_zoom;
        b
    }
}

/// A directory entry: tiles `tile_id .. tile_id + run_length` share one
/// blob; `run_length == 0` points to a leaf directory instead.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Entry {
    pub tile_id: u64,
    pub offset: u64,
    pub length: u32,
    pub run_length: u32,
}

fn read_varint(b: &[u8], pos: &mut usize) -> Result<u64> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = *b.get(*pos).ok_or("directory ends early")?;
        *pos += 1;
        v |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(v);
        }
    }
    Err("varint too long".into())
}

fn write_varint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let byte = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

pub fn decode_dir(b: &[u8]) -> Result<Vec<Entry>> {
    let mut pos = 0;
    let n = read_varint(b, &mut pos)? as usize;
    if n > b.len() {
        return Err("directory entry count is too large".into());
    }
    let mut e = vec![
        Entry {
            tile_id: 0,
            offset: 0,
            length: 0,
            run_length: 0
        };
        n
    ];
    let mut id = 0u64;
    for x in e.iter_mut() {
        id = id
            .checked_add(read_varint(b, &mut pos)?)
            .ok_or("tile id overflow")?;
        x.tile_id = id;
    }
    for x in e.iter_mut() {
        x.run_length = read_varint(b, &mut pos)? as u32;
    }
    for x in e.iter_mut() {
        x.length = read_varint(b, &mut pos)? as u32;
    }
    for i in 0..n {
        let v = read_varint(b, &mut pos)?;
        e[i].offset = if v == 0 && i > 0 {
            e[i - 1].offset + u64::from(e[i - 1].length)
        } else {
            v.checked_sub(1).ok_or("bad offset")?
        };
    }
    Ok(e)
}

pub fn encode_dir(e: &[Entry]) -> Vec<u8> {
    let mut out = Vec::new();
    write_varint(&mut out, e.len() as u64);
    let mut last = 0;
    for x in e {
        write_varint(&mut out, x.tile_id - last);
        last = x.tile_id;
    }
    for x in e {
        write_varint(&mut out, u64::from(x.run_length));
    }
    for x in e {
        write_varint(&mut out, u64::from(x.length));
    }
    for (i, x) in e.iter().enumerate() {
        if i > 0 && x.offset == e[i - 1].offset + u64::from(e[i - 1].length) {
            write_varint(&mut out, 0);
        } else {
            write_varint(&mut out, x.offset + 1);
        }
    }
    out
}

/// The entry for `id`: its tile run, or the leaf directory to look in.
pub fn find(dir: &[Entry], id: u64) -> Option<Entry> {
    let i = dir.partition_point(|e| e.tile_id <= id);
    let e = *dir.get(i.checked_sub(1)?)?;
    if e.run_length == 0 || id < e.tile_id + u64::from(e.run_length) {
        Some(e)
    } else {
        None
    }
}

/// Tile id: tiles of lower zooms first, then along a Hilbert curve.
pub fn tile_id(z: u8, x: u64, y: u64) -> u64 {
    let base = ((1u64 << (2 * u32::from(z))) - 1) / 3;
    let (mut x, mut y) = (x, y);
    let mut d = 0u64;
    let mut s = (1u64 << z) / 2;
    while s > 0 {
        let rx = u64::from(x & s > 0);
        let ry = u64::from(y & s > 0);
        d += s * s * ((3 * rx) ^ ry);
        if ry == 0 {
            if rx == 1 {
                x = s - 1 - (x & (s - 1));
                y = s - 1 - (y & (s - 1));
            }
            std::mem::swap(&mut x, &mut y);
        }
        x &= s - 1;
        y &= s - 1;
        s /= 2;
    }
    base + d
}

pub fn gunzip(b: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(b)
        .read_to_end(&mut out)
        .map_err(|e| format!("gzip: {e}"))?;
    Ok(out)
}

fn dir_bytes(h: &Header, b: Vec<u8>) -> Result<Vec<u8>> {
    match h.internal_compression {
        1 | 0 => Ok(b),
        2 => gunzip(&b),
        c => Err(format!("directory compression {c} is not supported")),
    }
}

// ------------------------------------------------------------ areas

/// An area to download: a box in degrees and the most detailed zoom.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Area {
    pub west: f64,
    pub south: f64,
    pub east: f64,
    pub north: f64,
    pub max_zoom: u8,
}

fn lon_to_x(lon: f64, n: f64) -> f64 {
    (lon + 180.0) / 360.0 * n
}

fn lat_to_y(lat: f64, n: f64) -> f64 {
    let r = lat.clamp(-85.0511, 85.0511).to_radians();
    (1.0 - (r.tan() + 1.0 / r.cos()).ln() / std::f64::consts::PI) / 2.0 * n
}

impl Area {
    pub fn check(&self) -> Result<()> {
        let ok = (-180.0..=180.0).contains(&self.west)
            && (-180.0..=180.0).contains(&self.east)
            && (-90.0..=90.0).contains(&self.south)
            && (-90.0..=90.0).contains(&self.north)
            && self.west < self.east
            && self.south < self.north;
        if !ok {
            return Err("the area is not a valid box".into());
        }
        if !(6..=15).contains(&self.max_zoom) {
            return Err("the detail level must be zoom 6 to 15".into());
        }
        if self.tile_count() > MAX_TILES {
            return Err(format!(
                "the area needs more than {MAX_TILES} map tiles at this detail; zoom in, or choose less detail"
            ));
        }
        Ok(())
    }

    /// Tile columns and rows covering the area at zoom `z`.
    pub fn range(&self, z: u8) -> (u64, u64, u64, u64) {
        let n = (1u64 << z) as f64;
        let max = (1u64 << z) - 1;
        let c = |v: f64| (v.floor().max(0.0) as u64).min(max);
        (
            c(lon_to_x(self.west, n)),
            c(lon_to_x(self.east, n)),
            c(lat_to_y(self.north, n)),
            c(lat_to_y(self.south, n)),
        )
    }

    /// Every tile id the area needs, zoom 0 to `max_zoom`, sorted.
    pub fn tile_ids(&self) -> Vec<u64> {
        let mut v = Vec::new();
        for z in 0..=self.max_zoom {
            let (x0, x1, y0, y1) = self.range(z);
            for x in x0..=x1 {
                for y in y0..=y1 {
                    v.push(tile_id(z, x, y));
                }
            }
        }
        v.sort_unstable();
        v
    }

    pub fn tile_count(&self) -> u64 {
        (0..=self.max_zoom)
            .map(|z| {
                let (x0, x1, y0, y1) = self.range(z);
                (x1 - x0 + 1) * (y1 - y0 + 1)
            })
            .sum()
    }
}

// ------------------------------------------------------------ local files

/// A downloaded map file, open for reading tiles.
pub struct Local {
    pub path: PathBuf,
    pub header: Header,
    pub meta: serde_json::Value,
    root: Vec<Entry>,
    leaves: HashMap<u64, Vec<Entry>>,
    file: File,
}

impl Local {
    pub fn open(path: &Path) -> Result<Local> {
        let mut file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut hb = [0u8; HEADER_LEN];
        file.read_exact(&mut hb)
            .map_err(|_| format!("{}: not a PMTiles file", path.display()))?;
        let header = Header::parse(&hb)?;
        if header.tile_type != 1 {
            return Err(format!("{}: not a vector map (MVT)", path.display()));
        }
        let read = |f: &mut File, off: u64, len: u64| -> Result<Vec<u8>> {
            if len > 64 << 20 {
                return Err("directory too large".into());
            }
            let mut b = vec![0u8; len as usize];
            f.seek(SeekFrom::Start(off)).map_err(|e| e.to_string())?;
            f.read_exact(&mut b).map_err(|e| e.to_string())?;
            Ok(b)
        };
        let root = decode_dir(&dir_bytes(
            &header,
            read(&mut file, header.root_offset, header.root_length)?,
        )?)?;
        let meta_raw = read(&mut file, header.metadata_offset, header.metadata_length)?;
        let meta = dir_bytes(&header, meta_raw)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(serde_json::Value::Null);
        Ok(Local {
            path: path.to_path_buf(),
            header,
            meta,
            root,
            leaves: HashMap::new(),
            file,
        })
    }

    /// Bounds as west, south, east, north.
    pub fn bounds(&self) -> [f64; 4] {
        let h = &self.header;
        [
            f64::from(h.min_lon_e7) / 1e7,
            f64::from(h.min_lat_e7) / 1e7,
            f64::from(h.max_lon_e7) / 1e7,
            f64::from(h.max_lat_e7) / 1e7,
        ]
    }

    fn read_at(&mut self, off: u64, len: u64) -> Result<Vec<u8>> {
        let mut b = vec![0u8; len as usize];
        self.file
            .seek(SeekFrom::Start(off))
            .map_err(|e| e.to_string())?;
        self.file.read_exact(&mut b).map_err(|e| e.to_string())?;
        Ok(b)
    }

    /// The tile, uncompressed (MVT bytes), or `None` when the file has none.
    pub fn tile(&mut self, z: u8, x: u64, y: u64) -> Result<Option<Vec<u8>>> {
        if z < self.header.min_zoom || z > self.header.max_zoom {
            return Ok(None);
        }
        let id = tile_id(z, x, y);
        let mut entry = find(&self.root, id);
        for _ in 0..4 {
            let Some(e) = entry else { return Ok(None) };
            if e.run_length > 0 {
                let raw = self.read_at(self.header.data_offset + e.offset, u64::from(e.length))?;
                return Ok(Some(match self.header.tile_compression {
                    2 => gunzip(&raw)?,
                    _ => raw,
                }));
            }
            if !self.leaves.contains_key(&e.offset) {
                if self.leaves.len() > 64 {
                    self.leaves.clear();
                }
                let raw = self.read_at(self.header.leaf_offset + e.offset, u64::from(e.length))?;
                let dir = decode_dir(&dir_bytes(&self.header, raw)?)?;
                self.leaves.insert(e.offset, dir);
            }
            entry = find(&self.leaves[&e.offset], id);
        }
        Err("directories nested too deep".into())
    }
}

/// Writes a PMTiles file: `tiles` are (tile id, offset in `data`,
/// length), sorted by id; identical blobs share an offset.
pub fn assemble(
    out: &Path,
    tiles: &[(u64, u64, u32)],
    data: &Path,
    meta: &serde_json::Value,
    mut header: Header,
) -> Result<()> {
    // Runs of consecutive ids with the same blob become one entry.
    let mut entries: Vec<Entry> = Vec::new();
    for &(id, off, len) in tiles {
        if let Some(last) = entries.last_mut() {
            if last.offset == off && last.tile_id + u64::from(last.run_length) == id {
                last.run_length += 1;
                continue;
            }
        }
        entries.push(Entry {
            tile_id: id,
            offset: off,
            length: len,
            run_length: 1,
        });
    }
    let mut root = encode_dir(&entries);
    let mut leaves = Vec::new();
    if HEADER_LEN + root.len() > ROOT_SPACE {
        let mut pointers = Vec::new();
        for chunk in entries.chunks(LEAF_ENTRIES) {
            let b = encode_dir(chunk);
            pointers.push(Entry {
                tile_id: chunk[0].tile_id,
                offset: leaves.len() as u64,
                length: b.len() as u32,
                run_length: 0,
            });
            leaves.extend_from_slice(&b);
        }
        root = encode_dir(&pointers);
    }
    let meta = serde_json::to_vec(meta).map_err(|e| e.to_string())?;
    let data_len = std::fs::metadata(data).map_err(|e| e.to_string())?.len();
    header.root_offset = HEADER_LEN as u64;
    header.root_length = root.len() as u64;
    header.metadata_offset = header.root_offset + header.root_length;
    header.metadata_length = meta.len() as u64;
    header.leaf_offset = header.metadata_offset + header.metadata_length;
    header.leaf_length = leaves.len() as u64;
    header.data_offset = header.leaf_offset + header.leaf_length;
    header.data_length = data_len;
    header.addressed_tiles = tiles.len() as u64;
    header.tile_entries = entries.len() as u64;
    header.tile_contents = {
        let mut offs: Vec<u64> = tiles.iter().map(|t| t.1).collect();
        offs.sort_unstable();
        offs.dedup();
        offs.len() as u64
    };
    header.clustered = true;
    header.internal_compression = 1;
    let mut f = File::create(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut src = File::open(data).map_err(|e| e.to_string())?;
    let w = |f: &mut File, b: &[u8]| f.write_all(b).map_err(|e| e.to_string());
    w(&mut f, &header.bytes())?;
    w(&mut f, &root)?;
    w(&mut f, &meta)?;
    w(&mut f, &leaves)?;
    std::io::copy(&mut src, &mut f).map_err(|e| e.to_string())?;
    f.sync_all().map_err(|e| e.to_string())
}

// ------------------------------------------------------------ download

/// What a download will fetch: the build, and each tile's blob in it.
#[derive(Debug, Clone)]
pub struct Plan {
    pub area: Area,
    pub build: String,
    pub header: Header,
    /// (tile id, offset in the build's data section, length).
    pub tiles: Vec<(u64, u64, u32)>,
    /// Bytes of distinct blobs.
    pub bytes: u64,
}

/// One HTTP range request covering several blobs.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub offset: u64,
    pub length: u64,
    /// Blobs in it: (source offset, length).
    pub blobs: Vec<(u64, u32)>,
}

/// Distinct blobs, merged into requests where they lie close together.
pub fn requests(tiles: &[(u64, u64, u32)]) -> Vec<Request> {
    let blobs: BTreeMap<u64, u32> = tiles.iter().map(|t| (t.1, t.2)).collect();
    let mut out: Vec<Request> = Vec::new();
    for (off, len) in blobs {
        if let Some(r) = out.last_mut() {
            let end = r.offset + r.length;
            if off >= end
                && off - end <= MERGE_GAP
                && off + u64::from(len) - r.offset <= MAX_REQUEST
            {
                r.length = off + u64::from(len) - r.offset;
                r.blobs.push((off, len));
                continue;
            }
        }
        out.push(Request {
            offset: off,
            length: u64::from(len),
            blobs: vec![(off, len)],
        });
    }
    out
}

#[derive(Clone)]
pub struct Remote {
    client: reqwest::Client,
    pub url: String,
}

impl Remote {
    pub fn new(url: String) -> Result<Remote> {
        if rustls::crypto::CryptoProvider::get_default().is_none() {
            let _ = rustls::crypto::ring::default_provider().install_default();
        }
        let client = reqwest::Client::builder()
            .user_agent(concat!(
                "AetherDV/",
                env!("CARGO_PKG_VERSION"),
                " (offline maps)"
            ))
            .connect_timeout(std::time::Duration::from_secs(20))
            .timeout(std::time::Duration::from_secs(120))
            .build()
            .map_err(|e| format!("HTTP client: {e}"))?;
        Ok(Remote { client, url })
    }

    /// The newest daily build.
    pub async fn latest(client_url: Option<String>) -> Result<Remote> {
        let r = Remote::new(String::new())?;
        let list: serde_json::Value = r
            .client
            .get(client_url.as_deref().unwrap_or(BUILDS_URL))
            .send()
            .await
            .and_then(|x| x.error_for_status())
            .map_err(|e| format!("cannot reach the map service: {e}"))?
            .json()
            .await
            .map_err(|e| format!("map build list: {e}"))?;
        let key = list
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|b| b.get("key").and_then(|k| k.as_str()))
            .filter(|k| k.ends_with(".pmtiles"))
            .max()
            .ok_or("the map service lists no builds")?
            .to_string();
        Remote::new(format!("{BUILD_BASE}{key}"))
    }

    pub async fn range(&self, offset: u64, length: u64) -> Result<Vec<u8>> {
        let mut last = String::new();
        for attempt in 0..4u32 {
            if attempt > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(500 << attempt)).await;
            }
            let res = self
                .client
                .get(&self.url)
                .header("Range", format!("bytes={}-{}", offset, offset + length - 1))
                .send()
                .await;
            match res {
                Ok(r) if r.status().as_u16() == 206 => match r.bytes().await {
                    Ok(b) if b.len() as u64 == length => return Ok(b.to_vec()),
                    Ok(b) => last = format!("got {} of {length} bytes", b.len()),
                    Err(e) => last = e.to_string(),
                },
                Ok(r) => last = format!("HTTP {}", r.status()),
                Err(e) => last = e.to_string(),
            }
        }
        Err(format!("map download failed: {last}"))
    }

    /// Reads the build's directories and lists the blobs `area` needs.
    pub async fn plan(&self, area: Area) -> Result<Plan> {
        area.check()?;
        let head = self.range(0, ROOT_SPACE as u64).await?;
        let header = Header::parse(&head)?;
        if header.tile_type != 1 {
            return Err("the map build is not a vector map".into());
        }
        let root_end = (header.root_offset + header.root_length) as usize;
        let root_raw = match head.get(header.root_offset as usize..root_end) {
            Some(b) => b.to_vec(),
            None => self.range(header.root_offset, header.root_length).await?,
        };
        let root = decode_dir(&dir_bytes(&header, root_raw)?)?;
        let mut tiles = Vec::new();
        // Ids still to resolve, grouped by the directory to look in.
        let mut pending: Vec<(Vec<Entry>, Vec<u64>)> = vec![(root, area.tile_ids())];
        for _depth in 0..4 {
            let mut leaves: BTreeMap<(u64, u32), Vec<u64>> = BTreeMap::new();
            for (dir, ids) in pending.drain(..) {
                for id in ids {
                    match find(&dir, id) {
                        Some(e) if e.run_length == 0 => {
                            leaves.entry((e.offset, e.length)).or_default().push(id)
                        }
                        Some(e) => tiles.push((id, e.offset, e.length)),
                        None => {} // no tile: nothing there
                    }
                }
            }
            if leaves.is_empty() {
                break;
            }
            // Fetch the leaf directories, close ones in one request.
            let spans: Vec<(u64, u64, u32)> = leaves.keys().map(|&(o, l)| (0, o, l)).collect();
            for req in requests(&spans) {
                let b = self
                    .range(header.leaf_offset + req.offset, req.length)
                    .await?;
                for (off, len) in req.blobs {
                    let s = (off - req.offset) as usize;
                    let dir = decode_dir(&dir_bytes(&header, b[s..s + len as usize].to_vec())?)?;
                    let ids = leaves.remove(&(off, len)).unwrap_or_default();
                    pending.push((dir, ids));
                }
            }
        }
        tiles.sort_unstable();
        let bytes = {
            let mut seen: BTreeMap<u64, u32> = BTreeMap::new();
            for t in &tiles {
                seen.insert(t.1, t.2);
            }
            seen.values().map(|&l| u64::from(l)).sum()
        };
        let build = self.url.rsplit('/').next().unwrap_or_default().to_string();
        Ok(Plan {
            area,
            build,
            header,
            tiles,
            bytes,
        })
    }
}

/// Progress of a download: bytes fetched of the total.
pub type Progress = dyn Fn(u64, u64) + Send + Sync;

/// Requests in flight at once.
const PARALLEL: usize = 4;

/// Fetches every blob in `plan` and writes `out` (through a `.part` file,
/// renamed when complete). `cancel` stops it between requests.
pub async fn download(
    remote: &Remote,
    plan: &Plan,
    out: &Path,
    meta: serde_json::Value,
    progress: &Progress,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<()> {
    use std::sync::atomic::Ordering;
    if plan.bytes > MAX_BYTES {
        return Err("the area is too large; choose a smaller area or less detail".into());
    }
    let data_path = out.with_extension("data.part");
    let part = out.with_extension("pmtiles.part");
    let result = async {
        let mut data =
            File::create(&data_path).map_err(|e| format!("{}: {e}", data_path.display()))?;
        // Source offset of each blob, to its offset in the new file.
        let mut moved: HashMap<u64, u64> = HashMap::new();
        let mut written = 0u64;
        let mut fetched = 0u64;
        progress(0, plan.bytes);
        let reqs = requests(&plan.tiles);
        for batch in reqs.chunks(PARALLEL) {
            if cancel.load(Ordering::Relaxed) {
                return Err("cancelled".to_string());
            }
            let mut set = tokio::task::JoinSet::new();
            for (i, r) in batch.iter().enumerate() {
                let client = Remote {
                    client: remote.client.clone(),
                    url: remote.url.clone(),
                };
                let (off, len) = (plan.header.data_offset + r.offset, r.length);
                set.spawn(async move { (i, client.range(off, len).await) });
            }
            let mut got: Vec<Option<Vec<u8>>> = vec![None; batch.len()];
            while let Some(j) = set.join_next().await {
                let (i, b) = j.map_err(|e| e.to_string())?;
                got[i] = Some(b?);
            }
            for (r, b) in batch.iter().zip(got) {
                let b = b.ok_or("a map request did not finish")?;
                for &(off, len) in &r.blobs {
                    let s = (off - r.offset) as usize;
                    data.write_all(&b[s..s + len as usize])
                        .map_err(|e| e.to_string())?;
                    moved.insert(off, written);
                    written += u64::from(len);
                    fetched += u64::from(len);
                }
                progress(fetched, plan.bytes);
            }
        }
        data.sync_all().map_err(|e| e.to_string())?;
        drop(data);
        let tiles: Vec<(u64, u64, u32)> = plan
            .tiles
            .iter()
            .map(|&(id, off, len)| (id, moved[&off], len))
            .collect();
        assemble(&part, &tiles, &data_path, &meta, new_header(plan))?;
        std::fs::rename(&part, out).map_err(|e| format!("{}: {e}", out.display()))
    }
    .await;
    let _ = std::fs::remove_file(&data_path);
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

/// The build's own metadata (layer list and attribution).
pub async fn build_metadata(remote: &Remote, h: &Header) -> serde_json::Value {
    if h.metadata_length == 0 || h.metadata_length > 1 << 20 {
        return serde_json::Value::Null;
    }
    match remote.range(h.metadata_offset, h.metadata_length).await {
        Ok(b) => dir_bytes(h, b)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(serde_json::Value::Null),
        Err(_) => serde_json::Value::Null,
    }
}

/// File name for a new map: the name typed, made safe, plus `.pmtiles`.
pub fn file_name(name: &str) -> String {
    let mut s: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    s = s.trim_matches('-').chars().take(60).collect();
    if s.is_empty() {
        s = "map".into();
    }
    format!("{s}.pmtiles")
}

/// The header of a new file for `plan`.
pub fn new_header(plan: &Plan) -> Header {
    let a = plan.area;
    let e7 = |v: f64| (v * 1e7).round() as i32;
    Header {
        tile_compression: plan.header.tile_compression,
        tile_type: 1,
        min_zoom: 0,
        max_zoom: a.max_zoom,
        min_lon_e7: e7(a.west),
        min_lat_e7: e7(a.south),
        max_lon_e7: e7(a.east),
        max_lat_e7: e7(a.north),
        center_zoom: a.max_zoom.saturating_sub(3),
        center_lon_e7: e7((a.west + a.east) / 2.0),
        center_lat_e7: e7((a.south + a.north) / 2.0),
        ..Header::default()
    }
}

// ------------------------------------------------------------ commands

/// The shell's map state: open map files, the last size estimate, and
/// the download in progress.
#[derive(Default)]
pub struct Maps {
    open: std::sync::Mutex<Option<Vec<Local>>>,
    planned: std::sync::Mutex<Option<(Remote, Plan)>>,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    busy: std::sync::atomic::AtomicBool,
}

fn maps_dir(app: &tauri::AppHandle) -> Result<PathBuf> {
    use tauri::Manager;
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("no app data directory: {e}"))?
        .join("maps");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir)
}

/// Every map file in the folder, newest first.
fn open_all(dir: &Path) -> Vec<Local> {
    let mut v: Vec<(std::time::SystemTime, Local)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("pmtiles"))
        .filter_map(|p| {
            let t = std::fs::metadata(&p).and_then(|m| m.modified()).ok()?;
            Some((t, Local::open(&p).ok()?))
        })
        .collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.0));
    v.into_iter().map(|x| x.1).collect()
}

fn info(l: &Local) -> serde_json::Value {
    let file = l
        .path
        .file_name()
        .and_then(|f| f.to_str())
        .unwrap_or_default();
    let name = l
        .meta
        .get("aether")
        .and_then(|a| a.get("name"))
        .and_then(|n| n.as_str());
    serde_json::json!({
        "file": file,
        "name": name.unwrap_or_else(|| file.trim_end_matches(".pmtiles")),
        "bounds": l.bounds(),
        "maxZoom": l.header.max_zoom,
        "bytes": std::fs::metadata(&l.path).map(|m| m.len()).unwrap_or(0),
        "build": l.meta.get("aether").and_then(|a| a.get("build")),
        "created": l.meta.get("aether").and_then(|a| a.get("created")),
    })
}

/// Downloaded maps, newest first.
#[tauri::command]
pub fn maps_list(
    app: tauri::AppHandle,
    state: tauri::State<'_, Maps>,
) -> Result<serde_json::Value> {
    let dir = maps_dir(&app)?;
    let all = open_all(&dir);
    let list: Vec<_> = all.iter().map(info).collect();
    *state.open.lock().map_err(|e| e.to_string())? = Some(all);
    Ok(serde_json::json!({ "maps": list, "folder": dir }))
}

/// What downloading `area` would fetch, from the newest map build.
#[tauri::command]
pub async fn maps_plan(state: tauri::State<'_, Maps>, area: Area) -> Result<serde_json::Value> {
    area.check()?;
    let remote = Remote::latest(None).await?;
    let plan = remote.plan(area).await?;
    let out = serde_json::json!({
        "tiles": plan.tiles.len(),
        "bytes": plan.bytes,
        "build": plan.build,
        "tooLarge": plan.bytes > MAX_BYTES,
    });
    *state.planned.lock().map_err(|e| e.to_string())? = Some((remote, plan));
    Ok(out)
}

/// Downloads `area` as the map `name`, reporting `maps-progress` events.
#[tauri::command]
pub async fn maps_download(
    app: tauri::AppHandle,
    state: tauri::State<'_, Maps>,
    name: String,
    area: Area,
) -> Result<serde_json::Value> {
    use std::sync::atomic::Ordering;
    use tauri::Emitter;
    area.check()?;
    if state.busy.swap(true, Ordering::SeqCst) {
        return Err("a map is already downloading".into());
    }
    state.cancel.store(false, Ordering::SeqCst);
    let result = async {
        let dir = maps_dir(&app)?;
        let cached = state
            .planned
            .lock()
            .map_err(|e| e.to_string())?
            .clone()
            .filter(|(_, p)| p.area == area);
        let (remote, plan) = match cached {
            Some(x) => x,
            None => {
                let r = Remote::latest(None).await?;
                let p = r.plan(area).await?;
                (r, p)
            }
        };
        let mut file = file_name(&name);
        for n in 2.. {
            if !dir.join(&file).exists() {
                break;
            }
            file = file_name(&format!("{name}-{n}"));
        }
        let out = dir.join(&file);
        let mut meta = build_metadata(&remote, &plan.header).await;
        if !meta.is_object() {
            meta = serde_json::json!({});
        }
        let created = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        meta["aether"] = serde_json::json!({
            "name": name.trim(),
            "build": plan.build,
            "area": area,
            "created": created,
        });
        let emit_app = app.clone();
        let progress = move |done: u64, total: u64| {
            let _ = emit_app.emit(
                "maps-progress",
                serde_json::json!({ "done": done, "total": total }),
            );
        };
        download(&remote, &plan, &out, meta, &progress, &state.cancel).await?;
        let local = Local::open(&out)?;
        let i = info(&local);
        let mut open = state.open.lock().map_err(|e| e.to_string())?;
        open.get_or_insert_with(Vec::new).insert(0, local);
        Ok(i)
    }
    .await;
    state.busy.store(false, Ordering::SeqCst);
    result
}

/// Stops the download in progress.
#[tauri::command]
pub fn maps_cancel(state: tauri::State<'_, Maps>) {
    state
        .cancel
        .store(true, std::sync::atomic::Ordering::SeqCst);
}

/// Deletes a downloaded map.
#[tauri::command]
pub fn maps_delete(
    app: tauri::AppHandle,
    state: tauri::State<'_, Maps>,
    file: String,
) -> Result<()> {
    if file_name(file.trim_end_matches(".pmtiles")) != file {
        return Err("not a map file name".into());
    }
    let dir = maps_dir(&app)?;
    let mut open = state.open.lock().map_err(|e| e.to_string())?;
    if let Some(v) = open.as_mut() {
        v.retain(|l| l.path.file_name().and_then(|f| f.to_str()) != Some(file.as_str()));
    }
    std::fs::remove_file(dir.join(&file)).map_err(|e| format!("{file}: {e}"))
}

/// The map tile at z/x/y from the downloaded maps, newest first. When no
/// map has that tile, the nearest lower zoom that has it: the first byte
/// says how many zooms lower (the UI enlarges it). Empty: no map here.
/// Async, so the disk reads run off the main thread.
#[tauri::command]
pub async fn map_tile(
    app: tauri::AppHandle,
    state: tauri::State<'_, Maps>,
    z: u8,
    x: u64,
    y: u64,
) -> Result<tauri::ipc::Response> {
    if z > 24 || x >> z != 0 || y >> z != 0 {
        return Err("no such tile".into());
    }
    let mut open = state.open.lock().map_err(|e| e.to_string())?;
    if open.is_none() {
        *open = Some(open_all(&maps_dir(&app)?));
    }
    let locals = open.as_mut().expect("opened");
    for dz in 0..=z {
        for l in locals.iter_mut() {
            if let Ok(Some(mut t)) = l.tile(z - dz, x >> dz, y >> dz) {
                t.insert(0, dz);
                return Ok(tauri::ipc::Response::new(t));
            }
        }
    }
    Ok(tauri::ipc::Response::new(Vec::new()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_ids_follow_the_spec() {
        assert_eq!(tile_id(0, 0, 0), 0);
        assert_eq!(tile_id(1, 0, 0), 1);
        assert_eq!(tile_id(1, 0, 1), 2);
        assert_eq!(tile_id(1, 1, 1), 3);
        assert_eq!(tile_id(1, 1, 0), 4);
        assert_eq!(tile_id(2, 0, 0), 5);
        // From the reference implementation's tests.
        assert_eq!(tile_id(3, 7, 7), 63);
        // Every id at a zoom is used once.
        let mut ids: Vec<u64> = (0..8)
            .flat_map(|x| (0..8).map(move |y| tile_id(3, x, y)))
            .collect();
        ids.sort_unstable();
        assert_eq!(ids, (21..85).collect::<Vec<_>>());
    }

    #[test]
    fn directories_and_headers_round_trip() {
        let e = vec![
            Entry {
                tile_id: 0,
                offset: 0,
                length: 10,
                run_length: 1,
            },
            Entry {
                tile_id: 1,
                offset: 10,
                length: 20,
                run_length: 3,
            },
            Entry {
                tile_id: 9,
                offset: 0,
                length: 10,
                run_length: 1,
            },
            Entry {
                tile_id: 400,
                offset: 5000,
                length: 7,
                run_length: 0,
            },
        ];
        assert_eq!(decode_dir(&encode_dir(&e)).unwrap(), e);
        assert_eq!(find(&e, 2).unwrap().offset, 10);
        assert!(find(&e, 5).is_none());
        assert_eq!(find(&e, 999).unwrap().run_length, 0);
        assert!(decode_dir(&[5, 1]).is_err());
        let h = Header {
            root_offset: 127,
            max_zoom: 14,
            min_lon_e7: -850_000_000,
            center_lat_e7: 337_000_000,
            tile_type: 1,
            tile_compression: 2,
            ..Header::default()
        };
        assert_eq!(Header::parse(&h.bytes()).unwrap(), h);
        assert!(Header::parse(b"not a pmtiles file at all").is_err());
    }

    #[test]
    fn areas_cover_the_right_tiles() {
        let a = Area {
            west: -84.6,
            south: 33.5,
            east: -84.2,
            north: 33.9,
            max_zoom: 10,
        };
        a.check().unwrap();
        // Atlanta: z10 tiles x 271..272, y 409..410.
        assert_eq!(a.range(10), (271, 272, 409, 410));
        assert_eq!(a.range(0), (0, 0, 0, 0));
        assert_eq!(a.tile_count() as usize, a.tile_ids().len());
        assert!(Area { max_zoom: 16, ..a }.check().is_err());
        assert!(Area {
            west: 10.0,
            east: 5.0,
            ..a
        }
        .check()
        .is_err());
    }

    #[test]
    fn requests_merge_close_blobs_once() {
        let t = vec![(1, 0, 100), (2, 100, 50), (3, 0, 100), (4, 1_000_000, 10)];
        let r = requests(&t);
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].offset, r[0].length, r[0].blobs.len()), (0, 150, 2));
        assert_eq!((r[1].offset, r[1].length), (1_000_000, 10));
    }

    fn gz(b: &[u8]) -> Vec<u8> {
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        e.write_all(b).unwrap();
        e.finish().unwrap()
    }

    #[test]
    fn assembled_files_read_back_with_and_without_leaves() {
        for n in [5u64, 20_000] {
            let dir =
                std::env::temp_dir().join(format!("aether-maps-test-{n}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let data = dir.join("data");
            let mut d = File::create(&data).unwrap();
            let sea = gz(b"sea");
            d.write_all(&sea).unwrap();
            let mut tiles = vec![];
            let mut off = sea.len() as u64;
            for id in 0..n {
                if id % 3 == 0 {
                    tiles.push((id, 0, sea.len() as u32)); // shared blob
                } else {
                    let b = gz(format!("tile {id}").as_bytes());
                    d.write_all(&b).unwrap();
                    tiles.push((id, off, b.len() as u32));
                    off += b.len() as u64;
                }
            }
            drop(d);
            let out = dir.join("t.pmtiles");
            let h = Header {
                tile_type: 1,
                tile_compression: 2,
                max_zoom: 15,
                ..Header::default()
            };
            assemble(&out, &tiles, &data, &serde_json::json!({ "name": "t" }), h).unwrap();
            let mut l = Local::open(&out).unwrap();
            assert_eq!(l.meta["name"], "t");
            assert_eq!(l.header.leaf_length > 0, n > 5, "leaves for {n}");
            for id in [0u64, 1, 2, n - 1] {
                // Back from id to z/x/y: search the zoom levels.
                let (z, x, y) = (0..=15u8)
                    .find_map(|z| {
                        let side = 1u64 << z;
                        let base = ((1u64 << (2 * u32::from(z))) - 1) / 3;
                        (id >= base && id < base + side * side).then(|| {
                            (0..side)
                                .flat_map(|x| (0..side).map(move |y| (x, y)))
                                .find(|&(x, y)| tile_id(z, x, y) == id)
                                .map(|(x, y)| (z, x, y))
                        })?
                    })
                    .unwrap();
                let want = if id % 3 == 0 {
                    b"sea".to_vec()
                } else {
                    format!("tile {id}").into_bytes()
                };
                assert_eq!(l.tile(z, x, y).unwrap(), Some(want), "id {id}");
            }
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    /// Downloads a small real area: `AETHER_MAPS_TEST=dir cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn downloads_a_real_area() {
        let dir = PathBuf::from(std::env::var("AETHER_MAPS_TEST").expect("AETHER_MAPS_TEST"));
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let r = Remote::latest(None).await.unwrap();
            for z in [12u8, 14, 15] {
                let a = Area {
                    west: -84.42,
                    south: 33.73,
                    east: -84.36,
                    north: 33.78,
                    max_zoom: z,
                };
                let p = r.plan(a).await.unwrap();
                eprintln!(
                    "z{z}: {} tiles, {} bytes, build {}",
                    p.tiles.len(),
                    p.bytes,
                    p.build
                );
            }
            // AETHER_MAPS_AREA=west,south,east,north,zoom,name
            let spec = std::env::var("AETHER_MAPS_AREA")
                .unwrap_or("-84.42,33.73,-84.36,33.78,14,atl".into());
            let f: Vec<&str> = spec.split(',').collect();
            let n = |i: usize| f[i].parse::<f64>().unwrap();
            let a = Area {
                west: n(0),
                south: n(1),
                east: n(2),
                north: n(3),
                max_zoom: f[4].parse().unwrap(),
            };
            let p = r.plan(a).await.unwrap();
            eprintln!("{spec}: {} tiles, {} bytes", p.tiles.len(), p.bytes);
            if f.get(6) == Some(&"plan") {
                return;
            }
            let out = dir.join(format!("{}.pmtiles", f[5]));
            let meta = build_metadata(&r, &p.header).await;
            let t = std::time::Instant::now();
            download(
                &r,
                &p,
                &out,
                meta,
                &|d, t| eprint!("\r{d}/{t}"),
                &Default::default(),
            )
            .await
            .unwrap();
            eprintln!("\n{:?}", t.elapsed());
            let l = Local::open(&out).unwrap();
            assert_eq!(l.header.max_zoom, a.max_zoom);
        });
    }

    #[test]
    fn file_names_are_safe() {
        assert_eq!(file_name("Atlanta / Fulton"), "Atlanta---Fulton.pmtiles");
        assert_eq!(file_name("../.."), "map.pmtiles");
    }
}

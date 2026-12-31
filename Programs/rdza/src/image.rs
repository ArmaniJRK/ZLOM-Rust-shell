//! Budowanie i weryfikacja obrazów dyskowych COLA: `cola img` i `cola iso`.
//!
//! FAT16/FAT32 oraz ISO9660 (Joliet + El Torito) powstają natywnie
//! w Rust, bez narzędzi zewnętrznych. ext4 deleguje do `mke2fs -d`
//! (e2fsprogs), bo poprawny zapis ext4 to osobny projekt; brak
//! narzędzia jest jasnym błędem z podpowiedzią instalacji, nigdy
//! cichym zastępstwem innym formatem.
//!
//! Bezpieczeństwo: źródła z symlinkami/urządzeniami/FIFO są
//! odrzucane, ekstrakcja (rdza install .img/.iso) waliduje ścieżki,
//! limity wpisów/rozmiaru i pętle łańcuchów FAT/katalogów ISO.

use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

pub const IMAGE_HELP_PL: &str = "\
OBRAZY DYSKOWE COLA (.img / .iso):
  cola img build KATALOG -o PLIK.img [--fs fat|fat16|fat32|ext4]
                 [--size 64M] [--label NAZWA] [--partitioned]
                 [--bootable] [--bootloader PLIK] [--force]
                 [--no-checksum]
  cola iso build KATALOG -o PLIK.iso [--label NAZWA]
                 [--bootable] [--boot-image PLIK] [--efi-image PLIK]
                 [--force] [--no-checksum]
  cola img verify PLIK.img [--sha256 SUMA] [--no-checksum]
  cola iso verify PLIK.iso [--sha256 SUMA] [--no-checksum]
  cola img info PLIK.img
  cola iso info PLIK.iso

img: FAT16/FAT32 natywnie w Rust (VFAT, długie nazwy), ext4 przez
mke2fs -d (e2fsprogs). --partitioned dokłada tabelę MBR (partycja
od 1 MiB), --bootable oznacza partycję aktywną i wgrywa bootloader
albo wbudowany stub; --bootloader to kod MBR (<=446 B) albo kod
sektora startowego FAT (<=420 B) / ext4 (<=1024 B).
iso: ISO9660 + Joliet natywnie w Rust; --bootable wymaga obrazu
startowego El Torito (--boot-image, BIOS) i/lub --efi-image (UEFI),
wykrywa też isolinux.bin i EFI/BOOT/*.efi w katalogu źródłowym.
build pisze PLIK.sha256 obok obrazu (chyba że --no-checksum);
verify sprawdza strukturę i sumę z --sha256 albo z pliku .sha256.
Instalacja zawartości: rdza install ./PLIK.img | ./PLIK.iso";

pub const IMAGE_HELP_EN: &str = "\
COLA DISK IMAGES (.img / .iso):
  cola img build DIR -o FILE.img [--fs fat|fat16|fat32|ext4]
                 [--size 64M] [--label NAME] [--partitioned]
                 [--bootable] [--bootloader FILE] [--force]
                 [--no-checksum]
  cola iso build DIR -o FILE.iso [--label NAME]
                 [--bootable] [--boot-image FILE] [--efi-image FILE]
                 [--force] [--no-checksum]
  cola img verify FILE.img [--sha256 SUM] [--no-checksum]
  cola iso verify FILE.iso [--sha256 SUM] [--no-checksum]
  cola img info FILE.img
  cola iso info FILE.iso

img: FAT16/FAT32 natively in Rust (VFAT long names), ext4 via
mke2fs -d (e2fsprogs). --partitioned adds an MBR table (partition
at 1 MiB), --bootable marks it active and embeds a bootloader or
the built-in stub; --bootloader is MBR code (<=446 B) or FAT
(<=420 B) / ext4 (<=1024 B) boot-sector code.
iso: ISO9660 + Joliet natively in Rust; --bootable needs an
El Torito boot image (--boot-image, BIOS) and/or --efi-image
(UEFI), and also detects isolinux.bin and EFI/BOOT/*.efi in the
source tree. build writes FILE.sha256 next to the image (unless
--no-checksum); verify checks structure and the checksum from
--sha256 or the .sha256 file. Install contents with:
rdza install ./FILE.img | ./FILE.iso";

const MAX_ENTRIES: usize = 100_000;

/// Callback ekstrakcji/weryfikacji: (sciezka wzgledna, dane, czy katalog).
type VisitFn<'a> = &'a mut dyn FnMut(&Path, &[u8], bool) -> Result<(), String>;
const MAX_TOTAL_BYTES: u64 = 8 * 1024 * 1024 * 1024;
const SECTOR: usize = 512;
const ISO_SECTOR: usize = 2048;

// ---------- drzewo źródłowe ----------

#[derive(Debug, Clone)]
struct Node {
    name: String,
    rel: PathBuf,
    is_dir: bool,
    size: u64,
    mtime: u64,
    children: Vec<Node>,
    /// Dane wirtualne (zewnętrzny obraz startowy ISO dodany do korzenia).
    inline: Option<Vec<u8>>,
}

impl Node {
    fn total_size(&self) -> u64 {
        if self.is_dir {
            self.children.iter().map(Node::total_size).sum()
        } else {
            self.size
        }
    }
    fn count(&self) -> usize {
        1 + self.children.iter().map(Node::count).sum::<usize>()
    }
    fn read(&self, source: &Path) -> Result<Vec<u8>, String> {
        if let Some(data) = &self.inline {
            return Ok(data.clone());
        }
        fs::read(source.join(&self.rel))
            .map_err(|e| format!("cannot read {}: {e}", self.rel.display()))
    }
    fn find_rel(&self, rel: &Path) -> Option<&Node> {
        if self.rel == rel {
            return Some(self);
        }
        self.children.iter().find_map(|c| c.find_rel(rel))
    }
}

fn collect_tree(source: &Path) -> Result<Node, String> {
    if !source.is_dir() {
        return Err(format!("{} is not a directory", source.display()));
    }
    fn walk(dir: &Path, rel: &Path, depth: usize, count: &mut usize) -> Result<Node, String> {
        if depth > 64 {
            return Err("source directory nesting exceeds 64 levels".into());
        }
        let meta = fs::symlink_metadata(dir).map_err(|e| e.to_string())?;
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mut node = Node {
            name: rel
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            rel: rel.to_path_buf(),
            is_dir: true,
            size: 0,
            mtime,
            children: Vec::new(),
            inline: None,
        };
        let mut entries: Vec<_> = fs::read_dir(dir)
            .map_err(|e| format!("cannot read {}: {e}", dir.display()))?
            .flatten()
            .collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            *count += 1;
            if *count > MAX_ENTRIES {
                return Err(format!("source exceeds the {MAX_ENTRIES}-entry limit"));
            }
            let path = entry.path();
            let child_rel = rel.join(entry.file_name());
            let meta = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
            let ft = meta.file_type();
            if ft.is_symlink() {
                return Err(format!(
                    "refusing symlink in image source: {}",
                    child_rel.display()
                ));
            }
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            if ft.is_dir() {
                node.children
                    .push(walk(&path, &child_rel, depth + 1, count)?);
            } else if ft.is_file() {
                node.children.push(Node {
                    name: entry.file_name().to_string_lossy().into_owned(),
                    rel: child_rel,
                    is_dir: false,
                    size: meta.len(),
                    mtime,
                    children: Vec::new(),
                    inline: None,
                });
            } else {
                return Err(format!(
                    "refusing special file in image source: {}",
                    child_rel.display()
                ));
            }
        }
        Ok(node)
    }
    let mut count = 0usize;
    let root = walk(source, Path::new(""), 0, &mut count)?;
    if root.total_size() > MAX_TOTAL_BYTES {
        return Err("source exceeds the 8 GiB image limit".into());
    }
    Ok(root)
}

// ---------- pomocnicze ----------

pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file =
        fs::File::open(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

fn parse_size(text: &str) -> Result<u64, String> {
    let text = text.trim();
    let (num, mult) = if let Some(v) = text.strip_suffix(['K', 'k']) {
        (v, 1024u64)
    } else if let Some(v) = text.strip_suffix(['M', 'm']) {
        (v, 1024 * 1024)
    } else if let Some(v) = text.strip_suffix(['G', 'g']) {
        (v, 1024 * 1024 * 1024)
    } else {
        (text, 1)
    };
    let num: u64 = num
        .trim()
        .parse()
        .map_err(|_| format!("invalid size: {text} (use e.g. 64M, 1G)"))?;
    num.checked_mul(mult)
        .ok_or_else(|| format!("size too large: {text}"))
}

fn align_up(value: u64, align: u64) -> u64 {
    value.div_ceil(align) * align
}

/// Etykieta wolumenu: wielkie litery ASCII, bez znaków specjalnych.
fn sanitize_label(label: &str, max: usize) -> Vec<u8> {
    let mut out: Vec<u8> = label
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_') {
                c.to_ascii_uppercase() as u8
            } else {
                b'_'
            }
        })
        .collect();
    out.truncate(max);
    while out.last() == Some(&b' ') {
        out.pop();
    }
    if out.is_empty() {
        out = b"COLA".to_vec();
    }
    out
}

/// Stub startowy x86: wypisuje komunikat przez BIOS i zatrzymuje CPU.
/// `org` = przesunięcie kodu w sektorze (0 = MBR, 0x3e = FAT).
fn boot_stub(org: usize) -> Vec<u8> {
    let msg = b"COLA bootable image: no bootloader installed\r\n";
    let msg_addr = 0x7c00 + org + 31;
    let mut code = vec![
        0xFA,
        0x31,
        0xC0,
        0x8E,
        0xD8,
        0x8E,
        0xC0,
        0x8E,
        0xD0,
        0xBC,
        0x00,
        0x7C,
        0xFB,
        0xBE,
        (msg_addr & 0xff) as u8,
        (msg_addr >> 8) as u8,
        0xAC,
        0x84,
        0xC0,
        0x74,
        0x06,
        0xB4,
        0x0E,
        0x31,
        0xDB,
        0xCD,
        0x10,
        0xEB,
        0xF3,
        0xF4,
        0xEB,
        0xFD,
    ];
    code.extend_from_slice(msg);
    code.push(0);
    code
}

fn write_output(path: &Path, bytes: &[u8], force: bool) -> Result<(), String> {
    if path.exists() && !force {
        return Err(format!(
            "{} already exists (use --force to overwrite)",
            path.display()
        ));
    }
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension(format!(
        "{}.tmp-cola",
        path.extension()
            .map(|e| e.to_string_lossy().into_owned())
            .unwrap_or_default()
    ));
    fs::write(&tmp, bytes).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

fn write_checksum_sidecar(path: &Path) -> Result<String, String> {
    let sum = sha256_file(path)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let sidecar = PathBuf::from(format!("{}.sha256", path.display()));
    fs::write(&sidecar, format!("{sum}  {name}\n"))
        .map_err(|e| format!("cannot write {}: {e}", sidecar.display()))?;
    Ok(sum)
}

fn civil_from_unix(secs: u64) -> (i64, u32, u32, u32, u32, u32) {
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    let (h, mi, s) = (
        (rem / 3600) as u32,
        ((rem % 3600) / 60) as u32,
        (rem % 60) as u32,
    );
    // Algorytm Howarda Hinnanta (civil_from_days).
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d, h, mi, s)
}

fn dos_datetime(secs: u64) -> (u16, u16) {
    let (y, m, d, h, mi, s) = civil_from_unix(secs);
    let y = y.clamp(1980, 2107) as u16;
    let date = ((y - 1980) << 9) | ((m as u16) << 5) | d as u16;
    let time = ((h as u16) << 11) | ((mi as u16) << 5) | (s as u16 / 2);
    (date, time)
}

fn put16(buf: &mut [u8], off: usize, v: u16) {
    buf[off..off + 2].copy_from_slice(&v.to_le_bytes());
}
fn put32(buf: &mut [u8], off: usize, v: u32) {
    buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
}
fn get16(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}
fn get32(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

// ---------- FAT16/FAT32 ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FatKind {
    Fat16,
    Fat32,
}

struct FatGeom {
    kind: FatKind,
    total_sectors: u32,
    sectors_per_cluster: u32,
    reserved: u32,
    fat_sectors: u32,
    root_entries: u32,
    clusters: u32,
}

fn fat_geometry(kind: FatKind, size: u64) -> Result<FatGeom, String> {
    let total_sectors = (size / SECTOR as u64) as u32;
    let spc: u32 = match kind {
        FatKind::Fat16 => {
            if size <= 128 * 1024 * 1024 {
                2
            } else if size <= 512 * 1024 * 1024 {
                8
            } else {
                32
            }
        }
        FatKind::Fat32 => {
            if size <= 256 * 1024 * 1024 {
                1
            } else if size <= 1024 * 1024 * 1024 {
                4
            } else {
                8
            }
        }
    };
    let reserved = if kind == FatKind::Fat32 { 32 } else { 1 };
    let root_entries = if kind == FatKind::Fat32 { 0 } else { 512 };
    let root_sectors = root_entries * 32 / SECTOR as u32;
    let entry_bytes = if kind == FatKind::Fat32 { 4 } else { 2 };
    let mut fat_sectors = 1u32;
    for _ in 0..16 {
        let data = total_sectors
            .checked_sub(reserved + 2 * fat_sectors + root_sectors)
            .ok_or("image size too small for FAT")?;
        let clusters = data / spc;
        let needed = ((clusters + 2) * entry_bytes).div_ceil(SECTOR as u32);
        if needed == fat_sectors {
            break;
        }
        fat_sectors = needed;
    }
    let data_sectors = total_sectors
        .checked_sub(reserved + 2 * fat_sectors + root_sectors)
        .ok_or("image size too small for FAT")?;
    let clusters = data_sectors / spc;
    match kind {
        FatKind::Fat16 if !(4085..=65524).contains(&clusters) => {
            return Err(format!(
                "FAT16 needs 4085..=65524 clusters, this size gives {clusters}; use --size 16M..2G or --fs fat32"
            ));
        }
        FatKind::Fat32 if clusters < 65525 => {
            return Err(format!(
                "FAT32 needs at least 65525 clusters, this size gives {clusters}; use --size 64M or more"
            ));
        }
        _ => {}
    }
    Ok(FatGeom {
        kind,
        total_sectors,
        sectors_per_cluster: spc,
        reserved,
        fat_sectors,
        root_entries,
        clusters,
    })
}

impl FatGeom {
    fn fat_offset(&self) -> usize {
        self.reserved as usize * SECTOR
    }
    fn root_offset(&self) -> usize {
        (self.reserved + 2 * self.fat_sectors) as usize * SECTOR
    }
    fn data_offset(&self) -> usize {
        self.root_offset() + self.root_entries as usize * 32
    }
    fn cluster_offset(&self, cluster: u32) -> usize {
        self.data_offset() + (cluster as usize - 2) * self.sectors_per_cluster as usize * SECTOR
    }
    fn cluster_bytes(&self) -> usize {
        self.sectors_per_cluster as usize * SECTOR
    }
}

/// Nazwa 8.3 z unikalnością w katalogu; zwraca (wpis 11 B, czy LFN potrzebny).
fn short_name(name: &str, is_dir: bool, used: &mut BTreeSet<[u8; 11]>) -> ([u8; 11], bool) {
    let upper = name.to_ascii_uppercase();
    let (stem, ext) = match upper.rsplit_once('.') {
        Some((s, e)) if !is_dir && !s.is_empty() => (s.to_string(), e.to_string()),
        _ => (upper.clone(), String::new()),
    };
    let clean = |s: &str, max: usize| -> Vec<u8> {
        s.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || "$%'-_@~`!(){}^#&".contains(c) {
                    c as u8
                } else {
                    b'_'
                }
            })
            .take(max)
            .collect()
    };
    let exact = name == upper
        && stem.len() <= 8
        && ext.len() <= 3
        && clean(&stem, 8) == stem.as_bytes()
        && clean(&ext, 3) == ext.as_bytes()
        && !stem.is_empty();
    let mut counter = 1u32;
    loop {
        let stem_part = if exact && counter == 1 {
            clean(&stem, 8)
        } else {
            let suffix = format!("~{counter}");
            let mut base = clean(&stem, 8usize.saturating_sub(suffix.len()));
            if base.is_empty() {
                base = b"FILE".to_vec();
            }
            base.extend_from_slice(suffix.as_bytes());
            base
        };
        let mut entry = [b' '; 11];
        entry[..stem_part.len()].copy_from_slice(&stem_part);
        let ext_part = clean(&ext, 3);
        entry[8..8 + ext_part.len()].copy_from_slice(&ext_part);
        if used.insert(entry) {
            return (entry, !exact);
        }
        counter += 1;
    }
}

fn lfn_checksum(short: &[u8; 11]) -> u8 {
    let mut sum: u8 = 0;
    for &b in short {
        sum = ((sum & 1) << 7).wrapping_add(sum >> 1).wrapping_add(b);
    }
    sum
}

fn lfn_entries(name: &str, short: &[u8; 11]) -> Vec<[u8; 32]> {
    let units: Vec<u16> = name.encode_utf16().collect();
    let chunks = units.len().div_ceil(13).max(1);
    let checksum = lfn_checksum(short);
    let mut out = Vec::new();
    for idx in (0..chunks).rev() {
        let mut e = [0u8; 32];
        e[0] = (idx + 1) as u8 | if idx == chunks - 1 { 0x40 } else { 0 };
        e[11] = 0x0F;
        e[13] = checksum;
        let positions: Vec<usize> = (1..11)
            .step_by(2)
            .chain((14..26).step_by(2))
            .chain((28..32).step_by(2))
            .collect();
        for (slot, pos) in positions.iter().enumerate() {
            let unit_idx = idx * 13 + slot;
            let value: u16 = if unit_idx < units.len() {
                units[unit_idx]
            } else if unit_idx == units.len() {
                0x0000
            } else {
                0xFFFF
            };
            put16(&mut e, *pos, value);
        }
        out.push(e);
    }
    out
}

struct FatBuilder {
    image: Vec<u8>,
    geom: FatGeom,
    fat: Vec<u32>,
    next: u32,
    source: PathBuf,
}

impl FatBuilder {
    fn alloc(&mut self, data: &[u8]) -> Result<u32, String> {
        if data.is_empty() {
            return Ok(0);
        }
        let cluster_bytes = self.geom.cluster_bytes();
        let needed = data.len().div_ceil(cluster_bytes) as u32;
        let first = self.next;
        if first + needed - 2 > self.geom.clusters {
            return Err("image too small for source contents; increase --size".into());
        }
        let eof = if self.geom.kind == FatKind::Fat32 {
            0x0FFF_FFFF
        } else {
            0xFFFF
        };
        for i in 0..needed {
            let cluster = first + i;
            self.fat[cluster as usize] = if i + 1 == needed { eof } else { cluster + 1 };
            let off = self.geom.cluster_offset(cluster);
            let start = i as usize * cluster_bytes;
            let end = (start + cluster_bytes).min(data.len());
            self.image[off..off + (end - start)].copy_from_slice(&data[start..end]);
        }
        self.next += needed;
        Ok(first)
    }

    /// Alokuje dzieci, buduje wpisy katalogu; zwraca (dane katalogu).
    fn build_dir(
        &mut self,
        node: &Node,
        parent_cluster: u32,
        is_root: bool,
        root_cluster: u32,
    ) -> Result<(Vec<u8>, Vec<u32>), String> {
        // Najpierw dzieci (pliki i podkatalogi), potem własny katalog.
        let mut child_clusters: Vec<u32> = Vec::new();
        for child in &node.children {
            if child.is_dir {
                // Katalog dziecka budujemy z placeholderem rodzica;
                // cluster rodzica znamy dopiero po alokacji własnego
                // katalogu, więc .. poprawiamy po fakcie (patch list).
                let (data, grandchild_dirs) =
                    self.build_dir(child, u32::MAX, false, root_cluster)?;
                let cluster = self.alloc(&data)?;
                self.patch_dotdot(cluster, node, is_root, root_cluster);
                // Wnuki: ich ".." wskazuje katalog dziecka.
                for grandchild in grandchild_dirs {
                    let off = self.geom.cluster_offset(grandchild);
                    put16(&mut self.image, off + 32 + 20, (cluster >> 16) as u16);
                    put16(&mut self.image, off + 32 + 26, cluster as u16);
                }
                child_clusters.push(cluster);
            } else {
                let data = child.read(&self.source)?;
                child_clusters.push(self.alloc(&data)?);
            }
        }
        let mut out: Vec<u8> = Vec::new();
        let mut used: BTreeSet<[u8; 11]> = BTreeSet::new();
        if !is_root {
            for (label, cluster) in [(".", 0u32), ("..", parent_cluster)] {
                let mut e = [b' '; 32];
                e[..label.len()].copy_from_slice(label.as_bytes());
                e[11] = 0x10;
                let cluster = if label == ".." && cluster == u32::MAX {
                    0
                } else {
                    cluster
                };
                put16(&mut e, 20, (cluster >> 16) as u16);
                put16(&mut e, 26, cluster as u16);
                let (date, time) = dos_datetime(node.mtime);
                put16(&mut e, 14, time);
                put16(&mut e, 16, date);
                put16(&mut e, 22, time);
                put16(&mut e, 24, date);
                out.extend_from_slice(&e);
            }
        }
        for (child, &cluster) in node.children.iter().zip(&child_clusters) {
            let (short, needs_lfn) = short_name(&child.name, child.is_dir, &mut used);
            if needs_lfn {
                for entry in lfn_entries(&child.name, &short) {
                    out.extend_from_slice(&entry);
                }
            }
            let mut e = [0u8; 32];
            e[..11].copy_from_slice(&short);
            e[11] = if child.is_dir { 0x10 } else { 0x20 };
            let (date, time) = dos_datetime(child.mtime);
            put16(&mut e, 14, time);
            put16(&mut e, 16, date);
            put16(&mut e, 18, date);
            put16(&mut e, 20, (cluster >> 16) as u16);
            put16(&mut e, 22, time);
            put16(&mut e, 24, date);
            put16(&mut e, 26, cluster as u16);
            put32(&mut e, 28, if child.is_dir { 0 } else { child.size as u32 });
            out.extend_from_slice(&e);
        }
        let dir_clusters: Vec<u32> = node
            .children
            .iter()
            .zip(&child_clusters)
            .filter(|(c, _)| c.is_dir)
            .map(|(_, &cluster)| cluster)
            .collect();
        Ok((out, dir_clusters))
    }

    fn patch_dotdot(
        &mut self,
        cluster: u32,
        _parent: &Node,
        parent_is_root: bool,
        root_cluster: u32,
    ) {
        // Wpis ".." jest drugim wpisem katalogu dziecka; "." pierwszy.
        // Cluster samego katalogu dziecka wpisujemy w "."; rodzica
        // znamy tylko dla korzenia (0 dla FAT16, root_cluster FAT32),
        // dla głębszych poziomów poprawia go wywołujący wyżej przez
        // ten sam mechanizm, gdy pozna własny cluster.
        let off = self.geom.cluster_offset(cluster);
        put16(&mut self.image, off + 20, (cluster >> 16) as u16);
        put16(&mut self.image, off + 26, cluster as u16);
        if parent_is_root {
            let parent = if self.geom.kind == FatKind::Fat32 {
                root_cluster
            } else {
                0
            };
            put16(&mut self.image, off + 32 + 20, (parent >> 16) as u16);
            put16(&mut self.image, off + 32 + 26, parent as u16);
        }
    }
}

fn build_fat(
    source: &Path,
    root: &Node,
    kind: FatKind,
    size: u64,
    label: &[u8],
    hidden_sectors: u32,
    boot_code: Option<&[u8]>,
) -> Result<Vec<u8>, String> {
    let geom = fat_geometry(kind, size)?;
    let mut builder = FatBuilder {
        image: vec![0u8; size as usize],
        fat: vec![0; (geom.clusters + 2) as usize],
        geom,
        next: 2,
        source: source.to_path_buf(),
    };
    // Zarezerwowane wpisy FAT.
    builder.fat[0] = if kind == FatKind::Fat32 {
        0x0FFF_FFF8
    } else {
        0xFFF8
    };
    builder.fat[1] = if kind == FatKind::Fat32 {
        0x0FFF_FFFF
    } else {
        0xFFFF
    };
    let root_cluster = if kind == FatKind::Fat32 { 2 } else { 0 };
    if kind == FatKind::Fat32 {
        builder.next = 3; // cluster 2 = katalog główny
    }
    let (mut root_data, _root_dirs) = builder.build_dir(root, 0, true, root_cluster)?;
    // Etykieta wolumenu jako pierwszy wpis korzenia.
    let mut label_entry = [b' '; 32];
    label_entry[..label.len().min(11)].copy_from_slice(&label[..label.len().min(11)]);
    label_entry[11] = 0x08;
    let mut with_label = label_entry.to_vec();
    with_label.extend_from_slice(&root_data);
    root_data = with_label;
    // Popraw ".." bezpośrednich podkatalogów korzenia.
    // (build_dir już to zrobił przez patch_dotdot z parent_is_root.)
    if kind == FatKind::Fat32 {
        let cluster_bytes = builder.geom.cluster_bytes();
        let needed = root_data.len().div_ceil(cluster_bytes) as u32;
        // Root musi zaczynać się od clustera 2; dzieci alokowano od 3,
        // więc root może zająć tylko cluster 2. Dla ogromnego korzenia
        // dokładamy łańcuch na końcu alokacji.
        if needed > 1 {
            let extra_first = builder.next;
            if extra_first + (needed - 1) - 2 > builder.geom.clusters {
                return Err("image too small for source contents; increase --size".into());
            }
            builder.fat[2] = extra_first;
            for i in 0..needed - 1 {
                let cluster = extra_first + i;
                builder.fat[cluster as usize] = if i + 2 == needed {
                    0x0FFF_FFFF
                } else {
                    cluster + 1
                };
            }
            builder.next += needed - 1;
            let mut written = 0usize;
            let mut cluster = 2u32;
            loop {
                let off = builder.geom.cluster_offset(cluster);
                let chunk = cluster_bytes.min(root_data.len() - written);
                builder.image[off..off + chunk]
                    .copy_from_slice(&root_data[written..written + chunk]);
                written += chunk;
                if written >= root_data.len() {
                    break;
                }
                cluster = builder.fat[cluster as usize];
            }
        } else {
            builder.fat[2] = 0x0FFF_FFFF;
            let off = builder.geom.cluster_offset(2);
            builder.image[off..off + root_data.len()].copy_from_slice(&root_data);
        }
    } else {
        let capacity = builder.geom.root_entries as usize * 32;
        if root_data.len() > capacity {
            return Err("too many entries in root directory for FAT16".into());
        }
        let off = builder.geom.root_offset();
        builder.image[off..off + root_data.len()].copy_from_slice(&root_data);
    }
    // Tablice FAT (dwie kopie).
    for copy in 0..2 {
        let base = builder.geom.fat_offset() + copy * builder.geom.fat_sectors as usize * SECTOR;
        for (i, &value) in builder.fat.iter().enumerate() {
            if kind == FatKind::Fat32 {
                put32(&mut builder.image, base + i * 4, value);
            } else {
                put16(&mut builder.image, base + i * 2, value as u16);
            }
        }
    }
    // Sektor startowy / BPB.
    let img = &mut builder.image;
    img[0] = 0xEB;
    img[1] = 0x58;
    img[2] = 0x90;
    img[3..11].copy_from_slice(b"COLA    ");
    put16(img, 11, SECTOR as u16);
    img[13] = builder.geom.sectors_per_cluster as u8;
    put16(img, 14, builder.geom.reserved as u16);
    img[16] = 2; // kopie FAT
    put16(img, 17, builder.geom.root_entries as u16);
    if builder.geom.total_sectors < 65536 {
        put16(img, 19, builder.geom.total_sectors as u16);
    } else {
        put32(img, 32, builder.geom.total_sectors);
    }
    img[21] = 0xF8; // dysk twardy
    if kind == FatKind::Fat16 {
        put16(img, 22, builder.geom.fat_sectors as u16);
    }
    put16(img, 24, 63);
    put16(img, 26, 255);
    put32(img, 28, hidden_sectors);
    if kind == FatKind::Fat32 {
        put32(img, 36, builder.geom.fat_sectors);
        put16(img, 40, 0);
        put16(img, 42, 0);
        put32(img, 44, 2); // root cluster
        put16(img, 48, 1); // FSInfo
        put16(img, 50, 6); // backup boot sector
        img[64] = 0x80;
        img[66] = 0x29;
        put32(img, 67, 0xC01A_2026);
        img[71..82].copy_from_slice(b"           ");
        img[71..71 + label.len().min(11)].copy_from_slice(&label[..label.len().min(11)]);
        img[82..90].copy_from_slice(b"FAT32   ");
        // FSInfo
        put32(img, SECTOR, 0x4161_5252);
        put32(img, SECTOR + 484, 0x6141_7272);
        let free = builder.geom.clusters + 2 - builder.next;
        put32(img, SECTOR + 488, free);
        put32(img, SECTOR + 492, builder.next);
        put32(img, SECTOR + 508, 0xAA55_0000);
        img[SECTOR + 510] = 0x55;
        img[SECTOR + 511] = 0xAA;
    } else {
        img[36] = 0x80;
        img[38] = 0x29;
        put32(img, 39, 0xC01A_2026);
        img[43..54].copy_from_slice(b"           ");
        img[43..43 + label.len().min(11)].copy_from_slice(&label[..label.len().min(11)]);
        img[54..62].copy_from_slice(b"FAT16   ");
    }
    if let Some(code) = boot_code {
        if code.len() > 420 {
            return Err(format!("FAT boot code is {} bytes, max 420", code.len()));
        }
        img[0x3E..0x3E + code.len()].copy_from_slice(code);
    }
    img[510] = 0x55;
    img[511] = 0xAA;
    if kind == FatKind::Fat32 {
        // Kopia zapasowa sektora startowego (sektor 6).
        let boot: Vec<u8> = img[..SECTOR].to_vec();
        img[6 * SECTOR..7 * SECTOR].copy_from_slice(&boot);
    }
    Ok(builder.image)
}

// ---------- MBR / ext4 / budowanie .img ----------

fn wrap_mbr(
    partition: &[u8],
    total_size: u64,
    part_type: u8,
    bootable: bool,
    boot_code: Option<&[u8]>,
) -> Result<Vec<u8>, String> {
    let start_lba: u32 = 2048; // 1 MiB
    let part_sectors = (partition.len() / SECTOR) as u32;
    if total_size < (start_lba as u64 + part_sectors as u64) * SECTOR as u64 {
        return Err("image size too small for partition".into());
    }
    let mut image = vec![0u8; total_size as usize];
    let code = match boot_code {
        Some(code) => {
            if code.len() > 446 {
                return Err(format!("MBR boot code is {} bytes, max 446", code.len()));
            }
            code.to_vec()
        }
        None if bootable => boot_stub(0),
        None => Vec::new(),
    };
    image[..code.len()].copy_from_slice(&code);
    let entry = 446;
    image[entry] = if bootable { 0x80 } else { 0x00 };
    image[entry + 1] = 0x00;
    image[entry + 2] = 0x02;
    image[entry + 3] = 0x00;
    image[entry + 4] = part_type;
    image[entry + 5] = 0xFE;
    image[entry + 6] = 0xFF;
    image[entry + 7] = 0xFF;
    put32(&mut image, entry + 8, start_lba);
    put32(&mut image, entry + 12, part_sectors);
    image[510] = 0x55;
    image[511] = 0xAA;
    let off = start_lba as usize * SECTOR;
    image[off..off + partition.len()].copy_from_slice(partition);
    Ok(image)
}

fn find_tool(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    std::env::split_paths(&path_var)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

fn build_ext4(source: &Path, size: u64, label: &[u8]) -> Result<Vec<u8>, String> {
    let mke2fs = std::env::var_os("COLA_MKE2FS")
        .map(PathBuf::from)
        .or_else(|| find_tool("mke2fs"))
        .ok_or(
            "ext4 images need mke2fs (e2fsprogs): Termux `pkg install e2fsprogs`, Debian `apt install e2fsprogs`, or set COLA_MKE2FS",
        )?;
    let tmp = std::env::temp_dir().join(format!("cola-ext4-{}.img", std::process::id()));
    let _ = fs::remove_file(&tmp);
    let label_text = String::from_utf8_lossy(label).into_owned();
    let blocks = (size / 4096).to_string();
    let status = Command::new(&mke2fs)
        .args([
            "-q",
            "-t",
            "ext4",
            "-b",
            "4096",
            "-L",
            &label_text,
            "-d",
            &source.to_string_lossy(),
            &tmp.to_string_lossy(),
            &blocks,
        ])
        .status()
        .map_err(|e| format!("cannot run mke2fs: {e}"))?;
    if !status.success() {
        let _ = fs::remove_file(&tmp);
        return Err(format!("mke2fs failed with {status}"));
    }
    let mut bytes = fs::read(&tmp).map_err(|e| e.to_string())?;
    let _ = fs::remove_file(&tmp);
    bytes.resize(size as usize, 0);
    Ok(bytes)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FsKind {
    Fat,
    Fat16,
    Fat32,
    Ext4,
}

struct ImgOpts {
    source: PathBuf,
    output: PathBuf,
    fs: FsKind,
    size: Option<u64>,
    label: String,
    partitioned: bool,
    bootable: bool,
    bootloader: Option<PathBuf>,
    force: bool,
    checksum: bool,
}

fn build_img(opts: &ImgOpts) -> Result<String, String> {
    let root = collect_tree(&opts.source)?;
    let content = root.total_size();
    let kind = match opts.fs {
        FsKind::Fat => {
            if content > 256 * 1024 * 1024 {
                FatKind::Fat32
            } else {
                FatKind::Fat16
            }
        }
        FsKind::Fat16 => FatKind::Fat16,
        FsKind::Fat32 => FatKind::Fat32,
        FsKind::Ext4 => FatKind::Fat16, // placeholder, ścieżka ext4 niżej
    };
    let min_size = match opts.fs {
        FsKind::Fat32 => 64 * 1024 * 1024,
        _ => 16 * 1024 * 1024,
    };
    let overhead = if opts.partitioned || opts.bootable {
        1024 * 1024
    } else {
        0
    };
    let auto = align_up(
        content + content / 4 + 4 * 1024 * 1024 + overhead,
        1024 * 1024,
    )
    .max(min_size + overhead);
    let size = opts.size.unwrap_or(auto);
    if size < min_size {
        return Err(format!(
            "image size {} is below the {} minimum for this filesystem",
            size, min_size
        ));
    }
    if size % (1024 * 1024) != 0 {
        return Err("image size must be a whole number of MiB".into());
    }
    let label = sanitize_label(&opts.label, 11);
    let boot_code: Option<Vec<u8>> = match &opts.bootloader {
        Some(path) => Some(
            fs::read(path)
                .map_err(|e| format!("cannot read bootloader {}: {e}", path.display()))?,
        ),
        None if opts.bootable && !opts.partitioned && opts.fs != FsKind::Ext4 => {
            Some(boot_stub(0x3E))
        }
        None if opts.bootable && !opts.partitioned => Some(boot_stub(0)),
        None => None,
    };
    let partitioned = opts.partitioned;
    // --bootable bez --partitioned: sektor startowy systemu plików.
    // --bootable z --partitioned: aktywna partycja + kod MBR.
    let part_size = if partitioned {
        size - 1024 * 1024
    } else {
        size
    };
    let partition = if opts.fs == FsKind::Ext4 {
        let mut bytes = build_ext4(&opts.source, part_size, &label)?;
        if !partitioned {
            if let Some(code) = &boot_code {
                if code.len() > 1024 {
                    return Err(format!(
                        "ext4 boot code is {} bytes, max 1024 (first block)",
                        code.len()
                    ));
                }
                bytes[..code.len()].copy_from_slice(code);
                bytes[510] = 0x55;
                bytes[511] = 0xAA;
            }
        }
        bytes
    } else {
        build_fat(
            &opts.source,
            &root,
            kind,
            part_size,
            &label,
            if partitioned { 2048 } else { 0 },
            if partitioned {
                None
            } else {
                boot_code.as_deref()
            },
        )?
    };
    let image = if partitioned {
        let part_type = match opts.fs {
            FsKind::Ext4 => 0x83,
            FsKind::Fat32 => 0x0C,
            _ => 0x06,
        };
        wrap_mbr(
            &partition,
            size,
            part_type,
            opts.bootable,
            if opts.bootable {
                boot_code.as_deref()
            } else {
                None
            },
        )?
    } else {
        partition
    };
    write_output(&opts.output, &image, opts.force)?;
    let sum = if opts.checksum {
        write_checksum_sidecar(&opts.output)?
    } else {
        sha256_file(&opts.output)?
    };
    Ok(format!(
        "{}: {} bytes, {} file(s), sha256 {sum}",
        opts.output.display(),
        image.len(),
        root.count() - 1
    ))
}

// ---------- ISO9660 + Joliet + El Torito ----------

fn iso_primary_name(name: &str, is_dir: bool, used: &mut BTreeSet<String>) -> String {
    let upper = name.to_ascii_uppercase();
    let (stem, ext) = match upper.rsplit_once('.') {
        Some((s, e)) if !is_dir && !s.is_empty() => (s.to_string(), e.to_string()),
        _ => (upper.clone(), String::new()),
    };
    let clean = |s: &str, max: usize| -> String {
        s.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .take(max)
            .collect()
    };
    let mut counter = 1u32;
    loop {
        let stem_part = if counter == 1 {
            let mut v = clean(&stem, 8);
            if v.is_empty() {
                v = "FILE".into();
            }
            v
        } else {
            let suffix = format!("~{counter}");
            format!(
                "{}{suffix}",
                clean(&stem, 8usize.saturating_sub(suffix.len()))
            )
        };
        let candidate = if is_dir {
            stem_part
        } else if ext.is_empty() {
            format!("{stem_part}.")
        } else {
            format!("{stem_part}.{}", clean(&ext, 3))
        };
        if used.insert(candidate.clone()) {
            return candidate;
        }
        counter += 1;
    }
}

fn joliet_name(name: &str, used: &mut BTreeSet<String>) -> String {
    let mut base: String = name.chars().take(64).collect();
    if base.is_empty() {
        base = "FILE".into();
    }
    if used.insert(base.clone()) {
        return base;
    }
    for counter in 2.. {
        let suffix = format!("~{counter}");
        let trimmed: String = base.chars().take(64 - suffix.len()).collect();
        let candidate = format!("{trimmed}{suffix}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
    }
    unreachable!()
}

fn iso_datetime(secs: u64) -> [u8; 7] {
    let (y, m, d, h, mi, s) = civil_from_unix(secs);
    [
        (y - 1900).clamp(0, 255) as u8,
        m as u8,
        d as u8,
        h as u8,
        mi as u8,
        s as u8,
        0,
    ]
}

fn iso_dir_record(extent: u32, size: u32, is_dir: bool, name: &[u8], mtime: u64) -> Vec<u8> {
    let name_len = name.len();
    let mut len = 33 + name_len;
    if len % 2 == 1 {
        len += 1;
    }
    let mut rec = vec![0u8; len];
    rec[0] = len as u8;
    put32(&mut rec, 2, extent);
    rec[6..10].copy_from_slice(&extent.to_be_bytes());
    put32(&mut rec, 10, size);
    rec[14..18].copy_from_slice(&size.to_be_bytes());
    rec[18..25].copy_from_slice(&iso_datetime(mtime));
    rec[25] = if is_dir { 2 } else { 0 };
    put16(&mut rec, 28, 1);
    rec[30..32].copy_from_slice(&1u16.to_be_bytes());
    rec[32] = name_len as u8;
    rec[33..33 + name_len].copy_from_slice(name);
    rec
}

struct IsoLayout {
    /// rel katalogu -> (extent, rozmiar) osobno primary i joliet.
    primary_dirs: BTreeMap<PathBuf, (u32, u32)>,
    joliet_dirs: BTreeMap<PathBuf, (u32, u32)>,
    files: BTreeMap<PathBuf, u32>,
    primary_names: BTreeMap<PathBuf, String>,
    joliet_names: BTreeMap<PathBuf, String>,
}

fn iso_names(root: &Node, layout: &mut IsoLayout) {
    fn walk(node: &Node, layout: &mut IsoLayout) {
        let mut used_p = BTreeSet::new();
        let mut used_j = BTreeSet::new();
        for child in &node.children {
            layout.primary_names.insert(
                child.rel.clone(),
                iso_primary_name(&child.name, child.is_dir, &mut used_p),
            );
            layout
                .joliet_names
                .insert(child.rel.clone(), joliet_name(&child.name, &mut used_j));
            if child.is_dir {
                walk(child, layout);
            }
        }
    }
    walk(root, layout);
}

fn iso_dir_data(
    node: &Node,
    parent: &Node,
    layout: &IsoLayout,
    joliet: bool,
    root_extent: u32,
    root_size: u32,
) -> Vec<u8> {
    let dirs = if joliet {
        &layout.joliet_dirs
    } else {
        &layout.primary_dirs
    };
    let (self_extent, self_size) = if node.rel.as_os_str().is_empty() {
        (root_extent, root_size)
    } else {
        dirs[&node.rel]
    };
    let (parent_extent, parent_size) = if parent.rel.as_os_str().is_empty() {
        (root_extent, root_size)
    } else {
        dirs[&parent.rel]
    };
    let mut out = Vec::new();
    let push = |rec: Vec<u8>, out: &mut Vec<u8>| {
        // Rekord nie może przekraczać granicy sektora.
        let pos_in_sector = out.len() % ISO_SECTOR;
        if pos_in_sector + rec.len() > ISO_SECTOR {
            out.resize(out.len() + (ISO_SECTOR - pos_in_sector), 0);
        }
        out.extend_from_slice(&rec);
    };
    push(
        iso_dir_record(self_extent, self_size, true, &[0], node.mtime),
        &mut out,
    );
    push(
        iso_dir_record(parent_extent, parent_size, true, &[1], parent.mtime),
        &mut out,
    );
    for child in &node.children {
        let (extent, size) = if child.is_dir {
            dirs[&child.rel]
        } else {
            (layout.files[&child.rel], child.size as u32)
        };
        let name_bytes: Vec<u8> = if joliet {
            layout.joliet_names[&child.rel]
                .encode_utf16()
                .flat_map(|u| u.to_be_bytes())
                .collect()
        } else {
            let base = &layout.primary_names[&child.rel];
            if child.is_dir {
                base.as_bytes().to_vec()
            } else {
                format!("{base};1").into_bytes()
            }
        };
        push(
            iso_dir_record(extent, size, child.is_dir, &name_bytes, child.mtime),
            &mut out,
        );
    }
    out
}

fn iso_path_table(root: &Node, layout: &IsoLayout, joliet: bool, big_endian: bool) -> Vec<u8> {
    // BFS: korzeń, potem katalogi w kolejności rodziców.
    let mut order: Vec<(&Node, u16)> = vec![(root, 1)];
    let mut idx = 0;
    while idx < order.len() {
        let (node, _) = order[idx];
        let parent_index = (idx + 1) as u16;
        for child in &node.children {
            if child.is_dir {
                order.push((child, parent_index));
            }
        }
        idx += 1;
    }
    let dirs = if joliet {
        &layout.joliet_dirs
    } else {
        &layout.primary_dirs
    };
    let mut out = Vec::new();
    for (node, parent_index) in order {
        let (extent, _) = dirs[&node.rel];
        let name: Vec<u8> = if node.rel.as_os_str().is_empty() {
            vec![0]
        } else if joliet {
            layout.joliet_names[&node.rel]
                .encode_utf16()
                .flat_map(|u| u.to_be_bytes())
                .collect()
        } else {
            layout.primary_names[&node.rel].as_bytes().to_vec()
        };
        out.push(name.len() as u8);
        out.push(0);
        if big_endian {
            out.extend_from_slice(&extent.to_be_bytes());
            out.extend_from_slice(&parent_index.to_be_bytes());
        } else {
            out.extend_from_slice(&extent.to_le_bytes());
            out.extend_from_slice(&parent_index.to_le_bytes());
        }
        out.extend_from_slice(&name);
        if name.len() % 2 == 1 {
            out.push(0);
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn iso_volume_descriptor(
    kind: u8,
    label: &[u8],
    total_sectors: u32,
    path_table_size: u32,
    path_l: u32,
    path_m: u32,
    root_record: &[u8],
    joliet: bool,
) -> Vec<u8> {
    let mut sec = vec![0u8; ISO_SECTOR];
    sec[0] = kind;
    sec[1..6].copy_from_slice(b"CD001");
    sec[6] = 1;
    if kind == 0 {
        // Boot record El Torito.
        sec[7..39].copy_from_slice(b"EL TORITO SPECIFICATION\0\0\0\0\0\0\0\0\0");
        return sec;
    }
    if kind == 255 {
        return sec;
    }
    // System identifier + volume identifier.
    let sys = b"COLA";
    if joliet {
        for i in 0..16 {
            sec[9 + i * 2] = b' ';
        }
        for (i, &b) in sys.iter().enumerate() {
            sec[9 + i * 2] = b;
        }
        for i in 0..16 {
            sec[41 + i * 2] = b' ';
        }
        for (i, &b) in label.iter().take(16).enumerate() {
            sec[41 + i * 2] = b;
        }
        // Escape sequences Joliet UCS-2 level 3.
        sec[88..91].copy_from_slice(b"%/E");
    } else {
        sec[8..40].fill(b' ');
        sec[40..72].fill(b' ');
        sec[8..8 + sys.len()].copy_from_slice(sys);
        sec[40..40 + label.len().min(32)].copy_from_slice(&label[..label.len().min(32)]);
    }
    put32(&mut sec, 80, total_sectors);
    sec[84..88].copy_from_slice(&total_sectors.to_be_bytes());
    put16(&mut sec, 120, 1);
    sec[122..124].copy_from_slice(&1u16.to_be_bytes());
    put16(&mut sec, 124, 1);
    sec[126..128].copy_from_slice(&1u16.to_be_bytes());
    put16(&mut sec, 128, ISO_SECTOR as u16);
    sec[130..132].copy_from_slice(&(ISO_SECTOR as u16).to_be_bytes());
    put32(&mut sec, 132, path_table_size);
    sec[136..140].copy_from_slice(&path_table_size.to_be_bytes());
    put32(&mut sec, 140, path_l);
    put32(&mut sec, 144, 0);
    sec[148..152].copy_from_slice(&path_m.to_be_bytes());
    sec[152..156].copy_from_slice(&0u32.to_be_bytes());
    sec[156..156 + root_record.len()].copy_from_slice(root_record);
    // Daty: utworzenie/modyfikacja/wygaśnięcie/skuteczność (17 B ASCII).
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (y, m, d, h, mi, s) = civil_from_unix(now);
    let stamp = format!("{y:04}{m:02}{d:02}{h:02}{mi:02}{s:02}00");
    for off in [813usize, 830] {
        sec[off..off + 16].copy_from_slice(stamp.as_bytes());
    }
    for off in [847usize, 864] {
        sec[off..off + 16].copy_from_slice(b"0000000000000000");
    }
    sec[881] = 1; // file structure version
    sec
}

struct IsoOpts {
    source: PathBuf,
    output: PathBuf,
    label: String,
    bootable: bool,
    boot_image: Option<PathBuf>,
    efi_image: Option<PathBuf>,
    force: bool,
    checksum: bool,
}

fn build_iso(opts: &IsoOpts) -> Result<String, String> {
    let mut root = collect_tree(&opts.source)?;
    // Obrazy startowe: ścieżka w drzewie albo zewnętrzny plik
    // dokładany do korzenia jako BOOT.IMG / EFIBOOT.IMG.
    let resolve_boot = |given: &Option<PathBuf>,
                        root: &mut Node,
                        fallback_name: &str|
     -> Result<Option<PathBuf>, String> {
        let Some(path) = given else { return Ok(None) };
        if let Ok(rel) = path.strip_prefix(&opts.source) {
            if root.find_rel(rel).is_some_and(|n| !n.is_dir) {
                return Ok(Some(rel.to_path_buf()));
            }
        }
        let rel_candidate = path.clone();
        if root.find_rel(&rel_candidate).is_some_and(|n| !n.is_dir) {
            return Ok(Some(rel_candidate));
        }
        let data = fs::read(path)
            .map_err(|e| format!("cannot read boot image {}: {e}", path.display()))?;
        let rel = PathBuf::from(fallback_name);
        if root.find_rel(&rel).is_some() {
            return Err(format!("{fallback_name} already exists in source"));
        }
        root.children.push(Node {
            name: fallback_name.to_string(),
            rel: rel.clone(),
            is_dir: false,
            size: data.len() as u64,
            mtime: 0,
            children: Vec::new(),
            inline: Some(data),
        });
        root.children.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(Some(rel))
    };
    let mut boot_rel = resolve_boot(&opts.boot_image, &mut root, "BOOT.IMG")?;
    let mut efi_rel = resolve_boot(&opts.efi_image, &mut root, "EFIBOOT.IMG")?;
    if opts.bootable && boot_rel.is_none() && efi_rel.is_none() {
        // Autodetekcja typowych obrazów startowych w drzewie.
        for candidate in [
            "isolinux/isolinux.bin",
            "boot/isolinux/isolinux.bin",
            "isolinux.bin",
            "boot/grub/i386-pc/eltorito.img",
        ] {
            if root
                .find_rel(Path::new(candidate))
                .is_some_and(|n| !n.is_dir)
            {
                boot_rel = Some(PathBuf::from(candidate));
                break;
            }
        }
        for candidate in [
            "EFI/BOOT/BOOTX64.EFI",
            "efi/boot/bootx64.efi",
            "EFI/boot/bootx64.efi",
        ] {
            if root
                .find_rel(Path::new(candidate))
                .is_some_and(|n| !n.is_dir)
            {
                efi_rel = Some(PathBuf::from(candidate));
                break;
            }
        }
        if boot_rel.is_none() && efi_rel.is_none() {
            return Err(
                "cola iso --bootable needs --boot-image FILE (BIOS El Torito) and/or --efi-image FILE (UEFI); none found in source tree"
                    .into(),
            );
        }
    }
    let bootable = boot_rel.is_some() || efi_rel.is_some();
    let label = sanitize_label(&opts.label, 32);

    let mut layout = IsoLayout {
        primary_dirs: BTreeMap::new(),
        joliet_dirs: BTreeMap::new(),
        files: BTreeMap::new(),
        primary_names: BTreeMap::new(),
        joliet_names: BTreeMap::new(),
    };
    iso_names(&root, &mut layout);

    // Rozmiary katalogów (niezależne od extentów): placeholdery.
    fn dir_rels(node: &Node, out: &mut Vec<PathBuf>) {
        out.push(node.rel.clone());
        for child in &node.children {
            if child.is_dir {
                dir_rels(child, out);
            }
        }
    }
    let mut dirs = Vec::new();
    dir_rels(&root, &mut dirs);
    for rel in &dirs {
        layout.primary_dirs.insert(rel.clone(), (0, 0));
        layout.joliet_dirs.insert(rel.clone(), (0, 0));
    }
    fn file_rels(node: &Node, out: &mut Vec<(PathBuf, u64)>) {
        for child in &node.children {
            if child.is_dir {
                file_rels(child, out);
            } else {
                out.push((child.rel.clone(), child.size));
            }
        }
    }
    let mut files = Vec::new();
    file_rels(&root, &mut files);
    for (rel, _) in &files {
        layout.files.insert(rel.clone(), 0);
    }
    // Rozmiar danych katalogu liczymy z placeholderami (długości stałe).
    let dir_size = |node: &Node, parent: &Node, layout: &IsoLayout, joliet: bool| -> u32 {
        align_up(
            iso_dir_data(node, parent, layout, joliet, 0, 0).len() as u64,
            ISO_SECTOR as u64,
        ) as u32
    };
    fn find<'a>(root: &'a Node, rel: &Path) -> &'a Node {
        if rel.as_os_str().is_empty() {
            return root;
        }
        root.find_rel(rel).expect("dir rel from tree")
    }
    let mut primary_sizes: BTreeMap<PathBuf, u32> = BTreeMap::new();
    let mut joliet_sizes: BTreeMap<PathBuf, u32> = BTreeMap::new();
    for rel in &dirs {
        let node = find(&root, rel);
        let parent = rel.parent().map(|p| find(&root, p)).unwrap_or(&root);
        primary_sizes.insert(rel.clone(), dir_size(node, parent, &layout, false));
        joliet_sizes.insert(rel.clone(), dir_size(node, parent, &layout, true));
    }
    let path_table_len = |joliet: bool| -> u32 {
        align_up(
            iso_path_table(&root, &layout, joliet, false).len() as u64,
            ISO_SECTOR as u64,
        ) as u32
    };
    // Układ: 16 system + PVD + SVD + [boot] + terminator +
    // path tables (P-L, P-M, J-L, J-M) + katalogi P + katalogi J +
    // [katalog startowy] + pliki.
    let descriptor_sectors = if bootable { 4 } else { 3 };
    let mut next_sector: u32 = 16 + descriptor_sectors;
    let p_path_l = next_sector;
    next_sector += path_table_len(false) / ISO_SECTOR as u32;
    let p_path_m = next_sector;
    next_sector += path_table_len(false) / ISO_SECTOR as u32;
    let j_path_l = next_sector;
    next_sector += path_table_len(true) / ISO_SECTOR as u32;
    let j_path_m = next_sector;
    next_sector += path_table_len(true) / ISO_SECTOR as u32;
    for rel in &dirs {
        let size = primary_sizes[rel];
        layout.primary_dirs.insert(rel.clone(), (next_sector, size));
        next_sector += size / ISO_SECTOR as u32;
    }
    for rel in &dirs {
        let size = joliet_sizes[rel];
        layout.joliet_dirs.insert(rel.clone(), (next_sector, size));
        next_sector += size / ISO_SECTOR as u32;
    }
    let boot_catalog_sector = if bootable {
        let s = next_sector;
        next_sector += 1;
        Some(s)
    } else {
        None
    };
    for (rel, size) in &files {
        layout.files.insert(rel.clone(), next_sector);
        next_sector += align_up(*size, ISO_SECTOR as u64) as u32 / ISO_SECTOR as u32;
        if *size == 0 {
            // Pusty plik: extent wskazuje bieżący sektor, bez alokacji.
        }
    }
    let total_sectors = next_sector;
    let mut image = vec![0u8; total_sectors as usize * ISO_SECTOR];
    let root_p = layout.primary_dirs[&PathBuf::new()];
    let root_j = layout.joliet_dirs[&PathBuf::new()];
    let pvd = iso_volume_descriptor(
        1,
        &label,
        total_sectors,
        iso_path_table(&root, &layout, false, false).len() as u32,
        p_path_l,
        p_path_m,
        &iso_dir_record(root_p.0, root_p.1, true, &[0], root.mtime),
        false,
    );
    image[16 * ISO_SECTOR..17 * ISO_SECTOR].copy_from_slice(&pvd);
    let svd = iso_volume_descriptor(
        2,
        &label,
        total_sectors,
        iso_path_table(&root, &layout, true, false).len() as u32,
        j_path_l,
        j_path_m,
        &iso_dir_record(root_j.0, root_j.1, true, &[0], root.mtime),
        true,
    );
    image[17 * ISO_SECTOR..18 * ISO_SECTOR].copy_from_slice(&svd);
    let mut desc = 18usize;
    if bootable {
        let mut boot_rec = iso_volume_descriptor(0, &label, total_sectors, 0, 0, 0, &[], false);
        put32(&mut boot_rec, 71, boot_catalog_sector.unwrap());
        image[desc * ISO_SECTOR..(desc + 1) * ISO_SECTOR].copy_from_slice(&boot_rec);
        desc += 1;
    }
    let term = iso_volume_descriptor(255, &label, total_sectors, 0, 0, 0, &[], false);
    image[desc * ISO_SECTOR..(desc + 1) * ISO_SECTOR].copy_from_slice(&term);
    // Path tables.
    for (sector, joliet, big) in [
        (p_path_l, false, false),
        (p_path_m, false, true),
        (j_path_l, true, false),
        (j_path_m, true, true),
    ] {
        let table = iso_path_table(&root, &layout, joliet, big);
        let off = sector as usize * ISO_SECTOR;
        image[off..off + table.len()].copy_from_slice(&table);
    }
    // Katalogi.
    for rel in &dirs {
        let node = find(&root, rel);
        let parent = rel.parent().map(|p| find(&root, p)).unwrap_or(&root);
        for joliet in [false, true] {
            let (extent, size) = if joliet {
                layout.joliet_dirs[rel]
            } else {
                layout.primary_dirs[rel]
            };
            let (root_extent, root_size) = if joliet { root_j } else { root_p };
            let data = iso_dir_data(node, parent, &layout, joliet, root_extent, root_size);
            let off = extent as usize * ISO_SECTOR;
            image[off..off + data.len()].copy_from_slice(&data);
            let _ = size;
        }
    }
    // Pliki.
    for (rel, _) in &files {
        let node = root.find_rel(rel).expect("file rel from tree");
        let data = node.read(&opts.source)?;
        let off = layout.files[rel] as usize * ISO_SECTOR;
        image[off..off + data.len()].copy_from_slice(&data);
    }
    // Katalog startowy El Torito.
    if let Some(catalog_sector) = boot_catalog_sector {
        let mut catalog = vec![0u8; ISO_SECTOR];
        // Wpis walidacyjny.
        catalog[0] = 1;
        catalog[1] = 0x00; // x86
        catalog[30] = 0x55;
        catalog[31] = 0xAA;
        let mut sum: u16 = 0;
        for i in (0..32).step_by(2) {
            sum = sum.wrapping_add(get16(&catalog, i));
        }
        put16(&mut catalog, 28, 0u16.wrapping_sub(sum));
        let mut entry_off = 32usize;
        let write_entry = |catalog: &mut Vec<u8>, entry_off: usize, rel: &Path| {
            let node = root.find_rel(rel).expect("boot rel");
            let size = node.size;
            let emulation = match size {
                1_228_800 => 1,
                1_474_560 => 2,
                2_949_120 => 3,
                _ => 0,
            };
            catalog[entry_off] = 0x88;
            catalog[entry_off + 1] = emulation;
            let sectors = if emulation == 0 {
                ((size.div_ceil(512)).min(0xFFFF)) as u16
            } else {
                1
            };
            put16(catalog, entry_off + 6, sectors);
            put32(catalog, entry_off + 8, layout.files[rel]);
        };
        if let Some(rel) = &boot_rel {
            write_entry(&mut catalog, entry_off, rel);
            entry_off += 32;
        }
        if let Some(rel) = &efi_rel {
            // Nagłówek sekcji EFI + wpis.
            catalog[entry_off] = 0x91;
            catalog[entry_off + 1] = 0xEF;
            put16(&mut catalog, entry_off + 2, 1);
            entry_off += 32;
            write_entry(&mut catalog, entry_off, rel);
        }
        let off = catalog_sector as usize * ISO_SECTOR;
        image[off..off + ISO_SECTOR].copy_from_slice(&catalog);
    }
    write_output(&opts.output, &image, opts.force)?;
    let sum = if opts.checksum {
        write_checksum_sidecar(&opts.output)?
    } else {
        sha256_file(&opts.output)?
    };
    Ok(format!(
        "{}: {} bytes, {} file(s){}, sha256 {sum}",
        opts.output.display(),
        image.len(),
        root.count() - 1,
        if bootable {
            ", bootable (El Torito)"
        } else {
            ""
        }
    ))
}

// ---------- weryfikacja / info / ekstrakcja ----------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageKind {
    Fat16,
    Fat32,
    Ext4,
    Iso9660,
    MbrFat16,
    MbrFat32,
    MbrExt4,
}

impl ImageKind {
    pub fn describe(&self) -> &'static str {
        match self {
            ImageKind::Fat16 => "FAT16",
            ImageKind::Fat32 => "FAT32",
            ImageKind::Ext4 => "ext4",
            ImageKind::Iso9660 => "ISO9660",
            ImageKind::MbrFat16 => "MBR+FAT16",
            ImageKind::MbrFat32 => "MBR+FAT32",
            ImageKind::MbrExt4 => "MBR+ext4",
        }
    }
}

fn fat_kind_at(bytes: &[u8], off: usize) -> Option<ImageKind> {
    if bytes.len() < off + SECTOR || bytes[off + 510] != 0x55 || bytes[off + 511] != 0xAA {
        return None;
    }
    if get16(bytes, off + 11) != 512 || bytes[off + 16] == 0 {
        return None;
    }
    let root_entries = get16(bytes, off + 17);
    let fat16_sectors = get16(bytes, off + 22);
    if root_entries == 0 && fat16_sectors == 0 && &bytes[off + 82..off + 87] == b"FAT32" {
        Some(ImageKind::Fat32)
    } else if root_entries > 0 && fat16_sectors > 0 {
        Some(ImageKind::Fat16)
    } else {
        None
    }
}

fn ext4_at(bytes: &[u8], off: usize) -> bool {
    bytes.len() >= off + 1082 && get16(bytes, off + 1080) == 0xEF53
}

/// Partycja 1 z MBR: (offset, typ, aktywna).
fn mbr_partition(bytes: &[u8]) -> Option<(usize, u8, bool)> {
    if bytes.len() < SECTOR || bytes[510] != 0x55 || bytes[511] != 0xAA {
        return None;
    }
    let entry = 446;
    let part_type = bytes[entry + 4];
    let start = get32(bytes, entry + 8) as usize;
    let sectors = get32(bytes, entry + 12) as usize;
    if part_type == 0 || start == 0 || sectors == 0 {
        return None;
    }
    Some((start * SECTOR, part_type, bytes[entry] == 0x80))
}

pub fn detect_image(bytes: &[u8]) -> Option<ImageKind> {
    if bytes.len() > 32774 && &bytes[32769..32774] == b"CD001" {
        return Some(ImageKind::Iso9660);
    }
    if let Some((off, _, _)) = mbr_partition(bytes) {
        if ext4_at(bytes, off) {
            return Some(ImageKind::MbrExt4);
        }
        match fat_kind_at(bytes, off) {
            Some(ImageKind::Fat16) => return Some(ImageKind::MbrFat16),
            Some(ImageKind::Fat32) => return Some(ImageKind::MbrFat32),
            _ => {}
        }
    }
    if ext4_at(bytes, 0) {
        return Some(ImageKind::Ext4);
    }
    fat_kind_at(bytes, 0)
}

pub struct ImageInfo {
    pub kind: ImageKind,
    pub size: u64,
    pub label: String,
    pub bootable: bool,
    pub detail: String,
}

pub fn image_info(path: &Path) -> Result<ImageInfo, String> {
    let bytes = fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let kind = detect_image(&bytes).ok_or_else(|| {
        format!(
            "{}: unknown image format (not FAT/ext4/ISO9660)",
            path.display()
        )
    })?;
    let (label, bootable, detail) = match kind {
        ImageKind::Iso9660 => {
            let mut label = String::new();
            let mut bootable = false;
            let mut sectors = 0u32;
            for i in 16..64 {
                let off = i * ISO_SECTOR;
                if bytes.len() < off + ISO_SECTOR || &bytes[off + 1..off + 6] != b"CD001" {
                    break;
                }
                match bytes[off] {
                    1 => {
                        label = String::from_utf8_lossy(&bytes[off + 40..off + 72])
                            .trim_end_matches('\0')
                            .trim()
                            .to_string();
                        sectors = get32(&bytes, off + 80);
                    }
                    0 => bootable = true,
                    255 => break,
                    _ => {}
                }
            }
            (label, bootable, format!("{sectors} sectors of 2048 B"))
        }
        ImageKind::Ext4 | ImageKind::MbrExt4 => {
            let off = if kind == ImageKind::MbrExt4 {
                mbr_partition(&bytes).map(|(o, _, _)| o).unwrap_or(0)
            } else {
                0
            };
            let label = String::from_utf8_lossy(&bytes[off + 1144..off + 1160])
                .trim_end_matches('\0')
                .trim()
                .to_string();
            let block_size = 1024u64 << get32(&bytes, off + 1048);
            let blocks = get32(&bytes, off + 1024) as u64;
            (
                label,
                bytes.get(off + 510) == Some(&0x55) && bytes.get(off + 511) == Some(&0xAA),
                format!("block size {block_size}, {blocks} blocks"),
            )
        }
        _ => {
            let off = match kind {
                ImageKind::MbrFat16 | ImageKind::MbrFat32 => {
                    mbr_partition(&bytes).map(|(o, _, _)| o).unwrap_or(0)
                }
                _ => 0,
            };
            let label_off = if matches!(kind, ImageKind::Fat32 | ImageKind::MbrFat32) {
                off + 71
            } else {
                off + 43
            };
            let label = String::from_utf8_lossy(&bytes[label_off..label_off + 11])
                .trim()
                .to_string();
            let active = mbr_partition(&bytes).map(|(_, _, a)| a).unwrap_or(false);
            let bootable = active || bytes[off + 0x3E..off + 0x3E + 16].iter().any(|&b| b != 0);
            let clusters = {
                let reserved = get16(&bytes, off + 14) as u32;
                let fats = bytes[off + 16] as u32;
                let fat_sectors = if matches!(kind, ImageKind::Fat32 | ImageKind::MbrFat32) {
                    get32(&bytes, off + 36)
                } else {
                    get16(&bytes, off + 22) as u32
                };
                let root_sectors = get16(&bytes, off + 17) as u32 * 32 / 512;
                let total = if get16(&bytes, off + 19) != 0 {
                    get16(&bytes, off + 19) as u32
                } else {
                    get32(&bytes, off + 32)
                };
                let spc = bytes[off + 13] as u32;
                total.saturating_sub(reserved + fats * fat_sectors + root_sectors) / spc.max(1)
            };
            (label, bootable, format!("{clusters} clusters"))
        }
    };
    Ok(ImageInfo {
        kind,
        size: bytes.len() as u64,
        label,
        bootable,
        detail,
    })
}

/// Weryfikacja strukturalna + suma kontrolna. `expected`: jawna suma
/// albo None (wtedy plik .sha256 obok, jeśli istnieje).
pub fn verify_image(
    path: &Path,
    expected: Option<&str>,
    use_sidecar: bool,
) -> Result<String, String> {
    let info = image_info(path)?;
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    // Kontrole strukturalne per format.
    match info.kind {
        ImageKind::Iso9660 => {
            if bytes.len() % ISO_SECTOR != 0 {
                return Err("ISO size is not a multiple of 2048".into());
            }
            // Ekstrakcja do pamięci waliduje katalogi i extenty.
            let mut sink = Vec::new();
            iso_walk(&bytes, &mut |rel, data, is_dir| {
                if !is_dir {
                    sink.push((rel.to_path_buf(), data.len()));
                }
                Ok(())
            })?;
        }
        ImageKind::Fat16 | ImageKind::Fat32 | ImageKind::MbrFat16 | ImageKind::MbrFat32 => {
            let mut count = 0usize;
            fat_walk(&bytes, &mut |_rel, _data, _is_dir| {
                count += 1;
                Ok(())
            })?;
            if count == 0 {
                return Err("FAT image has no entries".into());
            }
        }
        ImageKind::Ext4 | ImageKind::MbrExt4 => {
            let off = if info.kind == ImageKind::MbrExt4 {
                mbr_partition(&bytes).map(|(o, _, _)| o).unwrap_or(0)
            } else {
                0
            };
            let block_size = 1024u64 << get32(&bytes, off + 1048);
            let blocks = get32(&bytes, off + 1024) as u64;
            if blocks * block_size > (bytes.len() - off) as u64 {
                return Err("ext4 superblock claims more blocks than the image holds".into());
            }
        }
    }
    let sum = sha256_file(path)?;
    let expected_owned: Option<String> = match expected {
        Some(value) => Some(value.to_ascii_lowercase()),
        None if use_sidecar => {
            let sidecar = PathBuf::from(format!("{}.sha256", path.display()));
            fs::read_to_string(&sidecar).ok().and_then(|text| {
                text.split_whitespace()
                    .next()
                    .map(|s| s.to_ascii_lowercase())
            })
        }
        None => None,
    };
    if let Some(expected) = expected_owned {
        if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("invalid SHA-256 checksum: {expected}"));
        }
        if sum != expected {
            return Err(format!(
                "SHA-256 mismatch for {}: expected {expected}, got {sum}",
                path.display()
            ));
        }
    }
    Ok(format!(
        "{}: {} OK, {} bytes, label {:?}{}, sha256 {sum}",
        path.display(),
        info.kind.describe(),
        info.size,
        info.label,
        if info.bootable { ", bootable" } else { "" }
    ))
}

fn safe_rel(rel: &Path) -> Result<PathBuf, String> {
    let mut out = PathBuf::new();
    for part in rel.components() {
        match part {
            Component::Normal(name) => out.push(name),
            Component::CurDir => {}
            _ => return Err(format!("unsafe path in image: {}", rel.display())),
        }
    }
    if out.as_os_str().is_empty() {
        return Err("empty path in image".into());
    }
    Ok(out)
}

/// Ekstrakcja zawartości obrazu do katalogu (rdza install .img/.iso).
pub fn extract_image(path: &Path, dest: &Path) -> Result<ImageKind, String> {
    let bytes = fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let kind = detect_image(&bytes).ok_or_else(|| {
        format!(
            "{}: unknown image format (not FAT/ext4/ISO9660)",
            path.display()
        )
    })?;
    fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    match kind {
        ImageKind::Iso9660 => {
            iso_walk(&bytes, &mut |rel, data, is_dir| {
                write_extracted(dest, rel, data, is_dir)
            })?;
        }
        ImageKind::Fat16 | ImageKind::Fat32 | ImageKind::MbrFat16 | ImageKind::MbrFat32 => {
            fat_walk(&bytes, &mut |rel, data, is_dir| {
                write_extracted(dest, rel, data, is_dir)
            })?;
        }
        ImageKind::Ext4 | ImageKind::MbrExt4 => {
            extract_ext4(path, &bytes, &kind, dest)?;
        }
    }
    Ok(kind)
}

fn write_extracted(dest: &Path, rel: &Path, data: &[u8], is_dir: bool) -> Result<(), String> {
    let rel = safe_rel(rel)?;
    let target = dest.join(&rel);
    if is_dir {
        fs::create_dir_all(&target).map_err(|e| e.to_string())?;
    } else {
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        if fs::symlink_metadata(&target)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            return Err(format!(
                "refusing to extract over symlink {}",
                rel.display()
            ));
        }
        fs::write(&target, data).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn extract_ext4(path: &Path, bytes: &[u8], kind: &ImageKind, dest: &Path) -> Result<(), String> {
    let debugfs = std::env::var_os("COLA_DEBUGFS")
        .map(PathBuf::from)
        .or_else(|| find_tool("debugfs"))
        .ok_or(
            "ext4 image extraction needs debugfs (e2fsprogs): Termux `pkg install e2fsprogs`, Debian `apt install e2fsprogs`",
        )?;
    // Partycjonowany obraz: wytnij partycję do pliku tymczasowego.
    let tmp;
    let image_path: &Path = if *kind == ImageKind::MbrExt4 {
        let (off, _, _) = mbr_partition(bytes).ok_or("MBR partition missing")?;
        tmp = std::env::temp_dir().join(format!("cola-ext4-part-{}.img", std::process::id()));
        fs::write(&tmp, &bytes[off..]).map_err(|e| e.to_string())?;
        &tmp
    } else {
        path
    };
    let dest_abs = fs::canonicalize(dest).map_err(|e| e.to_string())?;
    let status = Command::new(&debugfs)
        .args([
            "-R",
            &format!("rdump / {}", dest_abs.display()),
            &image_path.to_string_lossy(),
        ])
        .stdout(std::process::Stdio::null())
        .status()
        .map_err(|e| format!("cannot run debugfs: {e}"))?;
    if *kind == ImageKind::MbrExt4 {
        let _ = fs::remove_file(image_path);
    }
    if !status.success() {
        return Err(format!("debugfs rdump failed with {status}"));
    }
    // debugfs tworzy lost+found; to artefakt ext4, nie treść pakietu.
    let _ = fs::remove_dir_all(dest.join("lost+found"));
    Ok(())
}

// Czytnik FAT (VFAT LFN), z ochroną przed pętlami łańcuchów.
fn fat_walk(bytes: &[u8], visit: VisitFn<'_>) -> Result<(), String> {
    let kind = detect_image(bytes).ok_or("not a FAT image")?;
    let base = match kind {
        ImageKind::MbrFat16 | ImageKind::MbrFat32 => {
            mbr_partition(bytes).map(|(o, _, _)| o).unwrap_or(0)
        }
        _ => 0,
    };
    let fat32 = matches!(kind, ImageKind::Fat32 | ImageKind::MbrFat32);
    let spc = bytes[base + 13] as usize;
    let reserved = get16(bytes, base + 14) as usize;
    let fats = bytes[base + 16] as usize;
    let root_entries = get16(bytes, base + 17) as usize;
    let fat_sectors = if fat32 {
        get32(bytes, base + 36) as usize
    } else {
        get16(bytes, base + 22) as usize
    };
    if spc == 0 || reserved == 0 || fats == 0 || fat_sectors == 0 {
        return Err("invalid FAT BPB".into());
    }
    let fat_off = base + reserved * SECTOR;
    let root_off = fat_off + fats * fat_sectors * SECTOR;
    let data_off = root_off + root_entries * 32;
    let cluster_bytes = spc * SECTOR;
    let fat_next = |cluster: u32| -> Option<u32> {
        if fat32 {
            let off = fat_off + cluster as usize * 4;
            bytes
                .get(off..off + 4)
                .map(|_| get32(bytes, off) & 0x0FFF_FFFF)
        } else {
            let off = fat_off + cluster as usize * 2;
            bytes.get(off..off + 2).map(|_| get16(bytes, off) as u32)
        }
    };
    let eof = if fat32 { 0x0FFF_FFF8 } else { 0xFFF8 };
    let read_chain = |first: u32, size: Option<usize>| -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        let mut cluster = first;
        let mut seen = BTreeSet::new();
        while cluster >= 2 && cluster < eof {
            if !seen.insert(cluster) {
                return Err("FAT chain loop detected".into());
            }
            let off = data_off + (cluster as usize - 2) * cluster_bytes;
            let chunk = bytes
                .get(off..off + cluster_bytes)
                .ok_or("FAT cluster outside image")?;
            out.extend_from_slice(chunk);
            if out.len() as u64 > MAX_TOTAL_BYTES {
                return Err("FAT contents exceed the size limit".into());
            }
            cluster = fat_next(cluster).ok_or("FAT chain outside image")?;
        }
        if let Some(size) = size {
            out.truncate(size);
        }
        Ok(out)
    };
    fn parse_dir(
        data: &[u8],
        rel: &Path,
        depth: usize,
        count: &mut usize,
        read_chain: &dyn Fn(u32, Option<usize>) -> Result<Vec<u8>, String>,
        visit: VisitFn<'_>,
    ) -> Result<(), String> {
        if depth > 64 {
            return Err("FAT directory nesting exceeds 64 levels".into());
        }
        let mut lfn_parts: BTreeMap<u8, Vec<u16>> = BTreeMap::new();
        for entry in data.chunks_exact(32) {
            match entry[0] {
                0x00 => break,
                0xE5 => {
                    lfn_parts.clear();
                    continue;
                }
                _ => {}
            }
            if entry[11] == 0x0F {
                let seq = entry[0] & 0x1F;
                let mut units = Vec::new();
                for pos in (1..11)
                    .step_by(2)
                    .chain((14..26).step_by(2))
                    .chain((28..32).step_by(2))
                {
                    units.push(get16(entry, pos));
                }
                lfn_parts.insert(seq, units);
                continue;
            }
            if entry[11] & 0x08 != 0 {
                lfn_parts.clear();
                continue; // etykieta wolumenu
            }
            *count += 1;
            if *count > MAX_ENTRIES {
                return Err(format!("image exceeds the {MAX_ENTRIES}-entry limit"));
            }
            let name = if !lfn_parts.is_empty() {
                let units: Vec<u16> = lfn_parts
                    .values()
                    .flat_map(|v| v.iter().copied())
                    .take_while(|&u| u != 0 && u != 0xFFFF)
                    .collect();
                String::from_utf16_lossy(&units)
            } else {
                let stem = String::from_utf8_lossy(&entry[0..8]).trim().to_string();
                let ext = String::from_utf8_lossy(&entry[8..11]).trim().to_string();
                if ext.is_empty() {
                    stem
                } else {
                    format!("{stem}.{ext}")
                }
            };
            lfn_parts.clear();
            if name == "." || name == ".." || name.is_empty() {
                continue;
            }
            let cluster = ((get16(entry, 20) as u32) << 16) | get16(entry, 26) as u32;
            let size = get32(entry, 28) as usize;
            let is_dir = entry[11] & 0x10 != 0;
            let child_rel = rel.join(&name);
            if is_dir {
                visit(&child_rel, &[], true)?;
                let sub = read_chain(cluster, None)?;
                parse_dir(&sub, &child_rel, depth + 1, count, read_chain, visit)?;
            } else {
                let content = if cluster == 0 {
                    Vec::new()
                } else {
                    read_chain(cluster, Some(size))?
                };
                if content.len() != size {
                    return Err(format!("FAT file {} truncated", child_rel.display()));
                }
                visit(&child_rel, &content, false)?;
            }
        }
        Ok(())
    }
    let mut count = 0usize;
    if fat32 {
        let root_cluster = get32(bytes, base + 44);
        let root_data = read_chain(root_cluster, None)?;
        parse_dir(&root_data, Path::new(""), 0, &mut count, &read_chain, visit)
    } else {
        let root_data = bytes
            .get(root_off..root_off + root_entries * 32)
            .ok_or("FAT root directory outside image")?;
        parse_dir(root_data, Path::new(""), 0, &mut count, &read_chain, visit)
    }
}

// Czytnik ISO9660; preferuje Joliet (oryginalne nazwy).
fn iso_walk(bytes: &[u8], visit: VisitFn<'_>) -> Result<(), String> {
    let mut primary_root: Option<(u32, u32)> = None;
    let mut joliet_root: Option<(u32, u32)> = None;
    for i in 16..64 {
        let off = i * ISO_SECTOR;
        if bytes.len() < off + ISO_SECTOR || &bytes[off + 1..off + 6] != b"CD001" {
            break;
        }
        let root_rec = &bytes[off + 156..off + 156 + 34];
        let root = (get32(root_rec, 2), get32(root_rec, 10));
        match bytes[off] {
            1 => primary_root = Some(root),
            2 => {
                if &bytes[off + 88..off + 91] == b"%/E"
                    || &bytes[off + 88..off + 91] == b"%/C"
                    || &bytes[off + 88..off + 91] == b"%/@"
                {
                    joliet_root = Some(root);
                }
            }
            255 => break,
            _ => {}
        }
    }
    let (root_extent, root_size, joliet) = match (joliet_root, primary_root) {
        (Some((e, s)), _) => (e, s, true),
        (None, Some((e, s))) => (e, s, false),
        _ => return Err("ISO9660 primary volume descriptor missing".into()),
    };
    #[allow(clippy::too_many_arguments)]
    fn parse_dir(
        bytes: &[u8],
        extent: u32,
        size: u32,
        rel: &Path,
        joliet: bool,
        depth: usize,
        count: &mut usize,
        seen: &mut BTreeSet<u32>,
        visit: VisitFn<'_>,
    ) -> Result<(), String> {
        if depth > 64 {
            return Err("ISO directory nesting exceeds 64 levels".into());
        }
        if !seen.insert(extent) {
            return Err("ISO directory loop detected".into());
        }
        let start = extent as usize * ISO_SECTOR;
        let data = bytes
            .get(start..start + size as usize)
            .ok_or("ISO directory outside image")?;
        let mut pos = 0usize;
        while pos < data.len() {
            let len = data[pos] as usize;
            if len == 0 {
                // Wypełnienie do końca sektora.
                pos = (pos / ISO_SECTOR + 1) * ISO_SECTOR;
                continue;
            }
            if len < 34 || pos + len > data.len() {
                return Err("invalid ISO directory record".into());
            }
            let rec = &data[pos..pos + len];
            pos += len;
            let name_len = rec[32] as usize;
            if 33 + name_len > len {
                return Err("invalid ISO directory record name".into());
            }
            let raw_name = &rec[33..33 + name_len];
            if raw_name == [0] || raw_name == [1] {
                continue;
            }
            *count += 1;
            if *count > MAX_ENTRIES {
                return Err(format!("image exceeds the {MAX_ENTRIES}-entry limit"));
            }
            let name = if joliet {
                let units: Vec<u16> = raw_name
                    .chunks_exact(2)
                    .map(|c| u16::from_be_bytes([c[0], c[1]]))
                    .collect();
                String::from_utf16_lossy(&units)
            } else {
                let text = String::from_utf8_lossy(raw_name).into_owned();
                text.trim_end_matches(";1")
                    .trim_end_matches('.')
                    .to_ascii_lowercase()
            };
            if name.is_empty() || name.contains('/') || name.contains('\\') {
                return Err(format!("invalid ISO entry name: {name:?}"));
            }
            let child_extent = get32(rec, 2);
            let child_size = get32(rec, 10);
            let is_dir = rec[25] & 2 != 0;
            let child_rel = rel.join(&name);
            if is_dir {
                visit(&child_rel, &[], true)?;
                parse_dir(
                    bytes,
                    child_extent,
                    child_size,
                    &child_rel,
                    joliet,
                    depth + 1,
                    count,
                    seen,
                    visit,
                )?;
            } else {
                let start = child_extent as usize * ISO_SECTOR;
                let content = bytes
                    .get(start..start + child_size as usize)
                    .ok_or_else(|| format!("ISO file {} outside image", child_rel.display()))?;
                visit(&child_rel, content, false)?;
            }
        }
        Ok(())
    }
    let mut count = 0usize;
    let mut seen = BTreeSet::new();
    parse_dir(
        bytes,
        root_extent,
        root_size,
        Path::new(""),
        joliet,
        0,
        &mut count,
        &mut seen,
        visit,
    )
}

// ---------- CLI: cola img / cola iso ----------

fn english() -> bool {
    std::env::var("COLA_LANG").as_deref() == Ok("en")
        || std::env::var("LANG")
            .map(|l| l.starts_with("en"))
            .unwrap_or(false)
}

pub fn image_command(kind: &str, args: &[String], root: &Path) -> Result<i32, String> {
    if args.is_empty()
        || matches!(
            args.first().map(String::as_str),
            Some("--help" | "-h" | "help")
        )
    {
        println!(
            "{}",
            if english() {
                IMAGE_HELP_EN
            } else {
                IMAGE_HELP_PL
            }
        );
        return Ok(0);
    }
    let action = args[0].as_str();
    let rest = &args[1..];
    match (kind, action) {
        ("img", "build") => {
            let mut opts = ImgOpts {
                source: PathBuf::new(),
                output: PathBuf::new(),
                fs: FsKind::Fat,
                size: None,
                label: "COLA".into(),
                partitioned: false,
                bootable: false,
                bootloader: None,
                force: false,
                checksum: true,
            };
            let mut i = 0;
            while i < rest.len() {
                let arg = rest[i].as_str();
                let value = |i: &mut usize| -> Result<String, String> {
                    *i += 1;
                    rest.get(*i)
                        .cloned()
                        .ok_or_else(|| format!("cola img build: {arg} requires a value"))
                };
                match arg {
                    "-o" | "--output" => opts.output = PathBuf::from(value(&mut i)?),
                    "--fs" => {
                        opts.fs = match value(&mut i)?.as_str() {
                            "fat" => FsKind::Fat,
                            "fat16" => FsKind::Fat16,
                            "fat32" => FsKind::Fat32,
                            "ext4" => FsKind::Ext4,
                            other => {
                                return Err(format!(
                                    "cola img build: unknown --fs {other} (fat|fat16|fat32|ext4)"
                                ))
                            }
                        }
                    }
                    "--size" => opts.size = Some(parse_size(&value(&mut i)?)?),
                    "--label" => opts.label = value(&mut i)?,
                    "--partitioned" => opts.partitioned = true,
                    "--bootable" => opts.bootable = true,
                    "--bootloader" => opts.bootloader = Some(PathBuf::from(value(&mut i)?)),
                    "--force" => opts.force = true,
                    "--no-checksum" => opts.checksum = false,
                    other if !other.starts_with('-') && opts.source.as_os_str().is_empty() => {
                        opts.source = PathBuf::from(other);
                    }
                    other => return Err(format!("cola img build: unknown option {other}")),
                }
                i += 1;
            }
            if opts.source.as_os_str().is_empty() {
                opts.source = root.to_path_buf();
            } else if opts.source.is_relative() {
                opts.source = root.join(&opts.source);
            }
            if opts.output.as_os_str().is_empty() {
                return Err("cola img build: -o FILE.img is required".into());
            }
            if opts.bootloader.is_some() {
                opts.bootable = true;
            }
            println!("{}", build_img(&opts)?);
            Ok(0)
        }
        ("iso", "build") => {
            let mut opts = IsoOpts {
                source: PathBuf::new(),
                output: PathBuf::new(),
                label: "COLA".into(),
                bootable: false,
                boot_image: None,
                efi_image: None,
                force: false,
                checksum: true,
            };
            let mut i = 0;
            while i < rest.len() {
                let arg = rest[i].as_str();
                let value = |i: &mut usize| -> Result<String, String> {
                    *i += 1;
                    rest.get(*i)
                        .cloned()
                        .ok_or_else(|| format!("cola iso build: {arg} requires a value"))
                };
                match arg {
                    "-o" | "--output" => opts.output = PathBuf::from(value(&mut i)?),
                    "--label" => opts.label = value(&mut i)?,
                    "--bootable" => opts.bootable = true,
                    "--boot-image" => opts.boot_image = Some(PathBuf::from(value(&mut i)?)),
                    "--efi-image" => opts.efi_image = Some(PathBuf::from(value(&mut i)?)),
                    "--force" => opts.force = true,
                    "--no-checksum" => opts.checksum = false,
                    other if !other.starts_with('-') && opts.source.as_os_str().is_empty() => {
                        opts.source = PathBuf::from(other);
                    }
                    other => return Err(format!("cola iso build: unknown option {other}")),
                }
                i += 1;
            }
            if opts.source.as_os_str().is_empty() {
                opts.source = root.to_path_buf();
            } else if opts.source.is_relative() && !opts.source.exists() {
                opts.source = root.join(&opts.source);
            }
            if opts.output.as_os_str().is_empty() {
                return Err("cola iso build: -o FILE.iso is required".into());
            }
            if opts.boot_image.is_some() || opts.efi_image.is_some() {
                opts.bootable = true;
            }
            println!("{}", build_iso(&opts)?);
            Ok(0)
        }
        (_, "verify") => {
            let mut file: Option<PathBuf> = None;
            let mut expected: Option<String> = None;
            let mut use_sidecar = true;
            let mut i = 0;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--sha256" => {
                        i += 1;
                        expected = Some(
                            rest.get(i)
                                .cloned()
                                .ok_or("cola verify: --sha256 requires a value")?,
                        );
                    }
                    "--no-checksum" => use_sidecar = false,
                    other if !other.starts_with('-') && file.is_none() => {
                        file = Some(PathBuf::from(other));
                    }
                    other => return Err(format!("cola {kind} verify: unknown option {other}")),
                }
                i += 1;
            }
            let file = file.ok_or_else(|| format!("usage: cola {kind} verify FILE"))?;
            println!("{}", verify_image(&file, expected.as_deref(), use_sidecar)?);
            Ok(0)
        }
        (_, "info") => {
            let file = rest
                .first()
                .ok_or_else(|| format!("usage: cola {kind} info FILE"))?;
            let path = Path::new(file);
            let info = image_info(path)?;
            println!(
                "{}: {}, {} bytes, label {:?}, bootable: {}, {}",
                path.display(),
                info.kind.describe(),
                info.size,
                info.label,
                if info.bootable { "yes" } else { "no" },
                info.detail
            );
            println!("sha256 {}", sha256_file(path)?);
            Ok(0)
        }
        _ => Err(format!(
            "usage: cola {kind} <build|verify|info> (unknown action: {action})"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_tree() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        fs::create_dir_all(src.join("EFI/BOOT")).unwrap();
        fs::create_dir_all(src.join("dlugie-nazwy")).unwrap();
        fs::write(src.join("README.txt"), b"witaj z COLA\n").unwrap();
        fs::write(src.join("dlugie-nazwy/plik o dlugiej nazwie.txt"), b"42").unwrap();
        fs::write(src.join("EFI/BOOT/BOOTX64.EFI"), vec![0x4D, 0x5A, 1, 2, 3]).unwrap();
        fs::write(src.join("pusty.bin"), b"").unwrap();
        (dir, src)
    }

    #[test]
    fn fat16_img_roundtrip_and_verify() {
        let (dir, src) = sample_tree();
        let out = dir.path().join("test.img");
        let msg = build_img(&ImgOpts {
            source: src,
            output: out.clone(),
            fs: FsKind::Fat16,
            size: Some(16 * 1024 * 1024),
            label: "ZLOM".into(),
            partitioned: false,
            bootable: false,
            bootloader: None,
            force: false,
            checksum: true,
        })
        .unwrap();
        assert!(msg.contains("sha256"));
        let info = image_info(&out).unwrap();
        assert_eq!(info.kind, ImageKind::Fat16);
        assert_eq!(info.label, "ZLOM");
        verify_image(&out, None, true).unwrap();
        let dest = dir.path().join("out");
        extract_image(&out, &dest).unwrap();
        assert_eq!(
            fs::read_to_string(dest.join("README.txt")).unwrap(),
            "witaj z COLA\n"
        );
        assert_eq!(
            fs::read_to_string(dest.join("dlugie-nazwy/plik o dlugiej nazwie.txt")).unwrap(),
            "42"
        );
        assert!(dest.join("pusty.bin").exists());
    }

    #[test]
    fn fat32_partitioned_bootable() {
        let (dir, src) = sample_tree();
        let out = dir.path().join("boot.img");
        build_img(&ImgOpts {
            source: src,
            output: out.clone(),
            fs: FsKind::Fat32,
            size: Some(128 * 1024 * 1024),
            label: "BOOT".into(),
            partitioned: true,
            bootable: true,
            bootloader: None,
            force: false,
            checksum: true,
        })
        .unwrap();
        let info = image_info(&out).unwrap();
        assert_eq!(info.kind, ImageKind::MbrFat32);
        assert!(info.bootable);
        verify_image(&out, None, true).unwrap();
        let dest = dir.path().join("out");
        extract_image(&out, &dest).unwrap();
        assert!(dest.join("EFI/BOOT/BOOTX64.EFI").exists());
    }

    #[test]
    fn iso_joliet_eltorito_roundtrip() {
        let (dir, src) = sample_tree();
        let out = dir.path().join("test.iso");
        build_iso(&IsoOpts {
            source: src,
            output: out.clone(),
            label: "ZLOM ISO".into(),
            bootable: true,
            boot_image: None,
            efi_image: None,
            force: false,
            checksum: true,
        })
        .unwrap();
        let info = image_info(&out).unwrap();
        assert_eq!(info.kind, ImageKind::Iso9660);
        assert!(info.bootable);
        verify_image(&out, None, true).unwrap();
        let dest = dir.path().join("out");
        extract_image(&out, &dest).unwrap();
        assert_eq!(
            fs::read_to_string(dest.join("dlugie-nazwy/plik o dlugiej nazwie.txt")).unwrap(),
            "42"
        );
        assert!(dest.join("EFI/BOOT/BOOTX64.EFI").exists());
    }

    #[test]
    fn checksum_mismatch_detected() {
        let (dir, src) = sample_tree();
        let out = dir.path().join("test.iso");
        build_iso(&IsoOpts {
            source: src,
            output: out.clone(),
            label: "X".into(),
            bootable: false,
            boot_image: None,
            efi_image: None,
            force: false,
            checksum: false,
        })
        .unwrap();
        let err = verify_image(&out, Some(&"0".repeat(64)), false).unwrap_err();
        assert!(err.contains("mismatch"), "{err}");
    }

    #[test]
    fn bootable_iso_without_boot_image_errors() {
        let (dir, src) = sample_tree();
        fs::remove_dir_all(src.join("EFI")).unwrap();
        let err = build_iso(&IsoOpts {
            source: src,
            output: dir.path().join("x.iso"),
            label: "X".into(),
            bootable: true,
            boot_image: None,
            efi_image: None,
            force: false,
            checksum: false,
        })
        .unwrap_err();
        assert!(err.contains("--boot-image"), "{err}");
    }

    #[test]
    fn parse_size_units() {
        assert_eq!(parse_size("64M").unwrap(), 64 * 1024 * 1024);
        assert_eq!(parse_size("1G").unwrap(), 1024 * 1024 * 1024);
        assert!(parse_size("duzo").is_err());
    }
}

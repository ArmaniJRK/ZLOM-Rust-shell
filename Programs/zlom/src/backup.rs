//! ZLOM Backup: snapshoty sesji i konfiguracji (`backup` builtin
//! i `zlom backup ...`).
//!
//! Snapshot to katalog `~/.zlom/backups/<nazwa>/` (0700) z plikami
//! pod `files/` (0600, wykonywalne 0700) i manifestem
//! `manifest.rdza`: nazwa, czas utworzenia (unix), a dla każdego
//! pliku ścieżka względna wobec $HOME, rozmiar, tryb i SHA-256.
//! Restore najpierw weryfikuje wszystkie sumy, dopiero potem pisze
//! (atomowo przez plik tymczasowy + rename, bez podążania za
//! symlinkami); istniejące, różniące się pliki wymagają `--force`.
//!
//! Zakres: `~/.zlomrc`, `~/.zlom/config.rdza`,
//! `~/.zlom/sessions/*.rdza` oraz całe `~/.zlom/plugins/`
//! (legacy *.zlom i katalogi pluginów API 2.0). Celowo poza
//! zakresem: historia (`~/.zlom_history`), audit logi, sockety/logi
//! mux i configi innych programów (np. `~/.swapsrv/`) — mogą
//! zawierać sekrety albo stan ulotny. Uwaga: config/sesje/pluginy
//! też mogą zawierać sekrety, dlatego snapshot jest 0700/0600
//! i nie jest szyfrowany — chroń go jak oryginały.
//!
//! Katalog snapshotów: `ZLOM_BACKUP_DIR` albo `~/.zlom/backups`.

use crate::format::{parse as parse_rdza, Value as RdzaValue};
use crate::shell::Shell;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

pub const MAX_BACKUP_FILES: usize = 4096;
pub const MAX_BACKUP_FILE_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_BACKUP_TOTAL_BYTES: u64 = 512 * 1024 * 1024;

const USAGE: &str = "użycie: backup create [nazwa] [--keep N] | backup list | \
backup show <nazwa> | backup verify <nazwa> | backup restore <nazwa> [--force] | \
backup delete <nazwa>\n  snapshot: ~/.zlomrc, ~/.zlom/config.rdza, \
~/.zlom/sessions/*.rdza, ~/.zlom/plugins/ -> ~/.zlom/backups/<nazwa> (SHA-256 w manifeście)";

// ---------------------------------------------------------------------------
// SHA-256 (własna implementacja, zero zależności)
// ---------------------------------------------------------------------------

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// Strumieniowy SHA-256: nie kopiuje całego wejścia (obrazy flash
/// i pliki backupu mogą mieć GiB). `sha256_hex` jest cienką nakładką.
pub struct Sha256 {
    h: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total: u64,
}

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    pub fn new() -> Sha256 {
        Sha256 {
            h: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            total: 0,
        }
    }

    fn compress(&mut self, chunk: &[u8]) {
        debug_assert_eq!(chunk.len(), 64);
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) = (
            self.h[0], self.h[1], self.h[2], self.h[3], self.h[4], self.h[5], self.h[6], self.h[7],
        );
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, value) in self.h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(value);
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.total = self.total.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            self.compress(&data[..64]);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    pub fn finalize_hex(mut self) -> String {
        let bit_len = self.total.wrapping_mul(8);
        self.update(&[0x80]);
        while self.buf_len != 56 {
            self.update(&[0]);
        }
        // Długość dopisujemy ręcznie, bez liczenia jej w total.
        self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.buf;
        self.compress(&block);
        self.h.iter().map(|word| format!("{word:08x}")).collect()
    }
}

pub fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize_hex()
}

/// Hash strumienia z limitem bajtów: zwraca (hex, liczba bajtów);
/// przekroczenie limitu jest błędem, nie obcięciem.
pub fn sha256_reader<R: std::io::Read>(
    mut reader: R,
    max_bytes: u64,
) -> std::io::Result<(String, u64)> {
    let mut hasher = Sha256::new();
    let mut total: u64 = 0;
    let mut chunk = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n as u64);
        if total > max_bytes {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("plik przekracza limit {max_bytes} bajtów"),
            ));
        }
        hasher.update(&chunk[..n]);
    }
    Ok((hasher.finalize_hex(), total))
}

// ---------------------------------------------------------------------------
// Snapshot: typy, zakres, manifest
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct BackupEntry {
    /// Ścieżka względna wobec $HOME, np. `.zlom/sessions/dom.rdza`.
    pub rel: String,
    pub sha256: String,
    pub size: u64,
    /// Tryb unix (tylko bit wykonywalności ma znaczenie przy restore).
    pub mode: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub name: String,
    pub created: u64,
    pub entries: Vec<BackupEntry>,
    /// Pliki pominięte przy tworzeniu (symlinki, sockety, za duże).
    pub skipped: usize,
}

impl Snapshot {
    pub fn total_bytes(&self) -> u64 {
        self.entries
            .iter()
            .fold(0u64, |acc, e| acc.saturating_add(e.size))
    }
}

pub fn backup_root(home: &str) -> PathBuf {
    if let Ok(dir) = std::env::var("ZLOM_BACKUP_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    Path::new(home).join(".zlom").join("backups")
}

fn home_of(shell: Option<&Shell>) -> Option<String> {
    shell
        .and_then(|s| s.get_var("HOME").map(|v| v.to_string()))
        .or_else(|| std::env::var("HOME").ok())
        .filter(|h| !h.is_empty())
}

fn mode_of(path: &Path) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|m| m.permissions().mode() & 0o777)
            .unwrap_or(0o600)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        0o600
    }
}

/// Czy ścieżka z manifestu jest bezpieczna do restore: względna,
/// bez `..`, i tylko w zakresie backupu (.zlomrc albo .zlom/...,
/// ale nie same snapshoty — restore nie nadpisuje backupów).
pub fn valid_backup_rel(rel: &str) -> bool {
    if rel == ".zlomrc" {
        return true;
    }
    let path = Path::new(rel);
    if rel.len() > 1024
        || rel.chars().any(|c| c.is_control())
        || path.is_absolute()
        || rel.contains('\\')
    {
        return false;
    }
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_string_lossy().to_string()),
            _ => return false,
        }
    }
    parts.len() >= 2
        && parts[0] == ".zlom"
        && parts[1] != "backups"
        && parts[1] != "mux"
        && parts.iter().all(|p| !p.is_empty())
}

/// Zbiera pliki zakresu backupu: (ścieżka względna, bezwzględna).
/// Symlinki i nie-pliki są pomijane i liczone w `skipped`.
fn collect_sources(home: &Path) -> (Vec<(String, PathBuf)>, usize) {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    let mut skipped = 0usize;
    let mut push_file = |rel: String, abs: PathBuf, out: &mut Vec<(String, PathBuf)>| {
        match std::fs::symlink_metadata(&abs) {
            Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => {
                out.push((rel, abs));
            }
            Ok(_) => skipped += 1,
            Err(_) => {}
        }
    };
    push_file(".zlomrc".into(), home.join(".zlomrc"), &mut out);
    push_file(
        ".zlom/config.rdza".into(),
        home.join(".zlom/config.rdza"),
        &mut out,
    );
    // Sesje: tylko *.rdza bezpośrednio w katalogu.
    let sessions = home.join(".zlom/sessions");
    if let Ok(entries) = std::fs::read_dir(&sessions) {
        let mut names: Vec<String> = Vec::new();
        for entry in entries.take(8192) {
            let Ok(entry) = entry else { continue };
            let name = entry.file_name().to_string_lossy().to_string();
            if name.ends_with(".rdza") {
                names.push(name);
            }
        }
        names.sort();
        for name in names {
            push_file(
                format!(".zlom/sessions/{name}"),
                sessions.join(&name),
                &mut out,
            );
        }
    }
    // Pluginy: rekurencyjnie, bez symlinków.
    fn walk(
        dir: &Path,
        rel_prefix: &str,
        out: &mut Vec<(String, PathBuf)>,
        skipped: &mut usize,
        depth: usize,
    ) {
        if depth > 16 {
            *skipped += 1;
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut items: Vec<(String, PathBuf)> = Vec::new();
        for entry in entries.take(8192) {
            let Ok(entry) = entry else { continue };
            items.push((
                entry.file_name().to_string_lossy().to_string(),
                entry.path(),
            ));
            if out.len() > MAX_BACKUP_FILES {
                *skipped += 1;
                return;
            }
        }
        items.sort();
        for (name, path) in items {
            let rel = format!("{rel_prefix}/{name}");
            match std::fs::symlink_metadata(&path) {
                Ok(meta) if meta.file_type().is_symlink() => *skipped += 1,
                Ok(meta) if meta.is_dir() => walk(&path, &rel, out, skipped, depth + 1),
                Ok(meta) if meta.is_file() => out.push((rel, path)),
                Ok(_) => *skipped += 1,
                Err(_) => {}
            }
        }
    }
    walk(
        &home.join(".zlom/plugins"),
        ".zlom/plugins",
        &mut out,
        &mut skipped,
        0,
    );
    out.sort();
    out.dedup();
    (out, skipped)
}

fn escape_rdza(s: &str) -> String {
    crate::tools::json_escape(s)
}

pub fn serialize_manifest(snapshot: &Snapshot) -> String {
    let mut out = format!(
        "backup {{\n  name = \"{}\"\n  created = {}\n  files = {}\n  skipped = {}\n}}\n",
        escape_rdza(&snapshot.name),
        snapshot.created,
        snapshot.entries.len(),
        snapshot.skipped
    );
    for entry in &snapshot.entries {
        out.push_str(&format!(
            "file {{\n  path = \"{}\"\n  sha256 = \"{}\"\n  size = {}\n  mode = {}\n}}\n",
            escape_rdza(&entry.rel),
            entry.sha256,
            entry.size,
            entry.mode
        ));
    }
    out
}

fn block_u64(block: &crate::format::Block, key: &str) -> Option<u64> {
    match block.get(key) {
        Some(RdzaValue::Number(n)) => n.parse().ok(),
        Some(RdzaValue::String(s)) => s.parse().ok(),
        _ => None,
    }
}

pub fn parse_manifest(text: &str) -> Result<Snapshot, String> {
    let doc = parse_rdza(text).map_err(|e| format!("manifest.rdza: {e}"))?;
    let head = doc
        .block("backup")
        .ok_or("manifest.rdza: brak bloku backup")?;
    let name = head
        .get_str("name")
        .ok_or("manifest.rdza: brak name")?
        .to_string();
    if !crate::mux::valid_session_name(&name) {
        return Err(format!("manifest.rdza: zła nazwa snapshotu: {name}"));
    }
    let mut entries = Vec::new();
    let mut total: u64 = 0;
    for block in doc.blocks_named("file") {
        if entries.len() >= MAX_BACKUP_FILES {
            return Err("manifest.rdza: za dużo plików".to_string());
        }
        let rel = block
            .get_str("path")
            .ok_or("manifest.rdza: file bez path")?
            .to_string();
        if !valid_backup_rel(&rel) {
            return Err(format!(
                "manifest.rdza: ścieżka poza zakresem backupu: {rel}"
            ));
        }
        let sha256 = block
            .get_str("sha256")
            .ok_or("manifest.rdza: file bez sha256")?
            .to_string();
        if sha256.len() != 64 || !sha256.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(format!("manifest.rdza: zły sha256 dla {rel}"));
        }
        if entries.iter().any(|e: &BackupEntry| e.rel == rel) {
            return Err(format!("manifest.rdza: duplikat ścieżki: {rel}"));
        }
        let size = block_u64(block, "size").ok_or("manifest.rdza: file bez size")?;
        if size > MAX_BACKUP_FILE_BYTES {
            return Err(format!("manifest.rdza: plik za duży: {rel}"));
        }
        total = total
            .checked_add(size)
            .filter(|t| *t <= MAX_BACKUP_TOTAL_BYTES)
            .ok_or("manifest.rdza: snapshot przekracza limit rozmiaru")?;
        entries.push(BackupEntry {
            rel,
            sha256,
            size,
            mode: (block_u64(block, "mode").unwrap_or(0o600) as u32) & 0o777,
        });
    }
    Ok(Snapshot {
        name,
        created: block_u64(head, "created").unwrap_or(0),
        entries,
        skipped: block_u64(head, "skipped").unwrap_or(0) as usize,
    })
}

// ---------------------------------------------------------------------------
// Operacje na snapshotach
// ---------------------------------------------------------------------------

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Domyślna nazwa snapshotu: `backup-<unix>`, z sufiksem przy kolizji.
fn default_name(root: &Path) -> String {
    let base = format!("backup-{}", now_unix());
    if !root.join(&base).exists() {
        return base;
    }
    for n in 2..1000 {
        let candidate = format!("{base}-{n}");
        if !root.join(&candidate).exists() {
            return candidate;
        }
    }
    base
}

fn ensure_dir_chain_private(base: &Path, rel_parent: &Path) -> Result<(), String> {
    // Tworzy brakujące katalogi pod base (0700), istniejące muszą być
    // prawdziwymi katalogami, nie symlinkami; istniejących nie chmoduje.
    let mut current = base.to_path_buf();
    for component in rel_parent.components() {
        if let Component::Normal(part) = component {
            current.push(part);
            crate::secure_io::ensure_private_dir(&current)
                .map_err(|e| format!("backup: {}: {e}", current.display()))?;
        }
    }
    Ok(())
}

fn open_no_follow(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // O_NOFOLLOW: Linux/Android 0o400000, macOS 0x0100.
        #[cfg(target_os = "macos")]
        options.custom_flags(0x0100);
        #[cfg(not(target_os = "macos"))]
        options.custom_flags(0o400000);
    }
    options.open(path)
}

pub fn create_snapshot(home: &str, name: Option<&str>) -> Result<Snapshot, String> {
    let home_path = Path::new(home);
    let root = backup_root(home);
    // Tylko nowo utworzony katalog dostaje 0700; istniejącego root
    // ani jego rodzica (np. HOME / współdzielony /tmp/...) nie chmodujemy.
    crate::secure_io::ensure_private_dir(&root)
        .map_err(|e| format!("backup: {}: {e}", root.display()))?;
    let name = match name {
        Some(name) => {
            if !crate::mux::valid_session_name(name) {
                return Err(format!("backup: zła nazwa snapshotu: {name}"));
            }
            name.to_string()
        }
        None => default_name(&root),
    };
    let dest = root.join(&name);
    if std::fs::symlink_metadata(&dest).is_ok() {
        return Err(format!(
            "backup: snapshot {name} już istnieje (backup delete {name} albo inna nazwa)"
        ));
    }
    let (sources, mut skipped) = collect_sources(home_path);
    if sources.is_empty() {
        return Err(
            "backup: brak plików do zapisania (~/.zlomrc, ~/.zlom/config.rdza, sesje, pluginy)"
                .to_string(),
        );
    }
    if sources.len() > MAX_BACKUP_FILES {
        return Err(format!("backup: za dużo plików (limit {MAX_BACKUP_FILES})"));
    }
    // Losowy staging + create_new: przewidywalna nazwa z pid pozwalała
    // podstawić symlink i pisać przez niego.
    let mut staging = None;
    for _ in 0..32 {
        let suffix = crate::secure_io::random_hex(8).map_err(|e| format!("backup: {e}"))?;
        let candidate = root.join(format!(".tmp-{name}-{suffix}"));
        match crate::secure_io::ensure_private_dir(&candidate) {
            Ok(true) => {
                staging = Some(candidate);
                break;
            }
            Ok(false) => continue,
            Err(e) => return Err(format!("backup: {e}")),
        }
    }
    let staging = staging.ok_or("backup: nie udało się utworzyć katalogu tymczasowego")?;
    let result = (|| -> Result<Snapshot, String> {
        let files_root = staging.join("files");
        crate::secure_io::ensure_private_dir(&files_root).map_err(|e| format!("backup: {e}"))?;
        let mut entries = Vec::new();
        let mut total: u64 = 0;
        for (rel, abs) in &sources {
            let meta = match std::fs::symlink_metadata(abs) {
                Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => meta,
                _ => {
                    skipped += 1;
                    continue;
                }
            };
            if meta.len() > MAX_BACKUP_FILE_BYTES {
                skipped += 1;
                continue;
            }
            if total.saturating_add(meta.len()) > MAX_BACKUP_TOTAL_BYTES {
                return Err("backup: przekroczony limit rozmiaru snapshotu".to_string());
            }
            let mode = mode_of(abs);
            let target = files_root.join(rel);
            if let Some(parent) = target.parent() {
                let rel_parent = parent.strip_prefix(&files_root).unwrap_or(Path::new(""));
                ensure_dir_chain_private(&files_root, rel_parent)?;
            }
            // Strumieniowa kopia + hash, create_new z docelowym trybem.
            let mut input = match open_no_follow(abs) {
                Ok(file) => file,
                Err(_) => {
                    skipped += 1;
                    continue;
                }
            };
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(if mode & 0o111 != 0 { 0o700 } else { 0o600 });
            }
            let mut output = options
                .open(&target)
                .map_err(|e| format!("backup: {rel}: {e}"))?;
            let mut hasher = Sha256::new();
            let mut size: u64 = 0;
            let mut chunk = [0u8; 64 * 1024];
            loop {
                let n = input
                    .read(&mut chunk)
                    .map_err(|e| format!("backup: {rel}: {e}"))?;
                if n == 0 {
                    break;
                }
                size = size.saturating_add(n as u64);
                if size > MAX_BACKUP_FILE_BYTES
                    || total.saturating_add(size) > MAX_BACKUP_TOTAL_BYTES
                {
                    return Err("backup: przekroczony limit rozmiaru snapshotu".to_string());
                }
                hasher.update(&chunk[..n]);
                output
                    .write_all(&chunk[..n])
                    .map_err(|e| format!("backup: {rel}: {e}"))?;
            }
            output
                .sync_all()
                .map_err(|e| format!("backup: {rel}: {e}"))?;
            total = total.saturating_add(size);
            entries.push(BackupEntry {
                rel: rel.clone(),
                sha256: hasher.finalize_hex(),
                size,
                mode,
            });
        }
        if entries.is_empty() {
            return Err("backup: żaden plik nie dał się zapisać".to_string());
        }
        let snapshot = Snapshot {
            name: name.clone(),
            created: now_unix(),
            entries,
            skipped,
        };
        crate::secure_io::write_private_atomic(
            &staging.join("manifest.rdza"),
            serialize_manifest(&snapshot).as_bytes(),
            0o600,
        )
        .map_err(|e| format!("backup: manifest: {e}"))?;
        if std::fs::symlink_metadata(&dest).is_ok() {
            return Err(format!("backup: snapshot {name} już istnieje"));
        }
        std::fs::rename(&staging, &dest).map_err(|e| format!("backup: {e}"))?;
        Ok(snapshot)
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result
}

pub fn load_snapshot(home: &str, name: &str) -> Result<Snapshot, String> {
    if !crate::mux::valid_session_name(name) {
        return Err(format!("backup: zła nazwa snapshotu: {name}"));
    }
    let dir = backup_root(home).join(name);
    match std::fs::symlink_metadata(&dir) {
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {}
        Ok(_) => return Err(format!("backup: snapshot {name}: nie jest katalogiem")),
        Err(e) => return Err(format!("backup: snapshot {name}: {e} (backup list)")),
    }
    let path = dir.join("manifest.rdza");
    let text = crate::secure_io::read_capped_string(&path, 4 * 1024 * 1024)
        .map_err(|e| format!("backup: snapshot {name}: {e} (backup list)"))?;
    let snapshot = parse_manifest(&text)?;
    if snapshot.name != name {
        return Err(format!(
            "backup: manifest nazywa się {}, katalog {name} — odrzucam",
            snapshot.name
        ));
    }
    Ok(snapshot)
}

/// Snapshoty posortowane od najstarszego (created, potem nazwa).
pub fn list_snapshots(home: &str) -> Vec<Snapshot> {
    let root = backup_root(home);
    let mut names: Vec<String> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.take(4096) {
            let Ok(entry) = entry else { continue };
            let name = entry.file_name().to_string_lossy().to_string();
            if !crate::mux::valid_session_name(&name) {
                continue;
            }
            if std::fs::symlink_metadata(entry.path())
                .map(|m| m.is_dir() && !m.file_type().is_symlink())
                .unwrap_or(false)
            {
                names.push(name);
            }
        }
    }
    let mut snapshots: Vec<Snapshot> = names
        .iter()
        .filter_map(|name| load_snapshot(home, name).ok())
        .collect();
    snapshots.sort_by(|a, b| a.created.cmp(&b.created).then(a.name.cmp(&b.name)));
    snapshots
}

/// Weryfikuje sumy SHA-256 wszystkich plików snapshotu.
/// Zwraca listę problemów (pusta = OK).
pub fn verify_snapshot(home: &str, snapshot: &Snapshot) -> Vec<String> {
    let base = backup_root(home).join(&snapshot.name).join("files");
    let mut problems = Vec::new();
    for entry in &snapshot.entries {
        let path = base.join(&entry.rel);
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => {
                problems.push(format!("{}: nie jest plikiem regularnym", entry.rel));
                continue;
            }
            Ok(meta) if meta.len() != entry.size => {
                problems.push(format!(
                    "{}: rozmiar {} != {} z manifestu",
                    entry.rel,
                    meta.len(),
                    entry.size
                ));
                continue;
            }
            Ok(_) => {}
            Err(e) => {
                problems.push(format!("{}: {e}", entry.rel));
                continue;
            }
        }
        match open_no_follow(&path).and_then(|file| sha256_reader(file, entry.size)) {
            Ok((hash, _)) if hash == entry.sha256 => {}
            Ok(_) => problems.push(format!("{}: SHA-256 niezgodne", entry.rel)),
            Err(e) => problems.push(format!("{}: {e}", entry.rel)),
        }
    }
    problems
}

/// Przywraca snapshot do $HOME. Najpierw weryfikacja sum, potem
/// konflikt-check (bez --force istniejący różny plik = błąd i nic
/// nie jest pisane), na końcu atomowe zapisy bez symlinków.
pub fn restore_snapshot(home: &str, name: &str, force: bool) -> Result<Snapshot, String> {
    let snapshot = load_snapshot(home, name)?;
    let problems = verify_snapshot(home, &snapshot);
    if !problems.is_empty() {
        return Err(format!(
            "backup: snapshot {name} uszkodzony, nic nie przywrócono:\n  {}",
            problems.join("\n  ")
        ));
    }
    let home_path = Path::new(home);
    let base = backup_root(home).join(name).join("files");
    // Faza 1: konflikty i symlinki na drodze.
    let mut conflicts = Vec::new();
    for entry in &snapshot.entries {
        let dest = home_path.join(&entry.rel);
        if let Ok(meta) = std::fs::symlink_metadata(&dest) {
            if meta.file_type().is_symlink() {
                if !force {
                    conflicts.push(format!("{}: symlink w miejscu docelowym", entry.rel));
                }
            } else if meta.is_file() {
                let same = meta.len() == entry.size
                    && open_no_follow(&dest)
                        .and_then(|file| sha256_reader(file, entry.size))
                        .map(|(hash, _)| hash == entry.sha256)
                        .unwrap_or(false);
                if !same && !force {
                    conflicts.push(format!("{}: istnieje i różni się", entry.rel));
                }
            } else {
                conflicts.push(format!("{}: istnieje i nie jest plikiem", entry.rel));
            }
        }
        // Katalogi nadrzędne nie mogą być symlinkami.
        let mut parent = dest.parent().map(|p| p.to_path_buf());
        while let Some(dir) = parent {
            if dir == home_path {
                break;
            }
            if std::fs::symlink_metadata(&dir)
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false)
            {
                conflicts.push(format!("{}: katalog nadrzędny jest symlinkiem", entry.rel));
                break;
            }
            parent = dir.parent().map(|p| p.to_path_buf());
        }
    }
    if !conflicts.is_empty() {
        return Err(format!(
            "backup: restore {name} wstrzymany, nic nie zapisano (--force nadpisuje):\n  {}",
            conflicts.join("\n  ")
        ));
    }
    // Faza 2: zapisy atomowe (losowy tmp create_new + rename; rename
    // zastępuje ewentualny symlink, nie podąża za nim). Istniejących
    // katalogów (w tym HOME) nie chmodujemy.
    for entry in &snapshot.entries {
        let data = crate::secure_io::read_capped(&base.join(&entry.rel), entry.size)
            .map_err(|e| format!("backup: {}: {e}", entry.rel))?;
        if sha256_hex(&data) != entry.sha256 {
            return Err(format!(
                "backup: {}: SHA-256 zmieniło się w trakcie restore",
                entry.rel
            ));
        }
        let dest = home_path.join(&entry.rel);
        if let Some(parent) = dest.parent() {
            if parent != home_path {
                let rel_parent = parent.strip_prefix(home_path).unwrap_or(Path::new(""));
                ensure_dir_chain_private(home_path, rel_parent)?;
            }
            // Ponowna kontrola tuż przed zapisem (wyścig podmiany).
            let mut dir = Some(parent.to_path_buf());
            while let Some(current) = dir {
                if current == home_path {
                    break;
                }
                if std::fs::symlink_metadata(&current)
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(false)
                {
                    return Err(format!(
                        "backup: {}: katalog nadrzędny jest symlinkiem",
                        entry.rel
                    ));
                }
                dir = current.parent().map(|p| p.to_path_buf());
            }
        }
        crate::secure_io::write_private_atomic(
            &dest,
            &data,
            if entry.mode & 0o111 != 0 {
                0o700
            } else {
                0o600
            },
        )
        .map_err(|e| format!("backup: {}: {e}", entry.rel))?;
    }
    Ok(snapshot)
}

pub fn delete_snapshot(home: &str, name: &str) -> Result<(), String> {
    if !crate::mux::valid_session_name(name) {
        return Err(format!("backup: zła nazwa snapshotu: {name}"));
    }
    let dir = backup_root(home).join(name);
    match std::fs::symlink_metadata(&dir) {
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {}
        Ok(_) => return Err(format!("backup: {name}: nie jest katalogiem snapshotu")),
        Err(e) => return Err(format!("backup: {name}: {e}")),
    }
    // Tylko prawdziwy snapshot (z manifestem) da się usunąć tą drogą.
    load_snapshot(home, name)?;
    std::fs::remove_dir_all(&dir).map_err(|e| format!("backup: {name}: {e}"))
}

/// Zostawia `keep` najnowszych snapshotów, usuwa starsze.
/// Zwraca nazwy usuniętych.
pub fn prune_snapshots(home: &str, keep: usize) -> Vec<String> {
    let snapshots = list_snapshots(home);
    if snapshots.len() <= keep {
        return Vec::new();
    }
    let remove_count = snapshots.len() - keep;
    let mut removed = Vec::new();
    for snapshot in snapshots.iter().take(remove_count) {
        if delete_snapshot(home, &snapshot.name).is_ok() {
            removed.push(snapshot.name.clone());
        }
    }
    removed
}

// ---------------------------------------------------------------------------
// Builtin / CLI `backup`
// ---------------------------------------------------------------------------

pub fn cmd_backup(
    shell: Option<&mut Shell>,
    args: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let Some(home) = home_of(shell.as_deref()) else {
        let _ = writeln!(err, "zlom: backup: HOME nieustawione");
        return 1;
    };
    let sub = args.first().map(|s| s.as_str()).unwrap_or("list");
    match sub {
        "--help" | "-h" | "help" => {
            let _ = writeln!(out, "{USAGE}");
            0
        }
        "create" | "save" | "snapshot" => {
            let mut name: Option<String> = None;
            let mut keep: Option<usize> = None;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--keep" => {
                        i += 1;
                        keep = args.get(i).and_then(|v| v.parse().ok());
                        if keep.is_none() {
                            let _ = writeln!(err, "zlom: backup create --keep: podaj liczbę");
                            return 2;
                        }
                    }
                    other if other.starts_with("--keep=") => {
                        keep = other["--keep=".len()..].parse().ok();
                    }
                    other if !other.starts_with('-') && name.is_none() => {
                        name = Some(other.to_string());
                    }
                    other => {
                        let _ =
                            writeln!(err, "zlom: backup create: nieznana opcja {other}\n{USAGE}");
                        return 2;
                    }
                }
                i += 1;
            }
            match create_snapshot(&home, name.as_deref()) {
                Ok(snapshot) => {
                    let _ = writeln!(
                        out,
                        "backup {}: {} plików, {} B{} -> {}",
                        snapshot.name,
                        snapshot.entries.len(),
                        snapshot.total_bytes(),
                        if snapshot.skipped > 0 {
                            format!(", pominięto {}", snapshot.skipped)
                        } else {
                            String::new()
                        },
                        backup_root(&home).join(&snapshot.name).display()
                    );
                    if let Some(keep) = keep {
                        for removed in prune_snapshots(&home, keep) {
                            let _ = writeln!(
                                out,
                                "backup: usunięto stary snapshot {removed} (--keep {keep})"
                            );
                        }
                    }
                    0
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: {e}");
                    1
                }
            }
        }
        "list" | "ls" => {
            let snapshots = list_snapshots(&home);
            if snapshots.is_empty() {
                let _ = writeln!(out, "brak snapshotów (backup create [nazwa])");
            }
            for snapshot in &snapshots {
                let _ = writeln!(
                    out,
                    "{}  utworzony={}  plików={}  {} B",
                    snapshot.name,
                    snapshot.created,
                    snapshot.entries.len(),
                    snapshot.total_bytes()
                );
            }
            0
        }
        "show" => {
            let Some(name) = args.get(1) else {
                let _ = writeln!(err, "zlom: {USAGE}");
                return 2;
            };
            match load_snapshot(&home, name) {
                Ok(snapshot) => {
                    let _ = writeln!(
                        out,
                        "snapshot {} utworzony={} plików={} {} B pominięto={}",
                        snapshot.name,
                        snapshot.created,
                        snapshot.entries.len(),
                        snapshot.total_bytes(),
                        snapshot.skipped
                    );
                    for entry in &snapshot.entries {
                        let _ = writeln!(
                            out,
                            "  {}  {} B  sha256:{}",
                            entry.rel,
                            entry.size,
                            &entry.sha256[..12]
                        );
                    }
                    0
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: {e}");
                    1
                }
            }
        }
        "verify" => {
            let Some(name) = args.get(1) else {
                let _ = writeln!(err, "zlom: {USAGE}");
                return 2;
            };
            match load_snapshot(&home, name) {
                Ok(snapshot) => {
                    let problems = verify_snapshot(&home, &snapshot);
                    if problems.is_empty() {
                        let _ = writeln!(
                            out,
                            "backup {name}: OK ({} plików, SHA-256 zgodne)",
                            snapshot.entries.len()
                        );
                        0
                    } else {
                        for problem in &problems {
                            let _ = writeln!(err, "zlom: backup {name}: {problem}");
                        }
                        1
                    }
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: {e}");
                    1
                }
            }
        }
        "restore" => {
            let force = args.iter().any(|a| a == "--force" || a == "-f");
            let Some(name) = args.get(1).filter(|a| !a.starts_with('-')) else {
                let _ = writeln!(err, "zlom: {USAGE}");
                return 2;
            };
            match restore_snapshot(&home, name, force) {
                Ok(snapshot) => {
                    let _ = writeln!(
                        out,
                        "backup {name}: przywrócono {} plików (sesje/config/pluginy)",
                        snapshot.entries.len()
                    );
                    0
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: {e}");
                    1
                }
            }
        }
        "delete" | "rm" => {
            let Some(name) = args.get(1) else {
                let _ = writeln!(err, "zlom: {USAGE}");
                return 2;
            };
            match delete_snapshot(&home, name) {
                Ok(()) => {
                    let _ = writeln!(out, "backup {name}: usunięty");
                    0
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: {e}");
                    1
                }
            }
        }
        other => {
            let _ = writeln!(err, "zlom: backup: nieznana akcja {other}\n{USAGE}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_home(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("zlom-backup-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".zlom/sessions")).unwrap();
        std::fs::create_dir_all(dir.join(".zlom/plugins/witaj")).unwrap();
        std::fs::write(dir.join(".zlomrc"), "alias ll='ls -l'\n").unwrap();
        std::fs::write(
            dir.join(".zlom/config.rdza"),
            "zlom {\n  theme = \"color\"\n}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join(".zlom/sessions/dom.rdza"),
            "session {\n  name = \"dom\"\n}\n",
        )
        .unwrap();
        std::fs::write(dir.join(".zlom/plugins/stary.zlom"), "echo stary\n").unwrap();
        std::fs::write(
            dir.join(".zlom/plugins/witaj/plugin.rdza"),
            "plugin {\n  name = \"witaj\"\n}\n",
        )
        .unwrap();
        // Poza zakresem: historia i sockety mux nie trafiają do snapshotu.
        std::fs::write(dir.join(".zlom_history"), "sekretna komenda\n").unwrap();
        dir
    }

    #[test]
    fn sha256_known_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn backup_create_verify_restore_roundtrip() {
        let home = temp_home("roundtrip");
        let home_s = home.to_string_lossy().to_string();
        let snapshot = create_snapshot(&home_s, Some("przed-zmiana")).unwrap();
        let rels: Vec<&str> = snapshot.entries.iter().map(|e| e.rel.as_str()).collect();
        assert!(rels.contains(&".zlomrc"));
        assert!(rels.contains(&".zlom/config.rdza"));
        assert!(rels.contains(&".zlom/sessions/dom.rdza"));
        assert!(rels.contains(&".zlom/plugins/witaj/plugin.rdza"));
        assert!(!rels.iter().any(|r| r.contains("history")));
        assert!(verify_snapshot(&home_s, &snapshot).is_empty());
        // Manifest roundtrip.
        let parsed = parse_manifest(&serialize_manifest(&snapshot)).unwrap();
        assert_eq!(parsed, snapshot);
        // Zmiana pliku: restore bez --force odmawia i nic nie pisze.
        std::fs::write(home.join(".zlom/config.rdza"), "zmieniony\n").unwrap();
        let err = restore_snapshot(&home_s, "przed-zmiana", false).unwrap_err();
        assert!(err.contains("--force"), "{err}");
        assert_eq!(
            std::fs::read_to_string(home.join(".zlom/config.rdza")).unwrap(),
            "zmieniony\n"
        );
        // Z --force wraca oryginał; usunięta sesja też wraca.
        std::fs::remove_file(home.join(".zlom/sessions/dom.rdza")).unwrap();
        restore_snapshot(&home_s, "przed-zmiana", true).unwrap();
        assert!(std::fs::read_to_string(home.join(".zlom/config.rdza"))
            .unwrap()
            .contains("color"));
        assert!(home.join(".zlom/sessions/dom.rdza").is_file());
        // Uszkodzony snapshot: verify i restore odmawiają.
        let stored = backup_root(&home_s).join("przed-zmiana/files/.zlom/config.rdza");
        std::fs::write(&stored, "podmieniony\n").unwrap();
        let loaded = load_snapshot(&home_s, "przed-zmiana").unwrap();
        assert!(!verify_snapshot(&home_s, &loaded).is_empty());
        assert!(restore_snapshot(&home_s, "przed-zmiana", true).is_err());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn backup_names_paths_and_prune() {
        assert!(valid_backup_rel(".zlomrc"));
        assert!(valid_backup_rel(".zlom/sessions/dom.rdza"));
        assert!(!valid_backup_rel("../.zlomrc"));
        assert!(!valid_backup_rel("/etc/passwd"));
        assert!(!valid_backup_rel(".zlom/backups/x/files/.zlomrc"));
        assert!(!valid_backup_rel(".ssh/id_rsa"));
        let home = temp_home("prune");
        let home_s = home.to_string_lossy().to_string();
        assert!(create_snapshot(&home_s, Some("../zla")).is_err());
        for name in ["s1", "s2", "s3"] {
            create_snapshot(&home_s, Some(name)).unwrap();
        }
        assert_eq!(list_snapshots(&home_s).len(), 3);
        let removed = prune_snapshots(&home_s, 1);
        assert_eq!(removed.len(), 2);
        let left = list_snapshots(&home_s);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].name, "s3");
        assert!(delete_snapshot(&home_s, "s3").is_ok());
        assert!(delete_snapshot(&home_s, "s3").is_err());
        let _ = std::fs::remove_dir_all(&home);
    }
}

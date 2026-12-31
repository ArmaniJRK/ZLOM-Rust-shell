//! SWAPSRV — serwer modułów/bibliotek, rdzeń Rust, zero zależności.
//!
//! Udostępnia moduły z katalogu przez TCP (podzbiór HTTP/1.1):
//! lista, metadata JSON i pobieranie artefaktu z nagłówkiem SHA-256.
//! Domyślnie read-only i tylko localhost; upload wymaga tokenu
//! i jawnej flagi zgody `--allow-upload`.

pub mod audit;
pub mod format;
pub mod limits;
pub mod mould_core;
pub mod platform;
pub mod replication;
pub mod sha256;

use limits::{Identity, RateLimiter};
pub use limits::{Limits, UserAccount};

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct Config {
    pub bind: String,
    pub root: PathBuf,
    pub token: Option<String>,
    pub upload: bool,
    pub audit_log: Option<PathBuf>,
    pub max_body: usize,
    pub timeout_secs: u64,
    pub signing_key: Option<String>,
    pub require_signature: bool,
    /// Konta użytkowników (własne tokeny, prawo publikacji, limity).
    /// Puste = tylko stary pojedynczy `token` albo anonimowy localhost.
    pub users: Vec<UserAccount>,
    /// Domyślne limity (blok `limits {}`); limity użytkownika je nadpisują.
    pub limits: Limits,
    /// Endpoint manifestu replikacji `GET /replication/manifest`.
    pub replication: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            bind: "127.0.0.1:7421".into(),
            root: PathBuf::from("modules"),
            token: None,
            upload: false,
            audit_log: None,
            max_body: 64 * 1024 * 1024,
            timeout_secs: 10,
            signing_key: None,
            require_signature: false,
            users: Vec::new(),
            limits: Limits::default(),
            replication: true,
        }
    }
}

impl Config {
    /// Config z pliku swapsrv.rdza (format .rdza):
    /// server { bind = "127.0.0.1:7421" root = "modules" token = "" upload = false }
    pub fn from_rdza(text: &str) -> Result<Config, String> {
        let doc = format::parse(text)?;
        let mut cfg = Config::default();
        // Duplikat bloku server/limits: block() brał pierwszy po cichu,
        // więc drugi (np. z tokenem) był ignorowany bez ostrzeżenia.
        for name in ["server", "limits"] {
            if doc.blocks_named(name).count() > 1 {
                return Err(format!("config: duplikat bloku {name}"));
            }
        }
        if let Some(s) = doc.block("server") {
            if let Some(v) = get_str_checked(s, "bind")? {
                cfg.bind = v.to_string();
            }
            if let Some(v) = get_str_checked(s, "root")? {
                cfg.root = PathBuf::from(v);
            }
            if let Some(v) = get_str_checked(s, "token")? {
                if !v.is_empty() {
                    cfg.token = Some(v.to_string());
                }
            }
            if let Some(v) = get_bool_checked(s, "upload")? {
                cfg.upload = v;
            }
            if let Some(v) = get_str_checked(s, "signing_key")? {
                if !v.is_empty() {
                    cfg.signing_key = Some(v.to_string());
                }
            }
            if let Some(v) = get_bool_checked(s, "require_signature")? {
                cfg.require_signature = v;
            }
            if let Some(v) = get_str_checked(s, "audit_log")? {
                if !v.is_empty() {
                    cfg.audit_log = Some(PathBuf::from(v));
                }
            }
            if let Some(v) = get_bool_checked(s, "replication")? {
                cfg.replication = v;
            }
        }
        // limits { rate_per_minute = 120 quota_bytes = ... } — domyślne
        if let Some(b) = doc.block("limits") {
            cfg.limits = limits_from_block(b)?;
        }
        // user { name = "alice" token = "..." upload = true ... } — powtarzalny
        for b in doc.blocks_named("user") {
            let name = get_str_checked(b, "name")?.unwrap_or("").to_string();
            let token = get_str_checked(b, "token")?.unwrap_or("").to_string();
            if !valid_name(&name) {
                return Err(format!("user: nieprawidłowa nazwa {name:?}"));
            }
            if token.is_empty() {
                return Err(format!("user {name}: brak tokenu"));
            }
            if cfg.users.iter().any(|u| u.name == name) {
                return Err(format!("user {name}: duplikat nazwy"));
            }
            if cfg.users.iter().any(|u| u.token == token) {
                return Err(format!(
                    "user {name}: token już użyty przez innego użytkownika"
                ));
            }
            cfg.users.push(UserAccount {
                name,
                token,
                upload: get_bool_checked(b, "upload")?.unwrap_or(false),
                limits: limits_from_block(b)?,
            });
        }
        Ok(cfg)
    }
}

/// Jak get_str, ale klucz obecny o złym typie (np. `bind = 123`,
/// `upload = "yes"`) to błąd configu, nie ciche pominięcie wartości
/// i start z domyślnymi ustawieniami.
fn get_str_checked<'a>(block: &'a format::Block, key: &str) -> Result<Option<&'a str>, String> {
    match block.get(key) {
        None => Ok(None),
        Some(v) => v
            .as_str()
            .map(Some)
            .ok_or_else(|| format!("{key}: oczekiwano tekstu")),
    }
}

fn get_bool_checked(block: &format::Block, key: &str) -> Result<Option<bool>, String> {
    match block.get(key) {
        None => Ok(None),
        Some(v) => v
            .as_bool()
            .map(Some)
            .ok_or_else(|| format!("{key}: oczekiwano true/false")),
    }
}

fn get_u64(block: &format::Block, key: &str) -> Result<Option<u64>, String> {
    match block.get(key) {
        None => Ok(None),
        Some(format::Value::Number(n)) => n
            .parse::<u64>()
            .map(Some)
            .map_err(|_| format!("{key}: oczekiwano liczby całkowitej >= 0, jest {n}")),
        Some(format::Value::String(s)) => s
            .parse::<u64>()
            .map(Some)
            .map_err(|_| format!("{key}: oczekiwano liczby całkowitej >= 0, jest {s:?}")),
        Some(_) => Err(format!("{key}: oczekiwano liczby")),
    }
}

fn limits_from_block(block: &format::Block) -> Result<Limits, String> {
    Ok(Limits {
        rate_per_minute: get_u64(block, "rate_per_minute")?,
        transfer_bytes_per_minute: get_u64(block, "transfer_bytes_per_minute")?,
        max_artifact_bytes: get_u64(block, "max_artifact_bytes")?,
        quota_bytes: get_u64(block, "quota_bytes")?,
    })
}

pub(crate) fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && !s.starts_with('.')
        && !s.contains("..")
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = (a.len() ^ b.len()) as u32;
    let n = a.len().max(b.len());
    for i in 0..n {
        diff |= (*a.get(i).unwrap_or(&0) ^ *b.get(i).unwrap_or(&0)) as u32;
    }
    diff == 0
}

pub fn hmac_sha256_hex(key: &str, data: &[u8]) -> String {
    let mut k = key.as_bytes().to_vec();
    if k.len() > 64 {
        k = hex_bytes(&sha256::sha256_hex(&k));
    }
    k.resize(64, 0);
    let ipad: Vec<u8> = k.iter().map(|b| b ^ 0x36).collect();
    let opad: Vec<u8> = k.iter().map(|b| b ^ 0x5c).collect();
    let inner = hex_bytes(&sha256::sha256_hex(&[ipad, data.to_vec()].concat()));
    sha256::sha256_hex(&[opad, inner].concat())
}
fn hex_bytes(h: &str) -> Vec<u8> {
    (0..h.len())
        .step_by(2)
        .filter_map(|i| u8::from_str_radix(&h[i..i + 2], 16).ok())
        .collect()
}

/// Canonical path must stay inside canonical root (symlink escape check).
pub(crate) fn inside_root(root: &Path, path: &Path) -> bool {
    let (Ok(r), Ok(p)) = (root.canonicalize(), path.canonicalize()) else {
        return false;
    };
    p.starts_with(&r)
}
fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            if i + 2 >= b.len() {
                return None;
            }
            out.push(u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).ok()?, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Rodzaj artefaktu przechowywanego w SWAPSRV: nie tylko źródła
/// i moduły, także gotowe biblioteki Rust i binarki.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtifactKind {
    Source,
    Rlib,
    Dylib,
    StaticLib,
    Object,
    Binary,
    RdzaPackage,
}
impl ArtifactKind {
    pub fn name(self) -> &'static str {
        match self {
            ArtifactKind::Source => "source",
            ArtifactKind::Rlib => "rlib",
            ArtifactKind::Dylib => "dylib",
            ArtifactKind::StaticLib => "staticlib",
            ArtifactKind::Object => "object",
            ArtifactKind::Binary => "binary",
            ArtifactKind::RdzaPackage => "rdza-package",
        }
    }
    pub fn parse(s: &str) -> Option<ArtifactKind> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "source" | "src" | "module" => ArtifactKind::Source,
            "rlib" => ArtifactKind::Rlib,
            "dylib" | "so" | "cdylib" | "shared" => ArtifactKind::Dylib,
            "staticlib" | "a" | "static" => ArtifactKind::StaticLib,
            "object" | "o" | "obj" => ArtifactKind::Object,
            "binary" | "bin" | "executable" => ArtifactKind::Binary,
            "rdza-package" | "rdza" | "package" => ArtifactKind::RdzaPackage,
            _ => return None,
        })
    }
    /// Wnioskowanie z nazwy pliku i magic bytes.
    pub fn infer(file: &str, body: &[u8]) -> ArtifactKind {
        let lower = file.to_ascii_lowercase();
        if lower.ends_with(".rlib") {
            return ArtifactKind::Rlib;
        }
        if lower.ends_with(".so") || lower.contains(".so.") {
            return ArtifactKind::Dylib;
        }
        if lower.ends_with(".a") {
            return ArtifactKind::StaticLib;
        }
        if lower.ends_with(".o") {
            return ArtifactKind::Object;
        }
        if lower.ends_with(".rdza") {
            return ArtifactKind::RdzaPackage;
        }
        if body.starts_with(b"\x7fELF") && !file.contains('.') {
            return ArtifactKind::Binary;
        }
        ArtifactKind::Source
    }
    /// Walidacja magic bytes; źródła bez wymogu.
    pub fn validate(self, body: &[u8]) -> Result<(), String> {
        let elf = body.starts_with(b"\x7fELF");
        let ar = body.starts_with(b"!<arch>\n");
        match self {
            ArtifactKind::Rlib | ArtifactKind::StaticLib if !ar => {
                Err(format!("{}: oczekiwano archiwum ar (!<arch>)", self.name()))
            }
            ArtifactKind::Dylib | ArtifactKind::Object | ArtifactKind::Binary if !elf => {
                Err(format!("{}: oczekiwano pliku ELF", self.name()))
            }
            ArtifactKind::RdzaPackage => {
                let text = std::str::from_utf8(body)
                    .map_err(|_| "rdza-package: nie jest tekstem .rdza".to_string())?;
                crate::format::parse(text)
                    .map(|_| ())
                    .map_err(|e| format!("rdza-package: {e}"))
            }
            _ => Ok(()),
        }
    }
    pub fn default_executable(self) -> bool {
        matches!(self, ArtifactKind::Binary | ArtifactKind::Dylib)
    }
}

#[derive(Debug, Clone)]
pub struct VersionInfo {
    pub version: String,
    pub file: String,
    pub size: u64,
    pub sha256: String,
    pub signature: String,
    pub description: String,
    pub language: String,
    pub platform: String,
    pub kind: String,
    pub arch: String,
    pub rustc: String,
    pub abi: String,
    pub executable: bool,
    pub owner: String,
}

fn payload_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok().map(|e| e.path()))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
        .into_iter()
        .filter(|p| {
            p.is_file()
                && !p
                    .symlink_metadata()
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(true)
        })
        .filter(|p| p.file_name().map(|n| n != "module.rdza").unwrap_or(true))
        .collect();
    files.sort();
    files
}

fn artifact_info(root: &Path, name: &str, version: &str, file: &Path) -> Option<VersionInfo> {
    let dir = root.join(name).join(version);
    if !inside_root(root, &dir) || !inside_root(root, file) {
        return None;
    }
    let data = fs::read(file).ok()?;
    let fname = file.file_name()?.to_string_lossy().into_owned();
    let (mut signature, mut description, mut language, mut platform) =
        (String::new(), String::new(), String::new(), String::new());
    let (mut kind, mut arch, mut rustc, mut abi, mut executable) = (
        String::new(),
        String::new(),
        String::new(),
        String::new(),
        false,
    );
    let mut owner = String::new();
    // Metadata per artefakt: meta/<plik>.rdza, fallback module.rdza (zgodność).
    for meta_path in [
        dir.join("meta").join(format!("{fname}.rdza")),
        dir.join("module.rdza"),
    ] {
        if let Ok(meta) = fs::read_to_string(&meta_path) {
            if let Ok(doc) = format::parse(&meta) {
                if let Some(m) = doc.block("module") {
                    let get = |k: &str, cur: &str| {
                        if cur.is_empty() {
                            m.get_str(k).unwrap_or("").to_string()
                        } else {
                            cur.to_string()
                        }
                    };
                    signature = get("signature", &signature);
                    description = get("description", &description);
                    language = get("language", &language);
                    platform = get("platform", &platform);
                    kind = get("kind", &kind);
                    arch = get("arch", &arch);
                    rustc = get("rustc", &rustc);
                    abi = get("abi", &abi);
                    owner = get("owner", &owner);
                    if let Some(v) = m.get_bool("executable") {
                        executable = v;
                    }
                }
            }
        }
        if !kind.is_empty() {
            break;
        }
    }
    if let Some(p) = crate::platform::Platform::parse(&platform) {
        platform = p.name().to_string();
    }
    if kind.is_empty() {
        kind = ArtifactKind::infer(&fname, &data).name().to_string();
    }
    if arch.is_empty() {
        arch = match platform.as_str() {
            "android-arm64" | "termux-aarch64" => "aarch64",
            "android-arm" | "termux-arm" => "arm",
            "linux-x86_64" => "x86_64",
            "linux-i386" => "i386",
            _ => "",
        }
        .to_string();
    }
    if language.is_empty() {
        language = match file.extension().and_then(|e| e.to_str()) {
            Some("py") => "python",
            Some("rb") => "ruby",
            Some("js") | Some("mjs") => "node",
            Some("kt") | Some("kts") => "kotlin",
            Some("c") | Some("h") => "c",
            Some("cpp") | Some("cc") | Some("cxx") => "cpp",
            Some("rs") | Some("rlib") => "rust",
            _ => "",
        }
        .to_string();
    }
    Some(VersionInfo {
        version: version.to_string(),
        file: fname,
        size: data.len() as u64,
        sha256: sha256::sha256_hex(&data),
        signature,
        description,
        language,
        platform,
        kind,
        arch,
        rustc,
        abi,
        executable,
        owner,
    })
}

/// Wszystkie artefakty danej wersji (źródła, .rlib, .so, .a, .o,
/// binarki, paczki .rdza mogą współistnieć pod jedną wersją).
pub fn artifacts(root: &Path, name: &str, version: &str) -> Vec<VersionInfo> {
    let dir = root.join(name).join(version);
    payload_files(&dir)
        .iter()
        .filter_map(|f| artifact_info(root, name, version, f))
        .collect()
}

fn version_info(root: &Path, name: &str, version: &str) -> Option<VersionInfo> {
    artifacts(root, name, version).into_iter().next()
}

/// Wybór artefaktu po kind/platform (puste = dowolny; bez filtra
/// preferowane źródło, potem pierwszy posortowany).
pub fn select_artifact(
    root: &Path,
    name: &str,
    version: &str,
    kind: Option<&str>,
    platform: Option<&str>,
) -> Option<VersionInfo> {
    let all = artifacts(root, name, version);
    let plat = platform
        .and_then(crate::platform::Platform::parse)
        .map(|p| p.name().to_string());
    let mut cand: Vec<VersionInfo> = all
        .into_iter()
        .filter(|v| {
            kind.map(|k| ArtifactKind::parse(k).map(|kk| kk.name()) == Some(v.kind.as_str()))
                .unwrap_or(true)
                && plat
                    .as_deref()
                    .map(|p| {
                        v.platform == p
                            || crate::platform::Platform::parse(&v.platform)
                                .map(|vp| {
                                    crate::platform::Platform::parse(p)
                                        .map(|hp| vp.runs_on(hp))
                                        .unwrap_or(false)
                                })
                                .unwrap_or(false)
                    })
                    .unwrap_or(true)
        })
        .collect();
    cand.sort_by_key(|v| if v.kind == "source" { 0 } else { 1 });
    cand.into_iter().next()
}

pub fn list_modules(root: &Path) -> Vec<(String, Vec<VersionInfo>)> {
    let mut out = Vec::new();
    if let Ok(entries) = fs::read_dir(root) {
        let mut names: Vec<String> = entries
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| valid_name(n))
            .collect();
        names.sort();
        for name in names {
            let mut versions = Vec::new();
            if let Ok(ventries) = fs::read_dir(root.join(&name)) {
                let mut vs: Vec<String> = ventries
                    .filter_map(|e| e.ok())
                    .filter(|e| e.path().is_dir())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| valid_name(n))
                    .collect();
                vs.sort();
                for v in vs {
                    versions.extend(artifacts(root, &name, &v));
                }
            }
            if !versions.is_empty() {
                out.push((name, versions));
            }
        }
    }
    out
}

fn json_escape(s: &str) -> String {
    s.chars()
        .flat_map(|c| match c {
            '"' => "\\\"".chars().collect::<Vec<_>>(),
            '\\' => "\\\\".chars().collect(),
            c if (c as u32) < 0x20 => format!("\\u{:04x}", c as u32).chars().collect(),
            c => vec![c],
        })
        .collect()
}

fn module_json(name: &str, versions: &[VersionInfo]) -> String {
    let vs: Vec<String> = versions
        .iter()
        .map(|v| {
            format!(
                "{{\"version\":\"{}\",\"file\":\"{}\",\"size\":{},\"sha256\":\"{}\",\"signature\":\"{}\",\"description\":\"{}\",\"language\":\"{}\",\"platform\":\"{}\",\"kind\":\"{}\",\"arch\":\"{}\",\"rustc\":\"{}\",\"abi\":\"{}\",\"executable\":{},\"owner\":\"{}\"}}",
                json_escape(&v.version),
                json_escape(&v.file),
                v.size,
                v.sha256,
                json_escape(&v.signature),
                json_escape(&v.description),
                json_escape(&v.language),
                json_escape(&v.platform),
                json_escape(&v.kind),
                json_escape(&v.arch),
                json_escape(&v.rustc),
                json_escape(&v.abi),
                v.executable,
                json_escape(&v.owner)
            )
        })
        .collect();
    format!(
        "{{\"name\":\"{}\",\"versions\":[{}]}}",
        json_escape(name),
        vs.join(",")
    )
}

struct Request {
    method: String,
    path: String,
    token: Option<String>,
    sha256: Option<String>,
    signature: Option<String>,
    force: bool,
    keep_extension: bool,
    kind: Option<String>,
    platform: Option<String>,
    arch: Option<String>,
    rustc: Option<String>,
    abi: Option<String>,
    executable: bool,
    body: Vec<u8>,
}

fn audit(cfg: &Config, event: &str) {
    if let Some(path) = &cfg.audit_log {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(path) {
            let clean: String = event
                .chars()
                .map(|c| if (c as u32) < 0x20 { '?' } else { c })
                .take(512)
                .collect();
            let _ = writeln!(f, "{ts} {clean}");
        }
    }
}

fn read_request(stream: &mut TcpStream, cfg: &Config) -> Option<Request> {
    let deadline = Instant::now() + Duration::from_secs(cfg.timeout_secs.max(1));
    let _ = stream.set_read_timeout(Some(Duration::from_secs(cfg.timeout_secs.max(1))));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(cfg.timeout_secs.max(1))));
    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    let header_end;
    loop {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = find(&buf, b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        if buf.len() > 16 * 1024 || Instant::now() > deadline {
            return None;
        }
    }
    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let mut lines = head.lines();
    let first = lines.next()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    let version = parts.next()?;
    if parts.next().is_some()
        || !matches!(version, "HTTP/1.1" | "HTTP/1.0")
        || !matches!(method.as_str(), "GET" | "PUT")
        || !path.starts_with('/')
        || path.len() > 2048
        || path.chars().any(|c| (c as u32) < 0x20)
    {
        return None;
    }
    let mut token = None;
    let mut sha256 = None;
    let mut signature = None;
    let mut force = false;
    let mut keep_extension = false;
    let (mut kind, mut platform, mut arch, mut rustc, mut abi) = (None, None, None, None, None);
    let mut executable = false;
    let mut content_length = 0usize;
    let mut seen_cl = false;
    let mut header_count = 0usize;
    for line in lines {
        header_count += 1;
        if header_count > 64
            || line.len() > 8192
            || line.chars().any(|c| (c as u32) < 0x20 && c != '\t')
        {
            return None;
        }
        if let Some((k, v)) = line.split_once(':') {
            let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
            match k.as_str() {
                "authorization" => {
                    token = v.strip_prefix("Bearer ").map(|s| s.to_string());
                }
                "x-swap-token" => token = Some(v.to_string()),
                "x-sha256" => sha256 = Some(v.to_string()),
                "x-signature" => signature = Some(v.to_string()),
                "x-force" => force = v == "1" || v.eq_ignore_ascii_case("true"),
                "x-keep-extension" => keep_extension = v == "1" || v.eq_ignore_ascii_case("true"),
                "x-artifact-kind" => kind = Some(v.to_string()),
                "x-artifact-platform" => platform = Some(v.to_string()),
                "x-artifact-arch" => arch = Some(v.to_string()),
                "x-artifact-rustc" => rustc = Some(v.to_string()),
                "x-artifact-abi" => abi = Some(v.to_string()),
                "x-executable" => executable = v == "1" || v.eq_ignore_ascii_case("true"),
                "content-length" => {
                    if seen_cl {
                        return None;
                    }
                    seen_cl = true;
                    content_length = v.parse().ok()?;
                }
                "transfer-encoding" => return None,
                _ => {}
            }
        }
    }
    if content_length > cfg.max_body {
        return None;
    }
    let mut body = buf[header_end..].to_vec();
    while body.len() < content_length {
        if Instant::now() > deadline + Duration::from_secs(cfg.timeout_secs.max(1)) {
            return None;
        }
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    if body.len() < content_length {
        return None;
    }
    body.truncate(content_length);
    Some(Request {
        method,
        path,
        token,
        sha256,
        signature,
        force,
        keep_extension,
        kind,
        platform,
        arch,
        rustc,
        abi,
        executable,
        body,
    })
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Wartości nagłówków pochodzą m.in. z metadata module.rdza i nazw
/// plików na dysku — CR/LF w wartości wstrzyknąłby dodatkowe
/// nagłówki do odpowiedzi/zapytania (header injection). Znaki
/// sterujące zamieniamy na '?'.
fn sanitize_header_value(v: &str) -> String {
    v.chars()
        .map(|c| {
            if (c as u32) < 0x20 || c as u32 == 0x7f {
                '?'
            } else {
                c
            }
        })
        .collect()
}

fn respond(
    stream: &mut TcpStream,
    status: &str,
    ctype: &str,
    body: &[u8],
    extra: &[(&str, String)],
) {
    let mut head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nContent-Security-Policy: default-src 'none'\r\nCache-Control: no-store\r\n",
        body.len()
    );
    for (k, v) in extra {
        head.push_str(&format!("{k}: {}\r\n", sanitize_header_value(v)));
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
}

/// Suma bajtów artefaktów należących do użytkownika (metadata
/// `owner`) — podstawa quota_bytes, trwała między restartami.
pub fn owned_bytes(root: &Path, owner: &str) -> u64 {
    list_modules(root)
        .iter()
        .flat_map(|(_, vs)| vs.iter())
        .filter(|v| v.owner == owner)
        .map(|v| v.size)
        .sum()
}

/// Rozpoznaje zapytanie: token użytkownika, stary pojedynczy token
/// albo anonim (tylko gdy config nie ma żadnego tokenu/użytkowników).
/// Porównania tokenów constant-time, bez wczesnego wyjścia po trafieniu.
fn identity(cfg: &Config, req: &Request) -> Option<Identity> {
    // Bez tokenu i użytkowników w configu serwer jest anonimowy
    // (localhost), niezależnie od tokenu przesłanego przez klienta.
    if cfg.token.is_none() && cfg.users.is_empty() {
        return Some(Identity {
            name: "anonymous".into(),
            upload: false,
            authenticated: false,
            limits: cfg.limits.clone(),
        });
    }
    if let Some(tok) = &req.token {
        let mut found: Option<&UserAccount> = None;
        for u in &cfg.users {
            if constant_time_eq(tok.as_bytes(), u.token.as_bytes()) {
                found = Some(u);
            }
        }
        if let Some(u) = found {
            return Some(Identity {
                name: u.name.clone(),
                upload: u.upload,
                authenticated: true,
                limits: cfg.limits.effective(&u.limits),
            });
        }
        if let Some(t) = &cfg.token {
            if constant_time_eq(tok.as_bytes(), t.as_bytes()) {
                return Some(Identity {
                    name: "token".into(),
                    upload: true,
                    authenticated: true,
                    limits: cfg.limits.clone(),
                });
            }
        }
        return None;
    }
    None
}

/// Stan współdzielony serwera: liczniki limitów i zamek publikacji
/// (quota sprawdzana i zapisywana atomowo względem innych PUT).
pub struct ServerState {
    limiter: RateLimiter,
    upload_lock: std::sync::Mutex<()>,
}

impl ServerState {
    pub fn new() -> ServerState {
        ServerState {
            limiter: RateLimiter::new(),
            upload_lock: std::sync::Mutex::new(()),
        }
    }
}

impl Default for ServerState {
    fn default() -> Self {
        Self::new()
    }
}

fn rate_limited(stream: &mut TcpStream, retry_after: u64, what: &str) {
    respond(
        stream,
        "429 Too Many Requests",
        "text/plain",
        format!("rate limit ({what}), retry after {retry_after}s\n").as_bytes(),
        &[("Retry-After", retry_after.to_string())],
    );
}

fn send_artifact(
    cfg: &Config,
    state: &ServerState,
    id: &Identity,
    stream: &mut TcpStream,
    name: &str,
    version: &str,
    info: &VersionInfo,
) {
    if let Some(max) = id.limits.max_artifact_bytes {
        if info.size > max {
            audit(
                cfg,
                &format!(
                    "download-reject-size {name}/{version}/{} user={}",
                    info.file, id.name
                ),
            );
            respond(
                stream,
                "413 Payload Too Large",
                "text/plain",
                format!(
                    "artifact {} B exceeds max_artifact_bytes {max} for user {}\n",
                    info.size, id.name
                )
                .as_bytes(),
                &[],
            );
            return;
        }
    }
    if let Err(retry) = state.limiter.check_transfer(
        &format!("user:{}", id.name),
        id.limits.transfer_bytes_per_minute,
        info.size,
        limits::now_secs(),
    ) {
        audit(
            cfg,
            &format!("download-reject-transfer {name}/{version} user={}", id.name),
        );
        rate_limited(stream, retry, "transfer");
        return;
    }
    audit(
        cfg,
        &format!("download {name}/{version}/{} user={}", info.file, id.name),
    );
    let data = fs::read(cfg.root.join(name).join(version).join(&info.file)).unwrap_or_default();
    respond(
        stream,
        "200 OK",
        "application/octet-stream",
        &data,
        &[
            ("X-Sha256", info.sha256.clone()),
            ("X-Signature", info.signature.clone()),
            ("X-Artifact-Kind", info.kind.clone()),
            ("X-Artifact-Platform", info.platform.clone()),
            ("X-Artifact-Arch", info.arch.clone()),
            ("X-Artifact-Rustc", info.rustc.clone()),
            ("X-Artifact-Abi", info.abi.clone()),
            (
                "X-Executable",
                if info.executable {
                    "1".into()
                } else {
                    "0".into()
                },
            ),
            (
                "Content-Disposition",
                format!("attachment; filename=\"{}\"", info.file),
            ),
        ],
    );
}

fn handle(cfg: &Config, state: &ServerState, stream: &mut TcpStream) {
    let Some(req) = read_request(stream, cfg) else {
        respond(
            stream,
            "400 Bad Request",
            "text/plain",
            b"bad request\n",
            &[],
        );
        return;
    };
    let path = req.path.split('?').next().unwrap_or("/").to_string();
    let query = req
        .path
        .split_once('?')
        .map(|(_, q)| q.to_string())
        .unwrap_or_default();
    let qparam = |key: &str| {
        query
            .split('&')
            .filter_map(|kv| kv.split_once('='))
            .find(|(k, _)| *k == key)
            .and_then(|(_, v)| percent_decode(v))
    };
    let (q_kind, q_platform) = (qparam("kind"), qparam("platform"));
    let seg_owned: Vec<String> = match path
        .trim_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .map(percent_decode)
        .collect::<Option<Vec<_>>>()
    {
        Some(v) => v,
        None => {
            respond(
                stream,
                "400 Bad Request",
                "text/plain",
                b"bad encoding\n",
                &[],
            );
            return;
        }
    };
    let seg: Vec<&str> = seg_owned.iter().map(|s| s.as_str()).collect();
    let peer = stream
        .peer_addr()
        .map(|a| a.ip().to_string())
        .unwrap_or_default();
    let id = identity(cfg, &req);
    // Limit zapytań per użytkownik; bez poprawnego tokenu per IP
    // (tylko gdy ustawiony domyślny limits.rate_per_minute).
    let (rate_key, rate_limit) = match &id {
        Some(i) => (format!("user:{}", i.name), i.limits.rate_per_minute),
        None => (format!("ip:{peer}"), cfg.limits.rate_per_minute),
    };
    if let Err(retry) = state
        .limiter
        .check_request(&rate_key, rate_limit, limits::now_secs())
    {
        audit(
            cfg,
            &format!("rate-limit {} {} key={rate_key}", req.method, path),
        );
        rate_limited(stream, retry, "requests");
        return;
    }

    // GET / — lista modułów (publiczna, bez artefaktów)
    if req.method == "GET" && seg.is_empty() {
        if id.is_none() {
            audit(cfg, "auth-fail GET /");
            respond(
                stream,
                "401 Unauthorized",
                "text/plain",
                b"token required\n",
                &[],
            );
            return;
        }
        let mut mods = list_modules(&cfg.root);
        if q_kind.is_some() || q_platform.is_some() {
            for (_, vs) in mods.iter_mut() {
                vs.retain(|v| {
                    q_kind
                        .as_deref()
                        .map(|k| {
                            ArtifactKind::parse(k).map(|kk| kk.name()) == Some(v.kind.as_str())
                        })
                        .unwrap_or(true)
                        && q_platform
                            .as_deref()
                            .map(|p| v.platform == p)
                            .unwrap_or(true)
                });
            }
            mods.retain(|(_, vs)| !vs.is_empty());
        }
        let items: Vec<String> = mods.iter().map(|(n, vs)| module_json(n, vs)).collect();
        let body = format!(
            "{{\"server\":\"swapsrv\",\"modules\":[{}]}}",
            items.join(",")
        );
        respond(stream, "200 OK", "application/json", body.as_bytes(), &[]);
        return;
    }

    // GET /replication/manifest — manifest do synchronizacji serwerów
    if req.method == "GET" && seg == ["replication", "manifest"] {
        let Some(id) = &id else {
            audit(cfg, "auth-fail GET /replication/manifest");
            respond(
                stream,
                "401 Unauthorized",
                "text/plain",
                b"token required\n",
                &[],
            );
            return;
        };
        if !cfg.replication {
            respond(
                stream,
                "403 Forbidden",
                "text/plain",
                b"replication disabled in config\n",
                &[],
            );
            return;
        }
        audit(cfg, &format!("replication-manifest user={}", id.name));
        let body = replication::manifest_text(&replication::local_manifest(&cfg.root));
        respond(stream, "200 OK", "text/plain", body.as_bytes(), &[]);
        return;
    }

    if seg.first() == Some(&"module") && seg.len() >= 2 {
        if id.is_none() {
            audit(cfg, &format!("auth-fail {} {}", req.method, path));
            respond(
                stream,
                "401 Unauthorized",
                "text/plain",
                b"token required\n",
                &[],
            );
            return;
        }
        let id = id.clone().unwrap();
        let name = seg[1];
        if !valid_name(name) {
            respond(
                stream,
                "400 Bad Request",
                "text/plain",
                b"bad module name\n",
                &[],
            );
            return;
        }
        match (req.method.as_str(), seg.len()) {
            // GET /module/<name> — metadata
            ("GET", 2) => {
                let mods = list_modules(&cfg.root);
                if let Some((_, vs)) = mods.iter().find(|(n, _)| n == name) {
                    let filtered: Vec<VersionInfo> = vs
                        .iter()
                        .filter(|v| {
                            q_kind
                                .as_deref()
                                .map(|k| {
                                    ArtifactKind::parse(k).map(|kk| kk.name())
                                        == Some(v.kind.as_str())
                                })
                                .unwrap_or(true)
                                && q_platform
                                    .as_deref()
                                    .map(|p| v.platform == p)
                                    .unwrap_or(true)
                        })
                        .cloned()
                        .collect();
                    let body = module_json(name, &filtered);
                    respond(stream, "200 OK", "application/json", body.as_bytes(), &[]);
                } else {
                    respond(
                        stream,
                        "404 Not Found",
                        "text/plain",
                        b"no such module\n",
                        &[],
                    );
                }
            }
            // GET /module/<name>/<version> — pobranie artefaktu
            ("GET", 3) => {
                let version = seg[2];
                if !valid_name(version) {
                    respond(
                        stream,
                        "400 Bad Request",
                        "text/plain",
                        b"bad version\n",
                        &[],
                    );
                    return;
                }
                match select_artifact(
                    &cfg.root,
                    name,
                    version,
                    q_kind.as_deref(),
                    q_platform.as_deref(),
                ) {
                    Some(info) => send_artifact(cfg, state, &id, stream, name, version, &info),
                    None => respond(
                        stream,
                        "404 Not Found",
                        "text/plain",
                        b"no such version\n",
                        &[],
                    ),
                }
            }
            // GET /module/<name>/<version>/<file> — dokładny plik
            // (replikacja: kilka artefaktów tej samej wersji/rodzaju)
            ("GET", 4) => {
                let (version, file) = (seg[2], seg[3]);
                if !valid_name(version) || !valid_name(file) {
                    respond(stream, "400 Bad Request", "text/plain", b"bad path\n", &[]);
                    return;
                }
                match artifacts(&cfg.root, name, version)
                    .into_iter()
                    .find(|v| v.file == file)
                {
                    Some(info) => send_artifact(cfg, state, &id, stream, name, version, &info),
                    None => respond(
                        stream,
                        "404 Not Found",
                        "text/plain",
                        b"no such file\n",
                        &[],
                    ),
                }
            }
            // PUT /module/<name>/<version>/<file> — upload, tylko token + zgoda
            ("PUT", 4) => {
                if !cfg.upload {
                    respond(
                        stream,
                        "403 Forbidden",
                        "text/plain",
                        b"upload disabled: start with --allow-upload\n",
                        &[],
                    );
                    return;
                }
                if cfg.token.is_none() && cfg.users.is_empty() {
                    respond(
                        stream,
                        "403 Forbidden",
                        "text/plain",
                        b"upload requires token in config\n",
                        &[],
                    );
                    return;
                }
                if !id.upload {
                    audit(
                        cfg,
                        &format!("publish-reject-permission {name} user={}", id.name),
                    );
                    respond(
                        stream,
                        "403 Forbidden",
                        "text/plain",
                        format!(
                            "user {} has no upload permission (user {{ upload = true }})\n",
                            id.name
                        )
                        .as_bytes(),
                        &[],
                    );
                    return;
                }
                if let Some(max) = id.limits.max_artifact_bytes {
                    if req.body.len() as u64 > max {
                        audit(cfg, &format!("publish-reject-size {name} user={}", id.name));
                        respond(
                            stream,
                            "413 Payload Too Large",
                            "text/plain",
                            format!(
                                "artifact {} B exceeds max_artifact_bytes {max} for user {}\n",
                                req.body.len(),
                                id.name
                            )
                            .as_bytes(),
                            &[],
                        );
                        return;
                    }
                }
                let (version, file) = (seg[2], seg[3]);
                if !valid_name(version) || !valid_name(file) {
                    respond(stream, "400 Bad Request", "text/plain", b"bad path\n", &[]);
                    return;
                }
                if file == "module.rdza" {
                    respond(
                        stream,
                        "400 Bad Request",
                        "text/plain",
                        b"reserved file name\n",
                        &[],
                    );
                    return;
                }
                let actual = sha256::sha256_hex(&req.body);
                match &req.sha256 {
                    None => {
                        respond(
                            stream,
                            "400 Bad Request",
                            "text/plain",
                            b"X-Sha256 required\n",
                            &[],
                        );
                        return;
                    }
                    Some(expected) if !constant_time_eq(expected.as_bytes(), actual.as_bytes()) => {
                        audit(cfg, &format!("publish-reject-checksum {name}/{version}"));
                        respond(
                            stream,
                            "400 Bad Request",
                            "text/plain",
                            b"sha256 mismatch\n",
                            &[],
                        );
                        return;
                    }
                    Some(_) => {}
                }
                // Zasada Armaniego: pliki po wyjściu z rdza/cola i moduły
                // SWAPSRV domyślnie dostają rozszerzenie .rdza (oryginalna
                // nazwa w metadata), opt-out X-Keep-Extension / --keep-extension.
                // Nie dotyczy plików wykonywalnych bez rozszerzenia.
                // Rodzaj artefaktu: jawny nagłówek albo wnioskowanie.
                let kind = match &req.kind {
                    Some(k) => match ArtifactKind::parse(k) {
                        Some(kk) => kk,
                        None => {
                            respond(
                                stream,
                                "400 Bad Request",
                                "text/plain",
                                b"bad artifact kind\n",
                                &[],
                            );
                            return;
                        }
                    },
                    None => ArtifactKind::infer(file, &req.body),
                };
                if let Err(e) = kind.validate(&req.body) {
                    audit(cfg, &format!("publish-reject-kind {name}/{version} {e}"));
                    respond(
                        stream,
                        "400 Bad Request",
                        "text/plain",
                        format!("{e}\n").as_bytes(),
                        &[],
                    );
                    return;
                }
                let platform = req
                    .platform
                    .as_deref()
                    .and_then(crate::platform::Platform::parse)
                    .map(|p| p.name().to_string())
                    .unwrap_or_default();
                if req.platform.is_some() && platform.is_empty() {
                    respond(
                        stream,
                        "400 Bad Request",
                        "text/plain",
                        b"bad platform\n",
                        &[],
                    );
                    return;
                }
                // Gotowe artefakty (.rlib/.so/.a/.o/binarka/.rdza) zachowują
                // nazwę; tylko źródła dostają domyślnie .rdza.
                let stored_file = if req.keep_extension
                    || kind != ArtifactKind::Source
                    || file.ends_with(".rdza")
                    || !file.contains('.')
                {
                    file.to_string()
                } else {
                    format!(
                        "{}.rdza",
                        file.rsplit_once('.').map(|(a, _)| a).unwrap_or(file)
                    )
                };
                let file = stored_file.as_str();
                // Signature: HMAC-SHA256 verified when signing_key configured;
                // otherwise stored unverified and marked as such.
                let mut sig_verified = false;
                if cfg.require_signature && req.signature.is_none() {
                    respond(
                        stream,
                        "403 Forbidden",
                        "text/plain",
                        b"signature required\n",
                        &[],
                    );
                    return;
                }
                if let (Some(key), Some(sig)) = (&cfg.signing_key, &req.signature) {
                    let expected = format!("hmac-sha256:{}", hmac_sha256_hex(key, &req.body));
                    if !constant_time_eq(sig.as_bytes(), expected.as_bytes()) {
                        audit(cfg, &format!("publish-reject-signature {name}/{version}"));
                        respond(
                            stream,
                            "403 Forbidden",
                            "text/plain",
                            b"bad signature\n",
                            &[],
                        );
                        return;
                    }
                    sig_verified = true;
                } else if cfg.signing_key.is_some() && cfg.require_signature {
                    respond(
                        stream,
                        "403 Forbidden",
                        "text/plain",
                        b"signature required\n",
                        &[],
                    );
                    return;
                }
                let dir = cfg.root.join(name).join(version);
                // Symlink escape: existing ancestors must stay in root.
                for anc in [cfg.root.join(name), dir.clone()] {
                    if anc.exists() && !inside_root(&cfg.root, &anc) {
                        respond(
                            stream,
                            "403 Forbidden",
                            "text/plain",
                            b"path escapes root\n",
                            &[],
                        );
                        return;
                    }
                }
                let target = dir.join(file);
                if target
                    .symlink_metadata()
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(false)
                {
                    respond(
                        stream,
                        "403 Forbidden",
                        "text/plain",
                        b"symlink target refused\n",
                        &[],
                    );
                    return;
                }
                // Quota i zapis pod jednym zamkiem: równoległe PUT-y
                // tego samego użytkownika nie przekroczą quota razem.
                let _upload_guard = state.upload_lock.lock().unwrap_or_else(|e| e.into_inner());
                if target.exists() && !req.force {
                    audit(
                        cfg,
                        &format!("publish-reject-exists {name}/{version}/{file}"),
                    );
                    respond(
                        stream,
                        "409 Conflict",
                        "text/plain",
                        b"already exists, use --force\n",
                        &[],
                    );
                    return;
                }
                if let Some(quota) = id.limits.quota_bytes {
                    let replaced = artifacts(&cfg.root, name, version)
                        .iter()
                        .find(|v| v.file == file && v.owner == id.name)
                        .map(|v| v.size)
                        .unwrap_or(0);
                    let used = owned_bytes(&cfg.root, &id.name);
                    if used
                        .saturating_sub(replaced)
                        .saturating_add(req.body.len() as u64)
                        > quota
                    {
                        audit(cfg, &format!("publish-reject-quota {name}/{version}/{file} user={} used={used} quota={quota}", id.name));
                        respond(
                            stream,
                            "507 Insufficient Storage",
                            "text/plain",
                            format!(
                                "quota_bytes {quota} exceeded for user {} (used {used} B)\n",
                                id.name
                            )
                            .as_bytes(),
                            &[],
                        );
                        return;
                    }
                }
                if let Err(retry) = state.limiter.check_transfer(
                    &format!("user:{}", id.name),
                    id.limits.transfer_bytes_per_minute,
                    req.body.len() as u64,
                    limits::now_secs(),
                ) {
                    audit(
                        cfg,
                        &format!("publish-reject-transfer {name}/{version} user={}", id.name),
                    );
                    rate_limited(stream, retry, "transfer");
                    return;
                }
                let tmp = dir.join(format!(".upload-{}-{}", std::process::id(), &actual[..12]));
                if fs::create_dir_all(&dir).is_err()
                    || fs::write(&tmp, &req.body).is_err()
                    || fs::rename(&tmp, &target).is_err()
                {
                    let _ = fs::remove_file(&tmp);
                    respond(
                        stream,
                        "500 Internal Server Error",
                        "text/plain",
                        b"write failed\n",
                        &[],
                    );
                    return;
                }
                {
                    let esc = |x: &str| {
                        x.replace('\\', "\\\\")
                            .replace('"', "\\\"")
                            .replace(['\n', '\r'], " ")
                    };
                    let executable = req.executable || kind.default_executable();
                    let meta = format!(
                        "module {{\n    name = \"{name}\"\n    version = \"{version}\"\n    kind = \"{}\"\n    platform = \"{platform}\"\n    arch = \"{}\"\n    rustc = \"{}\"\n    abi = \"{}\"\n    executable = {executable}\n    signature = \"{}\"\n    signature_verified = {sig_verified}\n    sha256 = \"{actual}\"\n    owner = \"{}\"\n    original_name = \"{}\"\n}}\n",
                        kind.name(),
                        esc(req.arch.as_deref().unwrap_or("")),
                        esc(req.rustc.as_deref().unwrap_or("")),
                        esc(req.abi.as_deref().unwrap_or("")),
                        esc(req.signature.as_deref().unwrap_or_else(|| {
                            // force bez podpisu nie kasuje poprzedniego
                            Box::leak(version_info(&cfg.root, name, version).map(|i| i.signature).unwrap_or_default().into_boxed_str())
                        })),
                        esc(&id.name),
                        esc(seg[3])
                    );
                    let _ = fs::create_dir_all(dir.join("meta"));
                    let _ = fs::write(dir.join("meta").join(format!("{file}.rdza")), &meta);
                    // module.rdza = metadata pierwszego/źródłowego artefaktu (zgodność).
                    if kind == ArtifactKind::Source || !dir.join("module.rdza").exists() {
                        let _ = fs::write(dir.join("module.rdza"), &meta);
                    }
                    // Serwer nigdy nie trzyma artefaktu jako wykonywalnego;
                    // bit ustawia klient przy pobraniu na życzenie użytkownika.
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = fs::set_permissions(&target, fs::Permissions::from_mode(0o644));
                    }
                }
                audit(
                    cfg,
                    &format!(
                        "publish {name}/{version}/{file} sha256={actual} user={}",
                        id.name
                    ),
                );
                let body = format!(
                    "{{\"stored\":\"{}/{}/{}\",\"sha256\":\"{actual}\",\"kind\":\"{}\",\"platform\":\"{platform}\"}}",
                    name, version, file, kind.name()
                );
                respond(
                    stream,
                    "201 Created",
                    "application/json",
                    body.as_bytes(),
                    &[],
                );
            }
            _ => respond(
                stream,
                "405 Method Not Allowed",
                "text/plain",
                b"method\n",
                &[],
            ),
        }
        return;
    }

    respond(stream, "404 Not Found", "text/plain", b"not found\n", &[]);
}

pub fn serve_on(listener: TcpListener, cfg: Config) {
    let cfg = Arc::new(cfg);
    let state = Arc::new(ServerState::new());
    let active = Arc::new(AtomicUsize::new(0));
    for mut s in listener.incoming().flatten() {
        if active.fetch_add(1, Ordering::SeqCst) >= 64 {
            active.fetch_sub(1, Ordering::SeqCst);
            respond(
                &mut s,
                "503 Service Unavailable",
                "text/plain",
                b"busy\n",
                &[],
            );
            continue;
        }
        let cfg = Arc::clone(&cfg);
        let state = Arc::clone(&state);
        let active = Arc::clone(&active);
        std::thread::spawn(move || {
            handle(&cfg, &state, &mut s);
            active.fetch_sub(1, Ordering::SeqCst);
        });
    }
}

pub fn serve(cfg: Config) -> Result<(), String> {
    let listener = TcpListener::bind(&cfg.bind).map_err(|e| format!("bind {}: {e}", cfg.bind))?;
    eprintln!(
        "swapsrv: http://{} root={} upload={} token={} users={} replication={}",
        cfg.bind,
        cfg.root.display(),
        cfg.upload,
        if cfg.token.is_some() { "yes" } else { "no" },
        cfg.users.len(),
        cfg.replication
    );
    serve_on(listener, cfg);
    Ok(())
}

// ---------- klient ----------

pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

pub fn request(
    server: &str,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: &[u8],
) -> Result<Response, String> {
    request_ext(server, method, path, token, body, &[])
}

pub fn request_ext(
    server: &str,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: &[u8],
    extra_headers: &[(&str, String)],
) -> Result<Response, String> {
    // Metoda/ścieżka/adres idą wprost do linii zapytania — spacja
    // albo CR/LF wstrzyknęłyby własne nagłówki/zapytanie.
    if [method, path, server]
        .iter()
        .any(|s| s.chars().any(|c| (c as u32) <= 0x20 || c as u32 == 0x7f))
    {
        return Err("request: niedozwolony znak w metodzie/ścieżce/adresie".into());
    }
    let addr = server
        .strip_prefix("http://")
        .unwrap_or(server)
        .trim_end_matches('/');
    let mut stream = TcpStream::connect(addr).map_err(|e| format!("connect {addr}: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let mut head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    if let Some(t) = token {
        head.push_str(&format!(
            "Authorization: Bearer {}\r\n",
            sanitize_header_value(t)
        ));
    }
    for (k, v) in extra_headers {
        head.push_str(&format!("{k}: {}\r\n", sanitize_header_value(v)));
    }
    head.push_str("\r\n");
    stream
        .write_all(head.as_bytes())
        .and_then(|_| stream.write_all(body))
        .map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    let mut limited = stream.take(64 * 1024 * 1024 + 65536);
    limited.read_to_end(&mut raw).map_err(|e| e.to_string())?;
    if raw.len() > 64 * 1024 * 1024 + 65536 {
        return Err("response too large".into());
    }
    let split = find(&raw, b"\r\n\r\n").ok_or("bad response")?;
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let mut lines = head.lines();
    let status: u16 = lines
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .ok_or("bad status")?;
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    Ok(Response {
        status,
        headers,
        body: raw[split + 4..].to_vec(),
    })
}

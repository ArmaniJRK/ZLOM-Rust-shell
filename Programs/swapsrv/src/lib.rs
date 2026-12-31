//! SWAPSRV — serwer modułów/bibliotek, rdzeń Rust, zero zależności.
//!
//! Udostępnia moduły z katalogu przez TCP (podzbiór HTTP/1.1):
//! lista, metadata JSON i pobieranie artefaktu z nagłówkiem SHA-256.
//! Domyślnie read-only i tylko localhost; upload wymaga tokenu
//! i jawnej flagi zgody `--allow-upload`.

pub mod audit;
pub mod format;
pub mod index;
pub mod limits;
pub mod mould_core;
pub mod platform;
pub mod replication;
pub mod sha256;
pub mod swapsrv_autostart;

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
    /// Katalog manifestów wrapperów do indexu (Programs/wrappers).
    pub wrappers: Option<PathBuf>,
    /// Autostart serwera przy starcie programów ekosystemu
    /// (domyślnie true; `swapsrv autostart off` zapisuje false).
    pub autostart: bool,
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
            wrappers: None,
            autostart: true,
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
        // Nieznany blok/klucz to zwykle literówka (np. `uplod = true`
        // albo `tokn = ...`): ciche zignorowanie startowałoby serwer
        // z innymi ustawieniami niż zamierzone. audit/client dozwolone,
        // bo ten sam plik bywa configiem klienta/audytu.
        for block in &doc.blocks {
            let allowed: &[&str] = match block.name.as_str() {
                "server" => &[
                    "bind",
                    "root",
                    "token",
                    "upload",
                    "signing_key",
                    "require_signature",
                    "audit_log",
                    "replication",
                    "wrappers",
                    "autostart",
                ],
                "limits" => &[
                    "rate_per_minute",
                    "transfer_bytes_per_minute",
                    "max_artifact_bytes",
                    "quota_bytes",
                ],
                "user" => &[
                    "name",
                    "token",
                    "upload",
                    "rate_per_minute",
                    "transfer_bytes_per_minute",
                    "max_artifact_bytes",
                    "quota_bytes",
                ],
                "audit" | "client" => continue,
                other => return Err(format!("config: nieznany blok {other}")),
            };
            if !block.children.is_empty() {
                return Err(format!(
                    "config: blok {} nie przyjmuje bloków zagnieżdżonych",
                    block.name
                ));
            }
            for assignment in &block.assignments {
                if !allowed.contains(&assignment.key.as_str()) {
                    return Err(format!(
                        "config: nieznany klucz {} w bloku {}",
                        assignment.key, block.name
                    ));
                }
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
            if let Some(v) = get_str_checked(s, "wrappers")? {
                if !v.is_empty() {
                    cfg.wrappers = Some(PathBuf::from(v));
                }
            }
            if let Some(v) = get_bool_checked(s, "autostart")? {
                cfg.autostart = v;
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
            if !valid_name(&name) || matches!(name.as_str(), "token" | "anonymous") {
                // "token"/"anonymous" to tożsamości wbudowane (stary
                // token i anonimowy localhost): użytkownik o tej nazwie
                // dzieliłby z nimi liczniki limitów i quota owner.
                return Err(format!("user: nieprawidłowa nazwa {name:?}"));
            }
            if cfg.token.as_deref() == Some(token.as_str()) && !token.is_empty() {
                return Err(format!(
                    "user {name}: token identyczny z tokenem serwera (tożsamość niejednoznaczna)"
                ));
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
            if cfg.users.len() >= 1024 {
                return Err("config: za dużo użytkowników (limit 1024)".into());
            }
            cfg.users.push(UserAccount {
                name,
                token,
                upload: get_bool_checked(b, "upload")?.unwrap_or(false),
                limits: limits_from_block(b)?,
            });
        }
        if cfg.require_signature && cfg.signing_key.is_none() {
            // Bez klucza podpisu nie da się zweryfikować: wcześniej
            // dowolny nagłówek X-Signature spełniał require_signature.
            return Err("config: require_signature = true wymaga signing_key".into());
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
/// Podpis artefaktu wiążemy z modułem i wersją, nie tylko treścią:
/// sam HMAC(body) dawał się odtworzyć (replay) dla innego modułu/
/// wersji o tej samej treści. Klient podpisuje ten sam kontekst;
/// replikacja zachowuje name/version, więc podpis dalej się zgadza.
pub fn artifact_signature(key: &str, name: &str, version: &str, body: &[u8]) -> String {
    let mut data = format!("swapsrv-v1\n{name}\n{version}\n").into_bytes();
    data.extend_from_slice(body);
    format!("hmac-sha256:{}", hmac_sha256_hex(key, &data))
}

/// Escape wartości do stringa .rdza: poza \\ i \" także znaki
/// sterujące (surowy \r/\n w metadata wstrzyknąłby nowe klucze
/// do module.rdza/manifestu).
pub(crate) fn rdza_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => out.push('?'),
            c => out.push(c),
        }
    }
    out
}

/// Czy adres bind jest wyłącznie loopback (IP loopback albo
/// "localhost"). Sam prefiks "127.0.0.1" nie wystarcza:
/// "127.0.0.1.evil.example:7421" zaczyna się tak samo, a rozwiązuje
/// się na publiczny adres.
pub fn bind_is_loopback(bind: &str) -> bool {
    use std::net::ToSocketAddrs;
    match bind.to_socket_addrs() {
        Ok(addrs) => {
            let addrs: Vec<_> = addrs.collect();
            !addrs.is_empty() && addrs.iter().all(|a| a.ip().is_loopback())
        }
        Err(_) => false,
    }
}

static TMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Atomowy zapis artefaktu: plik tymczasowy tworzony create_new
/// (przewidywalna nazwa + fs::write podążałaby za podstawionym
/// symlinkiem i nadpisała jego cel), potem rename na target.
/// Odmawia, gdy target albo katalog meta/module.rdza są symlinkami.
pub(crate) fn write_artifact_atomic(dir: &Path, target: &Path, data: &[u8]) -> Result<(), String> {
    for _ in 0..16 {
        let n = TMP_COUNTER.fetch_add(1, Ordering::SeqCst);
        let tmp = dir.join(format!(".upload-{}-{n}", std::process::id()));
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o644);
        }
        match opts.open(&tmp) {
            Ok(mut file) => {
                use std::io::Write as _;
                let result = file
                    .write_all(data)
                    .and_then(|()| file.flush())
                    .map_err(|e| e.to_string())
                    .and_then(|()| fs::rename(&tmp, target).map_err(|e| e.to_string()));
                if result.is_err() {
                    let _ = fs::remove_file(&tmp);
                }
                return result;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("nie mogę utworzyć pliku tymczasowego".into())
}

/// Zapis pliku bez podążania za symlinkiem (metadata, module.rdza):
/// podstawiony symlink w katalogu wersji nie przekieruje zapisu
/// poza root. Istniejący zwykły plik jest obcinany.
pub(crate) fn write_no_follow(path: &Path, data: &[u8]) -> Result<(), String> {
    if path
        .symlink_metadata()
        .map(|m| m.file_type().is_symlink() || !m.is_file())
        .unwrap_or(false)
    {
        return Err(format!(
            "{}: symlink/nie-zwykły plik odrzucony",
            path.display()
        ));
    }
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o644);
        #[cfg(any(target_os = "linux", target_os = "android"))]
        opts.custom_flags(0o400_000 | 0o4000); // O_NOFOLLOW|O_NONBLOCK
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        opts.custom_flags(0x0100 | 0o4000);
    }
    let mut file = opts.open(path).map_err(|e| e.to_string())?;
    if !file.metadata().map(|m| m.is_file()).unwrap_or(false) {
        return Err(format!("{}: nie jest zwykłym plikiem", path.display()));
    }
    file.write_all(data).map_err(|e| e.to_string())
}

/// Metadata per artefakt (meta/<plik>.rdza + module.rdza) z odmową
/// symlinków: katalog meta będący symlinkiem na zewnątrz roota
/// nie może wyprowadzić zapisu poza root.
pub(crate) fn write_metadata(dir: &Path, file: &str, meta: &str, also_module: bool) {
    let meta_dir = dir.join("meta");
    let meta_is_symlink = meta_dir
        .symlink_metadata()
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false);
    if !meta_is_symlink {
        let _ = fs::create_dir_all(&meta_dir);
        if !meta_dir
            .symlink_metadata()
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(true)
        {
            let _ = write_no_follow(&meta_dir.join(format!("{file}.rdza")), meta.as_bytes());
        }
    }
    if also_module {
        let _ = write_no_follow(&dir.join("module.rdza"), meta.as_bytes());
    }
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
        // Tylko nazwy, które serwer sam by przyjął: obcy plik
        // (np. ".upload-..." po awarii albo "a b.txt" wrzucony
        // ręcznie) w liście/manifestie psuł replikację dla całości
        // (parse_manifest odrzuca cały manifest przez jeden wpis).
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n != "module.rdza" && valid_name(n))
                .unwrap_or(false)
        })
        .take(10_000)
        .collect();
    files.sort();
    files
}

fn artifact_info(root: &Path, name: &str, version: &str, file: &Path) -> Option<VersionInfo> {
    let dir = root.join(name).join(version);
    if !inside_root(root, &dir) || !inside_root(root, file) {
        return None;
    }
    // Hash strumieniowo: listowanie/manifest nie wczytują całego
    // artefaktu (plik na dysku może być większy niż max_body).
    let (size, sha, head) = {
        let mut f = fs::File::open(file).ok()?;
        if !f.metadata().map(|m| m.is_file()).unwrap_or(false) {
            return None;
        }
        let mut hasher = sha256::Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        let mut size = 0u64;
        let mut head = Vec::new();
        loop {
            let n = f.read(&mut buf).ok()?;
            if n == 0 {
                break;
            }
            if head.len() < 8 {
                head.extend_from_slice(&buf[..n.min(8 - head.len())]);
            }
            hasher.update(&buf[..n]);
            size += n as u64;
        }
        (size, hasher.finalize_hex(), head)
    };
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
        // Metadata: bez symlinków (meta/<plik>.rdza -> /etc/...
        // ujawniałby pola z obcego pliku) i z limitem rozmiaru.
        let meta_text = (|| -> Option<String> {
            if meta_path
                .symlink_metadata()
                .map(|m| m.file_type().is_symlink() || !m.is_file())
                .unwrap_or(true)
            {
                return None;
            }
            let f = fs::File::open(&meta_path).ok()?;
            let mut text = String::new();
            f.take(64 * 1024).read_to_string(&mut text).ok()?;
            Some(text)
        })();
        if let Some(meta) = meta_text {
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
        kind = ArtifactKind::infer(&fname, &head).name().to_string();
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
        size,
        sha256: sha,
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
                    if versions.len() > 100_000 {
                        break;
                    }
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
    /// Zadeklarowany Content-Length (body może być puste, gdy
    /// odrzuciliśmy zapytanie przed czytaniem treści).
    declared_len: usize,
}

fn audit(cfg: &Config, event: &str) {
    if let Some(path) = &cfg.audit_log {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        // Audit log: nie podążaj za symlinkiem, nowy plik 0600
        // (nazwy modułów/użytkowników nie są publiczne).
        if path
            .symlink_metadata()
            .map(|m| m.file_type().is_symlink() || !m.is_file())
            .unwrap_or(false)
        {
            return;
        }
        let mut opts = fs::OpenOptions::new();
        opts.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
            #[cfg(any(target_os = "linux", target_os = "android"))]
            opts.custom_flags(0o400_000); // O_NOFOLLOW
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            opts.custom_flags(0x0100);
        }
        if let Ok(mut f) = opts.open(path) {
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
    // Gołe LF/CR w nagłówku to klasyczny wektor request smuggling
    // (proxy i serwer widzą inne granice zapytania): tylko CRLF.
    {
        let raw = &buf[..header_end];
        let mut i = 0;
        while i < raw.len() {
            match raw[i] {
                b'\r' => {
                    if raw.get(i + 1) != Some(&b'\n') {
                        return None;
                    }
                    i += 2;
                }
                b'\n' => return None,
                0 => return None,
                _ => i += 1,
            }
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
    let mut seen_headers: Vec<String> = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        header_count += 1;
        if header_count > 64
            || line.len() > 8192
            || line.starts_with([' ', '\t'])
            || line.chars().any(|c| (c as u32) < 0x20 && c != '\t')
        {
            return None;
        }
        // Linia bez dwukropka / z nieprawidłową nazwą: odrzuć zamiast
        // ignorować (rozjazd parserów proxy <-> serwer = smuggling).
        let (k, v) = line.split_once(':')?;
        if k.is_empty()
            || !k.chars().all(|c| {
                c.is_ascii_alphanumeric()
                    || matches!(
                        c,
                        '!' | '#'
                            | '$'
                            | '%'
                            | '&'
                            | '\''
                            | '*'
                            | '+'
                            | '-'
                            | '.'
                            | '^'
                            | '_'
                            | '`'
                            | '|'
                            | '~'
                    )
            })
        {
            return None;
        }
        let (k, v) = (k.to_ascii_lowercase(), v.trim());
        // Duplikaty nagłówków singletonów: ostatni wygrywał po cichu,
        // więc dwa Authorization/X-Force dawały niejednoznaczność.
        const SINGLETONS: &[&str] = &[
            "authorization",
            "x-swap-token",
            "x-sha256",
            "x-signature",
            "x-force",
            "x-keep-extension",
            "x-artifact-kind",
            "x-artifact-platform",
            "x-artifact-arch",
            "x-artifact-rustc",
            "x-artifact-abi",
            "x-executable",
            "content-length",
            "host",
        ];
        if SINGLETONS.contains(&k.as_str()) {
            if seen_headers.contains(&k) {
                return None;
            }
            seen_headers.push(k.clone());
        }
        match k.as_str() {
            "authorization" => {
                if token.is_some() {
                    return None;
                }
                // Schemat Bearer bez względu na wielkość liter,
                // dokładnie jeden token bez spacji.
                let mut parts = v.split_whitespace();
                token = match (parts.next(), parts.next(), parts.next()) {
                    (Some(scheme), Some(t), None) if scheme.eq_ignore_ascii_case("bearer") => {
                        Some(t.to_string())
                    }
                    _ => return None,
                };
            }
            "x-swap-token" => {
                if token.is_some() {
                    return None;
                }
                token = Some(v.to_string())
            }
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
                if seen_cl || v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                seen_cl = true;
                content_length = v.parse().ok()?;
            }
            "transfer-encoding" | "expect" => return None,
            _ => {}
        }
    }
    if content_length > cfg.max_body {
        return None;
    }
    if method == "GET" && content_length > 0 {
        // GET z treścią: nie czytamy jej w ogóle (nieautoryzowany
        // klient nie wymusi alokacji max_body na połączenie).
        return None;
    }
    // Treść PUT czytamy dopiero po wstępnej autoryzacji: bez
    // poprawnego tokenu z prawem uploadu (albo przy wyłączonym
    // uploadzie / przekroczonym max_artifact_bytes) zwracamy
    // zapytanie z pustą treścią, a handle() odrzuci je 401/403/413
    // zanim użyje body. Inaczej 64 połączenia x 64 MiB nieautoryzowanej
    // treści zjadały pamięć serwera.
    let read_body = if method == "PUT" && content_length > 0 {
        let probe = Request {
            method: method.clone(),
            path: path.clone(),
            token: token.clone(),
            sha256: None,
            signature: None,
            force: false,
            keep_extension: false,
            kind: None,
            platform: None,
            arch: None,
            rustc: None,
            abi: None,
            executable: false,
            body: Vec::new(),
            declared_len: content_length,
        };
        match identity(cfg, &probe) {
            Some(id) => {
                cfg.upload
                    && id.upload
                    && id
                        .limits
                        .max_artifact_bytes
                        .map(|max| content_length as u64 <= max)
                        .unwrap_or(true)
            }
            None => false,
        }
    } else {
        content_length > 0
    };
    if !read_body && content_length > 0 {
        return Some(Request {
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
            body: Vec::new(),
            declared_len: content_length,
        });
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
        declared_len: content_length,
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
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\nServer: swapsrv\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nContent-Security-Policy: default-src 'none'\r\nCache-Control: no-store\r\n",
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
    /// Cache indexu: (odcisk źródeł, index). Odświeżany, gdy
    /// manifesty wrapperów albo lista modułów się zmienią.
    index_cache: std::sync::Mutex<Option<(String, index::Index)>>,
}

impl ServerState {
    pub fn new() -> ServerState {
        ServerState {
            limiter: RateLimiter::new(),
            upload_lock: std::sync::Mutex::new(()),
            index_cache: std::sync::Mutex::new(None),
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

#[allow(clippy::too_many_arguments)]
fn send_artifact(
    cfg: &Config,
    state: &ServerState,
    id: &Identity,
    peer: &str,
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
    // Anonimowy localhost: licznik per IP, nie wspólny dla wszystkich.
    let transfer_key = if id.authenticated {
        format!("user:{}", id.name)
    } else {
        format!("ip:{peer}")
    };
    if let Err(retry) = state.limiter.check_transfer(
        &transfer_key,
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
    // Strumieniowo z dysku: artefakt nie musi mieścić się w pamięci.
    let file_path = cfg.root.join(name).join(version).join(&info.file);
    let Ok(mut file) = fs::File::open(&file_path) else {
        respond(
            stream,
            "404 Not Found",
            "text/plain",
            b"no such file\n",
            &[],
        );
        return;
    };
    let size = file.metadata().map(|m| m.len()).unwrap_or(info.size);
    let mut head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {size}\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nContent-Security-Policy: default-src 'none'\r\nCache-Control: no-store\r\n"
    );
    for (k, v) in [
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
    ] {
        head.push_str(&format!("{k}: {}\r\n", sanitize_header_value(&v)));
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = std::io::copy(&mut file, stream);
}

/// Index z cache (odświeżanie po zmianie manifestów/modułów).
fn cached_index(cfg: &Config, state: &ServerState) -> index::Index {
    let wrappers = index::find_wrappers_dir(cfg.wrappers.as_deref());
    let fingerprint = index::index_fingerprint(&cfg.root, wrappers.as_deref());
    if let Ok(cache) = state.index_cache.lock() {
        if let Some((fp, idx)) = cache.as_ref() {
            if *fp == fingerprint {
                return idx.clone();
            }
        }
    }
    let idx = index::build_index(&cfg.root, wrappers.as_deref());
    if let Ok(mut cache) = state.index_cache.lock() {
        *cache = Some((fingerprint, idx.clone()));
    }
    idx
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
        Some(i) if i.authenticated => (format!("user:{}", i.name), i.limits.rate_per_minute),
        Some(i) => (format!("ip:{peer}"), i.limits.rate_per_minute),
        None => (format!("ip:{peer}"), cfg.limits.rate_per_minute),
    };
    // Zgadwanie tokenu: bez skonfigurowanego limitu domyślnie
    // 60 nieudanych autoryzacji/min/IP (z limitem w configu
    // obowiązuje tamten, liczony wyżej per IP).
    if id.is_none() && cfg.limits.rate_per_minute.is_none() {
        if let Err(retry) =
            state
                .limiter
                .check_request(&format!("authfail:{peer}"), Some(60), limits::now_secs())
        {
            audit(cfg, &format!("auth-rate-limit ip={peer}"));
            rate_limited(stream, retry, "auth");
            return;
        }
    }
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

    // GET /health i GET /index — autostart/index programów.
    // Odczyt lokalny bez tokenu tylko z loopback; spoza loopback
    // obowiązuje normalna autoryzacja tokenem. Index nie zawiera
    // sekretów ani ścieżek domowych.
    if req.method == "GET" && (seg == ["health"] || seg == ["index"]) {
        let peer_loopback = peer
            .parse::<std::net::IpAddr>()
            .map(|ip| ip.is_loopback())
            .unwrap_or(false);
        if !peer_loopback && id.is_none() {
            audit(cfg, &format!("auth-fail GET /{}", seg[0]));
            respond(
                stream,
                "401 Unauthorized",
                "text/plain",
                b"token required\n",
                &[],
            );
            return;
        }
        let idx = cached_index(cfg, state);
        if seg == ["health"] {
            let body = format!(
                "{{\"server\":\"swapsrv\",\"status\":\"ok\",\"version\":\"{}\",\"bind\":\"{}\",\"index_programs\":{},\"index_wrappers\":{},\"index_modules\":{}}}",
                env!("CARGO_PKG_VERSION"),
                json_escape(&cfg.bind),
                idx.programs.len(),
                idx.wrappers.len(),
                idx.modules.len()
            );
            respond(stream, "200 OK", "application/json", body.as_bytes(), &[]);
            return;
        }
        let filtered = index::filter_index(
            &idx,
            qparam("capability").as_deref(),
            qparam("search").as_deref(),
        );
        if qparam("format").as_deref() == Some("rdza") {
            let body = index::index_rdza(&filtered);
            respond(stream, "200 OK", "text/plain", body.as_bytes(), &[]);
        } else {
            let body = index::index_json(&filtered);
            respond(stream, "200 OK", "application/json", body.as_bytes(), &[]);
        }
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
                    Some(info) => {
                        send_artifact(cfg, state, &id, &peer, stream, name, version, &info)
                    }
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
                    Some(info) => {
                        send_artifact(cfg, state, &id, &peer, stream, name, version, &info)
                    }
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
                    if req.declared_len as u64 > max {
                        audit(cfg, &format!("publish-reject-size {name} user={}", id.name));
                        respond(
                            stream,
                            "413 Payload Too Large",
                            "text/plain",
                            format!(
                                "artifact {} B exceeds max_artifact_bytes {max} for user {}\n",
                                req.declared_len, id.name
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
                // Własność modułu: pierwszy publikujący (owner w
                // metadata) jest właścicielem przestrzeni nazw.
                // Inny użytkownik nie nadpisze (--force) ani nie
                // dopisze artefaktu do cudzego modułu; stary wspólny
                // token ("token") działa jak administrator, moduły
                // bez ownera (pliki lokalne) są niczyje.
                if id.authenticated && id.name != "token" {
                    let owners: Vec<String> = list_modules(&cfg.root)
                        .into_iter()
                        .find(|(n, _)| n == name)
                        .map(|(_, vs)| {
                            vs.iter()
                                .map(|v| v.owner.clone())
                                .filter(|o| !o.is_empty())
                                .collect()
                        })
                        .unwrap_or_default();
                    if !owners.is_empty() && !owners.contains(&id.name) {
                        audit(
                            cfg,
                            &format!(
                                "publish-reject-owner {name}/{version} user={} owners={}",
                                id.name,
                                owners.join(",")
                            ),
                        );
                        respond(
                            stream,
                            "403 Forbidden",
                            "text/plain",
                            format!(
                                "module {name} belongs to {}; user {} cannot publish to it\n",
                                owners.join(","),
                                id.name
                            )
                            .as_bytes(),
                            &[],
                        );
                        return;
                    }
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
                if cfg.require_signature && cfg.signing_key.is_none() {
                    respond(
                        stream,
                        "403 Forbidden",
                        "text/plain",
                        b"signature required but no signing_key configured\n",
                        &[],
                    );
                    return;
                }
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
                    let expected = artifact_signature(key, name, version, &req.body);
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
                if fs::create_dir_all(&dir).is_err()
                    || write_artifact_atomic(&dir, &target, &req.body).is_err()
                {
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
                    let esc = rdza_escape;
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
                    // module.rdza = metadata pierwszego/źródłowego artefaktu (zgodność).
                    write_metadata(
                        &dir,
                        file,
                        &meta,
                        kind == ArtifactKind::Source || !dir.join("module.rdza").exists(),
                    );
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
    // Bind poza loopback bez tokenu/użytkowników = anonimowy
    // serwer w sieci. Sprawdzamy rozwiązane adresy (nie prefiks
    // stringa) i wiążemy dokładnie ten adres, który sprawdziliśmy.
    use std::net::ToSocketAddrs;
    let addrs: Vec<std::net::SocketAddr> = cfg
        .bind
        .to_socket_addrs()
        .map_err(|e| format!("bind {}: {e}", cfg.bind))?
        .collect();
    if addrs.is_empty() {
        return Err(format!("bind {}: brak adresu", cfg.bind));
    }
    if !addrs.iter().all(|a| a.ip().is_loopback()) && cfg.token.is_none() && cfg.users.is_empty() {
        return Err("bind poza localhost wymaga tokenu albo użytkowników w configu".into());
    }
    let listener =
        TcpListener::bind(addrs.as_slice()).map_err(|e| format!("bind {}: {e}", cfg.bind))?;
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
    if method.is_empty()
        || !method.chars().all(|c| c.is_ascii_uppercase() || c == '-')
        || !path.starts_with('/')
    {
        return Err("request: nieprawidłowa metoda albo ścieżka".into());
    }
    for (k, _) in extra_headers {
        if k.is_empty()
            || !k.chars().all(|c| {
                c.is_ascii_alphanumeric()
                    || matches!(
                        c,
                        '!' | '#'
                            | '$'
                            | '%'
                            | '&'
                            | '\''
                            | '*'
                            | '+'
                            | '-'
                            | '.'
                            | '^'
                            | '_'
                            | '`'
                            | '|'
                            | '~'
                    )
            })
        {
            return Err(format!("request: nieprawidłowa nazwa nagłówka {k:?}"));
        }
    }
    if server.starts_with("https://") {
        return Err(
            "request: https nie jest obsługiwane przez klienta SWAPSRV (użyj Tor onion albo reverse proxy z TLS po stronie serwera)"
                .into(),
        );
    }
    let addr = server
        .strip_prefix("http://")
        .unwrap_or(server)
        .trim_end_matches('/');
    // Adres to samo host:port: userinfo/ścieżka/query w URL
    // ("127.0.0.1@evil.example:7421") myliły walidację localhost
    // i mogły wysłać token w nieoczekiwane miejsce.
    if addr.is_empty() || addr.contains(['@', '/', '?', '#']) {
        return Err(format!("request: nieprawidłowy adres serwera {server:?}"));
    }
    use std::net::ToSocketAddrs;
    let sock_addrs: Vec<std::net::SocketAddr> = addr
        .to_socket_addrs()
        .map_err(|e| format!("connect {addr}: {e}"))?
        .collect();
    let mut stream = None;
    let mut last_err = String::new();
    for sock in &sock_addrs {
        match TcpStream::connect_timeout(sock, Duration::from_secs(10)) {
            Ok(s) => {
                stream = Some(s);
                break;
            }
            Err(e) => last_err = e.to_string(),
        }
    }
    let mut stream = stream.ok_or_else(|| format!("connect {addr}: {last_err}"))?;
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
    // take(limit + 1): przy samym take(limit) warunek > limit
    // nigdy nie był prawdziwy i za duża odpowiedź była po cichu
    // obcinana zamiast odrzucona.
    let mut limited = stream.take(64 * 1024 * 1024 + 65536 + 1);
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
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    if headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("transfer-encoding"))
    {
        return Err("response: transfer-encoding nieobsługiwane".into());
    }
    let body = raw[split + 4..].to_vec();
    // Content-Length, gdy obecny, musi zgadzać się z treścią:
    // obcięta/wydłużona odpowiedź to błąd, nie częściowy artefakt.
    let cls: Vec<&str> = headers
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .map(|(_, v)| v.as_str())
        .collect();
    if cls.len() > 1 {
        return Err("response: duplikat Content-Length".into());
    }
    if let Some(cl) = cls.first() {
        let declared: usize = cl.parse().map_err(|_| "response: zły Content-Length")?;
        if declared != body.len() {
            return Err(format!(
                "response: Content-Length {declared}, odebrano {} B",
                body.len()
            ));
        }
    }
    Ok(Response {
        status,
        headers,
        body,
    })
}

//! Module Registry RDZA: wyszukiwanie, instalowanie, aktualizowanie,
//! publikowanie i podpisywanie bibliotek/modułów/artefaktów
//! (.rlib/.so/.a/.o/binarka/.rdza/źródło) przez SWAPSRV i repozytoria.
//! Rdzeń std-only: klient HTTP/1.1 do SWAPSRV (localhost/LAN/Tor SOCKS
//! poza zakresem — adres .onion wymaga proxy, patrz docs), własny
//! SHA-256/HMAC, parser indeksu JSON. Podpis modułu: HMAC-SHA256
//! (zgodny z SWAPSRV `hmac-sha256:<hex>`); Ed25519 przez zewnętrzne
//! `openssl pkeyutl`, gdy dostępne (indeks repozytoriów RDZA nadal
//! weryfikuje Ed25519 w main.rs).

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::net::ToSocketAddrs;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[path = "module_sha256.rs"]
mod sha256;
pub use sha256::sha256_hex;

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
            Self::Source => "source",
            Self::Rlib => "rlib",
            Self::Dylib => "dylib",
            Self::StaticLib => "staticlib",
            Self::Object => "object",
            Self::Binary => "binary",
            Self::RdzaPackage => "rdza",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.to_ascii_lowercase().as_str() {
            "source" | "src" => Self::Source,
            "rlib" => Self::Rlib,
            "dylib" | "so" | "shared" => Self::Dylib,
            "staticlib" | "a" | "static" => Self::StaticLib,
            "object" | "o" => Self::Object,
            "binary" | "bin" | "executable" => Self::Binary,
            "rdza" | "package" => Self::RdzaPackage,
            _ => return None,
        })
    }
    pub fn infer(file: &str, data: &[u8]) -> Self {
        let l = file.to_ascii_lowercase();
        if l.ends_with(".rlib") {
            return Self::Rlib;
        }
        if l.ends_with(".so") || l.contains(".so.") {
            return Self::Dylib;
        }
        if l.ends_with(".a") {
            return Self::StaticLib;
        }
        if l.ends_with(".o") {
            return Self::Object;
        }
        if l.ends_with(".rdza") {
            return Self::RdzaPackage;
        }
        if data.starts_with(b"\x7fELF") {
            return Self::Binary;
        }
        Self::Source
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModuleEntry {
    pub name: String,
    pub version: String,
    pub file: String,
    pub kind: String,
    pub platform: String,
    pub sha256: String,
    pub signature: String,
    pub description: String,
    pub language: String,
    pub size: u64,
}

// --- minimalny parser JSON (indeks SWAPSRV) ---
#[derive(Debug, Clone, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}
impl Json {
    fn get(&self, k: &str) -> Option<&Json> {
        if let Json::Obj(m) = self {
            m.iter().find(|(n, _)| n == k).map(|(_, v)| v)
        } else {
            None
        }
    }
    fn as_str(&self) -> &str {
        if let Json::Str(s) = self {
            s
        } else {
            ""
        }
    }
    fn as_arr(&self) -> &[Json] {
        if let Json::Arr(a) = self {
            a
        } else {
            &[]
        }
    }
}
fn parse_json(text: &str) -> Result<Json, String> {
    if text.len() > 32 * 1024 * 1024 {
        return Err("json: index exceeds the 32 MiB limit".into());
    }
    let b: Vec<char> = text.chars().collect();
    let mut i = 0usize;
    fn ws(b: &[char], i: &mut usize) {
        while *i < b.len() && b[*i].is_whitespace() {
            *i += 1;
        }
    }
    fn value(b: &[char], i: &mut usize) -> Result<Json, String> {
        value_depth(b, i, 0)
    }
    fn value_depth(b: &[char], i: &mut usize, depth: usize) -> Result<Json, String> {
        if depth > 64 {
            return Err("json: nesting exceeds 64 levels".into());
        }
        ws(b, i);
        match b.get(*i) {
            Some('{') => {
                *i += 1;
                let mut m = Vec::new();
                loop {
                    ws(b, i);
                    if b.get(*i) == Some(&'}') {
                        *i += 1;
                        break;
                    }
                    let k = value_depth(b, i, depth + 1)?;
                    ws(b, i);
                    if b.get(*i) != Some(&':') {
                        return Err("json: expected :".into());
                    }
                    *i += 1;
                    let v = value_depth(b, i, depth + 1)?;
                    m.push((k.as_str().to_string(), v));
                    ws(b, i);
                    if b.get(*i) == Some(&',') {
                        *i += 1;
                    }
                }
                Ok(Json::Obj(m))
            }
            Some('[') => {
                *i += 1;
                let mut a = Vec::new();
                loop {
                    ws(b, i);
                    if b.get(*i) == Some(&']') {
                        *i += 1;
                        break;
                    }
                    a.push(value_depth(b, i, depth + 1)?);
                    ws(b, i);
                    if b.get(*i) == Some(&',') {
                        *i += 1;
                    }
                }
                Ok(Json::Arr(a))
            }
            Some('"') => {
                *i += 1;
                let mut s = String::new();
                while let Some(c) = b.get(*i) {
                    *i += 1;
                    match c {
                        '"' => break,
                        '\\' => {
                            let e = b.get(*i).copied().unwrap_or(' ');
                            *i += 1;
                            s.push(match e {
                                'n' => '\n',
                                't' => '\t',
                                'r' => '\r',
                                _ => e,
                            });
                        }
                        _ => s.push(*c),
                    }
                }
                Ok(Json::Str(s))
            }
            Some(c) if c.is_ascii_digit() || *c == '-' => {
                let start = *i;
                while *i < b.len() && (b[*i].is_ascii_digit() || ".-+eE".contains(b[*i])) {
                    *i += 1;
                }
                Ok(Json::Num(
                    b[start..*i]
                        .iter()
                        .collect::<String>()
                        .parse()
                        .unwrap_or(0.0),
                ))
            }
            Some(_) => {
                let start = *i;
                while *i < b.len() && b[*i].is_ascii_alphabetic() {
                    *i += 1;
                }
                match b[start..*i].iter().collect::<String>().as_str() {
                    "true" => Ok(Json::Bool(true)),
                    "false" => Ok(Json::Bool(false)),
                    _ => Ok(Json::Null),
                }
            }
            None => Err("json: unexpected end".into()),
        }
    }
    value(&b, &mut i)
}

/// Indeks SWAPSRV: {"modules":[{"name":..,"versions":[{...}]}]}
pub fn parse_index(text: &str) -> Result<Vec<ModuleEntry>, String> {
    let root = parse_json(text)?;
    let mut out = Vec::new();
    for m in root.get("modules").map(|j| j.as_arr()).unwrap_or(&[]) {
        let name = m.get("name").map(|j| j.as_str()).unwrap_or("").to_string();
        for v in m.get("versions").map(|j| j.as_arr()).unwrap_or(&[]) {
            let g = |k: &str| v.get(k).map(|j| j.as_str()).unwrap_or("").to_string();
            out.push(ModuleEntry {
                name: name.clone(),
                version: g("version"),
                file: g("file"),
                kind: g("kind"),
                platform: g("platform"),
                sha256: g("sha256"),
                signature: g("signature"),
                description: g("description"),
                language: g("language"),
                size: if let Some(Json::Num(n)) = v.get("size") {
                    *n as u64
                } else {
                    0
                },
            });
        }
    }
    Ok(out)
}

pub fn search<'a>(
    entries: &'a [ModuleEntry],
    query: &str,
    kind: Option<&str>,
    platform: Option<&str>,
) -> Vec<&'a ModuleEntry> {
    let q = query.to_ascii_lowercase();
    entries
        .iter()
        .filter(|e| {
            (q.is_empty()
                || format!("{} {} {} {}", e.name, e.version, e.description, e.kind)
                    .to_ascii_lowercase()
                    .contains(&q))
                && kind
                    .map(|k| ArtifactKind::parse(k).map(|kk| kk.name()) == Some(e.kind.as_str()))
                    .unwrap_or(true)
                && platform
                    .map(|p| e.platform == p || e.platform.is_empty())
                    .unwrap_or(true)
        })
        .collect()
}

fn version_key(v: &str) -> Vec<u64> {
    v.split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .map(|s| s.parse().unwrap_or(0))
        .collect()
}
pub fn latest<'a>(
    entries: &'a [ModuleEntry],
    name: &str,
    kind: Option<&str>,
) -> Option<&'a ModuleEntry> {
    entries
        .iter()
        .filter(|e| {
            e.name == name
                && kind
                    .map(|k| ArtifactKind::parse(k).map(|kk| kk.name()) == Some(e.kind.as_str()))
                    .unwrap_or(true)
        })
        .max_by(|a, b| version_key(&a.version).cmp(&version_key(&b.version)))
}

// --- walidacja pól z indeksu/CLI ---
// Nazwa/wersja/plik z indeksu SWAPSRV trafiają do ścieżek zapisu,
// URL-a i nagłówków HTTP: bez walidacji `../../x` w file/name pisało
// poza ~/.rdza/modules, a CRLF w kind/platform wstrzykiwało nagłówki.
pub fn valid_module_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && !s.contains("..")
        && !s.ends_with('.')
}
pub fn valid_module_version(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+'))
        && !s.contains("..")
}
fn valid_module_file(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 255
        && s != "."
        && s != ".."
        && !s.starts_with('.')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+'))
        && !s.contains("..")
}
fn valid_header_value(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':' | b'+' | b'/')
        })
}
fn validate_entry(entry: &ModuleEntry) -> Result<(), String> {
    if !valid_module_name(&entry.name) {
        return Err(format!("invalid module name in index: {:?}", entry.name));
    }
    if !valid_module_version(&entry.version) {
        return Err(format!(
            "invalid module version in index: {:?}",
            entry.version
        ));
    }
    if !entry.file.is_empty() && !valid_module_file(&entry.file) {
        return Err(format!("invalid module file in index: {:?}", entry.file));
    }
    if !entry.kind.is_empty() && ArtifactKind::parse(&entry.kind).is_none() {
        return Err(format!("invalid module kind in index: {:?}", entry.kind));
    }
    if !entry.platform.is_empty() && !valid_header_value(&entry.platform) {
        return Err(format!(
            "invalid module platform in index: {:?}",
            entry.platform
        ));
    }
    if entry.sha256.len() != 64 || !entry.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!(
            "module {} {} has no valid SHA-256 in index; refusing to install unverified artifact",
            entry.name, entry.version
        ));
    }
    Ok(())
}

// --- HMAC-SHA256 (zgodny z SWAPSRV) ---
fn sha256_bytes(data: &[u8]) -> Vec<u8> {
    let hex = sha256_hex(data);
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0))
        .collect()
}
pub fn hmac_sha256_hex(key: &[u8], data: &[u8]) -> String {
    let mut k = if key.len() > 64 {
        sha256_bytes(key)
    } else {
        key.to_vec()
    };
    k.resize(64, 0);
    let ipad: Vec<u8> = k.iter().map(|b| b ^ 0x36).collect();
    let opad: Vec<u8> = k.iter().map(|b| b ^ 0x5c).collect();
    let inner = sha256_bytes(&[ipad.as_slice(), data].concat());
    sha256_hex(&[opad.as_slice(), inner.as_slice()].concat())
}
pub fn sign_hmac(key: &[u8], data: &[u8]) -> String {
    format!("hmac-sha256:{}", hmac_sha256_hex(key, data))
}
pub fn verify_signature(sig: &str, key: Option<&[u8]>, data: &[u8]) -> Result<bool, String> {
    if let Some(hex) = sig.strip_prefix("hmac-sha256:") {
        let key = key.ok_or("signature is HMAC, provide --key-file")?;
        let expected = hmac_sha256_hex(key, data);
        Ok(hex.len() == expected.len()
            && hex
                .bytes()
                .zip(expected.bytes())
                .fold(0u8, |a, (x, y)| a | (x ^ y))
                == 0)
    } else if sig.starts_with("ed25519:") {
        Err("ed25519 module signature: verify with `rdza module verify --ed25519-pubkey <plik.pem>`".into())
    } else if sig.is_empty() {
        Ok(false)
    } else {
        Err(format!(
            "unknown signature format: {}",
            &sig[..sig.len().min(24)]
        ))
    }
}

/// Ed25519 przez openssl (gdy dostępny); klucz PEM PKCS8.
pub fn sign_ed25519(key_pem: &Path, data: &[u8]) -> Result<String, String> {
    // Unikalny prywatny katalog tymczasowy: przewidywalna nazwa
    // rdza-sign-<pid> pozwalała podstawić symlink i przekierować
    // zapis/odczyt podpisu. create_dir (nie _all) odrzuca istniejący.
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("rdza-sign-{}-{nonce}", std::process::id()));
    fs::create_dir(&dir).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    }
    let result = (|| -> Result<Vec<u8>, String> {
        let msg = dir.join("msg.bin");
        let sig = dir.join("sig.bin");
        fs::write(&msg, data).map_err(|e| e.to_string())?;
        let out = std::process::Command::new("openssl")
            .args(["pkeyutl", "-sign", "-inkey"])
            .arg(key_pem)
            .arg("-rawin")
            .arg("-in")
            .arg(&msg)
            .arg("-out")
            .arg(&sig)
            .output()
            .map_err(|e| format!("openssl niedostępny ({e}); użyj HMAC albo zainstaluj openssl"))?;
        if !out.status.success() {
            return Err(format!(
                "openssl sign: {}",
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        // Odczyt PRZED usunięciem katalogu: wcześniej remove_dir_all
        // szedł przed fs::read i podpis zawsze wychodził pusty.
        fs::read(&sig).map_err(|e| format!("openssl sign: cannot read signature: {e}"))
    })();
    let _ = fs::remove_dir_all(&dir);
    let bytes = result?;
    if bytes.len() != 64 {
        return Err(format!(
            "openssl sign: Ed25519 signature has {} bytes, expected 64",
            bytes.len()
        ));
    }
    Ok(format!(
        "ed25519:{}",
        bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
    ))
}

// --- klient SWAPSRV (HTTP/1.1, std) ---
pub fn server_url() -> String {
    std::env::var("SWAPSRV_URL").unwrap_or_else(|_| "http://127.0.0.1:7421".into())
}
type HttpResult = Result<(u16, Vec<(String, String)>, Vec<u8>), String>;
type DownloadResult = Result<(Vec<u8>, Vec<(String, String)>), String>;

const MAX_SWAPSRV_RESPONSE: u64 = 512 * 1024 * 1024;

fn http(
    method: &str,
    url: &str,
    path: &str,
    headers: &[(String, String)],
    body: &[u8],
) -> HttpResult {
    let rest = url.strip_prefix("http://").ok_or("SWAPSRV URL musi być http:// (Tor: wystaw lokalny port przez tor, HTTPS repozytoria obsługuje rdza repo)")?;
    let (hostport, _) = rest.split_once('/').unwrap_or((rest, ""));
    // host:port bez userinfo i znaków sterujących: hostport trafia
    // do nagłówka Host, a token do Authorization (CRLF = wstrzyknięcie).
    if hostport.is_empty()
        || hostport.len() > 255
        || hostport.contains('@')
        || !hostport.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b':' | b'[' | b']' | b'_')
        })
    {
        return Err(format!("invalid SWAPSRV host: {hostport:?}"));
    }
    if path.bytes().any(|b| b <= b' ' || b == 0x7f) {
        return Err("invalid SWAPSRV request path".into());
    }
    for (k, v) in headers {
        if k.is_empty()
            || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || v.bytes().any(|b| b < b' ' || b == 0x7f)
        {
            return Err(format!("invalid HTTP header: {k:?}"));
        }
    }
    let addr = hostport
        .to_socket_addrs()
        .map_err(|e| format!("połączenie {hostport}: {e}"))?
        .next()
        .ok_or_else(|| format!("połączenie {hostport}: brak adresu"))?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(10))
        .map_err(|e| format!("połączenie {hostport}: {e}"))?;
    stream.set_read_timeout(Some(Duration::from_secs(30))).ok();
    stream.set_write_timeout(Some(Duration::from_secs(30))).ok();
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {hostport}\r\nContent-Length: {}\r\nConnection: close\r\n", body.len());
    if let Ok(t) = std::env::var("SWAPSRV_TOKEN") {
        if !t.is_empty() {
            if t.bytes().any(|b| b <= b' ' || b == 0x7f) {
                return Err("SWAPSRV_TOKEN contains whitespace/control characters".into());
            }
            req += &format!("Authorization: Bearer {t}\r\n");
        }
    }
    for (k, v) in headers {
        req += &format!("{k}: {v}\r\n");
    }
    req += "\r\n";
    stream
        .write_all(req.as_bytes())
        .and_then(|_| stream.write_all(body))
        .map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    stream
        .take(MAX_SWAPSRV_RESPONSE + 1)
        .read_to_end(&mut raw)
        .map_err(|e| e.to_string())?;
    if raw.len() as u64 > MAX_SWAPSRV_RESPONSE {
        return Err(format!(
            "SWAPSRV response exceeds the {MAX_SWAPSRV_RESPONSE}-byte limit"
        ));
    }
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("bad HTTP response")?;
    let head = String::from_utf8_lossy(&raw[..split]).to_string();
    let status: u16 = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let hdrs = head
        .lines()
        .skip(1)
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    Ok((status, hdrs, raw[split + 4..].to_vec()))
}
pub fn fetch_index(url: &str) -> Result<Vec<ModuleEntry>, String> {
    let (status, _, body) = http("GET", url, "/", &[], &[])?;
    if status != 200 {
        return Err(format!(
            "SWAPSRV index HTTP {status}: {}",
            String::from_utf8_lossy(&body)
        ));
    }
    parse_index(&String::from_utf8_lossy(&body))
}
pub fn download(
    url: &str,
    name: &str,
    version: &str,
    kind: Option<&str>,
    platform: Option<&str>,
) -> DownloadResult {
    if !valid_module_name(name) || !valid_module_version(version) {
        return Err(format!("invalid module name/version: {name:?} {version:?}"));
    }
    if kind.is_some_and(|k| ArtifactKind::parse(k).is_none())
        || platform.is_some_and(|p| !valid_header_value(p))
    {
        return Err("invalid module kind/platform".into());
    }
    let mut path = format!("/module/{name}/{version}");
    let mut q = Vec::new();
    if let Some(k) = kind {
        q.push(format!("kind={k}"));
    }
    if let Some(p) = platform {
        q.push(format!("platform={p}"));
    }
    if !q.is_empty() {
        path += &format!("?{}", q.join("&"));
    }
    let (status, hdrs, body) = http("GET", url, &path, &[], &[])?;
    if status != 200 {
        return Err(format!(
            "download HTTP {status}: {}",
            String::from_utf8_lossy(&body)
        ));
    }
    if let Some((_, expected)) = hdrs.iter().find(|(k, _)| k == "x-sha256") {
        if expected.len() != 64
            || !expected.bytes().all(|b| b.is_ascii_hexdigit())
            || sha256_hex(&body) != expected.to_ascii_lowercase()
        {
            return Err("sha256 mismatch po pobraniu".into());
        }
    }
    Ok((body, hdrs))
}
#[allow(clippy::too_many_arguments)] // API publikacji modulu: url/nazwa/wersja/plik/kind/platforma/podpis/force
pub fn publish(
    url: &str,
    name: &str,
    version: &str,
    file: &Path,
    kind: Option<&str>,
    platform: Option<&str>,
    signature: Option<&str>,
    force: bool,
) -> Result<String, String> {
    if !valid_module_name(name) || !valid_module_version(version) {
        return Err(format!("invalid module name/version: {name:?} {version:?}"));
    }
    if platform.is_some_and(|p| !valid_header_value(p))
        || signature.is_some_and(|s| s.bytes().any(|b| b <= b' ' || b == 0x7f))
    {
        return Err("invalid module platform/signature".into());
    }
    let data = fs::read(file).map_err(|e| e.to_string())?;
    let fname = file
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    if !valid_module_file(&fname) {
        return Err(format!("invalid module file name: {fname:?}"));
    }
    let kind = kind
        .and_then(ArtifactKind::parse)
        .unwrap_or_else(|| ArtifactKind::infer(&fname, &data));
    let mut headers = vec![
        ("X-Sha256".into(), sha256_hex(&data)),
        ("X-Artifact-Kind".into(), kind.name().into()),
    ];
    if let Some(p) = platform {
        headers.push(("X-Artifact-Platform".into(), p.into()));
    }
    if let Some(s) = signature {
        headers.push(("X-Signature".into(), s.into()));
    }
    if force {
        headers.push(("X-Force".into(), "1".into()));
    }
    let (status, _, body) = http(
        "PUT",
        url,
        &format!("/module/{name}/{version}/{fname}"),
        &headers,
        &data,
    )?;
    if status / 100 != 2 {
        return Err(format!(
            "publish HTTP {status}: {}",
            String::from_utf8_lossy(&body)
        ));
    }
    Ok(String::from_utf8_lossy(&body).trim().to_string())
}

// --- lokalny rejestr zainstalowanych modułów ---
pub fn modules_dir() -> PathBuf {
    std::env::var("RDZA_MODULES_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            crate::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".rdza")
                .join("modules")
        })
}
pub fn installed() -> Vec<ModuleEntry> {
    let mut out = Vec::new();
    let root = modules_dir();
    if let Ok(names) = fs::read_dir(&root) {
        for n in names.flatten() {
            if let Ok(vers) = fs::read_dir(n.path()) {
                for v in vers.flatten() {
                    if let Ok(files) = fs::read_dir(v.path()) {
                        for f in files.flatten() {
                            let fname = f.file_name().to_string_lossy().to_string();
                            if fname == "module.rdza" {
                                continue;
                            }
                            out.push(ModuleEntry {
                                name: n.file_name().to_string_lossy().into(),
                                version: v.file_name().to_string_lossy().into(),
                                kind: ArtifactKind::infer(&fname, &[]).name().into(),
                                file: fname,
                                ..Default::default()
                            });
                        }
                    }
                }
            }
        }
    }
    out.sort_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then(version_key(&a.version).cmp(&version_key(&b.version)))
    });
    out
}
pub fn install_entry(url: &str, entry: &ModuleEntry) -> Result<PathBuf, String> {
    // Checksum z indeksu jest obowiązkowy i weryfikowany przed
    // zapisem: wcześniej instalacja ufała samemu serwerowi (opcja
    // x-sha256 z tej samej odpowiedzi), a file/name/version z indeksu
    // mogły wyjść poza katalog modułów.
    validate_entry(entry)?;
    let (data, hdrs) = download(
        url,
        &entry.name,
        &entry.version,
        if entry.kind.is_empty() {
            None
        } else {
            Some(&entry.kind)
        },
        if entry.platform.is_empty() {
            None
        } else {
            Some(&entry.platform)
        },
    )?;
    if sha256_hex(&data) != entry.sha256.to_ascii_lowercase() {
        return Err(format!(
            "sha256 mismatch for module {} {} (index {}, downloaded {})",
            entry.name,
            entry.version,
            entry.sha256,
            sha256_hex(&data)
        ));
    }
    if entry.size != 0 && entry.size != data.len() as u64 {
        return Err(format!(
            "size mismatch for module {} {} (index {}, downloaded {})",
            entry.name,
            entry.version,
            entry.size,
            data.len()
        ));
    }
    let fname = hdrs
        .iter()
        .find(|(k, _)| k == "content-disposition")
        .and_then(|(_, v)| v.split("filename=").nth(1))
        .map(|s| s.trim().trim_matches('"').to_string())
        .filter(|s| valid_module_file(s))
        .unwrap_or_else(|| {
            if entry.file.is_empty() {
                format!("{}.rdza", entry.name)
            } else {
                entry.file.clone()
            }
        });
    let dir = modules_dir().join(&entry.name).join(&entry.version);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    if dir
        .symlink_metadata()
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err("symlink module directory refused".into());
    }
    let target = dir.join(&fname);
    // Zapis przez plik tymczasowy + rename: rename zastępuje symlink
    // celu zamiast za nim podążać (TOCTOU po samym sprawdzeniu).
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp = dir.join(format!(".{fname}.tmp-{}-{nonce}", std::process::id()));
    {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(if entry.kind == "binary" { 0o755 } else { 0o644 });
        }
        let mut file = options.open(&tmp).map_err(|e| e.to_string())?;
        file.write_all(&data).map_err(|e| e.to_string())?;
    }
    fs::rename(&tmp, &target).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })?;
    let meta = format!("module {{\n    name = \"{}\"\n    version = \"{}\"\n    kind = \"{}\"\n    platform = \"{}\"\n    sha256 = \"{}\"\n    signature = \"{}\"\n}}\n",
        entry.name, entry.version, entry.kind, entry.platform, sha256_hex(&data),
        entry.signature.replace(['"', '\\', '\n', '\r'], ""));
    let meta_tmp = dir.join(format!(".module.rdza.tmp-{}-{nonce}", std::process::id()));
    fs::write(&meta_tmp, meta).map_err(|e| e.to_string())?;
    fs::rename(&meta_tmp, dir.join("module.rdza")).map_err(|e| e.to_string())?;
    Ok(target)
}

fn opt(args: &[String], name: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == name).map(|w| w[1].clone())
}
fn positional(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut skip = false;
    for a in args {
        if skip {
            skip = false;
            continue;
        }
        if a.starts_with("--") {
            skip = !a.contains('=');
            continue;
        }
        out.push(a.clone());
    }
    out
}

pub fn module_command(args: &[String]) -> Result<(), String> {
    let sub = args.first().map(String::as_str).unwrap_or("list");
    let rest = &args[args.len().min(1)..];
    let url = opt(rest, "--server").unwrap_or_else(server_url);
    let kind = opt(rest, "--kind");
    let platform = opt(rest, "--platform");
    let pos = positional(rest);
    match sub {
        "search" => {
            let entries = fetch_index(&url)?;
            for e in search(&entries, &pos.join(" "), kind.as_deref(), platform.as_deref()) {
                println!("{} {} [{}] {} {}", e.name, e.version, e.kind, e.platform, e.description);
            }
        }
        "list" => {
            if rest.iter().any(|a| a == "--remote") {
                for e in fetch_index(&url)? { println!("{} {} [{}] {}", e.name, e.version, e.kind, e.platform); }
            } else {
                for e in installed() { println!("{} {} [{}] {}", e.name, e.version, e.kind, e.file); }
            }
        }
        "info" => {
            let name = pos.first().ok_or("usage: rdza module info <NAZWA>")?;
            let entries = fetch_index(&url)?;
            let mut found = false;
            for e in entries.iter().filter(|e| &e.name == name) {
                found = true;
                println!("{} {} kind={} platform={} file={} size={} sha256={} signature={} {}",
                    e.name, e.version, e.kind, e.platform, e.file, e.size, e.sha256,
                    if e.signature.is_empty() { "-" } else { &e.signature }, e.description);
            }
            if !found { return Err(format!("brak modułu {name} w rejestrze")); }
        }
        "install" | "update" => {
            let entries = fetch_index(&url)?;
            let names: Vec<String> = if sub == "update" && pos.is_empty() {
                let mut seen = BTreeMap::new();
                for e in installed() { seen.insert(e.name.clone(), e.version.clone()); }
                seen.into_keys().collect()
            } else { pos.clone() };
            if names.is_empty() { return Err("usage: rdza module install <NAZWA[@WERSJA]>...".into()); }
            for spec in names {
                let (name, ver) = spec.split_once('@').map(|(n, v)| (n.to_string(), Some(v.to_string())))
                    .unwrap_or((spec.clone(), None));
                let entry = match &ver {
                    Some(v) => entries.iter().find(|e| e.name == name && &e.version == v
                        && kind.as_deref().map(|k| ArtifactKind::parse(k).map(|kk| kk.name()) == Some(e.kind.as_str())).unwrap_or(true)),
                    None => latest(&entries, &name, kind.as_deref()),
                }.ok_or_else(|| format!("brak {spec} w rejestrze"))?.clone();
                let path = install_entry(&url, &entry)?;
                println!("zainstalowano {} {} [{}] -> {}", entry.name, entry.version, entry.kind, path.display());
            }
        }
        "publish" => {
            // rdza module publish <plik> --name N --version V [--kind K] [--platform P] [--key-file K] [--force]
            let file = pos.first().ok_or("usage: rdza module publish <PLIK> --name N --version V")?;
            let name = opt(rest, "--name").ok_or("--name wymagane")?;
            let version = opt(rest, "--version").ok_or("--version wymagane")?;
            let data = fs::read(file).map_err(|e| e.to_string())?;
            let signature = match opt(rest, "--key-file") {
                Some(kf) if kf.ends_with(".pem") => Some(sign_ed25519(Path::new(&kf), &data)?),
                Some(kf) => Some(sign_hmac(&fs::read(&kf).map_err(|e| e.to_string())?, &data)),
                None => None,
            };
            let out = publish(&url, &name, &version, Path::new(file), kind.as_deref(),
                platform.as_deref(), signature.as_deref(), rest.iter().any(|a| a == "--force"))?;
            println!("opublikowano {name} {version}: {out}");
        }
        "sign" => {
            let file = pos.first().ok_or("usage: rdza module sign <PLIK> --key-file K")?;
            let kf = opt(rest, "--key-file").ok_or("--key-file wymagane")?;
            let data = fs::read(file).map_err(|e| e.to_string())?;
            let sig = if kf.ends_with(".pem") { sign_ed25519(Path::new(&kf), &data)? }
                else { sign_hmac(&fs::read(&kf).map_err(|e| e.to_string())?, &data) };
            println!("{sig}");
            if let Some(out) = opt(rest, "-o") { fs::write(out, format!("{sig}\n")).map_err(|e| e.to_string())?; }
        }
        "verify" => {
            let file = pos.first().ok_or("usage: rdza module verify <PLIK> --signature SIG [--key-file K]")?;
            let sig = opt(rest, "--signature")
                .or_else(|| opt(rest, "--signature-file").and_then(|f| fs::read_to_string(f).ok()).map(|s| s.trim().to_string()))
                .ok_or("--signature albo --signature-file wymagane")?;
            let data = fs::read(file).map_err(|e| e.to_string())?;
            let key = opt(rest, "--key-file").and_then(|f| fs::read(f).ok());
            if verify_signature(&sig, key.as_deref(), &data)? {
                println!("podpis OK sha256={}", sha256_hex(&data));
            } else { return Err("podpis NIEZGODNY".into()); }
        }
        other => return Err(format!("nieznana podkomenda module: {other}\nusage: rdza module search|install|update|publish|sign|verify|list|info")),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const INDEX: &str = r#"{"server":"swapsrv","modules":[{"name":"witaj","versions":[
        {"version":"0.1.0","file":"witaj.rlib","kind":"rlib","platform":"termux-aarch64","sha256":"aa","signature":"","description":"biblioteka","language":"rust","size":10},
        {"version":"0.2.0","file":"libwitaj.so","kind":"dylib","platform":"linux-x86_64","sha256":"bb","signature":"hmac-sha256:x","description":"ffi","language":"rust","size":20}]}]}"#;
    #[test]
    fn index_search_latest() {
        let e = parse_index(INDEX).unwrap();
        assert_eq!(e.len(), 2);
        assert_eq!(search(&e, "witaj", Some("so"), None).len(), 1);
        assert_eq!(latest(&e, "witaj", None).unwrap().version, "0.2.0");
        assert_eq!(latest(&e, "witaj", Some("rlib")).unwrap().version, "0.1.0");
    }
    #[test]
    fn kind_infer() {
        assert_eq!(ArtifactKind::infer("x.rlib", b""), ArtifactKind::Rlib);
        assert_eq!(ArtifactKind::infer("libx.so.1", b""), ArtifactKind::Dylib);
        assert_eq!(ArtifactKind::infer("x.a", b""), ArtifactKind::StaticLib);
        assert_eq!(ArtifactKind::infer("x.o", b""), ArtifactKind::Object);
        assert_eq!(
            ArtifactKind::infer("x.rdza", b""),
            ArtifactKind::RdzaPackage
        );
        assert_eq!(
            ArtifactKind::infer("prog", b"\x7fELF.."),
            ArtifactKind::Binary
        );
    }
    #[test]
    fn hmac_sign_verify() {
        let sig = sign_hmac(b"sekret-klucz", b"dane");
        assert!(verify_signature(&sig, Some(b"sekret-klucz"), b"dane").unwrap());
        assert!(!verify_signature(&sig, Some(b"sekret-klucz"), b"inne").unwrap());
        assert!(!verify_signature(&sig, Some(b"zly"), b"dane").unwrap());
    }

    #[test]
    fn json_depth_and_entry_validation() {
        let deep = "[".repeat(200) + &"]".repeat(200);
        assert!(parse_json(&deep).is_err());
        let mut e = ModuleEntry {
            name: "witaj".into(),
            version: "0.1.0".into(),
            file: "witaj.rlib".into(),
            kind: "rlib".into(),
            sha256: "a".repeat(64),
            ..Default::default()
        };
        assert!(validate_entry(&e).is_ok());
        e.file = "../../evil".into();
        assert!(validate_entry(&e).is_err());
        e.file = "witaj.rlib".into();
        e.name = "../evil".into();
        assert!(validate_entry(&e).is_err());
        e.name = "witaj".into();
        e.sha256 = String::new();
        assert!(
            validate_entry(&e).is_err(),
            "brak checksum = odmowa instalacji"
        );
        e.sha256 = "a".repeat(64);
        e.platform = "x\r\nInjected: 1".into();
        assert!(validate_entry(&e).is_err());
    }
}

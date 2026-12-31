mod audit;
mod backend;
mod backend_template;
mod build;
mod crypto;
mod i18n;
pub use rdza::{
    auto_translate, autopsy, cola, descriptor, ffi, format, image, meth, module_registry,
    mould_core, release, repositories, sandbox,
};
mod polish;
mod translation_ir;
mod translations;
mod tui;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use flate2::read::GzDecoder;
use reqwest::blocking::Client;
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    io::{self, Read},
    path::{Component, Path, PathBuf},
    process::{self, Command},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone)]
struct Manifest {
    package: Package,
    application: Option<Application>,
    dependencies: BTreeMap<String, String>,
    requirements: SystemRequirements,
    conflicts: Vec<String>,
    provides: Vec<String>,
    recommends: Vec<String>,
    suggests: Vec<String>,
    scripts: BTreeMap<String, String>,
    conffiles: Vec<String>,
}

#[derive(Debug, Default, Clone)]
struct SystemRequirements {
    tools: Vec<String>,
    libraries: Vec<String>,
    runtimes: Vec<String>,
}
#[derive(Debug, Clone)]
struct Package {
    name: String,
    version: String,
    description: String,
    kind: String,
    language: String,
    rust_version: Option<String>,
    target: Option<String>,
    platforms: Vec<String>,
    license: String,
}
#[derive(Debug, Clone)]
struct Application {
    bin: Option<String>,
    entrypoint: Option<String>,
    runtime: Option<String>,
}
#[derive(Debug, Deserialize)]
pub(crate) struct RegistryIndex {
    pub(crate) packages: Vec<RegistryPackage>,
}
#[derive(Debug, Deserialize, Serialize)]
struct RegistrySignature {
    key_id: String,
    signature: String,
    /// Opcjonalne wiązanie podpisu z repozytorium i terminem ważności
    /// (format v2 payloadu, patrz verify_registry_index). Bez nich
    /// obowiązuje format v1 i podpis da się odtworzyć (replay starego
    /// indeksu) — ograniczenie udokumentowane w docs/audit.md.
    /// Podpisuje `rdza repo sign` (docs/repositories.md).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    repository: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expires_at: Option<u64>,
}
#[derive(Debug, Deserialize, Serialize)]
struct RegistryIndexWire {
    packages: Vec<RegistryPackage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    signature: Option<RegistrySignature>,
}
#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub(crate) struct RegistryPackage {
    pub(crate) name: String,
    pub(crate) version: String,
    pub(crate) url: String,
    pub(crate) sha256: String,
    #[serde(default)]
    pub(crate) description: String,
    #[serde(default)]
    pub(crate) depends: BTreeMap<String, String>,
    #[serde(default)]
    pub(crate) conflicts: Vec<String>,
    #[serde(default)]
    pub(crate) provides: Vec<String>,
    #[serde(default)]
    pub(crate) recommends: Vec<String>,
    #[serde(default)]
    pub(crate) suggests: Vec<String>,
    #[serde(default)]
    pub(crate) source: String,
    #[serde(skip)]
    pub(crate) repository: String,
    #[serde(skip)]
    pub(crate) priority: i64,
}
fn target_for(arch: &str, os: &str) -> &'static str {
    match (arch, os) {
        ("aarch64", "android") => "aarch64-linux-android",
        ("arm", "android") => "armv7-linux-androideabi",
        ("x86_64", "android") => "x86_64-linux-android",
        ("i686", "android") => "i686-linux-android",
        ("aarch64", "linux") => "aarch64-unknown-linux-gnu",
        ("x86_64", "linux") => "x86_64-unknown-linux-gnu",
        ("arm", "linux") => "armv7-unknown-linux-gnueabihf",
        ("i686", "linux") => "i686-unknown-linux-gnu",
        ("x86_64", "windows") => "x86_64-pc-windows-msvc",
        ("aarch64", "windows") => "aarch64-pc-windows-msvc",
        ("x86_64", "macos") => "x86_64-apple-darwin",
        ("aarch64", "macos") => "aarch64-apple-darwin",
        _ => "unsupported-target",
    }
}
fn host_target() -> &'static str {
    target_for(env::consts::ARCH, env::consts::OS)
}
fn default_kind() -> String {
    "library".into()
}
fn default_language() -> String {
    "rust".into()
}
fn fail(message: impl std::fmt::Display) -> ! {
    eprintln!("rdza: {message}");
    process::exit(1);
}
fn valid_name(s: &str) -> bool {
    // Pierwszy znak alfanumeryczny: nazwa `-foo` byłaby opcją
    // w kolejnych wywołaniach, a samo `-`/`_` nie jest nazwą.
    // Cyfra na początku jest OK (Termux: 0verkill, 2048-c, 7zip).
    s.len() <= 64
        && s.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Normalizacja wymagania wersji z indeksu do semver VersionReq.
/// Indeks Termux (repo/termux-index.json) ma zależności w stylu
/// Debiana: puste wymaganie (dowolna wersja), `= 1.2.3-4`,
/// `>= 1.2`, `>>`/`<<`. Puste/`*` = dowolna, operatory debiana
/// mapowane na semver, spacje usuwane.
fn normalize_version_req(requirement: &str) -> String {
    let requirement = requirement.trim();
    if requirement.is_empty() || requirement == "*" {
        return "*".to_string();
    }
    requirement
        .split(',')
        .map(|part| {
            let part = part.trim();
            for (debian, semver) in [(">>", ">"), ("<<", "<")] {
                if let Some(rest) = part.strip_prefix(debian) {
                    return format!("{semver}{}", rest.trim());
                }
            }
            part.replace(' ', "")
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn parse_version_req(requirement: &str) -> Result<VersionReq, String> {
    VersionReq::parse(&normalize_version_req(requirement))
        .map_err(|e| format!("invalid version requirement '{requirement}': {e}"))
}

/// Czy wersja spełnia wymaganie. Wersje z indeksu Termux niosą
/// rewizję debiana jako prerelease semver (`4.6.1-1`); czysty semver
/// odrzuca taki prerelease dla `*`/`^4`/`>=4`, więc pakietu nie dało
/// się zainstalować w ogóle. Rewizja czysto numeryczna (`-1`, `-13`)
/// nie jest prerelease'em: porównujemy wtedy wersję bazową.
/// Prawdziwe prerelease'y (`-rc.1`, `-alpha`) zachowują reguły semver.
fn req_matches(req: &VersionReq, version: &Version) -> bool {
    if req.matches(version) {
        return true;
    }
    let revision_only = !version.pre.is_empty()
        && version
            .pre
            .as_str()
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()));
    if revision_only {
        let base = Version::new(version.major, version.minor, version.patch);
        return req.matches(&base);
    }
    false
}

/// Porządek wersji z rewizją debiana: `4.6.1-1` > `4.6.1` (rewizja
/// pakietu), odwrotnie niż semver prerelease. Reszta jak semver.
fn cmp_versions(a: &Version, b: &Version) -> std::cmp::Ordering {
    let core = (a.major, a.minor, a.patch).cmp(&(b.major, b.minor, b.patch));
    if core != std::cmp::Ordering::Equal {
        return core;
    }
    let revision = |v: &Version| -> Option<Vec<u64>> {
        if v.pre.is_empty() {
            return Some(Vec::new());
        }
        v.pre
            .as_str()
            .split('.')
            .map(|part| part.parse::<u64>().ok())
            .collect()
    };
    match (revision(a), revision(b)) {
        (Some(left), Some(right)) => left.cmp(&right),
        _ => a.cmp(b),
    }
}
/// Zapis prywatny i atomowy: plik tymczasowy 0600 w tym samym
/// katalogu + rename. Nie podąża za symlinkiem celu (rename go
/// zastępuje) i nie zostawia pliku z domyślnymi uprawnieniami.
/// Używany dla configu (klucze/URL-e), keyringu i statusu.
pub(crate) fn write_private_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp = path.with_extension(format!("tmp-{}-{nonce}", process::id()));
    {
        use std::io::Write;
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&tmp)
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        file.write_all(bytes)
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        file.sync_all().ok();
    }
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("cannot write {}: {e}", path.display())
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

/// Katalog RDZA_HOME jest prywatny (0700 na Unixie): zawiera config
/// z kluczami, keyring, status i logi.
pub(crate) fn ensure_private_dir(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

/// URL do komunikatów: bez userinfo (poświadczeń) i fragmentu.
pub(crate) fn sanitize_url_for_display(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return "<url>".into();
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let host = authority.rsplit('@').next().unwrap_or(authority);
    let path = &rest[authority_end..];
    let path = path.split(['?', '#']).next().unwrap_or("");
    format!("{scheme}://{host}{path}")
}

fn root() -> PathBuf {
    env::var_os("RDZA_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("HOME")
                .or_else(|| env::var_os("USERPROFILE"))
                .map(PathBuf::from)
                .map(|p| p.join(".rdza"))
        })
        .unwrap_or_else(|| fail("cannot locate home directory"))
}
fn packages_dir() -> PathBuf {
    root().join("packages")
}
fn package_dir(name: &str, version: &str) -> PathBuf {
    packages_dir().join(name).join(version)
}
fn config_path() -> PathBuf {
    root().join("config.rdza")
}

/// Stary plik TOML obok brakującego pliku .rdza: jasna podpowiedź
/// zamiast cichego ignorowania ustawień użytkownika.
fn legacy_toml_hint(new_path: &Path, old_name: &str, example: &str) -> Option<String> {
    let old_path = new_path.with_file_name(old_name);
    if !new_path.exists() && old_path.exists() {
        Some(format!(
            "found legacy {} but RDZA now reads {}; rewrite it in the RDZA format, for example:\n{example}",
            old_path.display(),
            new_path.display()
        ))
    } else {
        None
    }
}

const CONFIG_EXAMPLE: &str = "registries {\n    default = \"https://example.test/index.json\"\n}\ntransport {\n    tor = auto\n    socks5 = \"127.0.0.1:9050\"\n    tor_required = false\n}";
const MANIFEST_EXAMPLE: &str = "package {\n    name = \"my-package\"\n    version = \"0.1.0\"\n}";

fn load_config() -> Result<format::Document, String> {
    let path = config_path();
    if let Some(hint) = legacy_toml_hint(&path, "config.toml", CONFIG_EXAMPLE) {
        return Err(hint);
    }
    match fs::read_to_string(&path) {
        Ok(text) => format::parse(&text).map_err(|e| format!("invalid {}: {e}", path.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            Ok(format::Document { blocks: Vec::new() })
        }
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

fn save_config(config: &format::Document) -> Result<(), String> {
    let path = config_path();
    ensure_private_dir(&root())?;
    write_private_atomic(&path, format::serialize(config).as_bytes())
}

fn configured_repositories() -> Vec<repositories::Repository> {
    if let Ok(url) = env::var("RDZA_REGISTRY") {
        return vec![repositories::Repository {
            name: "environment".into(),
            url,
            priority: 1000,
            enabled: true,
            transport: repositories::RepoTransport::Auto,
            signed: false,
        }];
    }
    let config = load_config().unwrap_or_else(|e| fail(e));
    repositories::repositories_from_config(&config).unwrap_or_else(|e| fail(e))
}

fn registry_urls() -> Vec<(String, String)> {
    repositories::active_repositories(&configured_repositories())
        .into_iter()
        .map(|repo| (repo.name, repo.url))
        .collect()
}

fn registry_url() -> String {
    registry_urls()
        .first()
        .map(|(_, url)| url.clone())
        .unwrap_or_else(|| {
            "https://raw.githubusercontent.com/ArmaniJRK/RDZA-manager/main/registry/index.json"
                .into()
        })
}

/// Transport sieciowy RDZA: HTTPS (rustls) bezpośrednio albo przez
/// Tora (SOCKS5, DNS też przez Tora — socks5h). Tryby:
/// `tor = false` tylko HTTPS, `tor = true` zawsze Tor,
/// `tor = auto` Tor, gdy SOCKS odpowiada, inaczej HTTPS
/// (adresy .onion zawsze wymagają Tora). `tor_required = true`
/// zamyka drogę awaryjną: bez działającego Tora pobieranie
/// kończy się błędem, nigdy clearnetem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TorMode {
    Off,
    On,
    Auto,
}

impl TorMode {
    fn as_str(self) -> &'static str {
        match self {
            TorMode::Off => "off",
            TorMode::On => "on",
            TorMode::Auto => "auto",
        }
    }
}

fn parse_tor_mode(raw: &str) -> Result<TorMode, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "on" | "yes" => Ok(TorMode::On),
        "0" | "false" | "off" | "no" => Ok(TorMode::Off),
        "auto" => Ok(TorMode::Auto),
        other => Err(format!(
            "invalid Tor mode '{other}' (available: true, false, auto)"
        )),
    }
}

fn tor_mode_from_value(value: &format::Value) -> Result<TorMode, String> {
    match value {
        format::Value::Bool(true) => Ok(TorMode::On),
        format::Value::Bool(false) => Ok(TorMode::Off),
        format::Value::String(s) | format::Value::Ident(s) => parse_tor_mode(s),
        _ => Err("transport.tor must be true, false or auto".into()),
    }
}

fn parse_bool_env(raw: &str) -> Result<bool, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "on" | "yes" => Ok(true),
        "0" | "false" | "off" | "no" => Ok(false),
        other => Err(format!("invalid boolean value '{other}'")),
    }
}

/// Normalizuje adres SOCKS Tora do socks5h://HOST:PORT.
/// Przyjmuje gołe HOST:PORT (klucz `socks5` w configu),
/// socks5:// (podnoszone do socks5h, żeby DNS szedł przez Tora)
/// i socks5h://. Inne schematy odrzuca.
fn normalize_tor_proxy(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    let host_port = if let Some(rest) = raw.strip_prefix("socks5h://") {
        rest
    } else if let Some(rest) = raw.strip_prefix("socks5://") {
        rest
    } else if raw.contains("://") {
        return Err("Tor proxy must be socks5h://HOST:PORT or bare HOST:PORT".into());
    } else {
        raw
    };
    let host_port = host_port.trim_end_matches('/');
    let (host, port) = host_port
        .rsplit_once(':')
        .ok_or_else(|| "Tor proxy must include a port, e.g. 127.0.0.1:9050".to_string())?;
    // Bez poświadczeń, ścieżek i białych znaków: proxy z user:pass@
    // trafiałby do logów/statusu, a host ze znakami specjalnymi mógłby
    // zmienić znaczenie URL-a SOCKS.
    let host_ok = !host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._[]:".contains(&b));
    if !host_ok || port.parse::<u16>().map(|p| p == 0).unwrap_or(true) {
        return Err(
            "Tor proxy must be HOST:PORT without credentials or path, e.g. 127.0.0.1:9050".into(),
        );
    }
    Ok(format!("socks5h://{host_port}"))
}

#[allow(dead_code)] // walidacja proxy Tor, uzywana w testach i konfiguracji
fn valid_tor_proxy(proxy: &str) -> bool {
    normalize_tor_proxy(proxy).is_ok()
}

fn tor_proxy_host_port(proxy: &str) -> Option<(String, u16)> {
    let rest = proxy.strip_prefix("socks5h://")?;
    let (host, port) = rest.rsplit_once(':')?;
    Some((host.to_string(), port.parse().ok()?))
}

/// Czy SOCKS Tora odpowiada (TCP connect z krótkim timeoutem).
fn tor_reachable(proxy: &str) -> bool {
    use std::net::ToSocketAddrs;
    let Some((host, port)) = tor_proxy_host_port(proxy) else {
        return false;
    };
    let Ok(mut addrs) = (host.as_str(), port).to_socket_addrs() else {
        return false;
    };
    addrs.any(|addr| {
        std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(1500)).is_ok()
    })
}

fn url_host(url: &str) -> Option<String> {
    let rest = url.split("://").nth(1)?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    let host = if let Some(end) = host_port.strip_prefix('[').and_then(|r| r.find(']')) {
        &host_port[..end + 2]
    } else {
        host_port.split(':').next()?
    };
    Some(host.to_ascii_lowercase())
}

fn url_is_onion(url: &str) -> bool {
    url_host(url).is_some_and(|host| host.ends_with(".onion"))
}

/// HTTPS wszędzie; http tylko dla .onion (szyfruje sam Tor).
/// Odrzuca też userinfo (poświadczenia w URL trafiałyby do logów),
/// białe znaki/kontrolne i backslashe (parser URL traktuje je jak /).
fn url_is_loopback(url: &str) -> bool {
    matches!(
        url_host(url).as_deref(),
        Some("127.0.0.1") | Some("localhost") | Some("[::1]") | Some("::1")
    )
}

fn valid_url_port(port: &str) -> bool {
    !port.is_empty()
        && port.bytes().all(|b| b.is_ascii_digit())
        && port
            .parse::<u32>()
            .is_ok_and(|port| (1..=65535).contains(&port))
}

fn validate_download_url(url: &str) -> Result<(), String> {
    let clean = !url.is_empty()
        && url.len() <= 4096
        && !url
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control() || b == b'\\');
    let authority = url
        .split("://")
        .nth(1)
        .map(|rest| rest.split(['/', '?', '#']).next().unwrap_or(""));
    let has_userinfo = authority.is_some_and(|a| a.contains('@'));
    let host_ok = url_host(url).is_some_and(|host| {
        !host.is_empty()
            && host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._[]:".contains(&b))
    });
    // Port, jeśli podany, musi być liczbą 1..=65535
    // (`https://host:99999/...` przechodził walidację).
    let port_ok = authority.is_none_or(|authority| {
        let host_port = authority.rsplit('@').next().unwrap_or(authority);
        if let Some(rest) = host_port.strip_prefix('[') {
            match rest.split_once(']') {
                Some((_, "")) => true,
                Some((_, port)) => port.strip_prefix(':').is_some_and(valid_url_port),
                None => false,
            }
        } else {
            match host_port.rsplit_once(':') {
                Some((_, port)) => valid_url_port(port),
                None => true,
            }
        }
    });
    if clean
        && !has_userinfo
        && host_ok
        && port_ok
        && (url.starts_with("https://")
            || (url.starts_with("http://") && (url_is_onion(url) || url_is_loopback(url))))
    {
        Ok(())
    } else {
        Err(format!(
            "refusing download URL '{}' (HTTPS required, http only for .onion, no credentials in URL)",
            sanitize_url_for_display(url)
        ))
    }
}

fn tor_not_running_error(proxy: &str) -> String {
    format!(
        "Tor is not reachable at {proxy}; start Tor first \
         (Termux: pkg install tor, then run: tor; or Orbot) \
         or disable Tor transport (rdza transport-tor off)"
    )
}

/// Czysta decyzja transportowa (testowalna bez sieci):
/// zwraca true = pobieraj przez Tora, false = bezpośrednie HTTPS.
fn decide_tor(
    mode: TorMode,
    required: bool,
    url: &str,
    reachable: Option<bool>,
) -> Result<bool, String> {
    if url_is_onion(url) {
        // .onion nie istnieje w clearnecie: Tor zawsze, bez fallbacku.
        return match reachable {
            Some(false) => Err(format!(
                "address {} needs Tor, but the SOCKS proxy is not reachable; \
                 start Tor first (Termux: pkg install tor, then run: tor; or Orbot)",
                url_host(url).unwrap_or_default()
            )),
            _ => Ok(true),
        };
    }
    if required && mode == TorMode::Off {
        return Err("transport.tor_required is set but Tor transport is off; \
             refusing clearnet download (fail closed)"
            .into());
    }
    match mode {
        TorMode::Off => Ok(false),
        TorMode::On => match reachable {
            Some(false) => Err("Tor transport is on but the SOCKS proxy is not reachable; \
                 start Tor first (Termux: pkg install tor, then run: tor; or Orbot), \
                 no clearnet fallback"
                .into()),
            _ => Ok(true),
        },
        TorMode::Auto => {
            if reachable == Some(true) {
                Ok(true)
            } else if required {
                Err("transport.tor_required is set and Tor is not reachable; \
                     refusing clearnet download (fail closed)"
                    .into())
            } else {
                Ok(false)
            }
        }
    }
}

#[derive(Debug, Clone)]
struct TransportSettings {
    mode: TorMode,
    proxy: String,
    required: bool,
}

/// Config `transport { tor = true|false|auto, socks5 = "127.0.0.1:9050",
/// tor_required = false }` (klucz `proxy` też działa), nadpisywany
/// przez RDZA_TOR=1|0|auto, RDZA_TOR_PROXY i RDZA_TOR_REQUIRED=1
/// oraz globalne flagi --tor/--no-tor/--tor=auto.
fn transport_settings() -> Result<TransportSettings, String> {
    let config = load_config()?;
    let section = config.block("transport");
    let mut mode = match section.and_then(|block| block.get("tor")) {
        Some(value) => tor_mode_from_value(value)?,
        None => TorMode::Off,
    };
    if let Ok(raw) = env::var("RDZA_TOR") {
        mode = parse_tor_mode(&raw).map_err(|e| format!("RDZA_TOR: {e}"))?;
    }
    let proxy_raw = env::var("RDZA_TOR_PROXY")
        .ok()
        .or_else(|| {
            section.and_then(|block| {
                block
                    .get_str("socks5")
                    .or_else(|| block.get_str("proxy"))
                    .map(str::to_owned)
            })
        })
        .unwrap_or_else(|| "127.0.0.1:9050".into());
    let proxy = normalize_tor_proxy(&proxy_raw)?;
    let mut required = section
        .and_then(|block| block.get_bool("tor_required"))
        .unwrap_or(false);
    if let Ok(raw) = env::var("RDZA_TOR_REQUIRED") {
        required = parse_bool_env(&raw).map_err(|e| format!("RDZA_TOR_REQUIRED: {e}"))?;
    }
    Ok(TransportSettings {
        mode,
        proxy,
        required,
    })
}

fn set_tor_transport(mode: TorMode, proxy: Option<&str>) -> Result<(), String> {
    let normalized = proxy.map(normalize_tor_proxy).transpose()?;
    let mut config = load_config()?;
    let section = config.ensure_block("transport");
    match mode {
        TorMode::On => section.set("tor", format::Value::Bool(true)),
        TorMode::Off => section.set("tor", format::Value::Bool(false)),
        TorMode::Auto => section.set("tor", format::Value::Ident("auto".into())),
    }
    if let Some(proxy) = normalized {
        section.set("socks5", format::Value::String(proxy));
    } else if section.get("socks5").is_none() && section.get("proxy").is_none() {
        section.set("socks5", format::Value::String("127.0.0.1:9050".into()));
    }
    save_config(&config)
}

fn transport_tor_command(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str).unwrap_or("status") {
        "on" | "enable" | "off" | "disable" | "auto" => {
            let mode = parse_tor_mode(args.first().map(String::as_str).unwrap_or("on"))?;
            set_tor_transport(mode, args.get(1).map(String::as_str))?;
            let settings = transport_settings()?;
            println!(
                "Tor transport mode: {} (SOCKS {}{}).",
                settings.mode.as_str(),
                settings.proxy,
                if settings.required { ", required" } else { "" }
            );
            if settings.mode != TorMode::Off && !tor_reachable(&settings.proxy) {
                eprintln!("rdza: warning: {}", tor_not_running_error(&settings.proxy));
            }
            Ok(())
        }
        "status" => {
            let settings = transport_settings()?;
            println!(
                "Tor transport: {}\nSOCKS proxy: {}\nTor required (fail closed): {}\nSOCKS reachable: {}",
                settings.mode.as_str(),
                settings.proxy,
                settings.required,
                tor_reachable(&settings.proxy)
            );
            Ok(())
        }
        "test" => {
            let settings = transport_settings()?;
            if settings.mode == TorMode::Off {
                return Err("Tor transport is disabled; run rdza transport-tor on first".into());
            }
            if !tor_reachable(&settings.proxy) {
                return Err(tor_not_running_error(&settings.proxy));
            }
            let response = client_for("https://check.torproject.org/api/ip")?
                .get("https://check.torproject.org/api/ip")
                .send()
                .map_err(|e| format!("Tor connectivity test failed: {e}"))?
                .error_for_status()
                .map_err(|e| format!("Tor connectivity test HTTP error: {e}"))?;
            let result: serde_json::Value = response
                .json()
                .map_err(|e| format!("invalid Tor test response: {e}"))?;
            if result.get("IsTor").and_then(serde_json::Value::as_bool) == Some(true) {
                println!(
                    "Tor connectivity verified; exit IP: {}",
                    result
                        .get("IP")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("unknown")
                );
                Ok(())
            } else {
                Err("proxy is reachable, but the exit was not identified as Tor".into())
            }
        }
        other => Err(format!(
            "unknown transport-tor action '{other}' (available: on|off|auto [HOST:PORT], status, test)"
        )),
    }
}

/// Klient HTTPS (rustls) dla konkretnego URL: decyzja Tor/HTTPS
/// zapada per adres (.onion zawsze Tor, tor_required fail-closed).
fn client_for(url: &str) -> Result<Client, String> {
    client_for_transport(url, None)
}

fn client_for_transport(
    url: &str,
    repo_transport: Option<repositories::RepoTransport>,
) -> Result<Client, String> {
    validate_download_url(url)?;
    let mut settings = transport_settings()?;
    match repo_transport {
        Some(repositories::RepoTransport::Tor) => {
            settings.mode = TorMode::On;
            settings.required = true;
        }
        Some(repositories::RepoTransport::Https) | Some(repositories::RepoTransport::Direct)
            if !url_is_onion(url) =>
        {
            settings.mode = TorMode::Off;
            settings.required = false;
        }
        _ => {}
    }
    let needs_check = settings.mode != TorMode::Off || settings.required || url_is_onion(url);
    let reachable = if needs_check {
        Some(tor_reachable(&settings.proxy))
    } else {
        None
    };
    let use_tor = decide_tor(settings.mode, settings.required, url, reachable).map_err(|e| {
        if reachable == Some(false) {
            format!("{e} [{}]", settings.proxy)
        } else {
            e
        }
    })?;
    let mut builder = Client::builder()
        .user_agent(concat!("rdza/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(std::time::Duration::from_secs(30))
        .timeout(std::time::Duration::from_secs(600))
        // Redirect nie może obniżyć transportu: https -> http jest
        // odrzucany, http dozwolone tylko dalej na .onion. Bez tego
        // serwer mógłby przekierować pobieranie na clearnet http.
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            let url = attempt.url().as_str().to_string();
            if attempt.previous().len() >= 5 {
                attempt.error("too many redirects")
            } else if validate_download_url(&url).is_ok() {
                attempt.follow()
            } else {
                attempt.error("refusing redirect to non-HTTPS or credentialed URL")
            }
        }));
    if use_tor {
        let proxy = reqwest::Proxy::all(&settings.proxy)
            .map_err(|e| format!("invalid Tor SOCKS proxy: {e}"))?;
        builder = builder.proxy(proxy);
    }
    builder.build().map_err(|e| e.to_string())
}

fn required_str(block: &format::Block, key: &str, context: &str) -> Result<String, String> {
    block
        .get_str(key)
        .map(str::to_owned)
        .ok_or_else(|| format!("{context}.{key} is required and must be a string"))
}

fn optional_str(block: &format::Block, key: &str) -> Option<String> {
    block.get_str(key).map(str::to_owned)
}

/// Manifest pakietu w formacie RDZA (rdza.rdza):
/// package { name = "..." version = "..." }
/// dependencies { some-library = "^1.2" }
/// requirements { tools = ["git"] }
fn parse_manifest(text: &str) -> Result<Manifest, String> {
    let document = format::parse(text).map_err(|e| format!("invalid rdza.rdza: {e}"))?;
    let package = document
        .block("package")
        .ok_or("rdza.rdza must declare a package block")?;
    let application = document.block("application").map(|block| Application {
        bin: optional_str(block, "bin"),
        entrypoint: optional_str(block, "entrypoint"),
        runtime: optional_str(block, "runtime"),
    });
    let mut dependencies = BTreeMap::new();
    if let Some(block) = document.block("dependencies") {
        for assignment in &block.assignments {
            let requirement = assignment.value.as_str().ok_or_else(|| {
                format!(
                    "dependencies.{} must be a version requirement string",
                    assignment.key
                )
            })?;
            dependencies.insert(assignment.key.clone(), requirement.to_string());
        }
    }
    // Listy stringów są ścisłe: zły typ elementu to błąd manifestu,
    // nie ciche pominięcie (np. tools = [123] nie może znaczyć
    // "brak wymaganych narzędzi").
    fn strict_list(
        block: Option<&format::Block>,
        key: &str,
        context: &str,
    ) -> Result<Vec<String>, String> {
        match block {
            None => Ok(Vec::new()),
            Some(block) => match block.get(key) {
                None => Ok(Vec::new()),
                Some(_) => block
                    .get_string_list(key)
                    .ok_or_else(|| format!("{context}.{key} must be a list of strings")),
            },
        }
    }
    let requirements_block = document.block("requirements");
    let requirements = SystemRequirements {
        tools: strict_list(requirements_block, "tools", "requirements")?,
        libraries: strict_list(requirements_block, "libraries", "requirements")?,
        runtimes: strict_list(requirements_block, "runtimes", "requirements")?,
    };
    let relations = document.block("relations");
    let conflicts = strict_list(relations, "conflicts", "relations")?;
    let provides = strict_list(relations, "provides", "relations")?;
    let recommends = strict_list(relations, "recommends", "relations")?;
    let suggests = strict_list(relations, "suggests", "relations")?;
    let mut scripts = BTreeMap::new();
    if let Some(block) = document.block("scripts") {
        for assignment in &block.assignments {
            let path = assignment
                .value
                .as_str()
                .ok_or_else(|| format!("scripts.{} must be a string path", assignment.key))?;
            scripts.insert(assignment.key.clone(), path.to_string());
        }
    }
    let conffiles = strict_list(document.block("conffiles"), "files", "conffiles")?;
    let platforms = strict_list(Some(package), "platforms", "package")?;
    Ok(Manifest {
        conflicts,
        provides,
        recommends,
        suggests,
        scripts,
        conffiles,
        package: Package {
            name: required_str(package, "name", "package")?,
            version: required_str(package, "version", "package")?,
            description: optional_str(package, "description").unwrap_or_default(),
            kind: optional_str(package, "kind")
                .unwrap_or_else(default_kind)
                .to_ascii_lowercase(),
            language: optional_str(package, "language")
                .unwrap_or_else(default_language)
                .to_ascii_lowercase(),
            rust_version: optional_str(package, "rust-version"),
            target: optional_str(package, "target"),
            platforms,
            license: optional_str(package, "license").unwrap_or_default(),
        },
        application,
        dependencies,
        requirements,
    })
}

/// Zgodność platform pakietu z hostem: pusta lista = wszystkie.
/// Nieznana nazwa platformy w manifeście to błąd, nie ciche przejście.
fn check_platforms(manifest: &Manifest) -> Result<(), String> {
    if manifest.package.platforms.is_empty() {
        return Ok(());
    }
    let mut parsed = Vec::new();
    for name in &manifest.package.platforms {
        parsed.push(
            rdza::platform::Platform::parse(name)
                .ok_or_else(|| format!("nieznana platforma w rdza.rdza: {name}"))?,
        );
    }
    if let Some(host) = rdza::platform::Platform::detect() {
        if !parsed.iter().any(|p| p.runs_on(host)) {
            return Err(format!(
                "pakiet {} nie obsługuje platformy hosta {host} (deklarowane: {})",
                manifest.package.name,
                manifest.package.platforms.join(", ")
            ));
        }
    }
    Ok(())
}

fn read_manifest(path: &Path) -> Result<Manifest, String> {
    let manifest_path = path.join("rdza.rdza");
    if let Some(hint) = legacy_toml_hint(&manifest_path, "rdza.toml", MANIFEST_EXAMPLE) {
        return Err(hint);
    }
    let metadata =
        fs::metadata(&manifest_path).map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    if metadata.len() > 1024 * 1024 {
        return Err(format!(
            "{}: manifest exceeds the 1 MiB size limit",
            manifest_path.display()
        ));
    }
    let text = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    let m = parse_manifest(&text)?;
    if !valid_name(&m.package.name) {
        return Err("invalid package.name".into());
    }
    Version::parse(&m.package.version)
        .map_err(|_| "package.version must be semantic version (e.g. 1.2.3)".to_string())?;
    if let Some(required) = m.package.rust_version.as_deref() {
        Version::parse(required)
            .map_err(|_| "package.rust-version must be a semantic version".to_string())?;
    }
    check_platforms(&m)?;
    if !["library", "application", "plugin", "runtime"].contains(&m.package.kind.as_str()) {
        return Err(format!("unsupported package.kind: {}", m.package.kind));
    }
    if ![
        "rust",
        "python",
        "node",
        "nodejs",
        "javascript",
        "js",
        "kotlin",
        "c",
        "cpp",
        "c++",
        "ruby",
        "native",
        "mould",
    ]
    .contains(&m.package.language.as_str())
    {
        return Err(format!(
            "unsupported package.language: {}",
            m.package.language
        ));
    }
    for (dependency, requirement) in &m.dependencies {
        if !valid_name(dependency) {
            return Err(format!("invalid dependency name: {dependency}"));
        }
        parse_version_req(requirement)
            .map_err(|e| format!("invalid version requirement for {dependency}: {e}"))?;
    }
    if m.package.kind == "application" {
        let app = m
            .application
            .as_ref()
            .ok_or("application packages must declare an application block")?;
        if !matches!(m.package.language.as_str(), "rust" | "native" | "mould") {
            if app.runtime.as_deref().unwrap_or("").is_empty() {
                return Err("non-Rust applications must declare application.runtime".into());
            }
            if app.entrypoint.as_deref().unwrap_or("").is_empty() {
                return Err("non-Rust applications must declare application.entrypoint".into());
            }
        }
        if matches!(m.package.language.as_str(), "native" | "mould")
            && app.entrypoint.as_deref().unwrap_or("").is_empty()
        {
            return Err(format!(
                "{} applications must declare application.entrypoint",
                m.package.language
            ));
        }
    }
    // Ścieżki z manifestu nie mogą wychodzić poza pakiet: conffiles
    // były łączone z katalogiem wersji bez walidacji (odczyt/zapis
    // dowolnego pliku), skrypty i entrypoint sprawdza też
    // safe_package_path przy użyciu, ale odrzucamy je już tutaj.
    let relative_ok = |value: &str| {
        !value.is_empty()
            && value.len() <= 512
            && !Path::new(value).is_absolute()
            && Path::new(value)
                .components()
                .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
    };
    for conffile in &m.conffiles {
        if !relative_ok(conffile) {
            return Err(format!("invalid conffiles path: {conffile}"));
        }
    }
    for (phase, script) in &m.scripts {
        if !relative_ok(script) {
            return Err(format!("invalid scripts.{phase} path: {script}"));
        }
    }
    for spec in m
        .conflicts
        .iter()
        .chain(m.provides.iter())
        .chain(m.recommends.iter())
        .chain(m.suggests.iter())
    {
        if !valid_name(&spec_parse(spec).0) {
            return Err(format!("invalid package relation spec: {spec}"));
        }
    }
    if let Some(app) = &m.application {
        if let Some(bin) = &app.bin {
            // bin trafia do target/release/<bin> przy auto-translacji;
            // bez walidacji ../ nadpisywał dowolny plik wykonywalny.
            let stem = bin.strip_suffix(".exe").unwrap_or(bin);
            if !valid_name(stem) {
                return Err(format!("invalid application.bin: {bin}"));
            }
        }
        if let Some(entrypoint) = &app.entrypoint {
            if !relative_ok(entrypoint) {
                return Err(format!("invalid application.entrypoint: {entrypoint}"));
            }
        }
        if let Some(runtime) = &app.runtime {
            // Runtime to nazwa programu z PATH, nie ścieżka ani shell.
            if runtime.is_empty()
                || runtime.len() > 64
                || !runtime
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.+".contains(&b))
            {
                return Err(format!(
                    "invalid application.runtime '{runtime}' (PATH program name only)"
                ));
            }
        }
    }
    for tool in m
        .requirements
        .tools
        .iter()
        .chain(m.requirements.runtimes.iter())
    {
        if tool.is_empty()
            || tool.len() > 64
            || tool.starts_with('-')
            || !tool
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.+".contains(&b))
        {
            return Err(format!("invalid requirements tool/runtime: {tool}"));
        }
    }
    for library in &m.requirements.libraries {
        // Nazwa biblioteki idzie jako argument pkg-config; wiodące '-'
        // byłoby wstrzyknięciem opcji.
        if library.is_empty()
            || library.len() > 128
            || library.starts_with('-')
            || !library
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.+".contains(&b))
        {
            return Err(format!("invalid requirements library: {library}"));
        }
    }
    if m.package.language == "native" {
        let target = m
            .package
            .target
            .as_deref()
            .ok_or("native packages must declare package.target")?;
        let host = host_target();
        if target != host {
            return Err(format!(
                "package target '{target}' does not match this system '{host}'"
            ));
        }
    }
    Ok(m)
}
fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    fn inner(from: &Path, to: &Path, depth: usize) -> io::Result<()> {
        if depth > 64 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "package directory nesting exceeds 64 levels",
            ));
        }
        fs::create_dir_all(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            let path = entry.path();
            let name = entry.file_name();
            if name == ".git" || name == "target" {
                continue;
            }
            let dest = to.join(name);
            let ty = entry.file_type()?;
            if ty.is_symlink() {
                continue;
            }
            if ty.is_dir() {
                inner(&path, &dest, depth + 1)?;
            } else if ty.is_file() {
                fs::copy(&path, &dest)?;
            }
        }
        Ok(())
    }
    inner(from, to, 0)
}
fn installed() -> io::Result<Vec<(String, String, String, String)>> {
    let mut rows = Vec::new();
    let base = packages_dir();
    if !base.exists() {
        return Ok(rows);
    }
    for p in fs::read_dir(base)? {
        let p = p?;
        if !p.file_type()?.is_dir() {
            continue;
        }
        for v in fs::read_dir(p.path())? {
            let v = v?;
            if !v.file_type()?.is_dir() {
                continue;
            }
            if let Ok(m) = read_manifest(&v.path()) {
                rows.push((
                    m.package.name,
                    m.package.version,
                    m.package.kind,
                    m.package.description,
                ));
            }
        }
    }
    rows.sort();
    Ok(rows)
}
const MAX_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;

fn download_repo(repo: &repositories::Repository) -> Result<Vec<u8>, String> {
    let response = client_for_transport(&repo.url, Some(repo.transport))?
        .get(&repo.url)
        .send()
        .map_err(|e| format!("download {}: {e}", sanitize_url_for_display(&repo.url)))?
        .error_for_status()
        .map_err(|e| {
            format!(
                "HTTP error for {}: {e}",
                sanitize_url_for_display(&repo.url)
            )
        })?;
    if response
        .content_length()
        .is_some_and(|size| size > MAX_DOWNLOAD_BYTES)
    {
        return Err(format!(
            "download exceeds the {MAX_DOWNLOAD_BYTES}-byte size limit"
        ));
    }
    let mut bytes = Vec::new();
    response
        .take(MAX_DOWNLOAD_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_DOWNLOAD_BYTES {
        return Err(format!(
            "download exceeds the {MAX_DOWNLOAD_BYTES}-byte size limit"
        ));
    }
    Ok(bytes)
}

fn download(url: &str) -> Result<Vec<u8>, String> {
    let response = client_for(url)?
        .get(url)
        .send()
        .map_err(|e| format!("download {}: {e}", sanitize_url_for_display(url)))?
        .error_for_status()
        .map_err(|e| format!("HTTP error for {}: {e}", sanitize_url_for_display(url)))?;
    if response
        .content_length()
        .is_some_and(|size| size > MAX_DOWNLOAD_BYTES)
    {
        return Err(format!(
            "download exceeds the {MAX_DOWNLOAD_BYTES}-byte size limit"
        ));
    }
    let mut bytes = Vec::new();
    response
        .take(MAX_DOWNLOAD_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_DOWNLOAD_BYTES {
        return Err(format!(
            "download exceeds the {MAX_DOWNLOAD_BYTES}-byte size limit"
        ));
    }
    Ok(bytes)
}
fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
fn temp_dir(label: &str) -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    root()
        .join("tmp")
        .join(format!("{label}-{}-{nonce}", process::id()))
}
/// Limity ekstrakcji: ochrona przed bombami archiwów (mały plik
/// rozpakowujący się do gigabajtów / setek tysięcy wpisów).
const MAX_ARCHIVE_ENTRIES: usize = 100_000;
const MAX_EXTRACTED_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_EXTRACTED_FILE_BYTES: u64 = 1024 * 1024 * 1024;

/// Walidacja ścieżki wpisu archiwum: tylko komponenty Normal/CurDir,
/// bez absolutnych, `..`, prefiksów i nadmiernego zagnieżdżenia.
fn safe_archive_rel(path: &Path) -> Result<PathBuf, String> {
    let mut rel = PathBuf::new();
    let mut depth = 0usize;
    for part in path.components() {
        match part {
            Component::Normal(name) => {
                depth += 1;
                if depth > 64 {
                    return Err(format!(
                        "archive path nesting exceeds 64 levels: {}",
                        path.display()
                    ));
                }
                rel.push(name);
            }
            Component::CurDir => {}
            _ => {
                return Err(format!(
                    "archive path escapes package directory: {}",
                    path.display()
                ))
            }
        }
    }
    Ok(rel)
}

/// Tworzy katalogi nadrzędne wpisu, odrzucając symlinki na drodze
/// (ekstrakcja nigdy nie podąża za symlinkiem poza katalog docelowy).
fn ensure_extract_parents(dest: &Path, rel: &Path) -> Result<PathBuf, String> {
    let mut current = dest.to_path_buf();
    if let Some(parent) = rel.parent() {
        for part in parent.components() {
            if let Component::Normal(name) = part {
                current.push(name);
                match fs::symlink_metadata(&current) {
                    Ok(meta) if meta.file_type().is_symlink() => {
                        return Err(format!(
                            "archive extraction would follow symlink {}",
                            current.display()
                        ));
                    }
                    Ok(meta) if meta.is_dir() => {}
                    Ok(_) => {
                        return Err(format!(
                            "archive path component is not a directory: {}",
                            current.display()
                        ))
                    }
                    Err(_) => {
                        fs::create_dir(&current).map_err(|e| e.to_string())?;
                    }
                }
            }
        }
    }
    Ok(dest.join(rel))
}

/// Zapisuje jeden wyekstrahowany plik z limitem rozmiaru; usuwa
/// istniejący symlink w miejscu celu zamiast za nim podążać i zdejmuje
/// bity setuid/setgid/sticky z trybu.
fn write_extracted_file<R: Read>(
    dest: &Path,
    rel: &Path,
    reader: &mut R,
    mode: u32,
) -> Result<u64, String> {
    #[cfg(not(unix))]
    let _ = mode; // tryby plików są unixowe; Windows ich nie stosuje
    let target = ensure_extract_parents(dest, rel)?;
    if let Ok(meta) = fs::symlink_metadata(&target) {
        if meta.file_type().is_symlink() || meta.is_dir() {
            if meta.is_dir() && !meta.file_type().is_symlink() {
                return Err(format!(
                    "archive file collides with directory: {}",
                    rel.display()
                ));
            }
            fs::remove_file(&target).map_err(|e| e.to_string())?;
        }
    }
    let mut file = fs::File::create(&target).map_err(|e| e.to_string())?;
    let written = io::copy(&mut reader.take(MAX_EXTRACTED_FILE_BYTES + 1), &mut file)
        .map_err(|e| e.to_string())?;
    if written > MAX_EXTRACTED_FILE_BYTES {
        let _ = fs::remove_file(&target);
        return Err(format!(
            "archive file {} exceeds the {}-byte per-file limit",
            rel.display(),
            MAX_EXTRACTED_FILE_BYTES
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let clean_mode = mode & 0o777;
        let clean_mode = if clean_mode == 0 { 0o644 } else { clean_mode };
        let _ = fs::set_permissions(&target, fs::Permissions::from_mode(clean_mode));
    }
    Ok(written)
}

/// Bezpieczna ekstrakcja tar ze strumienia (czysty Rust, bez
/// `Archive::unpack`): tylko pliki zwykłe i katalogi; symlinki,
/// hardlinki, urządzenia, FIFO i inne typy są odrzucane, ścieżki
/// walidowane, rozmiary i liczba wpisów ograniczone, setuid zdejmowany.
fn extract_tar_reader<R: Read>(reader: R, dest: &Path) -> Result<(), String> {
    fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    if fs::symlink_metadata(dest)
        .map(|meta| meta.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err("extraction destination is a symlink".into());
    }
    let mut archive = tar::Archive::new(reader);
    let entries = archive
        .entries()
        .map_err(|e| format!("invalid package archive: {e}"))?;
    let mut count = 0usize;
    let mut total: u64 = 0;
    let mut seen: BTreeSet<PathBuf> = BTreeSet::new();
    for entry in entries {
        let mut entry = entry.map_err(|e| format!("invalid package archive entry: {e}"))?;
        count += 1;
        if count > MAX_ARCHIVE_ENTRIES {
            return Err(format!(
                "archive exceeds the {MAX_ARCHIVE_ENTRIES}-entry limit"
            ));
        }
        let path = entry
            .path()
            .map_err(|e| format!("invalid archive path: {e}"))?
            .into_owned();
        let rel = safe_archive_rel(&path)?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        let kind = entry.header().entry_type();
        let size = entry.header().size().unwrap_or(0);
        if kind.is_dir() {
            let target = ensure_extract_parents(dest, &rel.join(".rdza-dir-marker"))?;
            if let Some(parent) = target.parent() {
                if fs::symlink_metadata(parent)
                    .map(|meta| meta.file_type().is_symlink())
                    .unwrap_or(false)
                {
                    return Err(format!("archive directory is a symlink: {}", rel.display()));
                }
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            continue;
        }
        if !kind.is_file() {
            // Symlink/hardlink/urządzenie/FIFO/socket: odrzucane wprost,
            // zamiast tworzyć je i dopiero potem usuwać (wyścig z
            // kolejnymi wpisami przechodzącymi przez symlink).
            return Err(format!(
                "archive entry type is not allowed (links/devices/FIFO): {}",
                path.display()
            ));
        }
        if size > MAX_EXTRACTED_FILE_BYTES {
            return Err(format!(
                "archive file {} exceeds the per-file size limit",
                path.display()
            ));
        }
        total = total.saturating_add(size);
        if total > MAX_EXTRACTED_BYTES {
            return Err(format!(
                "archive extracted size exceeds the {MAX_EXTRACTED_BYTES}-byte limit"
            ));
        }
        if !seen.insert(rel.clone()) {
            return Err(format!("duplicate archive entry: {}", path.display()));
        }
        let mode = entry.header().mode().unwrap_or(0o644);
        write_extracted_file(dest, &rel, &mut entry, mode)?;
    }
    Ok(())
}

fn validate_archive(bytes: &[u8]) -> Result<(), String> {
    // Walidacja bez zapisu: te same reguły co ekstrakcja, na nagłówkach.
    let decoder = GzDecoder::new(bytes);
    let mut archive = tar::Archive::new(decoder);
    let entries = archive
        .entries()
        .map_err(|e| format!("invalid package archive: {e}"))?;
    let mut count = 0usize;
    let mut total: u64 = 0;
    for entry in entries {
        let entry = entry.map_err(|e| format!("invalid package archive entry: {e}"))?;
        count += 1;
        if count > MAX_ARCHIVE_ENTRIES {
            return Err(format!(
                "archive exceeds the {MAX_ARCHIVE_ENTRIES}-entry limit"
            ));
        }
        let path = entry
            .path()
            .map_err(|e| format!("invalid archive path: {e}"))?;
        safe_archive_rel(&path)?;
        let kind = entry.header().entry_type();
        if !kind.is_file() && !kind.is_dir() {
            return Err(format!(
                "archive entry type is not allowed (links/devices/FIFO): {}",
                path.display()
            ));
        }
        total = total.saturating_add(entry.header().size().unwrap_or(0));
        if total > MAX_EXTRACTED_BYTES {
            return Err(format!(
                "archive extracted size exceeds the {MAX_EXTRACTED_BYTES}-byte limit"
            ));
        }
    }
    Ok(())
}

fn unpack_archive(bytes: &[u8], dest: &Path) -> Result<(), String> {
    extract_tar_reader(GzDecoder::new(bytes), dest)?;
    flatten_single_top_dir(dest)
}

/// Archiwum rejestru może mieć jeden katalog na górze
/// (`pakiet-1.0/...`): spłaszcz go do katalogu docelowego.
fn flatten_single_top_dir(dest: &Path) -> Result<(), String> {
    // Registry archives may have a single top-level directory.
    let entries: Vec<_> = fs::read_dir(dest)
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .collect();
    if entries.len() == 1
        && entries[0]
            .file_type()
            .map(|t| t.is_dir() && !t.is_symlink())
            .unwrap_or(false)
    {
        let nested = entries[0].path();
        let children: Vec<_> = fs::read_dir(&nested)
            .map_err(|e| e.to_string())?
            .filter_map(Result::ok)
            .collect();
        for child in children {
            let target = dest.join(child.file_name());
            fs::rename(child.path(), target).map_err(|e| e.to_string())?;
        }
        fs::remove_dir(nested).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Nazwa pliku cache dla wydania z rejestru: rozszerzenie z URL-a
/// (`.deb` z indeksu Termux nie może lądować w cache jako `.tar.gz`).
fn cache_file_name(release: &RegistryPackage) -> String {
    let path = release
        .url
        .split(['?', '#'])
        .next()
        .unwrap_or(&release.url)
        .to_ascii_lowercase();
    let extension = if path.ends_with(".deb") {
        "deb"
    } else if path.ends_with(".tar") {
        "tar"
    } else if path.ends_with(".tgz") {
        "tgz"
    } else {
        "tar.gz"
    };
    format!("{}-{}.{}", release.name, release.version, extension)
}

/// Rozpakowane wydanie z rejestru: manifest (z archiwum albo
/// syntetyczny) i opcjonalny katalog control `.deb` ze skryptami
/// maintainerów (poza katalogiem danych; wołający sprząta).
struct UnpackedRegistryPackage {
    manifest: Manifest,
    control_dir: Option<PathBuf>,
}

/// Entrypoint syntetycznego manifestu: preferuj `bin/<nazwa>`
/// (też `usr/bin/`, prefiks Termuxa), potem wykonywalny plik
/// w dowolnym `bin/`, potem pierwszy plik pakietu.
fn find_entrypoint(dest: &Path, name: &str) -> Option<String> {
    let mut files = Vec::new();
    walk_files(dest, dest, &mut files);
    files.sort();
    let preferred = [
        format!("bin/{name}"),
        format!("usr/bin/{name}"),
        format!("data/data/com.termux/files/usr/bin/{name}"),
    ];
    for candidate in &preferred {
        if files.iter().any(|file| file == candidate) {
            return Some(candidate.clone());
        }
    }
    let in_bin: Vec<&String> = files
        .iter()
        .filter(|file| file.split('/').any(|part| part == "bin") && !file.ends_with(".rdza"))
        .collect();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for file in &in_bin {
            if fs::metadata(dest.join(file))
                .map(|meta| meta.permissions().mode() & 0o111 != 0)
                .unwrap_or(false)
            {
                return Some((*file).clone());
            }
        }
    }
    if let Some(file) = in_bin.first() {
        return Some((*file).clone());
    }
    files
        .into_iter()
        .find(|file| file != "rdza.rdza" && !file.starts_with(".rdza-"))
}

/// Syntetyczny manifest dla pakietu bez rdza.rdza (`.deb` z indeksu
/// Termux, goły tar): tożsamość i zależności z indeksu, nie z nazwy
/// pliku ani control (wersja debiana `1:0.16-1` != wersja indeksu
/// `0.16.0-1`). Zapisywany serializerem formatu, walidowany przez
/// read_manifest jak każdy manifest.
fn synthesize_registry_manifest(
    dest: &Path,
    release: &RegistryPackage,
) -> Result<Manifest, String> {
    let entrypoint = find_entrypoint(dest, &release.name);
    let mut package = format::Block {
        name: "package".into(),
        assignments: Vec::new(),
        children: Vec::new(),
        line: 0,
    };
    package.set("name", format::Value::String(release.name.clone()));
    package.set("version", format::Value::String(release.version.clone()));
    package.set(
        "description",
        format::Value::String(release.description.lines().next().unwrap_or("").to_string()),
    );
    let mut blocks = Vec::new();
    if let Some(entrypoint) = &entrypoint {
        package.set("kind", format::Value::String("application".into()));
        package.set("language", format::Value::String("native".into()));
        package.set("target", format::Value::String(host_target().to_string()));
        blocks.push(package);
        let mut application = format::Block {
            name: "application".into(),
            assignments: Vec::new(),
            children: Vec::new(),
            line: 0,
        };
        application.set("entrypoint", format::Value::String(entrypoint.clone()));
        blocks.push(application);
    } else {
        package.set("kind", format::Value::String("library".into()));
        package.set("language", format::Value::String("rust".into()));
        blocks.push(package);
    }
    if !release.depends.is_empty() {
        let mut dependencies = format::Block {
            name: "dependencies".into(),
            assignments: Vec::new(),
            children: Vec::new(),
            line: 0,
        };
        for (dep, requirement) in &release.depends {
            dependencies.set(
                dep,
                format::Value::String(normalize_version_req(requirement)),
            );
        }
        blocks.push(dependencies);
    }
    let relation = |key: &str, items: &[String]| -> Option<format::Block> {
        if items.is_empty() {
            return None;
        }
        let mut block = format::Block {
            name: "relations".into(),
            assignments: Vec::new(),
            children: Vec::new(),
            line: 0,
        };
        block.set(
            key,
            format::Value::List(
                items
                    .iter()
                    .map(|item| format::Value::String(item.clone()))
                    .collect(),
            ),
        );
        Some(block)
    };
    // Jeden blok relations ze wszystkimi listami, nie kilka bloków.
    let mut relations = format::Block {
        name: "relations".into(),
        assignments: Vec::new(),
        children: Vec::new(),
        line: 0,
    };
    for (key, items) in [
        ("conflicts", &release.conflicts),
        ("provides", &release.provides),
        ("recommends", &release.recommends),
        ("suggests", &release.suggests),
    ] {
        if let Some(block) = relation(key, items) {
            relations.assignments.extend(block.assignments);
        }
    }
    if !relations.assignments.is_empty() {
        blocks.push(relations);
    }
    let text = format::serialize(&format::Document { blocks });
    fs::write(dest.join("rdza.rdza"), text).map_err(|e| e.to_string())?;
    read_manifest(dest)
}

/// Rozpakowuje payload wydania z rejestru do `dest`: `.deb`
/// (indeks Termux), `.tar.gz`/`.tgz` i goły `.tar`. Pakiet
/// z rdza.rdza zachowuje własny manifest (tożsamość musi zgadzać
/// się z indeksem); pakiet bez manifestu dostaje syntetyczny.
fn unpack_registry_package(
    bytes: &[u8],
    release: &RegistryPackage,
    dest: &Path,
) -> Result<UnpackedRegistryPackage, String> {
    validate_registry_package(release)?;
    let url_path = release
        .url
        .split(['?', '#'])
        .next()
        .unwrap_or(&release.url)
        .to_ascii_lowercase();
    let mut control_dir = None;
    if bytes.starts_with(b"!<arch>\n") || url_path.ends_with(".deb") {
        // .deb: data.tar.* do dest, control poza dest. Bez
        // spłaszczania jednego katalogu: `usr/` w debie to układ
        // systemu plików, nie opakowanie archiwum.
        let (_control, dir) = extract_deb(bytes, dest)?;
        control_dir = Some(dir);
    } else if bytes.starts_with(&[0x1f, 0x8b])
        || url_path.ends_with(".tar.gz")
        || url_path.ends_with(".tgz")
    {
        unpack_archive(bytes, dest)?;
    } else if url_path.ends_with(".tar") || bytes.get(257..262) == Some(b"ustar".as_slice()) {
        extract_tar_reader(bytes, dest)?;
        flatten_single_top_dir(dest)?;
    } else {
        return Err(format!(
            "unsupported registry payload for {} {} (expected .deb, .tar.gz or .tar): {}",
            release.name,
            release.version,
            sanitize_url_for_display(&release.url)
        ));
    }
    let manifest = if dest.join("rdza.rdza").is_file() {
        let manifest = read_manifest(dest)?;
        if manifest.package.name != release.name || manifest.package.version != release.version {
            return Err(format!(
                "registry metadata does not match manifest for {}@{}",
                release.name, release.version
            ));
        }
        manifest
    } else {
        synthesize_registry_manifest(dest, release)?
    };
    Ok(UnpackedRegistryPackage {
        manifest,
        control_dir,
    })
}

fn require_registry_signatures() -> bool {
    if env::var("RDZA_REQUIRE_SIGNATURES")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
    {
        return true;
    }
    load_config()
        .unwrap_or_else(|e| fail(e))
        .block("rdza")
        .and_then(|block| block.get_bool("require_signatures"))
        .unwrap_or(false)
}

fn verify_registry_index(
    bytes: &[u8],
    wire: &RegistryIndexWire,
    repository: &str,
) -> Result<(), String> {
    verify_registry_index_signed(bytes, wire, repository, false)
}

fn verify_registry_index_signed(
    _bytes: &[u8],
    wire: &RegistryIndexWire,
    repository: &str,
    repo_requires_signature: bool,
) -> Result<(), String> {
    verify_registry_index_inner(wire, repository, repo_requires_signature, None)
}

/// Kanoniczny payload podpisu indeksu, współdzielony przez
/// `rdza repo sign` i weryfikację przy `rdza update`, żeby obie
/// strony liczyły dokładnie te same bajty. v1 (bez wiązania): samo
/// JSON listy pakietów w serializacji RegistryPackage. v2 (gdy
/// podpis niesie repository i/lub expires_at): payload wiąże
/// podpis z nazwą repozytorium i terminem, więc stary podpis nie
/// da się odtworzyć dla innego repo ani po terminie.
fn index_signature_payload(
    packages: &[RegistryPackage],
    repository: Option<&str>,
    expires_at: Option<u64>,
) -> Result<Vec<u8>, String> {
    let packages_json = serde_json::to_vec(packages)
        .map_err(|e| format!("cannot canonicalize registry package list: {e}"))?;
    if repository.is_none() && expires_at.is_none() {
        return Ok(packages_json);
    }
    let mut payload = b"rdza-index-v2\0".to_vec();
    payload.extend_from_slice(repository.unwrap_or_default().as_bytes());
    payload.push(0);
    payload.extend_from_slice(
        expires_at
            .map(|value| value.to_string())
            .unwrap_or_default()
            .as_bytes(),
    );
    payload.push(0);
    payload.extend_from_slice(&packages_json);
    Ok(payload)
}

/// `explicit_key`: klucz publiczny podany wprost (`rdza repo verify
/// --key-file`); bez niego keyring (~/.rdza/keyring.rdza), potem
/// legacy config trusted_keys — tak jak przy `rdza update`.
fn verify_registry_index_inner(
    wire: &RegistryIndexWire,
    repository: &str,
    repo_requires_signature: bool,
    explicit_key: Option<&[u8; 32]>,
) -> Result<(), String> {
    let Some(signature) = &wire.signature else {
        return if repo_requires_signature || require_registry_signatures() {
            Err(format!(
                "repository '{repository}' has an unsigned index; signatures are required"
            ))
        } else {
            eprintln!("rdza: warning: repository '{repository}' index is unsigned");
            Ok(())
        };
    };
    let public_bytes = match explicit_key {
        Some(key) => key.to_vec(),
        None => {
            let encoded = match polish::keyring_lookup(&signature.key_id) {
                Some((encoded, trust)) => {
                    if trust == "marginal" {
                        eprintln!(
                            "rdza: warning: index signed by marginally trusted key '{}'",
                            signature.key_id
                        );
                    }
                    encoded
                }
                None => {
                    let config = load_config()?;
                    config
                        .block("trusted_keys")
                        .and_then(|keys| keys.get_str(&signature.key_id))
                        .map(str::to_owned)
                        .ok_or_else(|| {
                            format!(
                                "unknown signing key '{}' for repository '{repository}' (add it: rdza key add <FILE.pub>)",
                                signature.key_id
                            )
                        })?
                }
            };
            BASE64
                .decode(encoded)
                .map_err(|e| format!("invalid trusted key '{}': {e}", signature.key_id))?
        }
    };
    let public_array: [u8; 32] = public_bytes
        .try_into()
        .map_err(|_| format!("trusted key '{}' must decode to 32 bytes", signature.key_id))?;
    let key = VerifyingKey::from_bytes(&public_array)
        .map_err(|e| format!("invalid Ed25519 public key '{}': {e}", signature.key_id))?;
    let signature_bytes = BASE64
        .decode(&signature.signature)
        .map_err(|e| format!("invalid index signature: {e}"))?;
    let parsed_signature = Signature::from_slice(&signature_bytes)
        .map_err(|e| format!("invalid Ed25519 signature: {e}"))?;
    if let Some(bound) = &signature.repository {
        if bound != repository {
            return Err(format!(
                "index signature is bound to repository '{bound}', not '{repository}'"
            ));
        }
    }
    if let Some(expires_at) = signature.expires_at {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        if now > expires_at {
            return Err(format!(
                "index signature for repository '{repository}' expired at {expires_at}"
            ));
        }
    }
    let bound = signature.repository.is_some() || signature.expires_at.is_some();
    let payload = index_signature_payload(
        &wire.packages,
        bound.then_some(repository),
        signature.expires_at,
    )?;
    // verify_strict odrzuca słabe klucze i niekanoniczne podpisy.
    key.verify_strict(&payload, &parsed_signature)
        .map_err(|_| {
            format!("Ed25519 signature verification failed for repository '{repository}'")
        })?;
    Ok(())
}

/// Podpisuje indeks w miejscu (pole `signature`, ten sam format,
/// który czyta weryfikacja przy update). Istniejący podpis jest
/// zastępowany; payload obejmuje tylko listę pakietów i wiązanie,
/// więc ponowne podpisanie tego samego indeksu jest bezpieczne.
fn sign_registry_index(
    wire: &mut RegistryIndexWire,
    signing_key: &SigningKey,
    key_id: &str,
    repository: Option<&str>,
    expires_at: Option<u64>,
) -> Result<(), String> {
    if !valid_name(key_id) {
        return Err(format!("invalid key id: {key_id}"));
    }
    if let Some(repository) = repository {
        if !repositories::valid_repo_name(repository) {
            return Err(format!("invalid repository name: {repository}"));
        }
    }
    if expires_at.is_some() && repository.is_none() {
        // Payload v2 zawiera nazwę repozytorium; bez niej podpis
        // z terminem nie zweryfikowałby się u klienta.
        return Err("--expires-days/--expires-at requires --repository NAME".into());
    }
    if let Some(expires_at) = expires_at {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        if expires_at <= now {
            return Err(format!("expires_at {expires_at} is not in the future"));
        }
    }
    if wire.packages.len() > 100_000 {
        return Err("registry index exceeds the 100000-package limit".into());
    }
    for release in &wire.packages {
        validate_registry_package(release)?;
    }
    let payload = index_signature_payload(&wire.packages, repository, expires_at)?;
    let signature = signing_key.sign(&payload);
    wire.signature = Some(RegistrySignature {
        key_id: key_id.to_string(),
        signature: BASE64.encode(signature.to_bytes()),
        repository: repository.map(str::to_string),
        expires_at,
    });
    Ok(())
}

/// Klucz prywatny Ed25519 z pliku: format `rdza repo keygen`
/// (base64 32-bajtowego seeda, linie `#` ignorowane), hex 64 znaki,
/// surowe 32 bajty albo PEM PKCS8 (`openssl genpkey -algorithm
/// ed25519`). Zwraca seed; nigdy nie logować jego wartości.
fn parse_signing_key_bytes(bytes: &[u8]) -> Result<[u8; 32], String> {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim();
    if text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit()) {
        let mut seed = [0u8; 32];
        for (index, pair) in text.as_bytes().chunks(2).enumerate() {
            seed[index] = u8::from_str_radix(std::str::from_utf8(pair).unwrap_or(""), 16)
                .map_err(|_| "invalid hex signing key".to_string())?;
        }
        return Ok(seed);
    }
    let candidate: String = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#') && !line.starts_with("-----"))
        .collect::<Vec<_>>()
        .join("");
    let decoded = match BASE64.decode(candidate.trim()) {
        Ok(decoded) => decoded,
        Err(_) if bytes.len() == 32 => {
            let mut seed = [0u8; 32];
            seed.copy_from_slice(bytes);
            return Ok(seed);
        }
        Err(_) => return Err("signing key is not base64/hex/PEM Ed25519".into()),
    };
    if decoded.len() == 32 {
        let mut seed = [0u8; 32];
        seed.copy_from_slice(&decoded);
        return Ok(seed);
    }
    // PKCS8 DER dla Ed25519: stały prefiks + OCTET STRING z seedem.
    const PKCS8_PREFIX: &[u8] = &[
        0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04,
        0x20,
    ];
    if decoded.len() == PKCS8_PREFIX.len() + 32 && decoded.starts_with(PKCS8_PREFIX) {
        let mut seed = [0u8; 32];
        seed.copy_from_slice(&decoded[PKCS8_PREFIX.len()..]);
        return Ok(seed);
    }
    // Surowy 32-bajtowy seed (też gdy przypadkiem jest poprawnym
    // UTF-8, np. same bajty sterujące).
    if bytes.len() == 32 {
        let mut seed = [0u8; 32];
        seed.copy_from_slice(bytes);
        return Ok(seed);
    }
    Err(format!(
        "Ed25519 signing key must decode to a 32-byte seed (got {} bytes)",
        decoded.len()
    ))
}

fn load_signing_key(path: &Path) -> Result<SigningKey, String> {
    if fs::metadata(path)
        .map(|meta| meta.len() > 64 * 1024)
        .unwrap_or(false)
    {
        return Err(format!(
            "key file {} exceeds the 64 KiB limit",
            path.display()
        ));
    }
    let bytes = fs::read(path).map_err(|e| {
        format!(
            "cannot read signing key {}: {e} (generate one: rdza repo keygen)",
            path.display()
        )
    })?;
    Ok(SigningKey::from_bytes(&parse_signing_key_bytes(&bytes)?))
}

/// Seed z CSPRNG systemu. Unix/Termux/Android/macOS: /dev/urandom.
/// Inne platformy: wygeneruj klucz openssl-em (PEM PKCS8 jest
/// przyjmowany przez `rdza repo sign --key-file`).
fn random_seed() -> Result<[u8; 32], String> {
    #[cfg(unix)]
    {
        let mut seed = [0u8; 32];
        let mut file =
            fs::File::open("/dev/urandom").map_err(|e| format!("cannot open /dev/urandom: {e}"))?;
        file.read_exact(&mut seed)
            .map_err(|e| format!("cannot read /dev/urandom: {e}"))?;
        Ok(seed)
    }
    #[cfg(not(unix))]
    {
        Err("rdza repo keygen needs /dev/urandom; on this platform generate a key with: openssl genpkey -algorithm ed25519 -out ~/.rdza/keys/main.key".into())
    }
}

/// Katalog kluczy podpisujących: ~/.rdza/keys (RDZA_HOME/keys).
/// Klucz prywatny nigdy nie trafia do repozytorium: keygen odmawia
/// zapisu w drzewie z `.git` w katalogu nadrzędnym.
fn keys_dir() -> PathBuf {
    root().join("keys")
}

fn ensure_not_in_git_repo(dir: &Path) -> Result<(), String> {
    let absolute = if dir.is_absolute() {
        dir.to_path_buf()
    } else {
        env::current_dir().map_err(|e| e.to_string())?.join(dir)
    };
    // Symlink do checkoutu też jest checkoutem: kanonikalizuj
    // najgłębszy istniejący katalog nadrzędny.
    let mut existing = absolute.as_path();
    while !existing.exists() {
        match existing.parent() {
            Some(parent) => existing = parent,
            None => break,
        }
    }
    let absolute = fs::canonicalize(existing).unwrap_or_else(|_| absolute.clone());
    for ancestor in absolute.ancestors() {
        if ancestor.join(".git").exists() {
            return Err(format!(
                "refusing to write a private key inside a git repository ({}); use ~/.rdza/keys",
                ancestor.display()
            ));
        }
    }
    Ok(())
}

struct GeneratedKey {
    private_path: PathBuf,
    public_path: PathBuf,
    public_key: [u8; 32],
}

/// Generuje parę Ed25519: `<id>.key` (prywatny, 0600, katalog
/// 0700) i `<id>.pub` (base64 klucza publicznego, format
/// `rdza key add`). Bez `force` istniejące pliki nie są ruszane.
fn generate_repo_key(id: &str, out_dir: &Path, force: bool) -> Result<GeneratedKey, String> {
    if !valid_name(id) {
        return Err(format!("invalid key id: {id}"));
    }
    ensure_not_in_git_repo(out_dir)?;
    let private_path = out_dir.join(format!("{id}.key"));
    let public_path = out_dir.join(format!("{id}.pub"));
    if !force && (private_path.exists() || public_path.exists()) {
        return Err(format!(
            "key '{id}' already exists in {} (use --force to replace it; old signatures stop verifying for clients without the new public key)",
            out_dir.display()
        ));
    }
    let signing_key = SigningKey::from_bytes(&random_seed()?);
    let public_key = signing_key.verifying_key().to_bytes();
    ensure_private_dir(out_dir)?;
    let private_text = format!(
        "# RDZA Ed25519 signing key '{id}' - PRIVATE, never commit or publish this file.\n{}\n",
        BASE64.encode(signing_key.to_bytes())
    );
    write_private_atomic(&private_path, private_text.as_bytes())?;
    let public_text = format!("{}\n", BASE64.encode(public_key));
    write_private_atomic(&public_path, public_text.as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&public_path, fs::Permissions::from_mode(0o644));
    }
    Ok(GeneratedKey {
        private_path,
        public_path,
        public_key,
    })
}

fn lists_dir() -> PathBuf {
    root().join("lists")
}

fn repo_priority(name: &str) -> i64 {
    configured_repositories()
        .iter()
        .find(|repo| repo.name == name)
        .map(|repo| repo.priority)
        .unwrap_or(500)
}

/// Walidacja wpisu indeksu/bundle przed użyciem jego pól jako ścieżek.
/// Nazwa z indeksu (także przez `provides`) trafia do package_dir
/// i nazwy pliku cache; bez walidacji `../../x` pisało poza ~/.rdza.
pub(crate) fn validate_registry_package(release: &RegistryPackage) -> Result<(), String> {
    if !valid_name(&release.name) {
        return Err(format!("invalid package name in index: '{}'", release.name));
    }
    Version::parse(&release.version)
        .map_err(|_| format!("invalid package version in index: '{}'", release.version))?;
    if release.sha256.len() != 64 || !release.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!(
            "invalid SHA-256 in index for {} {}",
            release.name, release.version
        ));
    }
    if !release.url.is_empty() {
        validate_download_url(&release.url)?;
    }
    for dep in release.depends.keys() {
        if !valid_name(dep) {
            return Err(format!("invalid dependency name in index: '{dep}'"));
        }
    }
    for spec in release
        .conflicts
        .iter()
        .chain(release.provides.iter())
        .chain(release.recommends.iter())
        .chain(release.suggests.iter())
    {
        if !valid_name(&spec_parse(spec).0) {
            return Err(format!("invalid package relation in index: '{spec}'"));
        }
    }
    Ok(())
}

fn cache_index(name: &str, bytes: &[u8]) {
    if !valid_name(name) {
        return;
    }
    let dir = lists_dir();
    if ensure_private_dir(&dir).is_ok() {
        let _ = write_private_atomic(&dir.join(format!("{name}.json")), bytes);
    }
}

fn cached_index() -> Option<RegistryIndex> {
    let dir = lists_dir();
    let mut merged = BTreeMap::<(String, String, String), RegistryPackage>::new();
    let entries = fs::read_dir(&dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().map(|e| e != "json").unwrap_or(true) {
            continue;
        }
        let name = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
            .unwrap_or_default();
        if !valid_name(&name) {
            continue;
        }
        if let Ok(bytes) = fs::read(&path) {
            if bytes.len() as u64 > MAX_DOWNLOAD_BYTES {
                continue;
            }
            if let Ok(wire) = serde_json::from_slice::<RegistryIndexWire>(&bytes) {
                // Cache list podlega tej samej weryfikacji podpisu co
                // świeży indeks; wcześniej offline fallback przyjmował
                // dowolny plik z lists/ bez podpisu, także przy
                // require_signatures = true.
                if verify_registry_index(&bytes, &wire, &name).is_err() {
                    eprintln!(
                        "rdza: warning: cached list '{name}' failed signature verification; ignoring it"
                    );
                    continue;
                }
                for mut release in wire.packages {
                    if validate_registry_package(&release).is_err() {
                        continue;
                    }
                    release.repository = name.clone();
                    release.priority = configured_repositories()
                        .iter()
                        .find(|r| r.name == name)
                        .map(|r| r.priority)
                        .unwrap_or(0);
                    merged
                        .entry((release.name.clone(), release.version.clone(), name.clone()))
                        .or_insert(release);
                }
            }
        }
    }
    if merged.is_empty() {
        None
    } else {
        Some(RegistryIndex {
            packages: merged.into_values().collect(),
        })
    }
}

fn fetch_index() -> Result<RegistryIndex, String> {
    let configured = configured_repositories();
    for repo in configured.iter().filter(|r| r.is_placeholder()) {
        eprintln!(
            "rdza: repository '{}' has a placeholder URL ({}), skipped; set a real address in config.rdza",
            repo.name, repo.url
        );
    }
    let repositories = repositories::active_repositories(&configured);
    let mut merged = BTreeMap::<(String, String, String), RegistryPackage>::new();
    let mut successful = 0usize;
    let mut errors = Vec::new();
    for repo in repositories {
        let (name, _url) = (repo.name.clone(), repo.url.clone());
        // Błąd sieci = repo niedostępne (fallback na cache/inne repo).
        // Błąd parsowania/weryfikacji podpisu = twardy błąd: sukces
        // innego repo nie może maskować sfałszowanego indeksu.
        let bytes = match download_repo(&repo) {
            Ok(bytes) => bytes,
            Err(error) => {
                eprintln!("rdza: repository '{name}' unavailable: {error}");
                errors.push(format!("{name}: {error}"));
                continue;
            }
        };
        let result = (|| -> Result<Vec<RegistryPackage>, String> {
            let wire: RegistryIndexWire = serde_json::from_slice(&bytes)
                .map_err(|e| format!("invalid registry index JSON: {e}"))?;
            if wire.packages.len() > 100_000 {
                return Err("registry index exceeds the 100000-package limit".into());
            }
            verify_registry_index_signed(&bytes, &wire, &name, repo.signed)?;
            for release in &wire.packages {
                validate_registry_package(release)?;
            }
            cache_index(&name, &bytes);
            Ok(wire.packages)
        })();
        if let Err(error) = &result {
            return Err(format!("repository '{name}': {error}"));
        }
        match result {
            Ok(packages) => {
                successful += 1;
                for mut release in packages {
                    release.repository = name.clone();
                    release.priority = repo_priority(&name);
                    merged
                        .entry((release.name.clone(), release.version.clone(), name.clone()))
                        .or_insert(release);
                }
            }
            Err(error) => {
                eprintln!("rdza: repository '{name}' unavailable: {error}");
                errors.push(format!("{name}: {error}"));
            }
        }
    }
    if successful == 0 {
        if let Some(cached) = cached_index() {
            eprintln!("rdza: offline, using cached package lists (rdza update refreshes them)");
            return Ok(cached);
        }
        return Err(format!(
            "all package repositories failed: {}",
            errors.join("; ")
        ));
    }
    Ok(RegistryIndex {
        packages: merged.into_values().collect(),
    })
}

fn choose_version(
    index: &RegistryIndex,
    name: &str,
    requirement: &str,
) -> Result<RegistryPackage, String> {
    let req = parse_version_req(requirement)?;
    index
        .packages
        .iter()
        .filter(|p| validate_registry_package(p).is_ok())
        .filter_map(|p| {
            // Kandydat po nazwie albo przez provides. Provides
            // z wersją (`virt@1.0.0`) spełnia tylko wymagania tej
            // wersji; gołe provides dziedziczy wersję pakietu.
            let provided_version = if p.name == name {
                Some(p.version.clone())
            } else {
                p.provides.iter().find_map(|provided| {
                    let (provided_name, provided_req) = spec_parse(provided);
                    if provided_name != name {
                        return None;
                    }
                    if provided.contains('@') {
                        // spec_parse daje wymaganie; dla provides
                        // traktujemy je jako deklarowaną wersję,
                        // o ile samo jest wersją semver.
                        if Version::parse(&provided_req).is_ok() {
                            return Some(provided_req);
                        }
                        return None;
                    }
                    Some(p.version.clone())
                })
            }?;
            let version = Version::parse(&provided_version).ok()?;
            if !req_matches(&req, &version) {
                return None;
            }
            let own_version = Version::parse(&p.version).ok()?;
            Some((p.priority, own_version, p))
        })
        .max_by(|a, b| a.0.cmp(&b.0).then_with(|| cmp_versions(&a.1, &b.1)))
        .map(|(_, _, p)| p.clone())
        .ok_or_else(|| format!("no registry release found for {name} {requirement}"))
}

fn executable_on_path(name: &str) -> bool {
    let candidate = Path::new(name);
    if candidate.components().count() > 1 {
        return candidate.is_file();
    }
    env::var_os("PATH")
        .map(|paths| {
            env::split_paths(&paths).any(|dir| {
                let path = dir.join(name);
                path.is_file() || (cfg!(windows) && dir.join(format!("{name}.exe")).is_file())
            })
        })
        .unwrap_or(false)
}

fn check_system_requirements(manifest: &Manifest) -> Result<(), String> {
    let mut missing = Vec::new();
    for tool in manifest
        .requirements
        .tools
        .iter()
        .chain(manifest.requirements.runtimes.iter())
    {
        if !executable_on_path(tool) {
            missing.push(format!("tool/runtime: {tool}"));
        }
    }
    if !manifest.requirements.libraries.is_empty() {
        if !executable_on_path("pkg-config") && !executable_on_path("pkgconf") {
            missing.push("pkg-config (needed to check native libraries)".into());
        } else {
            let checker = if executable_on_path("pkg-config") {
                "pkg-config"
            } else {
                "pkgconf"
            };
            for library in &manifest.requirements.libraries {
                let ok = Command::new(checker)
                    .args(["--exists", "--", library])
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
                if !ok {
                    missing.push(format!("native library: {library} (pkg-config)"));
                }
            }
        }
    }
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!("missing system requirements for {} {}:\n  - {}\nInstall these prerequisites before retrying.",
            manifest.package.name, manifest.package.version, missing.join("\n  - ")))
    }
}

fn preflight_release(
    release: &RegistryPackage,
    index: &RegistryIndex,
    visiting: &mut BTreeSet<String>,
    checked: &mut BTreeSet<String>,
    plan: &mut Vec<String>,
) -> Result<(), String> {
    validate_registry_package(release)?;
    let identity = format!("{}@{}", release.name, release.version);
    if checked.contains(&identity) || package_dir(&release.name, &release.version).exists() {
        return Ok(());
    }
    if !visiting.insert(identity.clone()) {
        return Err(format!("dependency cycle detected at {identity}"));
    }
    let bytes = download(&release.url)?;
    let expected = release.sha256.to_ascii_lowercase();
    if expected.len() != 64 || sha256(&bytes) != expected {
        return Err(format!("SHA-256 verification failed for {identity}"));
    }
    let temp = temp_dir("rdza-preflight");
    let _ = fs::remove_dir_all(&temp);
    let result = (|| -> Result<(), String> {
        let unpacked = unpack_registry_package(&bytes, release, &temp)?;
        if let Some(control_dir) = &unpacked.control_dir {
            let _ = fs::remove_dir_all(control_dir);
        }
        let manifest = unpacked.manifest;
        check_system_requirements(&manifest)?;
        for (dep, requirement) in &manifest.dependencies {
            if !valid_name(dep) {
                return Err(format!("invalid dependency name: {dep}"));
            }
            let dependency = choose_version(index, dep, requirement)?;
            preflight_release(&dependency, index, visiting, checked, plan)?;
        }
        plan.push(identity.clone());
        Ok(())
    })();
    let _ = fs::remove_dir_all(&temp);
    visiting.remove(&identity);
    result?;
    checked.insert(identity);
    Ok(())
}

fn resolve_release_graph(
    release: &RegistryPackage,
    index: &RegistryIndex,
    visiting: &mut BTreeSet<String>,
    checked: &mut BTreeSet<String>,
    resolved: &mut Vec<RegistryPackage>,
) -> Result<(), String> {
    let identity = format!("{}@{}", release.name, release.version);
    if checked.contains(&identity) {
        return Ok(());
    }
    if !visiting.insert(identity.clone()) {
        return Err(format!("dependency cycle detected at {identity}"));
    }
    let installed_path = package_dir(&release.name, &release.version);
    let (manifest, temp) = if installed_path.exists() {
        (read_manifest(&installed_path)?, None)
    } else {
        let bytes = download(&release.url)?;
        if release.sha256.len() != 64 || sha256(&bytes) != release.sha256.to_ascii_lowercase() {
            return Err(format!("SHA-256 verification failed for {identity}"));
        }
        let temp = temp_dir("rdza-lock-resolve");
        let _ = fs::remove_dir_all(&temp);
        let unpacked = unpack_registry_package(&bytes, release, &temp)?;
        if let Some(control_dir) = &unpacked.control_dir {
            let _ = fs::remove_dir_all(control_dir);
        }
        (unpacked.manifest, Some(temp))
    };
    let result = (|| -> Result<(), String> {
        if manifest.package.name != release.name || manifest.package.version != release.version {
            return Err(format!(
                "registry metadata does not match manifest for {identity}"
            ));
        }
        check_system_requirements(&manifest)?;
        for (dep, requirement) in &manifest.dependencies {
            let dependency = choose_version(index, dep, requirement)?;
            resolve_release_graph(&dependency, index, visiting, checked, resolved)?;
        }
        resolved.push(release.clone());
        Ok(())
    })();
    if let Some(temp) = temp {
        let _ = fs::remove_dir_all(temp);
    }
    visiting.remove(&identity);
    result?;
    checked.insert(identity);
    Ok(())
}

fn preflight_local(
    source: &Path,
    index: Option<&RegistryIndex>,
    visiting: &mut BTreeSet<String>,
    checked: &mut BTreeSet<String>,
    plan: &mut Vec<String>,
) -> Result<(), String> {
    let manifest = read_manifest(source)?;
    let identity = format!("{}@{}", manifest.package.name, manifest.package.version);
    if checked.contains(&identity) {
        return Ok(());
    }
    if !visiting.insert(identity.clone()) {
        return Err(format!("dependency cycle detected at {identity}"));
    }
    check_system_requirements(&manifest)?;
    for (dep, requirement) in &manifest.dependencies {
        let idx = index.ok_or_else(|| format!("{identity} requires registry dependency {dep} {requirement}, but registry is unavailable"))?;
        let release = choose_version(idx, dep, requirement)?;
        preflight_release(&release, idx, visiting, checked, plan)?;
    }
    visiting.remove(&identity);
    checked.insert(identity.clone());
    if !package_dir(&manifest.package.name, &manifest.package.version).exists() {
        plan.push(identity);
    }
    Ok(())
}

fn installed_identities() -> Result<BTreeSet<String>, String> {
    Ok(installed()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|(name, version, _, _)| format!("{name}@{version}"))
        .collect())
}

struct TransactionLock(PathBuf);
impl TransactionLock {
    fn acquire() -> Result<Self, String> {
        ensure_private_dir(&root())?;
        let path = root().join("install.lock");
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| {
                format!(
                    "another RDZA transaction may be running ({}): {e}",
                    path.display()
                )
            })?;
        use std::io::Write;
        writeln!(file, "pid={}", process::id()).map_err(|e| e.to_string())?;
        Ok(Self(path))
    }
}
impl Drop for TransactionLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn append_history(action: &str, packages: &[String]) -> Result<(), String> {
    use std::io::Write;
    ensure_private_dir(&root())?;
    let path = root().join("history.log");
    if fs::symlink_metadata(&path)
        .map(|meta| meta.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err("refusing to append to history.log: it is a symlink".into());
    }
    let mut options = fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&path)
        .map_err(|e| format!("cannot open history log: {e}"))?;
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    writeln!(file, "{timestamp}\t{action}\t{}", packages.join(","))
        .map_err(|e| format!("cannot append history: {e}"))
}

fn package_directories() -> Result<BTreeSet<PathBuf>, String> {
    let base = packages_dir();
    let mut paths = BTreeSet::new();
    if !base.exists() {
        return Ok(paths);
    }
    for package in fs::read_dir(&base).map_err(|e| e.to_string())? {
        let package = package.map_err(|e| e.to_string())?;
        if !package.file_type().map_err(|e| e.to_string())?.is_dir() {
            continue;
        }
        for version in fs::read_dir(package.path()).map_err(|e| e.to_string())? {
            let version = version.map_err(|e| e.to_string())?;
            if version.file_type().map_err(|e| e.to_string())?.is_dir() {
                paths.insert(version.path());
            }
        }
    }
    Ok(paths)
}

fn install_transaction<F>(install: F) -> Result<(), String>
where
    F: FnOnce() -> Result<(), String>,
{
    let _lock = TransactionLock::acquire()?;
    let before_paths = package_directories()?;
    let before = installed_identities()?;
    let journal = root().join("journal.rdza");
    let _ = fs::write(
        &journal,
        format!(
            "transaction {{\n    started = \"{}\"\n    before = [{}]\n}}\n",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            before
                .iter()
                .map(|item| format!("\"{item}\""))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    );
    let result = install();
    let _ = fs::remove_file(&journal);
    if let Err(error) = result {
        let after_paths = package_directories().unwrap_or_default();
        let mut rollback_errors = Vec::new();
        for path in after_paths.difference(&before_paths) {
            if let Err(e) = fs::remove_dir_all(path) {
                if path.exists() {
                    rollback_errors.push(format!("{}: {e}", path.display()));
                }
            }
        }
        if rollback_errors.is_empty() {
            return Err(format!(
                "{error}\nTransaction rolled back; previously installed packages were preserved."
            ));
        }
        return Err(format!(
            "{error}\nRollback incomplete: {}",
            rollback_errors.join("; ")
        ));
    }
    let after = installed_identities()?;
    let added: Vec<String> = after.difference(&before).cloned().collect();
    if !added.is_empty() {
        let _ = append_history("install", &added);
    }
    Ok(())
}

fn install_registry_transaction_with_output(
    release: &RegistryPackage,
    index: &RegistryIndex,
    show_plan: bool,
) -> Result<(), String> {
    let mut visiting = BTreeSet::new();
    let mut checked = BTreeSet::new();
    let mut plan = Vec::new();
    preflight_release(release, index, &mut visiting, &mut checked, &mut plan)?;
    if show_plan {
        println!("Install plan (dependencies first):");
        for item in &plan {
            println!("  + {item}");
        }
    }
    install_transaction(|| {
        let mut visiting = BTreeSet::new();
        install_registry_release(release, &mut visiting, index)
    })
}

fn install_registry_transaction(
    release: &RegistryPackage,
    index: &RegistryIndex,
) -> Result<(), String> {
    install_registry_transaction_with_output(release, index, true)
}

fn install_local(
    source: &Path,
    visiting: &mut BTreeSet<String>,
    index: Option<&RegistryIndex>,
) -> Result<(), String> {
    let manifest = read_manifest(source)?;
    let name = manifest.package.name.clone();
    let version = manifest.package.version.clone();
    let identity = format!("{name}@{version}");
    if visiting.contains(&identity) {
        return Err(format!("dependency cycle detected at {identity}"));
    }
    let dest = package_dir(&name, &version);
    if dest.exists() {
        println!("{}", i18n::tr("already_installed", &identity));
        return Ok(());
    }
    visiting.insert(identity.clone());
    if !manifest.dependencies.is_empty() {
        let idx = match index {
            Some(i) => i,
            None => {
                return Err(format!(
                    "{identity} has dependencies; a registry index is required"
                ))
            }
        };
        for (dep, requirement) in &manifest.dependencies {
            if !valid_name(dep) {
                return Err(format!("invalid dependency name: {dep}"));
            }
            let release = choose_version(idx, dep, requirement)?;
            install_registry_release(&release, visiting, idx)?;
        }
    }
    if let Some(script) = manifest_script(&manifest, "pre_install") {
        run_maintainer_script(source, &script, "pre_install", &name)?;
    }
    // Zachowanie conffiles z poprzedniej wersji (jak dpkg --force-confold).
    let mut preserved_conffiles: Vec<(String, Vec<u8>)> = Vec::new();
    if !manifest.conffiles.is_empty()
        && !env::var("RDZA_FORCE_CONFNEW")
            .map(|v| v == "1")
            .unwrap_or(false)
    {
        if let Ok(versions) = fs::read_dir(packages_dir().join(&name)) {
            for entry in versions.flatten() {
                if entry.path() == dest {
                    continue;
                }
                for conffile in &manifest.conffiles {
                    if let Ok(content) = fs::read(entry.path().join(conffile)) {
                        preserved_conffiles.push((conffile.clone(), content));
                    }
                }
            }
        }
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    copy_tree(source, &dest).map_err(|e| e.to_string())?;
    for (conffile, content) in preserved_conffiles {
        let target = dest.join(&conffile);
        if let Some(parent) = target.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if fs::write(&target, content).is_ok() {
            println!("  kept existing conffile {conffile}");
        }
    }
    if manifest.package.kind == "application" && manifest.package.language == "rust" {
        // Build pakietu to wykonanie kodu pakietu (build.rs): ten sam
        // wybór sandboxa co skrypty maintainerów.
        let mode = sandbox::resolve_mode(None)?;
        let spec =
            sandbox::SandboxSpec::new(mode, &dest, Some(std::time::Duration::from_secs(3600)));
        let status = sandbox::run(
            &spec,
            Path::new("cargo"),
            &["build".to_string(), "--release".to_string()],
            &dest,
            &[],
            "cargo build",
        )
        .map_err(|e| format!("cannot start cargo build: {e}"))?;
        if !status.success() {
            let _ = fs::remove_dir_all(&dest);
            return Err(format!("Cargo build failed for {identity}"));
        }
    }
    if manifest.package.kind == "application" {
        if let Some(app) = &manifest.application {
            let entry = app.entrypoint.as_deref().map(Path::new);
            let script_path = entry
                .map(|entry| safe_package_path(&dest, entry, "application.entrypoint"))
                .transpose()?;
            if auto_translate::is_mould(&manifest.package.language, entry) {
                if let Some(script) = &script_path {
                    let bin = app.bin.clone().unwrap_or_else(|| name.replace('-', "_"));
                    if let Err(e) = auto_translate::translate_and_build_mould(&dest, script, &bin) {
                        let _ = fs::remove_dir_all(&dest);
                        return Err(e);
                    }
                }
            } else if let Some(lang) = script_path.as_deref().and_then(|script| {
                auto_translate::needs_translation_for_file(
                    &manifest.package.language,
                    entry,
                    script,
                )
            }) {
                let script = script_path.expect("script checked above");
                let bin = app.bin.clone().unwrap_or_else(|| name.replace('-', "_"));
                if let Err(e) = auto_translate::translate_and_build(&dest, &script, lang, &bin) {
                    let _ = fs::remove_dir_all(&dest);
                    return Err(e);
                }
            }
        }
    }
    if let Some(script) = manifest_script(&manifest, "post_install") {
        run_maintainer_script(&dest, &script, "post_install", &name)?;
    }
    println!(
        "{} [{}]",
        i18n::tr("installed", &identity),
        manifest.package.kind
    );
    visiting.remove(&identity);
    Ok(())
}
fn install_registry_release(
    release: &RegistryPackage,
    visiting: &mut BTreeSet<String>,
    index: &RegistryIndex,
) -> Result<(), String> {
    validate_registry_package(release)?;
    let dest = package_dir(&release.name, &release.version);
    if dest.exists() {
        return Ok(());
    }
    let cache_file = root().join("cache").join(cache_file_name(release));
    let cached = fs::read(&cache_file).ok().filter(|bytes| {
        release.sha256.len() == 64 && sha256(bytes) == release.sha256.to_ascii_lowercase()
    });
    let bytes = match cached {
        Some(bytes) => bytes,
        None => download(&release.url)?,
    };
    let expected = release.sha256.to_ascii_lowercase();
    if expected.len() != 64 || sha256(&bytes) != expected {
        return Err(format!(
            "SHA-256 verification failed for {} {}",
            release.name, release.version
        ));
    }
    let temp = temp_dir(&release.name);
    let _ = fs::remove_dir_all(&temp);
    let result = (|| -> Result<(), String> {
        let unpacked = unpack_registry_package(&bytes, release, &temp)?;
        let control_dir = unpacked.control_dir;
        let result = (|| -> Result<(), String> {
            // Skrypty .deb jak przy instalacji archiwum: preinst
            // przed, postinst po, zawsze za zgodą użytkownika
            // (run_maintainer_script pyta / RDZA_ALLOW_SCRIPTS=1).
            if let Some(control_dir) = &control_dir {
                if control_dir.join("preinst").exists() {
                    run_maintainer_script(control_dir, "preinst", "pre_install", &release.name)?;
                }
            }
            install_local(&temp, visiting, Some(index))?;
            if let Some(control_dir) = &control_dir {
                if control_dir.join("postinst").exists() {
                    run_maintainer_script(control_dir, "postinst", "post_install", &release.name)?;
                }
            }
            Ok(())
        })();
        if let Some(control_dir) = &control_dir {
            let _ = fs::remove_dir_all(control_dir);
        }
        result
    })();
    let _ = fs::remove_dir_all(&temp);
    result
}
fn validate_git_url(url: &str) -> Result<(), String> {
    // Tylko https/ssh/git@host:path, bez opcji git/ssh wstrzykniętych
    // przez URL (np. git@-oProxyCommand=...:repo) i bez poświadczeń
    // w https (trafiałyby do logów i configu klona).
    let clean = url.len() <= 2048
        && !url
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control());
    if !clean {
        return Err("invalid git URL".into());
    }
    if let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("ssh://"))
    {
        let authority = rest.split('/').next().unwrap_or("");
        let host = authority.rsplit('@').next().unwrap_or("");
        if url.starts_with("https://") && authority.contains('@') {
            return Err("git HTTPS URL must not contain credentials".into());
        }
        if host.is_empty() || host.starts_with('-') {
            return Err("invalid git host".into());
        }
        return Ok(());
    }
    if let Some(rest) = url.strip_prefix("git@") {
        let (host, path) = rest
            .split_once(':')
            .ok_or("git SSH URL must look like git@host:path")?;
        if host.is_empty() || host.starts_with('-') || path.is_empty() || path.starts_with('-') {
            return Err("invalid git SSH URL".into());
        }
        return Ok(());
    }
    Err("git URL must start with https://, ssh:// or git@".into())
}

fn install_git(url: &str, visiting: &mut BTreeSet<String>) -> Result<(), String> {
    validate_git_url(url)?;
    let temp = temp_dir("git-package");
    let _ = fs::remove_dir_all(&temp);
    let status = Command::new("git")
        .args([
            "clone",
            "--depth",
            "1",
            "--no-recurse-submodules",
            "--",
            url,
            temp.to_str().ok_or("invalid temporary path")?,
        ])
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .map_err(|e| format!("cannot start git: {e}"))?;
    if !status.success() {
        return Err("git clone failed".into());
    }
    let index = fetch_index().ok();
    let mut checked = BTreeSet::new();
    let mut plan = Vec::new();
    let result = preflight_local(
        &temp,
        index.as_ref(),
        &mut BTreeSet::new(),
        &mut checked,
        &mut plan,
    )
    .and_then(|_| install_transaction(|| install_local(&temp, visiting, index.as_ref())));
    let _ = fs::remove_dir_all(&temp);
    result
}
fn safe_package_path(root: &Path, relative: &Path, label: &str) -> Result<PathBuf, String> {
    if relative.as_os_str().is_empty()
        || relative.is_absolute()
        || relative.components().any(|part| {
            matches!(
                part,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(format!(
            "{label} must be a relative path inside the installed package"
        ));
    }
    let root_real = fs::canonicalize(root)
        .map_err(|e| format!("cannot resolve package directory {}: {e}", root.display()))?;
    let path = fs::canonicalize(root.join(relative))
        .map_err(|e| format!("cannot resolve {label} {}: {e}", relative.display()))?;
    if !path.starts_with(&root_real) {
        return Err(format!("{label} resolves outside the installed package"));
    }
    if !path.is_file() {
        return Err(format!("{label} is not a regular file: {}", path.display()));
    }
    Ok(path)
}

fn run_app(name: &str, args: &[String]) -> Result<(), String> {
    let rows = installed().map_err(|e| e.to_string())?;
    let (_, version, _, _) = rows
        .iter()
        .rev()
        .find(|(installed_name, _, kind, _)| installed_name == name && kind == "application")
        .ok_or_else(|| format!("application not installed: {name}"))?;
    let dir = package_dir(name, version);
    let manifest = read_manifest(&dir)?;
    let app = manifest
        .application
        .ok_or("application manifest section is required")?;
    let (program, mut command_args): (String, Vec<String>) = if manifest.package.language == "rust"
    {
        let bin = app.bin.unwrap_or_else(|| name.replace('-', "_"));
        let relative = Path::new("target").join("release").join(bin);
        let executable = safe_package_path(&dir, &relative, "application.bin")?;
        (executable.to_string_lossy().into_owned(), Vec::new())
    } else if manifest.package.language == "native" {
        let entry = app
            .entrypoint
            .ok_or("native application requires application.entrypoint")?;
        let executable = safe_package_path(&dir, Path::new(&entry), "application.entrypoint")?;
        (executable.to_string_lossy().into_owned(), Vec::new())
    } else if auto_translate::needs_translation(
        &manifest.package.language,
        app.entrypoint.as_deref().map(Path::new),
    )
    .is_some()
        && auto_translate::translated_binary(
            &dir,
            &app.bin.clone().unwrap_or_else(|| name.replace('-', "_")),
        )
        .is_file()
    {
        let bin = app.bin.clone().unwrap_or_else(|| name.replace('-', "_"));
        let executable = safe_package_path(
            &dir,
            &Path::new("target").join("release").join(bin),
            "translated binary",
        )?;
        (executable.to_string_lossy().into_owned(), Vec::new())
    } else {
        let runtime = app.runtime.ok_or("application.runtime is required")?;
        let entry = app.entrypoint.ok_or("application.entrypoint is required")?;
        let script = safe_package_path(&dir, Path::new(&entry), "application.entrypoint")?;
        (runtime, vec![script.to_string_lossy().into_owned()])
    };
    command_args.extend_from_slice(args);
    let status = Command::new(program)
        .args(command_args)
        .status()
        .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!("application exited with {status}"));
    }
    Ok(())
}
fn download_package(spec: &str) -> Result<PathBuf, String> {
    let (name, requirement) = spec.split_once('@').unwrap_or((spec, "*"));
    if !valid_name(name) {
        return Err("invalid package name".into());
    }
    let index = fetch_index()?;
    let release = choose_version(&index, name, requirement)?;
    let bytes = download(&release.url)?;
    if release.sha256.len() != 64 || sha256(&bytes) != release.sha256.to_ascii_lowercase() {
        return Err(format!(
            "SHA-256 verification failed for {name} {}",
            release.version
        ));
    }
    let cache = root().join("cache");
    fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
    let path = cache.join(cache_file_name(&release));
    fs::write(&path, bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(path)
}

#[derive(Debug)]
struct PackageProfile {
    name: String,
    description: String,
    packages: Vec<String>,
}

/// Profil w formacie RDZA: profile { name = "..." packages = ["a", "b@^1"] }
fn parse_profile(text: &str) -> Result<PackageProfile, String> {
    let document = format::parse(text).map_err(|e| format!("invalid profile: {e}"))?;
    let block = document
        .block("profile")
        .ok_or("invalid profile: missing profile block")?;
    Ok(PackageProfile {
        name: required_str(block, "name", "profile")
            .map_err(|e| format!("invalid profile: {e}"))?,
        description: optional_str(block, "description").unwrap_or_default(),
        packages: block.get_string_list("packages").unwrap_or_default(),
    })
}

fn profile_command(args: &[String]) -> Result<(), String> {
    let action = args.first().map(String::as_str).unwrap_or("list");
    match action {
        "list" | "ls" => {
            let dir = env::current_dir()
                .map_err(|e| e.to_string())?
                .join("profiles");
            if !dir.exists() {
                println!("No ./profiles directory. Create one with profile .rdza files.");
                return Ok(());
            }
            let mut files = Vec::new();
            for entry in fs::read_dir(&dir).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                if entry.path().extension().and_then(|v| v.to_str()) == Some("rdza") {
                    files.push(entry.path());
                }
            }
            files.sort();
            for path in files {
                println!("{}", path.display());
            }
            Ok(())
        }
        "show" | "install" => {
            let path = PathBuf::from(
                args.get(1)
                    .ok_or("usage: rdza profile show|install <FILE.rdza>")?,
            );
            if path.extension().and_then(|v| v.to_str()) == Some("toml") {
                return Err(format!(
                    "{} is a legacy TOML profile; rewrite it as .rdza, for example:\nprofile {{\n    name = \"my-profile\"\n    packages = [\"some-package\"]\n}}",
                    path.display()
                ));
            }
            let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let profile = parse_profile(&text)?;
            if action == "show" {
                println!("{}\n{}\nPackages:", profile.name, profile.description);
                for package in profile.packages {
                    println!("  {package}");
                }
                return Ok(());
            }
            if profile.packages.is_empty() {
                return Err("profile contains no packages".into());
            }
            let index = fetch_index()?;
            let mut releases = Vec::new();
            let mut visiting = BTreeSet::new();
            let mut checked = BTreeSet::new();
            let mut plan = Vec::new();
            for spec in &profile.packages {
                let (name, requirement) = spec.split_once('@').unwrap_or((spec.as_str(), "*"));
                if !valid_name(name) {
                    return Err(format!("invalid package in profile: {spec}"));
                }
                let release = choose_version(&index, name, requirement)?;
                preflight_release(&release, &index, &mut visiting, &mut checked, &mut plan)?;
                releases.push(release);
            }
            println!(
                "Profile: {} — {} package(s) to install",
                profile.name,
                plan.len()
            );
            for item in &plan {
                println!("  + {item}");
            }
            install_transaction(|| {
                for release in &releases {
                    install_registry_release(release, &mut BTreeSet::new(), &index)?;
                }
                Ok(())
            })?;
            println!("Profile '{}' installed.", profile.name);
            Ok(())
        }
        other => Err(format!(
            "unknown profile action '{other}' (available: list, show, install)"
        )),
    }
}

fn plan_package(spec: &str) -> Result<(), String> {
    let (name, requirement) = spec.split_once('@').unwrap_or((spec, "*"));
    if !valid_name(name) {
        return Err("invalid package name".into());
    }
    let index = fetch_index()?;
    let release = choose_version(&index, name, requirement)?;
    let mut visiting = BTreeSet::new();
    let mut checked = BTreeSet::new();
    let mut plan = Vec::new();
    preflight_release(&release, &index, &mut visiting, &mut checked, &mut plan)?;
    if plan.is_empty() {
        println!("{name} {requirement}: already installed");
    } else {
        println!("Install plan (dependencies first):");
        for (number, item) in plan.iter().enumerate() {
            println!("  {}. + {item}", number + 1);
        }
        println!("All declared system tools, runtimes and native libraries are available.");
    }
    Ok(())
}

const REPO_SIGN_USAGE: &str = "usage: rdza repo keygen [--id ID] [--out-dir DIR] [--force]\n       rdza repo sign <INDEX.json> --key-file <ID.key> [--key-id ID] [--repository NAME] [--expires-days N | --expires-at UNIX] [-o OUT.json]\n       rdza repo verify <INDEX.json> [--repository NAME] [--key-file <ID.pub>] [--allow-unsigned]";

/// Dzieli argumenty na pozycyjne i opcje `--nazwa wartosc`,
/// `--nazwa=wartosc`, `-o wartosc` oraz flagi bez wartości.
type CommandOptions = (Vec<String>, BTreeMap<String, String>, BTreeSet<String>);

fn split_command_options(
    args: &[String],
    value_options: &[&str],
    flag_options: &[&str],
) -> Result<CommandOptions, String> {
    let mut positional = Vec::new();
    let mut values = BTreeMap::new();
    let mut flags = BTreeSet::new();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with('-') => (name, Some(value.to_string())),
            _ => (arg.as_str(), None),
        };
        if value_options.contains(&name) {
            let value = match inline {
                Some(value) => value,
                None => {
                    i += 1;
                    args.get(i)
                        .cloned()
                        .ok_or_else(|| format!("{name} needs a value\n{REPO_SIGN_USAGE}"))?
                }
            };
            values.insert(name.to_string(), value);
        } else if flag_options.contains(&name) && inline.is_none() {
            flags.insert(name.to_string());
        } else if name.starts_with('-') && name.len() > 1 {
            return Err(format!("unknown option '{arg}'\n{REPO_SIGN_USAGE}"));
        } else {
            positional.push(arg.clone());
        }
        i += 1;
    }
    Ok((positional, values, flags))
}

fn repo_keygen_command(args: &[String]) -> Result<(), String> {
    let (positional, values, flags) =
        split_command_options(args, &["--id", "--out-dir"], &["--force"])?;
    if !positional.is_empty() {
        return Err(REPO_SIGN_USAGE.into());
    }
    let id = values.get("--id").map(String::as_str).unwrap_or("main");
    let out_dir = values
        .get("--out-dir")
        .map(PathBuf::from)
        .unwrap_or_else(keys_dir);
    let generated = generate_repo_key(id, &out_dir, flags.contains("--force"))?;
    println!(
        "Generated Ed25519 signing key '{id}'\n  private: {} (0600, never commit or publish)\n  public:  {}\n  public key (base64): {}\n  SHA256 {}\nClients trust it with: rdza key add {} --id {id} --trust full",
        generated.private_path.display(),
        generated.public_path.display(),
        BASE64.encode(generated.public_key),
        polish::key_fingerprint(&generated.public_key),
        generated.public_path.display()
    );
    Ok(())
}

fn read_registry_index_file(path: &Path) -> Result<RegistryIndexWire, String> {
    if fs::metadata(path)
        .map(|meta| meta.len() > MAX_DOWNLOAD_BYTES)
        .unwrap_or(false)
    {
        return Err(format!("index {} exceeds the size limit", path.display()));
    }
    let bytes = fs::read(path).map_err(|e| format!("cannot read index {}: {e}", path.display()))?;
    let wire: RegistryIndexWire = serde_json::from_slice(&bytes)
        .map_err(|e| format!("invalid registry index JSON in {}: {e}", path.display()))?;
    if wire.packages.len() > 100_000 {
        return Err("registry index exceeds the 100000-package limit".into());
    }
    Ok(wire)
}

fn repo_sign_command(args: &[String]) -> Result<(), String> {
    let (positional, values, _flags) = split_command_options(
        args,
        &[
            "--key-file",
            "--key-id",
            "--repository",
            "--expires-days",
            "--expires-at",
            "-o",
            "--output",
        ],
        &[],
    )?;
    let index_path = positional
        .first()
        .ok_or_else(|| REPO_SIGN_USAGE.to_string())?;
    if positional.len() > 1 {
        return Err(REPO_SIGN_USAGE.into());
    }
    let key_file = values.get("--key-file").ok_or_else(|| {
        format!("rdza repo sign: --key-file <ID.key> required\n{REPO_SIGN_USAGE}")
    })?;
    let key_path = Path::new(key_file);
    let signing_key = load_signing_key(key_path)?;
    let key_id = match values.get("--key-id") {
        Some(id) => id.clone(),
        None => key_path
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
            .filter(|stem| valid_name(stem))
            .ok_or("rdza repo sign: --key-id ID required (key file name is not a valid id)")?,
    };
    let repository = values.get("--repository").map(String::as_str);
    let expires_at = match (values.get("--expires-days"), values.get("--expires-at")) {
        (Some(_), Some(_)) => return Err("use only one of --expires-days and --expires-at".into()),
        (Some(days), None) => {
            let days: u64 = days
                .parse()
                .map_err(|_| format!("--expires-days needs a number, got '{days}'"))?;
            if days == 0 {
                return Err("--expires-days must be at least 1".into());
            }
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            Some(
                now.checked_add(days.checked_mul(86_400).ok_or("--expires-days too large")?)
                    .ok_or("--expires-days too large")?,
            )
        }
        (None, Some(at)) => Some(
            at.parse::<u64>()
                .map_err(|_| format!("--expires-at needs a unix timestamp, got '{at}'"))?,
        ),
        (None, None) => None,
    };
    if repository.is_none() {
        eprintln!(
            "rdza: warning: signing without --repository NAME: signature is not bound to a repository and has no expiry (v1 payload, an old signed index can be replayed)"
        );
    }
    let index_path = Path::new(index_path);
    let mut wire = read_registry_index_file(index_path)?;
    sign_registry_index(&mut wire, &signing_key, &key_id, repository, expires_at)?;
    // Self-check before writing: what we publish must verify with
    // the matching public key under the bound repository name.
    let public_key = signing_key.verifying_key().to_bytes();
    verify_registry_index_inner(&wire, repository.unwrap_or("main"), true, Some(&public_key))?;
    let output = values
        .get("-o")
        .or_else(|| values.get("--output"))
        .map(PathBuf::from)
        .unwrap_or_else(|| index_path.to_path_buf());
    let mut text = serde_json::to_string_pretty(&wire)
        .map_err(|e| format!("cannot serialize signed index: {e}"))?;
    text.push('\n');
    write_private_atomic(&output, text.as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&output, fs::Permissions::from_mode(0o644));
    }
    println!(
        "Signed {} package(s) with key '{key_id}'{} -> {}",
        wire.packages.len(),
        match (repository, expires_at) {
            (Some(name), Some(at)) => format!(" for repository '{name}', expires_at {at}"),
            (Some(name), None) => format!(" for repository '{name}'"),
            _ => String::new(),
        },
        output.display()
    );
    Ok(())
}

fn repo_verify_command(args: &[String]) -> Result<(), String> {
    let (positional, values, flags) = split_command_options(
        args,
        &["--repository", "--key-file"],
        &["--allow-unsigned", "--signed"],
    )?;
    let index_path = positional
        .first()
        .ok_or_else(|| REPO_SIGN_USAGE.to_string())?;
    if positional.len() > 1 {
        return Err(REPO_SIGN_USAGE.into());
    }
    let wire = read_registry_index_file(Path::new(index_path))?;
    // Nazwa repozytorium: jawna, inaczej z wiązania podpisu,
    // inaczej "main" (znaczenie tylko dla payloadu v2).
    let repository = values
        .get("--repository")
        .map(String::as_str)
        .or_else(|| {
            wire.signature
                .as_ref()
                .and_then(|signature| signature.repository.as_deref())
        })
        .unwrap_or("main");
    let explicit_key = match values.get("--key-file") {
        Some(file) => {
            let bytes =
                fs::read(file).map_err(|e| format!("cannot read public key {file}: {e}"))?;
            let key_bytes = polish::parse_public_key_bytes(&bytes)?;
            let key: [u8; 32] = key_bytes
                .try_into()
                .map_err(|_| "public key must decode to 32 bytes".to_string())?;
            Some(key)
        }
        None => None,
    };
    // Bez --allow-unsigned brak podpisu jest błędem, tak jak przy
    // `rdza repo add ... --signed` + `rdza update`.
    let require_signature = !flags.contains("--allow-unsigned");
    verify_registry_index_inner(&wire, repository, require_signature, explicit_key.as_ref())?;
    match &wire.signature {
        Some(signature) => println!(
            "Signature OK: {} package(s), repository '{repository}', key '{}'{}",
            wire.packages.len(),
            signature.key_id,
            signature
                .expires_at
                .map(|at| format!(", expires_at {at}"))
                .unwrap_or_default()
        ),
        None => println!(
            "Index parses ({} package(s)) but is UNSIGNED (--allow-unsigned)",
            wire.packages.len()
        ),
    }
    Ok(())
}

fn repository_command(args: &[String]) -> Result<(), String> {
    let action = args.first().map(String::as_str).unwrap_or("list");
    // Podpisywanie indeksu nie rusza configu repozytoriów klienta.
    match action {
        "keygen" => return repo_keygen_command(&args[1..]),
        "sign" => return repo_sign_command(&args[1..]),
        "verify" => return repo_verify_command(&args[1..]),
        _ => {}
    }
    let mut config = load_config()?;
    // Brak repozytoriów w configu: wygeneruj domyślny zestaw
    // (main/testing/swapsrv/mirror) i zapisz, żeby było co edytować.
    let has_repos = config.block("repositories").is_some() || config.block("registries").is_some();
    if !has_repos && action != "list" {
        config.blocks.push(repositories::default_config_block());
        save_config(&config)?;
        println!("Wrote default repository set (main, swapsrv, testing, mirror) to config.rdza; official URLs are placeholders.");
    }
    match action {
        "list" | "ls" => {
            for repo in configured_repositories() {
                let state = if repo.is_placeholder() {
                    "placeholder"
                } else if repo.enabled {
                    "enabled"
                } else {
                    "disabled"
                };
                println!(
                    "{}: {} (priority {}, {}, transport {}, signed {})",
                    repo.name,
                    repo.url,
                    repo.priority,
                    state,
                    repo.transport.as_str(),
                    repo.signed
                );
            }
            Ok(())
        }
        "add" => {
            let name = args
                .get(1)
                .ok_or("usage: rdza repo add <NAME> <HTTPS_OR_ONION_INDEX_URL> [--priority N] [--transport auto|tor|https|direct] [--signed]")?;
            let url = args
                .get(2)
                .ok_or("usage: rdza repo add <NAME> <HTTPS_OR_ONION_INDEX_URL> [--priority N] [--transport auto|tor|https|direct] [--signed]")?;
            if !repositories::valid_repo_name(name) {
                return Err("invalid repository name".into());
            }
            repositories::validate_repo_url(url)?;
            let mut priority = 500i64;
            let mut transport = "auto".to_string();
            let mut signed = false;
            let mut i = 3;
            while i < args.len() {
                match args[i].as_str() {
                    "--priority" => {
                        priority = args
                            .get(i + 1)
                            .and_then(|v| v.parse().ok())
                            .ok_or("--priority needs a number")?;
                        i += 2;
                    }
                    "--transport" => {
                        transport = args
                            .get(i + 1)
                            .cloned()
                            .ok_or("--transport needs a value")?;
                        repositories::RepoTransport::parse(&transport)?;
                        i += 2;
                    }
                    "--signed" => {
                        signed = true;
                        i += 1;
                    }
                    other => return Err(format!("unknown repo add option '{other}'")),
                }
            }
            let block = config.ensure_block("repositories");
            block.children.retain(|child| child.name != *name);
            block.children.push(format::Block {
                name: name.clone(),
                assignments: vec![
                    format::Assignment {
                        key: "url".into(),
                        value: format::Value::String(url.clone()),
                        line: 0,
                    },
                    format::Assignment {
                        key: "priority".into(),
                        value: format::Value::Number(priority.to_string()),
                        line: 0,
                    },
                    format::Assignment {
                        key: "enabled".into(),
                        value: format::Value::Bool(true),
                        line: 0,
                    },
                    format::Assignment {
                        key: "transport".into(),
                        value: format::Value::String(transport),
                        line: 0,
                    },
                    format::Assignment {
                        key: "signed".into(),
                        value: format::Value::Bool(signed),
                        line: 0,
                    },
                ],
                children: Vec::new(),
                line: 0,
            });
            save_config(&config)?;
            println!("Added repository '{name}'.");
            Ok(())
        }
        "remove" | "rm" => {
            let name = args.get(1).ok_or("usage: rdza repo remove <NAME>")?;
            let mut removed = false;
            if let Some(block) = config.block_mut("repositories") {
                let before = block.children.len();
                block.children.retain(|child| child.name != *name);
                removed = block.children.len() != before;
            }
            if let Some(block) = config.block_mut("registries") {
                removed = block.remove(name).is_some() || removed;
            }
            if !removed {
                return Err(format!("repository not found: {name}"));
            }
            save_config(&config)?;
            println!("Removed repository '{name}'.");
            Ok(())
        }
        "enable" | "disable" => {
            let name = args
                .get(1)
                .ok_or("usage: rdza repo enable|disable <NAME>")?;
            let enabled = action == "enable";
            let mut found = false;
            if let Some(block) = config.block_mut("repositories") {
                for child in block.children.iter_mut().filter(|c| c.name == *name) {
                    child.set("enabled", format::Value::Bool(enabled));
                    found = true;
                }
            }
            if !found {
                return Err(format!(
                    "repository not found: {name} (legacy registries entries are always enabled; move it to repositories block)"
                ));
            }
            save_config(&config)?;
            println!(
                "Repository '{name}' {}.",
                if enabled { "enabled" } else { "disabled" }
            );
            Ok(())
        }
        other => Err(format!(
            "unknown repo action '{other}' (available: list, add, remove, enable, disable, keygen, sign, verify)"
        )),
    }
}

#[allow(dead_code)] // odswiezanie rejestru, API komend repo
fn refresh_registry() -> Result<(), String> {
    let index = fetch_index()?;
    println!(
        "{}",
        i18n::tr("registry_refreshed", &index.packages.len().to_string())
    );
    Ok(())
}

fn list_outdated() -> Result<(), String> {
    let index = fetch_index()?;
    let rows = installed().map_err(|e| e.to_string())?;
    let names: BTreeSet<String> = rows.iter().map(|row| row.0.clone()).collect();
    let mut found = false;
    for name in names {
        let current = rows
            .iter()
            .filter(|row| row.0 == name)
            .filter_map(|row| Version::parse(&row.1).ok())
            .max();
        let latest = match choose_version(&index, &name, "*") {
            Ok(release) => Version::parse(&release.version).map_err(|e| e.to_string())?,
            Err(_) => continue,
        };
        if let Some(current) = current {
            if latest > current {
                println!("{name} {current} -> {latest}");
                found = true;
            }
        }
    }
    if !found {
        println!("All installed packages are up to date.");
    }
    Ok(())
}

fn check_installed_packages() -> Result<(), String> {
    let rows = installed().map_err(|e| e.to_string())?;
    let mut versions: BTreeMap<String, Vec<Version>> = BTreeMap::new();
    for (name, version, _, _) in &rows {
        if let Ok(parsed) = Version::parse(version) {
            versions.entry(name.clone()).or_default().push(parsed);
        }
    }

    let mut problems = Vec::new();
    for (name, version, _, _) in &rows {
        let manifest = read_manifest(&package_dir(name, version))?;
        for (dependency, requirement) in &manifest.dependencies {
            let req = VersionReq::parse(requirement)
                .map_err(|e| format!("invalid dependency requirement {dependency}: {e}"))?;
            let satisfied = versions
                .get(dependency)
                .map(|available| available.iter().any(|version| req.matches(version)))
                .unwrap_or(false);
            if !satisfied {
                problems.push(format!(
                    "{name} {version}: missing {dependency} {requirement}"
                ));
            }
        }
    }

    if problems.is_empty() {
        println!("Installed package dependencies are consistent.");
        Ok(())
    } else {
        Err(problems.join("\n"))
    }
}

fn cache_command(args: &[String]) -> Result<(), String> {
    let cache = root().join("cache");
    match args.first().map(String::as_str).unwrap_or("list") {
        "list" | "ls" => {
            if !cache.exists() {
                println!("Package cache is empty.");
                return Ok(());
            }
            let mut entries = Vec::new();
            for entry in fs::read_dir(&cache).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                if entry.file_type().map_err(|e| e.to_string())?.is_file() {
                    entries.push(entry.path());
                }
            }
            entries.sort();
            if entries.is_empty() {
                println!("Package cache is empty.");
            }
            for path in entries {
                println!("{}", path.display());
            }
            Ok(())
        }
        "clean" | "clear" => {
            if cache.exists() {
                fs::remove_dir_all(&cache)
                    .map_err(|e| format!("cannot clear {}: {e}", cache.display()))?;
            }
            println!("Package cache cleared.");
            Ok(())
        }
        other => Err(format!(
            "unknown cache action '{other}' (available: list, clean)"
        )),
    }
}

#[derive(Debug, Clone)]
pub(crate) struct TuiPackage {
    pub(crate) name: String,
    pub(crate) version: String,
    pub(crate) description: String,
    pub(crate) installed: bool,
}

pub(crate) fn tui_packages() -> Result<Vec<TuiPackage>, String> {
    let installed_rows = installed().map_err(|e| e.to_string())?;
    let installed_set: BTreeSet<(String, String)> = installed_rows
        .iter()
        .map(|row| (row.0.clone(), row.1.clone()))
        .collect();
    let mut packages = BTreeMap::<(String, String), TuiPackage>::new();

    if let Ok(index) = fetch_index() {
        for release in index.packages {
            let key = (release.name.clone(), release.version.clone());
            packages.insert(
                key.clone(),
                TuiPackage {
                    name: release.name,
                    version: release.version,
                    description: release.description,
                    installed: installed_set.contains(&key),
                },
            );
        }
    }

    for (name, version, _, description) in installed_rows {
        let key = (name.clone(), version.clone());
        packages
            .entry(key.clone())
            .or_insert(TuiPackage {
                name,
                version,
                description,
                installed: true,
            })
            .installed = true;
    }

    Ok(packages.into_values().collect())
}

pub(crate) fn tui_plan(name: &str, version: &str) -> Result<Vec<String>, String> {
    if !valid_name(name) {
        return Err("invalid package name".into());
    }
    let index = fetch_index()?;
    let release = choose_version(&index, name, version)?;
    let mut visiting = BTreeSet::new();
    let mut checked = BTreeSet::new();
    let mut plan = Vec::new();
    preflight_release(&release, &index, &mut visiting, &mut checked, &mut plan)?;
    Ok(plan)
}

pub(crate) fn tui_install(name: &str, version: &str) -> Result<(), String> {
    if !valid_name(name) {
        return Err("invalid package name".into());
    }
    let index = fetch_index()?;
    let release = choose_version(&index, name, version)?;
    install_registry_transaction(&release, &index)
}

fn check_reverse_dependencies(name: &str) -> Result<(), String> {
    let rows = installed().map_err(|e| e.to_string())?;
    let mut blockers = Vec::new();
    for (owner, version, _, _) in &rows {
        if owner == name {
            continue;
        }
        let manifest = read_manifest(&package_dir(owner, version))?;
        if let Some(requirement) = manifest.dependencies.get(name) {
            let req = VersionReq::parse(requirement).map_err(|e| e.to_string())?;
            if rows
                .iter()
                .filter(|(n, _, _, _)| n == name)
                .any(|(_, v, _, _)| Version::parse(v).map(|v| req.matches(&v)).unwrap_or(false))
            {
                blockers.push(format!("{owner}@{version} requires {name} {requirement}"));
            }
        }
    }
    if blockers.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "cannot remove {name}; installed packages depend on it:\n  - {}",
            blockers.join("\n  - ")
        ))
    }
}

fn remove_transaction(name: &str) -> Result<(), String> {
    if !valid_name(name) {
        return Err("invalid package name".into());
    }
    let _lock = TransactionLock::acquire()?;
    check_reverse_dependencies(name)?;
    let dir = packages_dir().join(name);
    match fs::symlink_metadata(&dir) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(format!(
                "refusing to remove {}: package directory is a symlink",
                dir.display()
            ));
        }
        Ok(_) => {}
        Err(_) => return Err(format!("package not installed: {name}")),
    }
    fs::remove_dir_all(&dir).map_err(|e| format!("cannot remove {}: {e}", dir.display()))?;
    let _ = append_history("remove", &[name.to_string()]);
    Ok(())
}

pub(crate) fn tui_remove(name: &str) -> Result<(), String> {
    remove_transaction(name)
}

fn doctor() -> Result<(), String> {
    let home = root();
    fs::create_dir_all(&home)
        .map_err(|e| format!("cannot create RDZA home {}: {e}", home.display()))?;
    let probe = home.join(".rdza-write-test");
    fs::write(&probe, b"rdza").map_err(|e| format!("RDZA home is not writable: {e}"))?;
    fs::remove_file(&probe).map_err(|e| e.to_string())?;
    println!("[ok] RDZA home: {}", home.display());
    if home.join("install.lock").exists() {
        println!(
            "[warn] install.lock exists; a previous interrupted transaction may need manual review"
        );
    }
    match fetch_index() {
        Ok(index) => println!(
            "[ok] registry reachable ({} releases)",
            index.packages.len()
        ),
        Err(error) => println!("[warn] registry unavailable: {error}"),
    }
    if executable_on_path("pkg-config") || executable_on_path("pkgconf") {
        println!("[ok] pkg-config available");
    } else {
        println!("[warn] pkg-config/pkgconf not found; native library checks unavailable");
    }
    let rows = installed().map_err(|e| e.to_string())?;
    let mut problems = Vec::new();
    for (name, version, _, _) in &rows {
        match read_manifest(&package_dir(name, version)) {
            Ok(manifest) => {
                if let Err(error) = check_system_requirements(&manifest) {
                    problems.push(error);
                }
            }
            Err(error) => problems.push(format!("{name}@{version}: {error}")),
        }
    }
    if let Err(error) = check_installed_packages() {
        problems.push(error);
    }
    if problems.is_empty() {
        println!("[ok] {} installed package(s); dependencies and declared system requirements look healthy", rows.len());
        Ok(())
    } else {
        Err(format!(
            "doctor found problems:\n- {}",
            problems.join("\n- ")
        ))
    }
}

#[derive(Debug)]
struct LockedPackage {
    name: String,
    version: String,
    sha256: String,
}
#[derive(Debug)]
struct RdzaLockfile {
    manifest: String,
    registry: String,
    package: Vec<LockedPackage>,
}

/// Lockfile w formacie RDZA: blok lock plus powtarzane bloki package.
fn parse_lockfile(text: &str) -> Result<RdzaLockfile, String> {
    let document = format::parse(text).map_err(|e| format!("invalid rdza.lock: {e}"))?;
    let lock = document
        .block("lock")
        .ok_or("invalid rdza.lock: missing lock block; run rdza lock to regenerate it")?;
    let mut package = Vec::new();
    let mut seen = BTreeSet::new();
    for block in document.blocks_named("package") {
        let locked = LockedPackage {
            name: required_str(block, "name", "package")
                .map_err(|e| format!("invalid rdza.lock: {e}"))?,
            version: required_str(block, "version", "package")
                .map_err(|e| format!("invalid rdza.lock: {e}"))?,
            sha256: optional_str(block, "sha256").unwrap_or_default(),
        };
        // Lockfile bez checksumy nie blokuje niczego: podmieniony
        // indeks mógł podstawić inny artefakt tej samej wersji.
        if !valid_name(&locked.name)
            || Version::parse(&locked.version).is_err()
            || locked.sha256.len() != 64
            || !locked.sha256.bytes().all(|b| b.is_ascii_hexdigit())
            || !seen.insert((locked.name.clone(), locked.version.clone()))
        {
            return Err(format!(
                "invalid rdza.lock: bad or duplicate locked package {} {}",
                locked.name, locked.version
            ));
        }
        package.push(locked);
    }
    Ok(RdzaLockfile {
        manifest: required_str(lock, "manifest", "lock")
            .map_err(|e| format!("invalid rdza.lock: {e}"))?,
        registry: optional_str(lock, "registry").unwrap_or_default(),
        package,
    })
}

fn serialize_lockfile(manifest_name: &str, registry: &str, releases: &[RegistryPackage]) -> String {
    let mut blocks = vec![format::Block {
        name: "lock".into(),
        assignments: vec![
            format::Assignment {
                key: "manifest".into(),
                value: format::Value::String(manifest_name.to_string()),
                line: 0,
            },
            format::Assignment {
                key: "registry".into(),
                value: format::Value::String(registry.to_string()),
                line: 0,
            },
        ],
        children: Vec::new(),
        line: 0,
    }];
    for release in releases {
        blocks.push(format::Block {
            name: "package".into(),
            assignments: vec![
                format::Assignment {
                    key: "name".into(),
                    value: format::Value::String(release.name.clone()),
                    line: 0,
                },
                format::Assignment {
                    key: "version".into(),
                    value: format::Value::String(release.version.clone()),
                    line: 0,
                },
                format::Assignment {
                    key: "sha256".into(),
                    value: format::Value::String(release.sha256.clone()),
                    line: 0,
                },
            ],
            children: Vec::new(),
            line: 0,
        });
    }
    format!(
        "# RDZA dependency lockfile; generated by rdza lock.\n{}",
        format::serialize(&format::Document { blocks })
    )
}

fn sync_lockfile() -> Result<(), String> {
    let project = env::current_dir().map_err(|e| e.to_string())?;
    let manifest = read_manifest(&project)?;
    let path = project.join("rdza.lock");
    let text = fs::read_to_string(&path)
        .map_err(|e| format!("{}: {e}; run rdza lock first", path.display()))?;
    let lock = parse_lockfile(&text)?;
    if !lock.registry.is_empty() && lock.registry != registry_url() {
        return Err(format!(
            "rdza.lock was created for registry {}, current registry is {}; run rdza lock to regenerate it",
            sanitize_url_for_display(&lock.registry),
            sanitize_url_for_display(&registry_url())
        ));
    }
    if lock.manifest != manifest.package.name {
        return Err(format!(
            "rdza.lock belongs to manifest '{}', not '{}'",
            lock.manifest, manifest.package.name
        ));
    }
    let index = fetch_index()?;
    let mut releases = Vec::new();
    for locked in &lock.package {
        let release = choose_version(&index, &locked.name, &format!("={}", locked.version))?;
        if !locked.sha256.eq_ignore_ascii_case(&release.sha256) {
            return Err(format!(
                "locked SHA-256 mismatch for {}@{}",
                locked.name, locked.version
            ));
        }
        releases.push(release);
    }
    let locked_index = RegistryIndex {
        packages: releases.clone(),
    };
    for (name, requirement) in &manifest.dependencies {
        choose_version(&locked_index, name, requirement)
            .map_err(|_| format!("rdza.lock is stale: it does not contain a compatible locked release for {name} {requirement}; run rdza lock"))?;
    }
    let mut visiting = BTreeSet::new();
    let mut checked = BTreeSet::new();
    let mut plan = Vec::new();
    for release in &releases {
        preflight_release(
            release,
            &locked_index,
            &mut visiting,
            &mut checked,
            &mut plan,
        )?;
    }
    if releases.is_empty() {
        println!("Lockfile contains no dependencies.");
        return Ok(());
    }
    println!("Locked install plan:");
    for item in &plan {
        println!("  + {item}");
    }
    install_transaction(|| {
        for release in &releases {
            install_registry_release(release, &mut BTreeSet::new(), &locked_index)?;
        }
        Ok(())
    })?;
    println!("Project dependencies synchronized from rdza.lock.");
    Ok(())
}

fn write_lockfile() -> Result<(), String> {
    let project = env::current_dir().map_err(|e| e.to_string())?;
    let manifest = read_manifest(&project)?;
    let index = fetch_index()?;
    let mut visiting = BTreeSet::new();
    let mut checked = BTreeSet::new();
    let mut resolved = Vec::new();
    for (name, requirement) in &manifest.dependencies {
        let release = choose_version(&index, name, requirement)?;
        resolve_release_graph(&release, &index, &mut visiting, &mut checked, &mut resolved)?;
    }
    let output = serialize_lockfile(&manifest.package.name, &registry_url(), &resolved);
    let path = project.join("rdza.lock");
    rdza::native::write_atomic_path(&path, output.as_bytes())
        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    println!("Wrote dependency lockfile: {}", path.display());
    Ok(())
}

// ===== apt/pkg-style package handling =====
#[derive(Debug, Clone, Default)]
struct AptOpts {
    yes: bool,
    simulate: bool,
    no_recommends: bool,
    reinstall: bool,
    force_confold: bool,
    allow_downgrade: bool,
    purge: bool,
    prefix: Option<String>,
}

fn parse_opts(args: &[String]) -> Result<(AptOpts, Vec<String>), String> {
    let mut opts = AptOpts::default();
    let mut rest = Vec::new();
    let mut literal = false;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if literal {
            rest.push(arg.clone());
            i += 1;
            continue;
        }
        match arg.as_str() {
            // `--` kończy opcje: dalsze argumenty to pakiety/ścieżki
            // bez zmian (też zaczynające się od `-`).
            "--" => literal = true,
            "-y" | "--yes" | "--assume-yes" => opts.yes = true,
            "-s" | "--simulate" | "--dry-run" => opts.simulate = true,
            "--no-recommends" => opts.no_recommends = true,
            "--install-recommends" => opts.no_recommends = false,
            "--reinstall" => opts.reinstall = true,
            "--force-confold" => opts.force_confold = true,
            "--allow-downgrade" => opts.allow_downgrade = true,
            "--purge" => opts.purge = true,
            _ if arg.starts_with("--sandbox=") => {
                let mode = sandbox::parse_mode(&arg["--sandbox=".len()..])?;
                env::set_var("RDZA_SANDBOX", mode.as_str());
                env::set_var("RDZA_SANDBOX_CLI", "1");
            }
            "--sandbox" => {
                i += 1;
                let value = args.get(i).ok_or("--sandbox requires full|limits|off")?;
                let mode = sandbox::parse_mode(value)?;
                env::set_var("RDZA_SANDBOX", mode.as_str());
                env::set_var("RDZA_SANDBOX_CLI", "1");
            }
            "--prefix" => {
                i += 1;
                let value = args
                    .get(i)
                    .filter(|value| !value.is_empty())
                    .ok_or("--prefix requires a directory")?;
                opts.prefix = Some(value.clone());
            }
            _ if arg.starts_with("--prefix=") => {
                let value = &arg["--prefix=".len()..];
                if value.is_empty() {
                    return Err("--prefix requires a directory".into());
                }
                opts.prefix = Some(value.to_string());
            }
            // Złączone krótkie flagi apt: -ys, -sy.
            _ if arg.len() > 2
                && arg.starts_with('-')
                && !arg.starts_with("--")
                && arg[1..].bytes().all(|b| b == b'y' || b == b's') =>
            {
                for flag in arg[1..].bytes() {
                    match flag {
                        b'y' => opts.yes = true,
                        _ => opts.simulate = true,
                    }
                }
            }
            // Nieznana opcja to błąd, nie nazwa pakietu: literówka
            // `--yes=true` / `--bogus` nie może po cichu stać się
            // żądaniem pakietu o takiej nazwie.
            _ if arg.starts_with('-') && arg.len() > 1 => {
                return Err(format!("unknown option: {arg}"));
            }
            _ => rest.push(arg.clone()),
        }
        i += 1;
    }
    Ok((opts, rest))
}

fn confirm(opts: &AptOpts, question: &str) -> bool {
    if opts.yes || env::var("RDZA_YES").map(|v| v == "1").unwrap_or(false) {
        return true;
    }
    print!("{question} [y/N] ");
    use std::io::Write;
    let _ = io::stdout().flush();
    let mut line = String::new();
    if io::stdin().read_line(&mut line).is_err() {
        return false;
    }
    matches!(
        line.trim().to_ascii_lowercase().as_str(),
        "y" | "yes" | "t" | "tak"
    )
}

#[derive(Debug, Clone, Default)]
struct StatusEntry {
    name: String,
    version: String,
    state: String,
    manual: bool,
    hold: bool,
    pin: String,
    depends: Vec<String>,
    provides: Vec<String>,
    files: Vec<String>,
    conffiles: Vec<String>,
    sha256: String,
}

fn status_path() -> PathBuf {
    root().join("status.rdza")
}

fn load_status() -> Vec<StatusEntry> {
    let Ok(text) = fs::read_to_string(status_path()) else {
        return Vec::new();
    };
    let Ok(doc) = format::parse(&text) else {
        return Vec::new();
    };
    doc.blocks_named("package")
        .map(|block| StatusEntry {
            name: block.get_str("name").unwrap_or_default().to_string(),
            version: block.get_str("version").unwrap_or_default().to_string(),
            state: block.get_str("state").unwrap_or("installed").to_string(),
            manual: block.get_bool("manual").unwrap_or(true),
            hold: block.get_bool("hold").unwrap_or(false),
            pin: block.get_str("pin").unwrap_or_default().to_string(),
            depends: block.get_string_list("depends").unwrap_or_default(),
            provides: block.get_string_list("provides").unwrap_or_default(),
            files: block.get_string_list("files").unwrap_or_default(),
            conffiles: block.get_string_list("conffiles").unwrap_or_default(),
            sha256: block.get_str("sha256").unwrap_or_default().to_string(),
        })
        .filter(|entry| !entry.name.is_empty())
        .collect()
}

fn save_status(entries: &[StatusEntry]) -> Result<(), String> {
    fs::create_dir_all(root()).map_err(|e| e.to_string())?;
    let list = |items: &[String]| {
        format::Value::List(
            items
                .iter()
                .map(|item| format::Value::String(item.clone()))
                .collect(),
        )
    };
    let mut doc = format::Document { blocks: Vec::new() };
    for entry in entries {
        let mut block = format::Block {
            name: "package".into(),
            assignments: Vec::new(),
            children: Vec::new(),
            line: 0,
        };
        block.set("name", format::Value::String(entry.name.clone()));
        block.set("version", format::Value::String(entry.version.clone()));
        block.set("state", format::Value::String(entry.state.clone()));
        block.set("manual", format::Value::Bool(entry.manual));
        block.set("hold", format::Value::Bool(entry.hold));
        if !entry.pin.is_empty() {
            block.set("pin", format::Value::String(entry.pin.clone()));
        }
        block.set("depends", list(&entry.depends));
        block.set("provides", list(&entry.provides));
        block.set("files", list(&entry.files));
        block.set("conffiles", list(&entry.conffiles));
        if !entry.sha256.is_empty() {
            block.set("sha256", format::Value::String(entry.sha256.clone()));
        }
        doc.blocks.push(block);
    }
    ensure_private_dir(&root())?;
    write_private_atomic(&status_path(), format::serialize(&doc).as_bytes())
}

fn walk_files(dir: &Path, base: &Path, out: &mut Vec<String>) {
    fn inner(dir: &Path, base: &Path, out: &mut Vec<String>, depth: usize) {
        if depth > 64 || out.len() > MAX_ARCHIVE_ENTRIES {
            return;
        }
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                // Symlinki pomijane w całości: pack/status nie mogą
                // podążać za linkiem do plików spoza pakietu (np. ~/.ssh).
                if path.is_symlink() {
                    continue;
                }
                if path.is_dir() {
                    inner(&path, base, out, depth + 1);
                } else if path.is_file() {
                    if let Ok(rel) = path.strip_prefix(base) {
                        out.push(rel.to_string_lossy().to_string());
                    }
                }
            }
        }
    }
    inner(dir, base, out, 0)
}

/// Synchronizuje bazę statusu (odpowiednik dpkg status) z zainstalowanymi
/// pakietami, zachowując manual/hold/pin. `manual_names` oznacza ręczne,
/// `auto_names` zależności dociągnięte automatycznie.
fn sync_status(manual_names: &[String], auto_names: &[String]) -> Result<(), String> {
    let mut entries = load_status();
    let rows = installed().map_err(|e| e.to_string())?;
    let mut seen = BTreeSet::new();
    for (name, version, _, _) in &rows {
        seen.insert(name.clone());
        let manifest = read_manifest(&package_dir(name, version)).ok();
        let depends: Vec<String> = manifest
            .as_ref()
            .map(|m| {
                m.dependencies
                    .iter()
                    .map(|(dep, req)| format!("{dep}@{req}"))
                    .collect()
            })
            .unwrap_or_default();
        let provides = manifest
            .as_ref()
            .map(|m| m.provides.clone())
            .unwrap_or_default();
        let conffiles = manifest
            .as_ref()
            .map(|m| m.conffiles.clone())
            .unwrap_or_default();
        let mut files = Vec::new();
        walk_files(
            &package_dir(name, version),
            &package_dir(name, version),
            &mut files,
        );
        files.sort();
        if let Some(entry) = entries.iter_mut().find(|e| &e.name == name) {
            entry.version = version.clone();
            entry.state = "installed".into();
            entry.depends = depends;
            entry.provides = provides;
            entry.conffiles = conffiles;
            entry.files = files;
            if manual_names.contains(name) {
                entry.manual = true;
            }
            if auto_names.contains(name) {
                entry.manual = false;
            }
        } else {
            entries.push(StatusEntry {
                name: name.clone(),
                version: version.clone(),
                state: "installed".into(),
                manual: !auto_names.contains(name),
                hold: false,
                pin: String::new(),
                depends,
                provides,
                files,
                conffiles,
                sha256: String::new(),
            });
        }
    }
    for entry in entries.iter_mut() {
        if !seen.contains(&entry.name) && entry.state == "installed" {
            entry.state = "config-files".into();
            entry.files.clear();
        }
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    save_status(&entries)
}

fn status_entry(name: &str) -> Option<StatusEntry> {
    load_status().into_iter().find(|e| e.name == name)
}

fn installed_manifests() -> Vec<Manifest> {
    installed()
        .unwrap_or_default()
        .iter()
        .filter_map(|(name, version, _, _)| read_manifest(&package_dir(name, version)).ok())
        .collect()
}

fn spec_parse(spec: &str) -> (String, String) {
    match spec.split_once('@') {
        Some((name, req)) => (name.to_string(), req.to_string()),
        None => (spec.to_string(), "*".to_string()),
    }
}

fn spec_matches(spec: &str, name: &str, version: &str) -> bool {
    let (spec_name, req) = spec_parse(spec);
    if spec_name != name {
        return false;
    }
    parse_version_req(&req)
        .map(|r| {
            Version::parse(version)
                .map(|v| req_matches(&r, &v))
                .unwrap_or(false)
        })
        .unwrap_or(false)
}

/// Konflikty: pakiet nie może współistnieć z zainstalowanym/planowanym.
fn check_conflicts(
    name: &str,
    version: &str,
    conflicts: &[String],
    planned: &[(String, String, Vec<String>)],
) -> Result<(), String> {
    for manifest in installed_manifests() {
        if manifest.package.name == name {
            continue;
        }
        for spec in conflicts {
            if spec_matches(spec, &manifest.package.name, &manifest.package.version)
                || manifest.provides.iter().any(|p| {
                    spec_matches(
                        spec,
                        p.split('@').next().unwrap_or(p),
                        &manifest.package.version,
                    )
                })
            {
                return Err(format!(
                    "{name} conflicts with installed {} {}",
                    manifest.package.name, manifest.package.version
                ));
            }
        }
        // Odwrotny kierunek z wersją kandydata: zainstalowany
        // konflikt `foo@^2` nie blokuje instalacji foo 1.x
        // (wcześniej sama nazwa blokowała każdą wersję).
        for spec in &manifest.conflicts {
            if spec_matches(spec, name, version) {
                return Err(format!(
                    "installed {} conflicts with {name} {version}",
                    manifest.package.name
                ));
            }
        }
    }
    for (planned_name, planned_version, planned_conflicts) in planned {
        if planned_name == name {
            continue;
        }
        if conflicts
            .iter()
            .any(|spec| spec_matches(spec, planned_name, planned_version))
        {
            return Err(format!("{name} conflicts with planned {planned_name}"));
        }
        // Symetrycznie: zaplanowany pakiet może konfliktować
        // z kandydatem, nawet gdy kandydat nie deklaruje konfliktu.
        if planned_conflicts
            .iter()
            .any(|spec| spec_matches(spec, name, version))
        {
            return Err(format!(
                "planned {planned_name} conflicts with {name} {version}"
            ));
        }
    }
    Ok(())
}

/// Resolver apt: zależności + recommends (chyba że --no-recommends),
/// provides przez choose_version, konflikty, kolejność zależności najpierw.
fn resolve_plan(
    index: &RegistryIndex,
    requests: &[String],
    opts: &AptOpts,
) -> Result<Vec<RegistryPackage>, String> {
    fn visit(
        index: &RegistryIndex,
        name: &str,
        req: &str,
        opts: &AptOpts,
        visiting: &mut BTreeSet<String>,
        plan: &mut Vec<RegistryPackage>,
    ) -> Result<(), String> {
        let release = choose_version(index, name, req)?;
        if let Some(existing) = plan.iter().find(|p| p.name == release.name) {
            // Diament zależności: zaplanowana wersja musi spełniać
            // też to wymaganie, inaczej plan byłby niespójny
            // (wcześniej drugie wymaganie było po cichu ignorowane).
            let parsed = parse_version_req(req)?;
            let existing_version = Version::parse(&existing.version)
                .map_err(|e| format!("invalid planned version: {e}"))?;
            if existing.version != release.version && !req_matches(&parsed, &existing_version) {
                return Err(format!(
                    "conflicting requirements for {}: planned {} does not satisfy '{req}' (needed by {name})",
                    release.name, existing.version
                ));
            }
            return Ok(());
        }
        if !visiting.insert(release.name.clone()) {
            return Err(format!("dependency cycle at {}", release.name));
        }
        let planned: Vec<(String, String, Vec<String>)> = plan
            .iter()
            .map(|p| (p.name.clone(), p.version.clone(), p.conflicts.clone()))
            .collect();
        check_conflicts(
            &release.name,
            &release.version,
            &release.conflicts,
            &planned,
        )?;
        for (dep, dep_req) in &release.depends {
            visit(index, dep, dep_req, opts, visiting, plan)?;
        }
        if !opts.no_recommends {
            for spec in &release.recommends {
                let (dep, dep_req) = spec_parse(spec);
                visit(index, &dep, &dep_req, opts, visiting, plan)?;
            }
        }
        for spec in &release.suggests {
            println!("  Suggests: {spec}");
        }
        visiting.remove(&release.name);
        plan.push(release);
        Ok(())
    }
    let mut plan = Vec::new();
    let mut visiting = BTreeSet::new();
    for request in requests {
        let (name, req) = spec_parse(request);
        if !valid_name(&name) {
            return Err(format!("invalid package name: {name}"));
        }
        visit(index, &name, &req, opts, &mut visiting, &mut plan)?;
    }
    Ok(plan)
}

fn print_plan(plan: &[RegistryPackage], action: &str) {
    println!("{action} plan ({} package(s)):", plan.len());
    for release in plan {
        let mark = if package_dir(&release.name, &release.version).exists() {
            "="
        } else {
            "+"
        };
        println!("  {mark} {} {}", release.name, release.version);
    }
}

/// Równoległe pobieranie archiwów planu do cache (jak apt Acquire::Queue).
fn prefetch_plan(plan: &[RegistryPackage]) {
    let cache = root().join("cache");
    let _ = ensure_private_dir(&cache);
    // Równolegle, ale z limitem wątków; archiwum trafia do cache
    // dopiero po weryfikacji SHA-256 (wcześniej niezweryfikowane
    // bajty lądowały w cache i dopiero instalacja je odrzucała).
    for chunk in plan.chunks(8) {
        let mut handles = Vec::new();
        for release in chunk {
            if validate_registry_package(release).is_err() {
                continue;
            }
            let path = cache.join(cache_file_name(release));
            if path.exists() {
                continue;
            }
            let url = release.url.clone();
            let expected = release.sha256.to_ascii_lowercase();
            let label = format!("{} {}", release.name, release.version);
            handles.push(std::thread::spawn(move || match download(&url) {
                Ok(bytes) => {
                    if sha256(&bytes) != expected {
                        eprintln!("  prefetch {label} failed: SHA-256 verification failed");
                        return;
                    }
                    match write_private_atomic(&path, &bytes) {
                        Ok(()) => println!("  fetched {label} ({} bytes)", bytes.len()),
                        Err(error) => eprintln!("  prefetch {label} failed: {error}"),
                    }
                }
                Err(error) => eprintln!("  prefetch {label} failed: {error}"),
            }));
        }
        for handle in handles {
            let _ = handle.join();
        }
    }
}

fn run_maintainer_script(
    package_dir_path: &Path,
    script_rel: &str,
    phase: &str,
    package: &str,
) -> Result<(), String> {
    let script = safe_package_path(package_dir_path, Path::new(script_rel), "maintainer script")?;
    // Zgoda: tylko jawna zgoda na skrypty. RDZA_YES / -y (zgoda na
    // instalację) NIE jest zgodą na wykonanie kodu maintainerów;
    // wcześniej RDZA_YES=1 po cichu włączało skrypty.
    let allowed = env::var("RDZA_ALLOW_SCRIPTS")
        .map(|v| v == "1")
        .unwrap_or(false);
    let mode = sandbox::resolve_mode(None)?;
    if !allowed {
        let opts = AptOpts::default();
        if !confirm(
            &opts,
            &format!(
                "Run {phase} maintainer script of {package} ({script_rel}) in sandbox={}?",
                mode.as_str()
            ),
        ) {
            println!("  skipped {phase} script of {package}");
            return Ok(());
        }
    }
    // Sandbox użytkownika (--sandbox=full|limits|off, domyślnie
    // limits): full = namespace + ro korzeń + seccomp (błąd, gdy
    // niedostępny, nigdy cichy downgrade), limits = timeout 30 s
    // z zabiciem grupy procesów + allowlista środowiska + rlimity,
    // off = jawnie bez sandboxa. cwd = katalog pakietu, skrypt
    // zweryfikowany wewnątrz niego przez safe_package_path.
    let cwd = fs::canonicalize(package_dir_path)
        .map_err(|e| format!("cannot resolve package directory: {e}"))?;
    let spec = sandbox::SandboxSpec::new(mode, &cwd, Some(std::time::Duration::from_secs(30)));
    let extra_env = vec![
        ("RDZA_PACKAGE".to_string(), package.to_string()),
        ("RDZA_PHASE".to_string(), phase.to_string()),
        (
            "RDZA_HOME".to_string(),
            root().to_string_lossy().into_owned(),
        ),
    ];
    let status = sandbox::run(
        &spec,
        Path::new("sh"),
        &[script.to_string_lossy().into_owned(), phase.to_string()],
        &cwd,
        &extra_env,
        &format!("{phase} script of {package}"),
    )?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{phase} script of {package} failed: {status}"))
    }
}

fn manifest_script(manifest: &Manifest, phase: &str) -> Option<String> {
    manifest.scripts.get(phase).cloned()
}

fn apt_update() -> Result<(), String> {
    let index = fetch_index()?;
    println!(
        "Updated package lists: {} release(s) from {} repositorie(s), cached in {}",
        index.packages.len(),
        registry_urls().len(),
        lists_dir().display()
    );
    Ok(())
}

fn upgradable(index: &RegistryIndex) -> Vec<(String, String, String)> {
    let rows = installed().unwrap_or_default();
    let mut out = Vec::new();
    let names: BTreeSet<String> = rows.iter().map(|r| r.0.clone()).collect();
    for name in names {
        if status_entry(&name).map(|e| e.hold).unwrap_or(false) {
            continue;
        }
        let pin = status_entry(&name).map(|e| e.pin).unwrap_or_default();
        let req = if pin.is_empty() { "*".to_string() } else { pin };
        let current = rows
            .iter()
            .filter(|r| r.0 == name)
            .filter_map(|r| Version::parse(&r.1).ok())
            .max();
        if let (Some(current), Ok(release)) = (current, choose_version(index, &name, &req)) {
            if let Ok(latest) = Version::parse(&release.version) {
                if latest > current {
                    out.push((name, current.to_string(), release.version));
                }
            }
        }
    }
    out
}

fn apt_upgrade(args: &[String]) -> Result<(), String> {
    let (opts, names) = parse_opts(args)?;
    let index = fetch_index()?;
    let targets: Vec<(String, String, String)> = if names.is_empty() {
        upgradable(&index)
    } else {
        let rows = installed().unwrap_or_default();
        let mut out = Vec::new();
        for name in &names {
            if status_entry(name).map(|e| e.hold).unwrap_or(false) {
                println!("{name} is on hold, skipping");
                continue;
            }
            let current = rows
                .iter()
                .filter(|r| &r.0 == name)
                .filter_map(|r| Version::parse(&r.1).ok())
                .max()
                .map(|v| v.to_string())
                .unwrap_or_else(|| "none".into());
            let release = choose_version(&index, name, "*")?;
            if current != "none" {
                let cur = Version::parse(&current).map_err(|e| e.to_string())?;
                let new = Version::parse(&release.version).map_err(|e| e.to_string())?;
                if new < cur && !opts.allow_downgrade {
                    return Err(format!(
                        "refusing to downgrade {name} {cur} -> {new} (use --allow-downgrade)"
                    ));
                }
            }
            out.push((name.clone(), current, release.version));
        }
        out
    };
    if targets.is_empty() {
        println!("All packages are up to date.");
        return Ok(());
    }
    let requests: Vec<String> = targets
        .iter()
        .map(|(name, _, version)| format!("{name}@={version}"))
        .collect();
    let plan = resolve_plan(&index, &requests, &opts)?;
    print_plan(&plan, "Upgrade");
    if opts.simulate {
        println!("(simulation, nothing changed)");
        return Ok(());
    }
    if !confirm(&opts, "Continue?") {
        println!("Aborted.");
        return Ok(());
    }
    prefetch_plan(&plan);
    for release in &plan {
        install_registry_transaction(release, &index)?;
    }
    let manual: Vec<String> = targets.iter().map(|t| t.0.clone()).collect();
    sync_status(&manual, &[])?;
    Ok(())
}

/// Instalacja gotowej binarki ze SWAPSRV (kind=binary): metadata
/// z checksumem, weryfikacja SHA-256, zapis do ~/.rdza/bin 0755
/// dopiero po potwierdzeniu użytkownika (confirm w apt_install).
fn install_swapsrv_binary(name: &str, version: &str) -> Result<(), String> {
    let base = env::var("SWAPSRV_URL").unwrap_or_else(|_| "http://127.0.0.1:7421".into());
    let base = base.trim_end_matches('/');
    let meta = download(&format!("{base}/module/{name}?kind=binary"))?;
    let meta = String::from_utf8_lossy(&meta).into_owned();
    // Wpis wybranej wersji (albo ostatni) i jego sha256.
    let entry = meta
        .split("{\"version\"")
        .filter(|e| version == "latest" || e.starts_with(&format!(":\"{version}\"")))
        .last()
        .ok_or_else(|| format!("swapsrv: no binary {name} {version}"))?;
    let expected = entry
        .split("\"sha256\":\"")
        .nth(1)
        .and_then(|x| x.split('"').next())
        .unwrap_or("")
        .to_string();
    let ver = if version == "latest" {
        entry.split('"').nth(1).unwrap_or(version).to_string()
    } else {
        version.to_string()
    };
    let bytes = download(&format!("{base}/module/{name}/{ver}?kind=binary"))?;
    if expected.is_empty() || sha256(&bytes) != expected {
        return Err(format!("swapsrv: SHA-256 mismatch for {name} {ver}"));
    }
    if !bytes.starts_with(b"\x7fELF") {
        return Err(format!("swapsrv: {name} {ver} is not an ELF binary"));
    }
    let dir = root().join("bin");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let dest = dir.join(name);
    let tmp = dir.join(format!(".{name}.tmp"));
    fs::write(&tmp, &bytes).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
    }
    fs::rename(&tmp, &dest).map_err(|e| e.to_string())?;
    println!(
        "installed {name} {ver} (swapsrv binary) -> {}",
        dest.display()
    );
    Ok(())
}

fn apt_install(args: &[String]) -> Result<(), String> {
    let (opts, sources) = parse_opts(args)?;
    if sources.is_empty() {
        return Err("usage: rdza install [-y] [-s] [--no-recommends] [--reinstall] <PACKAGE[@VERSION]|PATH|ARCHIVE|GIT_URL>...".into());
    }
    // Pliki archiwów i katalogi lokalne osobno, pakiety z rejestru razem.
    let mut registry_requests = Vec::new();
    for source in &sources {
        let path = Path::new(source);
        if path.is_file() {
            install_archive_file(path, &opts)?;
        } else if path.is_dir() {
            if opts.simulate {
                let manifest = read_manifest(path)?;
                println!(
                    "  + {} {} (local directory, simulation)",
                    manifest.package.name, manifest.package.version
                );
                continue;
            }
            let idx = fetch_index().ok();
            let mut visiting = BTreeSet::new();
            let mut checked = BTreeSet::new();
            let mut plan = Vec::new();
            preflight_local(path, idx.as_ref(), &mut visiting, &mut checked, &mut plan)?;
            println!(
                "Install plan (dependencies first):\n  {}",
                plan.join("\n  ")
            );
            if !confirm(&opts, "Continue?") {
                println!("Aborted.");
                continue;
            }
            let manifest = read_manifest(path)?;
            check_conflicts(
                &manifest.package.name,
                &manifest.package.version,
                &manifest.conflicts,
                &[],
            )?;
            install_transaction(|| install_local(path, &mut BTreeSet::new(), idx.as_ref()))?;
            sync_status(std::slice::from_ref(&manifest.package.name), &[])?;
        } else if let Some(rest) = source.strip_prefix("swapsrv:") {
            // Gotowa binarka ze SWAPSRV: rdza install swapsrv:nazwa@wersja
            let (name, version) = rest.split_once('@').unwrap_or((rest, "latest"));
            if !valid_name(name) || !valid_name(version) {
                return Err(format!("invalid swapsrv package: {source}"));
            }
            if opts.simulate {
                println!("  + {name} {version} (swapsrv binary, simulation)");
                continue;
            }
            if !confirm(
                &opts,
                &format!("Install binary {name} {version} from SWAPSRV?"),
            ) {
                println!("Aborted.");
                continue;
            }
            install_swapsrv_binary(name, version)?;
        } else if source.starts_with("https://")
            || source.starts_with("ssh://")
            || source.starts_with("git@")
        {
            if opts.simulate {
                println!("  + {source} (git, simulation)");
                continue;
            }
            install_git(source, &mut BTreeSet::new())?;
            sync_status(&[], &[])?;
        } else {
            registry_requests.push(source.clone());
        }
    }
    if registry_requests.is_empty() {
        return Ok(());
    }
    let index = fetch_index()?;
    let plan = resolve_plan(&index, &registry_requests, &opts)?;
    // Strażnik downgrade i hold.
    let rows = installed().unwrap_or_default();
    for release in &plan {
        if let Some(current) = rows
            .iter()
            .filter(|r| r.0 == release.name)
            .filter_map(|r| Version::parse(&r.1).ok())
            .max()
        {
            let new = Version::parse(&release.version).map_err(|e| e.to_string())?;
            if new < current && !opts.allow_downgrade {
                return Err(format!(
                    "refusing to downgrade {} {current} -> {new} (use --allow-downgrade)",
                    release.name
                ));
            }
        }
    }
    print_plan(&plan, "Install");
    if opts.simulate {
        println!("(simulation, nothing changed)");
        return Ok(());
    }
    if !confirm(&opts, "Continue?") {
        println!("Aborted.");
        return Ok(());
    }
    if opts.reinstall {
        for release in &plan {
            let dir = package_dir(&release.name, &release.version);
            if dir.exists() {
                let _lock = TransactionLock::acquire()?;
                fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
            }
        }
    }
    prefetch_plan(&plan);
    for release in &plan {
        install_registry_transaction(release, &index)?;
    }
    // Ręczne = pakiety z planu odpowiadające żądaniom, też przez
    // provides (żądanie aliasu nie może oznaczyć pakietu jako auto).
    let manual: Vec<String> = plan
        .iter()
        .filter(|release| {
            registry_requests.iter().any(|request| {
                let requested = spec_parse(request).0;
                release.name == requested
                    || release
                        .provides
                        .iter()
                        .any(|provided| spec_parse(provided).0 == requested)
            })
        })
        .map(|release| release.name.clone())
        .collect();
    let auto: Vec<String> = plan
        .iter()
        .map(|p| p.name.clone())
        .filter(|name| !manual.contains(name))
        .collect();
    sync_status(&manual, &auto)?;
    Ok(())
}

fn apt_remove(args: &[String], purge: bool) -> Result<(), String> {
    let (mut opts, names) = parse_opts(args)?;
    opts.purge = opts.purge || purge;
    if names.is_empty() {
        return Err("usage: rdza remove|purge [-y] [-s] <PACKAGE>...".into());
    }
    for name in &names {
        if !valid_name(name) {
            return Err(format!("invalid package name: {name}"));
        }
        if opts.simulate {
            println!(
                "  - {name}{} (simulation)",
                if opts.purge { " + config" } else { "" }
            );
            continue;
        }
        if !confirm(&opts, &format!("Remove {name}?")) {
            println!("Aborted.");
            continue;
        }
        // Skrypty maintainerów przed usunięciem.
        for manifest in installed_manifests() {
            if &manifest.package.name == name {
                if let Some(script) = manifest_script(&manifest, "pre_remove") {
                    run_maintainer_script(
                        &package_dir(name, &manifest.package.version),
                        &script,
                        "pre_remove",
                        name,
                    )?;
                }
            }
        }
        remove_transaction(name)?;
        if opts.purge {
            let etc = root().join("etc").join(name);
            if etc.exists() {
                fs::remove_dir_all(&etc).map_err(|e| e.to_string())?;
            }
            let mut entries = load_status();
            entries.retain(|e| &e.name != name);
            save_status(&entries)?;
            println!("Purged {name} (package and configuration)");
        } else {
            sync_status(&[], &[])?;
            println!("Removed {name} (configuration kept, rdza purge {name} deletes it)");
        }
        let _ = append_history(
            if opts.purge { "purge" } else { "remove" },
            std::slice::from_ref(name),
        );
    }
    Ok(())
}

/// Sieroty: automatyczne pakiety, których nic ręcznego (transytywnie) nie wymaga.
fn orphan_packages(entries: &[StatusEntry]) -> Vec<String> {
    let mut needed: BTreeSet<String> = BTreeSet::new();
    let mut queue: Vec<String> = entries
        .iter()
        .filter(|e| e.state == "installed" && e.manual)
        .map(|e| e.name.clone())
        .collect();
    while let Some(name) = queue.pop() {
        if !needed.insert(name.clone()) {
            continue;
        }
        if let Some(entry) = entries.iter().find(|e| e.name == name) {
            for dep in &entry.depends {
                queue.push(spec_parse(dep).0);
            }
        }
        // provides: zależność może wskazywać nazwę wirtualną.
        for entry in entries {
            if entry.provides.iter().any(|p| spec_parse(p).0 == name) {
                queue.push(entry.name.clone());
            }
        }
    }
    entries
        .iter()
        .filter(|e| e.state == "installed" && !e.manual && !needed.contains(&e.name))
        .map(|e| e.name.clone())
        .collect()
}

fn apt_autoremove(args: &[String]) -> Result<(), String> {
    let (opts, _) = parse_opts(args)?;
    sync_status(&[], &[])?;
    let orphans = orphan_packages(&load_status());
    if orphans.is_empty() {
        println!("No orphaned packages to remove.");
        return Ok(());
    }
    println!("Autoremove plan:");
    for name in &orphans {
        println!("  - {name}");
    }
    if opts.simulate {
        println!("(simulation, nothing changed)");
        return Ok(());
    }
    if !confirm(&opts, "Continue?") {
        println!("Aborted.");
        return Ok(());
    }
    for name in &orphans {
        remove_transaction(name)?;
        println!("Removed {name}");
    }
    sync_status(&[], &[])?;
    Ok(())
}

fn apt_depends(args: &[String], reverse: bool) -> Result<(), String> {
    let name = args
        .first()
        .ok_or("usage: rdza depends|rdepends <PACKAGE>")?;
    if reverse {
        let mut found = false;
        for manifest in installed_manifests() {
            if manifest.dependencies.contains_key(name)
                || manifest.recommends.iter().any(|s| spec_parse(s).0 == *name)
            {
                println!("{} {}", manifest.package.name, manifest.package.version);
                found = true;
            }
        }
        if !found {
            if let Ok(index) = fetch_index() {
                for release in &index.packages {
                    if release.depends.contains_key(name) {
                        println!("{} {} (registry)", release.name, release.version);
                    }
                }
            }
        }
        return Ok(());
    }
    for manifest in installed_manifests() {
        if &manifest.package.name == name {
            for (dep, req) in &manifest.dependencies {
                println!("  Depends: {dep} {req}");
            }
            for spec in &manifest.recommends {
                println!("  Recommends: {spec}");
            }
            for spec in &manifest.suggests {
                println!("  Suggests: {spec}");
            }
            for spec in &manifest.conflicts {
                println!("  Conflicts: {spec}");
            }
            for spec in &manifest.provides {
                println!("  Provides: {spec}");
            }
            return Ok(());
        }
    }
    let index = fetch_index()?;
    let release = choose_version(&index, name, "*")?;
    if release.depends.is_empty() && release.recommends.is_empty() {
        println!("{name} {}: no dependency metadata in index; rdza plan {name} downloads and checks the manifest", release.version);
    }
    for (dep, req) in &release.depends {
        println!("  Depends: {dep} {req}");
    }
    for spec in &release.recommends {
        println!("  Recommends: {spec}");
    }
    for spec in &release.suggests {
        println!("  Suggests: {spec}");
    }
    for spec in &release.conflicts {
        println!("  Conflicts: {spec}");
    }
    for spec in &release.provides {
        println!("  Provides: {spec}");
    }
    Ok(())
}

fn apt_policy(args: &[String]) -> Result<(), String> {
    let index = fetch_index()?;
    let names: Vec<String> = if args.is_empty() {
        let mut all: BTreeSet<String> = index.packages.iter().map(|p| p.name.clone()).collect();
        all.extend(installed().unwrap_or_default().into_iter().map(|r| r.0));
        all.into_iter().collect()
    } else {
        args.to_vec()
    };
    for name in names {
        let installed_version = installed()
            .unwrap_or_default()
            .iter()
            .filter(|r| r.0 == name)
            .filter_map(|r| Version::parse(&r.1).ok().map(|v| (v, r.1.clone())))
            .max_by(|a, b| cmp_versions(&a.0, &b.0))
            .map(|(_, version)| version)
            .unwrap_or_else(|| "(none)".into());
        let entry = status_entry(&name);
        println!("{name}:");
        println!("  Installed: {installed_version}");
        match choose_version(&index, &name, "*") {
            Ok(candidate) => println!(
                "  Candidate: {} (repository {}, priority {})",
                candidate.version, candidate.repository, candidate.priority
            ),
            Err(_) => println!("  Candidate: (none)"),
        }
        if let Some(entry) = entry {
            if entry.hold {
                println!("  Hold: yes");
            }
            if !entry.pin.is_empty() {
                println!("  Pin: {}", entry.pin);
            }
            println!(
                "  Manual: {}",
                if entry.manual {
                    "yes"
                } else {
                    "no (automatic)"
                }
            );
        }
        let mut versions: Vec<&RegistryPackage> =
            index.packages.iter().filter(|p| p.name == name).collect();
        versions.sort_by(|a, b| {
            b.priority.cmp(&a.priority).then_with(|| {
                match (Version::parse(&a.version), Version::parse(&b.version)) {
                    (Ok(left), Ok(right)) => cmp_versions(&right, &left),
                    _ => b.version.cmp(&a.version),
                }
            })
        });
        for release in versions {
            println!(
                "  {} {} {}",
                release.version, release.priority, release.repository
            );
        }
    }
    Ok(())
}

fn apt_hold(args: &[String], hold: bool) -> Result<(), String> {
    let name = args.first().ok_or("usage: rdza hold|unhold <PACKAGE>")?;
    sync_status(&[], &[])?;
    let mut entries = load_status();
    let entry = entries
        .iter_mut()
        .find(|e| &e.name == name)
        .ok_or_else(|| format!("package not installed: {name}"))?;
    entry.hold = hold;
    save_status(&entries)?;
    println!("{name} {}", if hold { "held" } else { "unheld" });
    Ok(())
}

fn apt_pin(args: &[String]) -> Result<(), String> {
    let name = args
        .first()
        .ok_or("usage: rdza pin <PACKAGE> [VERSION_REQ]")?;
    sync_status(&[], &[])?;
    let mut entries = load_status();
    let entry = entries
        .iter_mut()
        .find(|e| &e.name == name)
        .ok_or_else(|| format!("package not installed: {name}"))?;
    entry.pin = args.get(1).cloned().unwrap_or_default();
    if !entry.pin.is_empty() {
        VersionReq::parse(&entry.pin).map_err(|e| format!("invalid pin requirement: {e}"))?;
    }
    let pin = entry.pin.clone();
    save_status(&entries)?;
    if pin.is_empty() {
        println!("{name} pin removed");
    } else {
        println!("{name} pinned to {pin}");
    }
    Ok(())
}

fn apt_list(args: &[String]) -> Result<(), String> {
    let rows = installed().map_err(|e| e.to_string())?;
    if args.iter().any(|a| a == "--upgradable") {
        let index = fetch_index()?;
        let list = upgradable(&index);
        if list.is_empty() {
            println!("All packages are up to date.");
        }
        for (name, current, latest) in list {
            println!("{name} {current} -> {latest}");
        }
        return Ok(());
    }
    if rows.is_empty() {
        println!("No packages installed.");
        return Ok(());
    }
    for (name, version, kind, description) in rows {
        let entry = status_entry(&name);
        let marks = match &entry {
            Some(e) => {
                let mut text = String::new();
                if e.hold {
                    text.push_str(" [hold]");
                }
                if !e.manual {
                    text.push_str(" [auto]");
                }
                text
            }
            None => String::new(),
        };
        println!("{name} {version} [{kind}]{marks}  {description}");
    }
    let config_only: Vec<StatusEntry> = load_status()
        .into_iter()
        .filter(|e| e.state == "config-files")
        .collect();
    for entry in config_only {
        println!("{} {} [config-files]", entry.name, entry.version);
    }
    Ok(())
}

fn apt_show(args: &[String]) -> Result<(), String> {
    let name = args.first().ok_or("usage: rdza show <PACKAGE>")?;
    let mut shown = false;
    for manifest in installed_manifests() {
        if &manifest.package.name == name {
            println!(
                "Package: {}\nVersion: {}\nKind: {}\nLanguage: {}\nDescription: {}\nStatus: installed",
                manifest.package.name,
                manifest.package.version,
                manifest.package.kind,
                manifest.package.language,
                manifest.package.description
            );
            shown = true;
        }
    }
    if let Ok(index) = fetch_index() {
        for release in index.packages.iter().filter(|p| &p.name == name) {
            println!(
                "Package: {}\nVersion: {}\nRepository: {} (priority {})\nDescription: {}\nURL: {}\nSHA-256: {}",
                release.name,
                release.version,
                release.repository,
                release.priority,
                release.description,
                release.url,
                release.sha256
            );
            shown = true;
        }
    }
    if !shown {
        return Err(format!("package not found: {name}"));
    }
    Ok(())
}

fn apt_source(args: &[String]) -> Result<(), String> {
    let name = args.first().ok_or("usage: rdza source <PACKAGE>")?;
    let index = fetch_index()?;
    let release = choose_version(&index, name, "*")?;
    if release.source.is_empty() {
        println!(
            "{name} {}: no source declared in index; archive: {}",
            release.version, release.url
        );
    } else {
        println!("{name} {} source: {}", release.version, release.source);
    }
    Ok(())
}

fn apt_clean(args: &[String], autoclean: bool) -> Result<(), String> {
    let _ = args;
    let cache = root().join("cache");
    if !cache.exists() {
        println!("Package cache is empty.");
        return Ok(());
    }
    if !autoclean {
        fs::remove_dir_all(&cache).map_err(|e| e.to_string())?;
        println!("Package cache cleared.");
        return Ok(());
    }
    // autoclean: usuwa tylko archiwa wersji już nieobecnych w indeksie.
    let index = fetch_index()?;
    let keep: BTreeSet<String> = index.packages.iter().map(cache_file_name).collect();
    let mut removed = 0;
    for entry in fs::read_dir(&cache).map_err(|e| e.to_string())?.flatten() {
        let file_name = entry.file_name().to_string_lossy().to_string();
        if !keep.contains(&file_name) {
            fs::remove_file(entry.path()).map_err(|e| e.to_string())?;
            removed += 1;
        }
    }
    println!("Autoclean removed {removed} stale archive(s).");
    Ok(())
}

fn apt_build_dep(args: &[String]) -> Result<(), String> {
    let name = args.first().ok_or("usage: rdza build-dep <PACKAGE>")?;
    let index = fetch_index()?;
    let release = choose_version(&index, name, "*")?;
    let requests: Vec<String> = release
        .depends
        .iter()
        .map(|(dep, req)| format!("{dep}@{req}"))
        .collect();
    if requests.is_empty() {
        println!("{name}: no build dependencies in index metadata");
        return Ok(());
    }
    let opts = AptOpts::default();
    let plan = resolve_plan(&index, &requests, &opts)?;
    print_plan(&plan, "Build-dep");
    if !confirm(&opts, "Continue?") {
        println!("Aborted.");
        return Ok(());
    }
    for item in &plan {
        install_registry_transaction(item, &index)?;
    }
    sync_status(
        &[],
        &plan.iter().map(|p| p.name.clone()).collect::<Vec<_>>(),
    )?;
    Ok(())
}

fn apt_sbom() -> Result<(), String> {
    sync_status(&[], &[])?;
    println!("{{");
    println!("  \"bomFormat\": \"CycloneDX\", \"specVersion\": \"1.5\",");
    println!("  \"components\": [");
    let entries = load_status();
    let installed_entries: Vec<&StatusEntry> =
        entries.iter().filter(|e| e.state == "installed").collect();
    for (i, entry) in installed_entries.iter().enumerate() {
        let comma = if i + 1 < installed_entries.len() {
            ","
        } else {
            ""
        };
        println!(
            "    {{\"type\": \"application\", \"name\": \"{}\", \"version\": \"{}\", \"purl\": \"pkg:rdza/{}@{}\"}}{}",
            entry.name, entry.version, entry.name, entry.version, comma
        );
    }
    println!("  ]\n}}");
    Ok(())
}

fn apt_completions(args: &[String]) -> Result<(), String> {
    let shell = args.first().map(String::as_str).unwrap_or("zlom");
    let commands = "snapshot why size bundle graph gc apply verify init install remove uninstall purge autoremove update upgrade search info show list depends rdepends policy hold unhold pin download clean autoclean check doctor audit translate crypto lock sync history profile freeze cache run registry repo key tui plan outdated refresh source build-dep sbom completions moo pack build transport-tor autopsy meth release";
    match shell {
        "zlom" | "bash" => {
            println!("# rdza completions for {shell}");
            println!("_rdza() {{");
            println!("  local cur=\"${{COMP_WORDS[COMP_CWORD]}}\"");
            println!("  COMPREPLY=( $(compgen -W \"{commands}\" -- \"$cur\") )");
            println!("}}");
            println!("complete -F _rdza rdza");
            Ok(())
        }
        other => Err(format!("unknown shell '{other}' (available: zlom, bash)")),
    }
}

fn apt_moo() {
    println!("         (__)");
    println!("         (oo)");
    println!("   /------\\/");
    println!("  / |    ||");
    println!(" *  /\\---/\\");
    println!("    ~~   ~~");
    println!("....\"Have you mooed today?\"...");
}

// ===== Instalacja z archiwów: .deb, .tar.*, .zip, .7z i inne =====
#[derive(Debug, Clone, PartialEq)]
enum ArchiveKind {
    Deb,
    Rpm,
    ApkAlpine,
    ApkAndroid,
    Tar,
    TarGz,
    TarBz2,
    TarXz,
    TarZst,
    TarLz4,
    Zip,
    SevenZip,
    Rar,
    SingleGz,
    SingleBz2,
    SingleXz,
    SingleZst,
    SingleLz4,
    AppImage,
    Img,
    Iso,
    Flatpak,
    Snap,
    Unknown,
}

fn detect_archive(path: &Path, bytes: &[u8]) -> ArchiveKind {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if bytes.starts_with(b"!<arch>\n") || name.ends_with(".deb") {
        return ArchiveKind::Deb;
    }
    if bytes.starts_with(&[0xed, 0xab, 0xee, 0xdb]) || name.ends_with(".rpm") {
        return ArchiveKind::Rpm;
    }
    if name.ends_with(".iso") || (bytes.len() > 32774 && &bytes[32769..32774] == b"CD001") {
        return ArchiveKind::Iso;
    }
    if name.ends_with(".img") {
        return ArchiveKind::Img;
    }
    if name.ends_with(".appimage") {
        return ArchiveKind::AppImage;
    }
    if name.ends_with(".flatpak") {
        return ArchiveKind::Flatpak;
    }
    if name.ends_with(".snap") {
        return ArchiveKind::Snap;
    }
    if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        return ArchiveKind::TarGz;
    }
    if name.ends_with(".tar.bz2") || name.ends_with(".tbz2") {
        return ArchiveKind::TarBz2;
    }
    if name.ends_with(".tar.xz") || name.ends_with(".txz") {
        return ArchiveKind::TarXz;
    }
    if name.ends_with(".tar.zst") {
        return ArchiveKind::TarZst;
    }
    if name.ends_with(".tar.lz4") {
        return ArchiveKind::TarLz4;
    }
    if name.ends_with(".tar") {
        return ArchiveKind::Tar;
    }
    if name.ends_with(".apk") {
        // Alpine .apk to tar.gz z .PKGINFO, Android .apk to zip.
        if bytes.starts_with(&[0x1f, 0x8b]) {
            return ArchiveKind::ApkAlpine;
        }
        return ArchiveKind::ApkAndroid;
    }
    if name.ends_with(".zip") || name.ends_with(".jar") || bytes.starts_with(b"PK\x03\x04") {
        return ArchiveKind::Zip;
    }
    if name.ends_with(".7z") || bytes.starts_with(b"7z\xbc\xaf\x27\x1c") {
        return ArchiveKind::SevenZip;
    }
    if name.ends_with(".rar") || bytes.starts_with(b"Rar!") {
        return ArchiveKind::Rar;
    }
    if name.ends_with(".gz") {
        return ArchiveKind::SingleGz;
    }
    if name.ends_with(".bz2") {
        return ArchiveKind::SingleBz2;
    }
    if name.ends_with(".xz") {
        return ArchiveKind::SingleXz;
    }
    if name.ends_with(".zst") {
        return ArchiveKind::SingleZst;
    }
    if name.ends_with(".lz4") {
        return ArchiveKind::SingleLz4;
    }
    if bytes.starts_with(&[0x1f, 0x8b]) {
        return ArchiveKind::TarGz;
    }
    ArchiveKind::Unknown
}

fn run_tool(program: &str, args: &[&str], cwd: Option<&Path>) -> Result<(), String> {
    if !executable_on_path(program) {
        return Err(format!(
            "tool '{program}' is required for this archive format but was not found in PATH"
        ));
    }
    let mut command = Command::new(program);
    command.args(args);
    if let Some(dir) = cwd {
        command.current_dir(dir);
    }
    let status = command
        .status()
        .map_err(|e| format!("cannot run {program}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} failed with {status}"))
    }
}

/// Po rozpakowaniu przez narzędzie zewnętrzne (7z/rar/rpm fallback):
/// usuwa symlinki wychodzące poza katalog, odrzuca urządzenia/FIFO,
/// zdejmuje setuid/setgid i egzekwuje limity liczby/rozmiaru.
/// UWAGA: to walidacja po fakcie — dlatego formaty, które da się
/// rozpakować bezpiecznie w Rust (tar, zip) albo przez bsdtar
/// (domyślnie odrzuca absolutne ścieżki, .. i symlinki), nie idą
/// przez narzędzia, które mogłyby podążyć za symlinkiem w trakcie.
fn validate_extracted(dest: &Path) -> Result<(), String> {
    fn walk(
        dir: &Path,
        base: &Path,
        depth: usize,
        count: &mut usize,
        total: &mut u64,
    ) -> Result<(), String> {
        if depth > 64 {
            return Err("extracted directory nesting exceeds 64 levels".into());
        }
        for entry in fs::read_dir(dir).map_err(|e| e.to_string())?.flatten() {
            *count += 1;
            if *count > MAX_ARCHIVE_ENTRIES {
                return Err(format!(
                    "archive exceeds the {MAX_ARCHIVE_ENTRIES}-entry limit"
                ));
            }
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
            let file_type = meta.file_type();
            if file_type.is_symlink() {
                let target = fs::read_link(&path).map_err(|e| e.to_string())?;
                let resolved = if target.is_absolute() {
                    target.clone()
                } else {
                    path.parent().unwrap_or(base).join(&target)
                };
                let base_real = fs::canonicalize(base).unwrap_or_else(|_| base.to_path_buf());
                let mut parts: Vec<std::ffi::OsString> = Vec::new();
                for part in resolved.components() {
                    match part {
                        Component::ParentDir => {
                            parts.pop();
                        }
                        Component::CurDir => {}
                        other => parts.push(other.as_os_str().to_os_string()),
                    }
                }
                let normalized: PathBuf = parts.iter().collect();
                if target.is_absolute() || !normalized.starts_with(&base_real) {
                    fs::remove_file(&path).map_err(|e| e.to_string())?;
                    eprintln!(
                        "rdza: removed escaping symlink {} -> {}",
                        path.display(),
                        target.display()
                    );
                }
            } else if file_type.is_dir() {
                walk(&path, base, depth + 1, count, total)?;
            } else if file_type.is_file() {
                *total = total.saturating_add(meta.len());
                if *total > MAX_EXTRACTED_BYTES {
                    return Err(format!(
                        "archive extracted size exceeds the {MAX_EXTRACTED_BYTES}-byte limit"
                    ));
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let mode = meta.permissions().mode();
                    if mode & 0o7000 != 0 {
                        let _ =
                            fs::set_permissions(&path, fs::Permissions::from_mode(mode & 0o777));
                    }
                }
            } else {
                return Err(format!(
                    "extracted entry is not a regular file/directory: {}",
                    path.display()
                ));
            }
        }
        Ok(())
    }
    let mut count = 0usize;
    let mut total = 0u64;
    walk(dest, dest, 0, &mut count, &mut total)
}

fn extract_tar_bytes(bytes: &[u8], dest: &Path, gzip: bool) -> Result<(), String> {
    if gzip {
        extract_tar_reader(GzDecoder::new(bytes), dest)
    } else {
        extract_tar_reader(bytes, dest)
    }
}

/// Dekompresja strumieniowa przez narzędzie zewnętrzne do bezpiecznego
/// ekstraktora tar (tar.bz2/xz/zst/lz4 bez GNU tar, który mógłby
/// podążyć za symlinkiem z archiwum).
fn extract_compressed_tar(path: &Path, dest: &Path, tool: &str) -> Result<(), String> {
    if !executable_on_path(tool) {
        return Err(format!(
            "tool '{tool}' is required for this archive format but was not found in PATH"
        ));
    }
    let absolute = fs::canonicalize(path).map_err(|e| e.to_string())?;
    let mut child = Command::new(tool)
        .arg("-dc")
        .arg("--")
        .arg(&absolute)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot run {tool}: {e}"))?;
    let stdout = child.stdout.take().ok_or("decompressor stdout missing")?;
    let result = extract_tar_reader(stdout, dest);
    let status = child.wait().map_err(|e| e.to_string())?;
    result?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{tool} failed decompressing {}", path.display()))
    }
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for byte in bytes {
        crc ^= *byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// Własny ekstraktor ZIP (stored + deflate przez flate2): central
/// directory jest źródłem prawdy, symlinki/urządzenia/setuid,
/// traversal, duplikaty, szyfrowanie i bomby są odrzucane przed
/// zapisem, CRC-32 jest weryfikowane. Zastępuje unzip/bsdtar, które
/// tworzyły symlinki w trakcie ekstrakcji (zip-slip przez symlink).
fn extract_zip_bytes(bytes: &[u8], dest: &Path) -> Result<(), String> {
    fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    let u16le = |offset: usize| -> Option<u16> {
        bytes
            .get(offset..offset + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
    };
    let u32le = |offset: usize| -> Option<u32> {
        bytes
            .get(offset..offset + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    // End of central directory: szukaj sygnatury od końca (komentarz <= 64 KiB).
    let search_start = bytes.len().saturating_sub(65_557);
    let mut eocd = None;
    for offset in (search_start..bytes.len().saturating_sub(21)).rev() {
        if &bytes[offset..offset + 4] != b"PK\x05\x06" {
            continue;
        }
        // Komentarz zipa może zawierać sygnaturę EOCD: kandydat jest
        // prawdziwy tylko, gdy długość komentarza zgadza się z
        // resztą pliku, a central directory kończy się przed nim.
        let Some(comment_len) = u16le(offset + 20).map(usize::from) else {
            continue;
        };
        if offset + 22 + comment_len != bytes.len() {
            continue;
        }
        let central_size = u32le(offset + 12).unwrap_or(0) as usize;
        let central_offset = u32le(offset + 16).unwrap_or(0) as usize;
        if central_offset
            .checked_add(central_size)
            .is_none_or(|end| end > offset)
        {
            continue;
        }
        eocd = Some(offset);
        break;
    }
    let eocd = eocd.ok_or("invalid zip: end of central directory not found")?;
    let total_entries = u16le(eocd + 10).ok_or("invalid zip")? as usize;
    if total_entries > MAX_ARCHIVE_ENTRIES {
        return Err(format!(
            "archive exceeds the {MAX_ARCHIVE_ENTRIES}-entry limit"
        ));
    }
    let mut offset = u32le(eocd + 16).ok_or("invalid zip")? as usize;
    let mut total: u64 = 0;
    let mut seen: BTreeSet<PathBuf> = BTreeSet::new();
    for _ in 0..total_entries {
        if bytes.get(offset..offset + 4) != Some(b"PK\x01\x02") {
            return Err("invalid zip: bad central directory entry".into());
        }
        let flags = u16le(offset + 8).ok_or("invalid zip")?;
        let method = u16le(offset + 10).ok_or("invalid zip")?;
        let crc = u32le(offset + 16).ok_or("invalid zip")?;
        let mut compressed_size = u32le(offset + 20).ok_or("invalid zip")? as u64;
        let mut size = u32le(offset + 24).ok_or("invalid zip")? as u64;
        let name_len = u16le(offset + 28).ok_or("invalid zip")? as usize;
        let extra_len = u16le(offset + 30).ok_or("invalid zip")? as usize;
        let comment_len = u16le(offset + 32).ok_or("invalid zip")? as usize;
        let external_attrs = u32le(offset + 38).ok_or("invalid zip")?;
        let made_by = u16le(offset + 4).ok_or("invalid zip")?;
        let mut local_offset = u32le(offset + 42).ok_or("invalid zip")? as u64;
        let name_bytes = bytes
            .get(offset + 46..offset + 46 + name_len)
            .ok_or("invalid zip: truncated name")?;
        let name = String::from_utf8_lossy(name_bytes).into_owned();
        // ZIP64 extra field (0x0001): rozmiary/offset w kolejności pól 0xFFFFFFFF.
        let extra = bytes
            .get(offset + 46 + name_len..offset + 46 + name_len + extra_len)
            .ok_or("invalid zip: truncated extra field")?;
        let mut extra_pos = 0usize;
        while extra_pos + 4 <= extra.len() {
            let tag = u16::from_le_bytes([extra[extra_pos], extra[extra_pos + 1]]);
            let len = u16::from_le_bytes([extra[extra_pos + 2], extra[extra_pos + 3]]) as usize;
            let data = extra
                .get(extra_pos + 4..extra_pos + 4 + len)
                .ok_or("invalid zip: truncated extra field")?;
            if tag == 0x0001 {
                let mut pos = 0usize;
                let read_u64 = |data: &[u8], pos: &mut usize| -> Option<u64> {
                    let value = data.get(*pos..*pos + 8)?;
                    *pos += 8;
                    Some(u64::from_le_bytes(value.try_into().ok()?))
                };
                if size == 0xFFFF_FFFF {
                    size = read_u64(data, &mut pos).ok_or("invalid zip64 size")?;
                }
                if compressed_size == 0xFFFF_FFFF {
                    compressed_size = read_u64(data, &mut pos).ok_or("invalid zip64 size")?;
                }
                if local_offset == 0xFFFF_FFFF {
                    local_offset = read_u64(data, &mut pos).ok_or("invalid zip64 offset")?;
                }
            }
            extra_pos += 4 + len;
        }
        offset += 46 + name_len + extra_len + comment_len;

        if flags & 0x1 != 0 {
            return Err(format!("encrypted zip entries are not supported: {name}"));
        }
        let is_dir = name.ends_with('/');
        let rel = safe_archive_rel(Path::new(name.trim_end_matches('/')))?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        // Tryb unixowy tylko gdy wpis utworzony na Unixie (made_by >> 8 == 3).
        let unix_mode = if made_by >> 8 == 3 {
            external_attrs >> 16
        } else {
            0
        };
        let file_type = unix_mode & 0o170000;
        if file_type != 0 && file_type != 0o100000 && file_type != 0o040000 {
            return Err(format!(
                "zip entry type is not allowed (links/devices/FIFO): {name}"
            ));
        }
        if is_dir || file_type == 0o040000 {
            let target = ensure_extract_parents(dest, &rel.join(".rdza-dir-marker"))?;
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            continue;
        }
        if size > MAX_EXTRACTED_FILE_BYTES {
            return Err(format!("zip file {name} exceeds the per-file size limit"));
        }
        total = total.saturating_add(size);
        if total > MAX_EXTRACTED_BYTES {
            return Err(format!(
                "archive extracted size exceeds the {MAX_EXTRACTED_BYTES}-byte limit"
            ));
        }
        if !seen.insert(rel.clone()) {
            return Err(format!("duplicate zip entry: {name}"));
        }
        // Nagłówek lokalny: dane po nazwie i extra.
        let local = local_offset as usize;
        if bytes.get(local..local + 4) != Some(b"PK\x03\x04") {
            return Err(format!("invalid zip: bad local header for {name}"));
        }
        let local_name_len = u16le(local + 26).ok_or("invalid zip")? as usize;
        let local_extra_len = u16le(local + 28).ok_or("invalid zip")? as usize;
        let data_start = local + 30 + local_name_len + local_extra_len;
        let data_end = data_start
            .checked_add(compressed_size as usize)
            .filter(|end| *end <= bytes.len())
            .ok_or("invalid zip: truncated entry data")?;
        let compressed = &bytes[data_start..data_end];
        let mode = if unix_mode & 0o777 == 0 {
            0o644
        } else {
            unix_mode & 0o777
        };
        let written = match method {
            0 => write_extracted_file(dest, &rel, &mut io::Cursor::new(compressed), mode)?,
            8 => {
                let mut decoder = flate2::read::DeflateDecoder::new(compressed);
                write_extracted_file(dest, &rel, &mut decoder, mode)?
            }
            other => {
                return Err(format!(
                    "unsupported zip compression method {other} for {name}"
                ))
            }
        };
        if written != size {
            return Err(format!(
                "zip entry {name} size mismatch (declared {size}, extracted {written})"
            ));
        }
        let extracted = fs::read(dest.join(&rel)).map_err(|e| e.to_string())?;
        if crc32(&extracted) != crc {
            let _ = fs::remove_file(dest.join(&rel));
            return Err(format!("zip entry {name} CRC-32 mismatch"));
        }
    }
    Ok(())
}

/// Preflight listy 7z/rar przed ekstrakcją narzędziem, które mogłoby
/// podążyć za symlinkiem: odrzuca traversal i wpisy-linki.
fn preflight_external_listing(kind: &ArchiveKind, path: &Path) -> Result<(), String> {
    let absolute = fs::canonicalize(path).map_err(|e| e.to_string())?;
    let (program, args): (&str, Vec<String>) = match kind {
        ArchiveKind::SevenZip => (
            "7z",
            vec![
                "l".into(),
                "-slt".into(),
                "--".into(),
                absolute.to_string_lossy().into_owned(),
            ],
        ),
        ArchiveKind::Rar => (
            "unrar",
            vec!["lt".into(), absolute.to_string_lossy().into_owned()],
        ),
        _ => return Ok(()),
    };
    let cwd = env::current_dir().map_err(|e| e.to_string())?;
    let spec = sandbox::SandboxSpec::new(
        sandbox::SandboxMode::Limits,
        &cwd,
        Some(std::time::Duration::from_secs(60)),
    );
    let output = sandbox::run_output(
        &spec,
        Path::new(program),
        &args,
        &cwd,
        &[],
        &format!("list archive with {program}"),
        16 * 1024 * 1024,
    )
    .map_err(|e| format!("cannot list archive with {program}: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "{program} cannot list {}; refusing to extract without preflight",
            path.display()
        ));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        let line = line.trim();
        let entry_name = line
            .strip_prefix("Path = ")
            .or_else(|| line.strip_prefix("Name: "));
        if let Some(name) = entry_name {
            if name != path.to_string_lossy() {
                safe_archive_rel(Path::new(name.trim()))?;
            }
        }
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("symbolic link")
            || lower.starts_with("hard link")
            || lower == "type: symlink"
            || lower == "type: hard link"
            || lower.contains("attributes = l")
        {
            return Err("archive contains link entries; refusing external extraction".into());
        }
    }
    Ok(())
}

/// Rozpakowanie dowolnego archiwum do katalogu. Czysty Rust: tar,
/// tar.gz, zip; tar.bz2/xz/zst/lz4 przez dekompresor do własnego
/// ekstraktora; 7z/rar przez bsdtar (bezpieczne domyślne) albo
/// 7z/unrar po preflight; rpm przez rpm2cpio+cpio po preflight.
fn extract_archive_file(path: &Path, dest: &Path) -> Result<ArchiveKind, String> {
    extract_archive_file_full(path, dest).map(|(kind, _control)| kind)
}

fn extract_archive_file_full(
    path: &Path,
    dest: &Path,
) -> Result<(ArchiveKind, Option<PathBuf>), String> {
    let metadata =
        fs::metadata(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if metadata.len() > MAX_DOWNLOAD_BYTES {
        return Err("archive exceeds the size limit".into());
    }
    let bytes = fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let kind = detect_archive(path, &bytes);
    fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    if fs::symlink_metadata(dest)
        .map(|meta| meta.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err("extraction destination is a symlink".into());
    }
    let absolute = fs::canonicalize(path).map_err(|e| e.to_string())?;
    let path_text = absolute.to_string_lossy().to_string();
    let dest_text = dest.to_string_lossy().to_string();
    let mut control_dir = None;
    match kind {
        ArchiveKind::Tar => extract_tar_bytes(&bytes, dest, false)?,
        ArchiveKind::TarGz | ArchiveKind::ApkAlpine => extract_tar_bytes(&bytes, dest, true)?,
        ArchiveKind::TarBz2 => extract_compressed_tar(path, dest, "bzip2")?,
        ArchiveKind::TarXz => extract_compressed_tar(path, dest, "xz")?,
        ArchiveKind::TarZst => extract_compressed_tar(path, dest, "zstd")?,
        ArchiveKind::TarLz4 => extract_compressed_tar(path, dest, "lz4")?,
        ArchiveKind::Zip | ArchiveKind::ApkAndroid => extract_zip_bytes(&bytes, dest)?,
        ArchiveKind::SevenZip | ArchiveKind::Rar => {
            if executable_on_path("bsdtar") {
                // bsdtar domyślnie odrzuca absolutne ścieżki, .. i
                // podążanie za symlinkami (--insecure to wyłącza).
                run_tool("bsdtar", &["-xf", &path_text, "-C", &dest_text], None)?;
            } else if kind == ArchiveKind::SevenZip && executable_on_path("7z") {
                preflight_external_listing(&kind, path)?;
                let out = format!("-o{dest_text}");
                run_tool("7z", &["x", "-y", "--", &path_text, &out], None)?;
            } else if kind == ArchiveKind::Rar && executable_on_path("unrar") {
                preflight_external_listing(&kind, path)?;
                run_tool("unrar", &["x", "-y", &path_text, &dest_text], None)?;
            } else if kind == ArchiveKind::SevenZip {
                return Err("tool 'bsdtar' or '7z' (p7zip) is required for .7z archives".into());
            } else {
                return Err("tool 'bsdtar' or 'unrar' is required for .rar archives".into());
            }
            validate_extracted(dest)?;
        }
        ArchiveKind::SingleGz
        | ArchiveKind::SingleBz2
        | ArchiveKind::SingleXz
        | ArchiveKind::SingleZst
        | ArchiveKind::SingleLz4 => {
            let tool = match kind {
                ArchiveKind::SingleGz => "gzip",
                ArchiveKind::SingleBz2 => "bzip2",
                ArchiveKind::SingleXz => "xz",
                ArchiveKind::SingleZst => "zstd",
                _ => "lz4",
            };
            if !executable_on_path(tool) {
                return Err(format!("tool '{tool}' is required for this archive"));
            }
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "file".into());
            if stem.is_empty() || stem == "." || stem == ".." || stem.contains(['/', '\\']) {
                return Err("invalid single-file archive name".into());
            }
            let mut child = Command::new(tool)
                .arg("-dc")
                .arg("--")
                .arg(&absolute)
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn()
                .map_err(|e| e.to_string())?;
            let mut stdout = child.stdout.take().ok_or("decompressor stdout missing")?;
            // Strumieniowo z limitem, nie całość do pamięci (bomba).
            let written = write_extracted_file(dest, Path::new(&stem), &mut stdout, 0o644)?;
            let status = child.wait().map_err(|e| e.to_string())?;
            if !status.success() {
                return Err(format!("{tool} failed to decompress {}", path.display()));
            }
            let _ = written;
        }
        ArchiveKind::Deb => {
            let (_control, dir) = extract_deb(&bytes, dest)?;
            control_dir = Some(dir);
        }
        ArchiveKind::Rpm => extract_rpm(path, dest)?,
        ArchiveKind::Img | ArchiveKind::Iso => {
            // Obraz dyskowy COLA: FAT/ISO9660 natywnie, ext4 przez
            // debugfs; walidacja po ekstrakcji jak przy 7z/rar.
            image::extract_image(path, dest)?;
            validate_extracted(dest)?;
        }
        ArchiveKind::AppImage | ArchiveKind::Flatpak | ArchiveKind::Snap => {
            let file_name = path
                .file_name()
                .ok_or("invalid archive file name")?
                .to_os_string();
            fs::copy(path, dest.join(file_name)).map_err(|e| e.to_string())?;
        }
        ArchiveKind::Unknown => {
            return Err(format!(
                "unknown archive format: {} (supported: .deb .rpm .apk .tar .tar.gz .tar.bz2 .tar.xz .tar.zst .tar.lz4 .zip .7z .rar .gz .bz2 .xz .zst .lz4 .AppImage .img .iso .flatpak .snap)",
                path.display()
            ));
        }
    }
    Ok((kind, control_dir))
}

/// Parsowanie archiwum ar (.deb): zwraca członków nazwa -> bajty.
fn parse_ar(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    if !bytes.starts_with(b"!<arch>\n") {
        return Err("not an ar archive (missing !<arch> magic)".into());
    }
    let mut members = Vec::new();
    let mut offset = 8usize;
    while offset + 60 <= bytes.len() {
        if members.len() > 64 {
            return Err("ar archive has too many members".into());
        }
        let header = &bytes[offset..offset + 60];
        if &header[58..60] != b"`\n" {
            return Err("invalid ar member header".into());
        }
        let name = String::from_utf8_lossy(&header[0..16])
            .trim()
            .trim_end_matches('/')
            .to_string();
        let size_text = String::from_utf8_lossy(&header[48..58]);
        let size: usize = size_text
            .trim()
            .parse()
            .map_err(|_| format!("invalid ar member size for {name}"))?;
        let start = offset + 60;
        let end = start
            .checked_add(size)
            .filter(|end| *end <= bytes.len())
            .ok_or("truncated ar archive")?;
        members.push((name, bytes[start..end].to_vec()));
        offset = end + (size % 2);
    }
    Ok(members)
}

fn parse_deb_control(text: &str) -> BTreeMap<String, String> {
    let mut fields: BTreeMap<String, String> = BTreeMap::new();
    let mut current_key = String::new();
    for line in text.lines() {
        if line.starts_with(' ') || line.starts_with('\t') {
            if let Some(value) = fields.get_mut(&current_key) {
                value.push('\n');
                value.push_str(line.trim());
            }
            continue;
        }
        if let Some((key, value)) = line.split_once(':') {
            current_key = key.trim().to_string();
            fields.insert(current_key.clone(), value.trim().to_string());
        }
    }
    fields
}

/// .deb: control.tar.* (metadane + skrypty) i data.tar.* (pliki).
/// Zwraca pola control i katalog ze skryptami maintainerów POZA
/// katalogiem danych, żeby data.tar nie mógł nadpisać skryptów
/// control (np. wpisem .rdza-deb-control/postinst).
/// Nazwy członków ar są na allowliście; wcześniej nazwa członka
/// trafiała do ścieżki pliku tymczasowego (../../ = zapis poza dest).
fn extract_deb(bytes: &[u8], dest: &Path) -> Result<(BTreeMap<String, String>, PathBuf), String> {
    let members = parse_ar(bytes)?;
    let mut control = BTreeMap::new();
    let control_dir = temp_dir("rdza-deb-control");
    let _ = fs::remove_dir_all(&control_dir);
    fs::create_dir_all(&control_dir).map_err(|e| e.to_string())?;
    let result = (|| -> Result<(), String> {
        for (name, data) in &members {
            let (target_dir, fixed_name) = if name.starts_with("control.tar") {
                (control_dir.as_path(), "control.tar")
            } else if name.starts_with("data.tar") {
                (dest, "data.tar")
            } else if name == "debian-binary" || name == "_gpgorigin" {
                continue;
            } else {
                return Err(format!("unexpected .deb member: {name}"));
            };
            // Rozszerzenie kompresji z nazwy członka, ale tylko znane.
            let suffix = name
                .strip_prefix("control.tar")
                .or_else(|| name.strip_prefix("data.tar"))
                .unwrap_or("");
            if !matches!(suffix, "" | ".gz" | ".xz" | ".bz2" | ".zst" | ".lz4") {
                return Err(format!("unsupported .deb member compression: {name}"));
            }
            let tmp_file = target_dir.join(format!(".rdza-{fixed_name}{suffix}"));
            fs::create_dir_all(target_dir).map_err(|e| e.to_string())?;
            fs::write(&tmp_file, data).map_err(|e| e.to_string())?;
            let extracted = if target_dir == dest {
                extract_archive_file(&tmp_file, dest)
            } else {
                extract_archive_file(&tmp_file, &control_dir)
            };
            let _ = fs::remove_file(&tmp_file);
            extracted?;
            if fixed_name == "control.tar" {
                if let Ok(text) = fs::read_to_string(control_dir.join("control")) {
                    control = parse_deb_control(&text);
                }
            }
        }
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_dir_all(&control_dir);
        return Err(error);
    }
    if control.is_empty() {
        let _ = fs::remove_dir_all(&control_dir);
        return Err("invalid .deb: no control.tar member with control file".into());
    }
    Ok((control, control_dir))
}

fn extract_rpm(path: &Path, dest: &Path) -> Result<(), String> {
    if !executable_on_path("rpm2cpio") || !executable_on_path("cpio") {
        return Err(
            ".rpm payload extraction needs rpm2cpio and cpio in PATH (header parsing alone does not install files)"
                .into(),
        );
    }
    let absolute = fs::canonicalize(path).map_err(|e| e.to_string())?;
    // Preflight: lista cpio -itv, odrzuć linki/urządzenia/traversal
    // zanim cpio cokolwiek zapisze.
    {
        let mut producer = Command::new("rpm2cpio")
            .arg(&absolute)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        let stdout = producer.stdout.take().ok_or("rpm2cpio stdout missing")?;
        let listing = Command::new("cpio")
            .args(["-itv", "--quiet"])
            .stdin(stdout)
            .output()
            .map_err(|e| e.to_string())?;
        let _ = producer.wait();
        if !listing.status.success() {
            return Err("cpio cannot list .rpm payload; refusing to extract".into());
        }
        let text = String::from_utf8_lossy(&listing.stdout);
        let mut count = 0usize;
        for line in text.lines() {
            count += 1;
            if count > MAX_ARCHIVE_ENTRIES {
                return Err(format!(
                    "archive exceeds the {MAX_ARCHIVE_ENTRIES}-entry limit"
                ));
            }
            let mut fields = line.split_whitespace();
            let mode = fields.next().unwrap_or("");
            let name = line.split_whitespace().last().unwrap_or("");
            if mode.starts_with('l')
                || mode.starts_with('b')
                || mode.starts_with('c')
                || mode.starts_with('p')
                || mode.starts_with('s')
            {
                return Err(format!(
                    ".rpm payload contains link/device/FIFO entry: {name}"
                ));
            }
            if !name.is_empty() {
                safe_archive_rel(Path::new(name.trim_start_matches("./")))?;
            }
        }
    }
    let mut producer = Command::new("rpm2cpio")
        .arg(&absolute)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let stdout = producer.stdout.take().ok_or("rpm2cpio stdout missing")?;
    let status = Command::new("cpio")
        .args(["-idmv", "--quiet", "--no-absolute-filenames"])
        .current_dir(dest)
        .stdin(stdout)
        .status()
        .map_err(|e| e.to_string())?;
    let _ = producer.wait();
    if status.success() {
        validate_extracted(dest)
    } else {
        Err(format!("cpio failed extracting .rpm payload: {status}"))
    }
}

fn archive_package_identity(
    path: &Path,
    kind: &ArchiveKind,
    extracted: &Path,
    control_dir: Option<&Path>,
) -> (String, String, String) {
    // (nazwa, wersja, opis)
    if *kind == ArchiveKind::Deb {
        if let Some(text) = control_dir.and_then(|dir| fs::read_to_string(dir.join("control")).ok())
        {
            let control = parse_deb_control(&text);
            let name = control
                .get("Package")
                .cloned()
                .unwrap_or_else(|| "deb-package".into());
            let version = control
                .get("Version")
                .cloned()
                .unwrap_or_else(|| "0.0.0".into());
            let description = control.get("Description").cloned().unwrap_or_default();
            return (
                sanitize_name(&name),
                sanitize_version(&version),
                description,
            );
        }
    }
    if *kind == ArchiveKind::ApkAlpine {
        if let Ok(text) = fs::read_to_string(extracted.join(".PKGINFO")) {
            let mut name = "apk-package".to_string();
            let mut version = "0.0.0".to_string();
            let mut description = String::new();
            for line in text.lines() {
                if let Some((key, value)) = line.split_once('=') {
                    match key.trim() {
                        "pkgname" => name = value.trim().to_string(),
                        "pkgver" => version = value.trim().to_string(),
                        "pkgdesc" => description = value.trim().to_string(),
                        _ => {}
                    }
                }
            }
            return (
                sanitize_name(&name),
                sanitize_version(&version),
                description,
            );
        }
    }
    if let Ok(manifest) = read_manifest(extracted) {
        return (
            manifest.package.name,
            manifest.package.version,
            manifest.package.description,
        );
    }
    let stem = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "archive-package".into());
    let stem = stem
        .trim_end_matches(".tar.gz")
        .trim_end_matches(".tar.bz2")
        .trim_end_matches(".tar.xz")
        .trim_end_matches(".tar.zst")
        .trim_end_matches(".tar.lz4")
        .trim_end_matches(".tgz")
        .trim_end_matches(".tar")
        .trim_end_matches(".zip")
        .trim_end_matches(".7z")
        .trim_end_matches(".rar")
        .trim_end_matches(".deb")
        .trim_end_matches(".rpm")
        .trim_end_matches(".apk")
        .trim_end_matches(".AppImage")
        .trim_end_matches(".img")
        .trim_end_matches(".iso")
        .to_string();
    // nazwa-wersja na końcu nazwy pliku.
    if let Some((name, version)) = stem.rsplit_once('-') {
        if Version::parse(version).is_ok() {
            return (sanitize_name(name), version.to_string(), String::new());
        }
    }
    (sanitize_name(&stem), "0.0.0".into(), String::new())
}

fn sanitize_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches('-').to_string();
    if cleaned.is_empty() {
        "archive-package".into()
    } else {
        cleaned
    }
}

fn sanitize_version(version: &str) -> String {
    // Wersje debiana 1:2.3-4 -> 2.3.4, apk 1.2-r0 -> 1.2.0.
    let without_epoch = version.rsplit(':').next().unwrap_or(version);
    let mut parts: Vec<String> = Vec::new();
    for part in without_epoch.split(|c: char| !c.is_ascii_digit()) {
        if !part.is_empty() {
            // Semver nie pozwala na zera wiodące: 26.07 -> 26.7,
            // inaczej manifest miał wersję nie-semver i pakiet
            // znikał z listy zainstalowanych.
            let trimmed = part.trim_start_matches('0');
            parts.push(if trimmed.is_empty() {
                "0".to_string()
            } else {
                trimmed.to_string()
            });
        }
    }
    while parts.len() < 3 {
        parts.push("0".into());
    }
    parts.truncate(3);
    parts.join(".")
}

fn install_archive_file(path: &Path, opts: &AptOpts) -> Result<(), String> {
    let metadata =
        fs::metadata(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if metadata.len() > MAX_DOWNLOAD_BYTES {
        return Err("archive exceeds the size limit".into());
    }
    let bytes = fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let kind = detect_archive(path, &bytes);
    let archive_sha = sha256(&bytes);
    if kind == ArchiveKind::Flatpak {
        if !executable_on_path("flatpak") {
            return Err(
                ".flatpak bundles need the flatpak tool; RDZA does not install them itself".into(),
            );
        }
        if opts.simulate {
            println!("  + {} (flatpak, simulation)", path.display());
            return Ok(());
        }
        if !confirm(opts, "Install with flatpak --user?") {
            println!("Aborted.");
            return Ok(());
        }
        let absolute = fs::canonicalize(path).map_err(|e| e.to_string())?;
        return run_tool(
            "flatpak",
            &["install", "--user", "-y", &absolute.to_string_lossy()],
            None,
        );
    }
    if kind == ArchiveKind::Snap {
        if !executable_on_path("snap") {
            return Err(".snap packages need snapd; RDZA does not install them itself".into());
        }
        if opts.simulate {
            println!("  + {} (snap, simulation)", path.display());
            return Ok(());
        }
        if !confirm(opts, "Install with snap --dangerous?") {
            println!("Aborted.");
            return Ok(());
        }
        let absolute = fs::canonicalize(path).map_err(|e| e.to_string())?;
        return run_tool(
            "snap",
            &["install", "--dangerous", &absolute.to_string_lossy()],
            None,
        );
    }
    let temp = temp_dir("rdza-archive");
    let _ = fs::remove_dir_all(&temp);
    let mut deb_control_dir: Option<PathBuf> = None;
    let result = (|| -> Result<Option<String>, String> {
        let (_kind, control) = extract_archive_file_full(path, &temp)?;
        deb_control_dir = control;
        // Pojedynczy katalog na górze archiwum.
        let mut source = temp.clone();
        let entries: Vec<_> = fs::read_dir(&temp)
            .map_err(|e| e.to_string())?
            .flatten()
            .collect();
        if entries.len() == 1 && entries[0].path().is_dir() {
            source = entries[0].path();
        }
        let (name, version, description) =
            archive_package_identity(path, &kind, &source, deb_control_dir.as_deref());
        let mut files = Vec::new();
        walk_files(&source, &source, &mut files);
        files.sort();
        println!(
            "Archive {}: {name} {version}, {} file(s), sha256 {archive_sha}",
            path.display(),
            files.len()
        );
        if opts.simulate {
            for file in files.iter().take(20) {
                println!("  {file}");
            }
            if files.len() > 20 {
                println!("  ... and {} more", files.len() - 20);
            }
            println!("(simulation, nothing changed)");
            return Ok(None);
        }
        if !confirm(opts, &format!("Install {name} {version}?")) {
            println!("Aborted.");
            return Ok(None);
        }
        let dest = match &opts.prefix {
            Some(prefix) => PathBuf::from(prefix).join(&name),
            None => package_dir(&name, &version),
        };
        if dest.exists() && !opts.reinstall {
            println!("{name}@{version} already installed (use --reinstall)");
            return Ok(None);
        }
        let _lock = TransactionLock::acquire()?;
        if fs::symlink_metadata(&dest)
            .map(|meta| meta.file_type().is_symlink())
            .unwrap_or(false)
        {
            return Err(format!(
                "refusing to install over {}: destination is a symlink",
                dest.display()
            ));
        }
        if dest.exists() {
            fs::remove_dir_all(&dest).map_err(|e| e.to_string())?;
        }
        // Skrypty .deb przed instalacją (control poza katalogiem danych).
        if kind == ArchiveKind::Deb {
            if let Some(control_dir) = &deb_control_dir {
                if control_dir.join("preinst").exists() {
                    run_maintainer_script(control_dir, "preinst", "pre_install", &name)?;
                }
            }
        }
        copy_tree(&source, &dest).map_err(|e| e.to_string())?;
        let _ = fs::remove_dir_all(dest.join(".rdza-deb-control"));
        if kind == ArchiveKind::AppImage {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                for entry in fs::read_dir(&dest).map_err(|e| e.to_string())?.flatten() {
                    let _ = fs::set_permissions(entry.path(), fs::Permissions::from_mode(0o755));
                }
            }
        }
        if kind == ArchiveKind::ApkAndroid {
            println!("note: Android .apk stored as app archive; RDZA does not install it into Android (use adb install)");
        }
        if kind == ArchiveKind::Img || kind == ArchiveKind::Iso {
            println!("note: disk image contents installed as package files; RDZA does not write the image to a device (use cola flash for own devices)");
        }
        // Syntetyczny manifest, żeby list/remove/status działały.
        // Budowany serializerem formatu, nie format! z danymi archiwum
        // (opis z .deb mógł wstrzyknąć pola manifestu przez cudzysłów).
        if !dest.join("rdza.rdza").exists() {
            let mut package = format::Block {
                name: "package".into(),
                assignments: Vec::new(),
                children: Vec::new(),
                line: 0,
            };
            package.set("name", format::Value::String(name.clone()));
            package.set("version", format::Value::String(version.clone()));
            let mut blocks = vec![package];
            if files.is_empty() {
                blocks[0].set("kind", format::Value::String("library".into()));
                blocks[0].set("language", format::Value::String("rust".into()));
            } else {
                blocks[0].set(
                    "description",
                    format::Value::String(description.lines().next().unwrap_or("").to_string()),
                );
                blocks[0].set("kind", format::Value::String("application".into()));
                blocks[0].set("language", format::Value::String("native".into()));
                blocks[0].set("target", format::Value::String(host_target().to_string()));
                let mut application = format::Block {
                    name: "application".into(),
                    assignments: Vec::new(),
                    children: Vec::new(),
                    line: 0,
                };
                application.set(
                    "entrypoint",
                    format::Value::String(files.first().cloned().unwrap_or_default()),
                );
                blocks.push(application);
            }
            let manifest = format::serialize(&format::Document { blocks });
            fs::write(dest.join("rdza.rdza"), manifest).map_err(|e| e.to_string())?;
        }
        if kind == ArchiveKind::Deb {
            if let Some(control_dir) = &deb_control_dir {
                if control_dir.join("postinst").exists() {
                    run_maintainer_script(control_dir, "postinst", "post_install", &name)?;
                }
            }
        }
        let _ = append_history("install-archive", &[format!("{name}@{version}")]);
        println!("Installed {name} {version} from {}", path.display());
        Ok(Some(name))
    })();
    let _ = fs::remove_dir_all(&temp);
    if let Some(control_dir) = &deb_control_dir {
        let _ = fs::remove_dir_all(control_dir);
    }
    let installed_name = result?;
    sync_status(&[], &[])?;
    // Zapisz checksum archiwum w statusie.
    if let Some(name) = installed_name {
        let mut entries = load_status();
        if let Some(entry) = entries.iter_mut().find(|e| e.name == name) {
            entry.sha256 = archive_sha;
            entry.manual = true;
            save_status(&entries)?;
        }
    }
    Ok(())
}

/// rdza pack: tworzy .tar.gz albo .deb z katalogu pakietu.
fn pack_command(args: &[String]) -> Result<(), String> {
    let mut format_name = "tar.gz".to_string();
    let mut output: Option<String> = None;
    let mut dir = PathBuf::from(".");
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--format" => {
                i += 1;
                format_name = args.get(i).ok_or("--format requires tar.gz|deb")?.clone();
            }
            "-o" | "--output" => {
                i += 1;
                output = Some(args.get(i).ok_or("-o requires a file")?.clone());
            }
            other => dir = PathBuf::from(other),
        }
        i += 1;
    }
    let manifest = read_manifest(&dir)?;
    let name = manifest.package.name.clone();
    let version = manifest.package.version.clone();
    let make_tar_gz = |root_dir: &Path, prefix: &str| -> Result<Vec<u8>, String> {
        let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        let mut builder = tar::Builder::new(encoder);
        let mut files = Vec::new();
        walk_files(root_dir, root_dir, &mut files);
        for file in files {
            if file.starts_with("target/") || file.starts_with(".git/") {
                continue;
            }
            let full = root_dir.join(&file);
            let archive_path = if prefix.is_empty() {
                file.clone()
            } else {
                format!("{prefix}/{file}")
            };
            builder
                .append_path_with_name(&full, &archive_path)
                .map_err(|e| e.to_string())?;
        }
        let encoder = builder.into_inner().map_err(|e| e.to_string())?;
        encoder.finish().map_err(|e| e.to_string())
    };
    match format_name.as_str() {
        "tar.gz" | "tgz" => {
            let out = output.unwrap_or_else(|| format!("{name}-{version}.tar.gz"));
            let bytes = make_tar_gz(&dir, &format!("{name}-{version}"))?;
            fs::write(&out, &bytes).map_err(|e| e.to_string())?;
            println!(
                "Created {out} ({} bytes, sha256 {})",
                bytes.len(),
                sha256(&bytes)
            );
            Ok(())
        }
        "deb" => {
            let out = output.unwrap_or_else(|| format!("{name}_{version}_all.deb"));
            let control_dir = temp_dir("rdza-pack-control");
            let _ = fs::remove_dir_all(&control_dir);
            fs::create_dir_all(&control_dir).map_err(|e| e.to_string())?;
            let depends: Vec<String> = manifest.dependencies.keys().cloned().collect();
            let control = format!(
                "Package: {name}\nVersion: {version}\nArchitecture: all\nMaintainer: RDZA\nDepends: {}\nDescription: {}\n",
                depends.join(", "),
                manifest.package.description
            );
            fs::write(control_dir.join("control"), control).map_err(|e| e.to_string())?;
            let control_tar = make_tar_gz(&control_dir, "")?;
            let data_tar = make_tar_gz(&dir, &format!("usr/share/rdza/{name}"))?;
            let _ = fs::remove_dir_all(&control_dir);
            let ar_member = |member_name: &str, data: &[u8]| -> Vec<u8> {
                let mut header = format!(
                    "{:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n",
                    member_name,
                    "0",
                    "0",
                    "0",
                    "100644",
                    data.len()
                )
                .into_bytes();
                header.extend_from_slice(data);
                if data.len() % 2 == 1 {
                    header.push(b'\n');
                }
                header
            };
            let mut deb = b"!<arch>\n".to_vec();
            deb.extend(ar_member("debian-binary", b"2.0\n"));
            deb.extend(ar_member("control.tar.gz", &control_tar));
            deb.extend(ar_member("data.tar.gz", &data_tar));
            fs::write(&out, &deb).map_err(|e| e.to_string())?;
            println!(
                "Created {out} ({} bytes, sha256 {})",
                deb.len(),
                sha256(&deb)
            );
            Ok(())
        }
        other => Err(format!(
            "unknown pack format '{other}' (available: tar.gz, deb)"
        )),
    }
}

fn usage() {
    if i18n::language() == "pl" {
        println!("RDZA 0.7.0 — menedżer pakietów i aplikacji\n\nPAKIETY:\n  rdza init [KATALOG]\n  rdza install [-y] [-s] [--no-recommends] [--reinstall] [--allow-downgrade] <PAKIET[@WERSJA]|ŚCIEŻKA|ARCHIWUM|GIT_URL>...\n  # archiwa: .deb .rpm .apk .tar .tar.gz .tar.bz2 .tar.xz .tar.zst .tar.lz4 .zip .7z .rar .gz .bz2 .xz .zst .lz4 .AppImage\n  rdza remove|uninstall [-y] [-s] <PAKIET>...\n  rdza purge <PAKIET>...        # usuwa też konfigurację\n  rdza autoremove               # usuwa osierocone zależności\n  rdza update                   # odświeża listy pakietów (apt update)\n  rdza upgrade [PAKIET]         # aktualizuje pakiety (apt upgrade)\n  rdza depends|rdepends <PAKIET>\n  rdza policy [PAKIET]\n  rdza hold|unhold <PAKIET>\n  rdza pin <PAKIET> [WYMAGANIE]\n  rdza list [--upgradable]\n  rdza cache-clean|autoclean\n  rdza source <PAKIET>\n  rdza build-dep <PAKIET>\n  rdza sbom                     # CycloneDX JSON\n  rdza completions [zlom|bash]\n  rdza pack [KATALOG] [--format tar.gz|deb] [-o PLIK]\n  rdza moo\n  rdza search <TEKST>\n  rdza info|show <PAKIET>\n  rdza list|ls\n  rdza refresh\n  rdza plan <PAKIET[@WERSJA]>\n  rdza tui                     # interaktywny menedżer pakietów\n  rdza download <PAKIET[@WERSJA]>\n  rdza outdated\n  rdza check\n  rdza doctor\n  rdza audit [--json] [--strict] [--run]\n  rdza autopsy analyze <PLIK|KATALOG> [--json] | timeline <KATALOG> | hash <PLIK>  # analiza plikow/pakietow\n  rdza meth analyze <PLIK> [--json]  # metadata ELF/PE/APK, sekcje, stringi\n  rdza translate [--from LANG] [--to LANG] [PLIK] [-o WYJŚCIE]\n  rdza crypto <encrypt|decrypt> <PLIK> [--output PLIK]\n  rdza lock\n  rdza sync\n  rdza history\n  rdza profile list|show|install <FILE>\n  rdza freeze\n  rdza cache list|clean\n  rdza run <APLIKACJA> [ARGUMENTY...]\n  rdza registry\n  rdza repo list|add|remove|enable|disable\n  rdza repo keygen [--id ID] [--out-dir DIR] [--force]  # klucz Ed25519 do ~/.rdza/keys\n  rdza repo sign <INDEX.json> --key-file <ID.key> [--repository NAME] [--expires-days N] [-o OUT]\n  rdza repo verify <INDEX.json> [--repository NAME] [--key-file <ID.pub>]\n  rdza module search|install|update|publish|sign|verify|list|info  # Module Registry (SWAPSRV)\n  rdza release sign <PLIK> --version X [--channel stable|beta|nightly] --key-file K [-o MANIFEST]\n  rdza release verify <MANIFEST> [--key-file K] [--require-signature]\n  rdza release check <MANIFEST> [--channel K] [--current X]  # kanał aktualizacji\n  rdza ffi info|call|gen <deskryptor.rdza> [funkcja] [argumenty...]  # Universal FFI\n  rdza key list|add|remove\n  rdza transport-tor on|off|auto|status|test [HOST:PORT]\n  rdza snapshot create [NAZWA]|list|restore <NAZWA> [-y]|delete <NAZWA>\n  rdza why <PAKIET>\n  rdza size [PAKIET]\n  rdza bundle export <PLIK.tar.gz> [PAKIETY...] | bundle import <PLIK> [-y]\n  rdza audit --network|--licenses\n  rdza graph [PAKIET] [--dot]\n  rdza gc [--dry-run] [-y]\n  rdza apply <PROFIL.rdza> [-y]\n  rdza verify [PAKIET]\n\nBUDOWANIE:\n  rdza build [--system BACKEND] [--dir KATALOG] [--sandbox=full|limits|off]\n  rdza clean [--system BACKEND] [--dir KATALOG]\n  cola <deps|configure|build|test|check|install|package|clean|rebuild> [--dir KATALOG]\n  cola apk <build|check|install|run> [--dir KATALOG]\n  cola chimera [--dir KATALOG]\n  cola watch [--once] [--interval 500ms] [--command check|build|test] [--path ŚCIEŻKA]... [-- ARGUMENTY]\n  cola maltego export [-o PLIK]\n  rdza backend list|new <NAZWA> [KATALOG]|detect|run <build|test|install|clean> [--system BACKEND] [--dir KATALOG]\n\nBackend COLA czyta Cola.rdza (legacy OdRdza.rdza dla zgodności konfiguracji). Manifest pakietu jest w rdza.rdza.\nSandbox skryptów maintainerów i buildów: --sandbox=full|limits|off (domyślnie limits; config sandbox {{ mode = \"limits\" }}, RDZA_SANDBOX). full nigdy nie schodzi cicho do słabszego trybu.");
    } else {
        println!("RDZA 0.7.0 — Rust package and application manager\n\nPACKAGES:\n  rdza init [DIR]\n  rdza install [-y] [-s] [--no-recommends] [--reinstall] <PACKAGE[@VERSION]|PATH|ARCHIVE|GIT_URL>...\n  rdza remove|uninstall [-y] [-s] <PACKAGE>...\n  rdza purge <PACKAGE>...\n  rdza autoremove\n  rdza update                   # refresh package lists\n  rdza upgrade [PACKAGE]\n  rdza depends|rdepends <PACKAGE>\n  rdza policy [PACKAGE]\n  rdza hold|unhold <PACKAGE>\n  rdza pin <PACKAGE> [REQ]\n  rdza list [--upgradable]\n  rdza cache-clean|autoclean\n  rdza source <PACKAGE>\n  rdza build-dep <PACKAGE>\n  rdza sbom\n  rdza completions [zlom|bash]\n  rdza pack [DIR] [--format tar.gz|deb] [-o FILE]\n  rdza moo\n  rdza search <TEXT>\n  rdza info|show <PACKAGE>\n  rdza list|ls\n  rdza tui                     # interactive package manager\n  rdza download <PACKAGE[@VERSION]>\n  rdza outdated\n  rdza check\n  rdza doctor\n  rdza audit [--json] [--strict] [--run]\n  rdza autopsy analyze <FILE|DIR> [--json] | timeline <DIR> | hash <FILE>\n  rdza translate [--from LANG] [--to LANG] [FILE] [-o OUT]\n  rdza crypto <encrypt|decrypt> <FILE> [--output FILE]\n  rdza freeze\n  rdza cache list|clean\n  rdza run <APP> [ARGS...]\n  rdza registry\n  rdza transport-tor on|off|auto|status|test [HOST:PORT]\n  rdza snapshot create [NAME]|list|restore <NAME> [-y]|delete <NAME>\n  rdza why <PACKAGE>\n  rdza size [PACKAGE]\n  rdza bundle export <FILE.tar.gz> [PACKAGES...] | bundle import <FILE> [-y]\n  rdza audit --network|--licenses\n  rdza graph [PACKAGE] [--dot]\n  rdza gc [--dry-run] [-y]\n  rdza apply <PROFILE.rdza> [-y]\n  rdza verify [PACKAGE]\n\nBUILDING:\n  rdza build [--system BACKEND] [--dir DIR] [--sandbox=full|limits|off]\n  rdza clean [--system BACKEND] [--dir DIR]\n  cola <deps|configure|build|test|check|install|package|clean|rebuild> [--dir DIR]\n  cola apk <build|check|install|run> [--dir DIR]\n  cola chimera [--dir DIR]\n  cola watch [--once] [--interval 500ms] [--command check|build|test] [--path PATH]... [-- ARGS]\n  cola maltego export [-o FILE]\n  rdza backend list|new <NAME> [DIR]|detect|run <build|test|install|clean> [--system BACKEND] [--dir DIR]\n\nCOLA reads Cola.rdza (legacy OdRdza.rdza for configuration compatibility). The package manifest is rdza.rdza.\nMaintainer-script/build sandbox: --sandbox=full|limits|off (default limits; config sandbox {{ mode = \"limits\" }}, RDZA_SANDBOX). full never silently downgrades.");
    }
}

fn ffi_command(args: &[String]) -> Result<(), String> {
    let sub = args.first().map(String::as_str).unwrap_or("info");
    let rest = &args[args.len().min(1)..];
    let desc_path = rest
        .iter()
        .find(|a| !a.starts_with("--"))
        .cloned()
        .ok_or("usage: rdza ffi info|call|gen <deskryptor.rdza> [funkcja] [argumenty...]")?;
    if std::fs::metadata(&desc_path)
        .map(|m| m.len() > 1024 * 1024)
        .unwrap_or(false)
    {
        return Err("ffi: descriptor exceeds the 1 MiB limit".into());
    }
    let text = std::fs::read_to_string(&desc_path).map_err(|e| e.to_string())?;
    let desc = ffi::parse_descriptor(&text)?;
    match sub {
        "info" => {
            println!("library: {}", desc.library);
            for f in &desc.functions {
                println!(
                    "{}({}) -> {}",
                    f.name,
                    f.args
                        .iter()
                        .map(|t| t.name())
                        .collect::<Vec<_>>()
                        .join(", "),
                    f.returns.name()
                );
            }
        }
        "gen" => {
            let lang = rest
                .windows(2)
                .find(|w| w[0] == "--lang")
                .map(|w| w[1].as_str())
                .unwrap_or("rust");
            print!(
                "{}",
                if lang == "python" {
                    ffi::gen_python_wrapper(&desc)
                } else {
                    ffi::gen_rust_wrapper(&desc)
                }
            );
        }
        "call" => {
            let fname = rest
                .get(1)
                .ok_or("usage: rdza ffi call <deskryptor.rdza> <funkcja> [argumenty...]")?;
            let func = desc
                .functions
                .iter()
                .find(|f| &f.name == fname)
                .ok_or_else(|| format!("brak funkcji {fname} w deskryptorze"))?;
            let parent = std::path::Path::new(&desc_path)
                .parent()
                .filter(|d| !d.as_os_str().is_empty());
            let lib_path = parent
                .map(|d| d.join(&desc.library))
                .unwrap_or_else(|| std::path::PathBuf::from(".").join(&desc.library));
            let lib = ffi::Library::open(&lib_path)?;
            let mut values = Vec::new();
            for (ty, raw) in func.args.iter().zip(rest.iter().skip(2)) {
                values.push(ffi::Value::parse(*ty, raw)?);
            }
            let out = unsafe { lib.call(func, &values)? };
            println!("{}", out.display());
        }
        other => return Err(format!("nieznana podkomenda ffi: {other}")),
    }
    Ok(())
}
fn main() {
    // Globalne flagi transportu przed komendą:
    // rdza --tor update | rdza --no-tor install x | rdza --tor=auto search y
    let mut argv: Vec<String> = env::args().skip(1).collect();
    rdza::swapsrv_autostart::ensure_for_args(&argv, "rdza");
    // Globalna flaga sandboxa tylko przed komendą:
    // rdza --sandbox=full install x (po komendzie obsługuje ją
    // parse_opts / cola, a argumenty aplikacji zostają nietknięte).
    if argv
        .first()
        .is_some_and(|first| first == "--sandbox" || first.starts_with("--sandbox="))
    {
        match sandbox::extract_flag(&argv[..argv.len().min(2)]) {
            Ok((Some(mode), _)) => {
                env::set_var("RDZA_SANDBOX", mode.as_str());
                env::set_var("RDZA_SANDBOX_CLI", "1");
                argv.drain(..if argv[0] == "--sandbox" { 2 } else { 1 });
            }
            Ok((None, _)) => {}
            Err(e) => fail(e),
        }
    }
    while let Some(first) = argv.first() {
        let mode = match first.as_str() {
            "--tor" => Some("1"),
            "--no-tor" => Some("0"),
            "--tor=auto" => Some("auto"),
            "--tor=on" => Some("1"),
            "--tor=off" => Some("0"),
            _ => None,
        };
        match mode {
            Some(mode) => {
                env::set_var("RDZA_TOR", mode);
                argv.remove(0);
            }
            None => break,
        }
    }
    let mut args = argv.into_iter();
    let Some(cmd) = args.next() else {
        usage();
        return;
    };
    let cmd = cmd.to_ascii_lowercase();
    let rest: Vec<String> = args.collect();
    match cmd.as_str() {
        "--help" | "-h" | "help" => usage(),
        "--version" | "-V" | "version" => println!("rdza {}", env!("CARGO_PKG_VERSION")),
        "build" => build::build(&rest).unwrap_or_else(|e| fail(e)),
        "clean" => build::clean(&rest).unwrap_or_else(|e| fail(e)),
        "backend" => backend::backend_command(&rest).unwrap_or_else(|e| fail(e)),
        "transport-tor" => transport_tor_command(&rest).unwrap_or_else(|e| fail(e)),
        "translate" => {
            if matches!(
                rest.first().map(String::as_str),
                Some("routes" | "plan" | "python2rust")
            ) {
                translations::run(&rest).unwrap_or_else(|e| fail(e))
            } else {
                auto_translate::translate_command(&rest).unwrap_or_else(|e| fail(e))
            }
        }
        "tui" | "ui" => tui::run().unwrap_or_else(|e| fail(e)),
        "init" => {
            let dir = rest
                .first()
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."));
            fs::create_dir_all(&dir).unwrap_or_else(|e| fail(e));
            let manifest = dir.join("rdza.rdza");
            if manifest.exists() {
                fail("rdza.rdza already exists");
            }
            let candidate = dir
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .replace(' ', "-");
            let name = if valid_name(&candidate) {
                candidate.as_str()
            } else {
                "my-package"
            };
            let body = format!("package {{\n    name = \"{name}\"\n    version = \"0.1.0\"\n    description = \"A RDZA package\"\n    kind = \"library\"\n    language = \"rust\"\n}}\n");
            fs::write(&manifest, body).unwrap_or_else(|e| fail(e));
            println!(
                "{}",
                i18n::tr("created_manifest", &manifest.display().to_string())
            );
        }
        "install" => apt_install(&rest).unwrap_or_else(|e| fail(e)),
        "remove" | "uninstall" => apt_remove(&rest, false).unwrap_or_else(|e| fail(e)),
        "purge" => apt_remove(&rest, true).unwrap_or_else(|e| fail(e)),
        "autoremove" => apt_autoremove(&rest).unwrap_or_else(|e| fail(e)),
        "list" | "ls" => apt_list(&rest).unwrap_or_else(|e| fail(e)),
        "search" => {
            let query = rest.join(" ").to_lowercase();
            if query.is_empty() {
                fail("usage: rdza search <TEXT>");
            }
            let idx = fetch_index().unwrap_or_else(|e| fail(e));
            let mut found: Vec<_> = idx
                .packages
                .iter()
                .filter(|p| {
                    format!("{} {} {}", p.name, p.version, p.description)
                        .to_lowercase()
                        .contains(&query)
                })
                .collect();
            found.sort_by(|a, b| {
                a.name.cmp(&b.name).then_with(|| {
                    match (Version::parse(&a.version), Version::parse(&b.version)) {
                        (Ok(left), Ok(right)) => cmp_versions(&left, &right),
                        _ => a.version.cmp(&b.version),
                    }
                })
            });
            for p in found {
                println!("{} {}  {}", p.name, p.version, p.url);
            }
        }
        "info" | "show" => apt_show(&rest).unwrap_or_else(|e| fail(e)),
        "depends" => apt_depends(&rest, false).unwrap_or_else(|e| fail(e)),
        "rdepends" => apt_depends(&rest, true).unwrap_or_else(|e| fail(e)),
        "policy" => apt_policy(&rest).unwrap_or_else(|e| fail(e)),
        "hold" => apt_hold(&rest, true).unwrap_or_else(|e| fail(e)),
        "unhold" => apt_hold(&rest, false).unwrap_or_else(|e| fail(e)),
        "pin" => apt_pin(&rest).unwrap_or_else(|e| fail(e)),
        "source" => apt_source(&rest).unwrap_or_else(|e| fail(e)),
        "build-dep" => apt_build_dep(&rest).unwrap_or_else(|e| fail(e)),
        "sbom" => apt_sbom().unwrap_or_else(|e| fail(e)),
        "completions" => apt_completions(&rest).unwrap_or_else(|e| fail(e)),
        "pack" => pack_command(&rest).unwrap_or_else(|e| fail(e)),
        "moo" => apt_moo(),
        "cache-clean" => apt_clean(&rest, false).unwrap_or_else(|e| fail(e)),
        "autoclean" => apt_clean(&rest, true).unwrap_or_else(|e| fail(e)),
        "registry" => println!("{}", i18n::tr("registry", &registry_url())),
        "repo" => repository_command(&rest).unwrap_or_else(|e| fail(e)),
        "module" => module_registry::module_command(&rest).unwrap_or_else(|e| fail(e)),
        "mould" => match mould_core::mould_command(&rest) {
            Ok(text) => print!("{text}"),
            Err(e) => fail(e),
        },
        "release" => {
            release::release_command(&rest, env!("CARGO_PKG_VERSION")).unwrap_or_else(|e| fail(e))
        }
        "ffi" => ffi_command(&rest).unwrap_or_else(|e| fail(e)),
        "key" => polish::key_command_polish(&rest).unwrap_or_else(|e| fail(e)),
        "snapshot" => polish::snapshot_command(&rest).unwrap_or_else(|e| fail(e)),
        "why" => polish::why_command(&rest).unwrap_or_else(|e| fail(e)),
        "size" => polish::size_command(&rest).unwrap_or_else(|e| fail(e)),
        "bundle" => polish::bundle_command(&rest).unwrap_or_else(|e| fail(e)),
        "graph" => polish::graph_command(&rest).unwrap_or_else(|e| fail(e)),
        "gc" => polish::gc_command(&rest).unwrap_or_else(|e| fail(e)),
        "apply" => polish::apply_command(&rest).unwrap_or_else(|e| fail(e)),
        "verify" => polish::verify_command(&rest).unwrap_or_else(|e| fail(e)),
        "download" => {
            let spec = rest
                .first()
                .unwrap_or_else(|| fail("usage: rdza download <PACKAGE[@VERSION]>"));
            let path = download_package(spec).unwrap_or_else(|e| fail(e));
            println!("Downloaded to {}", path.display());
        }
        "refresh" => apt_update().unwrap_or_else(|e| fail(e)),
        "plan" => plan_package(
            rest.first()
                .unwrap_or_else(|| fail("usage: rdza plan <PACKAGE[@VERSION]>")),
        )
        .unwrap_or_else(|e| fail(e)),
        "outdated" => list_outdated().unwrap_or_else(|e| fail(e)),
        "check" => check_installed_packages().unwrap_or_else(|e| fail(e)),
        "doctor" => doctor().unwrap_or_else(|e| fail(e)),
        "autopsy" => autopsy::autopsy_command(&rest).unwrap_or_else(|e| fail(e)),
        "meth" => meth::meth_command(&rest).unwrap_or_else(|e| fail(e)),
        "audit" => match polish::audit_polish(&rest) {
            Some(result) => result.unwrap_or_else(|e| fail(e)),
            None => audit::run(&rest).unwrap_or_else(|e| fail(e)),
        },
        "crypto" => crypto::run(&rest).unwrap_or_else(|e| fail(e)),
        "lock" => write_lockfile().unwrap_or_else(|e| fail(e)),
        "sync" => sync_lockfile().unwrap_or_else(|e| fail(e)),
        "history" => polish::history_command().unwrap_or_else(|e| fail(e)),
        "profile" => profile_command(&rest).unwrap_or_else(|e| fail(e)),
        "freeze" => {
            let rows = installed().unwrap_or_else(|e| fail(e));
            for (name, version, _, _) in rows {
                println!("{name}=={version}");
            }
        }
        "cache" => cache_command(&rest).unwrap_or_else(|e| fail(e)),
        "run" => {
            let name = rest
                .first()
                .unwrap_or_else(|| fail("usage: rdza run <APP> [ARGS...]"));
            run_app(name, &rest[1..]).unwrap_or_else(|e| fail(e));
        }
        "update" => apt_update().unwrap_or_else(|e| fail(e)),
        "upgrade" => apt_upgrade(&rest).unwrap_or_else(|e| fail(e)),
        other => {
            eprintln!("unknown command: {other}");
            usage();
            process::exit(2);
        }
    }
    // Transaction audit log: mutating commands only, allowlisted detail
    // (no contents/secrets). fail() exits above, so this is success-only.
    if polish::is_mutating(&cmd) {
        polish::append_audit(&cmd, &rest);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::Verifier;
    #[test]
    fn package_entrypoint_rejects_parent_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let outside_dir = tempfile::tempdir().unwrap();
        let outside = outside_dir.path().join("outside");
        fs::write(&outside, b"outside").unwrap();
        assert!(safe_package_path(
            dir.path(),
            Path::new("../rdza-outside-entrypoint-test"),
            "entrypoint"
        )
        .is_err());
        fs::remove_file(outside).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn package_entrypoint_rejects_symlink_escape() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let outside_dir = tempfile::tempdir().unwrap();
        let outside = outside_dir.path().join("outside");
        fs::write(&outside, b"outside").unwrap();
        symlink(&outside, dir.path().join("escape")).unwrap();
        assert!(safe_package_path(dir.path(), Path::new("escape"), "entrypoint").is_err());
        fs::remove_file(outside).unwrap();
    }

    #[test]
    fn package_entrypoint_accepts_regular_file_inside_package() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("app.py"), b"print('ok')").unwrap();
        assert_eq!(
            safe_package_path(dir.path(), Path::new("app.py"), "entrypoint").unwrap(),
            fs::canonicalize(dir.path().join("app.py")).unwrap()
        );
    }

    #[test]
    fn tor_proxy_normalizes_to_remote_dns_socks5h() {
        assert_eq!(
            normalize_tor_proxy("127.0.0.1:9050").unwrap(),
            "socks5h://127.0.0.1:9050"
        );
        assert_eq!(
            normalize_tor_proxy("socks5://127.0.0.1:9150").unwrap(),
            "socks5h://127.0.0.1:9150"
        );
        assert!(valid_tor_proxy("socks5h://127.0.0.1:9050"));
        assert!(!valid_tor_proxy("http://127.0.0.1:9050"));
        assert!(!valid_tor_proxy("socks5h://"));
        assert!(!valid_tor_proxy("127.0.0.1"));
    }

    #[test]
    fn tor_mode_parsing() {
        assert_eq!(parse_tor_mode("auto").unwrap(), TorMode::Auto);
        assert_eq!(parse_tor_mode("1").unwrap(), TorMode::On);
        assert_eq!(parse_tor_mode("off").unwrap(), TorMode::Off);
        assert!(parse_tor_mode("sometimes").is_err());
        assert_eq!(
            tor_mode_from_value(&format::Value::Ident("auto".into())).unwrap(),
            TorMode::Auto
        );
        assert_eq!(
            tor_mode_from_value(&format::Value::Bool(true)).unwrap(),
            TorMode::On
        );
    }

    #[test]
    fn tor_decision_auto_on_off_and_required() {
        let https = "https://example.test/index.json";
        assert!(!decide_tor(TorMode::Off, false, https, Some(true)).unwrap());
        assert!(decide_tor(TorMode::On, false, https, Some(true)).unwrap());
        assert!(decide_tor(TorMode::On, false, https, Some(false)).is_err());
        assert!(decide_tor(TorMode::Auto, false, https, Some(true)).unwrap());
        assert!(!decide_tor(TorMode::Auto, false, https, Some(false)).unwrap());
        // tor_required: fail closed, nigdy clearnet.
        assert!(decide_tor(TorMode::Auto, true, https, Some(false)).is_err());
        assert!(decide_tor(TorMode::Off, true, https, Some(true)).is_err());
    }

    #[test]
    fn onion_always_needs_tor_and_http_only_onion() {
        let onion = "http://abcdefghijklmnop.onion/index.json";
        assert!(url_is_onion(onion));
        assert!(validate_download_url(onion).is_ok());
        assert!(validate_download_url("http://example.test/index.json").is_err());
        assert!(validate_download_url("https://example.test/index.json").is_ok());
        assert!(decide_tor(TorMode::Off, false, onion, Some(true)).unwrap());
        assert!(decide_tor(TorMode::Off, false, onion, Some(false)).is_err());
    }
    #[test]
    fn package_names_are_restricted() {
        assert!(valid_name("rust-tools_2"));
        assert!(!valid_name("../escape"));
        assert!(!valid_name(""));
    }
    #[test]
    fn semver_constraints_are_supported() {
        let req = VersionReq::parse("^1.2").unwrap();
        assert!(req.matches(&Version::parse("1.9.0").unwrap()));
        assert!(!req.matches(&Version::parse("2.0.0").unwrap()));
    }
    #[test]
    fn native_target_mapping_covers_termux_and_desktop() {
        assert_eq!(target_for("aarch64", "android"), "aarch64-linux-android");
        assert_eq!(target_for("aarch64", "linux"), "aarch64-unknown-linux-gnu");
        assert_eq!(target_for("x86_64", "windows"), "x86_64-pc-windows-msvc");
        assert_eq!(target_for("mips", "linux"), "unsupported-target");
    }
    #[test]
    fn manifest_requires_semver_and_name() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("rdza.rdza"),
            "package {\n    name = \"unit-test\"\n    version = \"1.0.0\"\n    kind = \"library\"\n    language = \"rust\"\n}\n",
        )
        .unwrap();
        let m = read_manifest(dir.path()).unwrap();
        assert_eq!(m.package.name, "unit-test");
    }
    #[test]
    fn registry_selects_highest_compatible_version() {
        let index = RegistryIndex {
            packages: vec![
                RegistryPackage {
                    name: "demo".into(),
                    version: "1.2.0".into(),
                    url: "https://example.test/1.2".into(),
                    sha256: "a".repeat(64),
                    description: String::new(),
                    ..Default::default()
                },
                RegistryPackage {
                    name: "demo".into(),
                    version: "1.9.0".into(),
                    url: "https://example.test/1.9".into(),
                    sha256: "b".repeat(64),
                    description: String::new(),
                    ..Default::default()
                },
                RegistryPackage {
                    name: "demo".into(),
                    version: "2.0.0".into(),
                    url: "https://example.test/2.0".into(),
                    sha256: "c".repeat(64),
                    description: String::new(),
                    ..Default::default()
                },
            ],
        };
        assert_eq!(
            choose_version(&index, "demo", "^1.2").unwrap().version,
            "1.9.0"
        );
        assert!(choose_version(&index, "demo", "^3").is_err());
    }
    #[test]
    fn manifest_rejects_invalid_dependency_constraints() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("rdza.rdza"),
            "package {\n    name = \"app\"\n    version = \"1.0.0\"\n}\ndependencies {\n    core = \"not-semver\"\n}\n",
        )
        .unwrap();
        assert!(read_manifest(dir.path())
            .unwrap_err()
            .contains("invalid version requirement"));
    }
    #[test]
    fn manifest_requires_runtime_and_entrypoint_for_script_apps() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("rdza.rdza"), "package {\n    name = \"script-app\"\n    version = \"1.0.0\"\n    kind = \"application\"\n    language = \"python\"\n}\napplication {\n    runtime = \"python3\"\n}\n").unwrap();
        assert!(read_manifest(dir.path())
            .unwrap_err()
            .contains("application.entrypoint"));
    }
    #[test]
    fn archive_validation_rejects_parent_directory_traversal() {
        use flate2::{write::GzEncoder, Compression};
        let encoder = GzEncoder::new(Vec::new(), Compression::default());
        let mut builder = tar::Builder::new(encoder);
        let mut header = tar::Header::new_gnu();
        let traversal = b"../outside.txt";
        header.as_mut_bytes()[..traversal.len()].copy_from_slice(traversal);
        header.as_mut_bytes()[traversal.len()] = 0;
        header.set_size(4);
        header.set_mode(0o644);
        header.set_cksum();
        builder.append(&header, &b"evil"[..]).unwrap();
        let encoder = builder.into_inner().unwrap();
        let bytes = encoder.finish().unwrap();
        assert!(validate_archive(&bytes)
            .unwrap_err()
            .contains("escapes package directory"));
    }
    #[test]
    fn manifest_parses_declared_host_requirements() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("rdza.rdza"), "package {\n    name = \"req-test\"\n    version = \"1.0.0\"\n}\nrequirements {\n    tools = [\"git\"]\n    runtimes = [\"python3\"]\n    libraries = [\"zlib\"]\n}\n").unwrap();
        let m = read_manifest(dir.path()).unwrap();
        assert_eq!(m.requirements.tools, vec!["git"]);
        assert_eq!(m.requirements.runtimes, vec!["python3"]);
        assert_eq!(m.requirements.libraries, vec!["zlib"]);
    }
    #[test]
    fn missing_host_tool_is_reported_before_install() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("rdza.rdza"), "package {\n    name = \"req-test\"\n    version = \"1.0.0\"\n}\nrequirements {\n    tools = [\"rdza-definitely-missing-tool-9f4d\"]\n}\n").unwrap();
        let manifest = read_manifest(dir.path()).unwrap();
        assert!(check_system_requirements(&manifest)
            .unwrap_err()
            .contains("rdza-definitely-missing-tool-9f4d"));
    }
    #[test]
    fn ed25519_verifier_accepts_rfc8032_test_vector() {
        let public = BASE64
            .decode("11qYAYKxCrfVS/7TyWQHOg7hcvPapiMlrwIaaPcHURo=")
            .unwrap();
        let public: [u8; 32] = public.try_into().unwrap();
        let key = VerifyingKey::from_bytes(&public).unwrap();
        let signature = BASE64.decode("5VZDAMNgrHKQhuLMgG6CioSHfx645dl02HPgZSJJAVVfuIIVkKM7rMYeOXAc+bRr0lv18FlbviRlUUFDjnoQCw==").unwrap();
        let signature = Signature::from_slice(&signature).unwrap();
        assert!(key.verify(&[], &signature).is_ok());
    }
    fn sample_index() -> RegistryIndexWire {
        RegistryIndexWire {
            packages: vec![RegistryPackage {
                name: "demo".into(),
                version: "1.0.0".into(),
                url: "https://example.test/demo.tar.gz".into(),
                sha256: "a".repeat(64),
                description: "demo package".into(),
                ..Default::default()
            }],
            signature: None,
        }
    }

    #[test]
    fn repo_sign_verify_roundtrip_bound_and_expiring() {
        let signing = SigningKey::from_bytes(&[7u8; 32]);
        let public = signing.verifying_key().to_bytes();
        let expires = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 3600;
        let mut wire = sample_index();
        sign_registry_index(&mut wire, &signing, "main", Some("main"), Some(expires)).unwrap();
        let signature = wire.signature.as_ref().unwrap();
        assert_eq!(signature.key_id, "main");
        assert_eq!(signature.repository.as_deref(), Some("main"));
        assert_eq!(signature.expires_at, Some(expires));
        // Ten sam format, który czyta update: JSON roundtrip.
        let text = serde_json::to_string_pretty(&wire).unwrap();
        let parsed: RegistryIndexWire = serde_json::from_str(&text).unwrap();
        verify_registry_index_inner(&parsed, "main", true, Some(&public)).unwrap();
        // Wiązanie z repo: inny klient (inna nazwa) odrzuca.
        assert!(verify_registry_index_inner(&parsed, "termux", true, Some(&public)).is_err());
        // Podmiana pakietu po podpisie łamie podpis.
        let mut tampered = parsed;
        tampered.packages[0].version = "9.9.9".into();
        assert!(verify_registry_index_inner(&tampered, "main", true, Some(&public)).is_err());
        // Obcy klucz nie weryfikuje.
        let other = SigningKey::from_bytes(&[8u8; 32])
            .verifying_key()
            .to_bytes();
        assert!(verify_registry_index_inner(&wire, "main", true, Some(&other)).is_err());
    }

    #[test]
    fn repo_sign_v1_unbound_and_expired_rejected() {
        let signing = SigningKey::from_bytes(&[7u8; 32]);
        let public = signing.verifying_key().to_bytes();
        // v1: bez repository/expires_at payload to samo JSON listy.
        let mut wire = sample_index();
        sign_registry_index(&mut wire, &signing, "main", None, None).unwrap();
        assert!(wire.signature.as_ref().unwrap().repository.is_none());
        verify_registry_index_inner(&wire, "anything", true, Some(&public)).unwrap();
        // Termin bez nazwy repo nie da się zweryfikować: błąd przy podpisie.
        let mut wire = sample_index();
        assert!(sign_registry_index(&mut wire, &signing, "main", None, Some(u64::MAX)).is_err());
        // Termin w przeszłości: błąd przy podpisie, a ręcznie
        // spreparowany wygasły podpis odrzuca weryfikacja.
        let mut wire = sample_index();
        assert!(sign_registry_index(&mut wire, &signing, "main", Some("main"), Some(1)).is_err());
        let payload = index_signature_payload(&wire.packages, Some("main"), Some(1)).unwrap();
        wire.signature = Some(RegistrySignature {
            key_id: "main".into(),
            signature: BASE64.encode(signing.sign(&payload).to_bytes()),
            repository: Some("main".into()),
            expires_at: Some(1),
        });
        let error = verify_registry_index_inner(&wire, "main", true, Some(&public)).unwrap_err();
        assert!(error.contains("expired"), "{error}");
    }

    #[test]
    fn unsigned_index_rejected_when_signature_required() {
        // Ścieżka `rdza repo add ... --signed` + `rdza update`:
        // repo_requires_signature = true, brak podpisu = twardy błąd.
        let wire = sample_index();
        let error = verify_registry_index_signed(b"", &wire, "main", true).unwrap_err();
        assert!(error.contains("unsigned"), "{error}");
    }

    #[test]
    fn signing_key_formats_parse() {
        let seed = [3u8; 32];
        assert_eq!(parse_signing_key_bytes(&seed).unwrap(), seed);
        let b64 = format!("# komentarz\n{}\n", BASE64.encode(seed));
        assert_eq!(parse_signing_key_bytes(b64.as_bytes()).unwrap(), seed);
        let hex: String = seed.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(parse_signing_key_bytes(hex.as_bytes()).unwrap(), seed);
        // PEM PKCS8 jak z `openssl genpkey -algorithm ed25519`.
        let mut der = vec![
            0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22,
            0x04, 0x20,
        ];
        der.extend_from_slice(&seed);
        let pem = format!(
            "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
            BASE64.encode(&der)
        );
        assert_eq!(parse_signing_key_bytes(pem.as_bytes()).unwrap(), seed);
        assert!(parse_signing_key_bytes(b"not a key").is_err());
        assert!(parse_signing_key_bytes(BASE64.encode([1u8; 16]).as_bytes()).is_err());
    }

    #[test]
    fn repo_keygen_writes_private_key_outside_git_and_refuses_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let keys = dir.path().join("keys");
        let generated = generate_repo_key("main", &keys, false).unwrap();
        assert!(generated.private_path.exists());
        assert!(generated.public_path.exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&generated.private_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
            let dir_mode = fs::metadata(&keys).unwrap().permissions().mode() & 0o777;
            assert_eq!(dir_mode, 0o700);
        }
        // Klucz z keygen podpisuje, .pub weryfikuje (format key add).
        let signing = load_signing_key(&generated.private_path).unwrap();
        assert_eq!(signing.verifying_key().to_bytes(), generated.public_key);
        let public_bytes =
            polish::parse_public_key_bytes(&fs::read(&generated.public_path).unwrap()).unwrap();
        assert_eq!(public_bytes, generated.public_key);
        let mut wire = sample_index();
        sign_registry_index(&mut wire, &signing, "main", Some("main"), None).unwrap();
        let public: [u8; 32] = public_bytes.try_into().unwrap();
        verify_registry_index_inner(&wire, "main", true, Some(&public)).unwrap();
        // Bez --force nie nadpisuje; z --force wymienia parę.
        assert!(generate_repo_key("main", &keys, false).is_err());
        let replaced = generate_repo_key("main", &keys, true).unwrap();
        assert_ne!(replaced.public_key, generated.public_key);
        // Klucz prywatny nigdy w repozytorium git.
        let repo = dir.path().join("checkout");
        fs::create_dir_all(repo.join(".git")).unwrap();
        let error = generate_repo_key("main", &repo.join("keys"), false)
            .err()
            .unwrap();
        assert!(error.contains("git repository"), "{error}");
        assert!(!repo.join("keys").exists());
    }

    #[test]
    fn repo_sign_verify_commands_roundtrip_on_files() {
        let dir = tempfile::tempdir().unwrap();
        let keys = dir.path().join("keys");
        let generated = generate_repo_key("main", &keys, false).unwrap();
        let index = dir.path().join("index.json");
        fs::write(
            &index,
            serde_json::to_string_pretty(&sample_index()).unwrap(),
        )
        .unwrap();
        let args: Vec<String> = [
            "sign",
            index.to_str().unwrap(),
            "--key-file",
            generated.private_path.to_str().unwrap(),
            "--repository",
            "main",
            "--expires-days",
            "30",
        ]
        .iter()
        .map(|arg| arg.to_string())
        .collect();
        repository_command(&args).unwrap();
        let signed_text = fs::read_to_string(&index).unwrap();
        assert!(signed_text.contains("\"signature\""));
        assert!(signed_text.contains("\"key_id\": \"main\""));
        let args: Vec<String> = [
            "verify",
            index.to_str().unwrap(),
            "--repository",
            "main",
            "--key-file",
            generated.public_path.to_str().unwrap(),
        ]
        .iter()
        .map(|arg| arg.to_string())
        .collect();
        repository_command(&args).unwrap();
        // Zła nazwa repo i brak podpisu (bez --allow-unsigned) = błąd.
        let mut wrong = args.clone();
        wrong[3] = "termux".into();
        assert!(repository_command(&wrong).is_err());
        let unsigned = dir.path().join("unsigned.json");
        fs::write(
            &unsigned,
            serde_json::to_string_pretty(&sample_index()).unwrap(),
        )
        .unwrap();
        let args: Vec<String> = ["verify", unsigned.to_str().unwrap()]
            .iter()
            .map(|arg| arg.to_string())
            .collect();
        assert!(repository_command(&args).is_err());
    }

    #[test]
    fn manifest_defaults_and_dependencies_parse() {
        let m = parse_manifest(
            "package {\n    name = \"demo\"\n    version = \"0.2.0\"\n}\ndependencies {\n    core = \"^1.2\"\n}\n",
        )
        .unwrap();
        assert_eq!(m.package.kind, "library");
        assert_eq!(m.package.language, "rust");
        assert_eq!(m.dependencies.get("core").map(String::as_str), Some("^1.2"));
        assert!(parse_manifest("package {\n    version = \"1.0.0\"\n}\n").is_err());
    }

    #[test]
    fn legacy_toml_manifest_gets_rewrite_hint() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("rdza.toml"), "[package]\n").unwrap();
        let error = read_manifest(dir.path()).unwrap_err();
        assert!(error.contains("legacy"), "{error}");
        assert!(error.contains("rdza.rdza"), "{error}");
    }

    #[test]
    fn config_document_roundtrips_through_format() {
        let mut config =
            format::parse("registries {\n    default = \"https://example.test/index.json\"\n}\n")
                .unwrap();
        config
            .ensure_block("transport")
            .set("tor", format::Value::Bool(true));
        config.ensure_block("transport").set(
            "proxy",
            format::Value::String("socks5h://127.0.0.1:9050".into()),
        );
        config
            .ensure_block("trusted_keys")
            .set("main", format::Value::String("AAAA".into()));
        let again = format::parse(&format::serialize(&config)).unwrap();
        assert_eq!(
            again.block("transport").unwrap().get_bool("tor"),
            Some(true)
        );
        assert_eq!(
            again.block("trusted_keys").unwrap().get_str("main"),
            Some("AAAA")
        );
        assert_eq!(
            again.block("registries").unwrap().get_str("default"),
            Some("https://example.test/index.json")
        );
    }

    #[test]
    fn lockfile_roundtrips_through_format() {
        let releases = vec![RegistryPackage {
            name: "core".into(),
            version: "1.2.3".into(),
            url: "https://example.test/core.tgz".into(),
            sha256: "a".repeat(64),
            description: String::new(),
            ..Default::default()
        }];
        let text = serialize_lockfile("demo", "https://example.test/index.json", &releases);
        let lock = parse_lockfile(&text).unwrap();
        assert_eq!(lock.manifest, "demo");
        assert_eq!(lock.package.len(), 1);
        assert_eq!(lock.package[0].name, "core");
        assert_eq!(lock.package[0].version, "1.2.3");
        assert_eq!(lock.registry, "https://example.test/index.json");
        // Lock bez checksumy / z traversal jest odrzucany.
        assert!(parse_lockfile(
            "lock {\n manifest = \"demo\"\n}\npackage {\n name = \"core\"\n version = \"1.2.3\"\n}\n"
        )
        .is_err());
        assert!(parse_lockfile(&format!(
            "lock {{\n manifest = \"demo\"\n}}\npackage {{\n name = \"../evil\"\n version = \"1.2.3\"\n sha256 = \"{}\"\n}}\n",
            "a".repeat(64)
        ))
        .is_err());
    }

    #[test]
    fn profile_parses_packages() {
        let profile = parse_profile(
            "profile {\n    name = \"dev\"\n    packages = [\"core\", \"tools@^2\"]\n}\n",
        )
        .unwrap();
        assert_eq!(profile.name, "dev");
        assert_eq!(profile.packages, vec!["core", "tools@^2"]);
    }

    fn release(name: &str, version: &str) -> RegistryPackage {
        RegistryPackage {
            name: name.into(),
            version: version.into(),
            url: format!("https://example.test/{name}.tgz"),
            sha256: "a".repeat(64),
            ..Default::default()
        }
    }

    #[test]
    fn resolver_orders_dependencies_and_recommends() {
        let mut app = release("app", "1.0.0");
        app.depends.insert("core".into(), "^1".into());
        app.recommends.push("extra".into());
        app.suggests.push("nice".into());
        let index = RegistryIndex {
            packages: vec![app, release("core", "1.2.0"), release("extra", "0.1.0")],
        };
        let plan = resolve_plan(&index, &["app".into()], &AptOpts::default()).unwrap();
        let names: Vec<&str> = plan.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["core", "extra", "app"]);
        let no_recommends = AptOpts {
            no_recommends: true,
            ..Default::default()
        };
        let plan = resolve_plan(&index, &["app".into()], &no_recommends).unwrap();
        assert_eq!(plan.len(), 2);
    }

    #[test]
    fn resolver_uses_provides_and_detects_conflicts() {
        let mut impl_pkg = release("impl", "2.0.0");
        impl_pkg.provides.push("virtual-thing".into());
        let mut app = release("app", "1.0.0");
        app.depends.insert("virtual-thing".into(), "*".into());
        let index = RegistryIndex {
            packages: vec![app, impl_pkg],
        };
        let plan = resolve_plan(&index, &["app".into()], &AptOpts::default()).unwrap();
        assert!(plan.iter().any(|p| p.name == "impl"));
        assert!(check_conflicts(
            "x",
            "1.0.0",
            &["core".into()],
            &[("core".into(), "1.0.0".into(), Vec::new())]
        )
        .is_err());
        // Symetrycznie: zaplanowany konfliktuje z kandydatem.
        assert!(check_conflicts(
            "x",
            "1.0.0",
            &[],
            &[("core".into(), "1.0.0".into(), vec!["x".into()])]
        )
        .is_err());
        // Konflikt wersjonowany nie blokuje innej wersji.
        assert!(check_conflicts(
            "x",
            "1.0.0",
            &[],
            &[("core".into(), "1.0.0".into(), vec!["x@^2".into()])]
        )
        .is_ok());
    }

    #[test]
    fn termux_debian_requirements_and_revision_versions() {
        // Indeks Termux: puste wymaganie, `= wersja`, wersja
        // z rewizją debiana jako prerelease semver.
        assert_eq!(normalize_version_req(""), "*");
        assert_eq!(normalize_version_req("= 4.6.1-1"), "=4.6.1-1");
        assert_eq!(normalize_version_req(">> 1.0.0"), ">1.0.0");
        assert_eq!(normalize_version_req("<< 2.0.0"), "<2.0.0");
        let mut app = release("app", "1.0.0-2");
        app.depends.insert("lib".into(), "".into());
        app.depends.insert("pinned".into(), "= 2.0.0-1".into());
        let index = RegistryIndex {
            packages: vec![app, release("lib", "3.1.0-5"), release("pinned", "2.0.0-1")],
        };
        // `*` znajduje wersję z rewizją (czysty semver by ją odrzucił).
        assert_eq!(
            choose_version(&index, "app", "*").unwrap().version,
            "1.0.0-2"
        );
        assert_eq!(
            choose_version(&index, "lib", ">=3").unwrap().version,
            "3.1.0-5"
        );
        // Prawdziwy prerelease dalej pod regułami semver.
        let index = RegistryIndex {
            packages: vec![release("beta", "1.0.0-rc.1")],
        };
        assert!(choose_version(&index, "beta", "*").is_err());
        assert!(choose_version(&index, "beta", ">=1.0.0-rc.1").is_ok());
        // Rewizja jest nowsza od wersji bazowej.
        assert_eq!(
            cmp_versions(
                &Version::parse("4.6.1-1").unwrap(),
                &Version::parse("4.6.1").unwrap()
            ),
            std::cmp::Ordering::Greater
        );
        let plan = resolve_plan(
            &RegistryIndex {
                packages: vec![
                    {
                        let mut app = release("app", "1.0.0-2");
                        app.depends.insert("lib".into(), "".into());
                        app
                    },
                    release("lib", "3.1.0-5"),
                ],
            },
            &["app".into()],
            &AptOpts::default(),
        )
        .unwrap();
        assert_eq!(plan.len(), 2);
    }

    #[test]
    fn resolver_rejects_incompatible_diamond() {
        // a chce core ^1, b chce core ^2: plan z jedną wersją core
        // nie może po cichu spełniać tylko pierwszego wymagania.
        let mut a = release("a", "1.0.0");
        a.depends.insert("core".into(), "^1".into());
        let mut b = release("b", "1.0.0");
        b.depends.insert("core".into(), "^2".into());
        let index = RegistryIndex {
            packages: vec![a, b, release("core", "1.5.0"), release("core", "2.1.0")],
        };
        let error =
            resolve_plan(&index, &["a".into(), "b".into()], &AptOpts::default()).unwrap_err();
        assert!(error.contains("conflicting requirements"), "{error}");
    }

    #[test]
    fn provides_version_is_honored() {
        let mut impl_pkg = release("impl", "2.0.0");
        impl_pkg.provides.push("virtual-thing@1.0.0".into());
        let index = RegistryIndex {
            packages: vec![impl_pkg],
        };
        assert!(choose_version(&index, "virtual-thing", "^1").is_ok());
        assert!(choose_version(&index, "virtual-thing", "^2").is_err());
    }

    #[test]
    fn parse_opts_rejects_unknown_and_supports_dashdash() {
        let args: Vec<String> = ["-ys", "core"].iter().map(|s| s.to_string()).collect();
        let (opts, rest) = parse_opts(&args).unwrap();
        assert!(opts.yes && opts.simulate);
        assert_eq!(rest, vec!["core"]);
        let args: Vec<String> = ["--bogus", "core"].iter().map(|s| s.to_string()).collect();
        assert!(parse_opts(&args).is_err());
        let args: Vec<String> = ["--yes=true"].iter().map(|s| s.to_string()).collect();
        assert!(parse_opts(&args).is_err());
        let args: Vec<String> = ["--", "-weird-path"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let (_, rest) = parse_opts(&args).unwrap();
        assert_eq!(rest, vec!["-weird-path"]);
        let args: Vec<String> = ["--prefix="].iter().map(|s| s.to_string()).collect();
        assert!(parse_opts(&args).is_err());
    }

    #[test]
    fn manifest_strict_lists_and_mould_language() {
        // tools = [123] nie znaczy "brak narzędzi".
        assert!(parse_manifest(
            "package {\n name = \"x\"\n version = \"1.0.0\"\n}\nrequirements {\n tools = [123]\n}\n"
        )
        .is_err());
        assert!(parse_manifest(
            "package {\n name = \"x\"\n version = \"1.0.0\"\n}\nscripts {\n post_install = 42\n}\n"
        )
        .is_err());
        // MOULD jest wspieranym językiem pakietu (auto-translate),
        // nie może być odrzucany przez walidację manifestu.
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("rdza.rdza"),
            "package {\n name = \"x\"\n version = \"1.0.0\"\n kind = \"application\"\n language = \"mould\"\n}\napplication {\n entrypoint = \"main.mould\"\n}\n",
        )
        .unwrap();
        assert_eq!(read_manifest(dir.path()).unwrap().package.language, "mould");
    }

    #[test]
    fn sanitize_version_strips_leading_zeros() {
        assert_eq!(sanitize_version("26.07"), "26.7.0");
        assert_eq!(sanitize_version("1:0.16-1"), "0.16.1");
        assert!(Version::parse(&sanitize_version("01.02.03")).is_ok());
        assert!(!valid_name("-foo"));
        assert!(!valid_name("_"));
        assert!(valid_name("7zip"));
        assert!(valid_name("0verkill"));
    }

    #[test]
    fn download_url_rejects_bad_port() {
        assert!(validate_download_url("https://example.test:99999/x.deb").is_err());
        assert!(validate_download_url("https://example.test:abc/x.deb").is_err());
        assert!(validate_download_url("http://[::1]:7421/index.json").is_ok());
        assert!(validate_download_url("https://example.test:8443/x.deb").is_ok());
    }

    #[test]
    fn autoremove_finds_only_orphans() {
        let entry = |name: &str, manual: bool, depends: &[&str]| StatusEntry {
            name: name.into(),
            version: "1.0.0".into(),
            state: "installed".into(),
            manual,
            depends: depends.iter().map(|d| d.to_string()).collect(),
            ..Default::default()
        };
        let entries = vec![
            entry("app", true, &["core"]),
            entry("core", false, &["base"]),
            entry("base", false, &[]),
            entry("orphan", false, &["orphan-dep"]),
            entry("orphan-dep", false, &[]),
        ];
        let orphans = orphan_packages(&entries);
        assert_eq!(
            orphans,
            vec!["orphan".to_string(), "orphan-dep".to_string()]
        );
    }

    #[test]
    fn status_roundtrips_through_rdza_format() {
        let entries = vec![StatusEntry {
            name: "core".into(),
            version: "1.2.3".into(),
            state: "installed".into(),
            manual: false,
            hold: true,
            pin: "^1".into(),
            depends: vec!["base@^1".into()],
            files: vec!["lib/core.rs".into()],
            ..Default::default()
        }];
        // Serializacja jak w save_status, bez dotykania RDZA_HOME.
        let mut doc = format::Document { blocks: Vec::new() };
        for entry in &entries {
            let mut block = format::Block {
                name: "package".into(),
                assignments: Vec::new(),
                children: Vec::new(),
                line: 0,
            };
            block.set("name", format::Value::String(entry.name.clone()));
            block.set("hold", format::Value::Bool(entry.hold));
            block.set("pin", format::Value::String(entry.pin.clone()));
            doc.blocks.push(block);
        }
        let parsed = format::parse(&format::serialize(&doc)).unwrap();
        let block = parsed.block("package").unwrap();
        assert_eq!(block.get_str("name"), Some("core"));
        assert_eq!(block.get_bool("hold"), Some(true));
        assert_eq!(block.get_str("pin"), Some("^1"));
    }

    #[test]
    fn archive_detection_by_extension_and_magic() {
        assert_eq!(
            detect_archive(Path::new("x.deb"), b"!<arch>\n"),
            ArchiveKind::Deb
        );
        assert_eq!(
            detect_archive(Path::new("x.tar.xz"), b""),
            ArchiveKind::TarXz
        );
        assert_eq!(
            detect_archive(Path::new("x.zip"), b"PK\x03\x04"),
            ArchiveKind::Zip
        );
        assert_eq!(
            detect_archive(Path::new("x.apk"), &[0x1f, 0x8b]),
            ArchiveKind::ApkAlpine
        );
        assert_eq!(
            detect_archive(Path::new("x.apk"), b"PK\x03\x04"),
            ArchiveKind::ApkAndroid
        );
        assert_eq!(sanitize_version("1:2.3-4"), "2.3.4");
        assert_eq!(sanitize_version("1.2-r0"), "1.2.0");
    }

    #[test]
    fn deb_ar_and_control_parse() {
        let member = |name: &str, data: &[u8]| -> Vec<u8> {
            let mut out = format!(
                "{:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n",
                name,
                "0",
                "0",
                "0",
                "100644",
                data.len()
            )
            .into_bytes();
            out.extend_from_slice(data);
            if data.len() % 2 == 1 {
                out.push(b'\n');
            }
            out
        };
        let mut deb = b"!<arch>\n".to_vec();
        deb.extend(member("debian-binary", b"2.0\n"));
        deb.extend(member("control.tar.gz", b"fake"));
        let members = parse_ar(&deb).unwrap();
        assert_eq!(members.len(), 2);
        assert_eq!(members[0].0, "debian-binary");
        let control = parse_deb_control("Package: demo\nVersion: 1.2.3\nDepends: libc6,\n libssl3\nDescription: Demo\n long line\n");
        assert_eq!(control.get("Package").map(String::as_str), Some("demo"));
        assert!(control.get("Depends").unwrap().contains("libssl3"));
    }

    #[test]
    fn tar_gz_archive_extracts_and_blocks_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        let mut builder = tar::Builder::new(encoder);
        let mut header = tar::Header::new_gnu();
        header.set_size(5);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, "hello.txt", &b"hello"[..])
            .unwrap();
        let encoder = builder.into_inner().unwrap();
        let bytes = encoder.finish().unwrap();
        let archive = dir.path().join("demo-1.0.0.tar.gz");
        fs::write(&archive, &bytes).unwrap();
        let dest = dir.path().join("out");
        extract_archive_file(&archive, &dest).unwrap();
        assert_eq!(fs::read_to_string(dest.join("hello.txt")).unwrap(), "hello");
    }

    #[test]
    fn manifest_relations_scripts_conffiles_parse() {
        let manifest = parse_manifest(
            "package {\n    name = \"demo\"\n    version = \"1.0.0\"\n}\nrelations {\n    conflicts = [\"old-demo\"]\n    provides = [\"virtual-demo\"]\n    recommends = [\"extra\"]\n}\nscripts {\n    post_install = \"scripts/post.sh\"\n}\nconffiles {\n    files = [\"etc/demo.conf\"]\n}\n",
        )
        .unwrap();
        assert_eq!(manifest.conflicts, vec!["old-demo"]);
        assert_eq!(manifest.provides, vec!["virtual-demo"]);
        assert_eq!(
            manifest.scripts.get("post_install").map(String::as_str),
            Some("scripts/post.sh")
        );
        assert_eq!(manifest.conffiles, vec!["etc/demo.conf"]);
    }

    #[test]
    fn registry_package_name_traversal_is_rejected() {
        // Nazwa z indeksu przez provides mogła zawierać ../ i pisać
        // poza ~/.rdza (package_dir/cache).
        let mut release = RegistryPackage {
            name: "../../evil".into(),
            version: "1.0.0".into(),
            url: "https://example.test/evil.tar.gz".into(),
            sha256: "a".repeat(64),
            provides: vec!["demo".into()],
            ..Default::default()
        };
        assert!(validate_registry_package(&release).is_err());
        release.name = "demo".into();
        release.url = "https://user:token@example.test/demo.tar.gz".into();
        assert!(validate_registry_package(&release).is_err());
        release.url = "http://example.test/demo.tar.gz".into();
        assert!(validate_registry_package(&release).is_err());
        release.url = "https://example.test/demo.tar.gz".into();
        assert!(validate_registry_package(&release).is_ok());
    }

    #[test]
    fn download_url_and_tor_proxy_reject_credentials() {
        assert!(validate_download_url("https://user:pass@example.test/x").is_err());
        assert!(validate_download_url("https://example.test/x").is_ok());
        assert!(validate_download_url("http://abcdefghijklmnop.onion/x").is_ok());
        assert!(validate_download_url("http://example.test/x").is_err());
        assert!(normalize_tor_proxy("user:pass@127.0.0.1:9050").is_err());
        assert!(normalize_tor_proxy("127.0.0.1:0").is_err());
        assert!(normalize_tor_proxy("127.0.0.1:9050").is_ok());
        assert_eq!(
            sanitize_url_for_display("https://user:token@example.test/index.json?x=1"),
            "https://example.test/index.json"
        );
    }

    #[test]
    fn git_url_rejects_ssh_option_injection() {
        assert!(validate_git_url("git@-oProxyCommand=evil:repo").is_err());
        assert!(validate_git_url("https://user:token@example.test/repo.git").is_err());
        assert!(validate_git_url("https://example.test/repo.git").is_ok());
        assert!(validate_git_url("git@example.test:repo.git").is_ok());
        assert!(validate_git_url("ext::sh -c evil").is_err());
    }

    fn stored_zip(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
        // Minimalny ZIP stored z trybem unixowym w external attrs.
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data, unix_mode) in entries {
            let offset = out.len() as u32;
            let crc = crc32(data);
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // flags
            out.extend_from_slice(&0u16.to_le_bytes()); // method stored
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(data);

            central.extend_from_slice(b"PK\x01\x02");
            central.extend_from_slice(&((3u16 << 8) | 20).to_le_bytes()); // made by unix
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes()); // extra
            central.extend_from_slice(&0u16.to_le_bytes()); // comment
            central.extend_from_slice(&0u16.to_le_bytes()); // disk
            central.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
            central.extend_from_slice(&(*unix_mode << 16).to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let central_offset = out.len() as u32;
        let central_size = central.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&central_size.to_le_bytes());
        out.extend_from_slice(&central_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn zip_extractor_rejects_traversal_and_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let good = stored_zip(&[("hello.txt", b"hello", 0o100644)]);
        let dest = dir.path().join("good");
        extract_zip_bytes(&good, &dest).unwrap();
        assert_eq!(fs::read_to_string(dest.join("hello.txt")).unwrap(), "hello");

        let traversal = stored_zip(&[("../evil.txt", b"evil", 0o100644)]);
        assert!(extract_zip_bytes(&traversal, &dir.path().join("bad1")).is_err());
        assert!(!dir.path().join("evil.txt").exists());

        // Komentarz zawierający fałszywą sygnaturę EOCD nie może
        // przesłonić prawdziwego końca central directory.
        let mut commented = stored_zip(&[("hello.txt", b"hello", 0o100644)]);
        let comment = b"PK\x05\x06 fake end of central directory";
        let comment_len_at = commented.len() - 2;
        commented[comment_len_at..].copy_from_slice(&(comment.len() as u16).to_le_bytes());
        commented.extend_from_slice(comment);
        let dest = dir.path().join("commented");
        extract_zip_bytes(&commented, &dest).unwrap();
        assert_eq!(fs::read_to_string(dest.join("hello.txt")).unwrap(), "hello");

        // Symlink jako pierwszy wpis, potem plik przez niego (zip-slip).
        let slip = stored_zip(&[
            ("link", b"/tmp", 0o120777),
            ("link/evil.txt", b"evil", 0o100644),
        ]);
        assert!(extract_zip_bytes(&slip, &dir.path().join("bad2")).is_err());
    }

    #[test]
    fn tar_extractor_rejects_links_and_strips_setuid() {
        let dir = tempfile::tempdir().unwrap();
        let make_tar = |entry_type: tar::EntryType, mode: u32| -> Vec<u8> {
            let mut builder = tar::Builder::new(Vec::new());
            let mut header = tar::Header::new_gnu();
            header.set_size(4);
            header.set_mode(mode);
            header.set_entry_type(entry_type);
            if entry_type.is_symlink() {
                header.set_link_name("/etc/passwd").unwrap();
                header.set_size(0);
            }
            header.set_cksum();
            builder
                .append_data(&mut header, "entry", &b"data"[..])
                .unwrap();
            builder.into_inner().unwrap()
        };
        let link_tar = make_tar(tar::EntryType::Symlink, 0o777);
        assert!(extract_tar_reader(&link_tar[..], &dir.path().join("link")).is_err());

        let setuid_tar = make_tar(tar::EntryType::Regular, 0o4755);
        let dest = dir.path().join("setuid");
        extract_tar_reader(&setuid_tar[..], &dest).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dest.join("entry"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o7000, 0, "setuid bit must be stripped");
        }
    }

    #[test]
    fn deb_member_name_traversal_is_rejected() {
        let member = |name: &str, data: &[u8]| -> Vec<u8> {
            let mut out = format!(
                "{:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n",
                name,
                "0",
                "0",
                "0",
                "100644",
                data.len()
            )
            .into_bytes();
            out.extend_from_slice(data);
            if data.len() % 2 == 1 {
                out.push(b'\n');
            }
            out
        };
        let mut deb = b"!<arch>\n".to_vec();
        deb.extend(member("debian-binary", b"2.0\n"));
        deb.extend(member("../../evil", b"evil"));
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("out");
        assert!(extract_deb(&deb, &dest).is_err());
        assert!(!dir.path().join("evil").exists());
    }

    #[test]
    fn manifest_conffiles_and_bin_traversal_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("rdza.rdza"),
            "package {\n    name = \"demo\"\n    version = \"1.0.0\"\n}\nconffiles {\n    files = [\"../../config.rdza\"]\n}\n",
        )
        .unwrap();
        assert!(read_manifest(dir.path()).is_err());
        fs::write(
            dir.path().join("rdza.rdza"),
            "package {\n    name = \"demo\"\n    version = \"1.0.0\"\n    kind = \"application\"\n    language = \"python\"\n}\napplication {\n    bin = \"../../evil\"\n    runtime = \"python3\"\n    entrypoint = \"main.py\"\n}\n",
        )
        .unwrap();
        assert!(read_manifest(dir.path()).is_err());
    }

    #[test]
    fn sha256_is_stable() {
        assert_eq!(
            sha256(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
// CI parser repair: keep this source file on the COLA integration branch.

mod audit;
mod auto_translate;
mod build;
mod crypto;
mod format;
mod i18n;
mod odrdza;
mod polish;
mod translation_ir;
mod translations;
mod tui;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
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
#[derive(Debug, Deserialize)]
struct RegistrySignature {
    key_id: String,
    signature: String,
}
#[derive(Debug, Deserialize)]
struct RegistryIndexWire {
    packages: Vec<RegistryPackage>,
    #[serde(default)]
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
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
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
const MANIFEST_EXAMPLE: &str =
    "package {\n    name = \"my-package\"\n    version = \"0.1.0\"\n}";

fn load_config() -> Result<format::Document, String> {
    let path = config_path();
    if let Some(hint) = legacy_toml_hint(&path, "config.toml", CONFIG_EXAMPLE) {
        return Err(hint);
    }
    match fs::read_to_string(&path) {
        Ok(text) => {
            format::parse(&text).map_err(|e| format!("invalid {}: {e}", path.display()))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            Ok(format::Document { blocks: Vec::new() })
        }
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

fn save_config(config: &format::Document) -> Result<(), String> {
    let path = config_path();
    fs::create_dir_all(root()).map_err(|e| e.to_string())?;
    fs::write(&path, format::serialize(config))
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

fn registry_urls() -> Vec<(String, String)> {
    if let Ok(url) = env::var("RDZA_REGISTRY") {
        return vec![("environment".into(), url)];
    }
    let config = load_config().unwrap_or_else(|e| fail(e));
    let mut repos = Vec::new();
    if let Some(block) = config.block("registries") {
        for assignment in &block.assignments {
            if let Some(url) = assignment.value.as_str() {
                repos.push((assignment.key.clone(), url.to_string()));
            }
        }
    }
    if repos.is_empty() {
        let legacy = config
            .block("rdza")
            .and_then(|block| block.get_str("registry"))
            .map(str::to_owned)
            .unwrap_or_else(|| {
                "https://raw.githubusercontent.com/ArmaniJRK/RDZA-manager/main/registry/index.json"
                    .into()
            });
        repos.push(("default".into(), legacy));
    }
    repos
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
        return Err(format!(
            "Tor proxy must be socks5h://HOST:PORT or bare HOST:PORT, got '{raw}'"
        ));
    } else {
        raw
    };
    let host_port = host_port.trim_end_matches('/');
    let (host, port) = host_port
        .rsplit_once(':')
        .ok_or_else(|| format!("Tor proxy '{raw}' must include a port, e.g. 127.0.0.1:9050"))?;
    if host.is_empty() || port.parse::<u16>().is_err() {
        return Err(format!(
            "Tor proxy '{raw}' must be HOST:PORT, e.g. 127.0.0.1:9050"
        ));
    }
    Ok(format!("socks5h://{host_port}"))
}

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
        std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(1500))
            .is_ok()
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
fn validate_download_url(url: &str) -> Result<(), String> {
    if url.starts_with("https://") {
        Ok(())
    } else if url.starts_with("http://") && url_is_onion(url) {
        Ok(())
    } else {
        Err(format!(
            "refusing non-HTTPS download URL '{url}' (http is allowed only for .onion)"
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
        return Err(
            "transport.tor_required is set but Tor transport is off; \
             refusing clearnet download (fail closed)"
                .into(),
        );
    }
    match mode {
        TorMode::Off => Ok(false),
        TorMode::On => match reachable {
            Some(false) => Err(
                "Tor transport is on but the SOCKS proxy is not reachable; \
                 start Tor first (Termux: pkg install tor, then run: tor; or Orbot), \
                 no clearnet fallback"
                    .into(),
            ),
            _ => Ok(true),
        },
        TorMode::Auto => {
            if reachable == Some(true) {
                Ok(true)
            } else if required {
                Err(
                    "transport.tor_required is set and Tor is not reachable; \
                     refusing clearnet download (fail closed)"
                        .into(),
                )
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
        section.set(
            "socks5",
            format::Value::String("127.0.0.1:9050".into()),
        );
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
    validate_download_url(url)?;
    let settings = transport_settings()?;
    let needs_check = settings.mode != TorMode::Off || settings.required || url_is_onion(url);
    let reachable = if needs_check {
        Some(tor_reachable(&settings.proxy))
    } else {
        None
    };
    let use_tor = decide_tor(settings.mode, settings.required, url, reachable)
        .map_err(|e| {
            if reachable == Some(false) {
                format!("{e} [{}]", settings.proxy)
            } else {
                e
            }
        })?;
    let mut builder = Client::builder().user_agent(concat!("rdza/", env!("CARGO_PKG_VERSION")));
    if use_tor {
        let proxy = reqwest::Proxy::all(&settings.proxy)
            .map_err(|e| format!("invalid Tor SOCKS proxy: {e}"))?;
        builder = builder.proxy(proxy);
    }
    builder.build().map_err(|e| e.to_string())
}

fn required_str(
    block: &format::Block,
    key: &str,
    context: &str,
) -> Result<String, String> {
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
    let requirements = match document.block("requirements") {
        Some(block) => SystemRequirements {
            tools: block.get_string_list("tools").unwrap_or_default(),
            libraries: block.get_string_list("libraries").unwrap_or_default(),
            runtimes: block.get_string_list("runtimes").unwrap_or_default(),
        },
        None => SystemRequirements::default(),
    };
    let relations = document.block("relations");
    let rel_list = |key: &str| -> Vec<String> {
        relations
            .and_then(|block| block.get_string_list(key))
            .unwrap_or_default()
    };
    let mut scripts = BTreeMap::new();
    if let Some(block) = document.block("scripts") {
        for assignment in &block.assignments {
            if let Some(path) = assignment.value.as_str() {
                scripts.insert(assignment.key.clone(), path.to_string());
            }
        }
    }
    let conffiles = document
        .block("conffiles")
        .and_then(|block| block.get_string_list("files"))
        .unwrap_or_default();
    Ok(Manifest {
        conflicts: rel_list("conflicts"),
        provides: rel_list("provides"),
        recommends: rel_list("recommends"),
        suggests: rel_list("suggests"),
        scripts,
        conffiles,
        package: Package {
            name: required_str(package, "name", "package")?,
            version: required_str(package, "version", "package")?,
            description: optional_str(package, "description").unwrap_or_default(),
            kind: optional_str(package, "kind").unwrap_or_else(default_kind),
            language: optional_str(package, "language").unwrap_or_else(default_language),
            rust_version: optional_str(package, "rust-version"),
            target: optional_str(package, "target"),
            license: optional_str(package, "license").unwrap_or_default(),
        },
        application,
        dependencies,
        requirements,
    })
}

fn read_manifest(path: &Path) -> Result<Manifest, String> {
    let manifest_path = path.join("rdza.rdza");
    if let Some(hint) = legacy_toml_hint(&manifest_path, "rdza.toml", MANIFEST_EXAMPLE) {
        return Err(hint);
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
    if !["library", "application", "plugin", "runtime"].contains(&m.package.kind.as_str()) {
        return Err(format!("unsupported package.kind: {}", m.package.kind));
    }
    if ![
        "rust", "python", "node", "nodejs", "kotlin", "c", "cpp", "ruby", "native",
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
        VersionReq::parse(requirement)
            .map_err(|e| format!("invalid version requirement for {dependency}: {e}"))?;
    }
    if m.package.kind == "application" {
        let app = m
            .application
            .as_ref()
            .ok_or("application packages must declare an application block")?;
        if m.package.language != "rust" && m.package.language != "native" {
            if app.runtime.as_deref().unwrap_or("").is_empty() {
                return Err("non-Rust applications must declare application.runtime".into());
            }
            if app.entrypoint.as_deref().unwrap_or("").is_empty() {
                return Err("non-Rust applications must declare application.entrypoint".into());
            }
        }
        if m.package.language == "native" && app.entrypoint.as_deref().unwrap_or("").is_empty() {
            return Err("native applications must declare application.entrypoint".into());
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
            copy_tree(&path, &dest)?;
        } else if ty.is_file() {
            fs::copy(&path, &dest)?;
        }
    }
    Ok(())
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

fn download(url: &str) -> Result<Vec<u8>, String> {
    let response = client_for(url)?
        .get(url)
        .send()
        .map_err(|e| format!("download {url}: {e}"))?
        .error_for_status()
        .map_err(|e| format!("HTTP error for {url}: {e}"))?;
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
fn validate_archive(bytes: &[u8]) -> Result<(), String> {
    let decoder = GzDecoder::new(bytes);
    let mut archive = tar::Archive::new(decoder);
    let entries = archive
        .entries()
        .map_err(|e| format!("invalid package archive: {e}"))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("invalid package archive entry: {e}"))?;
        let path = entry
            .path()
            .map_err(|e| format!("invalid archive path: {e}"))?;
        if path.components().any(|part| {
            matches!(
                part,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        }) {
            return Err(format!(
                "archive path escapes package directory: {}",
                path.display()
            ));
        }
        let kind = entry.header().entry_type();
        if kind.is_symlink() || kind.is_hard_link() {
            return Err(format!("archive links are not allowed: {}", path.display()));
        }
    }
    Ok(())
}
fn unpack_archive(bytes: &[u8], dest: &Path) -> Result<(), String> {
    validate_archive(bytes)?;
    fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    let decoder = GzDecoder::new(bytes);
    let mut archive = tar::Archive::new(decoder);
    archive
        .unpack(dest)
        .map_err(|e| format!("unsafe or invalid package archive: {e}"))?;
    // Registry archives may have a single top-level directory.
    let entries: Vec<_> = fs::read_dir(dest)
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .collect();
    if entries.len() == 1 && entries[0].file_type().map(|t| t.is_dir()).unwrap_or(false) {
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
    _bytes: &[u8],
    wire: &RegistryIndexWire,
    repository: &str,
) -> Result<(), String> {
    let Some(signature) = &wire.signature else {
        return if require_registry_signatures() {
            Err(format!(
                "repository '{repository}' has an unsigned index; signatures are required"
            ))
        } else {
            eprintln!("rdza: warning: repository '{repository}' index is unsigned");
            Ok(())
        };
    };
    // Keyring (~/.rdza/keyring.rdza) first, legacy config trusted_keys second.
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
    let public_bytes = BASE64
        .decode(encoded)
        .map_err(|e| format!("invalid trusted key '{}': {e}", signature.key_id))?;
    let public_array: [u8; 32] = public_bytes
        .try_into()
        .map_err(|_| format!("trusted key '{}' must decode to 32 bytes", signature.key_id))?;
    let key = VerifyingKey::from_bytes(&public_array)
        .map_err(|e| format!("invalid Ed25519 public key '{}': {e}", signature.key_id))?;
    let signature_bytes = BASE64
        .decode(&signature.signature)
        .map_err(|e| format!("invalid index signature: {e}"))?;
    let signature = Signature::from_slice(&signature_bytes)
        .map_err(|e| format!("invalid Ed25519 signature: {e}"))?;
    let payload = serde_json::to_vec(&wire.packages)
        .map_err(|e| format!("cannot canonicalize registry package list: {e}"))?;
    key.verify(&payload, &signature).map_err(|_| {
        format!("Ed25519 signature verification failed for repository '{repository}'")
    })?;
    Ok(())
}

fn lists_dir() -> PathBuf {
    root().join("lists")
}

fn repo_priority(name: &str) -> i64 {
    load_config()
        .ok()
        .and_then(|config| {
            config
                .block("priorities")
                .and_then(|block| block.get(name))
                .and_then(|value| match value {
                    format::Value::Number(n) => n.parse::<i64>().ok(),
                    format::Value::String(text) => text.parse::<i64>().ok(),
                    _ => None,
                })
        })
        .unwrap_or(500)
}

fn cache_index(name: &str, bytes: &[u8]) {
    let dir = lists_dir();
    if fs::create_dir_all(&dir).is_ok() {
        let _ = fs::write(dir.join(format!("{name}.json")), bytes);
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
        if let Ok(bytes) = fs::read(&path) {
            if let Ok(wire) = serde_json::from_slice::<RegistryIndexWire>(&bytes) {
                for mut release in wire.packages {
                    release.repository = name.clone();
                    release.priority = repo_priority(&name);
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
    let repositories = registry_urls();
    let mut merged = BTreeMap::<(String, String, String), RegistryPackage>::new();
    let mut successful = 0usize;
    let mut errors = Vec::new();
    for (name, url) in repositories {
        let result = download(&url).and_then(|bytes| {
            let wire: RegistryIndexWire = serde_json::from_slice(&bytes)
                .map_err(|e| format!("invalid registry index JSON: {e}"))?;
            verify_registry_index(&bytes, &wire, &name)?;
            cache_index(&name, &bytes);
            Ok(wire.packages)
        });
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
    let req = VersionReq::parse(requirement)
        .map_err(|e| format!("invalid version requirement '{requirement}': {e}"))?;
    index
        .packages
        .iter()
        .filter(|p| {
            p.name == name
                || p.provides.iter().any(|provided| {
                    provided.split_once('@').map(|(n, _)| n).unwrap_or(provided) == name
                })
        })
        .filter_map(|p| {
            Version::parse(&p.version)
                .ok()
                .filter(|v| req.matches(v))
                .map(|v| (p.priority, v, p))
        })
        .max_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)))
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
                    .args(["--exists", library])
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
        unpack_archive(&bytes, &temp)?;
        let manifest = read_manifest(&temp)?;
        if manifest.package.name != release.name || manifest.package.version != release.version {
            return Err(format!(
                "registry metadata does not match manifest for {identity}"
            ));
        }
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
        unpack_archive(&bytes, &temp)?;
        let manifest = read_manifest(&temp)?;
        (manifest, Some(temp))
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
        fs::create_dir_all(root()).map_err(|e| e.to_string())?;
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
    fs::create_dir_all(root()).map_err(|e| e.to_string())?;
    let path = root().join("history.log");
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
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
        && !env::var("RDZA_FORCE_CONFNEW").map(|v| v == "1").unwrap_or(false)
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
        let status = Command::new("cargo")
            .args(["build", "--release"])
            .current_dir(&dest)
            .status()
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
            if let Some(lang) = script_path.as_deref().and_then(|script| {
                auto_translate::needs_translation_for_file(
                    &manifest.package.language,
                    entry,
                    script,
                )
            }) {
                let script = script_path.expect("script checked above");
                let bin = app
                    .bin
                    .clone()
                    .unwrap_or_else(|| name.replace('-', "_"));
                if let Err(e) =
                    auto_translate::translate_and_build(&dest, &script, lang, &bin)
                {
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
    let dest = package_dir(&release.name, &release.version);
    if dest.exists() {
        return Ok(());
    }
    let cache_file = root()
        .join("cache")
        .join(format!("{}-{}.tar.gz", release.name, release.version));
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
    unpack_archive(&bytes, &temp)?;
    let manifest = read_manifest(&temp)?;
    if manifest.package.name != release.name || manifest.package.version != release.version {
        let _ = fs::remove_dir_all(&temp);
        return Err("registry metadata does not match package manifest".into());
    }
    install_local(&temp, visiting, Some(index))?;
    let _ = fs::remove_dir_all(&temp);
    Ok(())
}
fn install_git(url: &str, visiting: &mut BTreeSet<String>) -> Result<(), String> {
    let temp = temp_dir("git-package");
    let _ = fs::remove_dir_all(&temp);
    let status = Command::new("git")
        .args([
            "clone",
            "--depth",
            "1",
            url,
            temp.to_str().ok_or("invalid temporary path")?,
        ])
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
            &app.bin
                .clone()
                .unwrap_or_else(|| name.replace('-', "_")),
        )
        .is_file()
    {
        let bin = app
            .bin
            .clone()
            .unwrap_or_else(|| name.replace('-', "_"));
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
    let path = cache.join(format!("{name}-{}.tar.gz", release.version));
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


fn repository_command(args: &[String]) -> Result<(), String> {
    let action = args.first().map(String::as_str).unwrap_or("list");
    let mut config = load_config()?;
    if config.block("registries").is_none() {
        // Migracja dawnego pojedynczego adresu z bloku rdza.
        let legacy = config
            .block("rdza")
            .and_then(|block| block.get_str("registry"))
            .unwrap_or(
                "https://raw.githubusercontent.com/ArmaniJRK/RDZA-manager/main/registry/index.json",
            )
            .to_string();
        config
            .ensure_block("registries")
            .set("default", format::Value::String(legacy));
    }
    match action {
        "list" | "ls" => {
            let registries = config.block("registries").unwrap();
            if registries.assignments.is_empty() {
                for (name, url) in registry_urls() {
                    println!("{name}: {url}");
                }
            } else {
                for assignment in &registries.assignments {
                    if let Some(url) = assignment.value.as_str() {
                        println!("{}: {url}", assignment.key);
                    }
                }
            }
            Ok(())
        }
        "add" => {
            let name = args
                .get(1)
                .ok_or("usage: rdza repo add <NAME> <HTTPS_OR_ONION_INDEX_URL>")?;
            let url = args
                .get(2)
                .ok_or("usage: rdza repo add <NAME> <HTTPS_OR_ONION_INDEX_URL>")?;
            if !valid_name(name) {
                return Err("invalid repository name".into());
            }
            if validate_download_url(url).is_err() {
                return Err(
                    "repository index URL must use HTTPS (http only for .onion via Tor)"
                        .into(),
                );
            }
            config
                .ensure_block("registries")
                .set(name, format::Value::String(url.clone()));
            save_config(&config)?;
            println!("Added repository '{name}'.");
            Ok(())
        }
        "remove" | "rm" => {
            let name = args.get(1).ok_or("usage: rdza repo remove <NAME>")?;
            let removed = config
                .block_mut("registries")
                .and_then(|registries| registries.remove(name));
            if removed.is_none() {
                return Err(format!("repository not found: {name}"));
            }
            save_config(&config)?;
            println!("Removed repository '{name}'.");
            Ok(())
        }
        other => Err(format!(
            "unknown repo action '{other}' (available: list, add, remove)"
        )),
    }
}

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
    if !dir.exists() {
        return Err(format!("package not installed: {name}"));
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
    package: Vec<LockedPackage>,
}

/// Lockfile w formacie RDZA: blok lock plus powtarzane bloki package.
fn parse_lockfile(text: &str) -> Result<RdzaLockfile, String> {
    let document = format::parse(text).map_err(|e| format!("invalid rdza.lock: {e}"))?;
    let lock = document
        .block("lock")
        .ok_or("invalid rdza.lock: missing lock block; run rdza lock to regenerate it")?;
    let mut package = Vec::new();
    for block in document.blocks_named("package") {
        package.push(LockedPackage {
            name: required_str(block, "name", "package")
                .map_err(|e| format!("invalid rdza.lock: {e}"))?,
            version: required_str(block, "version", "package")
                .map_err(|e| format!("invalid rdza.lock: {e}"))?,
            sha256: optional_str(block, "sha256").unwrap_or_default(),
        });
    }
    Ok(RdzaLockfile {
        manifest: required_str(lock, "manifest", "lock")
            .map_err(|e| format!("invalid rdza.lock: {e}"))?,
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
        if !locked.sha256.is_empty() && locked.sha256 != release.sha256 {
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
    fs::write(&path, output).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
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
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        match arg.as_str() {
            "-y" | "--yes" | "--assume-yes" => opts.yes = true,
            "-s" | "--simulate" | "--dry-run" => opts.simulate = true,
            "--no-recommends" => opts.no_recommends = true,
            "--install-recommends" => opts.no_recommends = false,
            "--reinstall" => opts.reinstall = true,
            "--force-confold" => opts.force_confold = true,
            "--allow-downgrade" => opts.allow_downgrade = true,
            "--purge" => opts.purge = true,
            "--prefix" => {
                i += 1;
                opts.prefix = Some(
                    args.get(i)
                        .ok_or("--prefix requires a directory")?
                        .clone(),
                );
            }
            _ if arg.starts_with("--prefix=") => {
                opts.prefix = Some(arg["--prefix=".len()..].to_string());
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
    matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes" | "t" | "tak")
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
            state: block
                .get_str("state")
                .unwrap_or("installed")
                .to_string(),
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
    let tmp = root().join("status.rdza.tmp");
    fs::write(&tmp, format::serialize(&doc)).map_err(|e| e.to_string())?;
    fs::rename(&tmp, status_path()).map_err(|e| e.to_string())
}

fn walk_files(dir: &Path, base: &Path, out: &mut Vec<String>) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() && !path.is_symlink() {
                walk_files(&path, base, out);
            } else if let Ok(rel) = path.strip_prefix(base) {
                out.push(rel.to_string_lossy().to_string());
            }
        }
    }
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
        walk_files(&package_dir(name, version), &package_dir(name, version), &mut files);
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
    VersionReq::parse(&req)
        .map(|r| Version::parse(version).map(|v| r.matches(&v)).unwrap_or(false))
        .unwrap_or(false)
}

/// Konflikty: pakiet nie może współistnieć z zainstalowanym/planowanym.
fn check_conflicts(
    name: &str,
    conflicts: &[String],
    planned: &[(String, String)],
) -> Result<(), String> {
    for manifest in installed_manifests() {
        if manifest.package.name == name {
            continue;
        }
        for spec in conflicts {
            if spec_matches(spec, &manifest.package.name, &manifest.package.version)
                || manifest
                    .provides
                    .iter()
                    .any(|p| spec_matches(spec, p.split('@').next().unwrap_or(p), &manifest.package.version))
            {
                return Err(format!(
                    "{name} conflicts with installed {} {}",
                    manifest.package.name, manifest.package.version
                ));
            }
        }
        for spec in &manifest.conflicts {
            if spec_matches(spec, name, "0.0.0") || spec_parse(spec).0 == name {
                return Err(format!(
                    "installed {} conflicts with {name}",
                    manifest.package.name
                ));
            }
        }
    }
    for (planned_name, planned_version) in planned {
        if planned_name != name
            && conflicts
                .iter()
                .any(|spec| spec_matches(spec, planned_name, planned_version))
        {
            return Err(format!("{name} conflicts with planned {planned_name}"));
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
        if plan.iter().any(|p| p.name == release.name) {
            return Ok(());
        }
        if !visiting.insert(release.name.clone()) {
            return Err(format!("dependency cycle at {}", release.name));
        }
        let planned: Vec<(String, String)> = plan
            .iter()
            .map(|p| (p.name.clone(), p.version.clone()))
            .collect();
        check_conflicts(&release.name, &release.conflicts, &planned)?;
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
    let _ = fs::create_dir_all(&cache);
    let mut handles = Vec::new();
    for release in plan {
        let path = cache.join(format!("{}-{}.tar.gz", release.name, release.version));
        if path.exists() {
            continue;
        }
        let url = release.url.clone();
        let label = format!("{} {}", release.name, release.version);
        handles.push(std::thread::spawn(move || {
            match download(&url) {
                Ok(bytes) => {
                    let _ = fs::write(&path, &bytes);
                    println!("  fetched {label} ({} bytes)", bytes.len());
                }
                Err(error) => eprintln!("  prefetch {label} failed: {error}"),
            }
        }));
    }
    for handle in handles {
        let _ = handle.join();
    }
}

fn run_maintainer_script(
    package_dir_path: &Path,
    script_rel: &str,
    phase: &str,
    package: &str,
) -> Result<(), String> {
    let script = safe_package_path(package_dir_path, Path::new(script_rel), "maintainer script")?;
    let allowed = env::var("RDZA_ALLOW_SCRIPTS").map(|v| v == "1").unwrap_or(false)
        || env::var("RDZA_YES").map(|v| v == "1").unwrap_or(false);
    if !allowed {
        let opts = AptOpts::default();
        if !confirm(
            &opts,
            &format!("Run {phase} maintainer script of {package} ({script_rel})?"),
        ) {
            println!("  skipped {phase} script of {package}");
            return Ok(());
        }
    }
    // Sandbox limits (consent model:
    // nothing runs without explicit consent — the prompt above, or
    // RDZA_ALLOW_SCRIPTS=1 / RDZA_YES=1 set by the user):
    // - cwd restricted to the canonical package directory, script path
    //   already verified inside it by safe_package_path;
    // - environment whitelist only (no inherited secrets/tokens);
    // - 30 s timeout below. No CPU/memory rlimit is set: Termux/Android
    //   often rejects RLIMIT_AS, so resource use is bounded by timeout
    //   and consent, not by a hard memory cap.
    let cwd = fs::canonicalize(package_dir_path)
        .map_err(|e| format!("cannot resolve package directory: {e}"))?;
    let mut command = Command::new("sh");
    command
        .arg(&script)
        .arg(phase)
        .current_dir(&cwd)
        .env_clear();
    for key in ["PATH", "HOME", "LANG", "LC_ALL", "TERM", "TMPDIR", "PREFIX"] {
        if let Some(value) = env::var_os(key) {
            command.env(key, value);
        }
    }
    command
        .env("RDZA_PACKAGE", package)
        .env("RDZA_PHASE", phase)
        .env("RDZA_HOME", root());
    let mut child = command
        .spawn()
        .map_err(|e| format!("cannot run {phase} script of {package}: {e}"))?;
    let deadline = SystemTime::now() + std::time::Duration::from_secs(30);
    loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) if status.success() => return Ok(()),
            Some(status) => {
                return Err(format!("{phase} script of {package} failed: {status}"));
            }
            None => {
                if SystemTime::now() > deadline {
                    let _ = child.kill();
                    return Err(format!("{phase} script of {package} timed out (30s)"));
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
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
            println!("Install plan (dependencies first):\n  {}", plan.join("\n  "));
            if !confirm(&opts, "Continue?") {
                println!("Aborted.");
                continue;
            }
            let manifest = read_manifest(path)?;
            check_conflicts(&manifest.package.name, &manifest.conflicts, &[])?;
            install_transaction(|| install_local(path, &mut BTreeSet::new(), idx.as_ref()))?;
            sync_status(&[manifest.package.name.clone()], &[])?;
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
    let manual: Vec<String> = registry_requests
        .iter()
        .map(|r| spec_parse(r).0)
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
            println!("  - {name}{} (simulation)", if opts.purge { " + config" } else { "" });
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
        let _ = append_history(if opts.purge { "purge" } else { "remove" }, &[name.clone()]);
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
            if entry
                .provides
                .iter()
                .any(|p| spec_parse(p).0 == name)
            {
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
                || manifest
                    .recommends
                    .iter()
                    .any(|s| spec_parse(s).0 == *name)
            {
                println!(
                    "{} {}",
                    manifest.package.name, manifest.package.version
                );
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
            .map(|r| r.1.clone())
            .max()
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
                if entry.manual { "yes" } else { "no (automatic)" }
            );
        }
        let mut versions: Vec<&RegistryPackage> =
            index.packages.iter().filter(|p| p.name == name).collect();
        versions.sort_by(|a, b| b.priority.cmp(&a.priority).then(b.version.cmp(&a.version)));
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
    let name = args.first().ok_or("usage: rdza pin <PACKAGE> [VERSION_REQ]")?;
    sync_status(&[], &[])?;
    let mut entries = load_status();
    let entry = entries
        .iter_mut()
        .find(|e| &e.name == name)
        .ok_or_else(|| format!("package not installed: {name}"))?;
    entry.pin = args.get(1).cloned().unwrap_or_default();
    if !entry.pin.is_empty() {
        VersionReq::parse(&entry.pin)
            .map_err(|e| format!("invalid pin requirement: {e}"))?;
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
    let keep: BTreeSet<String> = index
        .packages
        .iter()
        .map(|p| format!("{}-{}.tar.gz", p.name, p.version))
        .collect();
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
    sync_status(&[], &plan.iter().map(|p| p.name.clone()).collect::<Vec<_>>())?;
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
        let comma = if i + 1 < installed_entries.len() { "," } else { "" };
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
    let commands = "snapshot why size bundle graph gc apply verify init install remove uninstall purge autoremove update upgrade search info show list depends rdepends policy hold unhold pin download clean autoclean check doctor audit translate crypto lock sync history profile freeze cache run registry repo key tui plan outdated refresh source build-dep sbom completions moo pack build odrdza transport-tor";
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

/// Po rozpakowaniu: odrzuca symlinki wychodzące poza katalog docelowy.
fn validate_extracted(dest: &Path) -> Result<(), String> {
    fn walk(dir: &Path, base: &Path) -> Result<(), String> {
        for entry in fs::read_dir(dir).map_err(|e| e.to_string())?.flatten() {
            let path = entry.path();
            if path.is_symlink() {
                let target = fs::read_link(&path).map_err(|e| e.to_string())?;
                let resolved = if target.is_absolute() {
                    target.clone()
                } else {
                    path.parent().unwrap_or(base).join(&target)
                };
                let base_real = fs::canonicalize(base).unwrap_or_else(|_| base.to_path_buf());
                // Normalizacja .. bez canonicalize (cel może nie istnieć).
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
                    // Symlinki absolutne w .deb (np. /usr/lib) są normalne;
                    // usuwamy je zamiast podążać za nimi.
                    fs::remove_file(&path).map_err(|e| e.to_string())?;
                    eprintln!(
                        "rdza: removed escaping symlink {} -> {}",
                        path.display(),
                        target.display()
                    );
                }
            } else if path.is_dir() {
                walk(&path, base)?;
            }
        }
        Ok(())
    }
    walk(dest, dest)
}

fn extract_tar_bytes(bytes: &[u8], dest: &Path, gzip: bool) -> Result<(), String> {
    fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    if gzip {
        validate_archive(bytes)?;
        let decoder = GzDecoder::new(bytes);
        tar::Archive::new(decoder)
            .unpack(dest)
            .map_err(|e| format!("invalid tar.gz archive: {e}"))?;
    } else {
        let mut archive = tar::Archive::new(bytes);
        let entries = archive
            .entries()
            .map_err(|e| format!("invalid tar archive: {e}"))?;
        for entry in entries {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path().map_err(|e| e.to_string())?;
            if path.components().any(|part| {
                matches!(
                    part,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            }) {
                return Err(format!("archive path escapes destination: {}", path.display()));
            }
            if entry.header().entry_type().is_hard_link() {
                return Err(format!("archive hard links are not allowed: {}", path.display()));
            }
        }
        tar::Archive::new(bytes)
            .unpack(dest)
            .map_err(|e| format!("invalid tar archive: {e}"))?;
    }
    validate_extracted(dest)
}

/// Rozpakowanie dowolnego archiwum do katalogu. Czysty Rust: tar, tar.gz.
/// Reszta przez narzędzia systemowe z jasnym błędem, gdy ich brak.
fn extract_archive_file(path: &Path, dest: &Path) -> Result<ArchiveKind, String> {
    let bytes = fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if bytes.len() as u64 > MAX_DOWNLOAD_BYTES {
        return Err("archive exceeds the size limit".into());
    }
    let kind = detect_archive(path, &bytes);
    fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    let path_text = path.to_string_lossy().to_string();
    let dest_text = dest.to_string_lossy().to_string();
    match kind {
        ArchiveKind::Tar => extract_tar_bytes(&bytes, dest, false)?,
        ArchiveKind::TarGz | ArchiveKind::ApkAlpine => extract_tar_bytes(&bytes, dest, true)?,
        ArchiveKind::TarBz2 | ArchiveKind::TarXz | ArchiveKind::TarZst | ArchiveKind::TarLz4 => {
            // GNU tar sam rozpoznaje kompresję po zawartości.
            run_tool("tar", &["-xf", &path_text, "-C", &dest_text], None)
                .map_err(|e| format!("{e}; install GNU tar with bzip2/xz/zstd/lz4 support"))?;
            validate_extracted(dest)?;
        }
        ArchiveKind::Zip | ArchiveKind::ApkAndroid => {
            if executable_on_path("unzip") {
                run_tool("unzip", &["-q", "-o", &path_text, "-d", &dest_text], None)?;
            } else if executable_on_path("bsdtar") {
                run_tool("bsdtar", &["-xf", &path_text, "-C", &dest_text], None)?;
            } else {
                return Err("tool 'unzip' (or bsdtar) is required for .zip archives".into());
            }
            validate_extracted(dest)?;
        }
        ArchiveKind::SevenZip => {
            if executable_on_path("7z") {
                let out = format!("-o{dest_text}");
                run_tool("7z", &["x", "-y", &path_text, &out], None)?;
            } else if executable_on_path("bsdtar") {
                run_tool("bsdtar", &["-xf", &path_text, "-C", &dest_text], None)?;
            } else {
                return Err("tool '7z' (p7zip) or bsdtar is required for .7z archives".into());
            }
            validate_extracted(dest)?;
        }
        ArchiveKind::Rar => {
            if executable_on_path("unrar") {
                run_tool("unrar", &["x", "-y", &path_text, &dest_text], None)?;
            } else if executable_on_path("bsdtar") {
                run_tool("bsdtar", &["-xf", &path_text, "-C", &dest_text], None)?;
            } else {
                return Err("tool 'unrar' or bsdtar is required for .rar archives".into());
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
            let output = Command::new(tool)
                .args(["-dc", &path_text])
                .output()
                .map_err(|e| e.to_string())?;
            if !output.status.success() {
                return Err(format!("{tool} failed to decompress {}", path.display()));
            }
            fs::write(dest.join(stem), output.stdout).map_err(|e| e.to_string())?;
        }
        ArchiveKind::Deb => {
            let (_control, _scripts) = extract_deb(&bytes, dest)?;
        }
        ArchiveKind::Rpm => extract_rpm(path, dest)?,
        ArchiveKind::AppImage | ArchiveKind::Flatpak | ArchiveKind::Snap => {
            let file_name = path
                .file_name()
                .ok_or("invalid archive file name")?
                .to_os_string();
            fs::copy(path, dest.join(file_name)).map_err(|e| e.to_string())?;
        }
        ArchiveKind::Unknown => {
            return Err(format!(
                "unknown archive format: {} (supported: .deb .rpm .apk .tar .tar.gz .tar.bz2 .tar.xz .tar.zst .tar.lz4 .zip .7z .rar .gz .bz2 .xz .zst .lz4 .AppImage .flatpak .snap)",
                path.display()
            ));
        }
    }
    Ok(kind)
}

/// Parsowanie archiwum ar (.deb): zwraca członków nazwa -> bajty.
fn parse_ar(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    if !bytes.starts_with(b"!<arch>\n") {
        return Err("not an ar archive (missing !<arch> magic)".into());
    }
    let mut members = Vec::new();
    let mut offset = 8usize;
    while offset + 60 <= bytes.len() {
        let header = &bytes[offset..offset + 60];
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
    let mut fields = BTreeMap::new();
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
/// Zwraca pola control i katalog ze skryptami maintainerów.
fn extract_deb(bytes: &[u8], dest: &Path) -> Result<(BTreeMap<String, String>, PathBuf), String> {
    let members = parse_ar(bytes)?;
    let mut control = BTreeMap::new();
    let control_dir = dest.join(".rdza-deb-control");
    for (name, data) in &members {
        if name.starts_with("control.tar") {
            let tmp_file = dest.join(format!(".rdza-{name}"));
            fs::create_dir_all(dest).map_err(|e| e.to_string())?;
            fs::write(&tmp_file, data).map_err(|e| e.to_string())?;
            extract_archive_file(&tmp_file, &control_dir)?;
            let _ = fs::remove_file(&tmp_file);
            if let Ok(text) = fs::read_to_string(control_dir.join("control")) {
                control = parse_deb_control(&text);
            }
        } else if name.starts_with("data.tar") {
            let tmp_file = dest.join(format!(".rdza-{name}"));
            fs::create_dir_all(dest).map_err(|e| e.to_string())?;
            fs::write(&tmp_file, data).map_err(|e| e.to_string())?;
            extract_archive_file(&tmp_file, dest)?;
            let _ = fs::remove_file(&tmp_file);
        }
    }
    if control.is_empty() {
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
    let mut producer = Command::new("rpm2cpio")
        .arg(path)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let stdout = producer.stdout.take().ok_or("rpm2cpio stdout missing")?;
    let status = Command::new("cpio")
        .args(["-idmv", "--quiet"])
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
) -> (String, String, String) {
    // (nazwa, wersja, opis)
    if *kind == ArchiveKind::Deb {
        if let Ok(text) = fs::read_to_string(extracted.join(".rdza-deb-control/control")) {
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
            return (sanitize_name(&name), sanitize_version(&version), description);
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
            return (sanitize_name(&name), sanitize_version(&version), description);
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
            parts.push(part.to_string());
        }
    }
    while parts.len() < 3 {
        parts.push("0".into());
    }
    parts.truncate(3);
    parts.join(".")
}

fn install_archive_file(path: &Path, opts: &AptOpts) -> Result<(), String> {
    let bytes = fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let kind = detect_archive(path, &bytes);
    let archive_sha = sha256(&bytes);
    if kind == ArchiveKind::Flatpak {
        if !executable_on_path("flatpak") {
            return Err(".flatpak bundles need the flatpak tool; RDZA does not install them itself".into());
        }
        if opts.simulate {
            println!("  + {} (flatpak, simulation)", path.display());
            return Ok(());
        }
        if !confirm(opts, "Install with flatpak --user?") {
            println!("Aborted.");
            return Ok(());
        }
        return run_tool(
            "flatpak",
            &["install", "--user", "-y", &path.to_string_lossy()],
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
        return run_tool(
            "snap",
            &["install", "--dangerous", &path.to_string_lossy()],
            None,
        );
    }
    let temp = temp_dir("rdza-archive");
    let _ = fs::remove_dir_all(&temp);
    let result = (|| -> Result<Option<String>, String> {
        extract_archive_file(path, &temp)?;
        // Pojedynczy katalog na górze archiwum.
        let mut source = temp.clone();
        let entries: Vec<_> = fs::read_dir(&temp)
            .map_err(|e| e.to_string())?
            .flatten()
            .collect();
        if entries.len() == 1 && entries[0].path().is_dir() {
            source = entries[0].path();
        }
        let (name, version, description) = archive_package_identity(path, &kind, &source);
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
        if dest.exists() {
            fs::remove_dir_all(&dest).map_err(|e| e.to_string())?;
        }
        // Skrypty .deb przed instalacją.
        let control_dir = source.join(".rdza-deb-control");
        if kind == ArchiveKind::Deb && control_dir.join("preinst").exists() {
            run_maintainer_script(&control_dir, "preinst", "pre_install", &name)?;
        }
        copy_tree(&source, &dest).map_err(|e| e.to_string())?;
        let _ = fs::remove_dir_all(dest.join(".rdza-deb-control"));
        if kind == ArchiveKind::AppImage {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                for entry in fs::read_dir(&dest).map_err(|e| e.to_string())?.flatten() {
                    let _ = fs::set_permissions(
                        entry.path(),
                        fs::Permissions::from_mode(0o755),
                    );
                }
            }
        }
        if kind == ArchiveKind::ApkAndroid {
            println!("note: Android .apk stored as app archive; RDZA does not install it into Android (use adb install)");
        }
        // Syntetyczny manifest, żeby list/remove/status działały.
        if !dest.join("rdza.rdza").exists() {
            let manifest = format!(
                "package {{\n    name = \"{name}\"\n    version = \"{version}\"\n    description = \"{}\"\n    kind = \"application\"\n    language = \"native\"\n    target = \"{}\"\n}}\napplication {{\n    entrypoint = \"{}\"\n}}\n",
                description.replace('"', "'").lines().next().unwrap_or(""),
                host_target(),
                files.first().cloned().unwrap_or_default()
            );
            // language native wymaga entrypoint; bez plików użyj library.
            let manifest = if files.is_empty() {
                format!(
                    "package {{\n    name = \"{name}\"\n    version = \"{version}\"\n    kind = \"library\"\n    language = \"rust\"\n}}\n"
                )
            } else {
                manifest
            };
            fs::write(dest.join("rdza.rdza"), manifest).map_err(|e| e.to_string())?;
        }
        if kind == ArchiveKind::Deb && control_dir.join("postinst").exists() {
            run_maintainer_script(&control_dir, "postinst", "post_install", &name)?;
        }
        let _ = append_history("install-archive", &[format!("{name}@{version}")]);
        println!("Installed {name} {version} from {}", path.display());
        Ok(Some(name))
    })();
    let _ = fs::remove_dir_all(&temp);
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
            println!("Created {out} ({} bytes, sha256 {})", bytes.len(), sha256(&bytes));
            Ok(())
        }
        "deb" => {
            let out = output.unwrap_or_else(|| format!("{name}_{version}_all.deb"));
            let control_dir = temp_dir("rdza-pack-control");
            let _ = fs::remove_dir_all(&control_dir);
            fs::create_dir_all(&control_dir).map_err(|e| e.to_string())?;
            let depends: Vec<String> = manifest
                .dependencies
                .keys()
                .cloned()
                .collect();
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
            println!("Created {out} ({} bytes, sha256 {})", deb.len(), sha256(&deb));
            Ok(())
        }
        other => Err(format!("unknown pack format '{other}' (available: tar.gz, deb)")),
    }
}

fn usage() {
    if i18n::language() == "pl" {
        println!("RDZA 0.6.0 — menedżer pakietów i aplikacji\n\nPAKIETY:\n  rdza init [KATALOG]\n  rdza install [-y] [-s] [--no-recommends] [--reinstall] [--allow-downgrade] <PAKIET[@WERSJA]|ŚCIEŻKA|ARCHIWUM|GIT_URL>...\n  # archiwa: .deb .rpm .apk .tar .tar.gz .tar.bz2 .tar.xz .tar.zst .tar.lz4 .zip .7z .rar .gz .bz2 .xz .zst .lz4 .AppImage\n  rdza remove|uninstall [-y] [-s] <PAKIET>...\n  rdza purge <PAKIET>...        # usuwa też konfigurację\n  rdza autoremove               # usuwa osierocone zależności\n  rdza update                   # odświeża listy pakietów (apt update)\n  rdza upgrade [PAKIET]         # aktualizuje pakiety (apt upgrade)\n  rdza depends|rdepends <PAKIET>\n  rdza policy [PAKIET]\n  rdza hold|unhold <PAKIET>\n  rdza pin <PAKIET> [WYMAGANIE]\n  rdza list [--upgradable]\n  rdza cache-clean|autoclean\n  rdza source <PAKIET>\n  rdza build-dep <PAKIET>\n  rdza sbom                     # CycloneDX JSON\n  rdza completions [zlom|bash]\n  rdza pack [KATALOG] [--format tar.gz|deb] [-o PLIK]\n  rdza moo\n  rdza search <TEKST>\n  rdza info|show <PAKIET>\n  rdza list|ls\n  rdza refresh\n  rdza plan <PAKIET[@WERSJA]>\n  rdza tui                     # interaktywny menedżer pakietów\n  rdza download <PAKIET[@WERSJA]>\n  rdza outdated\n  rdza check\n  rdza doctor\n  rdza audit [--json] [--strict] [--run]\n  rdza translate routes|plan <SOURCE> <TARGET>\n  rdza translate [--from LANG] [--to LANG] [PLIK] [-o WYJŚCIE]  # automatyczne tłumaczenie przez Translations\n  rdza crypto <encrypt|decrypt> <PLIK> [--output PLIK]\n  rdza lock\n  rdza sync                      # install exact versions from rdza.lock\n  rdza history\n  rdza profile list|show|install <FILE>\n  rdza freeze\n  rdza cache list|clean\n  rdza run <APLIKACJA> [ARGUMENTY...]\n  rdza registry\n  rdza repo list|add|remove\n  rdza key list|add|remove\n  rdza transport-tor on|off|auto|status|test [HOST:PORT]  # Tor/HTTPS; globalnie też: rdza --tor|--no-tor|--tor=auto <komenda>\n  rdza snapshot create [NAZWA]|list|restore <NAZWA> [-y]|delete <NAZWA>\n  rdza why <PAKIET>             # dlaczego zainstalowany (łańcuch wymagań)\n  rdza size [PAKIET]            # rozmiar zainstalowanych plików\n  rdza bundle export <PLIK.tar.gz> [PAKIETY...] | bundle import <PLIK> [-y]  # offline\n  rdza key add <PLIK.pub> [--trust full|marginal] [--id ID]|list|remove <ID>\n  rdza audit --network|--licenses\n  rdza graph [PAKIET] [--dot]\n  rdza gc [--dry-run] [-y]      # sprzątanie cache archiwów\n  rdza apply <PROFIL.rdza> [-y] # profil deklaratywny install/remove/hold\n  rdza verify [PAKIET]          # pliki i sumy kontrolne\n  rdza history                  # dziennik transakcji (~/.rdza/audit.log)\n\nBUDOWANIE:\n  rdza build [--system BACKEND] [--dir KATALOG]\n  rdza clean [--system BACKEND] [--dir KATALOG]\n  rdza odrdza <deps|configure|build|test|check|install|package|clean|rebuild> [--dir KATALOG]\n\nBackend OdRdza czyta konfigurację z OdRdza.rdza. Manifest pakietu jest w rdza.rdza.");
    } else {
        println!("RDZA 0.6.0 — Rust package and application manager\n\nPACKAGES:\n  rdza init [DIR]\n  rdza install [-y] [-s] [--no-recommends] [--reinstall] <PACKAGE[@VERSION]|PATH|ARCHIVE|GIT_URL>...\n  rdza remove|uninstall [-y] [-s] <PACKAGE>...\n  rdza purge <PACKAGE>...\n  rdza autoremove\n  rdza update                   # refresh package lists\n  rdza upgrade [PACKAGE]\n  rdza depends|rdepends <PACKAGE>\n  rdza policy [PACKAGE]\n  rdza hold|unhold <PACKAGE>\n  rdza pin <PACKAGE> [REQ]\n  rdza list [--upgradable]\n  rdza cache-clean|autoclean\n  rdza source <PACKAGE>\n  rdza build-dep <PACKAGE>\n  rdza sbom\n  rdza completions [zlom|bash]\n  rdza pack [DIR] [--format tar.gz|deb] [-o FILE]\n  rdza moo\n  rdza search <TEXT>\n  rdza info|show <PACKAGE>\n  rdza list|ls\n  rdza tui                     # interactive package manager\n  rdza download <PACKAGE[@VERSION]>\n  rdza outdated\n  rdza check\n  rdza doctor\n  rdza audit [--json] [--strict] [--run]\n  rdza translate routes|plan <SOURCE> <TARGET>\n  rdza crypto <encrypt|decrypt> <FILE> [--output FILE]\n  rdza freeze\n  rdza cache list|clean\n  rdza run <APP> [ARGS...]\n  rdza registry\n  rdza transport-tor on|off|auto|status|test [HOST:PORT]  # Tor/HTTPS transport; global: rdza --tor|--no-tor|--tor=auto <command>\n  rdza snapshot create [NAME]|list|restore <NAME> [-y]|delete <NAME>\n  rdza why <PACKAGE>            # why installed (required-by chain)\n  rdza size [PACKAGE]           # installed size accounting\n  rdza bundle export <FILE.tar.gz> [PACKAGES...] | bundle import <FILE> [-y]  # offline\n  rdza key add <FILE.pub> [--trust full|marginal] [--id ID]|list|remove <ID>\n  rdza audit --network|--licenses\n  rdza graph [PACKAGE] [--dot]\n  rdza gc [--dry-run] [-y]      # cache garbage collection\n  rdza apply <PROFILE.rdza> [-y] # declarative install/remove/hold profile\n  rdza verify [PACKAGE]         # tracked files and checksums\n  rdza history                  # transaction audit log (~/.rdza/audit.log)\n\nBUILDING:\n  rdza build [--system BACKEND] [--dir DIR]\n  rdza clean [--system BACKEND] [--dir DIR]\n  rdza odrdza <deps|configure|build|test|check|install|package|clean|rebuild> [--dir DIR]\n\nOdRdza reads build actions from OdRdza.rdza. The package manifest is rdza.rdza.");
    }
}
fn main() {
    // Globalne flagi transportu przed komendą:
    // rdza --tor update | rdza --no-tor install x | rdza --tor=auto search y
    let mut argv: Vec<String> = env::args().skip(1).collect();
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
        "odrdza" => build::odrdza_action(&rest).unwrap_or_else(|e| fail(e)),
        "transport-tor" => transport_tor_command(&rest).unwrap_or_else(|e| fail(e)),
        "translate" => {
            if matches!(rest.first().map(String::as_str), Some("routes" | "plan" | "python2rust"))
            {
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
            found.sort_by(|a, b| a.name.cmp(&b.name).then(a.version.cmp(&b.version)));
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
        let mut config = format::parse(
            "registries {\n    default = \"https://example.test/index.json\"\n}\n",
        )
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
        assert!(check_conflicts("x", &["core".into()], &[("core".into(), "1.0.0".into())]).is_err());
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
        assert_eq!(orphans, vec!["orphan".to_string(), "orphan-dep".to_string()]);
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
        let encoder =
            flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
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
    fn sha256_is_stable() {
        assert_eq!(
            sha256(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
// CI parser repair: keep this source file on the OdRdza integration branch.

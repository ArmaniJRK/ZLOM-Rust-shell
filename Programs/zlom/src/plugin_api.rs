//! Plugin API 2.0: dynamiczne rozszerzenia ZLOM-a.
//!
//! Dwa rodzaje wtyczek współistnieją:
//! - legacy `~/.zlom/plugins/*.zlom` (plugins.rs) — skrypty powłoki
//!   wykonywane przy starcie, pełne prawa użytkownika,
//! - pluginy API 2.0: katalog `~/.zlom/plugins/<nazwa>/` z manifestem
//!   `plugin.rdza`, ładowane dynamicznie na żądanie (`plugin run`
//!   albo komenda zadeklarowana w manifeście), bez restartu powłoki.
//!
//! Protokół (kind = python | rust | process): JSON-RPC 2.0 po stdio,
//! jedna wiadomość = jedna linia JSON. Host wysyła `plugin.run`
//! z argumentami; plugin może w trakcie wołać metody hosta
//! (`host.log`, `host.env`, `host.fs.read`, `host.fs.write`,
//! `host.exec`) i na końcu odpowiada wynikiem `{status, output}`.
//! Plugin Rust to zwykła binarka mówiąca tym protokołem; plugin
//! Python dostaje shim `zlom_plugin` (PYTHONPATH ustawiany przez hosta).
//!
//! kind = native: biblioteka .so (symbole `zlom_plugin_api`,
//! `zlom_plugin_run`) ładowana dlopen w OSOBNYM procesie pomocniczym
//! (`zlom plugin-native-helper`), z limitami CPU/RAM/czasu i — przy
//! sandbox=full — bubblewrap. Wymaga jawnego zaufania
//! (`native_trust = true` ORAZ flaga `--trust-native`). Ładowanie
//! w proces powłoki tylko za `--trust-native-inprocess`.
//!
//! Uprawnienia z manifestu (permissions): fs_read/fs_write (prefiksy
//! ścieżek dla host.fs.*), network, exec (host.exec), env (dodatkowe
//! zmienne środowiska poza białą listą PATH/HOME/TERM/LANG).
//! Egzekwowanie: host API sprawdza każde wywołanie; środowisko
//! procesu jest czyszczone do białej listy + zadeklarowanych env.
//! Uczciwy limit: w trybie sandbox=limits/off plugin jako osobny
//! proces tego samego użytkownika może sam sięgnąć po pliki/sieć
//! poza host API — pełną izolację daje dopiero sandbox=full
//! (bubblewrap: tylko katalog pluginu read-only, /tmp, sieć tylko
//! przy network=true; brak bwrap = jasny błąd, bez obniżania trybu).
//! W Termuxie/Androidzie bwrap zwykle niedostępny — wtedy świadomie
//! limits. Timeout pluginu zabija całą grupę procesów.
//! Limity per plugin: blok `limits { cpu_secs, memory_mb,
//! max_output_kb }`; sieć: `permissions.network_hosts` (allowlista
//! hostów dla host.net.check; surowe sockety blokuje tylko full).
//! Integralność: `plugin sign` pisze plugin.integrity.rdza
//! (SHA-256 plików + opcjonalny podpis HMAC-SHA256), instalacja
//! weryfikuje ją przed kopiowaniem (`--require-signature`).

use crate::format::{parse as parse_rdza, Block, Value as RdzaValue};
use crate::sandbox::SandboxMode;
use crate::shell::Shell;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub const PLUGIN_API_VERSION: &str = "2.0";
pub const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
pub const MAX_PLUGIN_FILES: usize = 512;
pub const MAX_PLUGIN_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_LINE_BYTES: usize = 1024 * 1024;
pub const DEFAULT_TIMEOUT_SECS: u64 = 30;
pub const MAX_FS_BYTES: usize = 1024 * 1024;
pub const MAX_EXEC_OUTPUT_BYTES: usize = 256 * 1024;
pub const MAX_EXEC_ARGV: usize = 64;
pub const MAX_EXEC_ARG_BYTES: usize = 4096;
pub const MAX_LOG_BYTES: usize = 4096;
pub const MAX_HOST_CALLS: usize = 10_000;
pub const MAX_HOST_LOG_LINES: usize = 1_000;
pub const MAX_HOST_WRITE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_PLUGIN_COMMANDS: usize = 64;

// ---------------------------------------------------------------------------
// Minimalny JSON (zero zależności): parser + serializacja.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(pairs) => pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Json::Num(n) => Some(*n as i64),
            _ => None,
        }
    }
    pub fn to_string_compact(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }
    fn write(&self, out: &mut String) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Json::Num(n) => {
                if n.fract() == 0.0 && n.abs() < 9e15 {
                    out.push_str(&format!("{}", *n as i64));
                } else {
                    out.push_str(&format!("{n}"));
                }
            }
            Json::Str(s) => write_json_string(s, out),
            Json::Arr(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.write(out);
                }
                out.push(']');
            }
            Json::Obj(pairs) => {
                out.push('{');
                for (i, (k, v)) in pairs.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_json_string(k, out);
                    out.push(':');
                    v.write(out);
                }
                out.push('}');
            }
        }
    }
}

fn write_json_string(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

pub fn parse_json(input: &str) -> Result<Json, String> {
    let bytes = input.as_bytes();
    let mut pos = 0usize;
    let value = parse_json_value(bytes, &mut pos, 0)?;
    skip_ws(bytes, &mut pos);
    if pos != bytes.len() {
        return Err(format!("JSON: śmieci po wartości na pozycji {pos}"));
    }
    Ok(value)
}

fn skip_ws(bytes: &[u8], pos: &mut usize) {
    while *pos < bytes.len() && matches!(bytes[*pos], b' ' | b'\t' | b'\n' | b'\r') {
        *pos += 1;
    }
}

fn parse_json_value(bytes: &[u8], pos: &mut usize, depth: usize) -> Result<Json, String> {
    if depth > 64 {
        return Err("JSON: za głębokie zagnieżdżenie".to_string());
    }
    skip_ws(bytes, pos);
    match bytes.get(*pos) {
        Some(b'{') => {
            *pos += 1;
            let mut pairs = Vec::new();
            skip_ws(bytes, pos);
            if bytes.get(*pos) == Some(&b'}') {
                *pos += 1;
                return Ok(Json::Obj(pairs));
            }
            loop {
                skip_ws(bytes, pos);
                let key = match parse_json_value(bytes, pos, depth + 1)? {
                    Json::Str(s) => s,
                    _ => return Err("JSON: klucz obiektu musi być stringiem".to_string()),
                };
                skip_ws(bytes, pos);
                if bytes.get(*pos) != Some(&b':') {
                    return Err("JSON: oczekiwano ':'".to_string());
                }
                *pos += 1;
                let value = parse_json_value(bytes, pos, depth + 1)?;
                pairs.push((key, value));
                skip_ws(bytes, pos);
                match bytes.get(*pos) {
                    Some(b',') => *pos += 1,
                    Some(b'}') => {
                        *pos += 1;
                        return Ok(Json::Obj(pairs));
                    }
                    _ => return Err("JSON: oczekiwano ',' albo '}'".to_string()),
                }
            }
        }
        Some(b'[') => {
            *pos += 1;
            let mut items = Vec::new();
            skip_ws(bytes, pos);
            if bytes.get(*pos) == Some(&b']') {
                *pos += 1;
                return Ok(Json::Arr(items));
            }
            loop {
                items.push(parse_json_value(bytes, pos, depth + 1)?);
                skip_ws(bytes, pos);
                match bytes.get(*pos) {
                    Some(b',') => *pos += 1,
                    Some(b']') => {
                        *pos += 1;
                        return Ok(Json::Arr(items));
                    }
                    _ => return Err("JSON: oczekiwano ',' albo ']'".to_string()),
                }
            }
        }
        Some(b'"') => Ok(Json::Str(parse_json_string(bytes, pos)?)),
        Some(b't') => parse_json_lit(bytes, pos, "true", Json::Bool(true)),
        Some(b'f') => parse_json_lit(bytes, pos, "false", Json::Bool(false)),
        Some(b'n') => parse_json_lit(bytes, pos, "null", Json::Null),
        Some(c) if *c == b'-' || c.is_ascii_digit() => {
            let start = *pos;
            while *pos < bytes.len()
                && matches!(bytes[*pos], b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')
            {
                *pos += 1;
            }
            std::str::from_utf8(&bytes[start..*pos])
                .ok()
                .and_then(|s| s.parse::<f64>().ok())
                .map(Json::Num)
                .ok_or_else(|| "JSON: zła liczba".to_string())
        }
        _ => Err(format!("JSON: nieoczekiwany znak na pozycji {}", *pos)),
    }
}

fn parse_json_lit(bytes: &[u8], pos: &mut usize, lit: &str, value: Json) -> Result<Json, String> {
    if bytes[*pos..].starts_with(lit.as_bytes()) {
        *pos += lit.len();
        Ok(value)
    } else {
        Err(format!("JSON: oczekiwano {lit}"))
    }
}

fn parse_json_string(bytes: &[u8], pos: &mut usize) -> Result<String, String> {
    // bytes[*pos] == '"'
    *pos += 1;
    let mut out = String::new();
    loop {
        let byte = *bytes.get(*pos).ok_or("JSON: niedomknięty string")?;
        match byte {
            b'"' => {
                *pos += 1;
                return Ok(out);
            }
            b'\\' => {
                *pos += 1;
                let esc = *bytes.get(*pos).ok_or("JSON: urwany escape")?;
                *pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'b' => out.push('\u{8}'),
                    b'f' => out.push('\u{c}'),
                    b'u' => {
                        let hex = bytes.get(*pos..*pos + 4).ok_or("JSON: urwany \\u")?;
                        let code = std::str::from_utf8(hex)
                            .ok()
                            .and_then(|s| u32::from_str_radix(s, 16).ok())
                            .ok_or("JSON: zły \\u")?;
                        *pos += 4;
                        // Pary surogatów: łączymy, samotny surogat = U+FFFD.
                        if (0xD800..0xDC00).contains(&code)
                            && bytes.get(*pos..*pos + 2) == Some(b"\\u")
                        {
                            if let Some(low) = bytes
                                .get(*pos + 2..*pos + 6)
                                .and_then(|h| std::str::from_utf8(h).ok())
                                .and_then(|s| u32::from_str_radix(s, 16).ok())
                            {
                                if (0xDC00..0xE000).contains(&low) {
                                    *pos += 6;
                                    let c = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                                    out.push(char::from_u32(c).unwrap_or('\u{fffd}'));
                                    continue;
                                }
                            }
                        }
                        out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                    }
                    _ => return Err("JSON: nieznany escape".to_string()),
                }
            }
            _ => {
                // Kopiujemy cały znak UTF-8.
                let rest = &bytes[*pos..];
                let s = std::str::from_utf8(rest).map_err(|_| "JSON: nie-UTF-8")?;
                let c = s.chars().next().ok_or("JSON: niedomknięty string")?;
                if (c as u32) < 0x20 {
                    return Err("JSON: znak sterujący w stringu".to_string());
                }
                out.push(c);
                *pos += c.len_utf8();
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Manifest plugin.rdza
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginKind {
    Python,
    Rust,
    Process,
    Native,
}

impl PluginKind {
    pub fn parse(value: &str) -> Option<PluginKind> {
        match value {
            "python" => Some(PluginKind::Python),
            "rust" => Some(PluginKind::Rust),
            "process" => Some(PluginKind::Process),
            "native" => Some(PluginKind::Native),
            _ => None,
        }
    }
    pub fn name(&self) -> &'static str {
        match self {
            PluginKind::Python => "python",
            PluginKind::Rust => "rust",
            PluginKind::Process => "process",
            PluginKind::Native => "native",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Permissions {
    pub fs_read: Vec<String>,
    pub fs_write: Vec<String>,
    pub network: bool,
    pub exec: bool,
    /// Pusta = dowolny program przy exec=true (zgodność wsteczna);
    /// niepusta = allowlista nazw bazowych albo ścieżek bezwzględnych.
    pub exec_allow: Vec<String>,
    pub env: Vec<String>,
    /// Allowlista hostów sieci (pusta + network=true = dowolny host
    /// dla host.net.check; surowe sockety blokuje tylko sandbox=full).
    pub network_hosts: Vec<String>,
}

/// Limity zasobów per plugin (blok `limits` w manifeście).
#[derive(Debug, Clone, PartialEq)]
pub struct Limits {
    pub cpu_secs: u64,
    pub memory_mb: u64,
    pub max_output_kb: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            cpu_secs: 0, // 0 = timeout + 5 s
            memory_mb: 512,
            max_output_kb: 1024,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub api: String,
    pub kind: PluginKind,
    pub entry: String,
    pub description: String,
    pub commands: Vec<String>,
    pub permissions: Permissions,
    pub sandbox: SandboxMode,
    pub timeout_secs: u64,
    pub limits: Limits,
    pub native_trust: bool,
    pub dir: PathBuf,
}

/// Czy wersja API pluginu jest zgodna z hostem: ten sam major (2.x).
pub fn api_compatible(api: &str) -> bool {
    let mut parts = api.split('.');
    let major = parts.next().and_then(|p| p.parse::<u64>().ok());
    let minor_ok = parts
        .next()
        .map(|p| p.parse::<u64>().is_ok())
        .unwrap_or(true);
    major == Some(2) && minor_ok && parts.next().is_none()
}

pub fn valid_plugin_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && !name.starts_with('-')
}

/// Wersja trafia m.in. jako argument swapsrv i do nazw artefaktów:
/// tylko bezpieczny zestaw znaków, bez wiodącej kreski (opcja CLI).
pub fn valid_version(version: &str) -> bool {
    !version.is_empty()
        && version.len() <= 64
        && !version.starts_with('-')
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
        && !version.contains("..")
}

/// Platforma artefaktu swapsrv (`linux-x86_64`, `android-aarch64`).
pub fn valid_platform(platform: &str) -> bool {
    !platform.is_empty()
        && platform.len() <= 64
        && !platform.starts_with('-')
        && platform
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && !platform.contains("..")
}

fn valid_plugin_command(command: &str) -> bool {
    !command.is_empty()
        && command.len() <= 64
        && !command.starts_with('-')
        && command
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+'))
}

fn block_str(block: &Block, key: &str) -> Option<String> {
    block.get_str(key).map(str::to_string)
}

fn block_list(block: &Block, key: &str) -> Vec<String> {
    block.get_string_list(key).unwrap_or_default()
}

/// Parsuje i waliduje manifest z treści plugin.rdza.
pub fn parse_manifest(content: &str, dir: &Path) -> Result<Manifest, String> {
    let document = parse_rdza(content).map_err(|e| format!("plugin.rdza: {e}"))?;
    let block = document
        .block("plugin")
        .ok_or("plugin.rdza: brak bloku plugin { ... }")?;
    let name = block_str(block, "name").ok_or("plugin.rdza: brak name")?;
    if !valid_plugin_name(&name) {
        return Err(format!("plugin.rdza: nieprawidłowa nazwa pluginu: {name}"));
    }
    let api = block_str(block, "api").unwrap_or_else(|| PLUGIN_API_VERSION.to_string());
    if !api_compatible(&api) {
        return Err(format!(
            "plugin {name}: API {api} niezgodne z hostem {PLUGIN_API_VERSION} \
             (wymagane 2.x)"
        ));
    }
    let kind_raw = block_str(block, "kind").ok_or("plugin.rdza: brak kind")?;
    let kind = PluginKind::parse(&kind_raw).ok_or_else(|| {
        format!("plugin.rdza: nieznany kind: {kind_raw} (python|rust|process|native)")
    })?;
    let entry = block_str(block, "entry").ok_or("plugin.rdza: brak entry")?;
    validate_entry(&entry)?;
    let sandbox_raw = block_str(block, "sandbox").unwrap_or_else(|| "limits".to_string());
    let sandbox = SandboxMode::parse(&sandbox_raw)
        .ok_or_else(|| format!("plugin.rdza: nieznany sandbox: {sandbox_raw} (full|limits|off)"))?;
    let timeout_secs = match block.get("timeout") {
        Some(RdzaValue::Number(n)) => {
            let secs: u64 = n
                .parse()
                .map_err(|_| "plugin.rdza: timeout musi być liczbą sekund".to_string())?;
            if secs == 0 || secs > 3600 {
                return Err("plugin.rdza: timeout poza zakresem 1..3600".to_string());
            }
            secs
        }
        _ => DEFAULT_TIMEOUT_SECS,
    };
    let version = block_str(block, "version").unwrap_or_else(|| "0.1.0".to_string());
    if !valid_version(&version) {
        return Err(format!("plugin.rdza: nieprawidłowa wersja: {version}"));
    }
    let description = block_str(block, "description").unwrap_or_default();
    if description.len() > 1024 {
        return Err("plugin.rdza: description za długie (limit 1024 B)".to_string());
    }
    let commands = block_list(block, "commands");
    if commands.len() > MAX_PLUGIN_COMMANDS || commands.iter().any(|c| !valid_plugin_command(c)) {
        return Err("plugin.rdza: nieprawidłowa lista commands".to_string());
    }
    let mut permissions = Permissions::default();
    if let Some(perms) = block.child("permissions") {
        permissions.fs_read = block_list(perms, "fs_read");
        permissions.fs_write = block_list(perms, "fs_write");
        permissions.network = perms.get_bool("network").unwrap_or(false);
        permissions.exec = perms.get_bool("exec").unwrap_or(false);
        permissions.exec_allow = block_list(perms, "exec_allow");
        // Najpierw przypisanie, potem walidacja: wcześniej pętla
        // sprawdzała pustą listę domyślną i LD_PRELOAD przechodził.
        permissions.env = block_list(perms, "env");
        permissions.network_hosts = block_list(perms, "network_hosts");
        if permissions.fs_read.len() > 64
            || permissions.fs_write.len() > 64
            || permissions.exec_allow.len() > 64
            || permissions.env.len() > 64
            || permissions.network_hosts.len() > 64
        {
            return Err("plugin.rdza: za dużo wpisów w permissions (limit 64/listę)".to_string());
        }
        for prefix in permissions.fs_read.iter().chain(&permissions.fs_write) {
            validate_permission_prefix(prefix)?;
        }
        for name in &permissions.env {
            if name.len() > 128
                || !crate::config::valid_env_name(name)
                || crate::config::untrusted_env_name(name)
            {
                return Err(format!(
                    "plugin.rdza: niedozwolona nazwa env: {name} \
                     (loader/PATH/HOME/ZLOM_* nie mogą być uprawnieniem pluginu)"
                ));
            }
        }
        for program in &permissions.exec_allow {
            let bare_ok = valid_plugin_command(program);
            let absolute_ok = Path::new(program).is_absolute()
                && program.len() <= 4096
                && !program.contains('\0')
                && !program.chars().any(|c| c.is_control());
            if !bare_ok && !absolute_ok {
                return Err(format!(
                    "plugin.rdza: nieprawidłowy wpis exec_allow: {program} \
                     (goła nazwa albo ścieżka bezwzględna)"
                ));
            }
        }
        for host in &permissions.network_hosts {
            if !valid_network_host(host) {
                return Err(format!("plugin.rdza: nieprawidłowy network_hosts: {host}"));
            }
        }
        if !permissions.network_hosts.is_empty() && !permissions.network {
            return Err("plugin.rdza: network_hosts wymaga permissions.network = true".to_string());
        }
    }
    let mut limits = Limits::default();
    if let Some(block_limits) = block.child("limits") {
        limits.cpu_secs = limit_number(block_limits, "cpu_secs", 0, 3600)?;
        limits.memory_mb = limit_number(block_limits, "memory_mb", 16, 8192)?;
        if limits.memory_mb == 0 {
            limits.memory_mb = Limits::default().memory_mb;
        }
        limits.max_output_kb = limit_number(block_limits, "max_output_kb", 1, 16384)?;
        if limits.max_output_kb == 0 {
            limits.max_output_kb = Limits::default().max_output_kb;
        }
    }
    let native_trust = block.get_bool("native_trust").unwrap_or(false);
    // Native działa w procesie pomocniczym; sandbox=off tylko dla
    // jawnego trybu in-process (--trust-native-inprocess).
    Ok(Manifest {
        name,
        version,
        api,
        kind,
        entry,
        description,
        commands,
        permissions,
        sandbox,
        timeout_secs,
        limits,
        native_trust,
        dir: dir.to_path_buf(),
    })
}

fn limit_number(block: &Block, key: &str, min: u64, max: u64) -> Result<u64, String> {
    match block.get(key) {
        Some(RdzaValue::Number(n)) => {
            let value: u64 = n
                .parse()
                .map_err(|_| format!("plugin.rdza: limits.{key} musi być liczbą"))?;
            if value != 0 && (value < min || value > max) {
                return Err(format!(
                    "plugin.rdza: limits.{key} poza zakresem {min}..{max}"
                ));
            }
            Ok(value)
        }
        _ => Ok(0),
    }
}

/// Host allowlisty: nazwa DNS, IPv4 albo `*.domena`; bez schematu,
/// portu, ścieżki i znaków sterujących.
pub fn valid_network_host(host: &str) -> bool {
    let name = host.strip_prefix("*.").unwrap_or(host);
    !name.is_empty()
        && name.len() <= 253
        && !name.starts_with(['.', '-'])
        && !name.ends_with(['.', '-'])
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        && !name.contains("..")
}

/// Czy host przechodzi allowlistę pluginu.
pub fn network_host_allowed(perms: &Permissions, host: &str) -> bool {
    if !perms.network {
        return false;
    }
    if perms.network_hosts.is_empty() {
        return true;
    }
    let host = host.to_ascii_lowercase();
    perms.network_hosts.iter().any(|pattern| {
        let pattern = pattern.to_ascii_lowercase();
        match pattern.strip_prefix("*.") {
            Some(domain) => host.ends_with(&format!(".{domain}")),
            None => host == pattern,
        }
    })
}

/// Entry musi być ścieżką względną wewnątrz katalogu pluginu.
fn validate_entry(entry: &str) -> Result<(), String> {
    let path = Path::new(entry);
    if entry.is_empty() || path.is_absolute() {
        return Err(format!("plugin.rdza: entry musi być względne: {entry}"));
    }
    for component in path.components() {
        match component {
            Component::Normal(_) => {}
            _ => {
                return Err(format!(
                    "plugin.rdza: entry wychodzi poza katalog pluginu: {entry}"
                ))
            }
        }
    }
    Ok(())
}

fn load_manifest(dir: &Path) -> Result<Manifest, String> {
    let path = dir.join("plugin.rdza");
    let meta = std::fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.len() > MAX_MANIFEST_BYTES {
        return Err(format!("{}: manifest za duży", path.display()));
    }
    // Manifest jak plik startowy: zaufany właściciel/uprawnienia.
    let content = crate::plugins::read_trusted_file(&path).ok_or_else(|| {
        format!(
            "{}: niezaufany manifest (chmod 600 plugin.rdza; katalogi 700)",
            path.display()
        )
    })?;
    parse_manifest(&content, dir)
}

/// Katalog pluginów API 2.0 (ten sam co legacy *.zlom).
pub fn plugins_root(home: &str) -> PathBuf {
    crate::plugins::plugins_dir(home)
}

fn disabled_marker(dir: &Path) -> PathBuf {
    dir.join(".disabled")
}

pub fn is_enabled(manifest: &Manifest) -> bool {
    !disabled_marker(&manifest.dir).exists()
}

/// Odkrywanie dynamiczne: skan katalogów z plugin.rdza przy każdym
/// wywołaniu, więc install/enable/disable działa bez restartu.
pub fn discover(home: &str) -> Vec<Result<Manifest, String>> {
    let root = plugins_root(home);
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(&root) else {
        return out;
    };
    // Skan ograniczony: discover idzie przy wyszukiwaniu komend,
    // więc katalog z milionem wpisów nie może zawieszać powłoki.
    let mut dirs: Vec<PathBuf> = Vec::new();
    for entry in entries.take(4096) {
        let Ok(entry) = entry else { continue };
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        if path.join("plugin.rdza").is_file() {
            dirs.push(path);
        }
    }
    dirs.sort();
    dirs.truncate(crate::plugins::MAX_PLUGINS);
    for dir in dirs {
        out.push(load_manifest(&dir));
    }
    out
}

pub fn find(home: &str, name: &str) -> Result<Manifest, String> {
    for item in discover(home) {
        match item {
            Ok(manifest) if manifest.name == name => return Ok(manifest),
            Ok(_) => {}
            Err(e) => {
                // Błąd innego pluginu nie blokuje szukania, chyba że
                // katalog nazywa się jak szukany plugin.
                if e.contains(&format!("/{name}/")) {
                    return Err(e);
                }
            }
        }
    }
    Err(format!("plugin {name}: nie znaleziono (plugin list)"))
}

/// Plugin zadeklarowany jako dostawca komendy powłoki.
pub fn find_command(home: &str, command: &str) -> Option<Manifest> {
    discover(home)
        .into_iter()
        .filter_map(|m| m.ok())
        .find(|m| is_enabled(m) && m.commands.iter().any(|c| c == command))
}

// ---------------------------------------------------------------------------
// Uprawnienia: ścieżki host.fs.*
// ---------------------------------------------------------------------------

fn expand_home(path: &str, home: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        Path::new(home).join(rest)
    } else if path == "~" {
        PathBuf::from(home)
    } else {
        PathBuf::from(path)
    }
}

/// Kanoniczna ścieżka do sprawdzenia prefiksu: dla istniejącego pliku
/// canonicalize, dla nowego pliku kanoniczny rodzic + nazwa.
fn canonical_for_check(path: &Path) -> Option<PathBuf> {
    if let Ok(real) = std::fs::canonicalize(path) {
        return Some(real);
    }
    let parent = path.parent()?;
    let name = path.file_name()?;
    std::fs::canonicalize(parent).ok().map(|p| p.join(name))
}

/// Czy ścieżka mieści się w zadeklarowanych prefiksach uprawnień.
/// Prefiks też kanonizujemy, więc symlink nie wyprowadzi poza zakres.
#[allow(dead_code)] // publiczne API uprawnien pluginow
pub fn path_allowed(path: &str, prefixes: &[String], home: &str) -> bool {
    resolve_allowed_path(path, prefixes, home).is_some()
}

/// Prefiks uprawnienia musi być bezwzględny albo ~/... i nie może
/// obejmować całego systemu ani całego HOME (zbyt szerokie).
fn validate_permission_prefix(prefix: &str) -> Result<(), String> {
    if prefix.is_empty() || prefix.contains('\0') {
        return Err("plugin.rdza: pusty prefiks uprawnień fs".to_string());
    }
    let broad = matches!(
        prefix,
        "/" | "~" | "~/" | "~/." | "/home" | "/etc" | "/usr" | "/root"
    );
    if broad {
        return Err(format!(
            "plugin.rdza: prefiks uprawnień fs zbyt szeroki: {prefix}"
        ));
    }
    if !(prefix.starts_with('/') || prefix.starts_with("~/")) {
        return Err(format!(
            "plugin.rdza: prefiks uprawnień fs musi być bezwzględny albo ~/...: {prefix}"
        ));
    }
    if Path::new(prefix)
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(format!(
            "plugin.rdza: prefiks uprawnień fs zawiera ..: {prefix}"
        ));
    }
    Ok(())
}

/// Czy kanoniczny prefiks jest dopuszczalny: nie korzeń, nie HOME
/// ani jego przodek, nie wnętrze ~/.zlom (config/tokeny/pluginy
/// startowe), ~/.ssh, ~/.gnupg ani katalogi poświadczeń systemu.
/// Sprawdzamy PO canonicalize, więc symlink i `~/.` nie omijają reguły.
fn canonical_prefix_allowed(real: &Path, home: &str) -> bool {
    if real.parent().is_none() {
        return false; // "/"
    }
    let home_real = std::fs::canonicalize(home).unwrap_or_else(|_| PathBuf::from(home));
    if real == home_real || home_real.starts_with(real) {
        return false;
    }
    for sensitive in [".zlom", ".ssh", ".gnupg"] {
        let dir = home_real.join(sensitive);
        if real == dir || real.starts_with(&dir) {
            return false;
        }
    }
    for sensitive in [
        "/etc/shadow",
        "/etc/gshadow",
        "/etc/sudoers",
        "/etc/sudoers.d",
        "/root",
    ] {
        let dir = Path::new(sensitive);
        if real == dir || real.starts_with(dir) {
            return false;
        }
    }
    true
}

/// Rozwiązuje ścieżkę do postaci kanonicznej i sprawdza prefiksy.
/// Ścieżka względna jest rozwiązywana względem HOME (nie cwd powłoki),
/// więc plugin nie zależy od bieżącego katalogu użytkownika.
/// Zwraca kanoniczną ścieżkę docelową do dalszych operacji — operacje
/// wykonujemy na niej, nie na surowym wejściu pluginu.
pub fn resolve_allowed_path(path: &str, prefixes: &[String], home: &str) -> Option<PathBuf> {
    if path.is_empty() || path.contains('\0') {
        return None;
    }
    let raw = expand_home(path, home);
    let joined = if raw.is_absolute() {
        raw
    } else {
        Path::new(home).join(raw)
    };
    let target = canonical_for_check(&joined)?;
    let allowed = prefixes.iter().any(|prefix| {
        if validate_permission_prefix(prefix).is_err() {
            return false;
        }
        let prefix_path = expand_home(prefix, home);
        match std::fs::canonicalize(&prefix_path) {
            Ok(real) => {
                canonical_prefix_allowed(&real, home)
                    && (target == real || target.starts_with(&real))
            }
            Err(_) => false,
        }
    });
    allowed.then_some(target)
}

// Flagi open(2): Linux/Android vs macOS (Darwin) mają inne wartości.
#[cfg(not(target_os = "macos"))]
const O_NOFOLLOW: i32 = 0o400000;
#[cfg(target_os = "macos")]
const O_NOFOLLOW: i32 = 0x0100;
#[cfg(not(target_os = "macos"))]
const O_CLOEXEC: i32 = 0o2000000;
#[cfg(target_os = "macos")]
const O_CLOEXEC: i32 = 0x0100_0000;

/// Odczyt host.fs.read: O_NOFOLLOW na kanonicznej ścieżce (wyścig
/// podmiany ostatniego komponentu na symlink kończy się błędem),
/// tylko plik regularny, limit rozmiaru, UTF-8.
#[cfg(not(unix))]
fn host_fs_read(_target: &Path) -> Result<String, String> {
    // Brak O_NOFOLLOW/trybów unixowych: nie udajemy tej samej
    // gwarancji anty-symlinkowej co na Linux/Termux/macOS.
    Err(crate::os::unsupported_message("host.fs.read pluginu"))
}

#[cfg(unix)]
fn host_fs_read(target: &Path) -> Result<String, String> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW | O_CLOEXEC)
        .open(target)
        .map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("nie jest plikiem regularnym".to_string());
    }
    if meta.len() > MAX_FS_BYTES as u64 {
        return Err(format!("plik za duży (limit {MAX_FS_BYTES} B)"));
    }
    let mut buf = Vec::new();
    std::io::Read::by_ref(&mut file)
        .take((MAX_FS_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    if buf.len() > MAX_FS_BYTES {
        return Err(format!("plik za duży (limit {MAX_FS_BYTES} B)"));
    }
    String::from_utf8(buf).map_err(|_| "plik nie jest UTF-8".to_string())
}

/// Zapis host.fs.write: limit rozmiaru, zapis atomowy przez plik
/// tymczasowy O_EXCL|O_NOFOLLOW 0600 w tym samym katalogu + rename.
/// Rename podmienia symlink, nie podąża za nim; katalog docelowy
/// odrzucamy. Rodzica kanonizujemy ponownie tuż przed zapisem.
#[cfg(not(unix))]
fn host_fs_write(_target: &Path, _content: &str) -> Result<(), String> {
    Err(crate::os::unsupported_message("host.fs.write pluginu"))
}

#[cfg(unix)]
fn host_fs_write(target: &Path, content: &str) -> Result<(), String> {
    use std::os::unix::fs::OpenOptionsExt;
    if content.len() > MAX_FS_BYTES {
        return Err(format!("treść za duża (limit {MAX_FS_BYTES} B)"));
    }
    if target.is_dir() {
        return Err("cel jest katalogiem".to_string());
    }
    let parent = target.parent().ok_or("brak katalogu nadrzędnego")?;
    let parent_real = std::fs::canonicalize(parent).map_err(|e| e.to_string())?;
    let name = target.file_name().ok_or("brak nazwy pliku")?;
    let final_path = parent_real.join(name);
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = parent_real.join(format!(".zlom-plugin-{}-{seq}.tmp", std::process::id()));
    let result = (|| -> Result<(), String> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(O_NOFOLLOW | O_CLOEXEC)
            .open(&tmp)
            .map_err(|e| e.to_string())?;
        file.write_all(content.as_bytes())
            .map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        drop(file);
        std::fs::rename(&tmp, &final_path).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

// ---------------------------------------------------------------------------
// Shim Pythona (host pisze go do ~/.zlom/plugin-api/)
// ---------------------------------------------------------------------------

pub const PYTHON_SHIM: &str = r#"# Shim Plugin API 2.0 dla ZLOM-a: import zlom_plugin
import json
import sys

_next_id = [1000]
_handler = [None]


def command(func):
    """Dekorator: funkcja(args, host) -> (status, output) albo string."""
    _handler[0] = func
    return func


class Host:
    def _call(self, method, params):
        _next_id[0] += 1
        request = {"jsonrpc": "2.0", "id": _next_id[0], "method": method, "params": params}
        sys.stdout.write(json.dumps(request) + "\n")
        sys.stdout.flush()
        while True:
            line = sys.stdin.readline()
            if not line:
                raise RuntimeError("host zamknal polaczenie")
            message = json.loads(line)
            if message.get("id") == _next_id[0]:
                if "error" in message:
                    raise PermissionError(message["error"].get("message", "blad hosta"))
                return message.get("result")

    def log(self, message):
        self._call("host.log", {"message": str(message)})

    def env(self, name):
        return self._call("host.env", {"name": name})

    def fs_read(self, path):
        return self._call("host.fs.read", {"path": path})

    def fs_write(self, path, content):
        return self._call("host.fs.write", {"path": path, "content": content})

    def exec(self, argv):
        return self._call("host.exec", {"argv": list(argv)})

    def net_check(self, host):
        return self._call("host.net.check", {"host": str(host)})


def main():
    host = Host()
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        message = json.loads(line)
        if message.get("method") == "plugin.run":
            params = message.get("params", {})
            try:
                result = _handler[0](params.get("args", []), host)
                if isinstance(result, tuple):
                    status, output = result
                elif result is None:
                    status, output = 0, ""
                else:
                    status, output = 0, str(result)
                reply = {"jsonrpc": "2.0", "id": message["id"],
                         "result": {"status": status, "output": output}}
            except Exception as exc:  # blad pluginu != blad hosta
                reply = {"jsonrpc": "2.0", "id": message["id"],
                         "error": {"code": -32000, "message": str(exc)}}
            sys.stdout.write(json.dumps(reply) + "\n")
            sys.stdout.flush()
            return


if __name__ == "__main__":
    main()
"#;

fn ensure_python_shim(home: &str) -> Result<PathBuf, String> {
    let zlom_dir = Path::new(home).join(".zlom");
    crate::secure_io::ensure_private_dir(&zlom_dir).map_err(|e| format!("plugin-api: {e}"))?;
    let dir = zlom_dir.join("plugin-api");
    crate::secure_io::ensure_private_dir(&dir).map_err(|e| format!("plugin-api: {e}"))?;
    let path = dir.join("zlom_plugin.py");
    // Odczyt z limitem i zapis atomowy: symlink w miejscu shima jest
    // zastępowany, nie podążany; istniejący katalogu nie chmodujemy.
    let current = crate::secure_io::read_capped_string(&path, 64 * 1024).unwrap_or_default();
    if current != PYTHON_SHIM {
        crate::secure_io::write_private_atomic(&path, PYTHON_SHIM.as_bytes(), 0o600)
            .map_err(|e| format!("plugin-api: {e}"))?;
    }
    Ok(dir)
}

// ---------------------------------------------------------------------------
// Uruchamianie pluginu procesowego (JSON-RPC stdio)
// ---------------------------------------------------------------------------

struct RunContext<'a> {
    shell: &'a Shell,
    home: String,
    manifest: &'a Manifest,
    deadline: Instant,
    host_calls: std::cell::Cell<usize>,
    host_log_lines: std::cell::Cell<usize>,
    host_write_bytes: std::cell::Cell<usize>,
}

impl RunContext<'_> {
    fn new<'a>(shell: &'a Shell, home: String, manifest: &'a Manifest) -> RunContext<'a> {
        RunContext {
            shell,
            home,
            manifest,
            deadline: Instant::now() + Duration::from_secs(manifest.timeout_secs),
            host_calls: std::cell::Cell::new(0),
            host_log_lines: std::cell::Cell::new(0),
            host_write_bytes: std::cell::Cell::new(0),
        }
    }
}

fn plugin_env(ctx: &RunContext) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = Vec::new();
    let path = ctx
        .shell
        .get_var("PATH")
        .map(crate::sandbox::sanitize_path)
        .unwrap_or_else(|| crate::sandbox::default_path().to_string());
    env.push(("PATH".to_string(), path));
    env.push(("HOME".to_string(), ctx.home.clone()));
    for name in ["TERM", "LANG"] {
        if let Some(value) = ctx.shell.get_var(name) {
            let value: String = value
                .chars()
                .filter(|c| !c.is_control())
                .take(256)
                .collect();
            env.push((name.to_string(), value));
        }
    }
    // Tylko zadeklarowane zmienne z uprawnień env.
    for name in &ctx.manifest.permissions.env {
        // Obrona w głąb: manifest mógł powstać poza parse_manifest.
        if crate::config::untrusted_env_name(name) {
            continue;
        }
        if let Some(value) = ctx.shell.get_var(name) {
            if value.len() <= 64 * 1024 {
                env.push((name.clone(), value.to_string()));
            }
        }
    }
    env.push((
        "ZLOM_PLUGIN_API".to_string(),
        PLUGIN_API_VERSION.to_string(),
    ));
    env.push(("ZLOM_PLUGIN_NAME".to_string(), ctx.manifest.name.clone()));
    env.push((
        "ZLOM_PLUGIN_NETWORK".to_string(),
        if ctx.manifest.permissions.network {
            "1".into()
        } else {
            "0".into()
        },
    ));
    if !ctx.manifest.permissions.network_hosts.is_empty() {
        env.push((
            "ZLOM_PLUGIN_NETWORK_HOSTS".to_string(),
            ctx.manifest.permissions.network_hosts.join(","),
        ));
    }
    env
}

/// Entry po kanonikalizacji musi zostać wewnątrz katalogu pluginu
/// (symlink entry -> /tmp/evil nie może stać się programem pluginu).
fn contained_entry(manifest: &Manifest) -> Result<PathBuf, String> {
    let dir = std::fs::canonicalize(&manifest.dir)
        .map_err(|e| format!("plugin {}: katalog: {e}", manifest.name))?;
    let entry = std::fs::canonicalize(dir.join(&manifest.entry)).map_err(|e| {
        format!(
            "plugin {}: brak entry {}: {e}",
            manifest.name, manifest.entry
        )
    })?;
    if !entry.starts_with(&dir) || !entry.is_file() {
        return Err(format!(
            "plugin {}: entry {} wychodzi poza katalog pluginu",
            manifest.name, manifest.entry
        ));
    }
    Ok(entry)
}

/// Windows: limits/full pluginu nie mają implementacji Job Objects/
/// AppContainer. Jasny błąd zamiast cichego uruchomienia bez limitów;
/// jawne sandbox=off działa (timeout procesu nadal obowiązuje).
fn plugin_sandbox_gate(manifest: &Manifest) -> Result<(), String> {
    if manifest.sandbox != SandboxMode::Off && !crate::os::capabilities().sandbox_limits {
        return Err(format!(
            "plugin {}: sandbox={} niedostępny na tej platformie; \
             nie obniżam do off (ustaw świadomie sandbox = \"off\" w manifeście)",
            manifest.name,
            manifest.sandbox.name()
        ));
    }
    if manifest.sandbox == SandboxMode::Full && crate::os::is_windows() {
        return Err(format!(
            "plugin {}: sandbox=full niedostępny na Windows; nie obniżam do limits/off",
            manifest.name
        ));
    }
    Ok(())
}

fn build_command(ctx: &RunContext) -> Result<Command, String> {
    plugin_sandbox_gate(ctx.manifest)?;
    let manifest = ctx.manifest;
    let entry_path = contained_entry(manifest)?;
    let mut argv: Vec<String> = Vec::new();
    match manifest.kind {
        PluginKind::Python => {
            // Rozwiązana ścieżka bezwzględna, nie goła nazwa: względny
            // wpis PATH nie wybierze python3 z bieżącego katalogu.
            // W trybie full argv jest ignorowane (bwrap woła python3
            // z oczyszczonego PATH wewnątrz piaskownicy).
            let python = if manifest.sandbox == SandboxMode::Full {
                PathBuf::from("python3")
            } else {
                let path_var = ctx.shell.get_var("PATH").unwrap_or("/usr/bin:/bin");
                crate::secure_io::resolve_program("python3", path_var).ok_or_else(|| {
                    "plugin python: nie znaleziono python3 w bezwzględnych wpisach PATH".to_string()
                })?
            };
            argv.push(python.to_string_lossy().to_string());
            argv.push(entry_path.to_string_lossy().to_string());
        }
        PluginKind::Rust | PluginKind::Process => {
            if !entry_path.is_file() {
                return Err(format!(
                    "plugin {}: brak binarki {} (zbuduj plugin)",
                    manifest.name,
                    entry_path.display()
                ));
            }
            argv.push(entry_path.to_string_lossy().to_string());
        }
        PluginKind::Native => return Err("plugin native nie idzie przez proces".to_string()),
    }
    let env = plugin_env(ctx);
    let mut command = match manifest.sandbox {
        SandboxMode::Full => build_bwrap_command(ctx, &argv, &env)?,
        SandboxMode::Limits | SandboxMode::Off => {
            let mut cmd = Command::new(&argv[0]);
            cmd.args(&argv[1..]);
            cmd.current_dir(&manifest.dir);
            cmd.env_clear();
            for (key, value) in &env {
                cmd.env(key, value);
            }
            if manifest.kind == PluginKind::Python {
                let shim_dir = ensure_python_shim(&ctx.home)?;
                cmd.env("PYTHONPATH", shim_dir);
            }
            cmd
        }
    };
    command.stdin(Stdio::piped());
    command.stdout(Stdio::piped());
    command.stderr(Stdio::piped());
    Ok(command)
}

/// sandbox=full przez bubblewrap: katalog pluginu read-only pod
/// /plugin, system read-only, tmpfs /tmp, sieć tylko przy
/// permissions.network. Brak bwrap albo probe fail = błąd 126,
/// nigdy ciche obniżenie do limits.
fn build_bwrap_command(
    ctx: &RunContext,
    _argv: &[String],
    env: &[(String, String)],
) -> Result<Command, String> {
    let manifest = ctx.manifest;
    let bwrap = find_in_path(ctx.shell.get_var("PATH"), "bwrap")
        .filter(|path| crate::secure_io::trusted_executable(path))
        .ok_or_else(|| {
            "sandbox=full: brak bubblewrap (bwrap) w PATH; plugin NIE został \
         uruchomiony (nie obniżam do limits)"
                .to_string()
        })?;
    let mut cmd = Command::new(bwrap);
    cmd.args([
        "--unshare-all",
        "--die-with-parent",
        "--new-session",
        // Pusty /proc (tmpfs): świeży proc bywa blokowany przez
        // maskowanie /proc w kontenerach, a pusty nie osłabia izolacji.
        "--tmpfs",
        "/proc",
        "--dev",
        "/dev",
        "--tmpfs",
        "/tmp",
    ]);
    if manifest.permissions.network {
        cmd.arg("--share-net");
    }
    for dir in ["/usr", "/lib", "/lib64", "/bin", "/sbin", "/etc/ssl"] {
        if Path::new(dir).exists() {
            cmd.args(["--ro-bind", dir, dir]);
        }
    }
    // Deklarowane fs_read/fs_write montujemy pod tymi samymi ścieżkami.
    for prefix in manifest
        .permissions
        .fs_read
        .iter()
        .chain(manifest.permissions.fs_write.iter())
    {
        let path = expand_home(prefix, &ctx.home);
        // Montujemy kanoniczną ścieżkę po tej samej kontroli co
        // host.fs: symlink prefiksu do / albo HOME nie przejdzie.
        let Ok(real) = std::fs::canonicalize(&path) else {
            continue;
        };
        if !canonical_prefix_allowed(&real, &ctx.home) {
            return Err(format!(
                "sandbox=full: prefiks uprawnień fs zbyt szeroki/wrażliwy: {prefix}"
            ));
        }
        let s = real.to_string_lossy().to_string();
        let write = manifest.permissions.fs_write.contains(prefix);
        cmd.args([if write { "--bind" } else { "--ro-bind" }, &s, &s]);
    }
    cmd.args([
        "--ro-bind",
        &manifest.dir.to_string_lossy(),
        "/plugin",
        "--chdir",
        "/plugin",
        "--clearenv",
    ]);
    for (key, value) in env {
        cmd.args(["--setenv", key, value]);
    }
    if manifest.kind == PluginKind::Python {
        let shim_dir = ensure_python_shim(&ctx.home)?;
        cmd.args([
            "--ro-bind",
            &shim_dir.to_string_lossy(),
            "/plugin-api",
            "--setenv",
            "PYTHONPATH",
            "/plugin-api",
        ]);
        cmd.args(["--", "python3", &format!("/plugin/{}", manifest.entry)]);
    } else {
        cmd.args(["--", &format!("/plugin/{}", manifest.entry)]);
    }
    Ok(cmd)
}

fn find_in_path(path_var: Option<&str>, program: &str) -> Option<PathBuf> {
    let path_var = path_var.unwrap_or_else(|| crate::sandbox::default_path());
    crate::secure_io::resolve_program(program, path_var)
}

fn rpc_error(id: &Json, code: i64, message: &str) -> Json {
    Json::Obj(vec![
        ("jsonrpc".into(), Json::Str("2.0".into())),
        ("id".into(), id.clone()),
        (
            "error".into(),
            Json::Obj(vec![
                ("code".into(), Json::Num(code as f64)),
                ("message".into(), Json::Str(message.to_string())),
            ]),
        ),
    ])
}

fn rpc_result(id: &Json, result: Json) -> Json {
    Json::Obj(vec![
        ("jsonrpc".into(), Json::Str("2.0".into())),
        ("id".into(), id.clone()),
        ("result".into(), result),
    ])
}

/// Obsługa wywołania host.* od pluginu; zwraca odpowiedź JSON-RPC.
fn handle_host_call(ctx: &RunContext, message: &Json, err: &mut dyn Write) -> Json {
    let id = message.get("id").cloned().unwrap_or(Json::Null);
    let method = message.get("method").and_then(Json::as_str).unwrap_or("");
    let params = message.get("params").cloned().unwrap_or(Json::Null);
    let perms = &ctx.manifest.permissions;
    let calls = ctx.host_calls.get() + 1;
    ctx.host_calls.set(calls);
    if calls > MAX_HOST_CALLS {
        return rpc_error(&id, -32003, "limit wywołań host.* pluginu przekroczony");
    }
    match method {
        "host.log" => {
            let lines = ctx.host_log_lines.get() + 1;
            ctx.host_log_lines.set(lines);
            if lines > MAX_HOST_LOG_LINES {
                return rpc_error(&id, -32003, "limit linii host.log pluginu przekroczony");
            }
            let raw = params.get("message").and_then(Json::as_str).unwrap_or("");
            // Sanityzacja: bez sekwencji sterujących terminala, limit długości.
            let text: String = raw
                .chars()
                .take(MAX_LOG_BYTES)
                .map(|c| if c.is_control() && c != '\t' { ' ' } else { c })
                .collect();
            let _ = writeln!(err, "plugin {}: {text}", ctx.manifest.name);
            rpc_result(&id, Json::Null)
        }
        "host.env" => {
            let name = params.get("name").and_then(Json::as_str).unwrap_or("");
            if !perms.env.iter().any(|n| n == name) {
                return rpc_error(
                    &id,
                    -32001,
                    &format!("brak uprawnienia env: {name} (permissions.env w plugin.rdza)"),
                );
            }
            match ctx.shell.get_var(name) {
                Some(value) if value.len() <= 64 * 1024 => {
                    rpc_result(&id, Json::Str(value.to_string()))
                }
                Some(_) => rpc_error(&id, -32003, "wartość env za długa"),
                None => rpc_result(&id, Json::Null),
            }
        }
        "host.fs.read" => {
            let path = params.get("path").and_then(Json::as_str).unwrap_or("");
            let Some(target) = resolve_allowed_path(path, &perms.fs_read, &ctx.home) else {
                return rpc_error(&id, -32001, &format!("brak uprawnienia fs_read: {path}"));
            };
            match host_fs_read(&target) {
                Ok(content) => rpc_result(&id, Json::Str(content)),
                Err(e) => rpc_error(&id, -32002, &format!("fs.read {path}: {e}")),
            }
        }
        "host.fs.write" => {
            let path = params.get("path").and_then(Json::as_str).unwrap_or("");
            let content = params.get("content").and_then(Json::as_str).unwrap_or("");
            let written = ctx.host_write_bytes.get().saturating_add(content.len());
            if written > MAX_HOST_WRITE_BYTES {
                return rpc_error(
                    &id,
                    -32003,
                    "limit łącznych zapisów host.fs.write przekroczony",
                );
            }
            ctx.host_write_bytes.set(written);
            let Some(target) = resolve_allowed_path(path, &perms.fs_write, &ctx.home) else {
                return rpc_error(&id, -32001, &format!("brak uprawnienia fs_write: {path}"));
            };
            match host_fs_write(&target, content) {
                Ok(()) => rpc_result(&id, Json::Null),
                Err(e) => rpc_error(&id, -32002, &format!("fs.write {path}: {e}")),
            }
        }
        "host.net.check" => {
            let host = params.get("host").and_then(Json::as_str).unwrap_or("");
            if !valid_network_host(host) {
                return rpc_error(&id, -32602, "host.net.check: nieprawidłowy host");
            }
            rpc_result(&id, Json::Bool(network_host_allowed(perms, host)))
        }
        "host.exec" => {
            if !perms.exec {
                return rpc_error(
                    &id,
                    -32001,
                    "brak uprawnienia exec (permissions.exec w plugin.rdza)",
                );
            }
            let argv: Vec<String> = match params.get("argv") {
                Some(Json::Arr(items)) => {
                    let mut out = Vec::new();
                    for item in items {
                        match item.as_str() {
                            Some(text) => out.push(text.to_string()),
                            None => {
                                return rpc_error(
                                    &id,
                                    -32602,
                                    "host.exec: argv musi być listą stringów",
                                )
                            }
                        }
                    }
                    out
                }
                _ => Vec::new(),
            };
            if let Err(e) = validate_exec_argv(&argv, &perms.exec_allow) {
                return rpc_error(&id, -32001, &e);
            }
            let remaining = ctx.deadline.saturating_duration_since(Instant::now());
            match run_host_exec(&argv, remaining, &ctx.home, &ctx.manifest.dir) {
                Ok((status, output)) => rpc_result(
                    &id,
                    Json::Obj(vec![
                        ("status".into(), Json::Num(status as f64)),
                        ("output".into(), Json::Str(output)),
                    ]),
                ),
                Err(e) => rpc_error(&id, -32002, &e),
            }
        }
        _ => rpc_error(&id, -32601, &format!("nieznana metoda hosta: {method}")),
    }
}

/// Walidacja argv host.exec: limity, brak NUL, allowlista programów.
pub fn validate_exec_argv(argv: &[String], allow: &[String]) -> Result<(), String> {
    if argv.is_empty() {
        return Err("host.exec: pusty argv".to_string());
    }
    if argv.len() > MAX_EXEC_ARGV {
        return Err(format!(
            "host.exec: za dużo argumentów (limit {MAX_EXEC_ARGV})"
        ));
    }
    for arg in argv {
        if arg.len() > MAX_EXEC_ARG_BYTES || arg.contains('\0') {
            return Err("host.exec: argument za długi albo zawiera NUL".to_string());
        }
    }
    if !allow.is_empty() {
        let program = &argv[0];
        // Goły wpis allowlisty pasuje tylko do gołej nazwy (rozwiązanej
        // potem w systemowym PATH), wpis bezwzględny tylko do dokładnej
        // ścieżki. Wcześniej exec_allow=["git"] pozwalał na /tmp/evil/git.
        let ok = allow.iter().any(|entry| {
            if Path::new(entry).is_absolute() {
                entry == program
            } else {
                !program.contains('/') && entry == program
            }
        });
        if !ok {
            return Err(format!(
                "host.exec: program {program} poza allowlistą exec_allow"
            ));
        }
    }
    Ok(())
}

/// Rozwiązuje program host.exec: ścieżka bezwzględna albo goła nazwa
/// szukana tylko w absolutnych katalogach PATH (bez cwd). Ścieżki
/// względne ze slashem odrzucamy (podmiana binarki z cwd pluginu).
fn resolve_exec_program(program: &str) -> Result<PathBuf, String> {
    if program.contains('/') {
        let path = Path::new(program);
        if !path.is_absolute() {
            return Err(format!(
                "host.exec: program musi być bezwzględny: {program}"
            ));
        }
        let real = std::fs::canonicalize(path).map_err(|e| format!("host.exec {program}: {e}"))?;
        if !crate::secure_io::is_executable(&real) {
            return Err(format!("host.exec: nie plik wykonywalny: {program}"));
        }
        return Ok(real);
    }
    // Systemowy PATH + Termux $PREFIX/bin (bezwzględny), nigdy cwd.
    let mut dirs = vec![
        "/usr/local/bin".to_string(),
        "/usr/bin".into(),
        "/bin".into(),
    ];
    if let Ok(prefix) = std::env::var("PREFIX") {
        if Path::new(&prefix).is_absolute() {
            dirs.insert(0, format!("{prefix}/bin"));
        }
    }
    let path_var = dirs.join(":");
    find_in_path(Some(&path_var), program)
        .filter(|path| crate::secure_io::trusted_executable(path))
        .ok_or_else(|| format!("host.exec: nie znaleziono programu: {program}"))
}

fn drain_capped<R: Read + Send + 'static>(mut reader: R) -> mpsc::Receiver<(Vec<u8>, bool)> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut truncated = false;
        let mut chunk = [0u8; 8192];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    if kept.len() < MAX_EXEC_OUTPUT_BYTES {
                        let take = (MAX_EXEC_OUTPUT_BYTES - kept.len()).min(n);
                        kept.extend_from_slice(&chunk[..take]);
                        if take < n {
                            truncated = true;
                        }
                    } else {
                        truncated = true;
                    }
                    // Dalej drenujemy, żeby dziecko nie zablokowało się
                    // na pełnym potoku przy dużym wyjściu.
                }
                Err(_) => break,
            }
        }
        let _ = tx.send((kept, truncated));
    });
    rx
}

/// host.exec: czyste środowisko (PATH/HOME/LANG/TERM), cwd = katalog
/// pluginu, własna grupa procesów zabijana przy timeout, stdout i
/// stderr drenowane równolegle z limitem (bez deadlocka potoku).
fn run_host_exec(
    argv: &[String],
    timeout: Duration,
    home: &str,
    plugin_dir: &Path,
) -> Result<(i32, String), String> {
    if timeout.is_zero() {
        return Err("host.exec: timeout pluginu".to_string());
    }
    let program = resolve_exec_program(&argv[0])?;
    let mut command = Command::new(&program);
    command
        .args(&argv[1..])
        .env_clear()
        .env(
            "PATH",
            match std::env::var("PREFIX") {
                Ok(prefix) if Path::new(&prefix).is_absolute() => {
                    format!("{prefix}/bin:/usr/local/bin:/usr/bin:/bin")
                }
                _ => "/usr/local/bin:/usr/bin:/bin".to_string(),
            },
        )
        .env("HOME", home)
        .env(
            "LANG",
            std::env::var("LANG").unwrap_or_else(|_| "C.UTF-8".into()),
        )
        .env(
            "TERM",
            std::env::var("TERM").unwrap_or_else(|_| "dumb".into()),
        )
        .current_dir(plugin_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    unsafe {
        use std::os::unix::process::CommandExt;
        command.pre_exec(|| {
            crate::sys::reset_child_signals();
            crate::sys::setpgid(0, 0);
            Ok(())
        });
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("host.exec {}: {e}", argv[0]))?;
    let out_rx = drain_capped(child.stdout.take().expect("stdout piped"));
    let err_rx = drain_capped(child.stderr.take().expect("stderr piped"));
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    kill_child_group(&child);
                    std::thread::sleep(Duration::from_millis(100));
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("host.exec: timeout pluginu".to_string());
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => return Err(format!("host.exec: {e}")),
        }
    };
    let (out_bytes, out_trunc) = out_rx.recv().unwrap_or_default();
    let (err_bytes, err_trunc) = err_rx.recv().unwrap_or_default();
    let mut output = String::from_utf8_lossy(&out_bytes).to_string();
    if !err_bytes.is_empty() {
        if !output.is_empty() && !output.ends_with('\n') {
            output.push('\n');
        }
        output.push_str(&String::from_utf8_lossy(&err_bytes));
    }
    if out_trunc || err_trunc {
        output.push_str(&format!(
            "\n[host.exec: wyjście przycięte do {MAX_EXEC_OUTPUT_BYTES} B na strumień]"
        ));
    }
    Ok((status.code().unwrap_or(127), output))
}

fn kill_child_group(child: &Child) {
    let pid = child.id() as i32;
    if crate::sys::kill(-pid, crate::sys::SIGTERM).is_err() {
        let _ = crate::sys::kill(pid, crate::sys::SIGTERM);
    }
}

/// Uruchamia plugin procesowy i zwraca status wyjścia.
fn run_process_plugin(
    ctx: &RunContext,
    args: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let manifest = ctx.manifest;
    let mut command = match build_command(ctx) {
        Ok(cmd) => cmd,
        Err(message) => {
            let _ = writeln!(err, "zlom: plugin {}: {message}", manifest.name);
            return 126;
        }
    };
    #[cfg(unix)]
    unsafe {
        use std::os::unix::process::CommandExt;
        let mode = manifest.sandbox;
        let timeout = manifest.timeout_secs;
        let cpu_secs = manifest.limits.cpu_secs;
        let memory_mb = manifest.limits.memory_mb;
        command.pre_exec(move || {
            crate::sys::reset_child_signals();
            crate::sys::setpgid(0, 0);
            if mode != SandboxMode::Off
                && !crate::sandbox::apply_limits_custom(Some(timeout), cpu_secs, memory_mb)
            {
                return Err(std::io::Error::from_raw_os_error(1));
            }
            Ok(())
        });
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            let _ = writeln!(
                err,
                "zlom: plugin {}: nie mogę uruchomić: {e}",
                manifest.name
            );
            return 127;
        }
    };
    let mut stdin = child.stdin.take().expect("stdin piped");
    let stdout = child.stdout.take().expect("stdout piped");
    let stderr = child.stderr.take().expect("stderr piped");
    // Czytelnik linii stdout pluginu z limitem rozmiaru linii.
    let (tx, rx) = mpsc::sync_channel::<Result<String, String>>(16);
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            let mut line = String::new();
            match reader
                .by_ref()
                .take((MAX_LINE_BYTES + 1) as u64)
                .read_line(&mut line)
            {
                Ok(0) => break,
                Ok(_) => {
                    if line.len() > MAX_LINE_BYTES {
                        let _ = tx.send(Err("linia JSON-RPC za długa".to_string()));
                        break;
                    }
                    if tx.send(Ok(line)).is_err() {
                        break;
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(e.to_string()));
                    break;
                }
            }
        }
    });
    let (err_tx, err_rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        // Drenujemy do końca (nadmiar odrzucamy), inaczej gadatliwy
        // plugin blokuje się na pełnym potoku stderr do timeoutu.
        let mut reader = stderr;
        let mut kept = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    let room = (64 * 1024usize).saturating_sub(kept.len());
                    kept.extend_from_slice(&chunk[..n.min(room)]);
                }
                Err(_) => break,
            }
        }
        let _ = err_tx.send(String::from_utf8_lossy(&kept).to_string());
    });
    let cwd = std::env::current_dir()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let request = Json::Obj(vec![
        ("jsonrpc".into(), Json::Str("2.0".into())),
        ("id".into(), Json::Num(1.0)),
        ("method".into(), Json::Str("plugin.run".into())),
        (
            "params".into(),
            Json::Obj(vec![
                ("api".into(), Json::Str(PLUGIN_API_VERSION.into())),
                (
                    "args".into(),
                    Json::Arr(args.iter().map(|a| Json::Str(a.clone())).collect()),
                ),
                ("cwd".into(), Json::Str(cwd)),
            ]),
        ),
    ]);
    if writeln!(stdin, "{}", request.to_string_compact()).is_err() {
        let _ = writeln!(err, "zlom: plugin {}: zamknięte stdin", manifest.name);
        kill_child_group(&child);
        let _ = child.wait();
        return 126;
    }
    let _ = stdin.flush();
    #[allow(unused_assignments)]
    let mut status: Option<i32> = None;
    loop {
        let remaining = ctx.deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            let _ = writeln!(
                err,
                "zlom: plugin {}: timeout {} s, zabijam",
                manifest.name, manifest.timeout_secs
            );
            kill_child_group(&child);
            std::thread::sleep(Duration::from_millis(200));
            let _ = child.kill();
            let _ = child.wait();
            status = Some(124);
            break;
        }
        match rx.recv_timeout(remaining.min(Duration::from_millis(100))) {
            Ok(Ok(line)) => {
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                let message = match parse_json(line) {
                    Ok(m) => m,
                    Err(e) => {
                        let _ = writeln!(err, "zlom: plugin {}: zły JSON: {e}", manifest.name);
                        kill_child_group(&child);
                        let _ = child.wait();
                        status = Some(126);
                        break;
                    }
                };
                if message.get("method").is_some() {
                    // Wywołanie host.* od pluginu.
                    let reply = handle_host_call(ctx, &message, err);
                    if writeln!(stdin, "{}", reply.to_string_compact()).is_err() {
                        kill_child_group(&child);
                        let _ = child.wait();
                        status = Some(126);
                        break;
                    }
                    let _ = stdin.flush();
                } else if message.get("id").and_then(Json::as_i64) == Some(1) {
                    if let Some(error) = message.get("error") {
                        let text = error
                            .get("message")
                            .and_then(Json::as_str)
                            .unwrap_or("błąd pluginu");
                        let _ = writeln!(
                            err,
                            "zlom: plugin {}: {}",
                            manifest.name,
                            crate::secure_io::sanitize_one_line(text)
                        );
                        status = Some(1);
                    } else {
                        let result = message.get("result").cloned().unwrap_or(Json::Null);
                        if let Some(output) = result.get("output").and_then(Json::as_str) {
                            let cap = (manifest.limits.max_output_kb as usize) * 1024;
                            let output = if output.len() > cap {
                                let mut end = cap;
                                while end > 0 && !output.is_char_boundary(end) {
                                    end -= 1;
                                }
                                let _ = writeln!(
                                    err,
                                    "zlom: plugin {}: wyjście przycięte do {} KiB (limits.max_output_kb)",
                                    manifest.name, manifest.limits.max_output_kb
                                );
                                &output[..end]
                            } else {
                                output
                            };
                            let _ = write!(out, "{output}");
                            if !output.is_empty() && !output.ends_with('\n') {
                                let _ = writeln!(out);
                            }
                        }
                        status = Some(
                            result
                                .get("status")
                                .and_then(Json::as_i64)
                                .unwrap_or(0)
                                .clamp(0, 255) as i32,
                        );
                    }
                    break;
                }
            }
            Ok(Err(e)) => {
                let _ = writeln!(err, "zlom: plugin {}: {e}", manifest.name);
                kill_child_group(&child);
                let _ = child.wait();
                status = Some(126);
                break;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Ok(Some(exit)) = child.try_wait() {
                    // Plugin skończył bez odpowiedzi JSON-RPC.
                    let _ = writeln!(
                        err,
                        "zlom: plugin {}: zakończył się bez odpowiedzi (kod {:?})",
                        manifest.name,
                        exit.code()
                    );
                    status = Some(exit.code().unwrap_or(126));
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let exit = child.wait().ok();
                let _ = writeln!(
                    err,
                    "zlom: plugin {}: zakończył się bez odpowiedzi (kod {:?})",
                    manifest.name,
                    exit.and_then(|s| s.code())
                );
                status = Some(126);
                break;
            }
        }
    }
    drop(stdin);
    // Plugin mógł zostać w tle po odpowiedzi: grupa dostaje SIGTERM.
    if let Ok(None) = child.try_wait() {
        kill_child_group(&child);
        let grace = Instant::now() + Duration::from_millis(500);
        while Instant::now() < grace {
            if let Ok(Some(_)) = child.try_wait() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = child.kill();
        let _ = child.wait();
    }
    if let Ok(text) = err_rx.recv_timeout(Duration::from_millis(200)) {
        let text = crate::secure_io::sanitize_display(&text);
        if !text.trim().is_empty() {
            let _ = write!(err, "{text}");
            if !text.ends_with('\n') {
                let _ = writeln!(err);
            }
        }
    }
    status.unwrap_or(126)
}

// ---------------------------------------------------------------------------
// Plugin native (.so, dlopen, jawne zaufanie)
// ---------------------------------------------------------------------------

#[cfg(unix)]
mod native {
    use std::ffi::{c_char, c_int, c_void, CString};

    extern "C" {
        fn dlopen(filename: *const c_char, flag: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        fn dlerror() -> *mut c_char;
    }

    const RTLD_NOW: c_int = 2;
    const RTLD_LOCAL: c_int = 0;

    type ApiFn = unsafe extern "C" fn() -> *const c_char;
    type RunFn = unsafe extern "C" fn(*const c_char, *mut c_char, usize) -> c_int;

    pub fn run(path: &std::path::Path, request_json: &str) -> Result<(i32, String), String> {
        let c_path = CString::new(path.to_string_lossy().as_bytes())
            .map_err(|_| "ścieżka ze znakiem NUL".to_string())?;
        unsafe {
            let handle = dlopen(c_path.as_ptr(), RTLD_NOW | RTLD_LOCAL);
            if handle.is_null() {
                return Err(format!("dlopen {}: {}", path.display(), dl_error()));
            }
            let api_sym = dlsym(handle, b"zlom_plugin_api\0".as_ptr() as *const c_char);
            let run_sym = dlsym(handle, b"zlom_plugin_run\0".as_ptr() as *const c_char);
            if api_sym.is_null() || run_sym.is_null() {
                return Err("brak symboli zlom_plugin_api / zlom_plugin_run".to_string());
            }
            let api_fn: ApiFn = std::mem::transmute(api_sym);
            let api_ptr = api_fn();
            if api_ptr.is_null() {
                return Err("zlom_plugin_api zwróciło NULL".to_string());
            }
            let api = std::ffi::CStr::from_ptr(api_ptr)
                .to_string_lossy()
                .to_string();
            if !super::api_compatible(&api) {
                return Err(format!(
                    "API native {api} niezgodne z hostem {}",
                    super::PLUGIN_API_VERSION
                ));
            }
            let run_fn: RunFn = std::mem::transmute(run_sym);
            let request = CString::new(request_json).map_err(|_| "request z NUL".to_string())?;
            let mut buffer = vec![0u8; 64 * 1024];
            let status = run_fn(
                request.as_ptr(),
                buffer.as_mut_ptr() as *mut c_char,
                buffer.len(),
            );
            let end = buffer.iter().position(|b| *b == 0).unwrap_or(buffer.len());
            let output = String::from_utf8_lossy(&buffer[..end]).to_string();
            // Celowo bez dlclose: kod mógł zostawić wątki/atexit.
            Ok((status, output))
        }
    }

    unsafe fn dl_error() -> String {
        let ptr = dlerror();
        if ptr.is_null() {
            "nieznany błąd".to_string()
        } else {
            std::ffi::CStr::from_ptr(ptr).to_string_lossy().to_string()
        }
    }
}

fn truncate_utf8(text: &str, cap: usize) -> &str {
    if text.len() <= cap {
        return text;
    }
    let mut end = cap;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Tryb pomocniczy: `zlom plugin-native-helper <plik.so> <request-json>`
/// albo `... <plik.so> -` z requestem na stdin (rodzic używa stdin,
/// żeby argumenty pluginu nie były widoczne w liście procesów).
/// ładuje .so w TYM procesie (dziecku powłoki) i wypisuje JSON
/// {status, output}. Rodzic nakłada limity/timeout/sandbox.
pub fn run_native_helper_cli(args: &[String]) -> i32 {
    let (Some(path), Some(request)) = (args.first(), args.get(1)) else {
        eprintln!("użycie: zlom plugin-native-helper <plik.so> <request-json>");
        return 2;
    };
    let request_owned;
    let request = if request == "-" {
        match crate::secure_io::read_capped_from(std::io::stdin(), 1024 * 1024) {
            Ok(bytes) => {
                request_owned = String::from_utf8_lossy(&bytes).to_string();
                &request_owned
            }
            Err(e) => {
                eprintln!("plugin-native-helper: request stdin: {e}");
                return 2;
            }
        }
    } else {
        request
    };
    #[cfg(unix)]
    {
        match native::run(Path::new(path), request) {
            Ok((status, output)) => {
                let reply = Json::Obj(vec![
                    ("status".into(), Json::Num(status as f64)),
                    ("output".into(), Json::Str(output)),
                ]);
                println!("{}", reply.to_string_compact());
                0
            }
            Err(e) => {
                eprintln!("plugin-native-helper: {e}");
                126
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (path, request);
        eprintln!("plugin-native-helper: tylko Unix");
        126
    }
}

#[allow(clippy::too_many_arguments)]
fn run_native_plugin(
    shell: &Shell,
    home: &str,
    manifest: &Manifest,
    args: &[String],
    trust_native: bool,
    trust_inprocess: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    if !manifest.native_trust || !(trust_native || trust_inprocess) {
        let _ = writeln!(
            err,
            "zlom: plugin {}: native wymaga native_trust = true w manifeście \
             ORAZ flagi --trust-native (proces pomocniczy z limitami)",
            manifest.name
        );
        return 126;
    }
    let request = Json::Obj(vec![
        ("api".into(), Json::Str(PLUGIN_API_VERSION.into())),
        (
            "args".into(),
            Json::Arr(args.iter().map(|a| Json::Str(a.clone())).collect()),
        ),
    ])
    .to_string_compact();
    if let Err(e) = plugin_sandbox_gate(manifest) {
        let _ = writeln!(err, "zlom: {e}");
        return 126;
    }
    if trust_inprocess {
        if manifest.sandbox != SandboxMode::Off {
            let _ = writeln!(
                err,
                "zlom: plugin {}: --trust-native-inprocess wymaga sandbox = \"off\" w manifeście",
                manifest.name
            );
            return 126;
        }
        let _ = writeln!(
            err,
            "zlom: plugin {}: UWAGA native w procesie powłoki, uprawnienia i sandbox nie obowiązują",
            manifest.name
        );
        #[cfg(unix)]
        {
            let entry = match contained_entry(manifest) {
                Ok(entry) => entry,
                Err(e) => {
                    let _ = writeln!(err, "zlom: {e}");
                    return 126;
                }
            };
            return match native::run(&entry, &request) {
                Ok((status, output)) => {
                    let _ = write!(out, "{output}");
                    if !output.is_empty() && !output.ends_with('\n') {
                        let _ = writeln!(out);
                    }
                    status.clamp(0, 255)
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: plugin {}: {e}", manifest.name);
                    126
                }
            };
        }
        #[cfg(not(unix))]
        {
            let _ = writeln!(err, "zlom: plugin {}: native tylko na Unix", manifest.name);
            return 126;
        }
    }
    // Izolacja: osobny proces pomocniczy z limitami CPU/RAM/czasu;
    // sandbox=full dokłada bubblewrap (sieć tylko przy network=true).
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => {
            let _ = writeln!(err, "zlom: plugin {}: current_exe: {e}", manifest.name);
            return 126;
        }
    };
    let so_path = match contained_entry(manifest) {
        Ok(path) => path,
        Err(e) => {
            let _ = writeln!(err, "zlom: {e}");
            return 126;
        }
    };
    let ctx = RunContext::new(shell, home.to_string(), manifest);
    let env = plugin_env(&ctx);
    let mut command = if manifest.sandbox == SandboxMode::Full {
        // bwrap: helper i .so read-only, sieć wg uprawnień.
        let Some(bwrap) = find_in_path(shell.get_var("PATH"), "bwrap")
            .filter(|path| crate::secure_io::trusted_executable(path))
        else {
            let _ = writeln!(
                err,
                "zlom: plugin {}: sandbox=full: brak bubblewrap, nie obniżam do limits",
                manifest.name
            );
            return 126;
        };
        let mut cmd = Command::new(bwrap);
        cmd.args([
            "--unshare-all",
            "--die-with-parent",
            "--new-session",
            "--tmpfs",
            "/proc",
            "--dev",
            "/dev",
            "--tmpfs",
            "/tmp",
        ]);
        if manifest.permissions.network {
            cmd.arg("--share-net");
        }
        for dir in ["/usr", "/lib", "/lib64", "/bin", "/sbin", "/etc/ssl"] {
            if Path::new(dir).exists() {
                cmd.args(["--ro-bind", dir, dir]);
            }
        }
        cmd.args([
            "--ro-bind",
            &manifest.dir.to_string_lossy(),
            "/plugin",
            "--ro-bind",
            &exe.to_string_lossy(),
            "/zlom-helper",
            "--chdir",
            "/plugin",
            "--clearenv",
        ]);
        for (key, value) in &env {
            cmd.args(["--setenv", key, value]);
        }
        cmd.args([
            "--",
            "/zlom-helper",
            "plugin-native-helper",
            &format!("/plugin/{}", manifest.entry),
            "-",
        ]);
        cmd
    } else {
        let mut cmd = Command::new(&exe);
        cmd.args(["plugin-native-helper", &so_path.to_string_lossy(), "-"]);
        cmd.current_dir(&manifest.dir);
        cmd.env_clear();
        for (key, value) in &env {
            cmd.env(key, value);
        }
        cmd
    };
    command.stdin(Stdio::piped());
    command.stdout(Stdio::piped());
    command.stderr(Stdio::piped());
    #[cfg(unix)]
    unsafe {
        use std::os::unix::process::CommandExt;
        let mode = manifest.sandbox;
        let timeout = manifest.timeout_secs;
        let cpu_secs = manifest.limits.cpu_secs;
        let memory_mb = manifest.limits.memory_mb;
        command.pre_exec(move || {
            crate::sys::reset_child_signals();
            crate::sys::setpgid(0, 0);
            if mode != SandboxMode::Off
                && !crate::sandbox::apply_limits_custom(Some(timeout), cpu_secs, memory_mb)
            {
                return Err(std::io::Error::from_raw_os_error(1));
            }
            Ok(())
        });
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            let _ = writeln!(err, "zlom: plugin {}: helper: {e}", manifest.name);
            return 127;
        }
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(request.as_bytes());
    }
    let stdout = child.stdout.take().expect("stdout piped");
    let stderr = child.stderr.take().expect("stderr piped");
    // JSON-escapowane wyjście może być kilka razy większe niż cap
    // treści; drenujemy całość, trzymamy ograniczony prefiks.
    let cap = ((manifest.limits.max_output_kb as usize) * 1024)
        .saturating_mul(6)
        .clamp(64 * 1024, 32 * 1024 * 1024);
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut reader = stdout;
        let mut kept = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    let room = cap.saturating_sub(kept.len());
                    kept.extend_from_slice(&chunk[..n.min(room)]);
                }
                Err(_) => break,
            }
        }
        let _ = tx.send(kept);
    });
    let (err_tx, err_rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        let mut reader = stderr;
        let mut kept = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    let room = (64 * 1024usize).saturating_sub(kept.len());
                    kept.extend_from_slice(&chunk[..n.min(room)]);
                }
                Err(_) => break,
            }
        }
        let _ = err_tx.send(String::from_utf8_lossy(&kept).to_string());
    });
    let deadline = ctx.deadline;
    let mut timed_out = false;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if Instant::now() >= deadline {
                    timed_out = true;
                    kill_child_group(&child);
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => break,
        }
    }
    if timed_out {
        let _ = writeln!(
            err,
            "zlom: plugin {}: timeout {} s, zabijam helper native",
            manifest.name, manifest.timeout_secs
        );
        return 124;
    }
    if let Ok(text) = err_rx.recv_timeout(Duration::from_millis(200)) {
        let text = crate::secure_io::sanitize_display(&text);
        if !text.trim().is_empty() {
            let _ = write!(err, "{text}");
            if !text.ends_with('\n') {
                let _ = writeln!(err);
            }
        }
    }
    let buf = rx.recv_timeout(Duration::from_secs(2)).unwrap_or_default();
    let text = String::from_utf8_lossy(&buf);
    let Some(line) = text.lines().last() else {
        let _ = writeln!(err, "zlom: plugin {}: helper bez odpowiedzi", manifest.name);
        return 126;
    };
    match parse_json(line) {
        Ok(reply) => {
            let status = reply
                .get("status")
                .and_then(Json::as_i64)
                .unwrap_or(126)
                .clamp(0, 255) as i32;
            let output = reply.get("output").and_then(Json::as_str).unwrap_or("");
            let cap = (manifest.limits.max_output_kb as usize) * 1024;
            let output = truncate_utf8(output, cap);
            let _ = write!(out, "{output}");
            if !output.is_empty() && !output.ends_with('\n') {
                let _ = writeln!(out);
            }
            status
        }
        Err(e) => {
            let _ = writeln!(err, "zlom: plugin {}: helper: zły JSON: {e}", manifest.name);
            126
        }
    }
}

// ---------------------------------------------------------------------------
// Instalacja / enable / disable
// ---------------------------------------------------------------------------

fn copy_plugin_tree(source: &Path, target: &Path) -> Result<(), String> {
    let mut files = 0usize;
    let mut bytes = 0u64;
    let mut scanned = 0usize;
    copy_tree_inner(source, target, &mut files, &mut bytes, &mut scanned, 0)
}

fn copy_tree_inner(
    source: &Path,
    target: &Path,
    files: &mut usize,
    bytes: &mut u64,
    scanned: &mut usize,
    depth: usize,
) -> Result<(), String> {
    if depth > 16 {
        return Err("install: paczka pluginu za głęboka".to_string());
    }
    crate::secure_io::ensure_private_dir(target).map_err(|e| format!("install: {e}"))?;
    for entry in std::fs::read_dir(source).map_err(|e| format!("install: {e}"))? {
        *scanned += 1;
        if *scanned > 8192 {
            return Err("install: paczka pluginu ma za dużo wpisów".to_string());
        }
        let entry = entry.map_err(|e| format!("install: {e}"))?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path).map_err(|e| format!("install: {e}"))?;
        if meta.file_type().is_symlink() {
            return Err(format!(
                "install: symlink w paczce pluginu odrzucony: {}",
                path.display()
            ));
        }
        let dest = target.join(entry.file_name());
        if meta.is_dir() {
            copy_tree_inner(&path, &dest, files, bytes, scanned, depth + 1)?;
        } else if meta.is_file() {
            *files += 1;
            *bytes = bytes.saturating_add(meta.len());
            if *files > MAX_PLUGIN_FILES || *bytes > MAX_PLUGIN_BYTES {
                return Err("install: paczka pluginu za duża".to_string());
            }
            // Źródło O_NOFOLLOW (wyścig podmiany na symlink), cel
            // create_new z docelowym trybem od początku.
            let mut options = std::fs::OpenOptions::new();
            options.read(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.custom_flags(O_NOFOLLOW | O_CLOEXEC);
            }
            let mut input = options
                .open(&path)
                .map_err(|e| format!("install: {}: {e}", path.display()))?;
            let mut out_options = std::fs::OpenOptions::new();
            out_options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
                let mode = if meta.mode() & 0o111 != 0 {
                    0o700
                } else {
                    0o600
                };
                out_options.mode(mode);
            }
            let mut output = out_options
                .open(&dest)
                .map_err(|e| format!("install: {}: {e}", dest.display()))?;
            let mut copied: u64 = 0;
            let mut chunk = [0u8; 64 * 1024];
            loop {
                let n = input
                    .read(&mut chunk)
                    .map_err(|e| format!("install: {e}"))?;
                if n == 0 {
                    break;
                }
                copied = copied.saturating_add(n as u64);
                if copied > meta.len() || bytes.saturating_add(copied) > MAX_PLUGIN_BYTES {
                    return Err("install: paczka pluginu za duża".to_string());
                }
                output
                    .write_all(&chunk[..n])
                    .map_err(|e| format!("install: {e}"))?;
            }
            output.sync_all().map_err(|e| format!("install: {e}"))?;
        } else {
            return Err(format!(
                "install: plik specjalny w paczce odrzucony: {}",
                path.display()
            ));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Integralność i podpis paczki (plugin.integrity.rdza)
// ---------------------------------------------------------------------------

pub const INTEGRITY_FILE: &str = "plugin.integrity.rdza";

fn hex_decode(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

/// HMAC-SHA256 (hex) na bazie sha256_hex z backup.rs.
pub fn hmac_sha256_hex(key: &[u8], data: &[u8]) -> String {
    let mut key_block = [0u8; 64];
    if key.len() > 64 {
        let digest = hex_decode(&crate::backup::sha256_hex(key)).unwrap_or_default();
        key_block[..digest.len()].copy_from_slice(&digest);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }
    let ipad: Vec<u8> = key_block.iter().map(|b| b ^ 0x36).collect();
    let opad: Vec<u8> = key_block.iter().map(|b| b ^ 0x5c).collect();
    let mut inner = ipad;
    inner.extend_from_slice(data);
    let inner_digest = hex_decode(&crate::backup::sha256_hex(&inner)).unwrap_or_default();
    let mut outer = opad;
    outer.extend_from_slice(&inner_digest);
    crate::backup::sha256_hex(&outer)
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Lista plików paczki (względne ścieżki, posortowane); symlink,
/// plik specjalny i przekroczenie limitów = błąd.
fn package_files(dir: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    fn walk(
        base: &Path,
        dir: &Path,
        out: &mut Vec<(String, PathBuf)>,
        bytes: &mut u64,
        scanned: &mut usize,
        depth: usize,
    ) -> Result<(), String> {
        if depth > 16 {
            return Err("integrity: paczka za głęboka".to_string());
        }
        for entry in std::fs::read_dir(dir).map_err(|e| format!("integrity: {e}"))? {
            *scanned += 1;
            if *scanned > 8192 {
                return Err("integrity: paczka ma za dużo wpisów".to_string());
            }
            let entry = entry.map_err(|e| format!("integrity: {e}"))?;
            let path = entry.path();
            let meta = std::fs::symlink_metadata(&path).map_err(|e| format!("integrity: {e}"))?;
            if meta.file_type().is_symlink() {
                return Err(format!(
                    "integrity: symlink w paczce odrzucony: {}",
                    path.display()
                ));
            }
            if meta.is_dir() {
                walk(base, &path, out, bytes, scanned, depth + 1)?;
            } else if meta.is_file() {
                let rel = path
                    .strip_prefix(base)
                    .map_err(|_| "integrity: ścieżka poza paczką".to_string())?
                    .to_string_lossy()
                    .replace('\\', "/");
                if rel == INTEGRITY_FILE || rel == ".disabled" {
                    continue;
                }
                *bytes = bytes
                    .checked_add(meta.len())
                    .ok_or("integrity: paczka za duża")?;
                if out.len() >= MAX_PLUGIN_FILES || *bytes > MAX_PLUGIN_BYTES {
                    return Err("integrity: paczka za duża".to_string());
                }
                out.push((rel, path));
            } else {
                return Err(format!(
                    "integrity: plik specjalny odrzucony: {}",
                    path.display()
                ));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out, &mut 0, &mut 0, 0)?;
    out.sort();
    Ok(out)
}

fn integrity_payload(dir: &Path) -> Result<String, String> {
    let mut payload = String::new();
    for (rel, path) in package_files(dir)? {
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(O_NOFOLLOW | O_CLOEXEC);
        }
        let file = options
            .open(&path)
            .map_err(|e| format!("integrity: {rel}: {e}"))?;
        let (hash, size) = crate::backup::sha256_reader(file, MAX_PLUGIN_BYTES)
            .map_err(|e| format!("integrity: {rel}: {e}"))?;
        payload.push_str(&format!(
            "file {{\n  path = \"{}\"\n  sha256 = \"{}\"\n  size = {}\n}}\n",
            rel.replace('\\', "\\\\").replace('"', "\\\""),
            hash,
            size
        ));
    }
    Ok(payload)
}

/// `plugin sign`: pisze plugin.integrity.rdza; z kluczem dokłada
/// podpis HMAC-SHA256 całego payloadu.
pub fn sign_package(dir: &Path, key: Option<&[u8]>) -> Result<PathBuf, String> {
    if !dir.join("plugin.rdza").is_file() {
        return Err(format!("sign: {} nie zawiera plugin.rdza", dir.display()));
    }
    let payload = integrity_payload(dir)?;
    let mut text = String::from("integrity {\n  algorithm = \"sha256\"\n");
    if let Some(key) = key {
        text.push_str(&format!(
            "  signature = \"hmac-sha256:{}\"\n",
            hmac_sha256_hex(key, payload.as_bytes())
        ));
    }
    text.push_str("}\n");
    text.push_str(&payload);
    let target = dir.join(INTEGRITY_FILE);
    crate::secure_io::write_private_atomic(&target, text.as_bytes(), 0o600)
        .map_err(|e| format!("sign: {e}"))?;
    Ok(target)
}

/// Weryfikacja integralności przed instalacją/uruchomieniem:
/// brak pliku = Ok(false); obecny = każdy plik musi się zgadzać,
/// brakujący/dodatkowy/zmieniony = błąd. Podpis HMAC wymaga klucza.
pub fn verify_package(dir: &Path, key: Option<&[u8]>) -> Result<bool, String> {
    let path = dir.join(INTEGRITY_FILE);
    match std::fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => {}
        Ok(_) => return Err("integrity: plugin.integrity.rdza nie jest plikiem".to_string()),
        Err(_) => return Ok(false),
    }
    let text = crate::secure_io::read_capped_string(&path, 4 * 1024 * 1024)
        .map_err(|e| format!("integrity: {e}"))?;
    let document = parse_rdza(&text).map_err(|e| format!("integrity: {e}"))?;
    let header = document
        .block("integrity")
        .ok_or("integrity: brak bloku integrity")?;
    if header.get_str("algorithm") != Some("sha256") {
        return Err("integrity: nieznany algorithm (oczekiwano sha256)".to_string());
    }
    let payload = integrity_payload(dir)?;
    // Payload w pliku = wszystko po bloku integrity; porównujemy
    // z payloadem przeliczonym z dysku (kolejność posortowana).
    let stored_payload = text
        .split_once("}\n")
        .map(|x| x.1)
        .ok_or("integrity: uszkodzony plik")?;
    if stored_payload != payload {
        return Err(
            "integrity: pliki paczki nie zgadzają się z plugin.integrity.rdza \
             (zmieniony, brakujący albo dodatkowy plik)"
                .to_string(),
        );
    }
    if let Some(signature) = header.get_str("signature") {
        let Some(expected) = signature.strip_prefix("hmac-sha256:") else {
            return Err("integrity: nieznany format podpisu".to_string());
        };
        let Some(key) = key else {
            return Err(
                "integrity: paczka podpisana, brak klucza (--key albo ZLOM_PLUGIN_SIGN_KEY)"
                    .to_string(),
            );
        };
        let actual = hmac_sha256_hex(key, payload.as_bytes());
        if !constant_time_eq(expected, &actual) {
            return Err(
                "integrity: podpis HMAC niezgodny (podmieniona paczka albo zły klucz)".to_string(),
            );
        }
    }
    Ok(true)
}

fn sign_key(shell: &Shell, args: &[String]) -> Result<Option<Vec<u8>>, String> {
    if let Some(pos) = args.iter().position(|a| a == "--key") {
        let Some(path) = args.get(pos + 1) else {
            return Err("--key wymaga ścieżki pliku klucza".to_string());
        };
        let home = shell.get_var("HOME").unwrap_or("");
        let key_path = expand_home(path, home);
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if let Ok(meta) = std::fs::symlink_metadata(&key_path) {
                if meta.file_type().is_symlink() || meta.mode() & 0o077 != 0 {
                    return Err(format!(
                        "klucz {path}: wymagany plik regularny 0600 (chmod 600)"
                    ));
                }
            }
        }
        let data = crate::secure_io::read_capped(&key_path, 64 * 1024)
            .map_err(|e| format!("klucz {path}: {e}"))?;
        let trimmed = String::from_utf8_lossy(&data).trim().to_string();
        if trimmed.is_empty() {
            return Err("klucz pusty".to_string());
        }
        return Ok(Some(trimmed.into_bytes()));
    }
    Ok(shell
        .get_var("ZLOM_PLUGIN_SIGN_KEY")
        .filter(|v| !v.is_empty() && v.len() <= 64 * 1024)
        .map(|v| v.as_bytes().to_vec()))
}

#[allow(dead_code)] // wrapper dla testów i prostych wywołań
fn install_plugin(home: &str, source: &Path, force: bool) -> Result<Manifest, String> {
    install_plugin_opts(home, source, force, None, false, true)
}

fn install_plugin_opts(
    home: &str,
    source: &Path,
    force: bool,
    key: Option<&[u8]>,
    require_signature: bool,
    verify: bool,
) -> Result<Manifest, String> {
    let source = if source.is_file()
        && source
            .file_name()
            .map(|n| n == "plugin.rdza")
            .unwrap_or(false)
    {
        source.parent().ok_or("install: zła ścieżka")?.to_path_buf()
    } else {
        source.to_path_buf()
    };
    if !source.join("plugin.rdza").is_file() {
        return Err(format!(
            "install: {} nie zawiera plugin.rdza",
            source.display()
        ));
    }
    // Walidacja manifestu przed kopiowaniem (bez wymogu zaufanych
    // uprawnień źródła; kopia dostaje 0700/0600).
    let content =
        crate::secure_io::read_capped_string(&source.join("plugin.rdza"), MAX_MANIFEST_BYTES)
            .map_err(|e| format!("install: {e}"))?;
    let manifest = parse_manifest(&content, &source)?;
    if verify {
        let present = verify_package(&source, key)?;
        if require_signature && !present {
            return Err("install: brak plugin.integrity.rdza (--require-signature)".to_string());
        }
    }
    crate::secure_io::ensure_private_dir(&Path::new(home).join(".zlom"))
        .map_err(|e| format!("install: {e}"))?;
    let root = plugins_root(home);
    crate::secure_io::ensure_private_dir(&root).map_err(|e| format!("install: {e}"))?;
    let target = root.join(&manifest.name);
    if let Ok(meta) = std::fs::symlink_metadata(&target) {
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(format!(
                "install: {} istnieje i nie jest katalogiem pluginu",
                target.display()
            ));
        }
        if !force {
            return Err(format!(
                "install: plugin {} już istnieje (--force nadpisuje)",
                manifest.name
            ));
        }
        std::fs::remove_dir_all(&target).map_err(|e| format!("install: {e}"))?;
    }
    if let Err(e) = copy_plugin_tree(&source, &target) {
        let _ = std::fs::remove_dir_all(&target);
        return Err(e);
    }
    load_manifest(&target)
}

// ---------------------------------------------------------------------------
// Rejestr pluginów przez SWAPSRV (`plugin search|install|publish`)
//
// Konwencja: plugin <nazwa> mieszka w SWAPSRV jako moduł
// `plugin-<nazwa>`, artefakt kind=rdza-package: jeden plik .rdza
// (bundle) z manifestem i wszystkimi plikami pluginu zakodowanymi
// base64. Dzięki temu instalacja z rejestru przechodzi tę samą
// walidację co lokalna (parse_manifest + install_plugin: limity,
// brak symlinków, uprawnienia 0700/0600), a native_trust z paczki
// jest zawsze zerowane — zaufanie do native .so podejmuje tylko
// użytkownik lokalnie, nigdy rejestr. Integralność transportu:
// klient swapsrv weryfikuje X-Sha256 przy `get`; podpis (signature
// w metadata SWAPSRV) nie jest tu weryfikowany kryptograficznie —
// rejestr traktuj jak źródło kodu, któremu ufasz (jak lokalny katalog).
// Adres/token: SWAPSRV_URL/SWAPSRV_TOKEN (jak builtin swapsrv),
// binarka: ZLOM_SWAPSRV_BIN, PATH albo bundlowana Programs/swapsrv.
// ---------------------------------------------------------------------------

pub const REGISTRY_PREFIX: &str = "plugin-";
pub const MAX_BUNDLE_BYTES: u64 = 96 * 1024 * 1024;

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        out.push(B64[(b[0] >> 2) as usize] as char);
        out.push(B64[(((b[0] & 3) << 4) | (b[1] >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 {
            B64[(((b[1] & 15) << 2) | (b[2] >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64[(b[2] & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

pub fn base64_decode(text: &str) -> Result<Vec<u8>, String> {
    let mut vals: Vec<u8> = Vec::with_capacity(text.len());
    for c in text.chars() {
        if c.is_whitespace() {
            continue;
        }
        if c == '=' {
            break;
        }
        let v = B64
            .iter()
            .position(|b| *b as char == c)
            .ok_or_else(|| format!("base64: zły znak {c:?}"))?;
        vals.push(v as u8);
    }
    let mut out = Vec::with_capacity(vals.len() * 3 / 4);
    for chunk in vals.chunks(4) {
        if chunk.len() == 1 {
            return Err("base64: urwana grupa".to_string());
        }
        let n = chunk.iter().fold(0u32, |acc, v| (acc << 6) | *v as u32) << (6 * (4 - chunk.len()));
        out.push((n >> 16) as u8);
        if chunk.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(n as u8);
        }
    }
    Ok(out)
}

/// Porównanie wersji kropkowych: 1.10 > 1.9, brak członu = 0.
pub fn cmp_version(a: &str, b: &str) -> std::cmp::Ordering {
    let pa: Vec<&str> = a.split(['.', '-']).collect();
    let pb: Vec<&str> = b.split(['.', '-']).collect();
    for i in 0..pa.len().max(pb.len()) {
        let (x, y) = (
            pa.get(i).copied().unwrap_or("0"),
            pb.get(i).copied().unwrap_or("0"),
        );
        let ord = match (x.parse::<u64>(), y.parse::<u64>()) {
            (Ok(nx), Ok(ny)) => nx.cmp(&ny),
            _ => x.cmp(y),
        };
        if ord != std::cmp::Ordering::Equal {
            return ord;
        }
    }
    std::cmp::Ordering::Equal
}

#[derive(Debug, Clone, PartialEq)]
pub struct RegistryEntry {
    /// Nazwa pluginu bez prefiksu `plugin-`.
    pub name: String,
    pub version: String,
    pub kind: String,
    pub description: String,
    pub size: u64,
    pub sha256: String,
}

/// Parsuje JSON `swapsrv list` ({modules:[...]}) albo
/// `swapsrv info` ({name, versions:[...]}); zostawia tylko moduły
/// `plugin-*` (rejestr pluginów), opcjonalnie filtruje zapytaniem.
pub fn parse_registry(text: &str, query: Option<&str>) -> Result<Vec<RegistryEntry>, String> {
    if text.len() > 16 * 1024 * 1024 {
        return Err("swapsrv: odpowiedź rejestru za duża".to_string());
    }
    let root = parse_json(text).map_err(|e| format!("swapsrv: zły JSON listy: {e}"))?;
    let modules: Vec<&Json> = match root.get("modules") {
        Some(Json::Arr(items)) => items.iter().collect(),
        _ => vec![&root],
    };
    let query = query.map(|q| q.to_ascii_lowercase());
    let mut out = Vec::new();
    for module in modules.into_iter().take(4096) {
        let Some(module_name) = module.get("name").and_then(Json::as_str) else {
            continue;
        };
        let Some(name) = module_name.strip_prefix(REGISTRY_PREFIX) else {
            continue;
        };
        if !valid_plugin_name(name) {
            continue;
        }
        let Some(Json::Arr(versions)) = module.get("versions") else {
            continue;
        };
        for version in versions.iter().take(1024) {
            if out.len() >= 8192 {
                break;
            }
            let entry = RegistryEntry {
                name: name.to_string(),
                version: version
                    .get("version")
                    .and_then(Json::as_str)
                    .unwrap_or_default()
                    .to_string(),
                kind: version
                    .get("kind")
                    .and_then(Json::as_str)
                    .unwrap_or_default()
                    .to_string(),
                description: crate::secure_io::sanitize_one_line(
                    version
                        .get("description")
                        .and_then(Json::as_str)
                        .unwrap_or_default(),
                )
                .chars()
                .take(512)
                .collect(),
                size: version.get("size").and_then(Json::as_i64).unwrap_or(0) as u64,
                sha256: version
                    .get("sha256")
                    .and_then(Json::as_str)
                    .unwrap_or_default()
                    .to_string(),
            };
            if !valid_version(&entry.version)
                || entry.kind.len() > 64
                || entry.kind.chars().any(|c| c.is_control())
                || entry.sha256.len() > 128
            {
                continue;
            }
            if let Some(q) = &query {
                if !entry.name.to_ascii_lowercase().contains(q)
                    && !entry.description.to_ascii_lowercase().contains(q)
                {
                    continue;
                }
            }
            out.push(entry);
        }
    }
    out.sort_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then(cmp_version(&a.version, &b.version))
    });
    Ok(out)
}

fn collect_bundle_files(
    dir: &Path,
    prefix: &str,
    out: &mut Vec<(String, PathBuf)>,
    depth: usize,
) -> Result<(), String> {
    if depth > 16 {
        return Err("publish: za głęboki katalog pluginu".to_string());
    }
    let mut items: Vec<(String, PathBuf)> = Vec::new();
    for entry in std::fs::read_dir(dir)
        .map_err(|e| format!("publish: {}: {e}", dir.display()))?
        .take(8192)
    {
        let entry = entry.map_err(|e| format!("publish: {e}"))?;
        items.push((
            entry.file_name().to_string_lossy().to_string(),
            entry.path(),
        ));
        if out.len() + items.len() > MAX_PLUGIN_FILES + 64 {
            return Err("publish: za dużo plików w pluginie".to_string());
        }
    }
    items.sort();
    for (name, path) in items {
        if name == ".disabled" {
            continue;
        }
        let rel = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        let meta = std::fs::symlink_metadata(&path).map_err(|e| format!("publish: {e}"))?;
        if meta.file_type().is_symlink() {
            return Err(format!("publish: symlink w pluginie odrzucony: {rel}"));
        }
        if meta.is_dir() {
            collect_bundle_files(&path, &rel, out, depth + 1)?;
        } else if meta.is_file() {
            if out.len() >= MAX_PLUGIN_FILES {
                return Err("publish: za dużo plików w pluginie".to_string());
            }
            out.push((rel, path));
        } else {
            return Err(format!("publish: plik specjalny w pluginie: {rel}"));
        }
    }
    Ok(())
}

/// Serializuje zainstalowany plugin do bundle .rdza (rejestr SWAPSRV).
pub fn serialize_bundle(manifest: &Manifest) -> Result<String, String> {
    let mut files = Vec::new();
    collect_bundle_files(&manifest.dir, "", &mut files, 0)?;
    if files.len() > MAX_PLUGIN_FILES {
        return Err("publish: za dużo plików w pluginie".to_string());
    }
    if !files.iter().any(|(rel, _)| rel == "plugin.rdza") {
        return Err("publish: brak plugin.rdza w katalogu pluginu".to_string());
    }
    let mut out = format!(
        "plugin_bundle {{\n  name = \"{}\"\n  version = \"{}\"\n  api = \"{}\"\n  kind = \"{}\"\n  description = \"{}\"\n}}\n",
        crate::tools::json_escape(&manifest.name),
        crate::tools::json_escape(&manifest.version),
        crate::tools::json_escape(&manifest.api),
        manifest.kind.name(),
        crate::tools::json_escape(&manifest.description)
    );
    let mut total: u64 = 0;
    for (rel, path) in &files {
        let meta = std::fs::symlink_metadata(path).map_err(|e| format!("publish: {rel}: {e}"))?;
        total = total
            .checked_add(meta.len())
            .filter(|t| *t <= MAX_PLUGIN_BYTES)
            .ok_or("publish: plugin za duży")?;
        let data = crate::secure_io::read_capped(path, meta.len())
            .map_err(|e| format!("publish: {rel}: {e}"))?;
        #[cfg(unix)]
        let mode = {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(path)
                .map(|m| m.permissions().mode() & 0o777)
                .unwrap_or(0o600)
        };
        #[cfg(not(unix))]
        let mode = 0o600;
        out.push_str(&format!(
            "file {{\n  path = \"{}\"\n  mode = {}\n  encoding = \"base64\"\n  content = \"{}\"\n}}\n",
            crate::tools::json_escape(rel),
            mode,
            base64_encode(&data)
        ));
    }
    Ok(out)
}

/// Parsuje i waliduje bundle z rejestru. Zwraca (manifest, pliki).
/// Manifest przechodzi parse_manifest; nazwa musi zgadzać się
/// z bundle i oczekiwaną nazwą z instalacji.
type BundleResult = Result<(Manifest, Vec<(String, u32, Vec<u8>)>), String>;

pub fn parse_bundle(text: &str, expected_name: &str) -> BundleResult {
    if text.len() as u64 > MAX_BUNDLE_BYTES {
        return Err("rejestr: bundle za duży".to_string());
    }
    let doc = parse_rdza(text).map_err(|e| format!("rejestr: bundle .rdza: {e}"))?;
    let head = doc
        .block("plugin_bundle")
        .ok_or("rejestr: bundle bez bloku plugin_bundle (to nie paczka pluginu?)")?;
    let bundle_name = head.get_str("name").unwrap_or_default();
    if bundle_name != expected_name {
        return Err(format!(
            "rejestr: bundle nazywa się {bundle_name}, oczekiwano {expected_name} — odrzucam"
        ));
    }
    let bundle_version = head.get_str("version").unwrap_or_default().to_string();
    if !bundle_version.is_empty() && !valid_version(&bundle_version) {
        return Err("rejestr: nieprawidłowa wersja bundle".to_string());
    }
    let mut files: Vec<(String, u32, Vec<u8>)> = Vec::new();
    let mut total: u64 = 0;
    for block in doc.blocks_named("file") {
        let rel = block
            .get_str("path")
            .ok_or("rejestr: file bez path")?
            .to_string();
        validate_entry(&rel).map_err(|e| format!("rejestr: {e}"))?;
        if files.iter().any(|(existing, _, _)| *existing == rel) {
            return Err(format!("rejestr: duplikat pliku w bundle: {rel}"));
        }
        if block.get_str("encoding") != Some("base64") {
            return Err(format!("rejestr: {rel}: encoding musi być base64"));
        }
        let content = block
            .get_str("content")
            .ok_or("rejestr: file bez content")?;
        if content.len() as u64 > MAX_PLUGIN_BYTES.saturating_mul(2) {
            return Err("rejestr: bundle przekracza limity pluginu".to_string());
        }
        let data = base64_decode(content).map_err(|e| format!("rejestr: {rel}: {e}"))?;
        total = total
            .checked_add(data.len() as u64)
            .ok_or("rejestr: bundle przekracza limity pluginu")?;
        if total > MAX_PLUGIN_BYTES || files.len() >= MAX_PLUGIN_FILES {
            return Err("rejestr: bundle przekracza limity pluginu".to_string());
        }
        let mode = match block.get("mode") {
            Some(RdzaValue::Number(n)) => n.parse::<u32>().unwrap_or(0o600) & 0o777,
            _ => 0o600,
        };
        files.push((rel, mode, data));
    }
    let manifest_text = files
        .iter()
        .find(|(rel, _, _)| rel == "plugin.rdza")
        .map(|(_, _, data)| String::from_utf8_lossy(data).to_string())
        .ok_or("rejestr: bundle bez plugin.rdza")?;
    if manifest_text.len() as u64 > MAX_MANIFEST_BYTES {
        return Err("rejestr: manifest za duży".to_string());
    }
    let manifest = parse_manifest(&manifest_text, Path::new("/rejestr"))?;
    if manifest.name != expected_name {
        return Err(format!(
            "rejestr: manifest nazywa się {}, oczekiwano {expected_name} — odrzucam",
            manifest.name
        ));
    }
    if !bundle_version.is_empty() && manifest.version != bundle_version {
        return Err(format!(
            "rejestr: wersja bundle {bundle_version} != manifest {} — odrzucam",
            manifest.version
        ));
    }
    if !files.iter().any(|(rel, _, _)| *rel == manifest.entry) {
        return Err(format!(
            "rejestr: bundle bez pliku entry {}",
            manifest.entry
        ));
    }
    Ok((manifest, files))
}

/// Zeruje native_trust w tekście manifestu: rejestr nigdy nie
/// udziela zaufania do kodu native w procesie powłoki.
pub fn force_native_trust_false(text: &str) -> String {
    text.lines()
        .map(|line| {
            let trimmed = line.trim_start();
            if trimmed.starts_with("native_trust") {
                let indent = &line[..line.len() - trimmed.len()];
                format!("{indent}native_trust = false")
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + if text.ends_with('\n') { "\n" } else { "" }
}

fn find_swapsrv(shell: &Shell) -> Option<PathBuf> {
    if let Some(bin) = shell
        .get_var("ZLOM_SWAPSRV_BIN")
        .map(str::to_string)
        .or_else(|| std::env::var("ZLOM_SWAPSRV_BIN").ok())
        .filter(|b| !b.is_empty())
    {
        let path = PathBuf::from(bin);
        // Jawna zmienna też musi wskazywać bezwzględną, zaufaną binarkę;
        // względna ścieżka zależałaby od bieżącego katalogu.
        if path.is_absolute() && crate::secure_io::trusted_executable(&path) {
            return Some(path);
        }
        return None;
    }
    if let Some(path) = crate::builtins::find_in_path(shell, "swapsrv")
        .filter(|path| crate::secure_io::trusted_executable(path))
    {
        return Some(path);
    }
    // Bundlowana binarka z repo (jak builtin swapsrv).
    let exe = std::env::current_exe().ok()?;
    let mut dir = exe.parent()?.to_path_buf();
    for _ in 0..6 {
        for candidate in [
            dir.join("Programs/swapsrv/target/release/swapsrv"),
            dir.join("swapsrv/target/release/swapsrv"),
            dir.join("../swapsrv/target/release/swapsrv"),
        ] {
            if crate::secure_io::trusted_executable(&candidate) {
                return Some(candidate);
            }
        }
        if !dir.pop() {
            break;
        }
    }
    None
}

fn swapsrv_command(shell: &Shell) -> Result<Command, String> {
    let bin = find_swapsrv(shell).ok_or_else(|| {
        "nie znaleziono `swapsrv` w PATH ani bundlowanej Programs/swapsrv \
         (zbuduj: cd Programs/swapsrv && cargo build --release)"
            .to_string()
    })?;
    let mut command = Command::new(bin);
    command.env_clear();
    // Minimalne środowisko: swapsrv dostaje token/URL/proxy i podstawy,
    // nie cały eksport powłoki z sekretami użytkownika.
    for key in [
        "HOME",
        "PATH",
        "TERM",
        "LANG",
        "SWAPSRV_URL",
        "SWAPSRV_TOKEN",
        "ALL_PROXY",
        "all_proxy",
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
        "NO_PROXY",
        "no_proxy",
        "RDZA_TOR",
        "PREFIX",
        "TMPDIR",
    ] {
        if let Some(value) = shell.get_var(key) {
            if key == "PATH" {
                command.env(key, crate::sandbox::sanitize_path(value));
            } else {
                command.env(key, value);
            }
        } else if let Ok(value) = std::env::var(key) {
            if key == "PATH" {
                command.env(key, crate::sandbox::sanitize_path(&value));
            } else {
                command.env(key, value);
            }
        }
    }
    if shell.get_var("SWAPSRV_URL").is_none() && std::env::var_os("SWAPSRV_URL").is_none() {
        command.env("SWAPSRV_URL", "http://127.0.0.1:7421");
    }
    Ok(command)
}

/// swapsrv z przechwyconym wyjściem: (status, stdout, stderr).
fn run_swapsrv_capture(shell: &Shell, args: &[String]) -> Result<(i32, String, String), String> {
    let mut command = swapsrv_command(shell)?;
    command.args(args);
    let output =
        crate::secure_io::run_captured(&mut command, Duration::from_secs(120), 16 * 1024 * 1024)
            .map_err(|e| format!("swapsrv: {e}"))?;
    if output.timed_out {
        return Err("swapsrv: timeout 120 s".to_string());
    }
    Ok((
        output.status.code().unwrap_or(1),
        String::from_utf8_lossy(&output.stdout).to_string(),
        crate::secure_io::sanitize_display(&String::from_utf8_lossy(&output.stderr)),
    ))
}

/// Delegacja do binarki swapsrv (wyjście na żywo, jak builtin swapsrv).
fn run_swapsrv(shell: &Shell, args: &[String], err: &mut dyn Write) -> i32 {
    match swapsrv_command(shell) {
        Ok(mut command) => match command.args(args).status() {
            Ok(status) => status.code().unwrap_or(1),
            Err(e) => {
                let _ = writeln!(err, "zlom: plugin: swapsrv: {e}");
                1
            }
        },
        Err(e) => {
            let _ = writeln!(err, "zlom: plugin: {e}");
            1
        }
    }
}

fn cmd_plugin_search(
    shell: &Shell,
    home: &str,
    query: Option<&str>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let (code, stdout, stderr) = match run_swapsrv_capture(shell, &["list".to_string()]) {
        Ok(result) => result,
        Err(e) => {
            let _ = writeln!(err, "zlom: plugin search: {e}");
            return 1;
        }
    };
    if code != 0 {
        let _ = write!(err, "{stderr}");
        let _ = writeln!(
            err,
            "zlom: plugin search: swapsrv list: status {code} (serwer działa? SWAPSRV_URL)"
        );
        return code;
    }
    let entries = match parse_registry(&stdout, query) {
        Ok(entries) => entries,
        Err(e) => {
            let _ = writeln!(err, "zlom: plugin search: {e}");
            return 1;
        }
    };
    // Tylko paczki pluginów; dla każdej nazwy najnowsza wersja.
    let mut latest: Vec<&RegistryEntry> = Vec::new();
    for entry in entries.iter().filter(|e| e.kind == "rdza-package") {
        match latest.iter_mut().find(|e| e.name == entry.name) {
            Some(slot) => {
                if cmp_version(&entry.version, &slot.version) == std::cmp::Ordering::Greater {
                    *slot = entry;
                }
            }
            None => latest.push(entry),
        }
    }
    if latest.is_empty() {
        let _ = writeln!(
            out,
            "rejestr SWAPSRV: brak pluginów{} (plugin publish <nazwa> publikuje)",
            query
                .map(|q| format!(" dla zapytania {q:?}"))
                .unwrap_or_default()
        );
        return 0;
    }
    for entry in latest {
        let installed = find(home, &entry.name)
            .map(|m| format!(" [zainstalowany {}]", m.version))
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "{} {} ({} B){}{}",
            entry.name,
            entry.version,
            entry.size,
            if entry.description.is_empty() {
                String::new()
            } else {
                format!(" — {}", entry.description)
            },
            installed
        );
    }
    let _ = writeln!(out, "instalacja: plugin install <nazwa>[@wersja]");
    0
}

fn install_from_registry(
    shell: &Shell,
    home: &str,
    spec: &str,
    force: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let (name, requested) = match spec.split_once('@') {
        Some((name, version)) => (name.to_string(), Some(version.to_string())),
        None => (spec.to_string(), None),
    };
    if !valid_plugin_name(&name) {
        let _ = writeln!(err, "zlom: plugin install: zła nazwa pluginu: {name}");
        return 2;
    }
    if let Some(version) = &requested {
        if !valid_version(version) {
            let _ = writeln!(err, "zlom: plugin install: zła wersja: {version}");
            return 2;
        }
    }
    let module = format!("{REGISTRY_PREFIX}{name}");
    // Bez wersji: najnowsza paczka rdza-package z metadata.
    let version = match requested {
        Some(version) => version,
        None => {
            let (code, stdout, stderr) =
                match run_swapsrv_capture(shell, &["info".into(), module.clone()]) {
                    Ok(result) => result,
                    Err(e) => {
                        let _ = writeln!(err, "zlom: plugin install: {e}");
                        return 1;
                    }
                };
            if code != 0 {
                let _ = write!(err, "{stderr}");
                let _ = writeln!(
                    err,
                    "zlom: plugin install: brak {module} w rejestrze SWAPSRV (plugin search)"
                );
                return 1;
            }
            let entries = parse_registry(&stdout, None).unwrap_or_default();
            let best = entries
                .iter()
                .filter(|e| e.kind == "rdza-package")
                .max_by(|a, b| cmp_version(&a.version, &b.version));
            match best {
                Some(entry) => entry.version.clone(),
                None => {
                    let _ = writeln!(
                        err,
                        "zlom: plugin install: {module} nie ma paczki rdza-package \
                         (sam native .so pobierzesz: plugin fetch {name})"
                    );
                    return 1;
                }
            }
        }
    };
    if !valid_version(&version) {
        let _ = writeln!(
            err,
            "zlom: plugin install: zła wersja z rejestru: {version}"
        );
        return 2;
    }
    if let Err(e) = crate::secure_io::ensure_private_dir(&Path::new(home).join(".zlom")) {
        let _ = writeln!(err, "zlom: plugin install: {e}");
        return 1;
    }
    let root = plugins_root(home);
    if let Err(e) = crate::secure_io::ensure_private_dir(&root) {
        let _ = writeln!(err, "zlom: plugin install: {e}");
        return 1;
    }
    // Losowy katalog tymczasowy tworzony create_new (0700): przewidywalna
    // nazwa z pid + remove_dir_all pozwalała podstawić symlink.
    let mut tmp = None;
    for _ in 0..32 {
        let Ok(suffix) = crate::secure_io::random_hex(8) else {
            break;
        };
        let candidate = root.join(format!(".registry-{name}-{suffix}"));
        match crate::secure_io::ensure_private_dir(&candidate) {
            Ok(true) => {
                tmp = Some(candidate);
                break;
            }
            Ok(false) => continue,
            Err(_) => break,
        }
    }
    let Some(tmp) = tmp else {
        let _ = writeln!(err, "zlom: plugin install: katalog tymczasowy");
        return 1;
    };
    let result = (|| -> Result<Manifest, String> {
        let bundle_path = tmp.join("bundle.rdza");
        let (code, stdout, stderr) = run_swapsrv_capture(
            shell,
            &[
                "get".into(),
                module.clone(),
                version.clone(),
                "--kind".into(),
                "rdza-package".into(),
                "-o".into(),
                bundle_path.to_string_lossy().into_owned(),
            ],
        )?;
        if code != 0 {
            return Err(format!(
                "swapsrv get {module} {version}: status {code}\n{stderr}{stdout}"
            ));
        }
        // swapsrv get weryfikuje SHA-256 artefaktu (X-Sha256).
        let text = crate::secure_io::read_capped_string(&bundle_path, MAX_BUNDLE_BYTES)
            .map_err(|e| format!("install: bundle: {e}"))?;
        let (manifest, files) = parse_bundle(&text, &name)?;
        if manifest.version != version {
            return Err(format!(
                "rejestr: pobrano wersję {}, manifest mówi {} — odrzucam",
                version, manifest.version
            ));
        }
        let staging = tmp.join("stage");
        crate::secure_io::ensure_private_dir(&staging).map_err(|e| format!("install: {e}"))?;
        for (rel, mode, data) in &files {
            let target = staging.join(rel);
            if let Some(parent) = target.parent() {
                // Katalogi pośrednie pod staging, każdy 0700/create_new.
                let rel_parent = parent.strip_prefix(&staging).unwrap_or(Path::new(""));
                let mut current = staging.clone();
                for component in rel_parent.components() {
                    if let Component::Normal(part) = component {
                        current.push(part);
                        crate::secure_io::ensure_private_dir(&current)
                            .map_err(|e| format!("install: {e}"))?;
                    }
                }
            }
            let file_mode = if mode & 0o111 != 0 { 0o700 } else { 0o600 };
            crate::secure_io::write_private_atomic(&target, data, file_mode)
                .map_err(|e| format!("install: {rel}: {e}"))?;
        }
        // Integralność paczki z rejestru weryfikujemy PRZED zerowaniem
        // native_trust (zmiana manifestu unieważniłaby sumy).
        let key = sign_key(shell, &[])?;
        verify_package(&staging, key.as_deref())?;
        let manifest_path = staging.join("plugin.rdza");
        if let Ok(text) = crate::secure_io::read_capped_string(&manifest_path, MAX_MANIFEST_BYTES) {
            crate::secure_io::write_private_atomic(
                &manifest_path,
                force_native_trust_false(&text).as_bytes(),
                0o600,
            )
            .map_err(|e| format!("install: {e}"))?;
        }
        install_plugin_opts(home, &staging, force, None, false, false)
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    match result {
        Ok(manifest) => {
            let _ = writeln!(
                out,
                "zainstalowano plugin {} {} [{}] z rejestru SWAPSRV ({module} {version}) do {}",
                manifest.name,
                manifest.version,
                manifest.kind.name(),
                manifest.dir.display()
            );
            if manifest.kind == PluginKind::Native {
                let _ = writeln!(
                    out,
                    "plugin {}: native z rejestru ma native_trust = false; \
                     włącz świadomie w plugin.rdza, potem plugin run {} --trust-native",
                    manifest.name, manifest.name
                );
            }
            0
        }
        Err(e) => {
            let _ = writeln!(err, "zlom: plugin {e}");
            1
        }
    }
}

fn publish_to_registry(
    shell: &Shell,
    home: &str,
    name: &str,
    version_override: Option<&str>,
    force: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let manifest = match find(home, name) {
        Ok(manifest) => manifest,
        Err(e) => {
            let _ = writeln!(err, "zlom: {e}");
            return 1;
        }
    };
    let bundle = match serialize_bundle(&manifest) {
        Ok(bundle) => bundle,
        Err(e) => {
            let _ = writeln!(err, "zlom: plugin {e}");
            return 1;
        }
    };
    let version = version_override.unwrap_or(&manifest.version).to_string();
    if !valid_version(&version) {
        let _ = writeln!(err, "zlom: plugin publish: zła wersja: {version}");
        return 2;
    }
    let root = plugins_root(home);
    if let Err(e) = crate::secure_io::ensure_private_dir(&root) {
        let _ = writeln!(err, "zlom: plugin publish: {e}");
        return 1;
    }
    let suffix = match crate::secure_io::random_hex(8) {
        Ok(suffix) => suffix,
        Err(e) => {
            let _ = writeln!(err, "zlom: plugin publish: {e}");
            return 1;
        }
    };
    let tmp = root.join(format!(".publish-{}-{suffix}.rdza", manifest.name));
    if let Err(e) = crate::secure_io::write_private_atomic(&tmp, bundle.as_bytes(), 0o600) {
        let _ = writeln!(err, "zlom: plugin publish: {e}");
        return 1;
    }
    let mut args = vec![
        "put".to_string(),
        tmp.to_string_lossy().into_owned(),
        "--name".into(),
        format!("{REGISTRY_PREFIX}{}", manifest.name),
        "--version".into(),
        version.clone(),
        "--kind".into(),
        "rdza-package".into(),
    ];
    if force {
        args.push("--force".into());
    }
    let code = run_swapsrv(shell, &args, err);
    let _ = std::fs::remove_file(&tmp);
    if code == 0 {
        let _ = writeln!(
            out,
            "opublikowano plugin {} {} w rejestrze SWAPSRV jako {}{} (instalacja: plugin install {})",
            manifest.name,
            version,
            REGISTRY_PREFIX,
            manifest.name,
            manifest.name
        );
    }
    code
}

// ---------------------------------------------------------------------------
// Builtin `plugin`
// ---------------------------------------------------------------------------

const USAGE: &str = "użycie: plugin list | search [zapytanie] | info <nazwa> | \
install <katalog> [--force] [--key PLIK] [--require-signature] | \
install <nazwa>[@wersja] [--force] (rejestr SWAPSRV) | \
sign <katalog> [--key PLIK] | verify <katalog|nazwa> [--key PLIK] | \
enable <nazwa> | disable <nazwa> | run <nazwa> [--trust-native] [--] [argumenty...] | \
publish <nazwa> [--version W] [--force] (bundle do rejestru SWAPSRV) | \
publish <nazwa> --native-so [--platform P] | fetch <nazwa> [wersja] [--platform P] (native .so)";

/// Flagi zaufania tylko na początku, przed argumentami pluginu albo
/// przed `--`. Późniejsze `--trust-native` jest zwykłym argumentem
/// pluginu i nie może udzielić zaufania (np. z wklejonej komendy).
fn parse_trust_args(rest: &[String]) -> (bool, bool, Vec<String>) {
    let mut trust_native = false;
    let mut trust_inprocess = false;
    let mut index = 0;
    while index < rest.len() {
        match rest[index].as_str() {
            "--trust-native" => trust_native = true,
            "--trust-native-inprocess" => trust_inprocess = true,
            "--" => {
                index += 1;
                break;
            }
            _ => break,
        }
        index += 1;
    }
    (trust_native, trust_inprocess, rest[index..].to_vec())
}

pub fn cmd_plugin(
    shell: &mut Shell,
    args: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let home = match shell.get_var("HOME") {
        Some(home) => home.to_string(),
        None => {
            let _ = writeln!(err, "zlom: plugin: HOME nieustawione");
            return 1;
        }
    };
    if !crate::plugins::plugins_enabled(shell.get_var("ZLOM_NO_PLUGINS")) {
        let _ = writeln!(err, "zlom: plugin: wyłączone przez ZLOM_NO_PLUGINS=1");
        return 1;
    }
    match args.first().map(|s| s.as_str()) {
        None | Some("list") => {
            let mut any = false;
            for item in discover(&home) {
                any = true;
                match item {
                    Ok(m) => {
                        let _ = writeln!(
                            out,
                            "{} {} [{}] api={} sandbox={} {}{}",
                            m.name,
                            m.version,
                            m.kind.name(),
                            m.api,
                            m.sandbox.name(),
                            if is_enabled(&m) {
                                "enabled"
                            } else {
                                "disabled"
                            },
                            if m.description.is_empty() {
                                String::new()
                            } else {
                                format!(
                                    " — {}",
                                    crate::secure_io::sanitize_one_line(&m.description)
                                )
                            }
                        );
                    }
                    Err(e) => {
                        let _ = writeln!(err, "zlom: plugin: {e}");
                    }
                }
            }
            if !any {
                let _ = writeln!(
                    out,
                    "brak pluginów API {PLUGIN_API_VERSION} w {}",
                    plugins_root(&home).display()
                );
            }
            0
        }
        Some("search") => {
            cmd_plugin_search(shell, &home, args.get(1).map(|s| s.as_str()), out, err)
        }
        Some("info") => {
            let Some(name) = args.get(1) else {
                let _ = writeln!(err, "zlom: {USAGE}");
                return 2;
            };
            match find(&home, name) {
                Ok(m) => {
                    let _ = writeln!(out, "nazwa: {}", m.name);
                    let _ = writeln!(out, "wersja: {}", m.version);
                    let _ = writeln!(out, "api: {} (host {PLUGIN_API_VERSION})", m.api);
                    let _ = writeln!(out, "kind: {}", m.kind.name());
                    let _ = writeln!(
                        out,
                        "entry: {}",
                        crate::secure_io::sanitize_one_line(&m.entry)
                    );
                    let _ = writeln!(out, "katalog: {}", m.dir.display());
                    let _ = writeln!(
                        out,
                        "stan: {}",
                        if is_enabled(&m) {
                            "enabled"
                        } else {
                            "disabled"
                        }
                    );
                    let _ = writeln!(
                        out,
                        "sandbox: {} timeout: {} s",
                        m.sandbox.name(),
                        m.timeout_secs
                    );
                    if !m.commands.is_empty() {
                        let _ = writeln!(out, "komendy: {}", m.commands.join(", "));
                    }
                    let p = &m.permissions;
                    let _ = writeln!(
                        out,
                        "uprawnienia: fs_read={:?} fs_write={:?} network={} network_hosts={:?} exec={} env={:?}",
                        p.fs_read, p.fs_write, p.network, p.network_hosts, p.exec, p.env
                    );
                    let _ = writeln!(
                        out,
                        "limity: cpu={} s ram={} MB wyjście={} KiB",
                        if m.limits.cpu_secs == 0 {
                            m.timeout_secs + 5
                        } else {
                            m.limits.cpu_secs
                        },
                        m.limits.memory_mb,
                        m.limits.max_output_kb
                    );
                    let _ = writeln!(
                        out,
                        "integralność: {}",
                        if m.dir.join(INTEGRITY_FILE).is_file() {
                            "plugin.integrity.rdza obecny"
                        } else {
                            "brak (plugin sign)"
                        }
                    );
                    if m.kind == PluginKind::Native {
                        let _ = writeln!(out, "native_trust: {}", m.native_trust);
                    }
                    if !m.description.is_empty() {
                        let _ = writeln!(
                            out,
                            "opis: {}",
                            crate::secure_io::sanitize_one_line(&m.description)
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
        Some("install") => {
            let force = args.iter().any(|a| a == "--force");
            let from_swapsrv = args.iter().any(|a| a == "--from-swapsrv");
            let Some(source) = args.get(1).filter(|a| !a.starts_with("--")) else {
                let _ = writeln!(err, "zlom: {USAGE}");
                return 2;
            };
            // Goła nazwa (opcjonalnie @wersja), która nie jest istniejącą
            // ścieżką, znaczy rejestr SWAPSRV; ścieżka = instalacja lokalna.
            let looks_like_path = source.contains('/')
                || source.starts_with('~')
                || source.starts_with('.')
                || expand_home(source, &home).exists();
            if from_swapsrv || !looks_like_path {
                return install_from_registry(shell, &home, source, force, out, err);
            }
            let source = expand_home(source, &home);
            let key = match sign_key(shell, args) {
                Ok(key) => key,
                Err(e) => {
                    let _ = writeln!(err, "zlom: plugin {e}");
                    return 2;
                }
            };
            let require_signature = args.iter().any(|a| a == "--require-signature");
            match install_plugin_opts(
                &home,
                &source,
                force,
                key.as_deref(),
                require_signature,
                true,
            ) {
                Ok(m) => {
                    let _ = writeln!(
                        out,
                        "zainstalowano plugin {} {} [{}] do {}",
                        m.name,
                        m.version,
                        m.kind.name(),
                        m.dir.display()
                    );
                    0
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: plugin {e}");
                    1
                }
            }
        }
        Some("sign") | Some("verify") => {
            let sign = args[0] == "sign";
            let Some(target) = args.get(1).filter(|a| !a.starts_with("--")) else {
                let _ = writeln!(err, "zlom: {USAGE}");
                return 2;
            };
            let key = match sign_key(shell, args) {
                Ok(key) => key,
                Err(e) => {
                    let _ = writeln!(err, "zlom: plugin {e}");
                    return 2;
                }
            };
            let path = expand_home(target, &home);
            let dir = if path.is_dir() {
                path
            } else {
                match find(&home, target) {
                    Ok(m) => m.dir,
                    Err(e) => {
                        let _ = writeln!(err, "zlom: {e}");
                        return 1;
                    }
                }
            };
            if sign {
                match sign_package(&dir, key.as_deref()) {
                    Ok(path) => {
                        let _ = writeln!(
                            out,
                            "podpisano {} ({})",
                            dir.display(),
                            if key.is_some() {
                                "SHA-256 + HMAC"
                            } else {
                                "tylko SHA-256, bez klucza"
                            }
                        );
                        let _ = path;
                        0
                    }
                    Err(e) => {
                        let _ = writeln!(err, "zlom: plugin {e}");
                        1
                    }
                }
            } else {
                match verify_package(&dir, key.as_deref()) {
                    Ok(true) => {
                        let _ = writeln!(out, "integralność OK: {}", dir.display());
                        0
                    }
                    Ok(false) => {
                        let _ = writeln!(
                            err,
                            "zlom: plugin verify: brak {INTEGRITY_FILE} w {}",
                            dir.display()
                        );
                        1
                    }
                    Err(e) => {
                        let _ = writeln!(err, "zlom: plugin {e}");
                        1
                    }
                }
            }
        }
        Some("enable") | Some("disable") => {
            let enable = args[0] == "enable";
            let Some(name) = args.get(1) else {
                let _ = writeln!(err, "zlom: {USAGE}");
                return 2;
            };
            match find(&home, name) {
                Ok(m) => {
                    let marker = disabled_marker(&m.dir);
                    let result = if enable {
                        match std::fs::symlink_metadata(&marker) {
                            Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => {
                                std::fs::remove_file(&marker)
                            }
                            Ok(_) => Err(std::io::Error::new(
                                std::io::ErrorKind::InvalidInput,
                                ".disabled nie jest plikiem regularnym",
                            )),
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                            Err(e) => Err(e),
                        }
                    } else {
                        crate::secure_io::write_private_atomic(&marker, b"disabled\n", 0o600)
                    };
                    match result {
                        Ok(()) => {
                            let _ = writeln!(
                                out,
                                "plugin {} {}",
                                m.name,
                                if enable { "enabled" } else { "disabled" }
                            );
                            0
                        }
                        Err(e) => {
                            let _ = writeln!(err, "zlom: plugin {}: {e}", m.name);
                            1
                        }
                    }
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: {e}");
                    1
                }
            }
        }
        Some("run") => {
            let Some(name) = args.get(1) else {
                let _ = writeln!(err, "zlom: {USAGE}");
                return 2;
            };
            let (trust_native, trust_inprocess, plugin_args) = parse_trust_args(&args[2..]);
            match find(&home, name) {
                Ok(m) => run_manifest(
                    shell,
                    &home,
                    &m,
                    &plugin_args,
                    trust_native,
                    trust_inprocess,
                    out,
                    err,
                ),
                Err(e) => {
                    let _ = writeln!(err, "zlom: {e}");
                    1
                }
            }
        }
        Some("publish") => {
            let Some(name) = args.get(1) else {
                let _ = writeln!(err, "zlom: {USAGE}");
                return 2;
            };
            if !args.iter().any(|a| a == "--native-so") {
                // Domyślnie: cały plugin jako bundle rdza-package
                // do rejestru (plugin-<nazwa>), instalowalny przez
                // plugin install <nazwa>.
                let version = args
                    .iter()
                    .position(|a| a == "--version")
                    .and_then(|i| args.get(i + 1))
                    .map(|s| s.as_str());
                let force = args.iter().any(|a| a == "--force");
                return publish_to_registry(shell, &home, name, version, force, out, err);
            }
            // --native-so: samo .so pluginu do SWAPSRV jako artefakt dylib.
            match find(&home, name) {
                Ok(m) => {
                    let entry = match contained_entry(&m) {
                        Ok(entry) => entry,
                        Err(e) => {
                            let _ = writeln!(err, "zlom: {e}");
                            return 1;
                        }
                    };
                    let mut a = vec![
                        "put".into(),
                        entry.to_string_lossy().into_owned(),
                        "--name".into(),
                        m.name.clone(),
                        "--version".into(),
                        m.version.clone(),
                        "--kind".into(),
                        "dylib".into(),
                    ];
                    if let Some(i) = args.iter().position(|x| x == "--platform") {
                        match args.get(i + 1) {
                            Some(p) if valid_platform(p) => {
                                a.push("--platform".into());
                                a.push(p.clone());
                            }
                            _ => {
                                let _ = writeln!(err, "zlom: plugin publish: zła platforma");
                                return 2;
                            }
                        }
                    }
                    run_swapsrv(shell, &a, err)
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: {e}");
                    1
                }
            }
        }
        Some("fetch") => {
            // Pobierz native .so ze SWAPSRV; zaufanie nadal jawne
            // (native_trust + --trust-native przy run), fetch nie ufa.
            let Some(name) = args.get(1) else {
                let _ = writeln!(err, "zlom: {USAGE}");
                return 2;
            };
            if !valid_plugin_name(name) {
                let _ = writeln!(err, "zlom: plugin fetch: zła nazwa pluginu: {name}");
                return 2;
            }
            let version = args
                .get(2)
                .filter(|v| !v.starts_with("--"))
                .cloned()
                .unwrap_or_else(|| "0.1.0".into());
            if !valid_version(&version) {
                let _ = writeln!(err, "zlom: plugin fetch: zła wersja: {version}");
                return 2;
            }
            let platform = match args.iter().position(|x| x == "--platform") {
                Some(i) => match args.get(i + 1) {
                    Some(p) if valid_platform(p) => Some(p.clone()),
                    _ => {
                        let _ = writeln!(err, "zlom: plugin fetch: zła platforma");
                        return 2;
                    }
                },
                None => None,
            };
            if let Err(e) = crate::secure_io::ensure_private_dir(&Path::new(&home).join(".zlom")) {
                let _ = writeln!(err, "zlom: plugin fetch: {e}");
                return 1;
            }
            let root = plugins_root(&home);
            if let Err(e) = crate::secure_io::ensure_private_dir(&root) {
                let _ = writeln!(err, "zlom: plugin fetch: {e}");
                return 1;
            }
            let dir = root.join(name);
            if let Err(e) = crate::secure_io::ensure_private_dir(&dir) {
                let _ = writeln!(err, "zlom: plugin fetch: {e}");
                return 1;
            }
            let so = dir.join(format!("lib{}.so", name.replace('-', "_")));
            let mut a = vec![
                "get".into(),
                name.clone(),
                version.clone(),
                "--kind".into(),
                "dylib".into(),
                "-o".into(),
                so.to_string_lossy().into_owned(),
            ];
            if let Some(p) = platform {
                a.push("--platform".into());
                a.push(p);
            }
            let code = run_swapsrv(shell, &a, err);
            if code == 0 && !dir.join("plugin.rdza").exists() {
                // name/version przeszły walidację, entry jest generowane.
                let manifest = format!("plugin {{\n    name = \"{name}\"\n    version = \"{version}\"\n    api = \"2.0\"\n    kind = \"native\"\n    entry = \"{}\"\n    native_trust = false\n}}\n",
                    so.file_name().unwrap_or_default().to_string_lossy());
                let _ = crate::secure_io::write_private_atomic(
                    &dir.join("plugin.rdza"),
                    manifest.as_bytes(),
                    0o600,
                );
                let _ = writeln!(out, "plugin {name}: pobrano .so; ustaw native_trust = true świadomie, potem plugin run {name} --trust-native");
            }
            code
        }
        Some(other) => {
            let _ = writeln!(err, "zlom: plugin: nieznana akcja {other}\n{USAGE}");
            2
        }
    }
}

/// Uruchamia plugin z manifestu (plugin run i komendy zadeklarowane).
#[allow(clippy::too_many_arguments)]
pub fn run_manifest(
    shell: &Shell,
    home: &str,
    manifest: &Manifest,
    args: &[String],
    trust_native: bool,
    trust_inprocess: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    if !crate::plugins::plugins_enabled(shell.get_var("ZLOM_NO_PLUGINS")) {
        let _ = writeln!(err, "zlom: plugin: wyłączone przez ZLOM_NO_PLUGINS=1");
        return 1;
    }
    if !is_enabled(manifest) {
        let _ = writeln!(
            err,
            "zlom: plugin {} jest disabled (plugin enable {})",
            manifest.name, manifest.name
        );
        return 1;
    }
    if manifest.kind == PluginKind::Native {
        return run_native_plugin(
            shell,
            home,
            manifest,
            args,
            trust_native,
            trust_inprocess,
            out,
            err,
        );
    }
    let ctx = RunContext::new(shell, home.to_string(), manifest);
    run_process_plugin(&ctx, args, out, err)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_home(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("zlom-plugin-api-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".zlom/plugins")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for d in [&dir, &dir.join(".zlom"), &dir.join(".zlom/plugins")] {
                std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700)).unwrap();
            }
        }
        dir
    }

    fn write600(path: &Path, content: &str) {
        std::fs::write(path, content).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
    }

    const MANIFEST: &str = r#"plugin {
    name = "witaj"
    version = "0.1.0"
    api = "2.0"
    kind = "python"
    entry = "witaj.py"
    description = "test"
    commands = ["witaj"]
    sandbox = "limits"
    timeout = 10
    permissions {
        fs_read = ["~/docs"]
        network = false
        exec = false
        env = ["MOJ_TOKEN"]
    }
}
"#;

    #[test]
    fn json_roundtrip() {
        let value = parse_json(r#"{"a":[1,"x\ny",true,null],"b":{"c":2.5}}"#).unwrap();
        assert_eq!(value.get("b").unwrap().get("c").unwrap().as_i64(), Some(2));
        let text = value.to_string_compact();
        assert_eq!(parse_json(&text).unwrap(), value);
        assert!(parse_json("{zle").is_err());
        assert!(parse_json("[1,]").is_err());
    }

    #[test]
    fn manifest_and_api_compat() {
        let m = parse_manifest(MANIFEST, Path::new("/tmp/x")).unwrap();
        assert_eq!(m.name, "witaj");
        assert_eq!(m.kind, PluginKind::Python);
        assert_eq!(m.permissions.env, vec!["MOJ_TOKEN"]);
        assert!(api_compatible("2.0"));
        assert!(api_compatible("2.7"));
        assert!(!api_compatible("1.0"));
        assert!(!api_compatible("3.0"));
        assert!(!api_compatible("2.x"));
        let old = MANIFEST.replace("2.0", "1.0");
        assert!(parse_manifest(&old, Path::new("/tmp/x")).is_err());
        let traversal = MANIFEST.replace("witaj.py", "../witaj.py");
        assert!(parse_manifest(&traversal, Path::new("/tmp/x")).is_err());
        let native = MANIFEST.replace("python", "native");
        assert!(parse_manifest(&native, Path::new("/tmp/x")).is_ok());
    }

    #[test]
    fn path_permission_prefix() {
        let home = temp_home("paths");
        std::fs::create_dir_all(home.join("docs")).unwrap();
        write600(&home.join("docs/a.txt"), "x");
        let home_s = home.to_string_lossy().to_string();
        let prefixes = vec!["~/docs".to_string()];
        assert!(path_allowed("~/docs/a.txt", &prefixes, &home_s));
        assert!(path_allowed("~/docs/nowy.txt", &prefixes, &home_s));
        assert!(!path_allowed("~/docs/../sekret.txt", &prefixes, &home_s));
        assert!(!path_allowed("/etc/passwd", &prefixes, &home_s));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn install_run_python_plugin() {
        if Command::new("python3").arg("--version").output().is_err() {
            return;
        }
        let home = temp_home("py");
        let home_s = home.to_string_lossy().to_string();
        std::fs::create_dir_all(home.join("docs")).unwrap();
        write600(&home.join("docs/a.txt"), "z pliku");
        let source = home.join("src-witaj");
        std::fs::create_dir_all(&source).unwrap();
        write600(&source.join("plugin.rdza"), MANIFEST);
        write600(
            &source.join("witaj.py"),
            "import zlom_plugin\n\n@zlom_plugin.command\ndef run(args, host):\n    token = host.env('MOJ_TOKEN')\n    tresc = host.fs_read('~/docs/a.txt')\n    try:\n        host.env('SEKRET')\n        odmowa = 'BRAK'\n    except PermissionError:\n        odmowa = 'odmowa'\n    return (0, f\"witaj {' '.join(args)} token={token} plik={tresc} {odmowa}\")\n\nzlom_plugin.main()\n",
        );
        let manifest = install_plugin(&home_s, &source, false).unwrap();
        assert!(install_plugin(&home_s, &source, false).is_err());
        let mut shell = Shell::new(false);
        shell.set_var("HOME", &home_s, true);
        shell.set_var("MOJ_TOKEN", "abc", true);
        shell.set_var("SEKRET", "nie-wolno", true);
        let mut out: Vec<u8> = Vec::new();
        let mut err: Vec<u8> = Vec::new();
        let code = run_manifest(
            &shell,
            &home_s,
            &manifest,
            &["Armani".to_string()],
            false,
            false,
            &mut out,
            &mut err,
        );
        assert_eq!(code, 0, "stderr: {}", String::from_utf8_lossy(&err));
        assert_eq!(
            String::from_utf8_lossy(&out).trim(),
            "witaj Armani token=abc plik=z pliku odmowa"
        );
        // Disable blokuje uruchomienie.
        write600(&disabled_marker(&manifest.dir), "disabled\n");
        let code = run_manifest(
            &shell,
            &home_s,
            &manifest,
            &[],
            false,
            false,
            &mut out,
            &mut err,
        );
        assert_eq!(code, 1);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn native_requires_trust() {
        let content = MANIFEST
            .replace("python", "native")
            .replace("limits", "off")
            .replace("witaj.py", "libwitaj.so");
        let manifest = parse_manifest(&content, Path::new("/tmp/x")).unwrap();
        let _shell = Shell::new(false);
        let mut out: Vec<u8> = Vec::new();
        let mut err: Vec<u8> = Vec::new();
        let code = run_native_plugin(
            &Shell::new(false),
            "/tmp",
            &manifest,
            &[],
            true,
            false,
            &mut out,
            &mut err,
        );
        assert_eq!(code, 126);
        assert!(String::from_utf8_lossy(&err).contains("native_trust"));
    }

    #[test]
    fn timeout_kills_plugin() {
        if Command::new("python3").arg("--version").output().is_err() {
            return;
        }
        let home = temp_home("timeout");
        let home_s = home.to_string_lossy().to_string();
        let dir = home.join(".zlom/plugins/spij");
        std::fs::create_dir_all(&dir).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        write600(
            &dir.join("plugin.rdza"),
            &MANIFEST
                .replace("witaj", "spij")
                .replace("timeout = 10", "timeout = 1"),
        );
        write600(&dir.join("spij.py"), "import time\ntime.sleep(30)\n");
        let manifest = load_manifest(&dir).unwrap();
        let shell = Shell::new(false);
        let mut out: Vec<u8> = Vec::new();
        let mut err: Vec<u8> = Vec::new();
        let start = Instant::now();
        let code = run_manifest(
            &shell,
            &home_s,
            &manifest,
            &[],
            false,
            false,
            &mut out,
            &mut err,
        );
        assert_eq!(code, 124);
        assert!(start.elapsed() < Duration::from_secs(10));
        let _ = std::fs::remove_dir_all(&home);
    }
    #[test]
    fn fs_symlink_and_bypass_regression() {
        let home = temp_home("symlink");
        let home_s = home.to_string_lossy().to_string();
        std::fs::create_dir_all(home.join("docs")).unwrap();
        write600(&home.join("sekret.txt"), "sekret");
        write600(&home.join("docs/a.txt"), "jawne");
        #[cfg(unix)]
        std::os::unix::fs::symlink(home.join("sekret.txt"), home.join("docs/link.txt")).unwrap();
        let prefixes = vec!["~/docs".to_string()];
        // Symlink wewnątrz prefiksu wskazujący poza: kanonizacja odrzuca.
        assert!(resolve_allowed_path("~/docs/link.txt", &prefixes, &home_s).is_none());
        assert!(
            resolve_allowed_path("~/docs/%2e%2e/sekret.txt", &prefixes, &home_s).is_none()
                || resolve_allowed_path("~/docs/%2e%2e/sekret.txt", &prefixes, &home_s)
                    .is_some_and(|p| p.starts_with(home.join("docs")))
        );
        assert!(resolve_allowed_path("~/docs/../sekret.txt", &prefixes, &home_s).is_none());
        assert!(resolve_allowed_path("/etc/passwd", &prefixes, &home_s).is_none());
        // Zapis przez symlink nie nadpisuje celu poza prefiksem:
        // resolve odrzuca, więc host_fs_write w ogóle nie startuje.
        assert!(resolve_allowed_path("~/docs/link.txt", &prefixes, &home_s).is_none());
        // Zbyt szerokie prefiksy odrzucane w manifeście.
        for broad in ["/", "~", "~/"] {
            let bad = MANIFEST.replace("~/docs", broad);
            assert!(
                parse_manifest(&bad, Path::new("/tmp/x")).is_err(),
                "{broad}"
            );
        }
        let relative = MANIFEST.replace("~/docs", "docs");
        assert!(parse_manifest(&relative, Path::new("/tmp/x")).is_err());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn fs_read_write_limits_and_atomic() {
        let home = temp_home("fslimits");
        let home_s = home.to_string_lossy().to_string();
        std::fs::create_dir_all(home.join("docs")).unwrap();
        let prefixes = vec!["~/docs".to_string()];
        let target = resolve_allowed_path("~/docs/nowy.txt", &prefixes, &home_s).unwrap();
        host_fs_write(&target, "tresc").unwrap();
        assert_eq!(host_fs_read(&target).unwrap(), "tresc");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        // Za duża treść i za duży plik.
        let big = "x".repeat(MAX_FS_BYTES + 1);
        assert!(host_fs_write(&target, &big).is_err());
        std::fs::write(home.join("docs/duzy.txt"), &big).unwrap();
        let big_target = resolve_allowed_path("~/docs/duzy.txt", &prefixes, &home_s).unwrap();
        assert!(host_fs_read(&big_target).is_err());
        // Katalog jako cel odrzucany.
        assert!(host_fs_write(&home.join("docs"), "x").is_err());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn exec_allowlist_and_validation() {
        let allow = vec!["echo".to_string()];
        assert!(validate_exec_argv(&["echo".into(), "x".into()], &allow).is_ok());
        assert!(validate_exec_argv(&["sh".into(), "-c".into(), "id".into()], &allow).is_err());
        assert!(validate_exec_argv(&[], &allow).is_err());
        let many: Vec<String> = (0..MAX_EXEC_ARGV + 1).map(|_| "x".to_string()).collect();
        assert!(validate_exec_argv(&many, &[]).is_err());
        assert!(
            validate_exec_argv(&["echo".into(), "x".repeat(MAX_EXEC_ARG_BYTES + 1)], &[]).is_err()
        );
        // Ścieżka względna ze slashem odrzucana przy rozwiązywaniu.
        assert!(resolve_exec_program("./echo").is_err());
        assert!(resolve_exec_program("../bin/echo").is_err());
    }

    #[test]
    fn exec_large_output_no_deadlock() {
        // 2 MB na stdout i stderr: drenowanie równoległe, przycięcie.
        let argv = vec![
            "sh".to_string(),
            "-c".to_string(),
            "head -c 2000000 /dev/zero | tr '\\0' a; head -c 2000000 /dev/zero | tr '\\0' b >&2"
                .to_string(),
        ];
        let start = Instant::now();
        let (status, output) =
            run_host_exec(&argv, Duration::from_secs(20), "/tmp", Path::new("/tmp")).unwrap();
        assert_eq!(status, 0);
        assert!(output.len() <= 2 * MAX_EXEC_OUTPUT_BYTES + 200);
        assert!(output.contains("przycięte"));
        assert!(start.elapsed() < Duration::from_secs(15));
    }

    #[test]
    fn exec_timeout_kills_group() {
        let argv = vec!["sh".to_string(), "-c".to_string(), "sleep 30".to_string()];
        let start = Instant::now();
        let result = run_host_exec(&argv, Duration::from_millis(300), "/tmp", Path::new("/tmp"));
        assert!(result.is_err());
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn exec_env_is_clean() {
        std::env::set_var("ZLOM_TEST_SECRET", "nie-wolno");
        let argv = vec![
            "sh".to_string(),
            "-c".to_string(),
            "echo \"secret=${ZLOM_TEST_SECRET:-brak} home=$HOME\"".to_string(),
        ];
        let (status, output) =
            run_host_exec(&argv, Duration::from_secs(10), "/tmp", Path::new("/tmp")).unwrap();
        assert_eq!(status, 0);
        assert!(output.contains("secret=brak"), "{output}");
        std::env::remove_var("ZLOM_TEST_SECRET");
    }
    #[test]
    fn registry_base64_and_version_cmp() {
        for data in [&b""[..], b"a", b"ab", b"abc", b"plugin\x00\xff\xfe"] {
            assert_eq!(base64_decode(&base64_encode(data)).unwrap(), data);
        }
        assert!(base64_decode("nie!base64").is_err());
        use std::cmp::Ordering::*;
        assert_eq!(cmp_version("1.10.0", "1.9.9"), Greater);
        assert_eq!(cmp_version("1.0", "1.0.0"), Equal);
        assert_eq!(cmp_version("0.2", "1.0"), Less);
    }

    #[test]
    fn registry_parse_search_filter() {
        let list = r#"{"server":"swapsrv","modules":[
          {"name":"plugin-witaj","versions":[
            {"version":"0.1.0","file":"witaj.rdza","size":10,"sha256":"aa","description":"powitanie","kind":"rdza-package"},
            {"version":"0.2.0","file":"witaj.rdza","size":12,"sha256":"bb","description":"powitanie","kind":"rdza-package"}]},
          {"name":"plugin-logi","versions":[
            {"version":"1.0.0","file":"logi.rdza","size":5,"sha256":"cc","description":"czyta logi","kind":"rdza-package"}]},
          {"name":"inny-modul","versions":[
            {"version":"9.9.9","file":"x","size":1,"sha256":"dd","description":"","kind":"source"}]}
        ]}"#;
        let all = parse_registry(list, None).unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].name, "logi");
        let filtered = parse_registry(list, Some("WITAJ")).unwrap();
        assert_eq!(filtered.len(), 2);
        assert!(parse_registry("{zle", None).is_err());
    }

    #[test]
    fn registry_bundle_roundtrip_and_guards() {
        let home = temp_home("registry");
        let home_s = home.to_string_lossy().to_string();
        let source = home.join("src-witaj");
        std::fs::create_dir_all(&source).unwrap();
        write600(&source.join("plugin.rdza"), MANIFEST);
        write600(&source.join("witaj.py"), "print('witaj')\n");
        let installed = install_plugin(&home_s, &source, false).unwrap();
        let bundle = serialize_bundle(&installed).unwrap();
        assert!(bundle.contains("plugin_bundle"));
        let (manifest, files) = parse_bundle(&bundle, "witaj").unwrap();
        assert_eq!(manifest.name, "witaj");
        assert_eq!(files.len(), 2);
        // Zła oczekiwana nazwa i traversal w bundle są odrzucane.
        assert!(parse_bundle(&bundle, "inny").is_err());
        let evil = bundle.replace("witaj.py", "../witaj.py");
        assert!(parse_bundle(&evil, "witaj").is_err());
        // Rejestr nie udziela zaufania native.
        let trusted = "plugin {\n    native_trust = true\n}\n";
        assert!(force_native_trust_false(trusted).contains("native_trust = false"));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn limits_and_network_hosts_manifest() {
        let content = MANIFEST
            .replace("network = false", "network = true\n        network_hosts = [\"example.com\", \"*.example.org\"]")
            .replace("timeout = 10", "timeout = 10\n    limits {\n        cpu_secs = 3\n        memory_mb = 128\n        max_output_kb = 4\n    }");
        let m = parse_manifest(&content, Path::new("/tmp/x")).unwrap();
        assert_eq!(m.limits.cpu_secs, 3);
        assert_eq!(m.limits.memory_mb, 128);
        assert_eq!(m.limits.max_output_kb, 4);
        assert!(network_host_allowed(&m.permissions, "example.com"));
        assert!(network_host_allowed(&m.permissions, "api.example.org"));
        assert!(!network_host_allowed(&m.permissions, "example.org"));
        assert!(!network_host_allowed(
            &m.permissions,
            "zly.example.com.evil.pl"
        ));
        // network_hosts bez network=true i złe limity są odrzucane.
        let bad = MANIFEST.replace(
            "network = false",
            "network = false\n        network_hosts = [\"example.com\"]",
        );
        assert!(parse_manifest(&bad, Path::new("/tmp/x")).is_err());
        let bad_limit = content.replace("memory_mb = 128", "memory_mb = 1");
        assert!(parse_manifest(&bad_limit, Path::new("/tmp/x")).is_err());
        assert!(!valid_network_host("https://example.com"));
        assert!(!valid_network_host("example.com:443"));
    }

    #[test]
    fn sign_verify_tamper_and_install_guard() {
        let home = temp_home("sign");
        let home_s = home.to_string_lossy().to_string();
        let source = home.join("src-witaj");
        std::fs::create_dir_all(&source).unwrap();
        write600(&source.join("plugin.rdza"), MANIFEST);
        write600(&source.join("witaj.py"), "print('witaj')\n");
        // Bez podpisu: verify=false, require-signature odrzuca.
        assert!(!verify_package(&source, None).unwrap());
        assert!(install_plugin_opts(&home_s, &source, false, None, true, true).is_err());
        sign_package(&source, Some(b"sekretny-klucz")).unwrap();
        assert!(verify_package(&source, Some(b"sekretny-klucz")).unwrap());
        // Podpis bez klucza i ze złym kluczem: błąd.
        assert!(verify_package(&source, None).is_err());
        assert!(verify_package(&source, Some(b"inny")).is_err());
        // Podmiana pliku po podpisaniu: błąd i instalacja odrzucona.
        write600(&source.join("witaj.py"), "print('zlo')\n");
        assert!(verify_package(&source, Some(b"sekretny-klucz")).is_err());
        assert!(
            install_plugin_opts(&home_s, &source, false, Some(b"sekretny-klucz"), true, true)
                .is_err()
        );
        // Dodatkowy plik też łamie integralność.
        write600(&source.join("witaj.py"), "print('witaj')\n");
        write600(&source.join("extra.py"), "x=1\n");
        assert!(verify_package(&source, Some(b"sekretny-klucz")).is_err());
        std::fs::remove_file(source.join("extra.py")).unwrap();
        // Symlink w paczce: sign i verify odrzucają.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc/passwd", source.join("link")).unwrap();
            assert!(sign_package(&source, None).is_err());
            assert!(verify_package(&source, Some(b"sekretny-klucz")).is_err());
            std::fs::remove_file(source.join("link")).unwrap();
        }
        let installed =
            install_plugin_opts(&home_s, &source, false, Some(b"sekretny-klucz"), true, true)
                .unwrap();
        assert!(installed.dir.join(INTEGRITY_FILE).is_file());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn large_output_capped_and_net_check() {
        if Command::new("python3").arg("--version").output().is_err() {
            return;
        }
        let home = temp_home("output");
        let home_s = home.to_string_lossy().to_string();
        let dir = home.join(".zlom/plugins/glosny");
        std::fs::create_dir_all(&dir).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let manifest_text = MANIFEST
            .replace("witaj", "glosny")
            .replace(
                "network = false",
                "network = true\n        network_hosts = [\"example.com\"]",
            )
            .replace(
                "timeout = 10",
                "timeout = 10\n    limits {\n        max_output_kb = 1\n    }",
            );
        write600(&dir.join("plugin.rdza"), &manifest_text);
        write600(
            &dir.join("glosny.py"),
            "import zlom_plugin\n\n@zlom_plugin.command\ndef run(args, host):\n    ok = host.net_check('example.com')\n    nie = host.net_check('evil.pl')\n    return (0, f'net={ok}/{nie} ' + 'x' * 5000)\n\nzlom_plugin.main()\n",
        );
        let manifest = load_manifest(&dir).unwrap();
        let shell = Shell::new(false);
        let mut out: Vec<u8> = Vec::new();
        let mut err: Vec<u8> = Vec::new();
        let code = run_manifest(
            &shell,
            &home_s,
            &manifest,
            &[],
            false,
            false,
            &mut out,
            &mut err,
        );
        assert_eq!(code, 0, "stderr: {}", String::from_utf8_lossy(&err));
        assert!(out.len() <= 1024 + 1, "wyjście {} B", out.len());
        assert!(String::from_utf8_lossy(&out).starts_with("net=True/False"));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn manifest_env_commands_version_hardening() {
        for bad_env in ["LD_PRELOAD", "PATH", "HOME", "PYTHONPATH", "ZLOM_UNSAFE"] {
            let content = MANIFEST.replace("MOJ_TOKEN", bad_env);
            assert!(
                parse_manifest(&content, Path::new("/tmp/x")).is_err(),
                "env {bad_env} musi być odrzucone"
            );
        }
        let bad_command = MANIFEST.replace("commands = [\"witaj\"]", "commands = [\"../witaj\"]");
        assert!(parse_manifest(&bad_command, Path::new("/tmp/x")).is_err());
        let bad_version = MANIFEST.replace("version = \"0.1.0\"", "version = \"--force\"");
        assert!(parse_manifest(&bad_version, Path::new("/tmp/x")).is_err());
        assert!(valid_version("1.2.3-alpha.1"));
        assert!(!valid_version("-1.2"));
        assert!(valid_platform("linux-x86_64"));
        assert!(!valid_platform("--force"));
    }

    #[test]
    fn exec_allowlist_bare_name_does_not_match_path() {
        let allow = vec!["git".to_string()];
        assert!(validate_exec_argv(&["git".into(), "status".into()], &allow).is_ok());
        assert!(validate_exec_argv(&["/tmp/evil/git".into()], &allow).is_err());
        let allow_abs = vec!["/usr/bin/git".to_string()];
        assert!(validate_exec_argv(&["/usr/bin/git".into()], &allow_abs).is_ok());
        assert!(validate_exec_argv(&["git".into()], &allow_abs).is_err());
    }

    #[test]
    fn trust_flags_only_before_plugin_args() {
        let (native, inprocess, args) = parse_trust_args(&[
            "--trust-native".into(),
            "plik".into(),
            "--trust-native-inprocess".into(),
        ]);
        assert!(native);
        assert!(!inprocess);
        assert_eq!(args, vec!["plik", "--trust-native-inprocess"]);
        let (native, _, args) = parse_trust_args(&["--".into(), "--trust-native".into()]);
        assert!(!native);
        assert_eq!(args, vec!["--trust-native"]);
    }

    #[test]
    fn native_output_truncation_is_char_boundary_safe() {
        assert_eq!(truncate_utf8("aąbc", 2), "a");
        assert_eq!(truncate_utf8("aąbc", 3), "aą");
    }

    #[test]
    fn fs_prefix_canonical_broad_and_sensitive_rejected() {
        let home = temp_home("prefix");
        let home_s = home.to_string_lossy().to_string();
        std::fs::create_dir_all(home.join(".zlom")).unwrap();
        std::fs::create_dir_all(home.join("docs")).unwrap();
        for prefix in ["~/.", "~/./", "~/.zlom", "~/.zlom/plugins"] {
            assert!(
                resolve_allowed_path("~/docs/a.txt", &[prefix.to_string()], &home_s).is_none(),
                "prefiks {prefix} musi być odrzucony"
            );
        }
        assert!(resolve_allowed_path("~/docs/a.txt", &["~/docs".into()], &home_s).is_some());
        let _ = std::fs::remove_dir_all(&home);
    }
}

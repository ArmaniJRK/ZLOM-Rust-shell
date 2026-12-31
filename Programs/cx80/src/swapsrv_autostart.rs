//! Autostart lokalnego SWAPSRV i klient indexu programów/modułów.
//!
//! Kanoniczna kopia: `Programs/common/swapsrv_autostart.rs`; każdy
//! program ekosystemu trzyma identyczną kopię w `src/` (jak
//! `platform.rs`), bo crate'y budują się niezależnie, także
//! w Termuxie bez workspace. Zmiana zaczyna się tutaj i kopiuje
//! do programów.
//!
//! Zasada (decyzja Armaniego): serwer SWAPSRV uruchamia się sam
//! przy starcie któregokolwiek programu ekosystemu i wystawia
//! index programów/modułów do współdzielenia. Hook jest trywialny:
//! krótki health-check 127.0.0.1:7421, przy braku serwera daemon
//! w tle pod lockiem (wyścig kilku programów = jeden serwer),
//! porażka autostartu to tylko ostrzeżenie — program działa dalej.
//! Wyłączenie: `SWAPSRV_AUTOSTART=0` albo `autostart = false`
//! w `~/.swapsrv/config.rdza` (komendy `swapsrv autostart off`).
//! SWAPSRV sam siebie nie autostartuje. Bind domyślnie tylko
//! localhost; szerszy bind wyłącznie z jawnej konfiguracji.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const DEFAULT_BIND: &str = "127.0.0.1:7421";

/// Katalog danych SWAPSRV (`~/.swapsrv`, override SWAPSRV_HOME).
pub fn swapsrv_home() -> PathBuf {
    if let Ok(dir) = std::env::var("SWAPSRV_HOME") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".swapsrv")
}

pub fn config_path() -> PathBuf {
    swapsrv_home().join("config.rdza")
}

/// Czy bind jest wyłącznie localhost (127.0.0.0/8, ::1, localhost).
pub fn bind_is_localhost(bind: &str) -> bool {
    let host = bind
        .rsplit_once(':')
        .map(|(h, _)| h.trim_matches(['[', ']']))
        .unwrap_or(bind);
    host == "localhost"
        || host == "::1"
        || host
            .parse::<std::net::Ipv4Addr>()
            .map(|ip| ip.is_loopback())
            .unwrap_or(false)
}

/// Wartość klucza tekstowego z configu SWAPSRV (pierwsze
/// wystąpienie `klucz = "wartosc"`); tokenów nigdy nie czytamy.
fn config_value(text: &str, key: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix(key) {
            let rest = rest.trim_start();
            if let Some(rest) = rest.strip_prefix('=') {
                let value = rest.trim().trim_matches('"').trim();
                if !value.is_empty() {
                    return Some(value.to_string());
                }
            }
        }
    }
    None
}

fn config_text() -> String {
    std::fs::read_to_string(config_path()).unwrap_or_default()
}

/// Bind serwera: SWAPSRV_URL (localhost), config, domyślnie
/// 127.0.0.1:7421. Zdalny SWAPSRV_URL = jawna konfiguracja
/// użytkownika, autostart lokalny wtedy nie działa.
pub fn configured_bind() -> String {
    if let Ok(url) = std::env::var("SWAPSRV_URL") {
        let addr = url
            .strip_prefix("http://")
            .unwrap_or(&url)
            .trim_end_matches('/');
        if !addr.is_empty() && !addr.contains(['@', '/', '?', '#']) {
            return addr.to_string();
        }
    }
    config_value(&config_text(), "bind").unwrap_or_else(|| DEFAULT_BIND.to_string())
}

/// Czy autostart włączony: env SWAPSRV_AUTOSTART wygrywa z configiem.
pub fn autostart_enabled() -> bool {
    autostart_enabled_from(
        std::env::var("SWAPSRV_AUTOSTART").ok().as_deref(),
        &config_text(),
    )
}

pub fn autostart_enabled_from(env_value: Option<&str>, config: &str) -> bool {
    if let Some(v) = env_value {
        match v.trim().to_ascii_lowercase().as_str() {
            "0" | "off" | "no" | "false" => return false,
            "1" | "on" | "yes" | "true" => return true,
            _ => {}
        }
    }
    !matches!(
        config_value(config, "autostart").as_deref(),
        Some("false") | Some("off") | Some("0")
    )
}

/// Ustawia `autostart = true|false` w configu, w bloku server
/// (bez duplikatu bloku — parser SWAPSRV odrzuca duplikaty).
pub fn set_autostart_config(enabled: bool) -> Result<PathBuf, String> {
    let path = config_path();
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let updated = edit_autostart_config(&text, enabled);
    ensure_private_dir(&swapsrv_home())?;
    write_private(&path, &updated)?;
    Ok(path)
}

pub fn edit_autostart_config(text: &str, enabled: bool) -> String {
    let value = if enabled { "true" } else { "false" };
    let mut lines: Vec<String> = text.lines().map(|l| l.to_string()).collect();
    // Istniejący klucz autostart: podmień w miejscu.
    for line in lines.iter_mut() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("autostart")
            && trimmed["autostart".len()..].trim_start().starts_with('=')
        {
            *line = format!("    autostart = {value}");
            return finish_config(lines);
        }
    }
    // Blok server { ... }: dopisz klucz przed zamykającą klamrą.
    if let Some(start) = lines
        .iter()
        .position(|l| l.trim_start().starts_with("server"))
    {
        if let Some(end) = lines[start..]
            .iter()
            .position(|l| l.trim() == "}")
            .map(|p| start + p)
        {
            lines.insert(end, format!("    autostart = {value}"));
            return finish_config(lines);
        }
    }
    lines.push("server {".into());
    lines.push(format!("    autostart = {value}"));
    lines.push("}".into());
    finish_config(lines)
}

fn finish_config(lines: Vec<String>) -> String {
    let mut text = lines.join("\n");
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text
}

pub fn ensure_private_dir(dir: &Path) -> Result<(), String> {
    if let Ok(meta) = std::fs::symlink_metadata(dir) {
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(format!("{}: nie jest katalogiem", dir.display()));
        }
        return Ok(());
    }
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))
}

fn write_private(path: &Path, text: &str) -> Result<(), String> {
    if path
        .symlink_metadata()
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err(format!("{}: symlink — odmawiam", path.display()));
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    file.write_all(text.as_bytes())
        .map_err(|e| format!("{}: {e}", path.display()))
}

// ---------------------------------------------------------- klient HTTP

fn http_get(bind: &str, path: &str, timeout: Duration) -> Option<(u16, String)> {
    let addrs: Vec<std::net::SocketAddr> = bind.to_socket_addrs().ok()?.collect();
    let mut stream = None;
    for addr in &addrs {
        if let Ok(s) = TcpStream::connect_timeout(addr, timeout) {
            stream = Some(s);
            break;
        }
    }
    let mut stream = stream?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(timeout));
    let head = format!("GET {path} HTTP/1.1\r\nHost: {bind}\r\nConnection: close\r\n\r\n");
    stream.write_all(head.as_bytes()).ok()?;
    let mut raw = Vec::new();
    stream
        .take(4 * 1024 * 1024 + 65536)
        .read_to_end(&mut raw)
        .ok()?;
    let text = String::from_utf8_lossy(&raw).into_owned();
    let status: u16 = text
        .lines()
        .next()?
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()?;
    let body = text
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.to_string())
        .unwrap_or_default();
    Some((status, body))
}

/// Zdrowie serwera z GET /health (starszy serwer: GET /).
#[derive(Debug, Clone, PartialEq)]
pub struct Health {
    pub bind: String,
    pub version: String,
    pub index_programs: Option<usize>,
}

pub fn health() -> Option<Health> {
    health_at(&configured_bind())
}

pub fn health_at(bind: &str) -> Option<Health> {
    if let Some((200, body)) = http_get(bind, "/health", Duration::from_millis(250)) {
        if body.contains("\"swapsrv\"") {
            return Some(Health {
                bind: json_string(&body, "bind").unwrap_or_else(|| bind.to_string()),
                version: json_string(&body, "version").unwrap_or_default(),
                index_programs: json_number(&body, "index_programs"),
            });
        }
    }
    // Starszy SWAPSRV bez /health: lista modułów też dowodzi życia,
    // ale tylko gdy treść mówi wprost, że to swapsrv.
    if let Some((200, body)) = http_get(bind, "/", Duration::from_millis(250)) {
        if body.contains("\"server\":\"swapsrv\"") {
            return Some(Health {
                bind: bind.to_string(),
                version: String::new(),
                index_programs: None,
            });
        }
    }
    None
}

fn json_string(text: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\":\"");
    let start = text.find(&needle)? + needle.len();
    let end = text[start..].find('"')? + start;
    Some(text[start..end].to_string())
}

fn json_number(text: &str, key: &str) -> Option<usize> {
    let needle = format!("\"{key}\":");
    let start = text.find(&needle)? + needle.len();
    let digits: String = text[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

/// Index programów/modułów z GET /index (JSON). None, gdy serwer
/// nie działa — wołający używa listy wbudowanej (fallback).
pub fn fetch_index() -> Option<String> {
    let bind = configured_bind();
    match http_get(&bind, "/index", Duration::from_millis(400)) {
        Some((200, body)) if body.contains("\"swapsrv-index\"") => Some(body),
        _ => None,
    }
}

/// Nazwy programów ekosystemu z indexu (sekcja programs).
pub fn fetch_index_program_names() -> Option<Vec<String>> {
    fetch_index().map(|json| parse_index_program_names(&json))
}

pub fn parse_index_program_names(json: &str) -> Vec<String> {
    let Some(start) = json.find("\"programs\":[") else {
        return Vec::new();
    };
    let section = &json[start..];
    let end = section.find("\"modules\":[").unwrap_or(section.len());
    let section = &section[..end];
    let mut names = Vec::new();
    let mut rest = section;
    while let Some(pos) = rest.find("\"name\":\"") {
        rest = &rest[pos + "\"name\":\"".len()..];
        if let Some(end) = rest.find('"') {
            let name = &rest[..end];
            if !name.is_empty() && !names.iter().any(|n: &String| n == name) {
                names.push(name.to_string());
            }
            rest = &rest[end..];
        } else {
            break;
        }
    }
    names
}

// ---------------------------------------------------------- ensure/start

#[derive(Debug, Clone, PartialEq)]
pub enum EnsureOutcome {
    AlreadyRunning,
    Started(u32),
    Disabled,
    /// Zdalny SWAPSRV_URL: nie startujemy lokalnego daemona.
    RemoteConfigured,
    /// Binarki swapsrv nie ma w PATH/obok programu.
    NotFound,
    Failed(String),
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Szuka binarki swapsrv: SWAPSRV_BIN, obok bieżącego programu,
/// PATH, $PREFIX/bin (Termux), cache RDZA, ~/.local/bin.
pub fn find_swapsrv() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("SWAPSRV_BIN") {
        if !path.is_empty() {
            let candidate = PathBuf::from(&path);
            if is_executable(&candidate) {
                return Some(candidate);
            }
            return None; // jawny override, który nie działa = brak
        }
    }
    let exe_name = if cfg!(windows) {
        "swapsrv.exe"
    } else {
        "swapsrv"
    };
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join(exe_name));
        }
    }
    if let Ok(path) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path) {
            candidates.push(dir.join(exe_name));
        }
    }
    if let Ok(prefix) = std::env::var("PREFIX") {
        candidates.push(PathBuf::from(prefix).join("bin").join(exe_name));
    }
    if let Ok(home) = std::env::var("HOME") {
        candidates.push(
            PathBuf::from(&home)
                .join(".cache/rdza-target/release")
                .join(exe_name),
        );
        candidates.push(PathBuf::from(home).join(".local/bin").join(exe_name));
    }
    let self_exe = std::env::current_exe().ok();
    candidates.into_iter().find(|p| {
        is_executable(p)
            && self_exe
                .as_ref()
                .map(|s| {
                    std::fs::canonicalize(p).ok() != std::fs::canonicalize(s).ok()
                        || s.file_name().map(|n| n != exe_name).unwrap_or(true)
                })
                .unwrap_or(true)
    })
}

fn pid_path() -> PathBuf {
    swapsrv_home().join("swapsrv.pid")
}

fn lock_path() -> PathBuf {
    swapsrv_home().join("autostart.lock")
}

fn pid_alive(pid: u32) -> bool {
    if pid == std::process::id() {
        return true;
    }
    #[cfg(unix)]
    {
        Path::new(&format!("/proc/{pid}")).exists()
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

/// Lock wyścigu autostartu: create_new, właściciel pid+czas;
/// martwy właściciel albo lock starszy niż 30 s jest przejmowany.
/// Zwraca true, gdy lock jest nasz (trzeba go zwolnić).
fn acquire_lock() -> bool {
    let path = lock_path();
    for _ in 0..2 {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&path) {
            Ok(mut file) => {
                let _ = writeln!(file, "{}", std::process::id());
                return true;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let pid: u32 = std::fs::read_to_string(&path)
                    .ok()
                    .and_then(|t| t.trim().parse().ok())
                    .unwrap_or(0);
                let stale = std::fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .map(|t| t.elapsed().map(|d| d.as_secs() > 30).unwrap_or(false))
                    .unwrap_or(false);
                if pid != 0 && pid_alive(pid) && !stale {
                    return false;
                }
                let _ = std::fs::remove_file(&path);
            }
            Err(_) => return false,
        }
    }
    false
}

fn release_lock() {
    let _ = std::fs::remove_file(lock_path());
}

/// Katalog wrapperów do indexu, gdy da się znaleźć przy repo:
/// SWAPSRV_WRAPPERS, config wrappers, Programs/wrappers od cwd
/// w górę (maks. 6 poziomów).
fn find_wrappers_dir() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("SWAPSRV_WRAPPERS") {
        let path = PathBuf::from(dir);
        if path.is_dir() {
            return Some(path);
        }
    }
    if let Some(dir) = config_value(&config_text(), "wrappers") {
        let path = PathBuf::from(dir);
        if path.is_dir() {
            return Some(path);
        }
    }
    let mut dir = std::env::current_dir().ok()?;
    for _ in 0..6 {
        let candidate = dir.join("Programs/wrappers");
        if candidate.is_dir() {
            return Some(candidate);
        }
        if !dir.pop() {
            break;
        }
    }
    None
}

/// Idempotentne zapewnienie działającego SWAPSRV: health-check,
/// przy braku daemon w tle pod lockiem. Nigdy nie blokuje długo
/// (health 250 ms, oczekiwanie na start maks. ~3 s) i nigdy nie
/// wystawia serwera poza localhost bez jawnej konfiguracji.
pub fn ensure_server() -> EnsureOutcome {
    if !autostart_enabled() {
        return EnsureOutcome::Disabled;
    }
    let bind = configured_bind();
    if !bind_is_localhost(&bind) {
        // Szerszy bind tylko z jawnego configu/URL użytkownika;
        // autostart go nie tworzy — serwer startuje ręcznie.
        let from_config = config_value(&config_text(), "bind").as_deref() == Some(bind.as_str());
        if !from_config {
            return EnsureOutcome::RemoteConfigured;
        }
    }
    if health_at(&bind).is_some() {
        return EnsureOutcome::AlreadyRunning;
    }
    let Some(binary) = find_swapsrv() else {
        return EnsureOutcome::NotFound;
    };
    let home = swapsrv_home();
    if let Err(e) = ensure_private_dir(&home) {
        return EnsureOutcome::Failed(e);
    }
    if !acquire_lock() {
        // Inny program właśnie startuje serwer: poczekaj na health.
        for _ in 0..30 {
            std::thread::sleep(Duration::from_millis(100));
            if health_at(&bind).is_some() {
                return EnsureOutcome::AlreadyRunning;
            }
        }
        return EnsureOutcome::Failed(
            "inny program startuje SWAPSRV, ale health-check dalej nie odpowiada".into(),
        );
    }
    let outcome = start_daemon(&binary, &bind, &home);
    release_lock();
    outcome
}

fn start_daemon(binary: &Path, bind: &str, home: &Path) -> EnsureOutcome {
    // Pod lockiem jeszcze raz health: wyścig mógł już wystartować.
    if health_at(bind).is_some() {
        return EnsureOutcome::AlreadyRunning;
    }
    let root = config_value(&config_text(), "root")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join("modules"));
    if let Err(e) = ensure_private_dir(&root) {
        return EnsureOutcome::Failed(e);
    }
    let log_path = home.join("swapsrv.log");
    if log_path
        .symlink_metadata()
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        return EnsureOutcome::Failed(format!("{}: symlink — odmawiam", log_path.display()));
    }
    let mut log_opts = std::fs::OpenOptions::new();
    log_opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        log_opts.mode(0o600);
    }
    let log = match log_opts.open(&log_path) {
        Ok(f) => f,
        Err(e) => return EnsureOutcome::Failed(format!("{}: {e}", log_path.display())),
    };
    let log_err = match log.try_clone() {
        Ok(f) => f,
        Err(e) => return EnsureOutcome::Failed(e.to_string()),
    };
    let mut args: Vec<String> = vec![
        "serve".into(),
        "--bind".into(),
        bind.to_string(),
        "--root".into(),
        root.to_string_lossy().into_owned(),
    ];
    let cfg = config_path();
    if cfg.is_file() {
        args.push("--config".into());
        args.push(cfg.to_string_lossy().into_owned());
    }
    if let Some(wrappers) = find_wrappers_dir() {
        args.push("--wrappers".into());
        args.push(wrappers.to_string_lossy().into_owned());
    }
    // setsid, gdy dostępne: daemon przeżywa koniec sesji terminala.
    // Pid dziecka = pid serwera (setsid execuje komendę).
    let setsid = ["setsid"].iter().find_map(|name| {
        std::env::var("PATH").ok().and_then(|path| {
            std::env::split_paths(&path)
                .map(|d| d.join(name))
                .find(|p| is_executable(p))
        })
    });
    let mut cmd = match &setsid {
        Some(path) => {
            let mut c = std::process::Command::new(path);
            c.arg(binary);
            c
        }
        None => std::process::Command::new(binary),
    };
    cmd.args(&args)
        .stdin(std::process::Stdio::null())
        .stdout(log)
        .stderr(log_err)
        .env("SWAPSRV_AUTOSTART", "0");
    let child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            return EnsureOutcome::Failed(format!(
                "nie udało się uruchomić {}: {e}",
                binary.display()
            ))
        }
    };
    let pid = child.id();
    // Nie czekamy na dziecko (daemon); health potwierdza start.
    std::mem::forget(child);
    for _ in 0..30 {
        std::thread::sleep(Duration::from_millis(100));
        if health_at(bind).is_some() {
            let _ = write_private(&pid_path(), &format!("pid = {pid}\nbind = \"{bind}\"\n"));
            return EnsureOutcome::Started(pid);
        }
        if !pid_alive(pid) {
            break;
        }
    }
    EnsureOutcome::Failed(format!(
        "SWAPSRV wystartował (pid {pid}), ale health-check {bind} nie odpowiada; log: {}",
        log_path.display()
    ))
}

/// Hook startowy programu: pomija -h/--help/--version/help,
/// porażka autostartu to ostrzeżenie na stderr, program działa
/// dalej. Brak binarki swapsrv jest cichy (inaczej każdy program
/// w pipeline spamowałby), chyba że autostart wymuszono env=1.
pub fn ensure_for_args(args: &[String], program: &str) -> EnsureOutcome {
    if let Some(first) = args.first().map(|s| s.as_str()) {
        if matches!(first, "-h" | "--help" | "--version" | "-V" | "help") {
            return EnsureOutcome::Disabled;
        }
    }
    let outcome = ensure_server();
    match &outcome {
        EnsureOutcome::Failed(reason) => {
            eprintln!("{program}: UWAGA autostart SWAPSRV: {reason} (program działa dalej)");
        }
        EnsureOutcome::NotFound
            if std::env::var("SWAPSRV_AUTOSTART")
                .map(|v| matches!(v.trim(), "1" | "on" | "yes" | "true"))
                .unwrap_or(false) =>
        {
            eprintln!(
                "{program}: UWAGA autostart SWAPSRV: binarki swapsrv nie ma w PATH ani obok programu (program działa dalej)"
            );
        }
        _ => {}
    }
    outcome
}

/// Status autostartu/serwera do `swapsrv autostart status`.
pub fn status_text() -> String {
    let bind = configured_bind();
    let health = health_at(&bind);
    let pid = std::fs::read_to_string(pid_path())
        .ok()
        .and_then(|t| config_value(&t, "pid"))
        .unwrap_or_else(|| "-".into());
    format!(
        "SWAPSRV autostart: {}\nserwer: {} ({bind})\npidfile: {} (pid {pid})\nindex: {} programów\nbind: {}",
        if autostart_enabled() { "on" } else { "off" },
        if health.is_some() {
            "działa"
        } else {
            "nie działa"
        },
        pid_path().display(),
        health
            .as_ref()
            .and_then(|h| h.index_programs)
            .map(|n| n.to_string())
            .unwrap_or_else(|| "-".into()),
        if bind_is_localhost(&bind) {
            "tylko localhost"
        } else {
            "UWAGA szerszy niż localhost (jawna konfiguracja)"
        }
    )
}

/// Zatrzymuje tylko własny daemon z pidfile, po weryfikacji
/// procesu (/proc/<pid>/cmdline musi zawierać swapsrv serve).
pub fn stop_daemon() -> Result<String, String> {
    let text = std::fs::read_to_string(pid_path())
        .map_err(|_| "brak pidfile — daemon autostartu nie działa".to_string())?;
    let pid: u32 = config_value(&text, "pid")
        .and_then(|v| v.parse().ok())
        .ok_or("uszkodzony pidfile SWAPSRV")?;
    if !pid_alive(pid) {
        let _ = std::fs::remove_file(pid_path());
        return Ok(format!(
            "daemon SWAPSRV (pid {pid}) już nie działa; pidfile usunięty"
        ));
    }
    #[cfg(unix)]
    {
        let cmdline = std::fs::read(format!("/proc/{pid}/cmdline"))
            .map(|b| String::from_utf8_lossy(&b).replace('\0', " "))
            .unwrap_or_default();
        if !(cmdline.contains("swapsrv") && cmdline.contains("serve")) {
            return Err(format!(
                "pid {pid} to nie swapsrv serve ({cmdline:?}) — nie zabijam cudzego procesu"
            ));
        }
        let status = std::process::Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .status()
            .map_err(|e| format!("kill: {e}"))?;
        if !status.success() {
            return Err(format!("kill -TERM {pid} nie powiódł się"));
        }
        for _ in 0..30 {
            if !pid_alive(pid) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = std::fs::remove_file(pid_path());
        Ok(format!("daemon SWAPSRV (pid {pid}) zatrzymany"))
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        Err("swapsrv stop: na tej platformie zatrzymaj daemon ręcznie".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bind_localhost_detection() {
        assert!(bind_is_localhost("127.0.0.1:7421"));
        assert!(bind_is_localhost("localhost:7421"));
        assert!(bind_is_localhost("[::1]:7421"));
        assert!(!bind_is_localhost("0.0.0.0:7421"));
        assert!(!bind_is_localhost("192.168.1.10:7421"));
    }

    #[test]
    fn autostart_env_and_config() {
        assert!(!autostart_enabled_from(Some("0"), ""));
        assert!(autostart_enabled_from(Some("1"), "autostart = false"));
        assert!(!autostart_enabled_from(
            None,
            "server {\n autostart = false\n}"
        ));
        assert!(autostart_enabled_from(None, ""));
    }

    #[test]
    fn edit_config_no_duplicate_server_block() {
        let text = "server {\n    bind = \"127.0.0.1:7421\"\n}\n";
        let out = edit_autostart_config(text, false);
        assert_eq!(out.matches("server {").count(), 1);
        assert!(out.contains("autostart = false"));
        let out2 = edit_autostart_config(&out, true);
        assert!(out2.contains("autostart = true"));
        assert_eq!(out2.matches("autostart").count(), 1);
        let fresh = edit_autostart_config("", false);
        assert!(fresh.contains("server {"));
    }

    #[test]
    fn parse_index_names() {
        let json = "{\"server\":\"swapsrv-index\",\"programs\":[{\"name\":\"zlom\"},{\"name\":\"cx80\"}],\"modules\":[{\"name\":\"wrapper-zlom\"}]}";
        assert_eq!(parse_index_program_names(json), vec!["zlom", "cx80"]);
        assert!(parse_index_program_names("{}").is_empty());
    }
}

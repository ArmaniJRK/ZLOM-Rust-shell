//! wrapper — autonomiczne moduły programów ZLOM przez SWAPSRV.
//!
//! Każdy program ekosystemu (zlom-edit, zlom-proc, zlom-db, zlom-dev,
//! zlom-ai, zlom-usb i kolejne) może działać jako samodzielny moduł:
//! wrapper uruchamia go z manifestu `Programs/wrappers/<nazwa>.rdza`,
//! rejestruje w SWAPSRV, wysyła heartbeat i wymienia wiadomości IPC.
//! Moduł nie musi wiedzieć o wrapperze — dostaje zmienne środowiska
//! `ZLOM_WRAPPER*` i `SWAPSRV_URL`/`SWAPSRV_TOKEN`, a protokół
//! rejestracji/IPC to zwykłe artefakty SWAPSRV (put/get), więc każdy
//! program może go zaimplementować sam, także przez CLI `swapsrv`.
//!
//! Protokół (SWAPSRV zna tylko artefakty, więc rejestracja i IPC są
//! artefaktami `.rdza` nadpisywanymi z `X-Force`):
//! - rejestracja/heartbeat: moduł `wrapper-<nazwa>`, wersja `0.1.0`,
//!   plik `registration.rdza` (blok `wrapper_registration`),
//! - wiadomość IPC: moduł `wrapper-ipc-<temat>` (kropki tematu
//!   zamienione na `_`), wersja `0.1.0`, plik `message.rdza`
//!   (blok `wrapper_message`) — ostatni komunikat na temat,
//! - discovery: `GET /` (lista modułów) + `GET /module/wrapper-<nazwa>/0.1.0`.
//!
//! Fallback lokalny: gdy SWAPSRV nie odpowiada albo odmawia zapisu
//! (np. upload wyłączony), rejestracja i IPC lądują w katalogu stanu
//! (`~/.zlom/wrappers-state/registry|ipc`), a komenda mówi wprost,
//! że działa lokalnie. Uruchomienie modułu nigdy nie zależy od
//! dostępności SWAPSRV. Adres: `SWAPSRV_URL` (domyślnie
//! `http://127.0.0.1:7421`), token: wyłącznie `SWAPSRV_TOKEN`
//! (nigdy argv — widać go w `ps`).
//!
//! CLI: `zlom wrapper list|run|status|stop|restart <moduł>`,
//! `publish|subscribe <temat>`, `discover`, `heartbeat <moduł>`.
//! Dokumentacja: `docs/wrappers.md` (+ `.en.md`).

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Domyślny adres SWAPSRV (jak builtin `swapsrv` i rejestr pluginów).
pub const DEFAULT_SERVER: &str = "http://127.0.0.1:7421";
/// Wersja artefaktów protokołu wrappera w SWAPSRV (nie programu).
pub const PROTOCOL_VERSION: &str = "0.1.0";
/// Programy znane bez manifestu: sam zainstalowany `zlom` (bez repo)
/// też umie je uruchomić, jeśli binarka jest w PATH. Manifest
/// z `Programs/wrappers/` albo `~/.zlom/wrappers/` nadpisuje wpis.
pub const KNOWN_MODULES: [&str; 6] = [
    "zlom-edit",
    "zlom-proc",
    "zlom-db",
    "zlom-dev",
    "zlom-ai",
    "zlom-usb",
];

const MAX_PAYLOAD_BYTES: usize = 64 * 1024;
const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_millis(1500);
const IO_TIMEOUT: Duration = Duration::from_secs(3);

// ---------------------------------------------------------------------------
// Manifest modułu
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub description: String,
    /// argv programu (bez shella): `command = ["zlom-edit"]`.
    pub command: Vec<String>,
    pub capabilities: Vec<String>,
    /// Tematy IPC, na które moduł publikuje / które subskrybuje
    /// (deklaracja do discovery; wrapper ich nie wymusza).
    pub publish: Vec<String>,
    pub subscribe: Vec<String>,
    /// Moduł autonomiczny: wrapper może go uruchomić w tle i nadzorować.
    pub autonomous: bool,
    /// `never` | `on-failure` (tylko tryb `--foreground`).
    pub restart: String,
    pub restart_max: u32,
    pub heartbeat_secs: u64,
    pub env: Vec<(String, String)>,
    /// Plik manifestu; pusty = wpis wbudowany (KNOWN_MODULES).
    pub source: PathBuf,
}

impl Manifest {
    pub fn builtin(name: &str) -> Manifest {
        Manifest {
            name: name.to_string(),
            version: "0.1.0".to_string(),
            description: String::new(),
            command: vec![name.to_string()],
            capabilities: Vec::new(),
            publish: Vec::new(),
            subscribe: Vec::new(),
            autonomous: true,
            restart: "never".to_string(),
            restart_max: 3,
            heartbeat_secs: 15,
            env: Vec::new(),
            source: PathBuf::new(),
        }
    }

    /// Nazwa modułu rejestracji w SWAPSRV: `wrapper-<nazwa>`.
    pub fn registry_module(&self) -> String {
        format!("wrapper-{}", self.name)
    }
}

/// Nazwa modułu: małe litery/cyfry/`-`/`_`, bez kropek i `..`
/// (idzie do ścieżek plików stanu i URL SWAPSRV).
pub fn valid_module_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .next()
            .map(|c| c.is_ascii_alphanumeric())
            .unwrap_or(false)
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_'))
}

fn valid_version(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 32
        && !v.contains("..")
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
}

/// Temat IPC: `zlom-db.events` — małe litery/cyfry/`-`/`_`/kropki.
pub fn valid_topic(topic: &str) -> bool {
    !topic.is_empty()
        && topic.len() <= 96
        && !topic.starts_with('.')
        && !topic.ends_with('.')
        && !topic.contains("..")
        && topic
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.'))
}

/// Nazwa modułu SWAPSRV dla tematu IPC (kropki -> `_`).
pub fn ipc_module(topic: &str) -> String {
    format!("wrapper-ipc-{}", topic.replace('.', "_"))
}

/// Parsuje manifest `.rdza` (blok `wrapper { ... }`, opcjonalny
/// blok `env { KLUCZ = "wartość" }`). Błędy są jawne — zły manifest
/// nie może po cichu uruchomić czego innego, niż napisano.
pub fn parse_manifest(text: &str, source: &Path) -> Result<Manifest, String> {
    let doc = crate::format::parse(text).map_err(|e| format!("manifest: {e}"))?;
    let block = doc
        .block("wrapper")
        .ok_or_else(|| "manifest: brak bloku wrapper { ... }".to_string())?;
    let name = block
        .get_str("name")
        .ok_or_else(|| "manifest: brak name".to_string())?
        .to_string();
    if !valid_module_name(&name) {
        return Err(format!(
            "manifest: nieprawidłowa nazwa modułu {name:?} (a-z, 0-9, -, _)"
        ));
    }
    let version = block.get_str("version").unwrap_or("0.1.0").to_string();
    if !valid_version(&version) {
        return Err(format!("manifest: nieprawidłowa wersja {version:?}"));
    }
    // command: lista argv albo jeden string (nazwa programu).
    let command: Vec<String> = match block.get("command") {
        Some(crate::format::Value::List(_)) => block
            .get_string_list("command")
            .unwrap_or_default(),
        Some(v) => v.as_str().map(|s| vec![s.to_string()]).unwrap_or_default(),
        None => vec![name.clone()],
    };
    if command.is_empty() || command.iter().any(|a| a.is_empty() || a.contains('\0')) {
        return Err("manifest: command musi być niepustą listą argv".to_string());
    }
    let restart = block.get_str("restart").unwrap_or("never").to_string();
    if !matches!(restart.as_str(), "never" | "on-failure") {
        return Err(format!(
            "manifest: restart = {restart:?}, dozwolone: never|on-failure"
        ));
    }
    let heartbeat_secs = block
        .get("heartbeat_secs")
        .and_then(|v| match v {
            crate::format::Value::Number(n) => n.parse::<u64>().ok(),
            _ => None,
        })
        .unwrap_or(15);
    if !(1..=3600).contains(&heartbeat_secs) {
        return Err("manifest: heartbeat_secs poza zakresem 1..=3600".to_string());
    }
    let restart_max = block
        .get("restart_max")
        .and_then(|v| match v {
            crate::format::Value::Number(n) => n.parse::<u32>().ok(),
            _ => None,
        })
        .unwrap_or(3)
        .min(100);
    let publish = block.get_string_list("publish").unwrap_or_default();
    let subscribe = block.get_string_list("subscribe").unwrap_or_default();
    for topic in publish.iter().chain(subscribe.iter()) {
        if !valid_topic(topic) {
            return Err(format!("manifest: nieprawidłowy temat IPC {topic:?}"));
        }
    }
    // env { KLUCZ = "wartość" }: tokenu SWAPSRV i zmiennych wrappera
    // manifest nie nadpisze — inaczej manifest mógłby podmienić
    // tożsamość modułu albo ukraść token przez środowisko dziecka.
    let mut env = Vec::new();
    if let Some(env_block) = doc.block("env") {
        for assignment in &env_block.assignments {
            let key = &assignment.key;
            if key == "SWAPSRV_TOKEN" || key.starts_with("ZLOM_WRAPPER") {
                return Err(format!(
                    "manifest: env nie może ustawiać {key} (ustawia wrapper)"
                ));
            }
            if !key
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
                || key.is_empty()
            {
                return Err(format!("manifest: nieprawidłowa nazwa env {key:?}"));
            }
            let value = assignment
                .value
                .as_str()
                .ok_or_else(|| format!("manifest: env {key} musi być stringiem"))?;
            env.push((key.clone(), value.to_string()));
        }
    }
    Ok(Manifest {
        name,
        version,
        description: block.get_str("description").unwrap_or("").to_string(),
        command,
        capabilities: block.get_string_list("capabilities").unwrap_or_default(),
        publish,
        subscribe,
        autonomous: block.get_bool("autonomous").unwrap_or(true),
        restart,
        restart_max,
        heartbeat_secs,
        env,
        source: source.to_path_buf(),
    })
}

/// Katalogi manifestów w kolejności pierwszeństwa: jawne `--manifest-dir`,
/// `$ZLOM_WRAPPER_DIR`, `~/.zlom/wrappers`, `./Programs/wrappers`,
/// katalogi względem binarki `zlom` (repo: Programs/zlom/target/...).
pub fn manifest_dirs(extra: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = extra.to_vec();
    if let Ok(dir) = std::env::var("ZLOM_WRAPPER_DIR") {
        if !dir.is_empty() {
            dirs.push(PathBuf::from(dir));
        }
    }
    if let Some(home) = crate::os::home_dir() {
        dirs.push(home.join(".zlom").join("wrappers"));
    }
    dirs.push(PathBuf::from("Programs").join("wrappers"));
    if let Ok(exe) = std::env::current_exe() {
        let mut dir = exe.parent().map(|p| p.to_path_buf());
        for _ in 0..6 {
            let Some(d) = dir else { break };
            dirs.push(d.join("Programs").join("wrappers"));
            dirs.push(d.join("wrappers"));
            dir = d.parent().map(|p| p.to_path_buf());
        }
    }
    let mut seen = Vec::new();
    dirs.retain(|d| {
        if seen.contains(d) {
            false
        } else {
            seen.push(d.clone());
            true
        }
    });
    dirs
}

/// Wczytuje manifesty z katalogów (pierwszy wygrywa per nazwa),
/// dokłada wpisy wbudowane dla znanych programów bez manifestu.
/// Zwraca też ostrzeżenia o odrzuconych plikach (nie giną po cichu).
pub fn load_manifests(dirs: &[PathBuf]) -> (Vec<Manifest>, Vec<String>) {
    let mut by_name: BTreeMap<String, Manifest> = BTreeMap::new();
    let mut warnings = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().map(|e| e == "rdza").unwrap_or(false))
            .collect();
        files.sort();
        for file in files {
            match std::fs::read_to_string(&file) {
                Ok(text) => match parse_manifest(&text, &file) {
                    Ok(manifest) => {
                        by_name.entry(manifest.name.clone()).or_insert(manifest);
                    }
                    Err(e) => warnings.push(format!("{}: {e}", file.display())),
                },
                Err(e) => warnings.push(format!("{}: {e}", file.display())),
            }
        }
    }
    for name in KNOWN_MODULES {
        by_name
            .entry(name.to_string())
            .or_insert_with(|| Manifest::builtin(name));
    }
    (by_name.into_values().collect(), warnings)
}

pub fn find_manifest<'a>(manifests: &'a [Manifest], name: &str) -> Option<&'a Manifest> {
    manifests.iter().find(|m| m.name == name)
}

/// Szuka binarki modułu: ścieżka jawna, PATH, `~/.zlom/bin`,
/// `Programs/<nazwa>/target/{release,debug}/<nazwa>` względem cwd
/// i binarki zlom (układ repo przed instalacją).
pub fn resolve_program(manifest: &Manifest) -> Option<PathBuf> {
    let program = &manifest.command[0];
    let as_path = Path::new(program);
    if program.contains('/') || program.contains('\\') {
        return as_path.is_file().then(|| as_path.to_path_buf());
    }
    let exe_name = if cfg!(windows) {
        format!("{program}.exe")
    } else {
        program.clone()
    };
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(path) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path) {
            candidates.push(dir.join(&exe_name));
        }
    }
    if let Some(home) = crate::os::home_dir() {
        candidates.push(home.join(".zlom").join("bin").join(&exe_name));
    }
    let mut roots = vec![PathBuf::from(".")];
    if let Ok(exe) = std::env::current_exe() {
        let mut dir = exe.parent().map(|p| p.to_path_buf());
        for _ in 0..6 {
            let Some(d) = dir else { break };
            roots.push(d.clone());
            dir = d.parent().map(|p| p.to_path_buf());
        }
    }
    for root in roots {
        for profile in ["release", "debug"] {
            candidates.push(
                root.join("Programs")
                    .join(&manifest.name)
                    .join("target")
                    .join(profile)
                    .join(&exe_name),
            );
            candidates.push(
                root.join(&manifest.name)
                    .join("target")
                    .join(profile)
                    .join(&exe_name),
            );
        }
    }
    candidates.into_iter().find(|p| p.is_file())
}

// ---------------------------------------------------------------------------
// Stan lokalny modułu (pid, heartbeat) — zawsze, niezależnie od SWAPSRV
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct ModuleState {
    pub name: String,
    pub pid: i32,
    pub status: String, // running | stopped | exited
    pub started: u64,
    pub heartbeat: u64,
    pub exit_code: Option<i32>,
    pub command: String,
    /// Gdzie poszła ostatnia rejestracja: `swapsrv` | `local`.
    pub registry: String,
    /// Start w tle we własnej grupie procesów: stop sygnalizuje grupę.
    pub detached: bool,
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Katalog stanu: `--state-dir`, `$ZLOM_WRAPPER_STATE`,
/// `~/.zlom/wrappers-state` (bez HOME: `./.zlom-wrappers-state`).
pub fn state_dir(extra: Option<&Path>) -> PathBuf {
    if let Some(dir) = extra {
        return dir.to_path_buf();
    }
    if let Ok(dir) = std::env::var("ZLOM_WRAPPER_STATE") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    match crate::os::home_dir() {
        Some(home) => home.join(".zlom").join("wrappers-state"),
        None => PathBuf::from(".zlom-wrappers-state"),
    }
}

fn state_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.state.rdza"))
}

fn log_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.log"))
}

/// Escape stringa do formatu .rdza (lexer zna tylko \n \t \r \" \\);
/// pozostałe znaki kontrolne zamienia na spację — pola rejestracji
/// i stanu to metadane, nie kanał binarny.
pub fn rdza_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

fn render_state(state: &ModuleState) -> String {
    let mut out = String::from("wrapper_state {\n");
    out.push_str(&format!("    name = \"{}\"\n", rdza_escape(&state.name)));
    out.push_str(&format!("    pid = {}\n", state.pid));
    out.push_str(&format!(
        "    status = \"{}\"\n",
        rdza_escape(&state.status)
    ));
    out.push_str(&format!("    started = {}\n", state.started));
    out.push_str(&format!("    heartbeat = {}\n", state.heartbeat));
    if let Some(code) = state.exit_code {
        out.push_str(&format!("    exit_code = {code}\n"));
    }
    out.push_str(&format!(
        "    command = \"{}\"\n",
        rdza_escape(&state.command)
    ));
    out.push_str(&format!(
        "    registry = \"{}\"\n",
        rdza_escape(&state.registry)
    ));
    out.push_str(&format!("    detached = {}\n", state.detached));
    out.push_str("}\n");
    out
}

fn number_field(block: &crate::format::Block, key: &str) -> Option<i64> {
    match block.get(key) {
        Some(crate::format::Value::Number(n)) => n.parse().ok(),
        _ => None,
    }
}

pub fn parse_state(text: &str) -> Option<ModuleState> {
    let doc = crate::format::parse(text).ok()?;
    let block = doc.block("wrapper_state")?;
    Some(ModuleState {
        name: block.get_str("name")?.to_string(),
        pid: number_field(block, "pid")? as i32,
        status: block.get_str("status").unwrap_or("stopped").to_string(),
        started: number_field(block, "started").unwrap_or(0) as u64,
        heartbeat: number_field(block, "heartbeat").unwrap_or(0) as u64,
        exit_code: number_field(block, "exit_code").map(|n| n as i32),
        command: block.get_str("command").unwrap_or("").to_string(),
        registry: block.get_str("registry").unwrap_or("local").to_string(),
        detached: block.get_bool("detached").unwrap_or(false),
    })
}

pub fn read_state(dir: &Path, name: &str) -> Option<ModuleState> {
    let text = std::fs::read_to_string(state_path(dir, name)).ok()?;
    parse_state(&text)
}

pub fn write_state(dir: &Path, state: &ModuleState) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // Zapis przez plik tymczasowy + rename: czytelnik (status z innego
    // procesu) nie zobaczy połowy pliku.
    let tmp = dir.join(format!(".{}.state.tmp-{}", state.name, std::process::id()));
    std::fs::write(&tmp, render_state(state)).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, state_path(dir, &state.name))
        .map_err(|e| format!("stan {}: {e}", state.name))
}

pub fn pid_alive(pid: i32) -> bool {
    if pid <= 0 || crate::sys::kill(pid, 0).is_err() {
        return false;
    }
    // Zombie odpowiada na kill(pid, 0), ale już nie działa — rodzic
    // (np. nadzorca/test) mógł go jeszcze nie zebrać waitpidem.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        if let Some(rest) = stat.rsplit(')').next() {
            if rest.trim_start().starts_with('Z') {
                return false;
            }
        }
    }
    true
}

/// Sygnał do modułu: detached działa we własnej grupie procesów
/// (pgid = pid), więc stop obejmuje też jego dzieci; nadzorowany
/// dzieli grupę z nadzorcą — tam sygnalizujemy tylko pid.
fn signal_module(state: &ModuleState, sig: i32) -> Result<(), i32> {
    #[cfg(unix)]
    if state.detached {
        if crate::sys::kill(-state.pid, sig).is_ok() {
            return Ok(());
        }
    }
    crate::sys::kill(state.pid, sig)
}

/// Efektywny status: stan + żywy pid. `running` w pliku przy martwym
/// pid to `stale` (moduł zniknął bez pożegnania), nie udajemy, że działa.
pub fn effective_status(state: Option<&ModuleState>) -> &'static str {
    match state {
        None => "never-run",
        Some(s) if s.status == "running" && pid_alive(s.pid) => "running",
        Some(s) if s.status == "running" => "stale",
        Some(s) if s.status == "exited" => "exited",
        Some(_) => "stopped",
    }
}

// ---------------------------------------------------------------------------
// Klient SWAPSRV (HTTP/1.1, zero zależności — jak klient w swapsrv)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct SwapClient {
    pub server: String,
    token: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    SwapSrv,
    Local,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Source::SwapSrv => "swapsrv",
            Source::Local => "local",
        }
    }
}

impl SwapClient {
    pub fn new(server: &str, token: Option<String>) -> Result<SwapClient, String> {
        let server = server.trim_end_matches('/').to_string();
        if server.starts_with("https://") {
            return Err(
                "SWAPSRV: https nieobsługiwane przez klienta (localhost albo Tor onion)"
                    .to_string(),
            );
        }
        let addr = server.strip_prefix("http://").unwrap_or(&server);
        if addr.is_empty()
            || addr.contains(['@', '/', '?', '#'])
            || addr.chars().any(|c| (c as u32) <= 0x20 || c as u32 == 0x7f)
        {
            return Err(format!("SWAPSRV: nieprawidłowy adres {server:?}"));
        }
        if let Some(t) = &token {
            if t.chars().any(|c| (c as u32) <= 0x20 || c as u32 == 0x7f) {
                return Err("SWAPSRV_TOKEN zawiera białe znaki/kontrolne".to_string());
            }
        }
        Ok(SwapClient {
            server,
            token: token.filter(|t| !t.is_empty()),
        })
    }

    /// Adres z `--server`/`SWAPSRV_URL` (domyślnie 127.0.0.1:7421),
    /// token wyłącznie ze środowiska `SWAPSRV_TOKEN`.
    pub fn from_env(server_override: Option<&str>) -> Result<SwapClient, String> {
        let server = server_override
            .map(|s| s.to_string())
            .or_else(|| std::env::var("SWAPSRV_URL").ok().filter(|s| !s.is_empty()))
            .unwrap_or_else(|| DEFAULT_SERVER.to_string());
        SwapClient::new(&server, std::env::var("SWAPSRV_TOKEN").ok())
    }

    fn request(
        &self,
        method: &str,
        path: &str,
        body: &[u8],
        extra_headers: &[(&str, String)],
    ) -> Result<(u16, Vec<u8>), String> {
        use std::net::ToSocketAddrs;
        let addr = self
            .server
            .strip_prefix("http://")
            .unwrap_or(&self.server)
            .to_string();
        let sock_addrs: Vec<std::net::SocketAddr> = addr
            .to_socket_addrs()
            .map_err(|e| format!("SWAPSRV {addr}: {e}"))?
            .collect();
        let mut stream = None;
        let mut last_err = String::new();
        for sock in &sock_addrs {
            match TcpStream::connect_timeout(sock, CONNECT_TIMEOUT) {
                Ok(s) => {
                    stream = Some(s);
                    break;
                }
                Err(e) => last_err = e.to_string(),
            }
        }
        let mut stream =
            stream.ok_or_else(|| format!("SWAPSRV {addr} niedostępny: {last_err}"))?;
        let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
        let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
        let mut head = format!(
            "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {}\r\nConnection: close\r\n",
            body.len()
        );
        if let Some(token) = &self.token {
            head.push_str(&format!("Authorization: Bearer {token}\r\n"));
        }
        for (key, value) in extra_headers {
            head.push_str(&format!("{key}: {value}\r\n"));
        }
        head.push_str("\r\n");
        stream
            .write_all(head.as_bytes())
            .and_then(|_| stream.write_all(body))
            .map_err(|e| format!("SWAPSRV zapis: {e}"))?;
        let mut raw = Vec::new();
        let mut limited = stream.take((MAX_RESPONSE_BYTES + 65536 + 1) as u64);
        limited
            .read_to_end(&mut raw)
            .map_err(|e| format!("SWAPSRV odczyt: {e}"))?;
        if raw.len() > MAX_RESPONSE_BYTES + 65536 {
            return Err("SWAPSRV: odpowiedź za duża".to_string());
        }
        let split = raw
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .ok_or_else(|| "SWAPSRV: zła odpowiedź HTTP".to_string())?;
        let head_text = String::from_utf8_lossy(&raw[..split]).into_owned();
        let status: u16 = head_text
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| "SWAPSRV: zły status HTTP".to_string())?;
        if head_text
            .lines()
            .any(|l| l.to_ascii_lowercase().starts_with("transfer-encoding:"))
        {
            return Err("SWAPSRV: transfer-encoding nieobsługiwane".to_string());
        }
        Ok((status, raw[split + 4..].to_vec()))
    }

    /// `swapsrv put`: nadpisuje artefakt protokołu (X-Force), treść
    /// musi być poprawnym `.rdza` (waliduje serwer dla rdza-package).
    pub fn put_artifact(
        &self,
        module: &str,
        file: &str,
        body: &[u8],
    ) -> Result<(), String> {
        let headers = [
            ("X-Sha256", crate::backup::sha256_hex(body)),
            ("X-Force", "1".to_string()),
            ("X-Artifact-Kind", "rdza-package".to_string()),
            ("X-Keep-Extension", "1".to_string()),
        ];
        let (status, resp) = self.request(
            "PUT",
            &format!("/module/{module}/{PROTOCOL_VERSION}/{file}"),
            body,
            &headers,
        )?;
        if status == 201 {
            Ok(())
        } else {
            Err(format!(
                "SWAPSRV PUT {module}: HTTP {status}: {}",
                String::from_utf8_lossy(&resp).trim()
            ))
        }
    }

    /// `swapsrv get`: treść artefaktu; 404 = brak (nie błąd).
    pub fn get_artifact(&self, module: &str) -> Result<Option<Vec<u8>>, String> {
        let (status, body) = self.request(
            "GET",
            &format!("/module/{module}/{PROTOCOL_VERSION}"),
            &[],
            &[],
        )?;
        match status {
            200 => Ok(Some(body)),
            404 => Ok(None),
            _ => Err(format!(
                "SWAPSRV GET {module}: HTTP {status}: {}",
                String::from_utf8_lossy(&body).trim()
            )),
        }
    }

    /// `GET /index`: index programów/modułów SWAPSRV (JSON).
    pub fn index(&self) -> Result<String, String> {
        let (status, body) = self.request("GET", "/index", &[], &[])?;
        if status == 200 {
            Ok(String::from_utf8_lossy(&body).into_owned())
        } else {
            Err(format!(
                "SWAPSRV index: HTTP {status}: {}",
                String::from_utf8_lossy(&body).trim()
            ))
        }
    }

    /// `swapsrv list`: JSON z nazwami modułów (discovery).
    pub fn list_modules(&self) -> Result<String, String> {
        let (status, body) = self.request("GET", "/", &[], &[])?;
        if status == 200 {
            Ok(String::from_utf8_lossy(&body).into_owned())
        } else {
            Err(format!(
                "SWAPSRV list: HTTP {status}: {}",
                String::from_utf8_lossy(&body).trim()
            ))
        }
    }
}

// ---------------------------------------------------------------------------
// Rejestracja / heartbeat / discovery
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Registration {
    pub name: String,
    pub version: String,
    pub description: String,
    pub pid: i32,
    pub status: String,
    pub started: u64,
    pub heartbeat: u64,
    pub capabilities: Vec<String>,
    pub publish: Vec<String>,
    pub subscribe: Vec<String>,
    pub host: String,
    pub source: Source,
}

fn host_name() -> String {
    if let Ok(h) = std::env::var("HOSTNAME") {
        if !h.trim().is_empty() {
            return h.trim().to_string();
        }
    }
    std::fs::read_to_string("/etc/hostname")
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

pub fn render_registration(manifest: &Manifest, state: &ModuleState) -> String {
    format!(
        "wrapper_registration {{\n    name = \"{}\"\n    version = \"{}\"\n    \
         description = \"{}\"\n    pid = {}\n    status = \"{}\"\n    \
         started = {}\n    heartbeat = {}\n    capabilities = \"{}\"\n    \
         publish = \"{}\"\n    subscribe = \"{}\"\n    host = \"{}\"\n}}\n",
        rdza_escape(&manifest.name),
        rdza_escape(&manifest.version),
        rdza_escape(&manifest.description),
        state.pid,
        rdza_escape(&state.status),
        state.started,
        state.heartbeat,
        rdza_escape(&manifest.capabilities.join(",")),
        rdza_escape(&manifest.publish.join(",")),
        rdza_escape(&manifest.subscribe.join(",")),
        rdza_escape(&host_name()),
    )
}

pub fn parse_registration(text: &str, source: Source) -> Option<Registration> {
    let doc = crate::format::parse(text).ok()?;
    let block = doc.block("wrapper_registration")?;
    let csv = |key: &str| -> Vec<String> {
        block
            .get_str(key)
            .unwrap_or("")
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    };
    Some(Registration {
        name: block.get_str("name")?.to_string(),
        version: block.get_str("version").unwrap_or("").to_string(),
        description: block.get_str("description").unwrap_or("").to_string(),
        pid: number_field(block, "pid").unwrap_or(0) as i32,
        status: block.get_str("status").unwrap_or("").to_string(),
        started: number_field(block, "started").unwrap_or(0) as u64,
        heartbeat: number_field(block, "heartbeat").unwrap_or(0) as u64,
        capabilities: csv("capabilities"),
        publish: csv("publish"),
        subscribe: csv("subscribe"),
        host: block.get_str("host").unwrap_or("").to_string(),
        source,
    })
}

fn local_registry_path(dir: &Path, name: &str) -> PathBuf {
    dir.join("registry").join(format!("{name}.rdza"))
}

fn local_ipc_path(dir: &Path, topic: &str) -> PathBuf {
    dir.join("ipc").join(format!("{}.rdza", topic.replace('.', "_")))
}

fn write_local(path: &Path, body: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::write(path, body).map_err(|e| format!("{}: {e}", path.display()))
}

/// Rejestracja/heartbeat: najpierw SWAPSRV (put artefaktu), przy
/// dowolnej odmowie/braku serwera — plik lokalny. Zwraca źródło
/// i powód fallbacku (pusty, gdy poszło do SWAPSRV).
pub fn register(
    client: &SwapClient,
    dir: &Path,
    manifest: &Manifest,
    state: &ModuleState,
) -> (Source, String) {
    let body = render_registration(manifest, state);
    match client.put_artifact(&manifest.registry_module(), "registration.rdza", body.as_bytes()) {
        Ok(()) => (Source::SwapSrv, String::new()),
        Err(reason) => {
            let _ = write_local(&local_registry_path(dir, &manifest.name), body.as_bytes());
            (Source::Local, reason)
        }
    }
}

/// Discovery: rejestracje z SWAPSRV (lista modułów `wrapper-*` bez
/// IPC) scalone z lokalnymi; wpis z SWAPSRV wygrywa per nazwa.
/// Zwraca też powód, gdy SWAPSRV niedostępny (wtedy tylko lokalne).
pub fn discover(client: &SwapClient, dir: &Path) -> (Vec<Registration>, Option<String>) {
    let mut by_name: BTreeMap<String, Registration> = BTreeMap::new();
    // Lokalne najpierw — nadpisze je SWAPSRV.
    if let Ok(entries) = std::fs::read_dir(dir.join("registry")) {
        for entry in entries.flatten() {
            if let Ok(text) = std::fs::read_to_string(entry.path()) {
                if let Some(reg) = parse_registration(&text, Source::Local) {
                    by_name.insert(reg.name.clone(), reg);
                }
            }
        }
    }
    let mut server_error = None;
    // Index SWAPSRV: programy/wrappery do współdzielenia jako
    // rejestracje status=index; prawdziwe rejestracje (heartbeat)
    // nadpisują je poniżej per nazwa.
    match client.index() {
        Ok(json) => {
            for reg in parse_index_registrations(&json) {
                by_name.entry(reg.name.clone()).or_insert(reg);
            }
        }
        Err(e) => server_error = Some(e),
    }
    match client.list_modules() {
        Ok(json) => {
            for module in extract_module_names(&json) {
                let Some(name) = module.strip_prefix("wrapper-") else {
                    continue;
                };
                if name.starts_with("ipc-") || !valid_module_name(name) {
                    continue;
                }
                match client.get_artifact(&module) {
                    Ok(Some(body)) => {
                        let text = String::from_utf8_lossy(&body);
                        if let Some(reg) = parse_registration(&text, Source::SwapSrv) {
                            by_name.insert(reg.name.clone(), reg);
                        }
                    }
                    Ok(None) => {}
                    Err(e) => {
                        if server_error.is_none() {
                            server_error = Some(e);
                        }
                    }
                }
            }
            // Lista modułów działa: brak /index (starszy serwer)
            // to fallback, nie błąd discovery.
            server_error = None;
        }
        Err(e) => {
            if server_error.is_none() {
                server_error = Some(e);
            }
        }
    }
    (by_name.into_values().collect(), server_error)
}

/// Wyciąga `"name":"..."` z JSON listy SWAPSRV (format serwera jest
/// stały; pełny parser JSON byłby tu nadmiarem).
fn extract_module_names(json: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = json;
    while let Some(pos) = rest.find("\"name\":\"") {
        rest = &rest[pos + "\"name\":\"".len()..];
        if let Some(end) = rest.find('"') {
            let name = &rest[..end];
            if !names.iter().any(|n: &String| n == name) {
                names.push(name.to_string());
            }
            rest = &rest[end..];
        } else {
            break;
        }
    }
    names
}

/// Wrappery z indexu SWAPSRV jako rejestracje status=index
/// (bez pid/heartbeat — to katalog współdzielenia, nie proces).
fn parse_index_registrations(json: &str) -> Vec<Registration> {
    let Some(start) = json.find("\"wrappers\":[") else {
        return Vec::new();
    };
    let section = &json[start..];
    let end = section.find("\"modules\":[").unwrap_or(section.len());
    let section = &section[..end];
    let field = |obj: &str, key: &str| -> String {
        let needle = format!("\"{key}\":\"");
        obj.find(&needle)
            .and_then(|pos| {
                let rest = &obj[pos + needle.len()..];
                rest.find('"').map(|end| rest[..end].to_string())
            })
            .unwrap_or_default()
    };
    let mut out = Vec::new();
    for obj in section.split("},{") {
        let name = field(obj, "name");
        if name.is_empty() || !valid_module_name(&name) {
            continue;
        }
        let caps_start = obj.find("\"capabilities\":[");
        let capabilities = caps_start
            .map(|pos| {
                let rest = &obj[pos..];
                let end = rest.find(']').unwrap_or(rest.len());
                rest[..end]
                    .split('"')
                    .filter(|part| {
                        !part.is_empty()
                            && !part.contains([':', '[', ']', ',', '{', '}'])
                            && *part != "capabilities"
                    })
                    .map(|part| part.to_string())
                    .collect()
            })
            .unwrap_or_default();
        out.push(Registration {
            name,
            version: field(obj, "version"),
            description: field(obj, "description"),
            pid: 0,
            status: "index".to_string(),
            started: 0,
            heartbeat: 0,
            capabilities,
            publish: Vec::new(),
            subscribe: Vec::new(),
            host: String::new(),
            source: Source::SwapSrv,
        });
    }
    out
}

// ---------------------------------------------------------------------------
// IPC publish/subscribe (ostatnia wiadomość na temat)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub topic: String,
    pub from: String,
    pub ts: u64,
    pub payload: String,
    pub source: Source,
}

pub fn render_message(topic: &str, from: &str, ts: u64, payload: &str) -> String {
    format!(
        "wrapper_message {{\n    topic = \"{}\"\n    from = \"{}\"\n    ts = {ts}\n    \
         payload = \"{}\"\n}}\n",
        rdza_escape(topic),
        rdza_escape(from),
        rdza_escape(payload),
    )
}

pub fn parse_message(text: &str, source: Source) -> Option<Message> {
    let doc = crate::format::parse(text).ok()?;
    let block = doc.block("wrapper_message")?;
    Some(Message {
        topic: block.get_str("topic")?.to_string(),
        from: block.get_str("from").unwrap_or("").to_string(),
        ts: number_field(block, "ts").unwrap_or(0) as u64,
        payload: block.get_str("payload").unwrap_or("").to_string(),
        source,
    })
}

/// Publikuje wiadomość: SWAPSRV put, fallback lokalny plik tematu.
/// Payload to tekst (format .rdza); znaki kontrolne poza \n\t\r
/// są odrzucane, limit 64 KiB — to kanał sterujący, nie transfer plików
/// (pliki idą zwykłym `swapsrv put`).
pub fn publish(
    client: &SwapClient,
    dir: &Path,
    topic: &str,
    from: &str,
    payload: &str,
) -> Result<(Source, String), String> {
    if !valid_topic(topic) {
        return Err(format!(
            "nieprawidłowy temat {topic:?} (a-z, 0-9, -, _, kropki)"
        ));
    }
    if payload.len() > MAX_PAYLOAD_BYTES {
        return Err(format!(
            "payload {} B przekracza limit {MAX_PAYLOAD_BYTES} B",
            payload.len()
        ));
    }
    if payload
        .chars()
        .any(|c| ((c as u32) < 0x20 && !matches!(c, '\n' | '\t' | '\r')) || c as u32 == 0x7f)
    {
        return Err("payload zawiera znaki kontrolne (dozwolone: \\n \\t \\r)".to_string());
    }
    let body = render_message(topic, from, now_secs(), payload);
    match client.put_artifact(&ipc_module(topic), "message.rdza", body.as_bytes()) {
        Ok(()) => Ok((Source::SwapSrv, String::new())),
        Err(reason) => {
            write_local(&local_ipc_path(dir, topic), body.as_bytes())?;
            Ok((Source::Local, reason))
        }
    }
}

/// Odczyt ostatniej wiadomości tematu: SWAPSRV get, przy braku/
/// niedostępności — plik lokalny. `Ok(None)` = nikt nie publikował.
pub fn subscribe_once(
    client: &SwapClient,
    dir: &Path,
    topic: &str,
) -> Result<Option<Message>, String> {
    if !valid_topic(topic) {
        return Err(format!(
            "nieprawidłowy temat {topic:?} (a-z, 0-9, -, _, kropki)"
        ));
    }
    if let Ok(Some(body)) = client.get_artifact(&ipc_module(topic)) {
        let text = String::from_utf8_lossy(&body);
        if let Some(msg) = parse_message(&text, Source::SwapSrv) {
            return Ok(Some(msg));
        }
    }
    match std::fs::read_to_string(local_ipc_path(dir, topic)) {
        Ok(text) => Ok(parse_message(&text, Source::Local)),
        Err(_) => Ok(None),
    }
}

// ---------------------------------------------------------------------------
// Uruchamianie / nadzór / zatrzymywanie modułu
// ---------------------------------------------------------------------------

fn spawn_module(
    manifest: &Manifest,
    extra_args: &[String],
    dir: &Path,
    client: &SwapClient,
    foreground: bool,
) -> Result<Child, String> {
    let program = resolve_program(manifest).ok_or_else(|| {
        format!(
            "{}: nie znaleziono binarki {:?} (PATH, ~/.zlom/bin, \
             Programs/{}/target/release|debug) — zbuduj program albo zainstaluj przez RDZA",
            manifest.name, manifest.command[0], manifest.name
        )
    })?;
    let mut command = Command::new(&program);
    command.args(&manifest.command[1..]).args(extra_args);
    for (key, value) in &manifest.env {
        command.env(key, value);
    }
    // Kontrakt środowiska modułu autonomicznego.
    command
        .env("ZLOM_WRAPPER", "1")
        .env("ZLOM_WRAPPER_MODULE", &manifest.name)
        .env("ZLOM_WRAPPER_STATE", dir)
        .env("SWAPSRV_URL", &client.server);
    // SWAPSRV_TOKEN dziedziczy się ze środowiska wrappera (nie z manifestu).
    if foreground {
        command.stdin(Stdio::inherit());
    } else {
        command.stdin(Stdio::null());
        // Wyjście modułu w tle do logu stanu, nie na terminal użytkownika.
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log_path(dir, &manifest.name))
            .map_err(|e| format!("log {}: {e}", manifest.name))?;
        let log_err = log
            .try_clone()
            .map_err(|e| format!("log {}: {e}", manifest.name))?;
        command.stdout(Stdio::from(log)).stderr(Stdio::from(log_err));
    }
    // Dziecko dostaje domyślne dyspozycje sygnałów (nadzorca łapie
    // SIGINT/SIGTERM trapem — ignorowana/łapana dyspozycja przeżywa exec).
    #[cfg(unix)]
    unsafe {
        use std::os::unix::process::CommandExt;
        command.pre_exec(move || {
            crate::sys::reset_child_signals();
            if !foreground {
                // Własna grupa procesów: stop zabija moduł z dziećmi,
                // a Ctrl-C terminala wrappera go nie rusza.
                crate::sys::setpgid(0, 0);
            }
            Ok(())
        });
    }
    command
        .spawn()
        .map_err(|e| format!("{}: start {}: {e}", manifest.name, program.display()))
}

fn initial_state(manifest: &Manifest, pid: i32, extra_args: &[String], detached: bool) -> ModuleState {
    let now = now_secs();
    let mut argv = manifest.command.clone();
    argv.extend(extra_args.iter().cloned());
    ModuleState {
        name: manifest.name.clone(),
        pid,
        status: "running".to_string(),
        started: now,
        heartbeat: now,
        exit_code: None,
        command: argv.join(" "),
        registry: "local".to_string(),
        detached,
    }
}

/// Start autonomiczny w tle: proces odłączony od terminala (stdin
/// /dev/null, wyjście do logu), stan lokalny + rejestracja SWAPSRV
/// (albo lokalna). Zwraca stan i powód ewentualnego fallbacku.
pub fn start_detached(
    manifest: &Manifest,
    extra_args: &[String],
    dir: &Path,
    client: &SwapClient,
) -> Result<(ModuleState, String), String> {
    if !manifest.autonomous {
        return Err(format!(
            "{}: manifest autonomous = false, uruchom ręcznie: {}",
            manifest.name,
            manifest.command.join(" ")
        ));
    }
    if let Some(state) = read_state(dir, &manifest.name) {
        if effective_status(Some(&state)) == "running" {
            return Err(format!(
                "{} już działa (pid {}), zatrzymaj: zlom wrapper stop {}",
                manifest.name, state.pid, manifest.name
            ));
        }
    }
    let child = spawn_module(manifest, extra_args, dir, client, false)?;
    let pid = child.id() as i32;
    // Uchwyt porzucamy świadomie: moduł ma przeżyć wrappera.
    // (Windows: rejestr uchwytów w sys, żeby stop/status działały.)
    crate::sys::register_child(child);
    let mut state = initial_state(manifest, pid, extra_args, true);
    let (source, reason) = register(client, dir, manifest, &state);
    state.registry = source.name().to_string();
    write_state(dir, &state)?;
    Ok((state, reason))
}

/// Tryb nadzorcy (`--foreground`): heartbeat co `heartbeat_secs`,
/// restart `on-failure` do `restart_max` razy, SIGINT/SIGTERM
/// nadzorcy kończy moduł (SIGTERM) i nadzorca zwraca 128+sygnał.
/// Zwraca kod wyjścia modułu (albo 128+sygnał przy zatrzymaniu).
pub fn supervise(
    manifest: &Manifest,
    extra_args: &[String],
    dir: &Path,
    client: &SwapClient,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    crate::sys::install_trap_handler(crate::sys::SIGINT);
    crate::sys::install_trap_handler(crate::sys::SIGTERM);
    let _ = crate::sys::take_trap_pending();
    let mut restarts = 0u32;
    loop {
        let mut child = match spawn_module(manifest, extra_args, dir, client, true) {
            Ok(child) => child,
            Err(e) => {
                let _ = writeln!(err, "zlom wrapper: {e}");
                return 1;
            }
        };
        let pid = child.id() as i32;
        let mut state = initial_state(manifest, pid, extra_args, false);
        let (source, reason) = register(client, dir, manifest, &state);
        state.registry = source.name().to_string();
        if !reason.is_empty() {
            let _ = writeln!(
                err,
                "zlom wrapper: rejestracja lokalna ({reason})"
            );
        }
        let _ = write_state(dir, &state);
        let _ = writeln!(
            out,
            "{} działa (pid {pid}, rejestracja: {})",
            manifest.name, state.registry
        );
        let mut last_heartbeat = std::time::Instant::now();
        let mut stopping_signal: Option<i32> = None;
        let exit_code = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status.code().unwrap_or(1),
                Ok(None) => {}
                Err(e) => {
                    let _ = writeln!(err, "zlom wrapper: wait {}: {e}", manifest.name);
                    break 1;
                }
            }
            if stopping_signal.is_none() {
                if let Some(sig) = crate::sys::pending_trap_signal() {
                    if sig == crate::sys::SIGINT || sig == crate::sys::SIGTERM {
                        stopping_signal = Some(sig);
                        let _ = crate::sys::take_trap_pending();
                        let _ = crate::sys::kill(pid, crate::sys::SIGTERM);
                    }
                }
            }
            if last_heartbeat.elapsed() >= Duration::from_secs(manifest.heartbeat_secs) {
                last_heartbeat = std::time::Instant::now();
                state.heartbeat = now_secs();
                let (source, _) = register(client, dir, manifest, &state);
                state.registry = source.name().to_string();
                let _ = write_state(dir, &state);
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        state.status = if stopping_signal.is_some() {
            "stopped".to_string()
        } else {
            "exited".to_string()
        };
        state.exit_code = Some(exit_code);
        state.heartbeat = now_secs();
        let (source, _) = register(client, dir, manifest, &state);
        state.registry = source.name().to_string();
        let _ = write_state(dir, &state);
        if let Some(sig) = stopping_signal {
            return 128 + sig;
        }
        let should_restart = manifest.restart == "on-failure"
            && exit_code != 0
            && restarts < manifest.restart_max;
        if !should_restart {
            return exit_code;
        }
        restarts += 1;
        let _ = writeln!(
            err,
            "zlom wrapper: {} zakończył się kodem {exit_code}, restart {restarts}/{}",
            manifest.name, manifest.restart_max
        );
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Stop: SIGTERM, czekanie do `timeout`, opcjonalnie SIGKILL
/// (`--force`). Idempotentny: niedziałający moduł to sukces
/// z komunikatem. Aktualizuje stan i rejestrację na `stopped`.
pub fn stop_module(
    manifest: &Manifest,
    dir: &Path,
    client: &SwapClient,
    force: bool,
    timeout: Duration,
) -> Result<String, String> {
    let Some(mut state) = read_state(dir, &manifest.name) else {
        return Ok(format!("{}: nie był uruchamiany przez wrapper", manifest.name));
    };
    if effective_status(Some(&state)) != "running" {
        state.status = "stopped".to_string();
        state.heartbeat = now_secs();
        let (source, _) = register(client, dir, manifest, &state);
        state.registry = source.name().to_string();
        write_state(dir, &state)?;
        return Ok(format!("{}: już nie działa", manifest.name));
    }
    let pid = state.pid;
    signal_module(&state, crate::sys::SIGTERM)
        .map_err(|errno| format!("{}: SIGTERM pid {pid}: errno {errno}", manifest.name))?;
    let deadline = std::time::Instant::now() + timeout;
    while pid_alive(pid) && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut note = String::new();
    if pid_alive(pid) {
        if force {
            signal_module(&state, crate::sys::SIGKILL).map_err(|errno| {
                format!("{}: SIGKILL pid {pid}: errno {errno}", manifest.name)
            })?;
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            while pid_alive(pid) && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(50));
            }
            note = " (SIGKILL)".to_string();
        }
        if pid_alive(pid) {
            return Err(format!(
                "{}: pid {pid} nadal działa po SIGTERM (spróbuj --force)",
                manifest.name
            ));
        }
    }
    state.status = "stopped".to_string();
    state.heartbeat = now_secs();
    let (source, _) = register(client, dir, manifest, &state);
    state.registry = source.name().to_string();
    write_state(dir, &state)?;
    Ok(format!(
        "{}: zatrzymany (pid {pid}){note}, rejestracja: {}",
        manifest.name, state.registry
    ))
}

// ---------------------------------------------------------------------------
// CLI: zlom wrapper ...
// ---------------------------------------------------------------------------

const HELP: &str = "\
zlom wrapper — autonomiczne moduły programów ZLOM przez SWAPSRV

Użycie:
  zlom wrapper [--server URL] [--state-dir KATALOG]
               [--manifest-dir KATALOG] <komenda> [argumenty]

Komendy:
  list [--json]                 moduły z manifestów Programs/wrappers/*.rdza
                                (+ ~/.zlom/wrappers, $ZLOM_WRAPPER_DIR)
                                i znane programy; binarka, status, pid
  run <moduł> [--foreground] [-- argumenty...]
                                start autonomiczny w tle (log w katalogu
                                stanu); --foreground = nadzorca z heartbeatem
                                i restartem wg manifestu
  status [<moduł>] [--json]     status z pliku stanu + żywy pid
  stop <moduł> [--force]        SIGTERM (czekanie 5 s), --force dokłada SIGKILL
  restart <moduł> [-- argumenty...]
  discover [--json]             rejestracje z SWAPSRV (wrapper-<moduł>)
                                scalone z lokalnymi; heartbeat i status
  heartbeat <moduł>             jednorazowy heartbeat działającego modułu
  publish <temat> <tekst...> [--from NAZWA]
                                wiadomość IPC (ostatnia na temat)
  subscribe <temat> [--raw] [--follow] [--interval SEK]
                                odczyt wiadomości IPC; --follow = polling
                                do Ctrl-C, wypisuje tylko zmiany
  --help, -h                    ta pomoc

SWAPSRV: adres SWAPSRV_URL albo --server (domyślnie http://127.0.0.1:7421),
token wyłącznie SWAPSRV_TOKEN. Rejestracja/heartbeat/IPC to artefakty
wrapper-<moduł> i wrapper-ipc-<temat> (put/get, wersja protokołu 0.1.0).
Gdy SWAPSRV niedostępny albo upload wyłączony, wrapper działa lokalnie
(~/.zlom/wrappers-state) i mówi o tym wprost; start modułu od SWAPSRV
nie zależy. Moduł dostaje ZLOM_WRAPPER=1, ZLOM_WRAPPER_MODULE,
ZLOM_WRAPPER_STATE, SWAPSRV_URL (token dziedziczony ze środowiska).
Manifest: docs/wrappers.md.";

fn json_escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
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
    out
}

struct Cli {
    server: Option<String>,
    state_dir: Option<PathBuf>,
    manifest_dirs: Vec<PathBuf>,
    rest: Vec<String>,
}

fn parse_cli(args: &[String]) -> Result<Cli, String> {
    let mut cli = Cli {
        server: None,
        state_dir: None,
        manifest_dirs: Vec::new(),
        rest: Vec::new(),
    };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--server" => {
                i += 1;
                cli.server = Some(
                    args.get(i)
                        .cloned()
                        .ok_or_else(|| "--server wymaga URL".to_string())?,
                );
            }
            "--state-dir" => {
                i += 1;
                cli.state_dir = Some(PathBuf::from(
                    args.get(i)
                        .cloned()
                        .ok_or_else(|| "--state-dir wymaga katalogu".to_string())?,
                ));
            }
            "--manifest-dir" => {
                i += 1;
                cli.manifest_dirs.push(PathBuf::from(
                    args.get(i)
                        .cloned()
                        .ok_or_else(|| "--manifest-dir wymaga katalogu".to_string())?,
                ));
            }
            _ => {
                cli.rest.extend(args[i..].iter().cloned());
                break;
            }
        }
        i += 1;
    }
    Ok(cli)
}

fn split_dashdash(args: &[String]) -> (Vec<String>, Vec<String>) {
    match args.iter().position(|a| a == "--") {
        Some(pos) => (args[..pos].to_vec(), args[pos + 1..].to_vec()),
        None => (args.to_vec(), Vec::new()),
    }
}

fn lookup_module<'a>(
    manifests: &'a [Manifest],
    name: Option<&String>,
    err: &mut dyn Write,
) -> Result<&'a Manifest, i32> {
    let Some(name) = name else {
        let _ = writeln!(err, "zlom wrapper: brak nazwy modułu\n{HELP}");
        return Err(2);
    };
    find_manifest(manifests, name).ok_or_else(|| {
        let _ = writeln!(
            err,
            "zlom wrapper: nieznany moduł {name:?} (zlom wrapper list)"
        );
        1
    })
}

pub fn run_cli(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let cli = match parse_cli(args) {
        Ok(cli) => cli,
        Err(e) => {
            let _ = writeln!(err, "zlom wrapper: {e}\n{HELP}");
            return 2;
        }
    };
    let Some(cmd) = cli.rest.first().map(|s| s.as_str()) else {
        let _ = writeln!(out, "{HELP}");
        return 0;
    };
    if matches!(cmd, "--help" | "-h" | "help") {
        let _ = writeln!(out, "{HELP}");
        return 0;
    }
    let client = match SwapClient::from_env(cli.server.as_deref()) {
        Ok(client) => client,
        Err(e) => {
            let _ = writeln!(err, "zlom wrapper: {e}");
            return 2;
        }
    };
    let dir = state_dir(cli.state_dir.as_deref());
    let (manifests, warnings) = load_manifests(&manifest_dirs(&cli.manifest_dirs));
    for warning in &warnings {
        let _ = writeln!(err, "zlom wrapper: pomijam manifest: {warning}");
    }
    let args = &cli.rest[1..];

    match cmd {
        "list" => {
            let json = args.iter().any(|a| a == "--json");
            if json {
                let items: Vec<String> = manifests
                    .iter()
                    .map(|m| {
                        let state = read_state(&dir, &m.name);
                        format!(
                            "{{\"name\":\"{}\",\"version\":\"{}\",\"description\":\"{}\",\
                             \"binary\":{},\"status\":\"{}\",\"pid\":{},\"autonomous\":{},\
                             \"capabilities\":[{}],\"publish\":[{}],\"subscribe\":[{}]}}",
                            json_escape(&m.name),
                            json_escape(&m.version),
                            json_escape(&m.description),
                            resolve_program(m)
                                .map(|p| format!("\"{}\"", json_escape(&p.display().to_string())))
                                .unwrap_or_else(|| "null".to_string()),
                            effective_status(state.as_ref()),
                            state.as_ref().map(|s| s.pid.to_string()).unwrap_or_else(|| "null".into()),
                            m.autonomous,
                            m.capabilities
                                .iter()
                                .map(|c| format!("\"{}\"", json_escape(c)))
                                .collect::<Vec<_>>()
                                .join(","),
                            m.publish
                                .iter()
                                .map(|c| format!("\"{}\"", json_escape(c)))
                                .collect::<Vec<_>>()
                                .join(","),
                            m.subscribe
                                .iter()
                                .map(|c| format!("\"{}\"", json_escape(c)))
                                .collect::<Vec<_>>()
                                .join(","),
                        )
                    })
                    .collect();
                let _ = writeln!(out, "{{\"modules\":[{}]}}", items.join(","));
            } else {
                for m in &manifests {
                    let state = read_state(&dir, &m.name);
                    let status = effective_status(state.as_ref());
                    let pid = state
                        .as_ref()
                        .filter(|_| status == "running")
                        .map(|s| format!(" pid {}", s.pid))
                        .unwrap_or_default();
                    let binary = resolve_program(m)
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| format!("brak binarki {}", m.command[0]));
                    let _ = writeln!(
                        out,
                        "{:<12} {:<8} {:<10}{}  {}  [{}]",
                        m.name, m.version, status, pid, m.description, binary
                    );
                }
            }
            0
        }
        "run" | "restart" => {
            let (head, extra) = split_dashdash(args);
            let foreground = head.iter().any(|a| a == "--foreground" || a == "-f");
            let name = head.iter().find(|a| !a.starts_with('-'));
            let manifest = match lookup_module(&manifests, name, err) {
                Ok(m) => m.clone(),
                Err(code) => return code,
            };
            if cmd == "restart" {
                match stop_module(&manifest, &dir, &client, false, Duration::from_secs(5)) {
                    Ok(msg) => {
                        let _ = writeln!(out, "{msg}");
                    }
                    Err(e) => {
                        let _ = writeln!(err, "zlom wrapper: {e}");
                        return 1;
                    }
                }
            }
            if foreground {
                supervise(&manifest, &extra, &dir, &client, out, err)
            } else {
                match start_detached(&manifest, &extra, &dir, &client) {
                    Ok((state, reason)) => {
                        let _ = writeln!(
                            out,
                            "{} działa autonomicznie (pid {}, rejestracja: {}, log: {})",
                            manifest.name,
                            state.pid,
                            state.registry,
                            log_path(&dir, &manifest.name).display()
                        );
                        if !reason.is_empty() {
                            let _ = writeln!(
                                err,
                                "zlom wrapper: SWAPSRV niedostępny, rejestracja lokalna ({reason})"
                            );
                        }
                        0
                    }
                    Err(e) => {
                        let _ = writeln!(err, "zlom wrapper: {e}");
                        1
                    }
                }
            }
        }
        "status" => {
            let json = args.iter().any(|a| a == "--json");
            let only = args.iter().find(|a| !a.starts_with('-'));
            let selected: Vec<&Manifest> = match only {
                Some(name) => match lookup_module(&manifests, Some(name), err) {
                    Ok(m) => vec![m],
                    Err(code) => return code,
                },
                None => manifests.iter().collect(),
            };
            if json {
                let items: Vec<String> = selected
                    .iter()
                    .map(|m| {
                        let state = read_state(&dir, &m.name);
                        format!(
                            "{{\"name\":\"{}\",\"status\":\"{}\",\"pid\":{},\"started\":{},\
                             \"heartbeat\":{},\"heartbeat_age_secs\":{},\"exit_code\":{},\
                             \"registry\":\"{}\",\"command\":\"{}\"}}",
                            json_escape(&m.name),
                            effective_status(state.as_ref()),
                            state.as_ref().map(|s| s.pid.to_string()).unwrap_or_else(|| "null".into()),
                            state.as_ref().map(|s| s.started.to_string()).unwrap_or_else(|| "null".into()),
                            state.as_ref().map(|s| s.heartbeat.to_string()).unwrap_or_else(|| "null".into()),
                            state
                                .as_ref()
                                .map(|s| now_secs().saturating_sub(s.heartbeat).to_string())
                                .unwrap_or_else(|| "null".into()),
                            state
                                .as_ref()
                                .and_then(|s| s.exit_code)
                                .map(|c| c.to_string())
                                .unwrap_or_else(|| "null".into()),
                            state.as_ref().map(|s| s.registry.as_str()).unwrap_or(""),
                            json_escape(state.as_ref().map(|s| s.command.as_str()).unwrap_or("")),
                        )
                    })
                    .collect();
                let _ = writeln!(out, "{{\"modules\":[{}]}}", items.join(","));
            } else {
                for m in selected {
                    let state = read_state(&dir, &m.name);
                    let status = effective_status(state.as_ref());
                    match &state {
                        Some(s) => {
                            let _ = writeln!(
                                out,
                                "{:<12} {:<10} pid {:<7} heartbeat {} s temu, rejestracja: {}{}",
                                m.name,
                                status,
                                s.pid,
                                now_secs().saturating_sub(s.heartbeat),
                                s.registry,
                                s.exit_code
                                    .map(|c| format!(", kod wyjścia {c}"))
                                    .unwrap_or_default()
                            );
                        }
                        None => {
                            let _ = writeln!(out, "{:<12} {:<10}", m.name, status);
                        }
                    }
                }
            }
            0
        }
        "stop" => {
            let force = args.iter().any(|a| a == "--force");
            let name = args.iter().find(|a| !a.starts_with('-'));
            let manifest = match lookup_module(&manifests, name, err) {
                Ok(m) => m.clone(),
                Err(code) => return code,
            };
            match stop_module(&manifest, &dir, &client, force, Duration::from_secs(5)) {
                Ok(msg) => {
                    let _ = writeln!(out, "{msg}");
                    0
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom wrapper: {e}");
                    1
                }
            }
        }
        "heartbeat" => {
            let name = args.iter().find(|a| !a.starts_with('-'));
            let manifest = match lookup_module(&manifests, name, err) {
                Ok(m) => m.clone(),
                Err(code) => return code,
            };
            let Some(mut state) = read_state(&dir, &manifest.name) else {
                let _ = writeln!(
                    err,
                    "zlom wrapper: {} nie był uruchamiany przez wrapper",
                    manifest.name
                );
                return 1;
            };
            if effective_status(Some(&state)) != "running" {
                let _ = writeln!(
                    err,
                    "zlom wrapper: {} nie działa (status {})",
                    manifest.name,
                    effective_status(Some(&state))
                );
                return 1;
            }
            state.heartbeat = now_secs();
            let (source, reason) = register(&client, &dir, &manifest, &state);
            state.registry = source.name().to_string();
            if let Err(e) = write_state(&dir, &state) {
                let _ = writeln!(err, "zlom wrapper: {e}");
                return 1;
            }
            let _ = writeln!(
                out,
                "{}: heartbeat zapisany ({}){}",
                manifest.name,
                source.name(),
                if reason.is_empty() {
                    String::new()
                } else {
                    format!(" — {reason}")
                }
            );
            0
        }
        "discover" => {
            let json = args.iter().any(|a| a == "--json");
            let (regs, server_error) = discover(&client, &dir);
            if let Some(e) = &server_error {
                let _ = writeln!(
                    err,
                    "zlom wrapper: SWAPSRV niedostępny, tylko rejestracje lokalne ({e})"
                );
            }
            if json {
                let items: Vec<String> = regs
                    .iter()
                    .map(|r| {
                        format!(
                            "{{\"name\":\"{}\",\"version\":\"{}\",\"status\":\"{}\",\"pid\":{},\
                             \"heartbeat_age_secs\":{},\"source\":\"{}\",\"host\":\"{}\",\
                             \"capabilities\":[{}]}}",
                            json_escape(&r.name),
                            json_escape(&r.version),
                            json_escape(&r.status),
                            r.pid,
                            now_secs().saturating_sub(r.heartbeat),
                            r.source.name(),
                            json_escape(&r.host),
                            r.capabilities
                                .iter()
                                .map(|c| format!("\"{}\"", json_escape(c)))
                                .collect::<Vec<_>>()
                                .join(","),
                        )
                    })
                    .collect();
                let _ = writeln!(out, "{{\"registrations\":[{}]}}", items.join(","));
            } else if regs.is_empty() {
                let _ = writeln!(out, "brak rejestracji (uruchom moduł: zlom wrapper run <moduł>)");
            } else {
                for r in &regs {
                    let _ = writeln!(
                        out,
                        "{:<12} {:<8} {:<9} pid {:<7} heartbeat {} s temu [{}]{}",
                        r.name,
                        r.version,
                        r.status,
                        r.pid,
                        now_secs().saturating_sub(r.heartbeat),
                        r.source.name(),
                        if r.host.is_empty() {
                            String::new()
                        } else {
                            format!(" host {}", r.host)
                        }
                    );
                }
            }
            0
        }
        "publish" => {
            let mut from = std::env::var("ZLOM_WRAPPER_MODULE")
                .unwrap_or_else(|_| "zlom".to_string());
            let mut pos: Vec<String> = Vec::new();
            let mut i = 0;
            while i < args.len() {
                if args[i] == "--from" {
                    i += 1;
                    match args.get(i) {
                        Some(v) => from = v.clone(),
                        None => {
                            let _ = writeln!(err, "zlom wrapper: --from wymaga nazwy");
                            return 2;
                        }
                    }
                } else {
                    pos.push(args[i].clone());
                }
                i += 1;
            }
            if pos.len() < 2 {
                let _ = writeln!(err, "zlom wrapper: usage: publish <temat> <tekst...>");
                return 2;
            }
            let payload = pos[1..].join(" ");
            match publish(&client, &dir, &pos[0], &from, &payload) {
                Ok((source, reason)) => {
                    let _ = writeln!(
                        out,
                        "opublikowano na {} ({}){}",
                        pos[0],
                        source.name(),
                        if reason.is_empty() {
                            String::new()
                        } else {
                            format!(" — SWAPSRV niedostępny: {reason}")
                        }
                    );
                    0
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom wrapper: {e}");
                    1
                }
            }
        }
        "subscribe" => {
            let raw = args.iter().any(|a| a == "--raw");
            let follow = args.iter().any(|a| a == "--follow");
            let mut interval = 2u64;
            let mut topic: Option<String> = None;
            let mut i = 0;
            while i < args.len() {
                match args[i].as_str() {
                    "--interval" => {
                        i += 1;
                        interval = args
                            .get(i)
                            .and_then(|v| v.parse().ok())
                            .filter(|n| (1..=60).contains(n))
                            .unwrap_or(2);
                    }
                    "--raw" | "--follow" => {}
                    other if topic.is_none() => topic = Some(other.to_string()),
                    other => {
                        let _ = writeln!(err, "zlom wrapper: nieznany argument {other:?}");
                        return 2;
                    }
                }
                i += 1;
            }
            let Some(topic) = topic else {
                let _ = writeln!(err, "zlom wrapper: usage: subscribe <temat> [--raw] [--follow]");
                return 2;
            };
            if !valid_topic(&topic) {
                let _ = writeln!(err, "zlom wrapper: nieprawidłowy temat {topic:?}");
                return 2;
            }
            crate::sys::install_trap_handler(crate::sys::SIGINT);
            let _ = crate::sys::take_trap_pending();
            let mut last_sha = String::new();
            loop {
                match subscribe_once(&client, &dir, &topic) {
                    Ok(Some(msg)) => {
                        let sha = crate::backup::sha256_hex(
                            format!("{}:{}:{}", msg.ts, msg.from, msg.payload).as_bytes(),
                        );
                        if sha != last_sha {
                            last_sha = sha;
                            if raw {
                                let _ = writeln!(out, "{}", msg.payload);
                            } else {
                                let _ = writeln!(
                                    out,
                                    "[{}] {} ({} s temu, {}): {}",
                                    msg.topic,
                                    msg.from,
                                    now_secs().saturating_sub(msg.ts),
                                    msg.source.name(),
                                    msg.payload
                                );
                            }
                            let _ = out.flush();
                        }
                    }
                    Ok(None) => {
                        if !follow {
                            let _ = writeln!(
                                err,
                                "zlom wrapper: brak wiadomości na temacie {topic}"
                            );
                            return 1;
                        }
                    }
                    Err(e) => {
                        let _ = writeln!(err, "zlom wrapper: {e}");
                        return 1;
                    }
                }
                if !follow {
                    return 0;
                }
                // Polling z przerwą na Ctrl-C (trap ustawia bit).
                for _ in 0..interval * 10 {
                    if crate::sys::pending_trap_signal() == Some(crate::sys::SIGINT) {
                        let _ = crate::sys::take_trap_pending();
                        return 130;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
        other => {
            let _ = writeln!(err, "zlom wrapper: nieznana komenda {other:?}\n{HELP}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "zlom-wrapper-test-{tag}-{}-{}",
            std::process::id(),
            now_secs()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn dead_client() -> SwapClient {
        // Port 1 na localhost: nikt tam nie słucha, connect odrzuca od razu.
        SwapClient::new("http://127.0.0.1:1", None).unwrap()
    }

    #[test]
    fn manifest_parse_and_validation() {
        let text = r#"
            wrapper {
                name = "zlom-db"
                version = "0.1.0"
                description = "baza"
                command = ["zlom-db", "serve"]
                capabilities = ["kv"]
                publish = ["zlom-db.events"]
                autonomous = true
                restart = "on-failure"
                heartbeat_secs = 10
            }
            env { ZLOM_DB_PATH = "/tmp/db.rdza" }
        "#;
        let m = parse_manifest(text, Path::new("zlom-db.rdza")).unwrap();
        assert_eq!(m.command, vec!["zlom-db", "serve"]);
        assert_eq!(m.registry_module(), "wrapper-zlom-db");
        assert_eq!(m.env, vec![("ZLOM_DB_PATH".into(), "/tmp/db.rdza".into())]);

        // Zła nazwa, zły restart, zły temat, env z tokenem: jawne błędy.
        for bad in [
            "wrapper { name = \"../evil\" }",
            "wrapper { name = \"ok\" restart = \"always\" }",
            "wrapper { name = \"ok\" publish = [\"Zły Temat\"] }",
            "wrapper { name = \"ok\" } env { SWAPSRV_TOKEN = \"x\" }",
            "wrapper { name = \"ok\" heartbeat_secs = 0 }",
            "inny { name = \"ok\" }",
        ] {
            assert!(parse_manifest(bad, Path::new("x.rdza")).is_err(), "{bad}");
        }
    }

    #[test]
    fn shipped_manifests_parse() {
        // Manifesty z repo: Programs/wrappers/*.rdza względem crate'a zlom.
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../wrappers");
        let (manifests, warnings) = load_manifests(&[dir]);
        assert!(warnings.is_empty(), "{warnings:?}");
        for name in KNOWN_MODULES {
            let m = find_manifest(&manifests, name).expect(name);
            assert_eq!(m.command[0], name);
            assert!(!m.source.as_os_str().is_empty(), "{name} z pliku, nie builtin");
            assert!(!m.capabilities.is_empty(), "{name} capabilities");
        }
    }

    #[test]
    fn topic_and_ipc_module_names() {
        assert!(valid_topic("zlom-db.events"));
        assert!(!valid_topic("../etc"));
        assert!(!valid_topic("a..b"));
        assert!(!valid_topic("Duże.Litery"));
        assert_eq!(ipc_module("zlom-db.events"), "wrapper-ipc-zlom-db_events");
    }

    #[test]
    fn state_and_registration_roundtrip() {
        let dir = temp_dir("state");
        let manifest = Manifest::builtin("zlom-proc");
        let state = ModuleState {
            name: "zlom-proc".into(),
            pid: 4242,
            status: "running".into(),
            started: 100,
            heartbeat: 200,
            exit_code: None,
            command: "zlom-proc \"a b\"".into(),
            registry: "local".into(),
            detached: true,
        };
        write_state(&dir, &state).unwrap();
        assert_eq!(read_state(&dir, "zlom-proc").unwrap(), state);
        // Martwy pid + status running = stale, nie running.
        assert_eq!(effective_status(Some(&state)), "stale");
        assert_eq!(effective_status(None), "never-run");

        let reg_text = render_registration(&manifest, &state);
        // Treść rejestracji musi przejść walidację rdza-package SWAPSRV.
        crate::format::parse(&reg_text).unwrap();
        let reg = parse_registration(&reg_text, Source::Local).unwrap();
        assert_eq!(reg.name, "zlom-proc");
        assert_eq!(reg.pid, 4242);
        assert_eq!(reg.heartbeat, 200);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_fallback_register_publish_subscribe_discover() {
        let dir = temp_dir("fallback");
        let client = dead_client();
        let manifest = Manifest::builtin("zlom-ai");
        let state = initial_state(&manifest, 123, &[], true);
        let (source, reason) = register(&client, &dir, &manifest, &state);
        assert_eq!(source, Source::Local);
        assert!(!reason.is_empty());

        let (source, _) = publish(&client, &dir, "zlom-ai.ask", "test", "cześć\nświecie").unwrap();
        assert_eq!(source, Source::Local);
        let msg = subscribe_once(&client, &dir, "zlom-ai.ask")
            .unwrap()
            .unwrap();
        assert_eq!(msg.payload, "cześć\nświecie");
        assert_eq!(msg.from, "test");
        assert_eq!(msg.source, Source::Local);
        assert!(subscribe_once(&client, &dir, "zlom-ai.brak").unwrap().is_none());
        assert!(publish(&client, &dir, "zły temat", "x", "y").is_err());
        assert!(publish(&client, &dir, "ok.temat", "x", "a\u{1}b").is_err());

        let (regs, err) = discover(&client, &dir);
        assert!(err.is_some(), "SWAPSRV martwy = jawny powód");
        assert_eq!(regs.len(), 1);
        assert_eq!(regs[0].name, "zlom-ai");
        assert_eq!(regs[0].source, Source::Local);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Mini-SWAPSRV na potrzeby testu: zapisuje żądania, odpowiada
    /// z mapy (metoda+ścieżka -> status+treść). Prawdziwy protokół
    /// artefaktów, bez zależności od binarki swapsrv.
    fn mock_swapsrv(
        responses: Vec<(String, u16, String)>,
    ) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_thread = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                if reader.read_line(&mut request_line).is_err() {
                    continue;
                }
                let mut content_length = 0usize;
                let mut headers = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        content_length = v.trim().parse().unwrap_or(0);
                    }
                    headers.push_str(&line);
                }
                let mut body = vec![0u8; content_length];
                let _ = reader.read_exact(&mut body);
                let key = request_line
                    .split_whitespace()
                    .take(2)
                    .collect::<Vec<_>>()
                    .join(" ");
                seen_thread.lock().unwrap().push(format!(
                    "{key}\n{headers}{}",
                    String::from_utf8_lossy(&body)
                ));
                let (status, text) = responses
                    .iter()
                    .find(|(k, _, _)| *k == key)
                    .map(|(_, s, t)| (*s, t.clone()))
                    .unwrap_or((404, "no such module\n".to_string()));
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                    text.len()
                );
            }
        });
        (format!("http://{addr}"), seen)
    }

    #[test]
    fn swapsrv_register_publish_subscribe_discover() {
        let registration = render_registration(
            &Manifest::builtin("zlom-db"),
            &initial_state(&Manifest::builtin("zlom-db"), 777, &[], true),
        );
        let message = render_message("zlom-db.events", "zlom-db", 123, "gotowa");
        let list_json = "{\"server\":\"swapsrv\",\"modules\":[\
            {\"name\":\"wrapper-zlom-db\",\"versions\":[]},\
            {\"name\":\"wrapper-ipc-zlom-db_events\",\"versions\":[]},\
            {\"name\":\"przyklad\",\"versions\":[]}]}"
            .to_string();
        let (server, seen) = mock_swapsrv(vec![
            (
                "PUT /module/wrapper-zlom-db/0.1.0/registration.rdza".into(),
                201,
                "created\n".into(),
            ),
            (
                "PUT /module/wrapper-ipc-zlom-db_events/0.1.0/message.rdza".into(),
                201,
                "created\n".into(),
            ),
            (
                "GET /module/wrapper-ipc-zlom-db_events/0.1.0".into(),
                200,
                message,
            ),
            ("GET /".into(), 200, list_json),
            (
                "GET /module/wrapper-zlom-db/0.1.0".into(),
                200,
                registration,
            ),
        ]);
        let client = SwapClient::new(&server, Some("test-token-123456".into())).unwrap();
        let dir = temp_dir("swapsrv");
        let manifest = Manifest::builtin("zlom-db");
        let state = initial_state(&manifest, 777, &[], true);

        let (source, reason) = register(&client, &dir, &manifest, &state);
        assert_eq!(source, Source::SwapSrv, "{reason}");
        let (source, _) = publish(&client, &dir, "zlom-db.events", "zlom-db", "gotowa").unwrap();
        assert_eq!(source, Source::SwapSrv);
        let msg = subscribe_once(&client, &dir, "zlom-db.events")
            .unwrap()
            .unwrap();
        assert_eq!(msg.payload, "gotowa");
        assert_eq!(msg.source, Source::SwapSrv);

        let (regs, err) = discover(&client, &dir);
        assert!(err.is_none(), "{err:?}");
        assert_eq!(regs.len(), 1, "tylko wrapper-zlom-db, bez IPC i obcych");
        assert_eq!(regs[0].pid, 777);
        assert_eq!(regs[0].source, Source::SwapSrv);

        // Token i nagłówki artefaktu poszły do serwera.
        let seen = seen.lock().unwrap().join("\n---\n");
        assert!(seen.contains("Authorization: Bearer test-token-123456"), "{seen}");
        assert!(seen.contains("X-Force: 1"), "{seen}");
        assert!(seen.contains("X-Artifact-Kind: rdza-package"), "{seen}");
        assert!(seen.contains("X-Sha256: "), "{seen}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn swapsrv_upload_disabled_falls_back_local() {
        let (server, _seen) = mock_swapsrv(vec![(
            "PUT /module/wrapper-zlom-usb/0.1.0/registration.rdza".into(),
            403,
            "upload disabled: start with --allow-upload\n".into(),
        )]);
        let client = SwapClient::new(&server, None).unwrap();
        let dir = temp_dir("403");
        let manifest = Manifest::builtin("zlom-usb");
        let state = initial_state(&manifest, 55, &[], true);
        let (source, reason) = register(&client, &dir, &manifest, &state);
        assert_eq!(source, Source::Local);
        assert!(reason.contains("403"), "{reason}");
        assert!(local_registry_path(&dir, "zlom-usb").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn start_and_stop_detached_module() {
        let dir = temp_dir("run");
        let client = dead_client();
        let mut manifest = Manifest::builtin("zlom-proc");
        manifest.command = vec!["/bin/sh".into(), "-c".into(), "sleep 30".into()];
        let (state, reason) = start_detached(&manifest, &[], &dir, &client).unwrap();
        assert_eq!(state.registry, "local");
        assert!(!reason.is_empty(), "martwy SWAPSRV = fallback z powodem");
        assert!(pid_alive(state.pid));
        assert_eq!(
            effective_status(read_state(&dir, "zlom-proc").as_ref()),
            "running"
        );
        // Drugi start tego samego modułu: jawny błąd, nie duplikat.
        assert!(start_detached(&manifest, &[], &dir, &client).is_err());

        let msg = stop_module(&manifest, &dir, &client, false, Duration::from_secs(5)).unwrap();
        assert!(msg.contains("zatrzymany"), "{msg}");
        assert!(!pid_alive(state.pid));
        assert_eq!(
            effective_status(read_state(&dir, "zlom-proc").as_ref()),
            "stopped"
        );
        // Stop jest idempotentny.
        assert!(stop_module(&manifest, &dir, &client, false, Duration::from_secs(1)).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn supervise_exit_code_and_state() {
        let dir = temp_dir("supervise");
        let client = dead_client();
        let mut manifest = Manifest::builtin("zlom-dev");
        manifest.command = vec!["/bin/sh".into(), "-c".into(), "exit 7".into()];
        manifest.heartbeat_secs = 1;
        let mut out: Vec<u8> = Vec::new();
        let mut err: Vec<u8> = Vec::new();
        let code = supervise(&manifest, &[], &dir, &client, &mut out, &mut err);
        assert_eq!(code, 7);
        let state = read_state(&dir, "zlom-dev").unwrap();
        assert_eq!(state.status, "exited");
        assert_eq!(state.exit_code, Some(7));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_list_status_publish_subscribe_local() {
        let dir = temp_dir("cli");
        let state = dir.join("state");
        let base = vec![
            "--server".to_string(),
            "http://127.0.0.1:1".to_string(),
            "--state-dir".to_string(),
            state.display().to_string(),
            "--manifest-dir".to_string(),
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../wrappers")
                .display()
                .to_string(),
        ];
        let run = |extra: &[&str]| {
            let mut argv = base.clone();
            argv.extend(extra.iter().map(|s| s.to_string()));
            let mut out: Vec<u8> = Vec::new();
            let mut err: Vec<u8> = Vec::new();
            let code = run_cli(&argv, &mut out, &mut err);
            (
                code,
                String::from_utf8_lossy(&out).into_owned(),
                String::from_utf8_lossy(&err).into_owned(),
            )
        };
        let (code, out, _) = run(&["list"]);
        assert_eq!(code, 0);
        for name in KNOWN_MODULES {
            assert!(out.contains(name), "{name} w list:\n{out}");
        }
        let (code, out, _) = run(&["list", "--json"]);
        assert_eq!(code, 0);
        assert!(out.contains("\"name\":\"zlom-usb\""), "{out}");
        let (code, out, _) = run(&["status", "zlom-edit"]);
        assert_eq!(code, 0);
        assert!(out.contains("never-run"), "{out}");
        let (code, _, _) = run(&["publish", "zlom-edit.events", "otwarto", "plik"]);
        assert_eq!(code, 0);
        let (code, out, _) = run(&["subscribe", "zlom-edit.events", "--raw"]);
        assert_eq!(code, 0);
        assert_eq!(out.trim(), "otwarto plik");
        let (code, _, _) = run(&["run", "nie-ma-takiego"]);
        assert_eq!(code, 1);
        let (code, _, _) = run(&["bogus"]);
        assert_eq!(code, 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

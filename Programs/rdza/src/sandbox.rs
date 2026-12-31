//! Wybór sandboxa użytkownika dla skryptów maintainerów i buildów.
//!
//! Trzy tryby, jawnie wybierane flagą `--sandbox=full|limits|off`,
//! zmienną `RDZA_SANDBOX` albo configiem `~/.rdza/config.rdza`:
//!
//! ```text
//! sandbox {
//!     mode = "limits"
//! }
//! ```
//!
//! - `full` — Linux: bubblewrap (`bwrap`): namespace user/mount/pid/
//!   net/ipc/uts/cgroup (`--unshare-all`), korzeń tylko do odczytu,
//!   zapisywalny tylko katalog roboczy pakietu/projektu i `/tmp`,
//!   brak sieci, wyczyszczone środowisko (allowlista) oraz filtr
//!   seccomp (denylista wywołań administracyjnych) przekazany do
//!   bwrap. Gdy bwrap jest niedostępny, sonda się nie powiedzie albo
//!   architektura nie ma tabeli seccomp, polecenie **nie jest**
//!   uruchamiane w słabszym trybie — zwracany jest jasny błąd
//!   (nigdy cichy downgrade). Na macOS/Windows/Android (Termux)
//!   `full` jest niedostępny i kończy się błędem; w Termuxie
//!   namespace użytkownika jest zwykle zablokowany przez Androida,
//!   a bwrap nie ma w standardowych pakietach.
//! - `limits` (domyślny) — timeout z zabiciem całej grupy procesów,
//!   allowlista środowiska (bez odziedziczonych tokenów/sekretów)
//!   oraz, na Unixie, rlimity: CPU, rozmiar pliku, liczba deskryptorów
//!   i brak core dumpów. Bez namespace: proces widzi system plików
//!   użytkownika. Limit pamięci (RLIMIT_AS) celowo nie jest ustawiany:
//!   Termux/Android często go odrzuca, a buildy go przekraczają.
//! - `off` — jawny brak sandboxa: pełne środowisko, bez rlimitów
//!   i bez timeoutu sandboxa. Tylko na wyraźny wybór użytkownika.
//!
//! Moduł jest std-only, żeby dał się testować samym `rustc --test`.

use std::{
    env,
    ffi::OsString,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxMode {
    Full,
    Limits,
    Off,
}

impl SandboxMode {
    pub fn as_str(self) -> &'static str {
        match self {
            SandboxMode::Full => "full",
            SandboxMode::Limits => "limits",
            SandboxMode::Off => "off",
        }
    }
}

pub fn parse_mode(raw: &str) -> Result<SandboxMode, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "full" => Ok(SandboxMode::Full),
        "limits" | "limit" => Ok(SandboxMode::Limits),
        "off" | "none" => Ok(SandboxMode::Off),
        other => Err(format!(
            "invalid sandbox mode '{other}' (available: full, limits, off)"
        )),
    }
}

/// Wyciąga `--sandbox=MODE` / `--sandbox MODE` z argumentów (tylko
/// przed `--`, żeby argumenty programu użytkownika zostały nietknięte).
pub fn extract_flag(args: &[String]) -> Result<(Option<SandboxMode>, Vec<String>), String> {
    let mut mode = None;
    let mut rest = Vec::new();
    let mut i = 0;
    let mut literal = false;
    while i < args.len() {
        let arg = &args[i];
        if literal {
            rest.push(arg.clone());
        } else if arg == "--" {
            literal = true;
            rest.push(arg.clone());
        } else if let Some(value) = arg.strip_prefix("--sandbox=") {
            mode = Some(parse_mode(value)?);
        } else if arg == "--sandbox" {
            i += 1;
            let value = args.get(i).ok_or("--sandbox requires full|limits|off")?;
            mode = Some(parse_mode(value)?);
        } else {
            rest.push(arg.clone());
        }
        i += 1;
    }
    Ok((mode, rest))
}

fn config_path() -> Option<PathBuf> {
    if let Some(home) = env::var_os("RDZA_HOME") {
        return Some(PathBuf::from(home).join("config.rdza"));
    }
    env::var_os("HOME")
        .or_else(|| env::var_os("USERPROFILE"))
        .map(|home| PathBuf::from(home).join(".rdza").join("config.rdza"))
}

fn mode_from_config() -> Result<Option<SandboxMode>, String> {
    let Some(path) = config_path() else {
        return Ok(None);
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Ok(None);
    };
    if text.len() > 1024 * 1024 {
        return Err(format!("config {} is too large", path.display()));
    }
    let document =
        crate::format::parse(&text).map_err(|e| format!("invalid {}: {e}", path.display()))?;
    let raw = document
        .block("sandbox")
        .and_then(|block| block.get_str("mode"))
        .or_else(|| {
            document
                .block("rdza")
                .and_then(|block| block.get_str("sandbox"))
        });
    match raw {
        Some(raw) => parse_mode(raw).map(Some),
        None => Ok(None),
    }
}

/// Kolejność: flaga CLI > `RDZA_SANDBOX` > config > `limits`.
pub fn resolve_mode(cli: Option<SandboxMode>) -> Result<SandboxMode, String> {
    if let Some(mode) = cli {
        return Ok(mode);
    }
    if let Ok(raw) = env::var("RDZA_SANDBOX") {
        if !raw.trim().is_empty() {
            return parse_mode(&raw).map_err(|e| format!("RDZA_SANDBOX: {e}"));
        }
    }
    Ok(mode_from_config()?.unwrap_or(SandboxMode::Limits))
}

#[derive(Debug, Clone)]
pub struct SandboxSpec {
    pub mode: SandboxMode,
    pub timeout: Option<Duration>,
    /// Katalog zapisywalny w trybie full (pakiet/projekt).
    pub workdir: PathBuf,
    pub cpu_seconds: u64,
    pub max_file_bytes: u64,
    /// Ścieżka bwrap; `None` = szukaj w PATH. Pole istnieje też po to,
    /// żeby test mógł wymusić niedostępność trybu full.
    pub bwrap: Option<PathBuf>,
}

impl SandboxSpec {
    pub fn new(mode: SandboxMode, workdir: &Path, timeout: Option<Duration>) -> Self {
        Self {
            mode,
            timeout: if mode == SandboxMode::Off {
                None
            } else {
                timeout
            },
            workdir: workdir.to_path_buf(),
            cpu_seconds: timeout.map(|t| t.as_secs().max(1)).unwrap_or(3600),
            max_file_bytes: 4 * 1024 * 1024 * 1024,
            bwrap: None,
        }
    }
}

const ENV_ALLOW: &[&str] = &[
    "PATH",
    "HOME",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TERM",
    "TMPDIR",
    "PREFIX",
    "USER",
    "LOGNAME",
    "SHELL",
    "TZ",
    "CC",
    "CXX",
    "AR",
    "RANLIB",
    "CFLAGS",
    "CXXFLAGS",
    "CPPFLAGS",
    "LDFLAGS",
    "LIBS",
    "MAKEFLAGS",
    "CARGO_HOME",
    "RUSTUP_HOME",
    "RUSTC",
    "RUSTFLAGS",
    "RUSTDOCFLAGS",
    "JAVA_HOME",
    "GRADLE_USER_HOME",
    "ANDROID_HOME",
    "ANDROID_SDK_ROOT",
    "ANDROID_NDK_HOME",
    "NDK_HOME",
    "GOPATH",
    "GOROOT",
    "PYTHONPATH",
    "VIRTUAL_ENV",
    "NODE_PATH",
    "PKG_CONFIG_PATH",
    "CMAKE_PREFIX_PATH",
    "DESTDIR",
    "INSTALL_PREFIX",
    "COLA_REAL_CARGO",
    "COLA_MAKE_BIN",
];

const ENV_ALLOW_PREFIX: &[&str] = &[
    "LC_",
    "CARGO_BUILD_",
    "CARGO_TARGET_",
    "CC_",
    "CXX_",
    "TARGET_",
    "ANDROID_",
    "CMAKE_",
    "npm_config_",
];

/// Klucze, które nigdy nie przechodzą do sandboxa, także gdy ustawia
/// je deskryptor/recepta (przejęcie ładowania bibliotek, SSH, tokeny).
pub fn env_key_dangerous(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    upper.starts_with("LD_")
        || upper.starts_with("DYLD_")
        || upper.starts_with("GIT_SSH")
        || upper.starts_with('_')
        || [
            "TOKEN",
            "SECRET",
            "PASSWORD",
            "PASSWD",
            "API_KEY",
            "PRIVATE_KEY",
            "CREDENTIAL",
            "AUTH_SOCK",
            "SSH_AUTH_SOCK",
            "GPG_AGENT_INFO",
        ]
        .iter()
        .any(|needle| upper.contains(needle))
}

pub fn env_allowed(key: &str) -> bool {
    if env_key_dangerous(key) {
        return false;
    }
    ENV_ALLOW.contains(&key)
        || ENV_ALLOW_PREFIX
            .iter()
            .any(|prefix| key.starts_with(prefix))
}

/// Środowisko dla limits/full: allowlista z bieżącego środowiska plus
/// jawne zmienne wywołującego (po odfiltrowaniu niebezpiecznych).
fn sandboxed_env(extra: &[(String, String)]) -> Vec<(OsString, OsString)> {
    let mut out: Vec<(OsString, OsString)> = env::vars_os()
        .filter(|(key, _)| key.to_str().is_some_and(env_allowed))
        .collect();
    for (key, value) in extra {
        if env_key_dangerous(key) {
            continue;
        }
        out.retain(|(existing, _)| existing != key.as_str());
        out.push((OsString::from(key), OsString::from(value)));
    }
    out
}

#[cfg(target_os = "linux")]
fn find_in_path(name: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    env::split_paths(&path_var)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

fn full_unavailable(reason: &str) -> String {
    format!(
        "sandbox=full is unavailable: {reason}. The command was NOT run \
         in a weaker mode (no silent downgrade). Install bubblewrap on \
         Linux with unprivileged user namespaces, or explicitly choose \
         --sandbox=limits or --sandbox=off."
    )
}

/// Filtr seccomp (klasyczny BPF) dla bwrap `--seccomp`: denylista
/// wywołań administracyjnych, reszta dozwolona. Zwraca None dla
/// architektur bez tabeli numerów — wtedy full jest niedostępny.
#[cfg(target_os = "linux")]
fn seccomp_filter() -> Option<Vec<u8>> {
    let (arch, denied): (u32, &[u32]) = if cfg!(target_arch = "x86_64") {
        (
            0xC000_003E,
            &[
                165, 166, 155, 101, 310, 311, 250, 248, 249, 321, 175, 176, 177, 246, 169, 167,
                168, 170, 171, 172, 173, 304, 298, 323, 428, 429, 430, 431, 432, 433,
            ],
        )
    } else if cfg!(target_arch = "aarch64") {
        (
            0xC000_00B7,
            &[
                40, 39, 41, 117, 270, 271, 219, 217, 218, 280, 105, 106, 107, 142, 104, 36, 37,
                160, 161, 162, 163, 265, 241, 294, 428, 429, 430, 431, 432, 433,
            ],
        )
    } else {
        return None;
    };
    let mut program: Vec<(u16, u8, u8, u32)> = Vec::new();
    const BPF_LD_W_ABS: u16 = 0x20;
    const BPF_JMP_JEQ_K: u16 = 0x15;
    const BPF_RET_K: u16 = 0x06;
    const SECCOMP_RET_KILL_PROCESS: u32 = 0x8000_0000;
    const SECCOMP_RET_ERRNO_EPERM: u32 = 0x0005_0001;
    const SECCOMP_RET_ALLOW: u32 = 0x7fff_0000;
    program.push((BPF_LD_W_ABS, 0, 0, 4)); // arch
    program.push((BPF_JMP_JEQ_K, 1, 0, arch));
    program.push((BPF_RET_K, 0, 0, SECCOMP_RET_KILL_PROCESS));
    program.push((BPF_LD_W_ABS, 0, 0, 0)); // nr
    for nr in denied {
        program.push((BPF_JMP_JEQ_K, 0, 1, *nr));
        program.push((BPF_RET_K, 0, 0, SECCOMP_RET_ERRNO_EPERM));
    }
    program.push((BPF_RET_K, 0, 0, SECCOMP_RET_ALLOW));
    let mut bytes = Vec::with_capacity(program.len() * 8);
    for (code, jt, jf, k) in program {
        bytes.extend_from_slice(&code.to_le_bytes());
        bytes.push(jt);
        bytes.push(jf);
        bytes.extend_from_slice(&k.to_le_bytes());
    }
    Some(bytes)
}

#[cfg(unix)]
mod unix_imp {
    use std::os::unix::process::CommandExt;

    #[repr(C)]
    struct RLimit {
        cur: u64,
        max: u64,
    }

    extern "C" {
        fn setrlimit(resource: i32, limit: *const RLimit) -> i32;
        fn getrlimit(resource: i32, limit: *mut RLimit) -> i32;
        fn setpgid(pid: i32, pgid: i32) -> i32;
        fn kill(pid: i32, signal: i32) -> i32;
        fn dup2(oldfd: i32, newfd: i32) -> i32;
        fn fcntl(fd: i32, cmd: i32, arg: i32) -> i32;
    }

    #[cfg(target_os = "linux")]
    mod res {
        pub const CPU: i32 = 0;
        pub const FSIZE: i32 = 1;
        pub const CORE: i32 = 4;
        pub const NOFILE: i32 = 7;
    }
    #[cfg(not(target_os = "linux"))]
    mod res {
        pub const CPU: i32 = 0;
        pub const FSIZE: i32 = 1;
        pub const CORE: i32 = 4;
        pub const NOFILE: i32 = 8;
    }

    /// Ustawia grupę procesów, rlimity (limits/full) i opcjonalnie
    /// deskryptor filtra seccomp jako fd 3 dla bwrap.
    /// SAFETY: closure pre_exec wykonuje wyłącznie wywołania
    /// async-signal-safe (setpgid/setrlimit/dup2/fcntl) na wartościach
    /// skopiowanych przed fork; nie alokuje i nie dotyka stanu Rust.
    pub fn prepare(
        command: &mut std::process::Command,
        cpu_seconds: Option<u64>,
        max_file_bytes: Option<u64>,
        seccomp_fd: Option<i32>,
    ) {
        let cpu = cpu_seconds;
        let fsize = max_file_bytes;
        // SAFETY: patrz komentarz funkcji; liczby i fd są Copy.
        unsafe {
            command.pre_exec(move || {
                setpgid(0, 0);
                if let Some(cpu) = cpu {
                    let limit = RLimit {
                        cur: cpu,
                        max: cpu.saturating_add(5),
                    };
                    setrlimit(res::CPU, &limit);
                }
                if let Some(fsize) = fsize {
                    let limit = RLimit {
                        cur: fsize,
                        max: fsize,
                    };
                    setrlimit(res::FSIZE, &limit);
                }
                if cpu.is_some() {
                    let core = RLimit { cur: 0, max: 0 };
                    setrlimit(res::CORE, &core);
                    let mut nofile = RLimit { cur: 0, max: 0 };
                    if getrlimit(res::NOFILE, &mut nofile) == 0 {
                        let wanted = 4096u64.min(nofile.max);
                        if wanted > 0 && wanted < nofile.cur {
                            let limit = RLimit {
                                cur: wanted,
                                max: nofile.max,
                            };
                            setrlimit(res::NOFILE, &limit);
                        }
                    }
                }
                if let Some(fd) = seccomp_fd {
                    if dup2(fd, 3) >= 0 {
                        fcntl(3, 2, 0); // F_SETFD, wyczyść FD_CLOEXEC
                    }
                }
                Ok(())
            });
        }
    }

    pub fn kill_group(pid: u32) {
        // SAFETY: kill na ujemnym pid zabija grupę utworzoną w
        // pre_exec; pid pochodzi z właśnie uruchomionego dziecka.
        unsafe {
            kill(-(pid as i32), 9);
            kill(pid as i32, 9);
        }
    }
}

fn wait_with_timeout(
    child: &mut Child,
    spec: &SandboxSpec,
    label: &str,
) -> Result<ExitStatus, String> {
    let deadline = spec.timeout.map(|timeout| Instant::now() + timeout);
    loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) => return Ok(status),
            None => {
                if deadline.is_some_and(|deadline| Instant::now() > deadline) {
                    #[cfg(unix)]
                    unix_imp::kill_group(child.id());
                    #[cfg(not(unix))]
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "{label} timed out (sandbox {} timeout {}s); process group killed",
                        spec.mode.as_str(),
                        spec.timeout.map(|t| t.as_secs()).unwrap_or(0)
                    ));
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        }
    }
}

struct Prepared {
    command: Command,
    #[cfg(target_os = "linux")]
    seccomp_writer: Option<std::os::unix::net::UnixStream>,
    #[cfg(target_os = "linux")]
    seccomp_reader: Option<std::os::unix::net::UnixStream>,
}

fn prepare_command(
    spec: &SandboxSpec,
    program: &Path,
    args: &[String],
    cwd: &Path,
    extra_env: &[(String, String)],
) -> Result<Prepared, String> {
    match spec.mode {
        SandboxMode::Off => {
            let mut command = Command::new(program);
            command
                .args(args)
                .current_dir(cwd)
                .envs(extra_env.iter().cloned());
            #[cfg(unix)]
            unix_imp::prepare(&mut command, None, None, None);
            Ok(Prepared {
                command,
                #[cfg(target_os = "linux")]
                seccomp_writer: None,
                #[cfg(target_os = "linux")]
                seccomp_reader: None,
            })
        }
        SandboxMode::Limits => {
            let mut command = Command::new(program);
            command
                .args(args)
                .current_dir(cwd)
                .env_clear()
                .envs(sandboxed_env(extra_env));
            #[cfg(unix)]
            unix_imp::prepare(
                &mut command,
                Some(spec.cpu_seconds),
                Some(spec.max_file_bytes),
                None,
            );
            Ok(Prepared {
                command,
                #[cfg(target_os = "linux")]
                seccomp_writer: None,
                #[cfg(target_os = "linux")]
                seccomp_reader: None,
            })
        }
        SandboxMode::Full => prepare_full(spec, program, args, cwd, extra_env),
    }
}

#[cfg(not(target_os = "linux"))]
fn prepare_full(
    _spec: &SandboxSpec,
    _program: &Path,
    _args: &[String],
    _cwd: &Path,
    _extra_env: &[(String, String)],
) -> Result<Prepared, String> {
    Err(full_unavailable(
        "namespaces/chroot/seccomp sandbox is implemented only on Linux; \
         macOS, Windows and Android/Termux have no equivalent here",
    ))
}

#[cfg(target_os = "linux")]
fn prepare_full(
    spec: &SandboxSpec,
    program: &Path,
    args: &[String],
    cwd: &Path,
    extra_env: &[(String, String)],
) -> Result<Prepared, String> {
    use std::io::Write;
    use std::os::unix::io::AsRawFd;

    let bwrap = match &spec.bwrap {
        Some(path) if path.is_file() => path.clone(),
        Some(path) => {
            return Err(full_unavailable(&format!(
                "bubblewrap not found at {}",
                path.display()
            )))
        }
        None => find_in_path("bwrap").ok_or_else(|| {
            full_unavailable("bubblewrap (bwrap) is not installed or not in PATH")
        })?,
    };
    let filter = seccomp_filter()
        .ok_or_else(|| full_unavailable("no seccomp syscall table for this CPU architecture"))?;
    let workdir = std::fs::canonicalize(&spec.workdir).map_err(|e| {
        full_unavailable(&format!(
            "sandbox workdir {} cannot be resolved: {e}",
            spec.workdir.display()
        ))
    })?;
    let cwd_real = std::fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());

    // /proc: świeży mount w namespace pid; w kontenerach mount proc
    // bywa zablokowany, wtedy pusty tmpfs na /proc (nadal pełny
    // sandbox namespace, tylko narzędzia wymagające /proc nie zadziałają).
    let build_bwrap = |inner_program: &Path, inner_args: &[String], proc_mount: bool| -> Command {
        let mut command = Command::new(&bwrap);
        command
            .arg("--unshare-all")
            .arg("--die-with-parent")
            .arg("--new-session")
            .args(["--ro-bind", "/", "/"])
            .args(["--dev", "/dev"]);
        if proc_mount {
            command.args(["--proc", "/proc"]);
        } else {
            command.args(["--tmpfs", "/proc"]);
        }
        command
            .args(["--tmpfs", "/tmp"])
            .arg("--bind")
            .arg(&workdir)
            .arg(&workdir)
            .arg("--chdir")
            .arg(&cwd_real)
            .arg("--clearenv");
        for (key, value) in sandboxed_env(extra_env) {
            command.arg("--setenv").arg(key).arg(value);
        }
        command
            .args(["--seccomp", "3"])
            .arg("--")
            .arg(inner_program)
            .args(inner_args);
        command
    };

    // Sonda: ten sam zestaw namespace/bind/seccomp z /bin/true.
    // Porażka sondy = full niedostępny, bez uruchamiania polecenia.
    let true_program = ["/bin/true", "/usr/bin/true"]
        .iter()
        .map(Path::new)
        .find(|path| path.is_file())
        .ok_or_else(|| full_unavailable("no /bin/true for the sandbox probe"))?;
    let mut proc_mount = true;
    let mut probe_error = String::new();
    for attempt in [true, false] {
        proc_mount = attempt;
        let (mut writer, reader) = std::os::unix::net::UnixStream::pair()
            .map_err(|e| full_unavailable(&format!("cannot create seccomp pipe: {e}")))?;
        writer
            .write_all(&filter)
            .map_err(|e| full_unavailable(&format!("cannot write seccomp filter: {e}")))?;
        let mut probe = build_bwrap(true_program, &[], attempt);
        probe.stdout(Stdio::null()).stderr(Stdio::piped());
        unix_imp::prepare(
            &mut probe,
            Some(10),
            Some(spec.max_file_bytes),
            Some(reader.as_raw_fd()),
        );
        let child = probe
            .spawn()
            .map_err(|e| full_unavailable(&format!("cannot start bubblewrap: {e}")))?;
        drop(writer);
        drop(reader);
        let output = child
            .wait_with_output()
            .map_err(|e| full_unavailable(&format!("sandbox probe failed: {e}")))?;
        if output.status.success() {
            break;
        }
        let detail = String::from_utf8_lossy(&output.stderr);
        let detail = detail.trim();
        probe_error = format!(
            "bubblewrap probe failed ({}): {}",
            output.status,
            if detail.is_empty() {
                "no output"
            } else {
                detail
            }
        );
        if !attempt {
            return Err(full_unavailable(&probe_error));
        }
    }
    let _ = &probe_error;

    let (mut writer, reader) = std::os::unix::net::UnixStream::pair()
        .map_err(|e| full_unavailable(&format!("cannot create seccomp pipe: {e}")))?;
    writer
        .write_all(&filter)
        .map_err(|e| full_unavailable(&format!("cannot write seccomp filter: {e}")))?;
    let mut command = build_bwrap(program, args, proc_mount);
    unix_imp::prepare(
        &mut command,
        Some(spec.cpu_seconds),
        Some(spec.max_file_bytes),
        Some(reader.as_raw_fd()),
    );
    Ok(Prepared {
        command,
        seccomp_writer: Some(writer),
        seccomp_reader: Some(reader),
    })
}

/// Argumenty do logu: wartości wyglądające na sekrety są ukrywane,
/// żeby token przekazany krokowi builda nie trafił do stderr/logów.
pub fn redact_args(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut redact_next = false;
    for arg in args {
        if redact_next {
            out.push("<redacted>".into());
            redact_next = false;
            continue;
        }
        let lower = arg.to_ascii_lowercase();
        if ["--token", "--password", "--secret", "--api-key", "--auth"]
            .iter()
            .any(|flag| lower == *flag)
        {
            out.push(arg.clone());
            redact_next = true;
        } else if ["token=", "password=", "secret=", "api_key=", "api-key="]
            .iter()
            .any(|needle| lower.contains(needle))
        {
            out.push("<redacted>".into());
        } else {
            out.push(arg.clone());
        }
    }
    out
}

/// Uruchamia polecenie w wybranym sandboxie i czeka na zakończenie.
/// stdout/stderr dziedziczone. Zwraca status wyjścia.
pub fn run(
    spec: &SandboxSpec,
    program: &Path,
    args: &[String],
    cwd: &Path,
    extra_env: &[(String, String)],
    label: &str,
) -> Result<ExitStatus, String> {
    let mut prepared = prepare_command(spec, program, args, cwd, extra_env)?;
    let mut child = prepared
        .command
        .spawn()
        .map_err(|e| format!("cannot start {label} ({}): {e}", program.display()))?;
    #[cfg(target_os = "linux")]
    {
        drop(prepared.seccomp_writer.take());
        drop(prepared.seccomp_reader.take());
    }
    wait_with_timeout(&mut child, spec, label)
}

/// Jak `run`, ale przechwytuje stdout/stderr z limitem bajtów
/// (ochrona przed zalewem wyjścia); nadmiar jest ucinany.
pub fn run_output(
    spec: &SandboxSpec,
    program: &Path,
    args: &[String],
    cwd: &Path,
    extra_env: &[(String, String)],
    label: &str,
    max_output_bytes: usize,
) -> Result<std::process::Output, String> {
    use std::io::Read;
    let mut prepared = prepare_command(spec, program, args, cwd, extra_env)?;
    prepared
        .command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = prepared
        .command
        .spawn()
        .map_err(|e| format!("cannot start {label} ({}): {e}", program.display()))?;
    #[cfg(target_os = "linux")]
    {
        drop(prepared.seccomp_writer.take());
        drop(prepared.seccomp_reader.take());
    }
    let read_capped = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut pipe) = pipe {
                let mut chunk = [0u8; 8192];
                loop {
                    match pipe.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if buf.len() < max_output_bytes {
                                let take = (max_output_bytes - buf.len()).min(n);
                                buf.extend_from_slice(&chunk[..take]);
                            }
                        }
                    }
                }
            }
            buf
        })
    };
    let stdout_thread = read_capped(
        child
            .stdout
            .take()
            .map(|pipe| Box::new(pipe) as Box<dyn Read + Send>),
    );
    let stderr_thread = read_capped(
        child
            .stderr
            .take()
            .map(|pipe| Box::new(pipe) as Box<dyn Read + Send>),
    );
    let status = wait_with_timeout(&mut child, spec, label)?;
    Ok(std::process::Output {
        status,
        stdout: stdout_thread.join().unwrap_or_default(),
        stderr: stderr_thread.join().unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|v| v.to_string()).collect()
    }

    #[test]
    fn mode_parsing_and_flag_extraction() {
        assert_eq!(parse_mode("full").unwrap(), SandboxMode::Full);
        assert_eq!(parse_mode(" LIMITS ").unwrap(), SandboxMode::Limits);
        assert_eq!(parse_mode("off").unwrap(), SandboxMode::Off);
        assert!(parse_mode("sometimes").is_err());
        let (mode, rest) =
            extract_flag(&strings(&["build", "--sandbox=full", "--release"])).unwrap();
        assert_eq!(mode, Some(SandboxMode::Full));
        assert_eq!(rest, strings(&["build", "--release"]));
        let (mode, rest) = extract_flag(&strings(&["run", "--", "--sandbox=full"])).unwrap();
        assert_eq!(mode, None);
        assert_eq!(rest, strings(&["run", "--", "--sandbox=full"]));
        assert!(extract_flag(&strings(&["--sandbox"])).is_err());
        assert!(extract_flag(&strings(&["--sandbox=banana"])).is_err());
    }

    #[test]
    fn env_allowlist_drops_secrets_and_loader_hooks() {
        assert!(env_allowed("PATH"));
        assert!(env_allowed("CARGO_HOME"));
        assert!(!env_allowed("CARGO_REGISTRY_TOKEN"));
        assert!(!env_allowed("LD_PRELOAD"));
        assert!(!env_allowed("DYLD_INSERT_LIBRARIES"));
        assert!(!env_allowed("AWS_SECRET_ACCESS_KEY"));
        assert!(!env_allowed("SSH_AUTH_SOCK"));
        assert!(env_key_dangerous("GIT_SSH_COMMAND"));
    }

    #[test]
    fn full_unavailable_is_a_clear_error_not_a_downgrade() {
        let dir = std::env::temp_dir();
        let mut spec = SandboxSpec::new(SandboxMode::Full, &dir, Some(Duration::from_secs(5)));
        spec.bwrap = Some(PathBuf::from("/definitely/not/bwrap"));
        let error = run(
            &spec,
            Path::new("/bin/true"),
            &[],
            &dir,
            &[],
            "test command",
        )
        .unwrap_err();
        assert!(error.contains("sandbox=full is unavailable"), "{error}");
        assert!(error.contains("NOT run"), "{error}");
        assert!(error.contains("no silent downgrade"), "{error}");
    }

    #[test]
    fn limits_runs_with_timeout_and_env_filter() {
        let dir = std::env::temp_dir();
        let spec = SandboxSpec::new(SandboxMode::Limits, &dir, Some(Duration::from_secs(10)));
        let status = run(&spec, Path::new("/bin/true"), &[], &dir, &[], "true").unwrap();
        assert!(status.success());
        let spec = SandboxSpec::new(SandboxMode::Limits, &dir, Some(Duration::from_millis(200)));
        let error = run(
            &spec,
            Path::new("/bin/sleep"),
            &strings(&["5"]),
            &dir,
            &[],
            "sleep",
        )
        .unwrap_err();
        assert!(error.contains("timed out"), "{error}");
    }
}

//! Piaskownica skryptów: wybór użytkownika `full | limits | off`.
//!
//! Składnia: `zlom --sandbox[=TRYB] [--timeout N] [--clean-env]
//! [--unsafe] skrypt [argumenty]`, też `--mode TRYB` po `--sandbox`.
//! Gołe `--sandbox` = tryb z configu/env, a bez nich `limits`
//! (zgodność wstecz). Zwykłe `zlom skrypt` bez configu/env działa
//! bez piaskownicy (`off`); config `sandbox { mode = ... }`
//! (config.rdza) albo `ZLOM_SANDBOX_MODE` ustawia domyślny tryb
//! także dla zwykłego uruchomienia skryptu. Kolejność wyboru:
//! CLI `--sandbox=TRYB` > `ZLOM_SANDBOX_MODE` > config.rdza >
//! domyślny (`limits` dla `--sandbox`, `off` dla `zlom skrypt`).
//! Nieznany tryb z CLI/env = błąd; z configu = ostrzeżenie i wpis
//! pominięty (jak inne błędy configu). Wewnątrz piaskownicy marker
//! `ZLOM_SANDBOX_ACTIVE=1` chroni przed rekurencyjnym stosowaniem
//! trybu z configu do dziecka.
//!
//! Tryby:
//! - `off`: jawny brak piaskownicy. Skrypt jako osobny proces zlom,
//!   bez limitów/timeoutu/czystego środowiska. `--timeout` albo
//!   `--clean-env` razem z `off` to błąd (nie ignorujemy po cichu).
//! - `limits`: limity zasobów przez setrlimit(2) w pre_exec dziecka:
//!   CPU = timeout + 5 s (przy `--timeout 0` sufit 60 s), pamięć
//!   wirtualna 512 MiB, rozmiar pliku 64 MiB, otwarte pliki 256,
//!   procesy 1024 (per real uid, celowo wysoko), core 0. Timeout
//!   ścienny (domyślnie 30 s, max 86400): SIGTERM do grupy procesów
//!   dziecka, po 1 s SIGKILL, kod 124 jak `timeout(1)`. SIGINT/
//!   SIGTERM do rodzica przekazujemy grupie dziecka. `--clean-env`:
//!   tylko PATH (oczyszczony z pustych/względnych wpisów), HOME,
//!   TERM, LANG. Limity CPU/FSIZE/NOFILE/CORE muszą się udać, inaczej
//!   dziecko nie startuje; RLIMIT_AS/NPROC są best-effort (Android
//!   potrafi je odrzucać) — to udokumentowany limit trybu limits.
//!   UWAGA: limits NIE izoluje plików ani sieci; skrypt działa jako
//!   ten sam użytkownik, w tym samym katalogu, może kasować pliki
//!   użytkownika, a procesy, które zrobią setsid albo zostaną w tle
//!   po zakończeniu skryptu, przeżyją timeout/koniec piaskownicy.
//! - `full`: namespaces + chroot + seccomp, albo jasny błąd.
//!   NIGDY nie obniżamy po cichu do `limits`: gdy którykolwiek
//!   wymagany krok się nie powiedzie, skrypt się nie uruchamia
//!   (kod 126 i komunikat). Wymagane kroki (Linux, x86_64/aarch64):
//!   unshare user/mount/pid/net/ipc/uts/cgroup, mapowanie uid/gid na
//!   roota w namespace, prywatne mounty, bind-mounty read-only
//!   /usr, /lib*, /bin, /sbin (nosuid/nodev), binarka zlom jako
//!   /zlom, sam plik skryptu jako /work/<nazwa> (read-only, noexec;
//!   sąsiednie pliki skryptu NIE są widoczne), minimalne /dev
//!   (null/zero/full/random/urandom/tty), tmpfs /tmp 64 MiB
//!   (nosuid/nodev/noexec), świeży /proc, chroot do tego korzenia,
//!   zamknięcie odziedziczonych fd > 2, zrzucenie capabilities,
//!   PR_SET_NO_NEW_PRIVS, PR_SET_DUMPABLE=0 i filtr seccomp
//!   (denylista: mount/umount/pivot/chroot/unshare/setns/ptrace/
//!   moduły jądra/reboot/bpf/io_uring itd., EPERM; obca architektura
//!   w filtrze = kill procesu). Środowisko zawsze czyste:
//!   PATH=/usr/bin:/bin, HOME=/tmp, TMPDIR=/tmp, TERM/LANG.
//!   Sieć: pusty net namespace (loopback opuszczony). Pid namespace:
//!   skrypt jest pid 1, jego śmierć zabija wszystkie procesy w środku.
//!   Limity zasobów i timeout jak w `limits`.
//!   Limity full: to chroot, nie pivot_root (stary korzeń jest
//!   niedostępny po chroot przy zamkniętych fd, zrzuconych caps
//!   i seccompie odrzucającym mount/chroot, ale nie jest to granica
//!   jak VM); /usr jest czytelny, więc binarki i dane systemowe
//!   widać; seccomp to denylista, nie allowlista syscalli; skrypt
//!   może zużywać CPU do limitu i pisać do /tmp. Jako host-root
//!   (uid 0) mapowanie daje prawdziwego roota na hoście — izolacja
//!   jest wtedy słabsza (ostrzegamy na stderr); nie uruchamiaj
//!   nieufnych skryptów jako root. Termux/Android: unshare user/
//!   mount/pid zwykle blokuje SELinux/kernel, /usr nie istnieje
//!   w układzie Termuxa, a Android nakłada własny seccomp — `full`
//!   zgłosi wtedy jasny błąd niedostępności i niczego nie uruchomi;
//!   użyj świadomie `limits` albo osobnego konta/kontenera/VM.
//!   Poza Linuxem (i na innych architekturach niż x86_64/aarch64)
//!   `full` jest niedostępne z tym samym jasnym błędem.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub const DEFAULT_TIMEOUT_SECS: u64 = 30;
pub const MAX_TIMEOUT_SECS: u64 = 86_400;
pub const CPU_LIMIT_NO_TIMEOUT_SECS: u64 = 60;
pub const MEMORY_LIMIT_BYTES: u64 = 512 * 1024 * 1024;
pub const FILE_SIZE_LIMIT_BYTES: u64 = 64 * 1024 * 1024;
pub const NOFILE_LIMIT: u64 = 256;
pub const NPROC_LIMIT: u64 = 1024;
/// Zmienne przepuszczane przy `--clean-env`.
pub const CLEAN_ENV_WHITELIST: [&str; 4] = ["PATH", "HOME", "TERM", "LANG"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxMode {
    Full,
    Limits,
    Off,
}

impl SandboxMode {
    pub fn parse(value: &str) -> Option<SandboxMode> {
        match value.trim().to_ascii_lowercase().as_str() {
            "full" => Some(SandboxMode::Full),
            "limits" => Some(SandboxMode::Limits),
            "off" => Some(SandboxMode::Off),
            _ => None,
        }
    }
    pub fn name(&self) -> &'static str {
        match self {
            SandboxMode::Full => "full",
            SandboxMode::Limits => "limits",
            SandboxMode::Off => "off",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SandboxOptions {
    /// None = tryb nie podany w CLI (rozstrzyga env/config/domyślny).
    pub mode: Option<SandboxMode>,
    /// None = bez timeoutu ściennego (`--timeout 0`).
    pub timeout_secs: Option<u64>,
    pub timeout_explicit: bool,
    pub clean_env: bool,
    pub clean_explicit: bool,
    pub unsafe_mode: bool,
    pub script: String,
    pub args: Vec<String>,
}

impl Default for SandboxOptions {
    fn default() -> Self {
        SandboxOptions {
            mode: None,
            timeout_secs: Some(DEFAULT_TIMEOUT_SECS),
            timeout_explicit: false,
            clean_env: false,
            clean_explicit: false,
            unsafe_mode: false,
            script: String::new(),
            args: Vec::new(),
        }
    }
}

/// Parsuje argumenty po `--sandbox` / `--sandbox=TRYB`.
/// `cli_mode` to tryb z `--sandbox=TRYB` (None dla gołego `--sandbox`).
pub fn parse_args(
    args: &[String],
    cli_mode: Option<SandboxMode>,
) -> Result<SandboxOptions, String> {
    let mut options = SandboxOptions {
        mode: cli_mode,
        ..SandboxOptions::default()
    };
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        match arg.as_str() {
            "--clean-env" => {
                options.clean_env = true;
                options.clean_explicit = true;
            }
            "--unsafe" => options.unsafe_mode = true,
            "--timeout" => {
                let value = args.get(i + 1).ok_or("--timeout wymaga liczby sekund")?;
                options.timeout_secs = parse_timeout(value)?;
                options.timeout_explicit = true;
                i += 1;
            }
            "--mode" => {
                let value = args
                    .get(i + 1)
                    .ok_or("--mode wymaga trybu full|limits|off")?;
                options.mode = Some(parse_mode(value)?);
                i += 1;
            }
            "--" => {
                i += 1;
                break;
            }
            _ if arg.starts_with("--timeout=") => {
                options.timeout_secs = parse_timeout(&arg["--timeout=".len()..])?;
                options.timeout_explicit = true;
            }
            _ if arg.starts_with("--mode=") => {
                options.mode = Some(parse_mode(&arg["--mode=".len()..])?);
            }
            _ if arg.starts_with("--sandbox=") => {
                options.mode = Some(parse_mode(&arg["--sandbox=".len()..])?);
            }
            _ if arg.starts_with('-') && arg.len() > 1 => {
                return Err(format!("nieznana opcja piaskownicy: {arg}"));
            }
            _ => break,
        }
        i += 1;
    }
    let rest = &args[i.min(args.len())..];
    let Some(script) = rest.first() else {
        return Err(
            "użycie: zlom --sandbox[=full|limits|off] [--timeout N] [--clean-env] skrypt [argumenty]"
                .to_string(),
        );
    };
    options.script = script.clone();
    options.args = rest[1..].to_vec();
    if options.mode == Some(SandboxMode::Off)
        && (options.timeout_explicit || options.clean_explicit)
    {
        return Err(
            "--sandbox=off nie łączy się z --timeout/--clean-env (off = jawny brak piaskownicy)"
                .to_string(),
        );
    }
    Ok(options)
}

fn parse_mode(value: &str) -> Result<SandboxMode, String> {
    SandboxMode::parse(value)
        .ok_or_else(|| format!("nieznany tryb piaskownicy: {value} (full|limits|off)"))
}

fn parse_timeout(value: &str) -> Result<Option<u64>, String> {
    match value.parse::<u64>() {
        Ok(0) => Ok(None),
        Ok(secs) if secs <= MAX_TIMEOUT_SECS => Ok(Some(secs)),
        Ok(secs) => Err(format!(
            "--timeout: {secs} s przekracza limit {MAX_TIMEOUT_SECS} s"
        )),
        Err(_) => Err(format!("--timeout: niepoprawna liczba sekund: {value}")),
    }
}

/// Rozstrzyga tryb: CLI > ZLOM_SANDBOX_MODE > config > domyślny.
/// `explicit_sandbox` = użytkownik napisał `--sandbox` (domyślnie
/// limits); zwykły `zlom skrypt` domyślnie off. Nieznany tryb
/// z env to błąd, nie cichy fallback.
pub fn resolve_mode(
    cli_mode: Option<SandboxMode>,
    env_mode: Option<&str>,
    config_mode: Option<&str>,
    explicit_sandbox: bool,
) -> Result<SandboxMode, String> {
    if let Some(mode) = cli_mode {
        return Ok(mode);
    }
    if let Some(value) = env_mode {
        if !value.trim().is_empty() {
            return parse_mode(value).map_err(|e| format!("ZLOM_SANDBOX_MODE: {e}"));
        }
    }
    if let Some(value) = config_mode {
        if let Some(mode) = SandboxMode::parse(value) {
            return Ok(mode);
        }
    }
    Ok(if explicit_sandbox {
        SandboxMode::Limits
    } else {
        SandboxMode::Off
    })
}

/// Limit CPU dla danych opcji (patrz nagłówek modułu).
pub fn cpu_limit_secs(timeout_secs: Option<u64>) -> u64 {
    match timeout_secs {
        Some(secs) => secs.saturating_add(5),
        None => CPU_LIMIT_NO_TIMEOUT_SECS,
    }
}

/// Czyści PATH do absolutnych, niepustych wpisów (bez duplikatów);
/// pusty wynik zastępuje domyślną ścieżką systemową.
pub fn sanitize_path(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for entry in crate::os::split_path_list(path) {
        if crate::os::path_entry_is_absolute(entry) && !out.contains(&entry) {
            out.push(entry);
        }
    }
    if out.is_empty() {
        default_path().to_string()
    } else {
        out.join(&crate::os::PATH_LIST_SEP.to_string())
    }
}

/// Domyślny PATH dziecka po czyszczeniu środowiska. Na Windowsie nie
/// wymyślamy katalogów systemowych: pusty PATH jest uczciwszy niż
/// unixowe /usr/bin, a jawne komendy nadal rozwiązuje PATH powłoki.
pub fn default_path() -> &'static str {
    if crate::os::is_windows() {
        ""
    } else {
        "/usr/bin:/bin"
    }
}

/// Środowisko po `--clean-env`: tylko biała lista, w stałej kolejności;
/// PATH oczyszczony, TERM/LANG bez znaków sterujących.
pub fn clean_env_vars<'a, I>(env: I) -> Vec<(String, String)>
where
    I: IntoIterator<Item = (&'a str, &'a str)>,
{
    let env: Vec<(&str, &str)> = env.into_iter().collect();
    let mut out: Vec<(String, String)> = Vec::new();
    for name in CLEAN_ENV_WHITELIST {
        if let Some((_, value)) = env.iter().find(|(key, _)| *key == name) {
            let value = if name == "PATH" {
                sanitize_path(value)
            } else {
                value
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(256)
                    .collect()
            };
            out.push((name.to_string(), value));
        }
    }
    if !out.iter().any(|(key, _)| key == "PATH") {
        out.insert(0, ("PATH".to_string(), default_path().to_string()));
    }
    out
}

/// Nakłada limity zasobów na bieżący proces (pre_exec dziecka).
/// Zwraca false, gdy krytyczny limit (CPU/FSIZE/NOFILE/CORE) się
/// nie udał — wtedy dziecko nie powinno startować. RLIMIT_AS
/// i RLIMIT_NPROC są best-effort (Android je odrzuca).
pub fn apply_limits(timeout_secs: Option<u64>) -> bool {
    apply_limits_custom(timeout_secs, 0, 0)
}

/// Limity per plugin: cpu_secs=0 -> timeout+5, memory_mb=0 -> 512 MB.
pub fn apply_limits_custom(timeout_secs: Option<u64>, cpu_secs: u64, memory_mb: u64) -> bool {
    let cpu = if cpu_secs > 0 {
        cpu_secs
    } else {
        cpu_limit_secs(timeout_secs)
    };
    let memory = if memory_mb > 0 {
        memory_mb.saturating_mul(1024 * 1024)
    } else {
        MEMORY_LIMIT_BYTES
    };
    let mut ok = true;
    ok &= crate::sys::lower_rlimit(crate::sys::RLIMIT_CPU, cpu);
    ok &= crate::sys::lower_rlimit(crate::sys::RLIMIT_FSIZE, FILE_SIZE_LIMIT_BYTES);
    ok &= crate::sys::lower_rlimit(crate::sys::RLIMIT_NOFILE, NOFILE_LIMIT);
    ok &= crate::sys::lower_rlimit(crate::sys::RLIMIT_CORE, 0);
    let _ = crate::sys::lower_rlimit(crate::sys::RLIMIT_AS, memory);
    let _ = crate::sys::lower_rlimit(crate::sys::RLIMIT_NPROC, NPROC_LIMIT);
    ok
}

/// Domyślne ustawienia piaskownicy z config.rdza (blok sandbox).
#[derive(Debug, Default, Clone)]
pub struct SandboxDefaults {
    pub mode: Option<String>,
    pub timeout_secs: Option<Option<u64>>,
    pub clean_env: Option<bool>,
}

fn load_defaults() -> SandboxDefaults {
    let Some(home) = std::env::var_os("HOME") else {
        return SandboxDefaults::default();
    };
    let home = home.to_string_lossy().to_string();
    let cfg = crate::config::load(&home);
    for warning in &cfg.warnings {
        eprintln!("{warning}");
    }
    SandboxDefaults {
        mode: cfg.sandbox_mode,
        timeout_secs: cfg
            .sandbox_timeout
            .map(|secs| if secs == 0 { None } else { Some(secs) }),
        clean_env: cfg.sandbox_clean_env,
    }
}

fn current_exe() -> Result<PathBuf, i32> {
    std::env::current_exe().map_err(|e| {
        eprintln!("zlom: --sandbox: nie mogę ustalić ścieżki binarki: {e}");
        127
    })
}

/// Punkt wejścia z main.rs: `zlom --sandbox[=TRYB] ...`.
pub fn run(args: &[String], unsafe_flag: bool, cli_mode: Option<SandboxMode>) -> i32 {
    let mut options = match parse_args(args, cli_mode) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("zlom: {message}");
            return 2;
        }
    };
    options.unsafe_mode |= unsafe_flag;
    let defaults = load_defaults();
    let env_mode = std::env::var("ZLOM_SANDBOX_MODE").ok();
    let mode = match resolve_mode(
        options.mode,
        env_mode.as_deref(),
        defaults.mode.as_deref(),
        true,
    ) {
        Ok(mode) => mode,
        Err(message) => {
            eprintln!("zlom: {message}");
            return 2;
        }
    };
    if mode == SandboxMode::Off && (options.timeout_explicit || options.clean_explicit) {
        eprintln!(
            "zlom: tryb piaskownicy off (config/env) nie łączy się z --timeout/--clean-env; \
             podaj jawnie --sandbox=limits albo --sandbox=full"
        );
        return 2;
    }
    if options.mode.is_none() && mode != SandboxMode::Limits {
        eprintln!("zlom: piaskownica: tryb {} (config/env)", mode.name());
    }
    match current_exe() {
        Ok(exe) => run_resolved(&exe, &options, mode, &defaults),
        Err(code) => code,
    }
}

/// Zwykłe `zlom skrypt`: gdy config/env ustawia tryb inny niż off,
/// uruchamia skrypt w piaskownicy i zwraca Some(kod). None = wołający
/// wykonuje skrypt normalnie (off albo już jesteśmy w piaskownicy).
pub fn maybe_run_script(path: &str, args: &[String], unsafe_flag: bool) -> Option<i32> {
    if std::env::var_os("ZLOM_SANDBOX_ACTIVE").is_some() {
        return None;
    }
    let defaults = load_defaults();
    let env_mode = std::env::var("ZLOM_SANDBOX_MODE").ok();
    let mode = match resolve_mode(None, env_mode.as_deref(), defaults.mode.as_deref(), false) {
        Ok(mode) => mode,
        Err(message) => {
            eprintln!("zlom: {message}");
            return Some(2);
        }
    };
    if mode == SandboxMode::Off {
        return None;
    }
    eprintln!("zlom: piaskownica: tryb {} (config/env)", mode.name());
    let options = SandboxOptions {
        mode: Some(mode),
        unsafe_mode: unsafe_flag,
        script: path.to_string(),
        args: args.to_vec(),
        ..SandboxOptions::default()
    };
    Some(match current_exe() {
        Ok(exe) => run_resolved(&exe, &options, mode, &defaults),
        Err(code) => code,
    })
}

/// Uruchamia skrypt binarką `exe` w trybie limits (zgodność z testami
/// i starszym wywołaniem); tryb z opcji, bez configu.
#[allow(dead_code)] // używane przez testy jednostkowe
pub fn run_with_exe(exe: &Path, options: &SandboxOptions) -> i32 {
    let mode = options.mode.unwrap_or(SandboxMode::Limits);
    run_resolved(exe, options, mode, &SandboxDefaults::default())
}

fn effective_timeout(options: &SandboxOptions, defaults: &SandboxDefaults) -> Option<u64> {
    if options.timeout_explicit {
        options.timeout_secs
    } else if let Some(timeout) = defaults.timeout_secs {
        timeout
    } else {
        options.timeout_secs
    }
}

fn effective_clean(options: &SandboxOptions, defaults: &SandboxDefaults) -> bool {
    if options.clean_explicit {
        options.clean_env
    } else {
        defaults.clean_env.unwrap_or(options.clean_env)
    }
}

fn run_resolved(
    exe: &Path,
    options: &SandboxOptions,
    mode: SandboxMode,
    defaults: &SandboxDefaults,
) -> i32 {
    match mode {
        SandboxMode::Off => run_child(exe, options, mode, None, false, None),
        SandboxMode::Limits => {
            // Bez setrlimit/grup procesów (Windows) limity byłyby
            // fikcją: jasny błąd i skrypt nie startuje, jak przy
            // niedostępnym `full`. Jawne --sandbox=off działa dalej.
            if !crate::os::capabilities().sandbox_limits {
                eprintln!(
                    "zlom: --sandbox=limits: niedostępne na tej platformie \
                     ({}-{}: brak setrlimit/grup procesów); skrypt NIE został \
                     uruchomiony (nie obniżam po cichu; jawne --sandbox=off \
                     uruchamia bez piaskownicy)",
                    std::env::consts::OS,
                    std::env::consts::ARCH
                );
                return 126;
            }
            run_child(
                exe,
                options,
                mode,
                effective_timeout(options, defaults),
                effective_clean(options, defaults),
                None,
            )
        }
        SandboxMode::Full => {
            let timeout = effective_timeout(options, defaults);
            match full::prepare(exe, options) {
                Ok(plan) => run_child(exe, options, mode, timeout, true, Some(plan)),
                Err(message) => {
                    eprintln!(
                        "zlom: --sandbox=full: niedostępne: {message}; \
                         skrypt NIE został uruchomiony (nie obniżam do limits)"
                    );
                    126
                }
            }
        }
    }
}

fn run_child(
    exe: &Path,
    options: &SandboxOptions,
    mode: SandboxMode,
    timeout_secs: Option<u64>,
    clean_env: bool,
    full_plan: Option<full::FullPlan>,
) -> i32 {
    let mut command = Command::new(if mode == SandboxMode::Full {
        Path::new("/zlom")
    } else {
        exe
    });
    if options.unsafe_mode {
        command.arg("--unsafe");
    }
    // `--` chroni przed skryptem o nazwie `-c`/`--unsafe` itd.:
    // dziecko zawsze traktuje następny argument jako plik skryptu.
    command.arg("--");
    if mode == SandboxMode::Full {
        let base = full_plan
            .as_ref()
            .map(|plan| plan.script_inside.clone())
            .unwrap_or_else(|| options.script.clone());
        command.arg(base);
    } else {
        command.arg(&options.script);
    }
    command.args(&options.args);
    command.stdin(Stdio::inherit());
    command.stdout(Stdio::inherit());
    command.stderr(Stdio::inherit());
    command.env("ZLOM_SANDBOX_ACTIVE", "1");
    command.env("ZLOM_SANDBOX_MODE", mode.name());
    if mode == SandboxMode::Full {
        command.env_clear();
        command.env("PATH", "/usr/bin:/bin");
        command.env("HOME", "/tmp");
        command.env("TMPDIR", "/tmp");
        for name in ["TERM", "LANG"] {
            if let Ok(value) = std::env::var(name) {
                let value: String = value
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(256)
                    .collect();
                command.env(name, value);
            }
        }
        command.env("ZLOM_SANDBOX_ACTIVE", "1");
        command.env("ZLOM_SANDBOX_MODE", "full");
    } else if clean_env {
        let env: Vec<(String, String)> = std::env::vars().collect();
        let borrowed: Vec<(&str, &str)> = env
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        command.env_clear();
        for (key, value) in clean_env_vars(borrowed) {
            command.env(key, value);
        }
        command.env("ZLOM_SANDBOX_ACTIVE", "1");
        command.env("ZLOM_SANDBOX_MODE", mode.name());
    }
    let skeleton = full_plan.as_ref().map(|plan| plan.skeleton.clone());
    #[cfg(unix)]
    unsafe {
        use std::os::unix::process::CommandExt;
        let plan = full_plan;
        command.pre_exec(move || {
            crate::sys::reset_child_signals();
            crate::sys::default_signal(crate::sys::SIGTERM);
            crate::sys::default_signal(crate::sys::SIGINT);
            // Własna grupa procesów: timeout/sygnał zabija też wnuki.
            crate::sys::setpgid(0, 0);
            if mode != SandboxMode::Off && !apply_limits(timeout_secs) {
                return Err(std::io::Error::from_raw_os_error(1));
            }
            if let Some(plan) = &plan {
                full::enter(plan)?;
            }
            Ok(())
        });
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            if mode == SandboxMode::Full {
                eprintln!(
                    "zlom: --sandbox=full: przygotowanie izolacji nie powiodło się ({e}); \
                     skrypt NIE został uruchomiony (nie obniżam do limits)"
                );
                cleanup_skeleton(skeleton.as_deref());
                return 126;
            }
            eprintln!("zlom: --sandbox: nie mogę uruchomić {}: {e}", exe.display());
            return 127;
        }
    };
    let code = if mode == SandboxMode::Off {
        match child.wait() {
            Ok(status) => exit_code(status),
            Err(_) => 127,
        }
    } else {
        wait_with_timeout(&mut child, timeout_secs)
    };
    cleanup_skeleton(skeleton.as_deref());
    code
}

fn cleanup_skeleton(skeleton: Option<&Path>) {
    if let Some(dir) = skeleton {
        // Szkielet to nasz prywatny katalog 0700 bez symlinków;
        // mounty żyły tylko w namespace dziecka.
        let _ = std::fs::remove_dir_all(dir);
    }
}

fn wait_with_timeout(child: &mut Child, timeout_secs: Option<u64>) -> i32 {
    crate::sys::install_sigint_trap();
    crate::sys::install_sigterm_trap();
    let _ = crate::sys::take_sigint();
    let _ = crate::sys::take_sigterm();
    let deadline = timeout_secs.map(|secs| Instant::now() + Duration::from_secs(secs));
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return exit_code(status),
            Ok(None) => {}
            Err(_) => return 127,
        }
        if crate::sys::take_sigint() {
            kill_group(child, crate::sys::SIGTERM);
            return finish_killed(child, 128 + crate::sys::SIGINT);
        }
        if crate::sys::take_sigterm() {
            kill_group(child, crate::sys::SIGTERM);
            return finish_killed(child, 128 + crate::sys::SIGTERM);
        }
        if let Some(deadline) = deadline {
            if Instant::now() >= deadline {
                eprintln!(
                    "zlom: --sandbox: przekroczono timeout {} s, zabijam skrypt",
                    timeout_secs.unwrap_or(0)
                );
                kill_group(child, crate::sys::SIGTERM);
                return finish_killed(child, 124);
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Po SIGTERM dajemy grupie 1 s łaski, potem SIGKILL.
fn finish_killed(child: &mut Child, code: i32) -> i32 {
    let grace_deadline = Instant::now() + Duration::from_secs(1);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return code,
            Ok(None) => {}
            Err(_) => return code,
        }
        if Instant::now() >= grace_deadline {
            kill_group(child, crate::sys::SIGKILL);
            let _ = child.wait();
            return code;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn kill_group(child: &Child, signal: i32) {
    let pid = child.id() as i32;
    if crate::sys::kill(-pid, signal).is_err() {
        let _ = crate::sys::kill(pid, signal);
    }
}

fn exit_code(status: std::process::ExitStatus) -> i32 {
    if let Some(code) = status.code() {
        return code;
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return 128 + signal;
        }
    }
    127
}

// ---------------------------------------------------------------------------
// full: namespaces + chroot + seccomp (Linux x86_64/aarch64, własne FFI)
// ---------------------------------------------------------------------------

mod full {
    use super::SandboxOptions;
    use std::ffi::CString;
    use std::path::{Path, PathBuf};

    pub struct FullPlan {
        pub skeleton: PathBuf,
        pub script_inside: String,
        #[cfg(all(unix, target_os = "linux"))]
        inner: linux::Plan,
    }

    pub fn prepare(exe: &Path, options: &SandboxOptions) -> Result<FullPlan, String> {
        #[cfg(all(unix, target_os = "linux"))]
        {
            linux::prepare(exe, options)
        }
        #[cfg(not(all(unix, target_os = "linux")))]
        {
            let _ = (exe, options);
            Err("full wymaga Linuksa (namespaces/chroot/seccomp); \
                 na tej platformie (w tym Termux/Android bez wsparcia jądra/SELinux) \
                 jest niedostępne"
                .to_string())
        }
    }

    /// Wchodzi do izolacji w pre_exec dziecka. Błąd = spawn się nie
    /// udaje albo dziecko kończy 126; skrypt nigdy nie startuje
    /// w słabszym trybie.
    pub fn enter(plan: &FullPlan) -> std::io::Result<()> {
        #[cfg(all(unix, target_os = "linux"))]
        {
            linux::enter(&plan.inner)
        }
        #[cfg(not(all(unix, target_os = "linux")))]
        {
            let _ = plan;
            Err(std::io::Error::from_raw_os_error(38))
        }
    }

    #[cfg(all(unix, target_os = "linux"))]
    mod linux {
        use super::super::SandboxOptions;
        use super::{CString, FullPlan, Path, PathBuf};

        // Flagi mount(2) / unshare(2).
        const MS_RDONLY: usize = 1;
        const MS_NOSUID: usize = 2;
        const MS_NODEV: usize = 4;
        const MS_NOEXEC: usize = 8;
        const MS_REMOUNT: usize = 32;
        const MS_BIND: usize = 4096;
        const MS_REC: usize = 16384;
        const MS_PRIVATE: usize = 262144;
        const CLONE_NEWNS: i32 = 0x00020000;
        const CLONE_NEWUTS: i32 = 0x04000000;
        const CLONE_NEWIPC: i32 = 0x08000000;
        const CLONE_NEWUSER: i32 = 0x10000000;
        const CLONE_NEWPID: i32 = 0x20000000;
        const CLONE_NEWNET: i32 = 0x40000000;
        const CLONE_NEWCGROUP: i32 = 0x02000000;

        mod ffi {
            use std::os::raw::{c_char, c_int, c_void};
            extern "C" {
                pub fn unshare(flags: c_int) -> c_int;
                pub fn mount(
                    source: *const c_char,
                    target: *const c_char,
                    fstype: *const c_char,
                    flags: usize,
                    data: *const c_void,
                ) -> c_int;
                pub fn chroot(path: *const c_char) -> c_int;
                pub fn chdir(path: *const c_char) -> c_int;
                pub fn setuid(uid: u32) -> c_int;
                pub fn setgid(gid: u32) -> c_int;
                pub fn getgid() -> u32;
                pub fn prctl(
                    option: c_int,
                    arg2: usize,
                    arg3: usize,
                    arg4: usize,
                    arg5: usize,
                ) -> c_int;
                pub fn syscall(num: i64, ...) -> i64;
                pub fn fork() -> c_int;
                pub fn waitpid(pid: c_int, status: *mut c_int, options: c_int) -> c_int;
                pub fn _exit(code: c_int) -> !;
                pub fn close(fd: c_int) -> c_int;
                pub fn open(path: *const c_char, flags: c_int, ...) -> c_int;
                pub fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
                #[cfg(target_os = "android")]
                pub fn __errno() -> *mut c_int;
                #[cfg(not(target_os = "android"))]
                pub fn __errno_location() -> *mut c_int;
            }
            pub fn errno() -> i32 {
                #[cfg(target_os = "android")]
                unsafe {
                    *__errno()
                }
                #[cfg(not(target_os = "android"))]
                unsafe {
                    *__errno_location()
                }
            }
        }

        pub struct MountOp {
            source: Option<CString>,
            target: CString,
            fstype: Option<CString>,
            flags: usize,
            data: Option<CString>,
        }

        #[repr(C)]
        struct SockFilter {
            code: u16,
            jt: u8,
            jf: u8,
            k: u32,
        }
        #[repr(C)]
        struct SockFprog {
            len: u16,
            filter: *const SockFilter,
        }
        // Plan żyje w pre_exec jednego dziecka; wskaźnik w SockFprog
        // budujemy dopiero przy instalacji filtra z Vec<SockFilter>.
        pub struct Plan {
            mounts: Vec<MountOp>,
            root: CString,
            proc_target: CString,
            work_dir: CString,
            uid_map: CString,
            gid_map: CString,
            filter: Vec<SockFilter>,
        }

        fn cstring(path: &Path) -> Result<CString, String> {
            CString::new(path.as_os_str().to_string_lossy().as_bytes())
                .map_err(|_| format!("ścieżka ze znakiem NUL: {}", path.display()))
        }

        fn private_temp_root() -> Result<PathBuf, String> {
            let base = std::env::var_os("TMPDIR")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .unwrap_or_else(|| PathBuf::from("/tmp"));
            let mut random = [0u8; 8];
            let seed = if std::fs::File::open("/dev/urandom")
                .and_then(|mut f| {
                    use std::io::Read;
                    f.read_exact(&mut random)
                })
                .is_ok()
            {
                u64::from_ne_bytes(random)
            } else {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos() as u64)
                    .unwrap_or(0)
                    ^ ((std::process::id() as u64) << 32)
            };
            for attempt in 0..32u64 {
                let dir = base.join(format!(
                    "zlom-sandbox-full-{}-{:016x}",
                    std::process::id(),
                    seed.wrapping_add(attempt.wrapping_mul(0x9e3779b97f4a7c15))
                ));
                let mut builder = std::fs::DirBuilder::new();
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
                if builder.create(&dir).is_ok() {
                    return Ok(dir);
                }
            }
            Err("nie udało się utworzyć prywatnego katalogu korzenia".to_string())
        }

        /// Denylista syscalli dla architektury; None = architektura
        /// nieobsługiwana (full niedostępne, bez downgrade).
        fn seccomp_filter() -> Option<Vec<SockFilter>> {
            // (AUDIT_ARCH, SYS_seccomp, SYS_capset, zakazane numery)
            let (arch, deny): (u32, &[u32]) = if cfg!(target_arch = "x86_64") {
                (
                    0xC000_003E,
                    &[
                        101, 103, 104, 105, 106, 117, 126, // ptrace/syslog/moduty/capset*
                        153, 154, 155, 159, 161, 163, 164, 165, 166, 167, 168, 169, 172, 173, 174,
                        175, 176, 177, 179, 180, 212, 227, 246, 248, 249, 250, 272, 298, 303, 304,
                        308, 310, 311, 313, 320, 321, 323, 425, 426, 427, 428, 429, 430, 431, 432,
                        433, 442,
                    ],
                )
            } else if cfg!(target_arch = "aarch64") {
                (
                    0xC000_00B7,
                    &[
                        39, 40, 41, 51, 58, 60, 89, 97, 104, 105, 106, 113, 116, 117, 142, 170,
                        171, 217, 218, 219, 224, 225, 241, 264, 265, 268, 270, 271, 273, 280, 282,
                        294, 425, 426, 427, 428, 429, 430, 431, 432, 433, 442,
                    ],
                )
            } else {
                return None;
            };
            // *capset (126 x86_64) celowo NIE jest na liście powyżej
            // w praktyce: usuwamy go, bo sami go wołamy przed filtrem,
            // a po filtrze skrypt mógłby tylko zrzucić własne caps.
            let deny: Vec<u32> = deny.iter().copied().filter(|n| *n != 126).collect();
            const BPF_LD_W_ABS: u16 = 0x20;
            const BPF_JMP_JEQ_K: u16 = 0x15;
            const BPF_RET_K: u16 = 0x06;
            const SECCOMP_RET_KILL_PROCESS: u32 = 0x8000_0000;
            const SECCOMP_RET_ERRNO_EPERM: u32 = 0x0005_0001;
            const SECCOMP_RET_ALLOW: u32 = 0x7fff_0000;
            let mut filter = vec![
                // arch = seccomp_data.arch (offset 4)
                SockFilter {
                    code: BPF_LD_W_ABS,
                    jt: 0,
                    jf: 0,
                    k: 4,
                },
                SockFilter {
                    code: BPF_JMP_JEQ_K,
                    jt: 1,
                    jf: 0,
                    k: arch,
                },
                SockFilter {
                    code: BPF_RET_K,
                    jt: 0,
                    jf: 0,
                    k: SECCOMP_RET_KILL_PROCESS,
                },
                // nr = seccomp_data.nr (offset 0)
                SockFilter {
                    code: BPF_LD_W_ABS,
                    jt: 0,
                    jf: 0,
                    k: 0,
                },
            ];
            // Układ: [porównania...] [ALLOW] [ERRNO]; skok jt liczymy
            // do instrukcji ERRNO na końcu.
            let errno_index = 4 + deny.len() + 1;
            for (i, nr) in deny.iter().enumerate() {
                let here = 4 + i;
                let jt = (errno_index - here - 1) as u8;
                filter.push(SockFilter {
                    code: BPF_JMP_JEQ_K,
                    jt,
                    jf: 0,
                    k: *nr,
                });
            }
            filter.push(SockFilter {
                code: BPF_RET_K,
                jt: 0,
                jf: 0,
                k: SECCOMP_RET_ALLOW,
            });
            filter.push(SockFilter {
                code: BPF_RET_K,
                jt: 0,
                jf: 0,
                k: SECCOMP_RET_ERRNO_EPERM,
            });
            Some(filter)
        }

        pub fn prepare(exe: &Path, options: &SandboxOptions) -> Result<FullPlan, String> {
            let filter = seccomp_filter().ok_or_else(|| {
                "seccomp: nieobsługiwana architektura (full wymaga x86_64/aarch64)".to_string()
            })?;
            if !Path::new("/usr").is_dir() {
                return Err("brak /usr w układzie systemu (np. Termux) — nie mam czego \
                     zamontować read-only w korzeniu"
                    .to_string());
            }
            let exe_real = std::fs::canonicalize(exe)
                .map_err(|e| format!("binarka zlom {}: {e}", exe.display()))?;
            let script_real = std::fs::canonicalize(&options.script)
                .map_err(|e| format!("skrypt {}: {e}", options.script))?;
            if !script_real.is_file() {
                return Err(format!(
                    "skrypt {} nie jest zwykłym plikiem",
                    options.script
                ));
            }
            let base = script_real
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .filter(|n| !n.is_empty() && !n.contains('/'))
                .ok_or("skrypt bez nazwy pliku")?;
            if crate::sys::getuid() == 0 {
                eprintln!(
                    "zlom: --sandbox=full: UWAGA: działasz jako root; mapowanie uid \
                     daje prawdziwego roota na hoście, izolacja jest słabsza"
                );
            }
            let skeleton = private_temp_root()?;
            let build = |skeleton: &Path| -> Result<Plan, String> {
                for dir in [
                    "usr", "lib", "lib64", "bin", "sbin", "etc", "etc/ssl", "proc", "dev", "tmp",
                    "work",
                ] {
                    std::fs::create_dir_all(skeleton.join(dir))
                        .map_err(|e| format!("korzeń piaskownicy: {e}"))?;
                }
                // Placeholdery pod bind-mounty plików.
                for file in [
                    "zlom",
                    "dev/null",
                    "dev/zero",
                    "dev/full",
                    "dev/random",
                    "dev/urandom",
                    "dev/tty",
                ] {
                    std::fs::write(skeleton.join(file), b"")
                        .map_err(|e| format!("korzeń piaskownicy: {e}"))?;
                }
                let script_placeholder = skeleton.join("work").join(&base);
                std::fs::write(&script_placeholder, b"")
                    .map_err(|e| format!("korzeń piaskownicy: {e}"))?;

                let mut mounts: Vec<MountOp> = Vec::new();
                let mut op = |source: Option<PathBuf>,
                              target: PathBuf,
                              fstype: Option<&str>,
                              flags: usize,
                              data: Option<&str>|
                 -> Result<(), String> {
                    mounts.push(MountOp {
                        source: source.as_deref().map(cstring).transpose()?,
                        target: cstring(&target)?,
                        fstype: fstype.map(|f| CString::new(f).unwrap()),
                        flags,
                        data: data.map(|d| CString::new(d).unwrap()),
                    });
                    Ok(())
                };
                // Mounty prywatne: nic nie wycieka do hosta.
                op(None, PathBuf::from("/"), None, MS_REC | MS_PRIVATE, None)?;
                // System read-only.
                for dir in ["usr", "lib", "lib64", "bin", "sbin"] {
                    let host = Path::new("/").join(dir);
                    if host.exists() {
                        let source = std::fs::canonicalize(&host).unwrap_or(host);
                        let target = skeleton.join(dir);
                        op(Some(source), target.clone(), None, MS_BIND | MS_REC, None)?;
                        op(
                            None,
                            target,
                            None,
                            MS_BIND | MS_REMOUNT | MS_RDONLY | MS_NOSUID | MS_NODEV,
                            None,
                        )?;
                    }
                }
                if Path::new("/etc/ssl").exists() {
                    let target = skeleton.join("etc/ssl");
                    op(
                        Some(PathBuf::from("/etc/ssl")),
                        target.clone(),
                        None,
                        MS_BIND | MS_REC,
                        None,
                    )?;
                    op(
                        None,
                        target,
                        None,
                        MS_BIND | MS_REMOUNT | MS_RDONLY | MS_NOSUID | MS_NODEV | MS_NOEXEC,
                        None,
                    )?;
                }
                // Binarka i sam plik skryptu (nie katalog skryptu).
                op(
                    Some(exe_real.clone()),
                    skeleton.join("zlom"),
                    None,
                    MS_BIND,
                    None,
                )?;
                op(
                    None,
                    skeleton.join("zlom"),
                    None,
                    MS_BIND | MS_REMOUNT | MS_RDONLY | MS_NOSUID | MS_NODEV,
                    None,
                )?;
                op(
                    Some(script_real.clone()),
                    script_placeholder.clone(),
                    None,
                    MS_BIND,
                    None,
                )?;
                op(
                    None,
                    script_placeholder,
                    None,
                    MS_BIND | MS_REMOUNT | MS_RDONLY | MS_NOSUID | MS_NODEV | MS_NOEXEC,
                    None,
                )?;
                // Minimalne /dev.
                for dev in ["null", "zero", "full", "random", "urandom", "tty"] {
                    let host = Path::new("/dev").join(dev);
                    if host.exists() {
                        let target = skeleton.join("dev").join(dev);
                        op(Some(host), target.clone(), None, MS_BIND, None)?;
                        op(
                            None,
                            target,
                            None,
                            MS_BIND | MS_REMOUNT | MS_NOSUID | MS_NOEXEC,
                            None,
                        )?;
                    }
                }
                // /tmp tmpfs.
                op(
                    Some(PathBuf::from("tmpfs")),
                    skeleton.join("tmp"),
                    Some("tmpfs"),
                    MS_NOSUID | MS_NODEV | MS_NOEXEC,
                    Some("size=64m,mode=1777"),
                )?;
                // Korzeń bind na siebie (remount ro dopiero w dziecku,
                // po zamontowaniu /proc).
                op(
                    Some(skeleton.to_path_buf()),
                    skeleton.to_path_buf(),
                    None,
                    MS_BIND | MS_REC,
                    None,
                )?;

                let uid = crate::sys::getuid();
                let gid = unsafe { ffi::getgid() };
                Ok(Plan {
                    mounts,
                    root: cstring(skeleton)?,
                    proc_target: cstring(&skeleton.join("proc"))?,
                    work_dir: CString::new("/work").unwrap(),
                    uid_map: CString::new(format!("0 {uid} 1")).unwrap(),
                    gid_map: CString::new(format!("0 {gid} 1")).unwrap(),
                    filter,
                })
            };
            match build(&skeleton) {
                Ok(plan) => Ok(FullPlan {
                    skeleton,
                    script_inside: format!("/work/{base}"),
                    inner: plan,
                }),
                Err(message) => {
                    let _ = std::fs::remove_dir_all(&skeleton);
                    Err(message)
                }
            }
        }

        fn write_proc(path: &str, content: &CString) -> std::io::Result<()> {
            let c_path = CString::new(path).unwrap();
            unsafe {
                let fd = ffi::open(c_path.as_ptr(), 1); // O_WRONLY
                if fd < 0 {
                    return Err(std::io::Error::from_raw_os_error(ffi::errno()));
                }
                let bytes = content.as_bytes();
                let mut offset = 0usize;
                while offset < bytes.len() {
                    let written = ffi::write(
                        fd,
                        bytes[offset..].as_ptr() as *const std::os::raw::c_void,
                        bytes.len() - offset,
                    );
                    if written < 0 {
                        if ffi::errno() == 4 {
                            continue; // EINTR
                        }
                        let errno = ffi::errno();
                        ffi::close(fd);
                        return Err(std::io::Error::from_raw_os_error(errno));
                    }
                    if written == 0 {
                        ffi::close(fd);
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::WriteZero,
                            "zapis do /proc zwrócił 0",
                        ));
                    }
                    offset += written as usize;
                }
                ffi::close(fd);
            }
            Ok(())
        }

        fn do_mount(op: &MountOp) -> std::io::Result<()> {
            let source = op
                .source
                .as_ref()
                .map(|s| s.as_ptr())
                .unwrap_or(std::ptr::null());
            let fstype = op
                .fstype
                .as_ref()
                .map(|s| s.as_ptr())
                .unwrap_or(std::ptr::null());
            let data = op
                .data
                .as_ref()
                .map(|s| s.as_ptr() as *const std::os::raw::c_void)
                .unwrap_or(std::ptr::null());
            let result = unsafe { ffi::mount(source, op.target.as_ptr(), fstype, op.flags, data) };
            if result != 0 {
                return Err(std::io::Error::from_raw_os_error(ffi::errno()));
            }
            Ok(())
        }

        /// Błąd po forku: komunikat na stderr i _exit(126) — rodzic
        /// piaskownicy widzi kod 126, skrypt się nie uruchamia.
        fn fail_child(step: &str) -> ! {
            let errno = ffi::errno();
            let message = format!(
                "zlom: --sandbox=full: krok '{step}' nie powiódł się (errno {errno}); \
                 skrypt NIE został uruchomiony (nie obniżam do limits)\n"
            );
            unsafe {
                ffi::write(
                    2,
                    message.as_ptr() as *const std::os::raw::c_void,
                    message.len(),
                );
                ffi::_exit(126)
            }
        }

        /// Zamknij WSZYSTKIE odziedziczone fd > 2. Pętla 3..1024
        /// zostawiała uchwyty >=1024 (np. katalog hosta), przez które
        /// skrypt mógł wyjść z chroota przez /proc/self/fd/N.
        /// close_range(2) (Linux >=5.9), fallback szeroka pętla.
        unsafe fn close_inherited_fds() {
            let close_range_nr: i64 = if cfg!(target_arch = "arm") { 439 } else { 436 };
            let result = ffi::syscall(close_range_nr, 3i64, u32::MAX as i64, 0i64);
            if result != 0 {
                for fd in 3..=1_048_575 {
                    ffi::close(fd);
                }
            }
        }

        pub fn enter(plan: &Plan) -> std::io::Result<()> {
            // 1) Namespaces. CLONE_NEWPID działa dopiero na dzieci,
            //    dlatego niżej fork: wnuk jest pid 1 w nowym pid ns.
            let flags = CLONE_NEWUSER
                | CLONE_NEWNS
                | CLONE_NEWPID
                | CLONE_NEWNET
                | CLONE_NEWIPC
                | CLONE_NEWUTS
                | CLONE_NEWCGROUP;
            if unsafe { ffi::unshare(flags) } != 0 {
                return Err(std::io::Error::from_raw_os_error(ffi::errno()));
            }
            // 2) Mapowanie uid/gid: root w namespace = nasz uid/gid.
            write_proc("/proc/self/setgroups", &CString::new("deny").unwrap())?;
            write_proc("/proc/self/uid_map", &plan.uid_map)?;
            write_proc("/proc/self/gid_map", &plan.gid_map)?;
            // 3) Bind-mounty / tmpfs / prywatność mountów.
            for op in &plan.mounts {
                do_mount(op)?;
            }
            // 4) Fork: rodzic pośredni czeka i zwraca kod wnuka;
            //    wnuk (pid 1) kończy izolację i exec-uje zlom.
            let pid = unsafe { ffi::fork() };
            if pid < 0 {
                return Err(std::io::Error::from_raw_os_error(ffi::errno()));
            }
            if pid > 0 {
                // Pośrednik: zamknij odziedziczone fd (też rurę błędów
                // pre_exec, inaczej spawn() rodzica czekałby do końca
                // skryptu), czekaj na wnuka, wyjdź jego kodem.
                unsafe {
                    close_inherited_fds();
                    loop {
                        let mut status = 0i32;
                        let result = ffi::waitpid(pid, &mut status, 0);
                        if result == pid {
                            let low = status & 0x7f;
                            if low == 0 {
                                ffi::_exit((status >> 8) & 0xff);
                            } else {
                                ffi::_exit(128 + low);
                            }
                        }
                        if ffi::errno() != 4 {
                            ffi::_exit(126);
                        }
                    }
                }
            }
            // --- wnuk: pid 1 w nowym pid namespace ---
            // 5) Świeży /proc (widzi tylko procesy z namespace).
            let proc_op = MountOp {
                source: Some(CString::new("proc").unwrap()),
                target: plan.proc_target.clone(),
                fstype: Some(CString::new("proc").unwrap()),
                flags: MS_NOSUID | MS_NODEV | MS_NOEXEC,
                data: Some(CString::new("subset=pid").unwrap()),
            };
            if do_mount(&proc_op).is_err() {
                // Kontenery z maskowanym /proc (locked overmounts)
                // odrzucają świeży proc nawet z subset=pid. Pusty
                // tmpfs na /proc nie osłabia izolacji (nic z hosta
                // nie widać), tylko funkcjonalność — ostrzegamy
                // głośno, to nie jest obniżenie do limits.
                let empty_proc = MountOp {
                    source: Some(CString::new("tmpfs").unwrap()),
                    target: plan.proc_target.clone(),
                    fstype: Some(CString::new("tmpfs").unwrap()),
                    flags: MS_NOSUID | MS_NODEV | MS_NOEXEC,
                    data: Some(CString::new("size=1m,mode=555").unwrap()),
                };
                if do_mount(&empty_proc).is_err() {
                    fail_child("mount /proc");
                }
                let warning = "zlom: --sandbox=full: UWAGA: świeży /proc niedostępny \
                               w tym środowisku, /proc będzie pusty\n";
                unsafe {
                    ffi::write(
                        2,
                        warning.as_ptr() as *const std::os::raw::c_void,
                        warning.len(),
                    );
                }
            }
            // 6) Korzeń read-only, potem chroot.
            let root_ro = MountOp {
                source: None,
                target: plan.root.clone(),
                fstype: None,
                flags: MS_BIND | MS_REMOUNT | MS_RDONLY | MS_NOSUID | MS_NODEV,
                data: None,
            };
            if do_mount(&root_ro).is_err() {
                fail_child("remount korzenia read-only");
            }
            if unsafe { ffi::chroot(plan.root.as_ptr()) } != 0 {
                fail_child("chroot");
            }
            if unsafe { ffi::chdir(plan.work_dir.as_ptr()) } != 0 {
                fail_child("chdir /work");
            }
            // 7) Tożsamość roota w namespace, zrzut capabilities.
            unsafe {
                // Fail-closed: porażka któregokolwiek kroku tożsamości
                // lub zrzutu capabilities = skrypt się nie uruchamia.
                if ffi::setgid(0) != 0 {
                    fail_child("setgid(0)");
                }
                if ffi::setuid(0) != 0 {
                    fail_child("setuid(0)");
                }
                // PR_CAPBSET_DROP = 24. EINVAL = cap ponad cap_last_cap
                // (oczekiwane), każdy inny błąd jest krytyczny.
                for cap in 0..=63usize {
                    if ffi::prctl(24, cap, 0, 0, 0) != 0 && ffi::errno() != 22 {
                        fail_child("PR_CAPBSET_DROP");
                    }
                }
                // capset: wyczyść effective/permitted/inheritable.
                #[repr(C)]
                struct CapHeader {
                    version: u32,
                    pid: i32,
                }
                #[repr(C)]
                struct CapData {
                    effective: u32,
                    permitted: u32,
                    inheritable: u32,
                }
                let header = CapHeader {
                    version: 0x2008_0522,
                    pid: 0,
                };
                let data = [
                    CapData {
                        effective: 0,
                        permitted: 0,
                        inheritable: 0,
                    },
                    CapData {
                        effective: 0,
                        permitted: 0,
                        inheritable: 0,
                    },
                ];
                let capset_nr: i64 = if cfg!(target_arch = "x86_64") {
                    126
                } else {
                    91
                };
                if ffi::syscall(capset_nr, &header as *const CapHeader, data.as_ptr()) != 0 {
                    fail_child("capset");
                }
                // PR_SET_DUMPABLE=4 -> 0, PR_SET_NO_NEW_PRIVS=38 -> 1.
                if ffi::prctl(4, 0, 0, 0, 0) != 0 {
                    fail_child("PR_SET_DUMPABLE");
                }
                if ffi::prctl(38, 1, 0, 0, 0) != 0 {
                    fail_child("PR_SET_NO_NEW_PRIVS");
                }
            }
            // 8) Seccomp (denylista; arch mismatch = kill).
            let prog = SockFprog {
                len: plan.filter.len() as u16,
                filter: plan.filter.as_ptr(),
            };
            let seccomp_nr: i64 = if cfg!(target_arch = "x86_64") {
                317
            } else {
                277
            };
            let result = unsafe { ffi::syscall(seccomp_nr, 1i64, 0i64, &prog as *const SockFprog) };
            if result != 0 {
                fail_child("seccomp");
            }
            // 9) Zamknij odziedziczone fd > 2 (żaden uchwyt na hosta).
            unsafe {
                close_inherited_fds();
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parse_options() {
        let options = parse_args(&args(&["skrypt.zlom", "a", "b"]), None).unwrap();
        assert_eq!(options.mode, None);
        assert_eq!(options.timeout_secs, Some(DEFAULT_TIMEOUT_SECS));
        assert!(!options.clean_env);
        assert_eq!(options.script, "skrypt.zlom");
        assert_eq!(options.args, vec!["a", "b"]);

        let options = parse_args(
            &args(&["--timeout", "5", "--clean-env", "--", "-dziwna-nazwa.zlom"]),
            None,
        )
        .unwrap();
        assert_eq!(options.timeout_secs, Some(5));
        assert!(options.clean_env);
        assert_eq!(options.script, "-dziwna-nazwa.zlom");

        let options = parse_args(&args(&["--timeout=0", "s.zlom"]), None).unwrap();
        assert_eq!(options.timeout_secs, None);

        assert!(parse_args(&args(&[]), None).is_err());
        assert!(parse_args(&args(&["--timeout"]), None).is_err());
        assert!(parse_args(&args(&["--timeout", "abc", "s.zlom"]), None).is_err());
        assert!(parse_args(&args(&["--timeout", "999999", "s.zlom"]), None).is_err());
        assert!(parse_args(&args(&["--nieznana", "s.zlom"]), None).is_err());
        // Argumenty skryptu mogą zaczynać się od myślnika.
        let options = parse_args(&args(&["s.zlom", "--timeout", "5"]), None).unwrap();
        assert_eq!(options.args, vec!["--timeout", "5"]);
    }

    #[test]
    fn parse_modes_and_off_conflicts() {
        for (text, mode) in [
            ("full", SandboxMode::Full),
            ("limits", SandboxMode::Limits),
            ("off", SandboxMode::Off),
            ("FULL", SandboxMode::Full),
        ] {
            let options = parse_args(&args(&["s.zlom"]), SandboxMode::parse(text)).unwrap();
            assert_eq!(options.mode, Some(mode));
            let options = parse_args(&args(&[&format!("--mode={text}"), "s.zlom"]), None).unwrap();
            assert_eq!(options.mode, Some(mode));
        }
        assert!(parse_args(&args(&["--mode=mocny", "s.zlom"]), None).is_err());
        assert!(parse_args(&args(&["--mode"]), None).is_err());
        // off + timeout/clean-env = jawny błąd, nie ciche ignorowanie.
        assert!(parse_args(&args(&["--timeout", "5", "s.zlom"]), Some(SandboxMode::Off)).is_err());
        assert!(parse_args(&args(&["--clean-env", "s.zlom"]), Some(SandboxMode::Off)).is_err());
        assert!(parse_args(&args(&["s.zlom"]), Some(SandboxMode::Off)).is_ok());
    }

    #[test]
    fn resolve_mode_precedence() {
        // CLI wygrywa ze wszystkim.
        assert_eq!(
            resolve_mode(Some(SandboxMode::Off), Some("full"), Some("full"), true).unwrap(),
            SandboxMode::Off
        );
        // Env przed configiem.
        assert_eq!(
            resolve_mode(None, Some("limits"), Some("full"), false).unwrap(),
            SandboxMode::Limits
        );
        // Config przed domyślnym.
        assert_eq!(
            resolve_mode(None, None, Some("full"), false).unwrap(),
            SandboxMode::Full
        );
        // Domyślne: --sandbox -> limits, zwykły skrypt -> off.
        assert_eq!(
            resolve_mode(None, None, None, true).unwrap(),
            SandboxMode::Limits
        );
        assert_eq!(
            resolve_mode(None, None, None, false).unwrap(),
            SandboxMode::Off
        );
        // Nieznany tryb z env = błąd (nie fallback).
        assert!(resolve_mode(None, Some("mocny"), None, true).is_err());
    }

    #[test]
    fn cpu_and_clean_env() {
        assert_eq!(cpu_limit_secs(Some(5)), 10);
        assert_eq!(cpu_limit_secs(None), CPU_LIMIT_NO_TIMEOUT_SECS);
        assert_eq!(cpu_limit_secs(Some(u64::MAX)), u64::MAX);
        let cleaned = clean_env_vars([
            ("PATH", ".:/usr/bin::bin:/usr/bin"),
            ("SEKRET", "haslo"),
            ("HOME", "/home/a"),
            ("ZLOM_AUDIT", "1"),
            ("LANG", "pl_PL.UTF-8"),
        ]);
        assert_eq!(
            cleaned,
            vec![
                ("PATH".to_string(), "/usr/bin".to_string()),
                ("HOME".to_string(), "/home/a".to_string()),
                ("LANG".to_string(), "pl_PL.UTF-8".to_string()),
            ]
        );
        let cleaned = clean_env_vars([("HOME", "/home/a")]);
        assert_eq!(
            cleaned[0],
            ("PATH".to_string(), "/usr/bin:/bin".to_string())
        );
        assert_eq!(sanitize_path(""), "/usr/bin:/bin");
        assert_eq!(sanitize_path("/bin:/usr/bin"), "/bin:/usr/bin");
    }

    #[test]
    fn full_unavailable_is_error_not_downgrade() {
        // Brak skryptu / zła ścieżka: full odmawia (126), nie uruchamia
        // niczego w trybie limits.
        let options = SandboxOptions {
            mode: Some(SandboxMode::Full),
            script: "/nie-ma-takiego-skryptu-zlom.zlom".to_string(),
            ..SandboxOptions::default()
        };
        let exe = std::env::current_exe().unwrap();
        assert_eq!(run_with_exe(&exe, &options), 126);
        // prepare zwraca czytelny powód.
        let err = full::prepare(&exe, &options).err().unwrap_or_default();
        assert!(err.contains("skrypt"), "{err}");
    }
}

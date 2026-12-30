//! Piaskownica skryptów: `zlom --sandbox [--timeout N] [--clean-env]
//! [--unsafe] skrypt [argumenty]`.
//!
//! Skrypt uruchamiamy jako osobny proces potomny (ta sama binarka zlom)
//! z limitami zasobów przez setrlimit(2) w pre_exec:
//! - CPU: `--timeout` + 5 s zapasu (domyślnie timeout 30 s; przy
//!   `--timeout 0` limit CPU to 60 s — piaskownica zawsze ma jakiś sufit),
//! - pamięć wirtualna (RLIMIT_AS): 512 MiB,
//! - rozmiar pliku (RLIMIT_FSIZE): 64 MiB,
//! - otwarte pliki (RLIMIT_NOFILE): 256,
//! - procesy (RLIMIT_NPROC): 1024 — uwaga: ten limit liczy procesy
//!   całego użytkownika (per real uid), nie tylko dziecka, więc celowo
//!   jest wysoki; chroni przed bombą forkową, nie przed zwykłą pracą,
//! - zrzuty core: 0.
//!
//! Timeout ścienny: po `--timeout` sekundach wysyłamy SIGTERM do całej
//! grupy procesów dziecka (dziecko dostaje własną grupę), po 1 s łaski
//! SIGKILL; kod wyjścia 124 jak w `timeout(1)`. SIGINT/SIGTERM do
//! rodzica przekazujemy grupie dziecka (kod 128+sygnał).
//!
//! `--clean-env`: środowisko dziecka to tylko biała lista
//! PATH, HOME, TERM, LANG (brak PATH uzupełniamy `/usr/bin:/bin`).
//!
//! UCZCIWE LIMITY: to NIE jest izolacja przestrzeni nazw (namespace).
//! Skrypt działa jako ten sam użytkownik, w tym samym katalogu roboczym,
//! z dostępem do całego systemu plików i sieci, na ile pozwalają mu
//! uprawnienia konta. Limity zasobów i timeout ograniczają szkody
//! przypadkowe (zawieszenie, zalanie dysku, bomba forkowa), ale złośliwy
//! skrypt nadal może np. skasować pliki użytkownika. Do nieufnego kodu
//! użyj osobnego konta/kontenera/VM.

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub const DEFAULT_TIMEOUT_SECS: u64 = 30;
pub const CPU_LIMIT_NO_TIMEOUT_SECS: u64 = 60;
pub const MEMORY_LIMIT_BYTES: u64 = 512 * 1024 * 1024;
pub const FILE_SIZE_LIMIT_BYTES: u64 = 64 * 1024 * 1024;
pub const NOFILE_LIMIT: u64 = 256;
pub const NPROC_LIMIT: u64 = 1024;
/// Zmienne przepuszczane przy `--clean-env`.
pub const CLEAN_ENV_WHITELIST: [&str; 4] = ["PATH", "HOME", "TERM", "LANG"];

#[derive(Debug, Clone, PartialEq)]
pub struct SandboxOptions {
    /// None = bez timeoutu ściennego (`--timeout 0`).
    pub timeout_secs: Option<u64>,
    pub clean_env: bool,
    pub unsafe_mode: bool,
    pub script: String,
    pub args: Vec<String>,
}

/// Parsuje argumenty po `--sandbox`.
pub fn parse_args(args: &[String]) -> Result<SandboxOptions, String> {
    let mut options = SandboxOptions {
        timeout_secs: Some(DEFAULT_TIMEOUT_SECS),
        clean_env: false,
        unsafe_mode: false,
        script: String::new(),
        args: Vec::new(),
    };
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        match arg.as_str() {
            "--clean-env" => options.clean_env = true,
            "--unsafe" => options.unsafe_mode = true,
            "--timeout" => {
                let value = args
                    .get(i + 1)
                    .ok_or("--timeout wymaga liczby sekund")?;
                options.timeout_secs = parse_timeout(value)?;
                i += 1;
            }
            "--" => {
                i += 1;
                break;
            }
            _ if arg.starts_with("--timeout=") => {
                options.timeout_secs = parse_timeout(&arg["--timeout=".len()..])?;
            }
            _ if arg.starts_with('-') && arg.len() > 1 && options.script.is_empty() => {
                return Err(format!("nieznana opcja piaskownicy: {arg}"));
            }
            _ => break,
        }
        i += 1;
    }
    let rest = &args[i.min(args.len())..];
    let Some(script) = rest.first() else {
        return Err(
            "użycie: zlom --sandbox [--timeout N] [--clean-env] skrypt [argumenty]"
                .to_string(),
        );
    };
    options.script = script.clone();
    options.args = rest[1..].to_vec();
    Ok(options)
}

fn parse_timeout(value: &str) -> Result<Option<u64>, String> {
    match value.parse::<u64>() {
        Ok(0) => Ok(None),
        Ok(secs) => Ok(Some(secs)),
        Err(_) => Err(format!("--timeout: niepoprawna liczba sekund: {value}")),
    }
}

/// Limit CPU dla danych opcji (patrz nagłówek modułu).
pub fn cpu_limit_secs(timeout_secs: Option<u64>) -> u64 {
    match timeout_secs {
        Some(secs) => secs + 5,
        None => CPU_LIMIT_NO_TIMEOUT_SECS,
    }
}

/// Środowisko po `--clean-env`: tylko biała lista, w stałej kolejności;
/// brak PATH uzupełniamy domyślną ścieżką systemową.
pub fn clean_env_vars<'a, I>(env: I) -> Vec<(String, String)>
where
    I: IntoIterator<Item = (&'a str, &'a str)>,
{
    let env: Vec<(&str, &str)> = env.into_iter().collect();
    let mut out: Vec<(String, String)> = Vec::new();
    for name in CLEAN_ENV_WHITELIST {
        if let Some((_, value)) = env.iter().find(|(key, _)| *key == name) {
            out.push((name.to_string(), value.to_string()));
        }
    }
    if !out.iter().any(|(key, _)| key == "PATH") {
        out.insert(0, ("PATH".to_string(), "/usr/bin:/bin".to_string()));
    }
    out
}

/// Nakłada limity zasobów na bieżący proces (wywoływane w pre_exec
/// dziecka; tylko FFI, bez alokacji). Błędy poszczególnych limitów
/// ignorujemy — np. RLIMIT_AS bywa odrzucany na niektórych Androidach;
/// wtedy działają pozostałe limity i timeout.
pub fn apply_limits(timeout_secs: Option<u64>) {
    crate::sys::lower_rlimit(crate::sys::RLIMIT_CPU, cpu_limit_secs(timeout_secs));
    crate::sys::lower_rlimit(crate::sys::RLIMIT_AS, MEMORY_LIMIT_BYTES);
    crate::sys::lower_rlimit(crate::sys::RLIMIT_FSIZE, FILE_SIZE_LIMIT_BYTES);
    crate::sys::lower_rlimit(crate::sys::RLIMIT_NOFILE, NOFILE_LIMIT);
    crate::sys::lower_rlimit(crate::sys::RLIMIT_NPROC, NPROC_LIMIT);
    crate::sys::lower_rlimit(crate::sys::RLIMIT_CORE, 0);
}

/// Punkt wejścia z main.rs: argumenty po `--sandbox`.
pub fn run(args: &[String], unsafe_flag: bool) -> i32 {
    let mut options = match parse_args(args) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("zlom: {message}");
            return 2;
        }
    };
    options.unsafe_mode |= unsafe_flag;
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => {
            eprintln!("zlom: --sandbox: nie mogę ustalić ścieżki binarki: {e}");
            return 127;
        }
    };
    run_with_exe(&exe, &options)
}

/// Uruchamia skrypt w piaskownicy binarką `exe` (osobny parametr,
/// żeby testy mogły wskazać zbudowanego zloma).
pub fn run_with_exe(exe: &Path, options: &SandboxOptions) -> i32 {
    let mut command = Command::new(exe);
    if options.unsafe_mode {
        command.arg("--unsafe");
    }
    command.arg(&options.script);
    command.args(&options.args);
    command.stdin(Stdio::inherit());
    command.stdout(Stdio::inherit());
    command.stderr(Stdio::inherit());
    if options.clean_env {
        let env: Vec<(String, String)> = std::env::vars().collect();
        let borrowed: Vec<(&str, &str)> = env
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        command.env_clear();
        for (key, value) in clean_env_vars(borrowed) {
            command.env(key, value);
        }
    }
    let timeout_secs = options.timeout_secs;
    #[cfg(unix)]
    unsafe {
        use std::os::unix::process::CommandExt;
        command.pre_exec(move || {
            // Własna grupa procesów: timeout/sygnał zabija też wnuki
            // (np. `sleep` uruchomiony przez skrypt), nie tylko zloma.
            crate::sys::setpgid(0, 0);
            apply_limits(timeout_secs);
            Ok(())
        });
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            eprintln!("zlom: --sandbox: nie mogę uruchomić {}: {e}", exe.display());
            return 127;
        }
    };
    wait_with_timeout(&mut child, options.timeout_secs)
}

fn wait_with_timeout(child: &mut Child, timeout_secs: Option<u64>) -> i32 {
    // Sygnały do rodzica przekazujemy grupie dziecka, zamiast
    // osierocać je po śmierci rodzica.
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
    // Ujemny pid = cała grupa procesów dziecka (ustawiona w pre_exec).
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

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parse_options() {
        let options = parse_args(&args(&["skrypt.zlom", "a", "b"])).unwrap();
        assert_eq!(options.timeout_secs, Some(DEFAULT_TIMEOUT_SECS));
        assert!(!options.clean_env);
        assert_eq!(options.script, "skrypt.zlom");
        assert_eq!(options.args, vec!["a", "b"]);

        let options = parse_args(&args(&[
            "--timeout",
            "5",
            "--clean-env",
            "--",
            "-dziwna-nazwa.zlom",
        ]))
        .unwrap();
        assert_eq!(options.timeout_secs, Some(5));
        assert!(options.clean_env);
        assert_eq!(options.script, "-dziwna-nazwa.zlom");

        let options = parse_args(&args(&["--timeout=0", "s.zlom"])).unwrap();
        assert_eq!(options.timeout_secs, None);

        assert!(parse_args(&args(&[])).is_err());
        assert!(parse_args(&args(&["--timeout"])).is_err());
        assert!(parse_args(&args(&["--timeout", "abc", "s.zlom"])).is_err());
        assert!(parse_args(&args(&["--nieznana", "s.zlom"])).is_err());
        // Argumenty skryptu mogą zaczynać się od myślnika.
        let options = parse_args(&args(&["s.zlom", "--timeout", "5"])).unwrap();
        assert_eq!(options.args, vec!["--timeout", "5"]);
    }

    #[test]
    fn cpu_and_clean_env() {
        assert_eq!(cpu_limit_secs(Some(5)), 10);
        assert_eq!(cpu_limit_secs(None), CPU_LIMIT_NO_TIMEOUT_SECS);
        let cleaned = clean_env_vars([
            ("PATH", "/bin"),
            ("SEKRET", "haslo"),
            ("HOME", "/home/a"),
            ("ZLOM_AUDIT", "1"),
            ("LANG", "pl_PL.UTF-8"),
        ]);
        assert_eq!(
            cleaned,
            vec![
                ("PATH".to_string(), "/bin".to_string()),
                ("HOME".to_string(), "/home/a".to_string()),
                ("LANG".to_string(), "pl_PL.UTF-8".to_string()),
            ]
        );
        // Brak PATH: uzupełniamy domyślną.
        let cleaned = clean_env_vars([("HOME", "/home/a")]);
        assert_eq!(cleaned[0], ("PATH".to_string(), "/usr/bin:/bin".to_string()));
    }
}

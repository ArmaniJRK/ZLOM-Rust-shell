//! Automatyzacja ZLOM: zadania cykliczne (`cron`), kolejka zadań
//! (`queue`) i powiadomienia o błędach (`notify`).
//!
//! Builtiny i tryby CLI o tych samych nazwach (`zlom cron ...` itd.).
//! Stan w `~/.zlom/` (albo `$ZLOM_AUTOMATION_DIR`, ścieżka bezwzględna):
//! - `cron.rdza` / `queue.rdza` / `notify.rdza` — format `.rdza`
//!   (ten sam co config), pliki 0600 w katalogu 0700,
//! - `notifications.log` — dziennik powiadomień (0600),
//! - `cron.log` / `queue.log` — wyjście demonów `--detach` (0600),
//! - pliki `*.lock` (flock) i `*-daemon.pid` / `queue-worker.pid`.
//!
//! Zasady bezpieczeństwa (jak przy configu/wtyczkach, tylko ostrzej,
//! bo tu plik decyduje o wykonywaniu komend bez użytkownika):
//! - katalog `~/.zlom` musi należeć do użytkownika (albo roota)
//!   i nie być zapisywalny dla grupy/innych; tworzony jest 0700,
//! - plik stanu: symlink odrzucany (nigdy nie podążamy za nim),
//!   właściciel = bieżący uid, brak zapisu dla grupy/innych,
//!   limit 1 MiB; uszkodzony/nieznany wpis = błąd i nic się nie
//!   wykonuje (fail closed, bez cichego pomijania zadań),
//! - komenda zadania to komenda samego użytkownika (dodał ją
//!   świadomie przez `cron add`/`queue add`); `--script` wymaga
//!   pliku należącego do użytkownika, bez zapisu dla grupy/innych
//!   i bez symlinka — sprawdzane przy dodaniu i ponownie przed
//!   każdym uruchomieniem,
//! - zadania działają jako dziecko `zlom -c ...` / `zlom -- skrypt`
//!   ze stdin z /dev/null, oczyszczonym PATH (tylko wpisy
//!   bezwzględne) i strażnikiem w trybie ścisłym
//!   (`ZLOM_STRICT=1`: groźna komenda = odmowa), chyba że zadanie
//!   dodano jawnie z `--unsafe`,
//! - `--sandbox limits` nakłada limity zasobów (jak
//!   `zlom --sandbox=limits`), `--sandbox full` działa tylko dla
//!   `--script` i deleguje do `zlom --sandbox=full` (niedostępne
//!   full = jasny błąd 126, nigdy ciche obniżenie); `off` to jawny
//!   brak piaskownicy. `--timeout` zabija grupę procesów zadania
//!   (SIGTERM, potem SIGKILL), status 124 jak `timeout(1)`.
//!
//! Harmonogram cron: klasyczne 5 pól `min godz dzień-miesiąca
//! miesiąc dzień-tygodnia` (listy, zakresy, kroki `*/n`, nazwy
//! `jan`..`dec`/`sun`..`sat`; dzień miesiąca i tygodnia łączone
//! przez OR, gdy oba ograniczone — jak Vixie cron), aliasy
//! `@hourly/@daily/@weekly/@monthly/@yearly` oraz `@every <czas>`
//! (np. `cron add --every 5m -- komenda`). Czas lokalny. Pominięte
//! uruchomienia (daemon wyłączony) łączą się w jedno — bez
//! nadrabiania zaległości serią. `@reboot` nie jest wspierane.
//!
//! Daemon: `cron daemon` działa na pierwszym planie,
//! `cron daemon --detach` w tle (log `~/.zlom/cron.log`),
//! `cron daemon --stop` zatrzymuje; jeden daemon naraz (flock).
//! Bez daemona zadania wykonuje ręczne `cron run-due` (np. z
//! systemowego crona albo przy starcie powłoki) — samo dodanie
//! zadania niczego nie uruchamia w tle (opt-in).
//!
//! Kolejka: `queue run` / `queue worker` wykonują zadania
//! sekwencyjnie (jeden worker naraz, flock), wyższy `--priority`
//! najpierw, potem kolejność dodania. Statusy:
//! pending/running/done/failed/cancelled; `--retries N` ponawia
//! po błędzie co `--retry-delay` sekund. Zadanie `running` po
//! martwym workerze (pid nie istnieje) wraca do pending.
//!
//! Powiadomienia: domyślnie wyłączone (opt-in `notify on` albo
//! `ZLOM_NOTIFY=1`; `ZLOM_NOTIFY=0` wymusza wyłączenie). Błąd
//! zadania cron/kolejki, `watch --notify-on-error` i jawne
//! `notify run -- komenda` dają: wpis w `notifications.log`,
//! dzwonek terminala i — gdy dostępny zaufany `notify-send`
//! (albo `termux-notification` w Termuxie) — powiadomienie
//! pulpitu. Zadanie może wyłączyć powiadomienia `--no-notify`.

use crate::format::{parse, serialize, Assignment, Block, Document, Value};
use crate::shell::Shell;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const MAX_STORE_BYTES: u64 = 1024 * 1024;
pub const MAX_COMMAND_BYTES: usize = 8192;
pub const MAX_JOBS: usize = 1000;
const MAX_LOG_BYTES: u64 = 16 * 1024 * 1024;
const MAX_TIMEOUT_SECS: u64 = 7 * 86_400;

pub const CRON_USAGE: &str = "użycie: cron add [--name NAZWA] (--every CZAS | --schedule \"MIN GODZ DZIEN MIES DZIEN_TYG\" | @daily|@hourly|@weekly|@monthly|@yearly) [--script PLIK | -- KOMENDA...] [--cwd KATALOG] [--timeout S] [--sandbox full|limits|off] [--no-notify] [--unsafe] [--disabled]\n  cron list [--json] | show|run|enable|disable|remove <id|nazwa>\n  cron run-due [--dry-run] | daemon [--interval S] [--detach|--stop] [--max-ticks N] | status | path\n  przykład: cron add --every 5m --name kopia -- rsync -a ~/dok ~/kopia\n  przykład: cron add --schedule \"0 9 * * mon-fri\" -- echo praca";
pub const QUEUE_USAGE: &str = "użycie: queue add [--name NAZWA] [--script PLIK | -- KOMENDA...] [--cwd KATALOG] [--priority N] [--retries N] [--retry-delay S] [--delay S] [--timeout S] [--sandbox full|limits|off] [--no-notify] [--unsafe]\n  queue list [--json] | show|cancel|retry|remove <id|nazwa>\n  queue run [--once|--max N] | worker [--interval S] [--max-jobs N] [--detach|--stop] | clear [--done|--failed] | status | path";
pub const NOTIFY_USAGE: &str = "użycie: notify on [--no-bell] [--no-desktop] | off | status\n  notify send [--force] TREŚĆ... | test [TREŚĆ...] | log [N]\n  notify run -- KOMENDA...   (powiadom, gdy komenda zwróci błąd)";

// ---------------------------------------------------------------------------
// Typy
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct CronJob {
    pub id: u64,
    pub name: String,
    /// Kanoniczny harmonogram: "@every <sekundy>" albo 5 pól.
    pub schedule: String,
    pub command: String,
    pub script: String,
    pub cwd: String,
    pub enabled: bool,
    pub created: i64,
    pub last_run: i64,
    pub next_run: i64,
    pub last_status: i64,
    pub runs: u64,
    pub failures: u64,
    pub timeout: u64,
    pub sandbox: String,
    pub notify: bool,
    pub unsafe_mode: bool,
    pub running: bool,
    pub running_since: i64,
    pub owner_pid: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct QueueJob {
    pub id: u64,
    pub name: String,
    pub command: String,
    pub script: String,
    pub cwd: String,
    /// pending | running | done | failed | cancelled
    pub status: String,
    pub priority: i64,
    pub created: i64,
    pub attempts: u64,
    pub max_retries: u64,
    pub retry_delay: u64,
    pub next_attempt: i64,
    pub last_status: i64,
    pub started: i64,
    pub finished: i64,
    pub owner_pid: i64,
    pub timeout: u64,
    pub sandbox: String,
    pub notify: bool,
    pub unsafe_mode: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NotifySettings {
    pub enabled: bool,
    pub bell: bool,
    pub desktop: bool,
}

impl Default for NotifySettings {
    fn default() -> Self {
        NotifySettings {
            enabled: false,
            bell: true,
            desktop: true,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CronStore {
    pub next_id: u64,
    pub jobs: Vec<CronJob>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct QueueStore {
    pub next_id: u64,
    pub jobs: Vec<QueueJob>,
}

fn now_epoch() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn format_epoch(epoch: i64) -> String {
    if epoch <= 0 {
        return "-".to_string();
    }
    let (y, mo, d, h, mi, s) = crate::sys::local_time_parts(epoch);
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}")
}

fn home_of(shell: Option<&Shell>) -> Option<String> {
    shell
        .and_then(|s| s.get_var("HOME").map(|v| v.to_string()))
        .or_else(|| std::env::var("HOME").ok())
        .or_else(|| crate::os::home_dir().map(|p| p.to_string_lossy().to_string()))
        .filter(|h| !h.trim().is_empty())
}

/// Katalog stanu: `$ZLOM_AUTOMATION_DIR` (tylko bezwzględny),
/// inaczej `~/.zlom`.
pub fn automation_dir(shell: Option<&Shell>, home: &str) -> PathBuf {
    let override_dir = shell
        .and_then(|s| s.get_var("ZLOM_AUTOMATION_DIR").map(|v| v.to_string()))
        .or_else(|| std::env::var("ZLOM_AUTOMATION_DIR").ok());
    if let Some(dir) = override_dir {
        let path = PathBuf::from(dir.trim());
        if path.is_absolute() {
            return path;
        }
    }
    Path::new(home).join(".zlom")
}

fn cron_path(dir: &Path) -> PathBuf {
    dir.join("cron.rdza")
}
fn queue_path(dir: &Path) -> PathBuf {
    dir.join("queue.rdza")
}
fn notify_path(dir: &Path) -> PathBuf {
    dir.join("notify.rdza")
}
fn notifications_log_path(dir: &Path) -> PathBuf {
    dir.join("notifications.log")
}

// ---------------------------------------------------------------------------
// Blokady plików (flock) i bezpieczne IO stanu
// ---------------------------------------------------------------------------

#[cfg(unix)]
extern "C" {
    #[link_name = "flock"]
    fn flock_ffi(fd: i32, operation: i32) -> i32;
}

/// Blokada flock trzymana do końca zakresu (RAII). Na platformach
/// bez flock (Windows) jest no-op — udokumentowany limit, jak
/// przy historii; zadania nadal chroni zapis atomowy.
pub struct FileLock {
    #[cfg(unix)]
    #[allow(dead_code)]
    file: std::fs::File,
}

fn open_lock_file(path: &Path) -> Result<std::fs::File, String> {
    let mut options = std::fs::OpenOptions::new();
    options.create(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
        options.custom_flags(0o400000); // O_NOFOLLOW
    }
    let file = options
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let meta = file
        .metadata()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("{} nie jest zwykłym plikiem", path.display()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != crate::sys::getuid() || meta.mode() & 0o022 != 0 {
            return Err(format!(
                "{}: właściciel inny niż Ty albo zapis dla grupy/innych \
                 (usuń plik albo chmod 600 {})",
                path.display(),
                path.display()
            ));
        }
    }
    Ok(file)
}

impl FileLock {
    /// Blokada wyłączna, czeka aż wolna.
    pub fn acquire(path: &Path) -> Result<FileLock, String> {
        let file = open_lock_file(path)?;
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            loop {
                let rc = unsafe { flock_ffi(file.as_raw_fd(), 2) }; // LOCK_EX
                if rc == 0 {
                    break;
                }
                let errno = std::io::Error::last_os_error().raw_os_error();
                if errno != Some(4) {
                    // nie EINTR
                    return Err(format!("{}: flock: errno {:?}", path.display(), errno));
                }
            }
        }
        Ok(FileLock {
            #[cfg(unix)]
            file,
        })
    }

    /// Blokada wyłączna bez czekania: Ok(None) = ktoś ją trzyma.
    pub fn try_acquire(path: &Path) -> Result<Option<FileLock>, String> {
        let file = open_lock_file(path)?;
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            loop {
                let rc = unsafe { flock_ffi(file.as_raw_fd(), 2 | 4) }; // LOCK_EX|LOCK_NB
                if rc == 0 {
                    break;
                }
                let errno = std::io::Error::last_os_error().raw_os_error();
                match errno {
                    Some(4) => continue,         // EINTR
                    Some(11) => return Ok(None), // EWOULDBLOCK
                    other => {
                        return Err(format!("{}: flock: errno {:?}", path.display(), other));
                    }
                }
            }
        }
        Ok(Some(FileLock {
            #[cfg(unix)]
            file,
        }))
    }
}

/// Katalog stanu: tworzy 0700, istniejący musi być zaufany
/// (właściciel Ty/root, bez zapisu dla grupy/innych, nie symlink).
fn ensure_store_dir(dir: &Path) -> Result<(), String> {
    crate::secure_io::ensure_private_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if !crate::plugins::trusted_dir(dir) {
        return Err(format!(
            "katalog {} nie jest zaufany (właściciel inny niż Ty albo \
             zapis dla grupy/innych) — chmod 700 {}",
            dir.display(),
            dir.display()
        ));
    }
    Ok(())
}

/// Czyta plik stanu bez podążania za symlinkiem i z kontrolą
/// właściciela/uprawnień. Ok(None) = pliku nie ma.
fn load_store_text(path: &Path) -> Result<Option<String>, String> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    if meta.file_type().is_symlink() {
        return Err(format!(
            "{} jest symlinkiem — odmawiam (automatyzacja nie podąża \
             za symlinkami; usuń link albo przenieś plik)",
            path.display()
        ));
    }
    if !meta.is_file() {
        return Err(format!("{} nie jest zwykłym plikiem", path.display()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != crate::sys::getuid() {
            return Err(format!(
                "{} należy do innego użytkownika (uid {}) — odmawiam wykonania cudzych zadań",
                path.display(),
                meta.uid()
            ));
        }
        if meta.mode() & 0o022 != 0 {
            return Err(format!(
                "{} jest zapisywalny dla grupy/innych — chmod 600 {}",
                path.display(),
                path.display()
            ));
        }
    }
    if meta.len() > MAX_STORE_BYTES {
        return Err(format!(
            "{} przekracza limit {} bajtów",
            path.display(),
            MAX_STORE_BYTES
        ));
    }
    // Odczyt z uchwytu sprawdzonego fstatem; O_NOFOLLOW zamyka
    // wyścig podmiany na symlink między sprawdzeniem a otwarciem.
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(0o400000); // O_NOFOLLOW
    }
    let file = options
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let fmeta = file
            .metadata()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if !fmeta.is_file() || fmeta.uid() != crate::sys::getuid() || fmeta.mode() & 0o022 != 0 {
            return Err(format!(
                "{} zmienił się podczas odczytu — odmawiam",
                path.display()
            ));
        }
    }
    let bytes = crate::secure_io::read_capped_from(file, MAX_STORE_BYTES)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    String::from_utf8(bytes)
        .map_err(|_| format!("{} nie jest tekstem UTF-8", path.display()))
        .map(Some)
}

/// Zapis stanu: atomowy, 0600, bez podążania za symlinkiem
/// (istniejący symlink to błąd, nie cel zapisu).
fn save_store_text(path: &Path, text: &str) -> Result<(), String> {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err(format!(
                "{} jest symlinkiem — odmawiam zapisu",
                path.display()
            ));
        }
    }
    crate::secure_io::write_private_atomic(path, text.as_bytes(), 0o600)
        .map_err(|e| format!("{}: {e}", path.display()))
}

// ---------------------------------------------------------------------------
// Walidacja zadań
// ---------------------------------------------------------------------------

pub fn valid_job_name(name: &str) -> bool {
    name.len() <= 64 && crate::secure_io::valid_component_name(name)
}

/// Komenda zadania: jedna linia, bez znaków sterujących, limit
/// rozmiaru. Treści nie oceniamy — to komenda samego użytkownika;
/// katastrofalne wzorce zatrzyma strażnik w trybie ścisłym
/// przy wykonaniu (chyba że zadanie ma jawne --unsafe).
pub fn validate_command(command: &str) -> Result<String, String> {
    let command = command.trim();
    if command.is_empty() {
        return Err("pusta komenda".to_string());
    }
    if command.len() > MAX_COMMAND_BYTES {
        return Err(format!("komenda dłuższa niż {MAX_COMMAND_BYTES} bajtów"));
    }
    if command.chars().any(|c| c.is_control() && c != '\t') {
        return Err("komenda zawiera znaki sterujące (dozwolona jedna linia)".to_string());
    }
    Ok(command.to_string())
}

/// Skrypt zadania musi być własnym plikiem użytkownika: zwykły
/// plik, nie symlink, właściciel = bieżący uid, bez zapisu dla
/// grupy/innych. Zwraca ścieżkę kanoniczną do zapisania.
pub fn validate_script(path: &Path) -> Result<PathBuf, String> {
    let meta =
        std::fs::symlink_metadata(path).map_err(|e| format!("skrypt {}: {e}", path.display()))?;
    if meta.file_type().is_symlink() {
        return Err(format!(
            "skrypt {} jest symlinkiem — podaj prawdziwą ścieżkę pliku",
            path.display()
        ));
    }
    if !meta.is_file() {
        return Err(format!(
            "skrypt {} nie jest zwykłym plikiem",
            path.display()
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != crate::sys::getuid() {
            return Err(format!(
                "skrypt {} należy do innego użytkownika (uid {}) — automatyzacja wykonuje tylko Twoje skrypty",
                path.display(),
                meta.uid()
            ));
        }
        if meta.mode() & 0o022 != 0 {
            return Err(format!(
                "skrypt {} jest zapisywalny dla grupy/innych — chmod 600 {}",
                path.display(),
                path.display()
            ));
        }
    }
    if meta.len() > crate::secure_io::MAX_SCRIPT_BYTES {
        return Err(format!("skrypt {} jest za duży", path.display()));
    }
    std::fs::canonicalize(path).map_err(|e| format!("skrypt {}: {e}", path.display()))
}

/// Katalog roboczy zadania: istniejący katalog, zapisywany jako
/// ścieżka kanoniczna (daemon nie zależy od cwd wołającego).
pub fn validate_cwd(path: &Path) -> Result<PathBuf, String> {
    let canonical =
        std::fs::canonicalize(path).map_err(|e| format!("katalog {}: {e}", path.display()))?;
    if !canonical.is_dir() {
        return Err(format!("{} nie jest katalogiem", path.display()));
    }
    Ok(canonical)
}

fn validate_sandbox(mode: &str, has_script: bool) -> Result<String, String> {
    let mode = mode.trim().to_ascii_lowercase();
    match mode.as_str() {
        "full" | "limits" | "off" => {}
        _ => {
            return Err(format!(
                "nieznany tryb piaskownicy: {mode} (full|limits|off)"
            ))
        }
    }
    if mode == "full" && !has_script {
        return Err(
            "--sandbox full działa tylko z --script (izolacja widzi tylko plik skryptu); \
             dla komendy użyj --sandbox limits"
                .to_string(),
        );
    }
    Ok(mode)
}

/// Czas trwania: `30`, `30s`, `5m`, `2h`, `1d`, `1w` (goła liczba
/// = sekundy). Zwraca sekundy.
pub fn parse_duration(text: &str) -> Result<u64, String> {
    let text = text.trim().to_ascii_lowercase();
    if text.is_empty() {
        return Err("pusty czas".to_string());
    }
    let (digits, multiplier) = match text.chars().last().unwrap() {
        's' => (&text[..text.len() - 1], 1u64),
        'm' => (&text[..text.len() - 1], 60),
        'h' => (&text[..text.len() - 1], 3600),
        'd' => (&text[..text.len() - 1], 86_400),
        'w' => (&text[..text.len() - 1], 604_800),
        c if c.is_ascii_digit() => (text.as_str(), 1),
        _ => return Err(format!("nieprawidłowy czas: {text} (np. 30s, 5m, 2h, 1d)")),
    };
    let value: u64 = digits
        .parse()
        .map_err(|_| format!("nieprawidłowy czas: {text} (np. 30s, 5m, 2h, 1d)"))?;
    value
        .checked_mul(multiplier)
        .ok_or_else(|| format!("czas za duży: {text}"))
}

// ---------------------------------------------------------------------------
// Harmonogram cron
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum Schedule {
    Every(u64),
    Calendar {
        minute: Vec<bool>,
        hour: Vec<bool>,
        day_of_month: Vec<bool>,
        month: Vec<bool>,
        day_of_week: Vec<bool>,
        dom_restricted: bool,
        dow_restricted: bool,
    },
}

const MONTH_NAMES: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];
const DOW_NAMES: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

fn parse_field(
    field: &str,
    min: u32,
    max: u32,
    names: Option<&[&str]>,
    label: &str,
) -> Result<Vec<bool>, String> {
    let mut set = vec![false; (max + 1) as usize];
    let value_of = |token: &str| -> Result<u32, String> {
        let lower = token.to_ascii_lowercase();
        if let Some(names) = names {
            if let Some(index) = names.iter().position(|n| *n == lower) {
                // Miesiące liczymy od 1, dni tygodnia od 0.
                return Ok(min + index as u32);
            }
        }
        token
            .parse::<u32>()
            .map_err(|_| format!("harmonogram: {label}: nieprawidłowa wartość '{token}'"))
    };
    for part in field.split(',') {
        if part.is_empty() {
            return Err(format!("harmonogram: {label}: pusta część w '{field}'"));
        }
        let (range, step) = match part.split_once('/') {
            Some((range, step)) => {
                let step: u32 = step
                    .parse()
                    .map_err(|_| format!("harmonogram: {label}: nieprawidłowy krok '{step}'"))?;
                if step == 0 {
                    return Err(format!("harmonogram: {label}: krok 0"));
                }
                (range, step)
            }
            None => (part, 1),
        };
        let (lo, hi) = if range == "*" {
            (min, max)
        } else if let Some((lo, hi)) = range.split_once('-') {
            (value_of(lo)?, value_of(hi)?)
        } else {
            let single = value_of(range)?;
            // `5/15` jak w cron: od 5 do końca zakresu co 15.
            if part.contains('/') {
                (single, max)
            } else {
                (single, single)
            }
        };
        if lo < min || hi > max || lo > hi {
            return Err(format!(
                "harmonogram: {label}: zakres {lo}-{hi} poza {min}-{max}"
            ));
        }
        let mut value = lo;
        while value <= hi {
            set[value as usize] = true;
            value += step;
        }
    }
    Ok(set)
}

/// Parsuje harmonogram do postaci kanonicznej zapisywanej w pliku.
/// Akceptuje `@every <czas>`, aliasy `@daily` itd. i 5 pól.
pub fn parse_schedule(text: &str) -> Result<(String, Schedule), String> {
    let text = text.trim();
    let lower = text.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("@every") {
        let rest = rest.trim();
        let secs = parse_duration(rest)?;
        if !(5..=366 * 86_400).contains(&secs) {
            return Err("@every: zakres 5s..366d".to_string());
        }
        return Ok((format!("@every {secs}"), Schedule::Every(secs)));
    }
    let expr = match lower.as_str() {
        "@hourly" => "0 * * * *",
        "@daily" | "@midnight" => "0 0 * * *",
        "@weekly" => "0 0 * * 0",
        "@monthly" => "0 0 1 * *",
        "@yearly" | "@annually" => "0 0 1 1 *",
        "@reboot" => {
            return Err(
                "@reboot nie jest wspierane (brak integracji ze startem systemu); \
                 użyj @every albo harmonogramu 5-polowego i daemona"
                    .to_string(),
            )
        }
        _ => text,
    };
    let fields: Vec<&str> = expr.split_whitespace().collect();
    if fields.len() != 5 {
        return Err(format!(
            "harmonogram musi mieć 5 pól (min godz dzień-miesiąca miesiąc dzień-tygodnia) \
             albo @every/@daily/...: '{text}'"
        ));
    }
    let minute = parse_field(fields[0], 0, 59, None, "minuta")?;
    let hour = parse_field(fields[1], 0, 23, None, "godzina")?;
    let day_of_month = parse_field(fields[2], 1, 31, None, "dzień miesiąca")?;
    let month = parse_field(fields[3], 1, 12, Some(&MONTH_NAMES), "miesiąc")?;
    // Dzień tygodnia 0-7 (0 i 7 = niedziela): parsujemy 0-7,
    // potem 7 składamy na 0.
    let mut day_of_week = parse_field(fields[4], 0, 7, Some(&DOW_NAMES), "dzień tygodnia")?;
    if day_of_week[7] {
        day_of_week[0] = true;
    }
    day_of_week.truncate(7);
    let schedule = Schedule::Calendar {
        minute,
        hour,
        day_of_month,
        month,
        day_of_week,
        dom_restricted: fields[2] != "*",
        dow_restricted: fields[4] != "*",
    };
    Ok((fields.join(" "), schedule))
}

/// Dni od 1970-01-01 dla daty cywilnej (algorytm H. Hinnanta).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Dzień tygodnia 0=niedziela dla daty cywilnej.
fn weekday_of(year: i32, month: u32, day: u32) -> usize {
    // 1970-01-01 to czwartek (4).
    (days_from_civil(year as i64, month, day) + 4).rem_euclid(7) as usize
}

impl Schedule {
    /// Najbliższe uruchomienie ściśle po `after` (epoch, czas
    /// lokalny). None = brak w ciągu 5 lat (np. 31 lutego).
    pub fn next_after(&self, after: i64) -> Option<i64> {
        match self {
            Schedule::Every(secs) => Some(after.saturating_add(*secs as i64)),
            Schedule::Calendar {
                minute,
                hour,
                day_of_month,
                month,
                day_of_week,
                dom_restricted,
                dow_restricted,
            } => {
                // Start od następnej pełnej minuty; krok minutowy.
                // Typowo < 1440 iteracji; najgorszy poprawny przypadek
                // (29 lutego) to ~2,1 mln tanich przeliczeń lokalnych.
                let mut candidate = after.div_euclid(60) * 60 + 60;
                let limit = candidate.saturating_add(5 * 366 * 86_400);
                while candidate <= limit {
                    let (y, mo, d, h, mi, _) = crate::sys::local_time_parts(candidate);
                    if minute[mi as usize] && hour[h as usize] && month[mo as usize] {
                        let dom_ok = day_of_month[d as usize];
                        let dow_ok = day_of_week[weekday_of(y, mo, d)];
                        let day_ok = if *dom_restricted && *dow_restricted {
                            dom_ok || dow_ok
                        } else {
                            dom_ok && dow_ok
                        };
                        if day_ok {
                            return Some(candidate);
                        }
                    }
                    candidate += 60;
                }
                None
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Serializacja .rdza
// ---------------------------------------------------------------------------

fn assignment(key: &str, value: Value) -> Assignment {
    Assignment {
        key: key.to_string(),
        value,
        line: 0,
    }
}
fn a_str(key: &str, value: &str) -> Assignment {
    assignment(key, Value::String(value.to_string()))
}
fn a_num(key: &str, value: i64) -> Assignment {
    assignment(key, Value::Number(value.to_string()))
}
fn a_bool(key: &str, value: bool) -> Assignment {
    assignment(key, Value::Bool(value))
}

fn check_keys(block: &Block, allowed: &[&str], what: &str) -> Result<(), String> {
    if !block.children.is_empty() {
        return Err(format!(
            "{what}: nieoczekiwany blok zagnieżdżony '{}'",
            block.children[0].name
        ));
    }
    for item in &block.assignments {
        if !allowed.contains(&item.key.as_str()) {
            return Err(format!(
                "{what}: nieznany klucz '{}' (linia {})",
                item.key, item.line
            ));
        }
    }
    Ok(())
}

fn get_str(block: &Block, key: &str, what: &str) -> Result<String, String> {
    match block.get(key) {
        None => Ok(String::new()),
        Some(Value::String(s)) | Some(Value::Ident(s)) => Ok(s.clone()),
        Some(_) => Err(format!("{what}: klucz '{key}' powinien być tekstem")),
    }
}

fn get_i64(block: &Block, key: &str, default: i64, what: &str) -> Result<i64, String> {
    match block.get(key) {
        None => Ok(default),
        Some(Value::Number(n)) => n
            .parse::<i64>()
            .map_err(|_| format!("{what}: klucz '{key}' nie jest liczbą całkowitą: '{n}'")),
        Some(_) => Err(format!("{what}: klucz '{key}' powinien być liczbą")),
    }
}

fn get_u64(block: &Block, key: &str, default: u64, max: u64, what: &str) -> Result<u64, String> {
    let value = get_i64(block, key, default as i64, what)?;
    if value < 0 || value as u64 > max {
        return Err(format!(
            "{what}: klucz '{key}' poza zakresem 0..{max}: {value}"
        ));
    }
    Ok(value as u64)
}

fn get_bool(block: &Block, key: &str, default: bool, what: &str) -> Result<bool, String> {
    match block.get(key) {
        None => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(format!("{what}: klucz '{key}' powinien być true/false")),
    }
}

fn meta_block(next_id: u64) -> Block {
    Block {
        name: "meta".to_string(),
        assignments: vec![a_num("next_id", next_id as i64)],
        children: Vec::new(),
        line: 0,
    }
}

fn parse_meta(document: &Document, what: &str) -> Result<u64, String> {
    let mut next_id = 1u64;
    let mut seen = false;
    for block in &document.blocks {
        match block.name.as_str() {
            "meta" => {
                if seen {
                    return Err(format!("{what}: powtórzony blok meta"));
                }
                seen = true;
                check_keys(block, &["next_id"], what)?;
                next_id = get_u64(block, "next_id", 1, i64::MAX as u64, what)?.max(1);
            }
            "job" => {}
            other => {
                return Err(format!(
                    "{what}: nieznany blok '{other}' (linia {})",
                    block.line
                ))
            }
        }
    }
    Ok(next_id)
}

fn validate_job_identity(
    id: u64,
    name: &str,
    command: &str,
    script: &str,
    sandbox: &str,
    what: &str,
) -> Result<(), String> {
    if id == 0 {
        return Err(format!("{what}: id zadania musi być dodatnie"));
    }
    if !name.is_empty() && !valid_job_name(name) {
        return Err(format!("{what}: nieprawidłowa nazwa zadania '{name}'"));
    }
    match (command.is_empty(), script.is_empty()) {
        (false, true) => {
            validate_command(command).map_err(|e| format!("{what}: {e}"))?;
        }
        (true, false) => {
            if script.chars().any(|c| c.is_control()) || script.len() > 4096 {
                return Err(format!("{what}: nieprawidłowa ścieżka skryptu"));
            }
        }
        _ => {
            return Err(format!(
                "{what}: zadanie musi mieć dokładnie jedno z command/script"
            ))
        }
    }
    validate_sandbox(sandbox, !script.is_empty()).map_err(|e| format!("{what}: {e}"))?;
    Ok(())
}

fn check_unique<'a>(items: impl Iterator<Item = (u64, &'a str)>, what: &str) -> Result<(), String> {
    let mut ids = Vec::new();
    let mut names = Vec::new();
    for (id, name) in items {
        if ids.contains(&id) {
            return Err(format!("{what}: powtórzone id zadania {id}"));
        }
        ids.push(id);
        if !name.is_empty() {
            if names.contains(&name) {
                return Err(format!("{what}: powtórzona nazwa zadania '{name}'"));
            }
            names.push(name);
        }
    }
    Ok(())
}

pub fn serialize_cron(store: &CronStore) -> String {
    let mut document = Document {
        blocks: vec![meta_block(store.next_id)],
    };
    for job in &store.jobs {
        document.blocks.push(Block {
            name: "job".to_string(),
            assignments: vec![
                a_num("id", job.id as i64),
                a_str("name", &job.name),
                a_str("schedule", &job.schedule),
                a_str("command", &job.command),
                a_str("script", &job.script),
                a_str("cwd", &job.cwd),
                a_bool("enabled", job.enabled),
                a_num("created", job.created),
                a_num("last_run", job.last_run),
                a_num("next_run", job.next_run),
                a_num("last_status", job.last_status),
                a_num("runs", job.runs as i64),
                a_num("failures", job.failures as i64),
                a_num("timeout", job.timeout as i64),
                a_str("sandbox", &job.sandbox),
                a_bool("notify", job.notify),
                a_bool("unsafe", job.unsafe_mode),
                a_bool("running", job.running),
                a_num("running_since", job.running_since),
                a_num("owner_pid", job.owner_pid),
            ],
            children: Vec::new(),
            line: 0,
        });
    }
    let mut text =
        String::from("# ZLOM cron — zadania cykliczne (zarządzaj: cron add/list/remove)\n");
    text.push_str(&serialize(&document));
    text
}

pub fn parse_cron(text: &str) -> Result<CronStore, String> {
    let document = parse(text).map_err(|e| format!("cron.rdza: błąd składni: {e}"))?;
    let mut store = CronStore {
        next_id: parse_meta(&document, "cron.rdza")?,
        jobs: Vec::new(),
    };
    for block in document.blocks_named("job") {
        check_keys(
            block,
            &[
                "id",
                "name",
                "schedule",
                "command",
                "script",
                "cwd",
                "enabled",
                "created",
                "last_run",
                "next_run",
                "last_status",
                "runs",
                "failures",
                "timeout",
                "sandbox",
                "notify",
                "unsafe",
                "running",
                "running_since",
                "owner_pid",
            ],
            "cron.rdza",
        )?;
        let job = CronJob {
            id: get_u64(block, "id", 0, i64::MAX as u64, "cron.rdza")?,
            name: get_str(block, "name", "cron.rdza")?,
            schedule: get_str(block, "schedule", "cron.rdza")?,
            command: get_str(block, "command", "cron.rdza")?,
            script: get_str(block, "script", "cron.rdza")?,
            cwd: get_str(block, "cwd", "cron.rdza")?,
            enabled: get_bool(block, "enabled", true, "cron.rdza")?,
            created: get_i64(block, "created", 0, "cron.rdza")?,
            last_run: get_i64(block, "last_run", 0, "cron.rdza")?,
            next_run: get_i64(block, "next_run", 0, "cron.rdza")?,
            last_status: get_i64(block, "last_status", -1, "cron.rdza")?,
            runs: get_u64(block, "runs", 0, i64::MAX as u64, "cron.rdza")?,
            failures: get_u64(block, "failures", 0, i64::MAX as u64, "cron.rdza")?,
            timeout: get_u64(block, "timeout", 0, MAX_TIMEOUT_SECS, "cron.rdza")?,
            sandbox: {
                let value = get_str(block, "sandbox", "cron.rdza")?;
                if value.is_empty() {
                    "off".to_string()
                } else {
                    value
                }
            },
            notify: get_bool(block, "notify", true, "cron.rdza")?,
            unsafe_mode: get_bool(block, "unsafe", false, "cron.rdza")?,
            running: get_bool(block, "running", false, "cron.rdza")?,
            running_since: get_i64(block, "running_since", 0, "cron.rdza")?,
            owner_pid: get_i64(block, "owner_pid", 0, "cron.rdza")?,
        };
        validate_job_identity(
            job.id,
            &job.name,
            &job.command,
            &job.script,
            &job.sandbox,
            "cron.rdza",
        )?;
        parse_schedule(&job.schedule).map_err(|e| format!("cron.rdza: zadanie {}: {e}", job.id))?;
        store.jobs.push(job);
    }
    if store.jobs.len() > MAX_JOBS {
        return Err(format!("cron.rdza: więcej niż {MAX_JOBS} zadań"));
    }
    check_unique(
        store.jobs.iter().map(|j| (j.id, j.name.as_str())),
        "cron.rdza",
    )?;
    if let Some(max_id) = store.jobs.iter().map(|j| j.id).max() {
        store.next_id = store.next_id.max(max_id + 1);
    }
    Ok(store)
}

pub fn serialize_queue(store: &QueueStore) -> String {
    let mut document = Document {
        blocks: vec![meta_block(store.next_id)],
    };
    for job in &store.jobs {
        document.blocks.push(Block {
            name: "job".to_string(),
            assignments: vec![
                a_num("id", job.id as i64),
                a_str("name", &job.name),
                a_str("command", &job.command),
                a_str("script", &job.script),
                a_str("cwd", &job.cwd),
                a_str("status", &job.status),
                a_num("priority", job.priority),
                a_num("created", job.created),
                a_num("attempts", job.attempts as i64),
                a_num("max_retries", job.max_retries as i64),
                a_num("retry_delay", job.retry_delay as i64),
                a_num("next_attempt", job.next_attempt),
                a_num("last_status", job.last_status),
                a_num("started", job.started),
                a_num("finished", job.finished),
                a_num("owner_pid", job.owner_pid),
                a_num("timeout", job.timeout as i64),
                a_str("sandbox", &job.sandbox),
                a_bool("notify", job.notify),
                a_bool("unsafe", job.unsafe_mode),
            ],
            children: Vec::new(),
            line: 0,
        });
    }
    let mut text = String::from("# ZLOM queue — kolejka zadań (zarządzaj: queue add/list/run)\n");
    text.push_str(&serialize(&document));
    text
}

pub fn parse_queue(text: &str) -> Result<QueueStore, String> {
    let document = parse(text).map_err(|e| format!("queue.rdza: błąd składni: {e}"))?;
    let mut store = QueueStore {
        next_id: parse_meta(&document, "queue.rdza")?,
        jobs: Vec::new(),
    };
    for block in document.blocks_named("job") {
        check_keys(
            block,
            &[
                "id",
                "name",
                "command",
                "script",
                "cwd",
                "status",
                "priority",
                "created",
                "attempts",
                "max_retries",
                "retry_delay",
                "next_attempt",
                "last_status",
                "started",
                "finished",
                "owner_pid",
                "timeout",
                "sandbox",
                "notify",
                "unsafe",
            ],
            "queue.rdza",
        )?;
        let job = QueueJob {
            id: get_u64(block, "id", 0, i64::MAX as u64, "queue.rdza")?,
            name: get_str(block, "name", "queue.rdza")?,
            command: get_str(block, "command", "queue.rdza")?,
            script: get_str(block, "script", "queue.rdza")?,
            cwd: get_str(block, "cwd", "queue.rdza")?,
            status: {
                let value = get_str(block, "status", "queue.rdza")?;
                if value.is_empty() {
                    "pending".to_string()
                } else {
                    value
                }
            },
            priority: get_i64(block, "priority", 0, "queue.rdza")?,
            created: get_i64(block, "created", 0, "queue.rdza")?,
            attempts: get_u64(block, "attempts", 0, 1_000_000, "queue.rdza")?,
            max_retries: get_u64(block, "max_retries", 0, 1000, "queue.rdza")?,
            retry_delay: get_u64(block, "retry_delay", 60, MAX_TIMEOUT_SECS, "queue.rdza")?,
            next_attempt: get_i64(block, "next_attempt", 0, "queue.rdza")?,
            last_status: get_i64(block, "last_status", -1, "queue.rdza")?,
            started: get_i64(block, "started", 0, "queue.rdza")?,
            finished: get_i64(block, "finished", 0, "queue.rdza")?,
            owner_pid: get_i64(block, "owner_pid", 0, "queue.rdza")?,
            timeout: get_u64(block, "timeout", 0, MAX_TIMEOUT_SECS, "queue.rdza")?,
            sandbox: {
                let value = get_str(block, "sandbox", "queue.rdza")?;
                if value.is_empty() {
                    "off".to_string()
                } else {
                    value
                }
            },
            notify: get_bool(block, "notify", true, "queue.rdza")?,
            unsafe_mode: get_bool(block, "unsafe", false, "queue.rdza")?,
        };
        validate_job_identity(
            job.id,
            &job.name,
            &job.command,
            &job.script,
            &job.sandbox,
            "queue.rdza",
        )?;
        if !matches!(
            job.status.as_str(),
            "pending" | "running" | "done" | "failed" | "cancelled"
        ) {
            return Err(format!(
                "queue.rdza: zadanie {}: nieznany status '{}'",
                job.id, job.status
            ));
        }
        if !(-100..=100).contains(&job.priority) {
            return Err(format!(
                "queue.rdza: zadanie {}: priority poza -100..100",
                job.id
            ));
        }
        store.jobs.push(job);
    }
    if store.jobs.len() > MAX_JOBS {
        return Err(format!("queue.rdza: więcej niż {MAX_JOBS} zadań"));
    }
    check_unique(
        store.jobs.iter().map(|j| (j.id, j.name.as_str())),
        "queue.rdza",
    )?;
    if let Some(max_id) = store.jobs.iter().map(|j| j.id).max() {
        store.next_id = store.next_id.max(max_id + 1);
    }
    Ok(store)
}

pub fn serialize_notify(settings: &NotifySettings) -> String {
    let document = Document {
        blocks: vec![Block {
            name: "notify".to_string(),
            assignments: vec![
                a_bool("enabled", settings.enabled),
                a_bool("bell", settings.bell),
                a_bool("desktop", settings.desktop),
            ],
            children: Vec::new(),
            line: 0,
        }],
    };
    let mut text = String::from("# ZLOM notify — powiadomienia o błędach (notify on/off/status)\n");
    text.push_str(&serialize(&document));
    text
}

pub fn parse_notify(text: &str) -> Result<NotifySettings, String> {
    let document = parse(text).map_err(|e| format!("notify.rdza: błąd składni: {e}"))?;
    let mut settings = NotifySettings::default();
    for block in &document.blocks {
        if block.name != "notify" {
            return Err(format!("notify.rdza: nieznany blok '{}'", block.name));
        }
        check_keys(block, &["enabled", "bell", "desktop"], "notify.rdza")?;
        settings.enabled = get_bool(block, "enabled", false, "notify.rdza")?;
        settings.bell = get_bool(block, "bell", true, "notify.rdza")?;
        settings.desktop = get_bool(block, "desktop", true, "notify.rdza")?;
    }
    Ok(settings)
}

fn load_cron(dir: &Path) -> Result<CronStore, String> {
    match load_store_text(&cron_path(dir))? {
        None => Ok(CronStore {
            next_id: 1,
            jobs: Vec::new(),
        }),
        Some(text) => parse_cron(&text),
    }
}
fn save_cron(dir: &Path, store: &CronStore) -> Result<(), String> {
    save_store_text(&cron_path(dir), &serialize_cron(store))
}
fn load_queue(dir: &Path) -> Result<QueueStore, String> {
    match load_store_text(&queue_path(dir))? {
        None => Ok(QueueStore {
            next_id: 1,
            jobs: Vec::new(),
        }),
        Some(text) => parse_queue(&text),
    }
}
fn save_queue(dir: &Path, store: &QueueStore) -> Result<(), String> {
    save_store_text(&queue_path(dir), &serialize_queue(store))
}
fn load_notify(dir: &Path) -> Result<NotifySettings, String> {
    match load_store_text(&notify_path(dir))? {
        None => Ok(NotifySettings::default()),
        Some(text) => parse_notify(&text),
    }
}
fn save_notify(dir: &Path, settings: &NotifySettings) -> Result<(), String> {
    save_store_text(&notify_path(dir), &serialize_notify(settings))
}

// ---------------------------------------------------------------------------
// Wykonywanie zadań
// ---------------------------------------------------------------------------

pub struct JobSpec {
    pub label: String,
    pub command: String,
    pub script: String,
    pub cwd: String,
    pub timeout: u64,
    pub sandbox: String,
    pub unsafe_mode: bool,
    /// Strażnik ścisły (zadania bez nadzoru); `notify run` na
    /// pierwszym planie działa jak zwykła komenda (ostrzeżenie).
    pub strict_guard: bool,
    /// Wartość ZLOM_CRON_JOB / ZLOM_QUEUE_JOB / ZLOM_NOTIFY_RUN.
    pub env_marker: (String, String),
}

fn job_env(shell: Option<&Shell>, home: &str) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = match shell {
        Some(shell) => shell.child_env(),
        None => std::env::vars().collect(),
    };
    let set = |env: &mut Vec<(String, String)>, key: &str, value: String| {
        env.retain(|(k, _)| k != key);
        env.push((key.to_string(), value));
    };
    set(&mut env, "HOME", home.to_string());
    let path = env
        .iter()
        .find(|(k, _)| k == "PATH")
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    set(&mut env, "PATH", crate::sandbox::sanitize_path(&path));
    env
}

/// Uruchamia zadanie jako dziecko bieżącej binarki zlom i czeka
/// na koniec (z timeoutem, gdy ustawiony). Wyjście dziedziczy
/// stdout/stderr procesu — w daemonie --detach trafia do logu.
pub fn run_job(spec: &JobSpec, shell: Option<&Shell>, home: &str, err: &mut dyn Write) -> i32 {
    // Ponowna walidacja tuż przed wykonaniem: skrypt mógł zostać
    // podmieniony/chmodowany po dodaniu zadania.
    if !spec.script.is_empty() {
        if let Err(e) = validate_script(Path::new(&spec.script)) {
            let _ = writeln!(err, "zlom: {}: {e}", spec.label);
            return 126;
        }
    } else if let Err(e) = validate_command(&spec.command) {
        let _ = writeln!(err, "zlom: {}: {e}", spec.label);
        return 126;
    }
    let cwd = if spec.cwd.is_empty() {
        PathBuf::from(home)
    } else {
        match validate_cwd(Path::new(&spec.cwd)) {
            Ok(dir) => dir,
            Err(e) => {
                let _ = writeln!(err, "zlom: {}: {e}", spec.label);
                return 126;
            }
        }
    };
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => {
            let _ = writeln!(err, "zlom: {}: current_exe: {e}", spec.label);
            return 127;
        }
    };
    let sandbox = spec.sandbox.as_str();
    if sandbox == "limits" && !crate::os::capabilities().sandbox_limits {
        let _ = writeln!(
            err,
            "zlom: {}: --sandbox limits niedostępne na tej platformie; zadanie NIE zostało \
             uruchomione (nie obniżam po cichu do off)",
            spec.label
        );
        return 126;
    }
    let mut command = std::process::Command::new(&exe);
    if spec.unsafe_mode {
        command.arg("--unsafe");
    }
    if sandbox == "full" {
        // Delegacja do istniejącej piaskownicy full (tylko skrypt,
        // wymuszone przy dodawaniu). Timeout 0 = bez timeoutu
        // ściennego, jawnie — inaczej domyślne 30 s sandboxa.
        command.arg("--sandbox=full");
        command.arg("--timeout");
        command.arg(spec.timeout.to_string());
        command.arg("--");
        command.arg(&spec.script);
    } else if !spec.script.is_empty() {
        command.arg("--");
        command.arg(&spec.script);
    } else {
        command.arg("-c");
        command.arg(&spec.command);
    }
    command.current_dir(&cwd);
    command.stdin(std::process::Stdio::null());
    command.stdout(std::process::Stdio::inherit());
    command.stderr(std::process::Stdio::inherit());
    command.env_clear();
    for (key, value) in job_env(shell, home) {
        command.env(key, value);
    }
    command.env("ZLOM_AUTOMATION", "1");
    command.env(&spec.env_marker.0, &spec.env_marker.1);
    if spec.unsafe_mode {
        command.env_remove("ZLOM_STRICT");
        command.env("ZLOM_UNSAFE", "1");
    } else if spec.strict_guard {
        // Strażnik ścisły: groźna komenda w zadaniu bez nadzoru
        // to odmowa, nie ostrzeżenie w logu.
        command.env("ZLOM_STRICT", "1");
        command.env_remove("ZLOM_UNSAFE");
    } else {
        command.env_remove("ZLOM_STRICT");
        command.env_remove("ZLOM_UNSAFE");
    }
    if sandbox != "full" {
        // Tryb zapisany w zadaniu jest rozstrzygający: config
        // sandbox.mode nie dokłada drugiej piaskownicy dziecku.
        command.env("ZLOM_SANDBOX_ACTIVE", "1");
        command.env("ZLOM_SANDBOX_MODE", sandbox);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let limits = sandbox == "limits";
        let timeout = spec.timeout;
        unsafe {
            command.pre_exec(move || {
                crate::sys::reset_child_signals();
                crate::sys::setpgid(0, 0);
                if limits
                    && !crate::sandbox::apply_limits(if timeout == 0 {
                        None
                    } else {
                        Some(timeout)
                    })
                {
                    return Err(std::io::Error::from_raw_os_error(1));
                }
                Ok(())
            });
        }
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            let _ = writeln!(
                err,
                "zlom: {}: nie mogę uruchomić {}: {e}",
                spec.label,
                exe.display()
            );
            return 127;
        }
    };
    wait_with_timeout(&mut child, spec.timeout, &spec.label, err)
}

fn wait_with_timeout(
    child: &mut std::process::Child,
    timeout_secs: u64,
    label: &str,
    err: &mut dyn Write,
) -> i32 {
    let deadline = if timeout_secs == 0 {
        None
    } else {
        Some(Instant::now() + Duration::from_secs(timeout_secs))
    };
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return crate::exec::exit_status_code(&status),
            Ok(None) => {}
            Err(e) => {
                let _ = writeln!(err, "zlom: {label}: wait: {e}");
                return 127;
            }
        }
        if let Some(deadline) = deadline {
            if Instant::now() >= deadline {
                let _ = writeln!(
                    err,
                    "zlom: {label}: timeout {timeout_secs} s — zabijam grupę procesów"
                );
                kill_child_group(child, crate::sys::SIGTERM);
                let grace = Instant::now() + Duration::from_secs(2);
                loop {
                    match child.try_wait() {
                        Ok(Some(_)) => return 124,
                        Ok(None) if Instant::now() < grace => {
                            std::thread::sleep(Duration::from_millis(20));
                        }
                        _ => break,
                    }
                }
                kill_child_group(child, crate::sys::SIGKILL);
                let _ = child.wait();
                return 124;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn kill_child_group(child: &std::process::Child, signal: i32) {
    #[cfg(unix)]
    {
        let pid = child.id() as i32;
        if crate::sys::kill(-pid, signal).is_err() {
            let _ = crate::sys::kill(pid, signal);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (child, signal);
    }
}

fn pid_alive(pid: i64) -> bool {
    if pid <= 0 {
        return false;
    }
    // ESRCH (3) = nie istnieje; EPERM (1) = istnieje, cudzy.
    match crate::sys::kill(pid as i32, 0) {
        Ok(()) => true,
        Err(errno) => errno == 1,
    }
}

// ---------------------------------------------------------------------------
// Powiadomienia
// ---------------------------------------------------------------------------

/// Skuteczne ustawienia: plik + nadpisanie ZLOM_NOTIFY=1/0.
fn effective_notify(dir: &Path, shell: Option<&Shell>) -> NotifySettings {
    let mut settings = load_notify(dir).unwrap_or_default();
    let env_value = shell
        .and_then(|s| s.get_var("ZLOM_NOTIFY").map(|v| v.to_string()))
        .or_else(|| std::env::var("ZLOM_NOTIFY").ok());
    match env_value.as_deref() {
        Some("1") => settings.enabled = true,
        Some("0") => settings.enabled = false,
        _ => {}
    }
    settings
}

fn append_notification_log(dir: &Path, title: &str, message: &str) {
    let path = notifications_log_path(dir);
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
        options.custom_flags(0o400000); // O_NOFOLLOW
    }
    if let Ok(mut file) = options.open(&path) {
        match file.metadata() {
            Ok(meta) if meta.is_file() && meta.len() < MAX_LOG_BYTES => {}
            _ => return,
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
        }
        let line = format!(
            "{} {}: {}",
            crate::audit::timestamp_now(),
            crate::secure_io::sanitize_one_line(title),
            crate::secure_io::sanitize_one_line(message)
        );
        let _ = writeln!(file, "{line}");
    }
}

fn desktop_notify(title: &str, message: &str) {
    let title = crate::secure_io::sanitize_one_line(title);
    let message = crate::secure_io::sanitize_one_line(message);
    // Tylko zaufane programy z bezwzględnych wpisów PATH, bez
    // powłoki: treść powiadomienia nigdy nie jest komendą.
    let candidates: [(&str, Vec<String>); 2] = [
        (
            "notify-send",
            vec![
                "--app-name=ZLOM".to_string(),
                title.clone(),
                message.clone(),
            ],
        ),
        (
            "termux-notification",
            vec![
                "--title".to_string(),
                title.clone(),
                "--content".to_string(),
                message.clone(),
            ],
        ),
    ];
    for (name, args) in candidates {
        if let Some(path) = crate::secure_io::resolve_program_env(name)
            .filter(|path| crate::secure_io::trusted_executable(path))
        {
            let mut command = std::process::Command::new(&path);
            command.args(&args);
            command.stdin(std::process::Stdio::null());
            let _ = crate::secure_io::run_captured(&mut command, Duration::from_secs(5), 64 * 1024);
            return;
        }
    }
}

/// Powiadomienie o błędzie: log + dzwonek + pulpit, zgodnie z
/// ustawieniami. `force` = jawna zgoda na tę jedną akcję
/// (`notify test`, `notify run`, `watch --notify-on-error`) —
/// działa też przy globalnie wyłączonych powiadomieniach, ale
/// respektuje wybór kanałów bell/desktop. Zwraca true, gdy
/// powiadomienie poszło (przynajmniej do logu).
pub fn notify_error(
    dir: &Path,
    shell: Option<&Shell>,
    title: &str,
    message: &str,
    force: bool,
    err: &mut dyn Write,
) -> bool {
    if ensure_store_dir(dir).is_err() {
        return false;
    }
    let settings = effective_notify(dir, shell);
    if !settings.enabled && !force {
        return false;
    }
    append_notification_log(dir, title, message);
    if settings.bell {
        let _ = write!(err, "\x07");
        let _ = err.flush();
    }
    if settings.desktop {
        desktop_notify(title, message);
    }
    true
}

/// Wariant dla `watch --notify-on-error` (tools.rs): katalog z
/// HOME środowiska, jawna zgoda flagą.
pub fn notify_watch_error(message: &str, err: &mut dyn Write) {
    if let Some(home) = home_of(None) {
        let dir = automation_dir(None, &home);
        notify_error(&dir, None, "ZLOM watch: błąd komendy", message, true, err);
    }
}

fn job_display(command: &str, script: &str) -> String {
    if script.is_empty() {
        crate::secure_io::sanitize_one_line(command)
    } else {
        format!("skrypt {}", crate::secure_io::sanitize_one_line(script))
    }
}

fn job_label(kind: &str, id: u64, name: &str) -> String {
    if name.is_empty() {
        format!("{kind} #{id}")
    } else {
        format!("{kind} #{id} ({name})")
    }
}

// ---------------------------------------------------------------------------
// Parsowanie opcji add (wspólne cron/queue)
// ---------------------------------------------------------------------------

#[derive(Default)]
struct AddOptions {
    name: String,
    schedule: String,
    script: String,
    cwd: String,
    command: String,
    timeout: u64,
    sandbox: String,
    notify: bool,
    unsafe_mode: bool,
    enabled: bool,
    priority: i64,
    retries: u64,
    retry_delay: u64,
    delay: u64,
}

/// Parsuje opcje `add`. `kind` = "cron" | "queue" (dozwolone opcje
/// różnią się). Po `--` reszta to komenda (łączona spacjami —
/// cudzysłowy z linii powłoki już zniknęły; komendę ze złożonym
/// cytowaniem podaj jako jeden argument: `-- 'echo "a b"'`).
fn parse_add_options(kind: &str, args: &[String]) -> Result<AddOptions, String> {
    let mut opts = AddOptions {
        sandbox: "off".to_string(),
        notify: true,
        enabled: true,
        retry_delay: 60,
        ..AddOptions::default()
    };
    let mut i = 0usize;
    let take = |args: &[String], i: &mut usize, flag: &str| -> Result<String, String> {
        *i += 1;
        args.get(*i)
            .cloned()
            .ok_or_else(|| format!("{kind} add {flag}: brak wartości"))
    };
    while i < args.len() {
        let arg = args[i].clone();
        match arg.as_str() {
            "--" => {
                opts.command = args[i + 1..].join(" ");
                break;
            }
            "--name" => opts.name = take(args, &mut i, "--name")?,
            "--script" => opts.script = take(args, &mut i, "--script")?,
            "--cwd" => opts.cwd = take(args, &mut i, "--cwd")?,
            "--sandbox" => opts.sandbox = take(args, &mut i, "--sandbox")?,
            "--no-notify" => opts.notify = false,
            "--unsafe" => opts.unsafe_mode = true,
            "--timeout" => {
                let value = take(args, &mut i, "--timeout")?;
                opts.timeout = parse_duration(&value)?;
                if opts.timeout > MAX_TIMEOUT_SECS {
                    return Err(format!("--timeout: max {} s (7d)", MAX_TIMEOUT_SECS));
                }
            }
            "--every" if kind == "cron" => {
                let value = take(args, &mut i, "--every")?;
                opts.schedule = format!("@every {value}");
            }
            "--schedule" if kind == "cron" => {
                opts.schedule = take(args, &mut i, "--schedule")?;
            }
            "--disabled" if kind == "cron" => opts.enabled = false,
            "--priority" if kind == "queue" => {
                let value = take(args, &mut i, "--priority")?;
                opts.priority = value
                    .parse()
                    .map_err(|_| format!("--priority: nieprawidłowa liczba: {value}"))?;
                if !(-100..=100).contains(&opts.priority) {
                    return Err("--priority: zakres -100..100".to_string());
                }
            }
            "--retries" if kind == "queue" => {
                let value = take(args, &mut i, "--retries")?;
                opts.retries = value
                    .parse()
                    .map_err(|_| format!("--retries: nieprawidłowa liczba: {value}"))?;
                if opts.retries > 1000 {
                    return Err("--retries: max 1000".to_string());
                }
            }
            "--retry-delay" if kind == "queue" => {
                let value = take(args, &mut i, "--retry-delay")?;
                opts.retry_delay = parse_duration(&value)?;
                if opts.retry_delay > MAX_TIMEOUT_SECS {
                    return Err("--retry-delay: max 7d".to_string());
                }
            }
            "--delay" if kind == "queue" => {
                let value = take(args, &mut i, "--delay")?;
                opts.delay = parse_duration(&value)?;
                if opts.delay > MAX_TIMEOUT_SECS {
                    return Err("--delay: max 7d".to_string());
                }
            }
            other if other.starts_with("--name=") => {
                opts.name = other["--name=".len()..].to_string()
            }
            other if other.starts_with("--script=") => {
                opts.script = other["--script=".len()..].to_string()
            }
            other if other.starts_with("--cwd=") => opts.cwd = other["--cwd=".len()..].to_string(),
            other if other.starts_with("--sandbox=") => {
                opts.sandbox = other["--sandbox=".len()..].to_string()
            }
            other if other.starts_with("--schedule=") && kind == "cron" => {
                opts.schedule = other["--schedule=".len()..].to_string()
            }
            other if other.starts_with("--every=") && kind == "cron" => {
                opts.schedule = format!("@every {}", &other["--every=".len()..])
            }
            other if kind == "cron" && other.starts_with('@') && opts.schedule.is_empty() => {
                opts.schedule = other.to_string();
            }
            other if kind == "cron" && opts.schedule.is_empty() && !other.starts_with('-') => {
                // `cron add "*/5 * * * *" -- komenda`
                opts.schedule = other.to_string();
            }
            other => return Err(format!("{kind} add: nieznana opcja {other}")),
        }
        i += 1;
    }
    if !opts.name.is_empty() && !valid_job_name(&opts.name) {
        return Err(format!(
            "nieprawidłowa nazwa zadania '{}' (litery/cyfry/-/_/., max 64, bez '-' na początku)",
            opts.name
        ));
    }
    match (opts.command.is_empty(), opts.script.is_empty()) {
        (false, true) => opts.command = validate_command(&opts.command)?,
        (true, false) => {}
        (true, true) => {
            return Err(format!(
                "{kind} add: podaj komendę po -- albo --script PLIK"
            ))
        }
        (false, false) => return Err(format!("{kind} add: komenda i --script wykluczają się")),
    }
    opts.sandbox = validate_sandbox(&opts.sandbox, !opts.script.is_empty())?;
    Ok(opts)
}

/// Rozwiązuje --script/--cwd do ścieżek kanonicznych (walidacja
/// własności skryptu). Zwraca (script, cwd) do zapisania.
fn resolve_add_paths(opts: &AddOptions, home: &str) -> Result<(String, String), String> {
    let script = if opts.script.is_empty() {
        String::new()
    } else {
        let path = expand_home(&opts.script, home);
        validate_script(&path)?.to_string_lossy().to_string()
    };
    let cwd = if opts.cwd.is_empty() {
        String::new()
    } else {
        let path = expand_home(&opts.cwd, home);
        validate_cwd(&path)?.to_string_lossy().to_string()
    };
    Ok((script, cwd))
}

fn expand_home(path: &str, home: &str) -> PathBuf {
    if path == "~" {
        PathBuf::from(home)
    } else if let Some(rest) = path.strip_prefix("~/") {
        Path::new(home).join(rest)
    } else {
        PathBuf::from(path)
    }
}

fn find_cron<'a>(store: &'a CronStore, selector: &str) -> Option<&'a CronJob> {
    if let Ok(id) = selector.parse::<u64>() {
        if let Some(job) = store.jobs.iter().find(|j| j.id == id) {
            return Some(job);
        }
    }
    store.jobs.iter().find(|j| j.name == selector)
}

fn find_queue<'a>(store: &'a QueueStore, selector: &str) -> Option<&'a QueueJob> {
    if let Ok(id) = selector.parse::<u64>() {
        if let Some(job) = store.jobs.iter().find(|j| j.id == id) {
            return Some(job);
        }
    }
    store.jobs.iter().find(|j| j.name == selector)
}

struct Context {
    home: String,
    dir: PathBuf,
}

fn context(shell: Option<&Shell>, kind: &str, err: &mut dyn Write) -> Option<Context> {
    let home = match home_of(shell) {
        Some(home) => home,
        None => {
            let _ = writeln!(err, "zlom: {kind}: HOME nieustawione");
            return None;
        }
    };
    // Sam odczyt (list/show/status) nie tworzy katalogu stanu:
    // ~/.zlom powstaje dopiero przy pierwszym zapisie (opt-in).
    let dir = automation_dir(shell, &home);
    let _ = kind;
    Some(Context { home, dir })
}

fn store_lock(dir: &Path) -> Result<FileLock, String> {
    ensure_store_dir(dir)?;
    FileLock::acquire(&dir.join("automation.lock"))
}

// ---------------------------------------------------------------------------
// cron
// ---------------------------------------------------------------------------

fn cron_job_line(job: &CronJob) -> String {
    format!(
        "#{} {} [{}] {} nast={} ostatnie={} status={} uruchomień={} błędów={}{}",
        job.id,
        if job.name.is_empty() { "-" } else { &job.name },
        job.schedule,
        job_display(&job.command, &job.script),
        if job.enabled {
            format_epoch(job.next_run)
        } else {
            "wyłączone".to_string()
        },
        format_epoch(job.last_run),
        if job.last_status < 0 {
            "-".to_string()
        } else {
            job.last_status.to_string()
        },
        job.runs,
        job.failures,
        if job.running { " (działa)" } else { "" }
    )
}

fn cron_job_json(job: &CronJob) -> String {
    let esc = crate::tools::json_escape;
    format!(
        "{{\"id\":{},\"name\":\"{}\",\"schedule\":\"{}\",\"command\":\"{}\",\"script\":\"{}\",\"cwd\":\"{}\",\"enabled\":{},\"next_run\":{},\"last_run\":{},\"last_status\":{},\"runs\":{},\"failures\":{},\"timeout\":{},\"sandbox\":\"{}\",\"notify\":{},\"running\":{}}}",
        job.id,
        esc(&job.name),
        esc(&job.schedule),
        esc(&job.command),
        esc(&job.script),
        esc(&job.cwd),
        job.enabled,
        job.next_run,
        job.last_run,
        job.last_status,
        job.runs,
        job.failures,
        job.timeout,
        esc(&job.sandbox),
        job.notify,
        job.running
    )
}

/// Czy zadanie cron oznaczone running jest martwe (worker zginął).
fn cron_running_stale(job: &CronJob, now: i64) -> bool {
    if !job.running {
        return false;
    }
    if !pid_alive(job.owner_pid) {
        return true;
    }
    // Pid mógł zostać ponownie użyty: po timeout+godzinie (albo
    // 7 dniach bez timeoutu) uznajemy wpis za martwy.
    let limit = if job.timeout > 0 {
        job.timeout as i64 + 3600
    } else {
        7 * 86_400
    };
    job.running_since > 0 && now - job.running_since > limit
}

/// Wykonuje jedno zadanie cron (claim pod blokadą, wykonanie bez
/// blokady, zapis wyniku pod blokadą). `advance` = przesuń
/// next_run (run-due/daemon); ręczne `cron run` nie przesuwa.
fn execute_cron_job(
    ctx: &Context,
    shell: Option<&Shell>,
    id: u64,
    advance: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let claimed = {
        let _lock = match store_lock(&ctx.dir) {
            Ok(lock) => lock,
            Err(e) => {
                let _ = writeln!(err, "zlom: cron: {e}");
                return 1;
            }
        };
        let mut store = match load_cron(&ctx.dir) {
            Ok(store) => store,
            Err(e) => {
                let _ = writeln!(err, "zlom: cron: {e}");
                return 1;
            }
        };
        let now = now_epoch();
        let Some(job) = store.jobs.iter_mut().find(|j| j.id == id) else {
            let _ = writeln!(err, "zlom: cron: brak zadania #{id}");
            return 1;
        };
        if job.running && !cron_running_stale(job, now) {
            let _ = writeln!(
                err,
                "zlom: cron: zadanie #{id} już działa (pid {})",
                job.owner_pid
            );
            return 1;
        }
        job.running = true;
        job.running_since = now;
        job.owner_pid = crate::sys::getpid() as i64;
        job.last_run = now;
        if advance {
            // Następny termin liczony od teraz: pominięte
            // uruchomienia łączą się w jedno, bez serii zaległości.
            job.next_run = parse_schedule(&job.schedule)
                .ok()
                .and_then(|(_, schedule)| schedule.next_after(now))
                .unwrap_or(0);
        }
        let claimed = job.clone();
        if let Err(e) = save_cron(&ctx.dir, &store) {
            let _ = writeln!(err, "zlom: cron: {e}");
            return 1;
        }
        claimed
    };
    let label = job_label("cron", claimed.id, &claimed.name);
    let _ = writeln!(
        out,
        "{label}: {} ({})",
        job_display(&claimed.command, &claimed.script),
        format_epoch(claimed.last_run)
    );
    let _ = out.flush();
    let spec = JobSpec {
        label: label.clone(),
        command: claimed.command.clone(),
        script: claimed.script.clone(),
        cwd: claimed.cwd.clone(),
        timeout: claimed.timeout,
        sandbox: claimed.sandbox.clone(),
        unsafe_mode: claimed.unsafe_mode,
        strict_guard: true,
        env_marker: ("ZLOM_CRON_JOB".to_string(), claimed.id.to_string()),
    };
    let status = run_job(&spec, shell, &ctx.home, err);
    // Zapis wyniku; zadanie mogło zostać usunięte w trakcie.
    let mut removed = false;
    {
        match store_lock(&ctx.dir).and_then(|_lock| {
            let mut store = load_cron(&ctx.dir)?;
            match store.jobs.iter_mut().find(|j| j.id == id) {
                Some(job) => {
                    job.running = false;
                    job.owner_pid = 0;
                    job.last_status = status as i64;
                    job.runs += 1;
                    if status != 0 {
                        job.failures += 1;
                    }
                }
                None => removed = true,
            }
            save_cron(&ctx.dir, &store)
        }) {
            Ok(()) => {}
            Err(e) => {
                let _ = writeln!(err, "zlom: cron: zapis wyniku #{id}: {e}");
            }
        }
    }
    if removed {
        let _ = writeln!(err, "zlom: {label}: zadanie usunięto w trakcie wykonania");
    }
    let _ = writeln!(out, "{label}: status {status}");
    if status != 0 && claimed.notify {
        notify_error(
            &ctx.dir,
            shell,
            &format!("ZLOM {label}: błąd"),
            &format!(
                "{} zakończyło się statusem {status}",
                job_display(&claimed.command, &claimed.script)
            ),
            false,
            err,
        );
    }
    status
}

/// run-due bez blokady schedulera (woła daemon trzymający blokadę
/// albo `cron run-due` po jej zdobyciu). Zwraca status: 0 gdy
/// wszystkie wymagalne zadania się udały (albo brak wymagalnych),
/// 1 gdy któreś się nie udało.
fn cron_run_due(
    ctx: &Context,
    shell: Option<&Shell>,
    dry_run: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let due: Vec<u64> = {
        let _lock = match store_lock(&ctx.dir) {
            Ok(lock) => lock,
            Err(e) => {
                let _ = writeln!(err, "zlom: cron: {e}");
                return 1;
            }
        };
        let mut store = match load_cron(&ctx.dir) {
            Ok(store) => store,
            Err(e) => {
                let _ = writeln!(err, "zlom: cron: {e}");
                return 1;
            }
        };
        let now = now_epoch();
        let mut changed = false;
        for job in &mut store.jobs {
            if cron_running_stale(job, now) {
                let _ = writeln!(
                    err,
                    "zlom: cron: zadanie #{} oznaczone running po martwym procesie — zwalniam",
                    job.id
                );
                job.running = false;
                job.owner_pid = 0;
                changed = true;
            }
            // Zadanie włączone bez next_run (ręczna edycja pliku):
            // wylicz następny termin zamiast wykonywać od razu.
            if job.enabled && job.next_run <= 0 {
                job.next_run = parse_schedule(&job.schedule)
                    .ok()
                    .and_then(|(_, schedule)| schedule.next_after(now))
                    .unwrap_or(0);
                changed = true;
            }
        }
        if changed {
            if let Err(e) = save_cron(&ctx.dir, &store) {
                let _ = writeln!(err, "zlom: cron: {e}");
                return 1;
            }
        }
        store
            .jobs
            .iter()
            .filter(|j| j.enabled && !j.running && j.next_run > 0 && j.next_run <= now)
            .map(|j| j.id)
            .collect()
    };
    if dry_run {
        if due.is_empty() {
            let _ = writeln!(out, "cron run-due: brak wymagalnych zadań");
        }
        for id in &due {
            let _ = writeln!(out, "cron run-due: wymagalne zadanie #{id}");
        }
        return 0;
    }
    let mut status = 0;
    for id in due {
        if execute_cron_job(ctx, shell, id, true, out, err) != 0 {
            status = 1;
        }
    }
    status
}

// ---------------------------------------------------------------------------
// Daemony (cron daemon / queue worker --detach)
// ---------------------------------------------------------------------------

fn read_pid_file(path: &Path) -> Option<i64> {
    let text = load_store_text(path).ok()??;
    text.trim().parse::<i64>().ok().filter(|pid| *pid > 1)
}

fn write_pid_file(path: &Path) -> Result<(), String> {
    save_store_text(path, &format!("{}\n", crate::sys::getpid()))
}

fn remove_pid_file_if_own(path: &Path) {
    if read_pid_file(path) == Some(crate::sys::getpid() as i64) {
        let _ = std::fs::remove_file(path);
    }
}

/// Czy pid wygląda na nasz daemon (ochrona przed ponownym użyciem
/// pid przy --stop): na Linuxie sprawdzamy /proc/<pid>/cmdline;
/// brak /proc = wierzymy plikowi pid (0600, nasz katalog).
fn pid_looks_like(pid: i64, markers: &[&str]) -> bool {
    let cmdline = PathBuf::from(format!("/proc/{pid}/cmdline"));
    match std::fs::read(&cmdline) {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes).replace('\0', " ");
            markers.iter().all(|marker| text.contains(marker))
        }
        Err(_) => !Path::new("/proc").is_dir(),
    }
}

fn stop_daemon(
    ctx: &Context,
    kind: &str,
    pid_name: &str,
    markers: &[&str],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let pid_path = ctx.dir.join(pid_name);
    let Some(pid) = read_pid_file(&pid_path) else {
        let _ = writeln!(
            out,
            "{kind}: daemon nie działa (brak {})",
            pid_path.display()
        );
        return 0;
    };
    if !pid_alive(pid) {
        let _ = std::fs::remove_file(&pid_path);
        let _ = writeln!(
            out,
            "{kind}: daemon nie działa (martwy pid {pid}, sprzątnięto)"
        );
        return 0;
    }
    if !pid_looks_like(pid, markers) {
        let _ = writeln!(
            err,
            "zlom: {kind}: pid {pid} nie wygląda na daemon zlom (ponowne użycie pid?) — nie zabijam"
        );
        return 1;
    }
    let _ = crate::sys::kill(pid as i32, crate::sys::SIGTERM);
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if !pid_alive(pid) {
            let _ = std::fs::remove_file(&pid_path);
            let _ = writeln!(out, "{kind}: daemon zatrzymany (pid {pid})");
            return 0;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = writeln!(
        err,
        "zlom: {kind}: daemon pid {pid} nie zakończył się po SIGTERM (5 s)"
    );
    1
}

/// Uruchamia `zlom <args...>` w tle z wyjściem do logu 0600.
/// Czeka, aż daemon zapisze plik pid (czyli zdobył blokadę),
/// albo zgłasza jego wczesne zakończenie.
fn detach_daemon(
    ctx: &Context,
    shell: Option<&Shell>,
    kind: &str,
    args: &[String],
    log_name: &str,
    pid_name: &str,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    if let Err(e) = ensure_store_dir(&ctx.dir) {
        let _ = writeln!(err, "zlom: {kind}: {e}");
        return 1;
    }
    let pid_path = ctx.dir.join(pid_name);
    if let Some(pid) = read_pid_file(&pid_path) {
        if pid_alive(pid) {
            let _ = writeln!(err, "zlom: {kind}: daemon już działa (pid {pid})");
            return 1;
        }
    }
    let log_path = ctx.dir.join(log_name);
    let mut log_options = std::fs::OpenOptions::new();
    log_options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        log_options.mode(0o600);
        log_options.custom_flags(0o400000); // O_NOFOLLOW
    }
    let log = match log_options.open(&log_path) {
        Ok(file) => file,
        Err(e) => {
            let _ = writeln!(err, "zlom: {kind}: {}: {e}", log_path.display());
            return 1;
        }
    };
    let log_err = match log.try_clone() {
        Ok(file) => file,
        Err(e) => {
            let _ = writeln!(err, "zlom: {kind}: log: {e}");
            return 1;
        }
    };
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => {
            let _ = writeln!(err, "zlom: {kind}: current_exe: {e}");
            return 1;
        }
    };
    let mut command = std::process::Command::new(&exe);
    command.args(args);
    command.current_dir(&ctx.home);
    command.stdin(std::process::Stdio::null());
    command.stdout(log);
    command.stderr(log_err);
    command.env_clear();
    for (key, value) in job_env(shell, &ctx.home) {
        command.env(key, value);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            command.pre_exec(|| {
                crate::sys::reset_child_signals();
                crate::sys::setpgid(0, 0);
                Ok(())
            });
        }
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            let _ = writeln!(err, "zlom: {kind}: nie mogę uruchomić daemona: {e}");
            return 127;
        }
    };
    let child_pid = child.id() as i64;
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if read_pid_file(&pid_path) == Some(child_pid) {
            let _ = writeln!(
                out,
                "{kind}: daemon działa w tle (pid {child_pid}, log {})",
                log_path.display()
            );
            return 0;
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                let _ = writeln!(
                    err,
                    "zlom: {kind}: daemon zakończył się od razu (status {}); zobacz {}",
                    crate::exec::exit_status_code(&status),
                    log_path.display()
                );
                return 1;
            }
            Ok(None) => {}
            Err(_) => break,
        }
        if Instant::now() >= deadline {
            let _ = writeln!(
                out,
                "{kind}: daemon uruchomiony (pid {child_pid}, log {}); plik pid jeszcze się nie pojawił",
                log_path.display()
            );
            return 0;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    0
}

fn daemon_status(ctx: &Context, pid_name: &str) -> String {
    let pid_path = ctx.dir.join(pid_name);
    match read_pid_file(&pid_path) {
        Some(pid) if pid_alive(pid) => format!("daemon: działa (pid {pid})"),
        Some(pid) => format!("daemon: nie działa (martwy pid {pid})"),
        None => "daemon: nie działa".to_string(),
    }
}

/// Sen przerywany SIGINT/SIGTERM (tylko tryb CLI; wbudowany
/// daemon w powłoce nie przejmuje jej trapów). true = stop.
fn sleep_interruptible(secs: u64, handle_signals: bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        if handle_signals && (crate::sys::take_sigint() || crate::sys::take_sigterm()) {
            return true;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return false;
        }
        std::thread::sleep(remaining.min(Duration::from_millis(100)));
    }
}

fn parse_interval(args: &[String], i: &mut usize, kind: &str) -> Result<u64, String> {
    *i += 1;
    let value = args
        .get(*i)
        .ok_or_else(|| format!("{kind}: --interval wymaga liczby sekund"))?;
    let secs = parse_duration(value)?;
    if !(1..=3600).contains(&secs) {
        return Err(format!("{kind}: --interval zakres 1..3600 s"));
    }
    Ok(secs)
}

pub fn cmd_cron(
    shell: Option<&mut Shell>,
    args: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let sub = args.first().map(|s| s.as_str()).unwrap_or("list");
    if matches!(sub, "--help" | "-h" | "help") {
        let _ = writeln!(out, "{CRON_USAGE}");
        return 0;
    }
    let Some(ctx) = context(shell.as_deref(), "cron", err) else {
        return 1;
    };
    match sub {
        "path" => {
            let _ = writeln!(out, "{}", cron_path(&ctx.dir).display());
            0
        }
        "add" => {
            let opts = match parse_add_options("cron", &args[1..]) {
                Ok(opts) => opts,
                Err(e) => {
                    let _ = writeln!(err, "zlom: {e}\n{CRON_USAGE}");
                    return 2;
                }
            };
            if opts.schedule.is_empty() {
                let _ = writeln!(
                    err,
                    "zlom: cron add: podaj harmonogram (--every CZAS, --schedule \"...\" albo @daily)\n{CRON_USAGE}"
                );
                return 2;
            }
            let (canonical, schedule) = match parse_schedule(&opts.schedule) {
                Ok(pair) => pair,
                Err(e) => {
                    let _ = writeln!(err, "zlom: cron add: {e}");
                    return 2;
                }
            };
            let now = now_epoch();
            let next_run = match schedule.next_after(now) {
                Some(next) => next,
                None => {
                    let _ = writeln!(
                        err,
                        "zlom: cron add: harmonogram '{}' nie ma uruchomienia w ciągu 5 lat",
                        opts.schedule
                    );
                    return 2;
                }
            };
            let (script, cwd) = match resolve_add_paths(&opts, &ctx.home) {
                Ok(pair) => pair,
                Err(e) => {
                    let _ = writeln!(err, "zlom: cron add: {e}");
                    return 2;
                }
            };
            let result = (|| -> Result<CronJob, String> {
                let _lock = store_lock(&ctx.dir)?;
                let mut store = load_cron(&ctx.dir)?;
                if store.jobs.len() >= MAX_JOBS {
                    return Err(format!("limit {MAX_JOBS} zadań cron"));
                }
                if !opts.name.is_empty() && store.jobs.iter().any(|j| j.name == opts.name) {
                    return Err(format!("zadanie o nazwie '{}' już istnieje", opts.name));
                }
                let job = CronJob {
                    id: store.next_id,
                    name: opts.name.clone(),
                    schedule: canonical,
                    command: opts.command.clone(),
                    script,
                    cwd,
                    enabled: opts.enabled,
                    created: now,
                    last_run: 0,
                    next_run,
                    last_status: -1,
                    runs: 0,
                    failures: 0,
                    timeout: opts.timeout,
                    sandbox: opts.sandbox.clone(),
                    notify: opts.notify,
                    unsafe_mode: opts.unsafe_mode,
                    running: false,
                    running_since: 0,
                    owner_pid: 0,
                };
                store.next_id += 1;
                store.jobs.push(job.clone());
                save_cron(&ctx.dir, &store)?;
                Ok(job)
            })();
            match result {
                Ok(job) => {
                    let _ = writeln!(
                        out,
                        "cron: dodano zadanie #{} [{}] {} — następne {} (daemon: cron daemon --detach; ręcznie: cron run-due)",
                        job.id,
                        job.schedule,
                        job_display(&job.command, &job.script),
                        format_epoch(job.next_run)
                    );
                    0
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: cron add: {e}");
                    1
                }
            }
        }
        "list" | "ls" => {
            let json = args.iter().any(|a| a == "--json");
            match load_cron(&ctx.dir) {
                Ok(store) => {
                    if json {
                        let items: Vec<String> = store.jobs.iter().map(cron_job_json).collect();
                        let _ = writeln!(out, "[{}]", items.join(","));
                    } else if store.jobs.is_empty() {
                        let _ = writeln!(out, "brak zadań cron (cron add --every 5m -- komenda)");
                    } else {
                        for job in &store.jobs {
                            let _ = writeln!(out, "{}", cron_job_line(job));
                        }
                    }
                    0
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: cron: {e}");
                    1
                }
            }
        }
        "show" | "remove" | "rm" | "delete" | "enable" | "disable" | "run" => {
            let Some(selector) = args.get(1) else {
                let _ = writeln!(err, "zlom: cron {sub}: podaj id albo nazwę\n{CRON_USAGE}");
                return 2;
            };
            if sub == "show" {
                return match load_cron(&ctx.dir) {
                    Ok(store) => match find_cron(&store, selector) {
                        Some(job) => {
                            let _ = writeln!(out, "{}", cron_job_line(job));
                            let _ = writeln!(
                                out,
                                "  utworzone={} cwd={} timeout={} sandbox={} notify={} unsafe={}",
                                format_epoch(job.created),
                                if job.cwd.is_empty() { "~" } else { &job.cwd },
                                job.timeout,
                                job.sandbox,
                                job.notify,
                                job.unsafe_mode
                            );
                            0
                        }
                        None => {
                            let _ = writeln!(err, "zlom: cron: brak zadania '{selector}'");
                            1
                        }
                    },
                    Err(e) => {
                        let _ = writeln!(err, "zlom: cron: {e}");
                        1
                    }
                };
            }
            if sub == "run" {
                let id = match load_cron(&ctx.dir) {
                    Ok(store) => match find_cron(&store, selector) {
                        Some(job) => job.id,
                        None => {
                            let _ = writeln!(err, "zlom: cron: brak zadania '{selector}'");
                            return 1;
                        }
                    },
                    Err(e) => {
                        let _ = writeln!(err, "zlom: cron: {e}");
                        return 1;
                    }
                };
                return execute_cron_job(&ctx, shell.as_deref(), id, false, out, err);
            }
            let result = (|| -> Result<String, String> {
                let _lock = store_lock(&ctx.dir)?;
                let mut store = load_cron(&ctx.dir)?;
                let Some(index) = store
                    .jobs
                    .iter()
                    .position(|j| j.id.to_string() == *selector || j.name == *selector)
                else {
                    return Err(format!("brak zadania '{selector}'"));
                };
                let message = match sub {
                    "remove" | "rm" | "delete" => {
                        let job = store.jobs.remove(index);
                        format!("cron: usunięto zadanie #{}", job.id)
                    }
                    "enable" => {
                        let job = &mut store.jobs[index];
                        job.enabled = true;
                        if job.next_run <= now_epoch() {
                            job.next_run = parse_schedule(&job.schedule)
                                .ok()
                                .and_then(|(_, s)| s.next_after(now_epoch()))
                                .unwrap_or(0);
                        }
                        format!(
                            "cron: włączono zadanie #{} (następne {})",
                            job.id,
                            format_epoch(job.next_run)
                        )
                    }
                    _ => {
                        let job = &mut store.jobs[index];
                        job.enabled = false;
                        format!("cron: wyłączono zadanie #{}", job.id)
                    }
                };
                save_cron(&ctx.dir, &store)?;
                Ok(message)
            })();
            match result {
                Ok(message) => {
                    let _ = writeln!(out, "{message}");
                    0
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: cron: {e}");
                    1
                }
            }
        }
        "run-due" => {
            let dry_run = args.iter().any(|a| a == "--dry-run");
            if let Err(e) = ensure_store_dir(&ctx.dir) {
                let _ = writeln!(err, "zlom: cron: {e}");
                return 1;
            }
            match FileLock::try_acquire(&ctx.dir.join("cron-scheduler.lock")) {
                Ok(Some(_scheduler)) => cron_run_due(&ctx, shell.as_deref(), dry_run, out, err),
                Ok(None) => {
                    let _ = writeln!(
                        err,
                        "zlom: cron: daemon już działa i sam wykona wymagalne zadania"
                    );
                    1
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: cron: {e}");
                    1
                }
            }
        }
        "daemon" => {
            let mut interval = 20u64;
            let mut detach = false;
            let mut stop = false;
            let mut max_ticks: Option<u64> = None;
            let mut i = 1usize;
            while i < args.len() {
                match args[i].as_str() {
                    "--detach" | "-d" => detach = true,
                    "--stop" => stop = true,
                    "--interval" => match parse_interval(args, &mut i, "cron daemon") {
                        Ok(value) => interval = value,
                        Err(e) => {
                            let _ = writeln!(err, "zlom: {e}");
                            return 2;
                        }
                    },
                    "--max-ticks" => {
                        i += 1;
                        match args.get(i).and_then(|v| v.parse::<u64>().ok()) {
                            Some(value) if value >= 1 => max_ticks = Some(value),
                            _ => {
                                let _ = writeln!(
                                    err,
                                    "zlom: cron daemon --max-ticks: podaj liczbę >= 1"
                                );
                                return 2;
                            }
                        }
                    }
                    other => {
                        let _ = writeln!(
                            err,
                            "zlom: cron daemon: nieznana opcja {other}\n{CRON_USAGE}"
                        );
                        return 2;
                    }
                }
                i += 1;
            }
            if stop {
                return stop_daemon(
                    &ctx,
                    "cron",
                    "cron-daemon.pid",
                    &["cron", "daemon"],
                    out,
                    err,
                );
            }
            if detach {
                let mut daemon_args = vec![
                    "cron".to_string(),
                    "daemon".to_string(),
                    "--interval".to_string(),
                    interval.to_string(),
                ];
                if let Some(ticks) = max_ticks {
                    daemon_args.push("--max-ticks".to_string());
                    daemon_args.push(ticks.to_string());
                }
                return detach_daemon(
                    &ctx,
                    shell.as_deref(),
                    "cron",
                    &daemon_args,
                    "cron.log",
                    "cron-daemon.pid",
                    out,
                    err,
                );
            }
            // Pierwszy plan.
            if let Err(e) = ensure_store_dir(&ctx.dir) {
                let _ = writeln!(err, "zlom: cron daemon: {e}");
                return 1;
            }
            let scheduler = match FileLock::try_acquire(&ctx.dir.join("cron-scheduler.lock")) {
                Ok(Some(lock)) => lock,
                Ok(None) => {
                    let _ = writeln!(
                        err,
                        "zlom: cron: daemon już działa ({})",
                        daemon_status(&ctx, "cron-daemon.pid")
                    );
                    return 1;
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: cron: {e}");
                    return 1;
                }
            };
            if let Err(e) = write_pid_file(&ctx.dir.join("cron-daemon.pid")) {
                let _ = writeln!(err, "zlom: cron daemon: {e}");
                return 1;
            }
            let handle_signals = shell.is_none();
            if handle_signals {
                crate::sys::install_sigint_trap();
                crate::sys::install_sigterm_trap();
                let _ = crate::sys::take_sigint();
                let _ = crate::sys::take_sigterm();
            }
            let _ = writeln!(
                out,
                "cron daemon: pid {} co {interval} s (stop: cron daemon --stop albo Ctrl-C)",
                crate::sys::getpid()
            );
            let _ = out.flush();
            let mut ticks = 0u64;
            let mut status = 0;
            loop {
                if cron_run_due(&ctx, shell.as_deref(), false, out, err) != 0 {
                    status = 1;
                }
                let _ = out.flush();
                ticks += 1;
                if max_ticks.map(|max| ticks >= max).unwrap_or(false) {
                    break;
                }
                if sleep_interruptible(interval, handle_signals) {
                    let _ = writeln!(out, "cron daemon: zatrzymany sygnałem");
                    break;
                }
            }
            remove_pid_file_if_own(&ctx.dir.join("cron-daemon.pid"));
            drop(scheduler);
            status
        }
        "status" => {
            let _ = writeln!(out, "cron: {}", daemon_status(&ctx, "cron-daemon.pid"));
            match load_cron(&ctx.dir) {
                Ok(store) => {
                    let now = now_epoch();
                    let due = store
                        .jobs
                        .iter()
                        .filter(|j| j.enabled && j.next_run > 0 && j.next_run <= now)
                        .count();
                    let _ = writeln!(
                        out,
                        "cron: zadań={} włączonych={} wymagalnych={} plik={}",
                        store.jobs.len(),
                        store.jobs.iter().filter(|j| j.enabled).count(),
                        due,
                        cron_path(&ctx.dir).display()
                    );
                    0
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: cron: {e}");
                    1
                }
            }
        }
        other => {
            let _ = writeln!(err, "zlom: cron: nieznana akcja {other}\n{CRON_USAGE}");
            2
        }
    }
}

// ---------------------------------------------------------------------------
// queue
// ---------------------------------------------------------------------------

fn queue_job_line(job: &QueueJob) -> String {
    format!(
        "#{} {} [{}] priorytet={} próby={}/{} {} status_wyjścia={}{}",
        job.id,
        if job.name.is_empty() { "-" } else { &job.name },
        job.status,
        job.priority,
        job.attempts,
        job.max_retries + 1,
        job_display(&job.command, &job.script),
        if job.last_status < 0 {
            "-".to_string()
        } else {
            job.last_status.to_string()
        },
        if job.status == "pending" && job.next_attempt > now_epoch() {
            format!(" (następna próba {})", format_epoch(job.next_attempt))
        } else {
            String::new()
        }
    )
}

fn queue_job_json(job: &QueueJob) -> String {
    let esc = crate::tools::json_escape;
    format!(
        "{{\"id\":{},\"name\":\"{}\",\"command\":\"{}\",\"script\":\"{}\",\"cwd\":\"{}\",\"status\":\"{}\",\"priority\":{},\"attempts\":{},\"max_retries\":{},\"next_attempt\":{},\"last_status\":{},\"timeout\":{},\"sandbox\":\"{}\",\"notify\":{}}}",
        job.id,
        esc(&job.name),
        esc(&job.command),
        esc(&job.script),
        esc(&job.cwd),
        esc(&job.status),
        job.priority,
        job.attempts,
        job.max_retries,
        job.next_attempt,
        job.last_status,
        job.timeout,
        esc(&job.sandbox),
        job.notify
    )
}

/// Zwalnia zadania running po martwym workerze (wraca do pending;
/// próba już policzona). Zwraca true, gdy coś zmieniono.
fn reclaim_queue(store: &mut QueueStore, err: &mut dyn Write) -> bool {
    let mut changed = false;
    for job in &mut store.jobs {
        if job.status == "running" && !pid_alive(job.owner_pid) {
            let _ = writeln!(
                err,
                "zlom: queue: zadanie #{} było running po martwym workerze (pid {}) — wraca do pending",
                job.id, job.owner_pid
            );
            job.status = "pending".to_string();
            job.owner_pid = 0;
            job.next_attempt = now_epoch();
            changed = true;
        }
    }
    changed
}

/// Wykonuje co najwyżej `max_jobs` wymagalnych zadań sekwencyjnie.
/// Wołający trzyma blokadę workera. Zwraca (wykonane, status):
/// status 1, gdy któreś zadanie ostatecznie się nie udało.
fn queue_run_some(
    ctx: &Context,
    shell: Option<&Shell>,
    max_jobs: usize,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> (usize, i32) {
    let mut done = 0usize;
    let mut status = 0;
    while done < max_jobs {
        // Claim: najwyższy priorytet, potem najniższe id (FIFO).
        let claimed = {
            let _lock = match store_lock(&ctx.dir) {
                Ok(lock) => lock,
                Err(e) => {
                    let _ = writeln!(err, "zlom: queue: {e}");
                    return (done, 1);
                }
            };
            let mut store = match load_queue(&ctx.dir) {
                Ok(store) => store,
                Err(e) => {
                    let _ = writeln!(err, "zlom: queue: {e}");
                    return (done, 1);
                }
            };
            let reclaimed = reclaim_queue(&mut store, err);
            let now = now_epoch();
            let next_index = store
                .jobs
                .iter()
                .enumerate()
                .filter(|(_, j)| j.status == "pending" && j.next_attempt <= now)
                .max_by(|(_, a), (_, b)| a.priority.cmp(&b.priority).then_with(|| b.id.cmp(&a.id)))
                .map(|(index, _)| index);
            let claimed = next_index.map(|index| {
                let job = &mut store.jobs[index];
                job.status = "running".to_string();
                job.attempts += 1;
                job.started = now;
                job.owner_pid = crate::sys::getpid() as i64;
                job.clone()
            });
            if reclaimed || claimed.is_some() {
                if let Err(e) = save_queue(&ctx.dir, &store) {
                    let _ = writeln!(err, "zlom: queue: {e}");
                    return (done, 1);
                }
            }
            claimed
        };
        let Some(claimed) = claimed else {
            break;
        };
        let label = job_label("queue", claimed.id, &claimed.name);
        let _ = writeln!(
            out,
            "{label}: próba {}/{}: {}",
            claimed.attempts,
            claimed.max_retries + 1,
            job_display(&claimed.command, &claimed.script)
        );
        let _ = out.flush();
        let spec = JobSpec {
            label: label.clone(),
            command: claimed.command.clone(),
            script: claimed.script.clone(),
            cwd: claimed.cwd.clone(),
            timeout: claimed.timeout,
            sandbox: claimed.sandbox.clone(),
            unsafe_mode: claimed.unsafe_mode,
            strict_guard: true,
            env_marker: ("ZLOM_QUEUE_JOB".to_string(), claimed.id.to_string()),
        };
        let job_status = run_job(&spec, shell, &ctx.home, err);
        // Zapis wyniku; zadanie mogło zostać usunięte w trakcie.
        let mut final_state = String::new();
        {
            match store_lock(&ctx.dir).and_then(|_lock| {
                let mut store = load_queue(&ctx.dir)?;
                if let Some(job) = store.jobs.iter_mut().find(|j| j.id == claimed.id) {
                    job.last_status = job_status as i64;
                    job.owner_pid = 0;
                    if job_status == 0 {
                        job.status = "done".to_string();
                        job.finished = now_epoch();
                    } else if job.attempts <= job.max_retries {
                        job.status = "pending".to_string();
                        job.next_attempt = now_epoch().saturating_add(job.retry_delay as i64);
                    } else {
                        job.status = "failed".to_string();
                        job.finished = now_epoch();
                    }
                    final_state = job.status.clone();
                }
                save_queue(&ctx.dir, &store)
            }) {
                Ok(()) => {}
                Err(e) => {
                    let _ = writeln!(err, "zlom: queue: zapis wyniku #{}: {e}", claimed.id);
                }
            }
        }
        done += 1;
        match final_state.as_str() {
            "done" => {
                let _ = writeln!(out, "{label}: done (status 0)");
            }
            "pending" => {
                let _ = writeln!(
                    out,
                    "{label}: status {job_status}, ponowienie za {} s",
                    claimed.retry_delay
                );
            }
            "failed" => {
                let _ = writeln!(out, "{label}: failed (status {job_status})");
                status = 1;
                if claimed.notify {
                    notify_error(
                        &ctx.dir,
                        shell,
                        &format!("ZLOM {label}: błąd"),
                        &format!(
                            "{} zakończyło się statusem {job_status} po {} próbach",
                            job_display(&claimed.command, &claimed.script),
                            claimed.attempts
                        ),
                        false,
                        err,
                    );
                }
            }
            _ => {
                let _ = writeln!(err, "zlom: {label}: zadanie usunięto w trakcie wykonania");
                if job_status != 0 {
                    status = 1;
                }
            }
        }
        let _ = out.flush();
    }
    (done, status)
}

pub fn cmd_queue(
    shell: Option<&mut Shell>,
    args: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let sub = args.first().map(|s| s.as_str()).unwrap_or("list");
    if matches!(sub, "--help" | "-h" | "help") {
        let _ = writeln!(out, "{QUEUE_USAGE}");
        return 0;
    }
    let Some(ctx) = context(shell.as_deref(), "queue", err) else {
        return 1;
    };
    match sub {
        "path" => {
            let _ = writeln!(out, "{}", queue_path(&ctx.dir).display());
            0
        }
        "add" => {
            let opts = match parse_add_options("queue", &args[1..]) {
                Ok(opts) => opts,
                Err(e) => {
                    let _ = writeln!(err, "zlom: {e}\n{QUEUE_USAGE}");
                    return 2;
                }
            };
            let (script, cwd) = match resolve_add_paths(&opts, &ctx.home) {
                Ok(pair) => pair,
                Err(e) => {
                    let _ = writeln!(err, "zlom: queue add: {e}");
                    return 2;
                }
            };
            let now = now_epoch();
            let result = (|| -> Result<QueueJob, String> {
                let _lock = store_lock(&ctx.dir)?;
                let mut store = load_queue(&ctx.dir)?;
                if store.jobs.len() >= MAX_JOBS {
                    return Err(format!("limit {MAX_JOBS} zadań w kolejce (queue clear)"));
                }
                if !opts.name.is_empty() && store.jobs.iter().any(|j| j.name == opts.name) {
                    return Err(format!("zadanie o nazwie '{}' już istnieje", opts.name));
                }
                let job = QueueJob {
                    id: store.next_id,
                    name: opts.name.clone(),
                    command: opts.command.clone(),
                    script,
                    cwd,
                    status: "pending".to_string(),
                    priority: opts.priority,
                    created: now,
                    attempts: 0,
                    max_retries: opts.retries,
                    retry_delay: opts.retry_delay,
                    next_attempt: now.saturating_add(opts.delay as i64),
                    last_status: -1,
                    started: 0,
                    finished: 0,
                    owner_pid: 0,
                    timeout: opts.timeout,
                    sandbox: opts.sandbox.clone(),
                    notify: opts.notify,
                    unsafe_mode: opts.unsafe_mode,
                };
                store.next_id += 1;
                store.jobs.push(job.clone());
                save_queue(&ctx.dir, &store)?;
                Ok(job)
            })();
            match result {
                Ok(job) => {
                    let _ = writeln!(
                        out,
                        "queue: dodano zadanie #{} [pending] {} (wykonanie: queue run albo queue worker --detach)",
                        job.id,
                        job_display(&job.command, &job.script)
                    );
                    0
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: queue add: {e}");
                    1
                }
            }
        }
        "list" | "ls" => {
            let json = args.iter().any(|a| a == "--json");
            match load_queue(&ctx.dir) {
                Ok(store) => {
                    if json {
                        let items: Vec<String> = store.jobs.iter().map(queue_job_json).collect();
                        let _ = writeln!(out, "[{}]", items.join(","));
                    } else if store.jobs.is_empty() {
                        let _ = writeln!(out, "kolejka pusta (queue add -- komenda)");
                    } else {
                        for job in &store.jobs {
                            let _ = writeln!(out, "{}", queue_job_line(job));
                        }
                    }
                    0
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: queue: {e}");
                    1
                }
            }
        }
        "show" | "remove" | "rm" | "delete" | "cancel" | "retry" => {
            let Some(selector) = args.get(1) else {
                let _ = writeln!(err, "zlom: queue {sub}: podaj id albo nazwę\n{QUEUE_USAGE}");
                return 2;
            };
            if sub == "show" {
                return match load_queue(&ctx.dir) {
                    Ok(store) => match find_queue(&store, selector) {
                        Some(job) => {
                            let _ = writeln!(out, "{}", queue_job_line(job));
                            let _ = writeln!(
                                out,
                                "  utworzone={} start={} koniec={} cwd={} timeout={} sandbox={} notify={} unsafe={}",
                                format_epoch(job.created),
                                format_epoch(job.started),
                                format_epoch(job.finished),
                                if job.cwd.is_empty() { "~" } else { &job.cwd },
                                job.timeout,
                                job.sandbox,
                                job.notify,
                                job.unsafe_mode
                            );
                            0
                        }
                        None => {
                            let _ = writeln!(err, "zlom: queue: brak zadania '{selector}'");
                            1
                        }
                    },
                    Err(e) => {
                        let _ = writeln!(err, "zlom: queue: {e}");
                        1
                    }
                };
            }
            let result = (|| -> Result<String, String> {
                let _lock = store_lock(&ctx.dir)?;
                let mut store = load_queue(&ctx.dir)?;
                let Some(index) = store
                    .jobs
                    .iter()
                    .position(|j| j.id.to_string() == *selector || j.name == *selector)
                else {
                    return Err(format!("brak zadania '{selector}'"));
                };
                let message = match sub {
                    "remove" | "rm" | "delete" => {
                        if store.jobs[index].status == "running" {
                            return Err(format!(
                                "zadanie #{} działa — najpierw queue cancel po zakończeniu albo poczekaj",
                                store.jobs[index].id
                            ));
                        }
                        let job = store.jobs.remove(index);
                        format!("queue: usunięto zadanie #{}", job.id)
                    }
                    "cancel" => {
                        let job = &mut store.jobs[index];
                        if job.status != "pending" {
                            return Err(format!(
                                "zadanie #{} ma status {} (cancel działa dla pending)",
                                job.id, job.status
                            ));
                        }
                        job.status = "cancelled".to_string();
                        job.finished = now_epoch();
                        format!("queue: anulowano zadanie #{}", job.id)
                    }
                    _ => {
                        // retry
                        let job = &mut store.jobs[index];
                        if !matches!(job.status.as_str(), "failed" | "cancelled") {
                            return Err(format!(
                                "zadanie #{} ma status {} (retry działa dla failed/cancelled)",
                                job.id, job.status
                            ));
                        }
                        job.status = "pending".to_string();
                        job.attempts = 0;
                        job.next_attempt = now_epoch();
                        job.finished = 0;
                        format!("queue: zadanie #{} wraca do pending", job.id)
                    }
                };
                save_queue(&ctx.dir, &store)?;
                Ok(message)
            })();
            match result {
                Ok(message) => {
                    let _ = writeln!(out, "{message}");
                    0
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: queue: {e}");
                    1
                }
            }
        }
        "clear" => {
            let only_done = args.iter().any(|a| a == "--done");
            let only_failed = args.iter().any(|a| a == "--failed");
            let result = (|| -> Result<usize, String> {
                let _lock = store_lock(&ctx.dir)?;
                let mut store = load_queue(&ctx.dir)?;
                let before = store.jobs.len();
                store.jobs.retain(|job| {
                    if only_done {
                        job.status != "done"
                    } else if only_failed {
                        job.status != "failed"
                    } else {
                        !matches!(job.status.as_str(), "done" | "failed" | "cancelled")
                    }
                });
                let removed = before - store.jobs.len();
                save_queue(&ctx.dir, &store)?;
                Ok(removed)
            })();
            match result {
                Ok(removed) => {
                    let _ = writeln!(out, "queue: usunięto {removed} zakończonych zadań");
                    0
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: queue: {e}");
                    1
                }
            }
        }
        "run" => {
            let mut max_jobs = usize::MAX;
            let mut i = 1usize;
            while i < args.len() {
                match args[i].as_str() {
                    "--once" => max_jobs = 1,
                    "--max" => {
                        i += 1;
                        match args.get(i).and_then(|v| v.parse::<usize>().ok()) {
                            Some(value) if value >= 1 => max_jobs = value,
                            _ => {
                                let _ = writeln!(err, "zlom: queue run --max: podaj liczbę >= 1");
                                return 2;
                            }
                        }
                    }
                    other => {
                        let _ = writeln!(
                            err,
                            "zlom: queue run: nieznana opcja {other}\n{QUEUE_USAGE}"
                        );
                        return 2;
                    }
                }
                i += 1;
            }
            if let Err(e) = ensure_store_dir(&ctx.dir) {
                let _ = writeln!(err, "zlom: queue: {e}");
                return 1;
            }
            match FileLock::try_acquire(&ctx.dir.join("queue-worker.lock")) {
                Ok(Some(_worker)) => {
                    let (done, status) = queue_run_some(&ctx, shell.as_deref(), max_jobs, out, err);
                    if done == 0 {
                        let _ = writeln!(out, "queue run: brak wymagalnych zadań pending");
                    }
                    status
                }
                Ok(None) => {
                    let _ = writeln!(
                        err,
                        "zlom: queue: worker już działa i sam wykona zadania (sekwencyjnie)"
                    );
                    1
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: queue: {e}");
                    1
                }
            }
        }
        "worker" => {
            let mut interval = 5u64;
            let mut detach = false;
            let mut stop = false;
            let mut max_jobs: Option<usize> = None;
            let mut i = 1usize;
            while i < args.len() {
                match args[i].as_str() {
                    "--detach" | "-d" => detach = true,
                    "--stop" => stop = true,
                    "--interval" => match parse_interval(args, &mut i, "queue worker") {
                        Ok(value) => interval = value,
                        Err(e) => {
                            let _ = writeln!(err, "zlom: {e}");
                            return 2;
                        }
                    },
                    "--max-jobs" => {
                        i += 1;
                        match args.get(i).and_then(|v| v.parse::<usize>().ok()) {
                            Some(value) if value >= 1 => max_jobs = Some(value),
                            _ => {
                                let _ = writeln!(
                                    err,
                                    "zlom: queue worker --max-jobs: podaj liczbę >= 1"
                                );
                                return 2;
                            }
                        }
                    }
                    other => {
                        let _ = writeln!(
                            err,
                            "zlom: queue worker: nieznana opcja {other}\n{QUEUE_USAGE}"
                        );
                        return 2;
                    }
                }
                i += 1;
            }
            if stop {
                return stop_daemon(
                    &ctx,
                    "queue",
                    "queue-worker.pid",
                    &["queue", "worker"],
                    out,
                    err,
                );
            }
            if detach {
                let mut worker_args = vec![
                    "queue".to_string(),
                    "worker".to_string(),
                    "--interval".to_string(),
                    interval.to_string(),
                ];
                if let Some(max) = max_jobs {
                    worker_args.push("--max-jobs".to_string());
                    worker_args.push(max.to_string());
                }
                return detach_daemon(
                    &ctx,
                    shell.as_deref(),
                    "queue",
                    &worker_args,
                    "queue.log",
                    "queue-worker.pid",
                    out,
                    err,
                );
            }
            if let Err(e) = ensure_store_dir(&ctx.dir) {
                let _ = writeln!(err, "zlom: queue worker: {e}");
                return 1;
            }
            let worker = match FileLock::try_acquire(&ctx.dir.join("queue-worker.lock")) {
                Ok(Some(lock)) => lock,
                Ok(None) => {
                    let _ = writeln!(
                        err,
                        "zlom: queue: worker już działa ({})",
                        daemon_status(&ctx, "queue-worker.pid")
                    );
                    return 1;
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: queue: {e}");
                    return 1;
                }
            };
            if let Err(e) = write_pid_file(&ctx.dir.join("queue-worker.pid")) {
                let _ = writeln!(err, "zlom: queue worker: {e}");
                return 1;
            }
            let handle_signals = shell.is_none();
            if handle_signals {
                crate::sys::install_sigint_trap();
                crate::sys::install_sigterm_trap();
                let _ = crate::sys::take_sigint();
                let _ = crate::sys::take_sigterm();
            }
            let _ = writeln!(
                out,
                "queue worker: pid {} co {interval} s (stop: queue worker --stop albo Ctrl-C)",
                crate::sys::getpid()
            );
            let _ = out.flush();
            let mut total = 0usize;
            let mut status = 0;
            loop {
                let budget = max_jobs
                    .map(|max| max.saturating_sub(total))
                    .unwrap_or(usize::MAX);
                let (done, run_status) = queue_run_some(&ctx, shell.as_deref(), budget, out, err);
                total += done;
                if run_status != 0 {
                    status = 1;
                }
                let _ = out.flush();
                if max_jobs.map(|max| total >= max).unwrap_or(false) {
                    break;
                }
                if sleep_interruptible(interval, handle_signals) {
                    let _ = writeln!(out, "queue worker: zatrzymany sygnałem");
                    break;
                }
            }
            remove_pid_file_if_own(&ctx.dir.join("queue-worker.pid"));
            drop(worker);
            status
        }
        "status" => {
            let _ = writeln!(
                out,
                "queue: {}",
                daemon_status(&ctx, "queue-worker.pid").replace("daemon", "worker")
            );
            match load_queue(&ctx.dir) {
                Ok(store) => {
                    let count =
                        |status: &str| store.jobs.iter().filter(|j| j.status == status).count();
                    let _ = writeln!(
                        out,
                        "queue: pending={} running={} done={} failed={} cancelled={} plik={}",
                        count("pending"),
                        count("running"),
                        count("done"),
                        count("failed"),
                        count("cancelled"),
                        queue_path(&ctx.dir).display()
                    );
                    0
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: queue: {e}");
                    1
                }
            }
        }
        other => {
            let _ = writeln!(err, "zlom: queue: nieznana akcja {other}\n{QUEUE_USAGE}");
            2
        }
    }
}

// ---------------------------------------------------------------------------
// notify
// ---------------------------------------------------------------------------

pub fn cmd_notify(
    shell: Option<&mut Shell>,
    args: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let sub = args.first().map(|s| s.as_str()).unwrap_or("status");
    if matches!(sub, "--help" | "-h" | "help") {
        let _ = writeln!(out, "{NOTIFY_USAGE}");
        return 0;
    }
    let Some(ctx) = context(shell.as_deref(), "notify", err) else {
        return 1;
    };
    match sub {
        "on" | "enable" => {
            let mut settings = match load_notify(&ctx.dir) {
                Ok(settings) => settings,
                Err(e) => {
                    let _ = writeln!(err, "zlom: notify: {e}");
                    return 1;
                }
            };
            settings.enabled = true;
            settings.bell = true;
            settings.desktop = true;
            for arg in &args[1..] {
                match arg.as_str() {
                    "--no-bell" => settings.bell = false,
                    "--no-desktop" => settings.desktop = false,
                    other => {
                        let _ = writeln!(
                            err,
                            "zlom: notify on: nieznana opcja {other}\n{NOTIFY_USAGE}"
                        );
                        return 2;
                    }
                }
            }
            match store_lock(&ctx.dir).and_then(|_lock| save_notify(&ctx.dir, &settings)) {
                Ok(()) => {
                    let _ = writeln!(
                        out,
                        "notify: włączone (dzwonek={}, pulpit={}, log={})",
                        settings.bell,
                        settings.desktop,
                        notifications_log_path(&ctx.dir).display()
                    );
                    0
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: notify: {e}");
                    1
                }
            }
        }
        "off" | "disable" => {
            let mut settings = load_notify(&ctx.dir).unwrap_or_default();
            settings.enabled = false;
            match store_lock(&ctx.dir).and_then(|_lock| save_notify(&ctx.dir, &settings)) {
                Ok(()) => {
                    let _ = writeln!(out, "notify: wyłączone");
                    0
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: notify: {e}");
                    1
                }
            }
        }
        "status" => {
            let settings = effective_notify(&ctx.dir, shell.as_deref());
            let desktop_tool = ["notify-send", "termux-notification"]
                .iter()
                .find(|name| {
                    crate::secure_io::resolve_program_env(name)
                        .filter(|path| crate::secure_io::trusted_executable(path))
                        .is_some()
                })
                .copied()
                .unwrap_or("brak");
            let _ = writeln!(
                out,
                "notify: {} (dzwonek={}, pulpit={}, program pulpitu={}, log={})",
                if settings.enabled {
                    "włączone"
                } else {
                    "wyłączone (opt-in: notify on)"
                },
                settings.bell,
                settings.desktop,
                desktop_tool,
                notifications_log_path(&ctx.dir).display()
            );
            0
        }
        "send" | "test" => {
            let force = sub == "test" || args.iter().any(|a| a == "--force");
            let message: Vec<&str> = args[1..]
                .iter()
                .map(|s| s.as_str())
                .filter(|s| *s != "--force")
                .collect();
            let message = if message.is_empty() {
                "powiadomienie testowe ZLOM".to_string()
            } else {
                message.join(" ")
            };
            if validate_command(&message).is_err() {
                let _ = writeln!(
                    err,
                    "zlom: notify: treść za długa albo ze znakami sterującymi"
                );
                return 2;
            }
            if notify_error(&ctx.dir, shell.as_deref(), "ZLOM", &message, force, err) {
                let _ = writeln!(
                    out,
                    "notify: wysłano (log: {})",
                    notifications_log_path(&ctx.dir).display()
                );
                0
            } else {
                let _ = writeln!(
                    err,
                    "zlom: notify: powiadomienia wyłączone (notify on albo notify send --force)"
                );
                1
            }
        }
        "log" => {
            let count = match args.get(1) {
                None => 20usize,
                Some(value) => match value.parse::<usize>() {
                    Ok(value) if (1..=1000).contains(&value) => value,
                    _ => {
                        let _ = writeln!(err, "zlom: notify log: podaj liczbę 1..1000");
                        return 2;
                    }
                },
            };
            let path = notifications_log_path(&ctx.dir);
            match load_store_text(&path) {
                Ok(None) => {
                    let _ = writeln!(out, "brak powiadomień ({})", path.display());
                    0
                }
                Ok(Some(text)) => {
                    let lines: Vec<&str> = text.lines().collect();
                    for line in lines.iter().skip(lines.len().saturating_sub(count)) {
                        let _ = writeln!(out, "{}", crate::secure_io::sanitize_display(line));
                    }
                    0
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: notify: {e}");
                    1
                }
            }
        }
        "run" => {
            let rest: Vec<String> = if args.get(1).map(|s| s.as_str()) == Some("--") {
                args[2..].to_vec()
            } else {
                args[1..].to_vec()
            };
            let command = match validate_command(&rest.join(" ")) {
                Ok(command) => command,
                Err(e) => {
                    let _ = writeln!(err, "zlom: notify run: {e}\n{NOTIFY_USAGE}");
                    return 2;
                }
            };
            let cwd = std::env::current_dir()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            let spec = JobSpec {
                label: "notify run".to_string(),
                command: command.clone(),
                script: String::new(),
                cwd,
                timeout: 0,
                sandbox: "off".to_string(),
                unsafe_mode: shell.as_deref().map(|s| s.unsafe_mode).unwrap_or(false),
                strict_guard: false,
                env_marker: ("ZLOM_NOTIFY_RUN".to_string(), "1".to_string()),
            };
            let status = run_job(&spec, shell.as_deref(), &ctx.home, err);
            if status != 0 {
                // Jawny wrapper = zgoda na to jedno powiadomienie,
                // niezależnie od globalnego opt-in.
                notify_error(
                    &ctx.dir,
                    shell.as_deref(),
                    "ZLOM notify run: błąd",
                    &format!("{command} zakończyło się statusem {status}"),
                    true,
                    err,
                );
            }
            status
        }
        other => {
            let _ = writeln!(err, "zlom: notify: nieznana akcja {other}\n{NOTIFY_USAGE}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "zlom-automation-{tag}-{}-{}",
            std::process::id(),
            crate::secure_io::random_hex(4).unwrap()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        dir
    }

    #[test]
    fn duration_parsing() {
        assert_eq!(parse_duration("30").unwrap(), 30);
        assert_eq!(parse_duration("30s").unwrap(), 30);
        assert_eq!(parse_duration("5m").unwrap(), 300);
        assert_eq!(parse_duration("2h").unwrap(), 7200);
        assert_eq!(parse_duration("1d").unwrap(), 86_400);
        assert_eq!(parse_duration("1w").unwrap(), 604_800);
        assert!(parse_duration("").is_err());
        assert!(parse_duration("5x").is_err());
        assert!(parse_duration("-5m").is_err());
        assert!(parse_duration("999999999999999999w").is_err());
    }

    #[test]
    fn schedule_every_and_aliases() {
        let (canonical, schedule) = parse_schedule("@every 5m").unwrap();
        assert_eq!(canonical, "@every 300");
        assert_eq!(schedule.next_after(1000), Some(1300));
        assert!(parse_schedule("@every 1s").is_err());
        assert!(parse_schedule("@reboot").is_err());
        let (canonical, _) = parse_schedule("@daily").unwrap();
        assert_eq!(canonical, "0 0 * * *");
        let (canonical, _) = parse_schedule("@weekly").unwrap();
        assert_eq!(canonical, "0 0 * * 0");
    }

    #[test]
    fn schedule_calendar_fields() {
        // Codziennie o 09:30 czasu lokalnego: następny termin ma
        // lokalną godzinę 9 i minutę 30 oraz jest w przyszłości.
        let (_, schedule) = parse_schedule("30 9 * * *").unwrap();
        let after = 1_798_623_092; // 2026-12-30 09:31:32 UTC
        let next = schedule.next_after(after).unwrap();
        assert!(next > after);
        let (_, _, _, hour, minute, second) = crate::sys::local_time_parts(next);
        assert_eq!((hour, minute, second), (9, 30, 0));
        // Krok i zakres z nazwami.
        let (_, schedule) = parse_schedule("*/15 9-17 * * mon-fri").unwrap();
        let next = schedule.next_after(after).unwrap();
        let (y, mo, d, hour, minute, _) = crate::sys::local_time_parts(next);
        assert!(minute % 15 == 0);
        assert!((9..=17).contains(&hour));
        assert!((1..=5).contains(&weekday_of(y, mo, d)));
        // Lista i miesiąc nazwą.
        let (_, schedule) = parse_schedule("0 0 1 jan,jul *").unwrap();
        let next = schedule.next_after(after).unwrap();
        let (_, mo, d, h, mi, _) = crate::sys::local_time_parts(next);
        assert_eq!((d, h, mi), (1, 0, 0));
        assert!(mo == 1 || mo == 7);
    }

    #[test]
    fn schedule_dom_dow_or_semantics() {
        // 1. dzień miesiąca ALBO poniedziałek (oba ograniczone).
        let (_, schedule) = parse_schedule("0 12 1 * mon").unwrap();
        let after = 1_798_623_092;
        let next = schedule.next_after(after).unwrap();
        let (y, mo, d, h, mi, _) = crate::sys::local_time_parts(next);
        assert_eq!((h, mi), (12, 0));
        assert!(d == 1 || weekday_of(y, mo, d) == 1, "{y}-{mo}-{d}");
    }

    #[test]
    fn schedule_rejects_invalid() {
        for bad in [
            "",
            "* * * *",
            "* * * * * *",
            "60 * * * *",
            "* 24 * * *",
            "* * 0 * *",
            "* * * 13 *",
            "* * * * 8",
            "*/0 * * * *",
            "5-2 * * * *",
            "x * * * *",
            "* * * foo *",
            "1,,2 * * * *",
        ] {
            assert!(parse_schedule(bad).is_err(), "powinno odrzucić: {bad}");
        }
        // 31 lutego: poprawna składnia, brak terminu.
        let (_, schedule) = parse_schedule("0 0 31 2 *").unwrap();
        assert_eq!(schedule.next_after(1_798_623_092), None);
    }

    #[test]
    fn weekday_known_dates() {
        assert_eq!(weekday_of(1970, 1, 1), 4); // czwartek
        assert_eq!(weekday_of(2026, 12, 31), 4); // czwartek
        assert_eq!(weekday_of(2027, 1, 1), 5); // piątek
        assert_eq!(weekday_of(2000, 2, 29), 2); // wtorek
    }

    #[test]
    fn cron_roundtrip() {
        let store = CronStore {
            next_id: 3,
            jobs: vec![CronJob {
                id: 2,
                name: "kopia".to_string(),
                schedule: "@every 300".to_string(),
                command: "echo \"a b\" && echo 'c'".to_string(),
                script: String::new(),
                cwd: "/tmp".to_string(),
                enabled: true,
                created: 100,
                last_run: 200,
                next_run: 500,
                last_status: 0,
                runs: 4,
                failures: 1,
                timeout: 60,
                sandbox: "limits".to_string(),
                notify: false,
                unsafe_mode: false,
                running: false,
                running_since: 0,
                owner_pid: 0,
            }],
        };
        let text = serialize_cron(&store);
        assert_eq!(parse_cron(&text).unwrap(), store);
    }

    #[test]
    fn queue_roundtrip() {
        let store = QueueStore {
            next_id: 2,
            jobs: vec![QueueJob {
                id: 1,
                name: String::new(),
                command: String::new(),
                script: "/home/u/skrypt.zlom".to_string(),
                cwd: String::new(),
                status: "failed".to_string(),
                priority: -5,
                created: 100,
                attempts: 3,
                max_retries: 2,
                retry_delay: 30,
                next_attempt: 0,
                last_status: 7,
                started: 110,
                finished: 120,
                owner_pid: 0,
                timeout: 0,
                sandbox: "full".to_string(),
                notify: true,
                unsafe_mode: true,
            }],
        };
        let text = serialize_queue(&store);
        assert_eq!(parse_queue(&text).unwrap(), store);
    }

    #[test]
    fn store_parse_fails_closed() {
        // Nieznany klucz / blok / status / duplikat / zły harmonogram.
        assert!(
            parse_cron("job { id = 1 schedule = \"@every 60\" command = \"true\" obcy = 1 }")
                .is_err()
        );
        assert!(parse_cron("obcy { x = 1 }").is_err());
        assert!(parse_cron("job { id = 1 schedule = \"zly\" command = \"true\" }").is_err());
        assert!(parse_cron(
            "job { id = 1 schedule = \"@every 60\" command = \"true\" } \
             job { id = 1 schedule = \"@every 60\" command = \"true\" }"
        )
        .is_err());
        assert!(parse_cron("job { id = 1 schedule = \"@every 60\" }").is_err());
        assert!(parse_cron(
            "job { id = 1 schedule = \"@every 60\" command = \"true\" script = \"/x\" }"
        )
        .is_err());
        assert!(parse_queue("job { id = 1 command = \"true\" status = \"dziwny\" }").is_err());
        assert!(parse_queue("job { id = 1 command = \"true\" sandbox = \"full\" }").is_err());
        assert!(parse_notify("notify { enabled = true obcy = 1 }").is_err());
        // Pusty dokument = pusty magazyn.
        assert_eq!(parse_cron("").unwrap().jobs.len(), 0);
        assert_eq!(parse_queue("").unwrap().next_id, 1);
    }

    #[test]
    fn command_validation() {
        assert_eq!(validate_command("  echo a  ").unwrap(), "echo a");
        assert!(validate_command("").is_err());
        assert!(validate_command("echo a\necho b").is_err());
        assert!(validate_command("echo \x1b[31m").is_err());
        assert!(validate_command(&"x".repeat(MAX_COMMAND_BYTES + 1)).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn script_validation_ownership_and_symlink() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let dir = temp_dir("script");
        let script = dir.join("zadanie.zlom");
        std::fs::write(&script, "echo ok\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(validate_script(&script).is_ok());
        // Zapis dla grupy/innych = odrzucenie.
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o666)).unwrap();
        assert!(validate_script(&script).is_err());
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o600)).unwrap();
        // Symlink = odrzucenie nawet do własnego pliku.
        let link = dir.join("link.zlom");
        symlink(&script, &link).unwrap();
        assert!(validate_script(&link).is_err());
        assert!(validate_script(&dir.join("brak.zlom")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn store_io_permissions_and_symlink() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let dir = temp_dir("store");
        let path = dir.join("cron.rdza");
        save_store_text(&path, "meta { next_id = 1 }\n").unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            load_store_text(&path).unwrap().unwrap(),
            "meta { next_id = 1 }\n"
        );
        // Group-writable plik stanu = odrzucenie przy odczycie.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o620)).unwrap();
        assert!(load_store_text(&path).is_err());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        // Symlink: odczyt i zapis odrzucone, cel nietknięty.
        let victim = dir.join("victim");
        std::fs::write(&victim, "oryginal").unwrap();
        let link = dir.join("queue.rdza");
        symlink(&victim, &link).unwrap();
        assert!(load_store_text(&link).is_err());
        assert!(save_store_text(&link, "nowe").is_err());
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "oryginal");
        // Brak pliku = None.
        assert_eq!(load_store_text(&dir.join("brak.rdza")).unwrap(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn add_options_parsing() {
        let args: Vec<String> = ["--every", "5m", "--name", "kopia", "--", "echo", "a b"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let opts = parse_add_options("cron", &args).unwrap();
        assert_eq!(opts.schedule, "@every 5m");
        assert_eq!(opts.name, "kopia");
        assert_eq!(opts.command, "echo a b");
        // Harmonogram pozycyjny.
        let args: Vec<String> = ["0 9 * * mon-fri", "--", "true"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let opts = parse_add_options("cron", &args).unwrap();
        assert_eq!(opts.schedule, "0 9 * * mon-fri");
        // queue: priorytet/ponowienia; opcje cron odrzucone.
        let args: Vec<String> = ["--priority", "5", "--retries", "2", "--", "false"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let opts = parse_add_options("queue", &args).unwrap();
        assert_eq!((opts.priority, opts.retries), (5, 2));
        let args: Vec<String> = ["--every", "5m", "--", "true"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert!(parse_add_options("queue", &args).is_err());
        // Brak komendy i skryptu / oba naraz / full bez skryptu.
        let args: Vec<String> = ["--every", "5m"].iter().map(|s| s.to_string()).collect();
        assert!(parse_add_options("cron", &args).is_err());
        let args: Vec<String> = ["--script", "/x", "--", "true"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert!(parse_add_options("queue", &args).is_err());
        let args: Vec<String> = ["--sandbox", "full", "--", "true"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert!(parse_add_options("queue", &args).is_err());
    }

    #[test]
    fn notify_opt_in_and_log() {
        let dir = temp_dir("notify");
        let mut err: Vec<u8> = Vec::new();
        // Domyślnie wyłączone: brak logu i dzwonka.
        assert!(!notify_error(
            &dir,
            None,
            "ZLOM test",
            "blad",
            false,
            &mut err
        ));
        assert!(err.is_empty());
        assert!(!notifications_log_path(&dir).exists());
        // Jawna zgoda (force) działa i loguje, dzwonek w err.
        assert!(notify_error(
            &dir,
            None,
            "ZLOM test",
            "blad\nz ESC \x1b[31m",
            true,
            &mut err
        ));
        assert_eq!(err, vec![0x07]);
        let log = std::fs::read_to_string(notifications_log_path(&dir)).unwrap();
        assert!(log.contains("ZLOM test: blad z ESC"), "{log:?}");
        assert!(!log.contains('\x1b'));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(notifications_log_path(&dir))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pid_alive_self_and_dead() {
        assert!(pid_alive(crate::sys::getpid() as i64));
        assert!(!pid_alive(0));
        assert!(!pid_alive(-5));
    }
}

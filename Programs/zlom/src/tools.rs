//! Narzędzia ZLOM: Doctor, Watch, Session, Sysmon.
//! Builtiny `doctor|watch|session|sysmon` i tryby CLI
//! `zlom doctor|watch|session|sysmon`. Rust std + własne FFI
//! inotify (Linux); bez inotify Watch spada na polling.

use crate::shell::Shell;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// URL proxy bez danych logowania do wypisywania (doctor, tor
/// status): `scheme://user:haslo@host` -> `scheme://***@host`.
/// Samo hasło nigdy nie trafia do wyjścia ani JSON-a.
pub fn redact_proxy_url(url: &str) -> String {
    if let Some((scheme, rest)) = url.split_once("://") {
        let authority_end = rest.find('/').unwrap_or(rest.len());
        let authority = &rest[..authority_end];
        if let Some(at) = authority.rfind('@') {
            return format!(
                "{scheme}://***@{}{}",
                &authority[at + 1..],
                &rest[authority_end..]
            );
        }
    }
    url.to_string()
}

pub fn json_escape(s: &str) -> String {
    let mut out = String::new();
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
    out
}

fn home_of(shell: Option<&Shell>) -> String {
    shell
        .and_then(|s| s.get_var("HOME").map(|v| v.to_string()))
        .or_else(|| std::env::var("HOME").ok())
        .unwrap_or_else(|| ".".into())
}

fn find_tool(shell: Option<&Shell>, name: &str) -> Option<PathBuf> {
    // Tylko PATH (bezwzględne wpisy) i katalogi względem binarki zlom.
    // Nigdy cwd: `doctor` w cudzym repo nie może wykonać podstawionego
    // Programs/rdza/target/release/rdza przez samo sprawdzenie wersji.
    let path_var = shell
        .and_then(|s| s.get_var("PATH").map(|v| v.to_string()))
        .or_else(|| std::env::var("PATH").ok())
        .unwrap_or_default();
    if let Some(path) = crate::secure_io::resolve_program(name, &path_var)
        .filter(|path| crate::secure_io::trusted_executable(path))
    {
        return Some(path);
    }
    let exe = std::env::current_exe().ok()?;
    let mut dir = exe.parent()?.to_path_buf();
    let rels = [
        format!("Programs/rdza/target/release/{name}"),
        format!("Programs/swapsrv/target/release/{name}"),
        format!("Programs/zlom/target/release/{name}"),
        format!("Translations/target/release/{name}"),
        format!("rdza/target/release/{name}"),
        format!("swapsrv/target/release/{name}"),
        format!("../rdza/target/release/{name}"),
        format!("../swapsrv/target/release/{name}"),
        format!("../../Translations/target/release/{name}"),
        name.to_string(),
    ];
    for _ in 0..6 {
        for rel in &rels {
            for candidate_name in crate::os::exe_candidates(rel) {
                let candidate = dir.join(candidate_name);
                if crate::secure_io::trusted_executable(&candidate) {
                    return Some(candidate);
                }
            }
        }
        if !dir.pop() {
            break;
        }
    }
    None
}

fn tool_version(path: &Path) -> Option<String> {
    let mut command = std::process::Command::new(path);
    command.arg("--version").stdin(std::process::Stdio::null());
    let output =
        crate::secure_io::run_captured(&mut command, Duration::from_secs(5), 64 * 1024).ok()?;
    if output.timed_out {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let line = crate::secure_io::sanitize_one_line(text.lines().next().unwrap_or("").trim())
        .chars()
        .take(256)
        .collect::<String>();
    if line.is_empty() {
        None
    } else {
        Some(line)
    }
}

#[cfg(unix)]
fn mode_of(path: &Path) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .ok()
        .map(|m| m.permissions().mode() & 0o777)
}
#[cfg(not(unix))]
fn mode_of(_path: &Path) -> Option<u32> {
    None
}

fn disk_free_kb(path: &Path) -> Option<(u64, u64)> {
    // df -kP <path>: Filesystem 1024-blocks Used Available Capacity Mounted
    let df = crate::secure_io::resolve_program_env("df")
        .filter(|path| crate::secure_io::trusted_executable(path))?;
    let mut command = std::process::Command::new(df);
    command
        .args(["-kP"])
        .arg(path)
        .stdin(std::process::Stdio::null());
    let output =
        crate::secure_io::run_captured(&mut command, Duration::from_secs(5), 64 * 1024).ok()?;
    if output.timed_out {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().nth(1)?;
    let fields: Vec<&str> = line.split_whitespace().collect();
    let total: u64 = fields.get(1)?.parse().ok()?;
    let avail: u64 = fields.get(3)?.parse().ok()?;
    Some((avail, total))
}

// ---------------------------------------------------------------- Doctor

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Ok,
    Warn,
    Fail,
}

impl Status {
    fn label(self) -> &'static str {
        match self {
            Status::Ok => "OK",
            Status::Warn => "WARN",
            Status::Fail => "FAIL",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Check {
    pub name: String,
    pub status: Status,
    pub detail: String,
    pub fix: String,
}

fn check(name: &str, status: Status, detail: String, fix: &str) -> Check {
    Check {
        name: name.to_string(),
        status,
        detail,
        fix: fix.to_string(),
    }
}

// --- Doctor --fix: pomocnicy bezpiecznych napraw ---
// Zasady: nigdy nie nadpisujemy istniejącego pliku (create_new),
// nigdy nie podążamy za symlinkiem (ani plik, ani katalog nadrzędny
// pod HOME), chmod weryfikujemy ponownym odczytem trybu.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PathKind {
    Missing,
    Symlink,
    File,
    Dir,
    Socket,
    Other,
}

fn path_kind(path: &Path) -> PathKind {
    match std::fs::symlink_metadata(path) {
        Err(_) => PathKind::Missing,
        Ok(meta) if meta.file_type().is_symlink() => PathKind::Symlink,
        Ok(meta) if meta.is_dir() => PathKind::Dir,
        Ok(meta) if meta.is_file() => PathKind::File,
        Ok(meta) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::FileTypeExt;
                if meta.file_type().is_socket() {
                    return PathKind::Socket;
                }
            }
            let _ = meta;
            PathKind::Other
        }
    }
}

/// Czy któryś katalog nadrzędny `path` pod `home` jest symlinkiem
/// (np. ~/.zlom -> /gdzieś): naprawy przez taki katalog są zakazane.
fn has_symlink_ancestor(home: &Path, path: &Path) -> bool {
    let Ok(rel) = path.strip_prefix(home) else {
        return false;
    };
    let mut current = home.to_path_buf();
    let components: Vec<_> = rel.components().collect();
    for component in &components[..components.len().saturating_sub(1)] {
        current.push(component.as_os_str());
        if path_kind(&current) == PathKind::Symlink {
            return true;
        }
    }
    false
}

fn set_mode(path: &Path, mode: u32) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        // Nie chmodujemy przez symlink ani cudzych plików.
        let Ok(meta) = std::fs::symlink_metadata(path) else {
            return false;
        };
        if meta.file_type().is_symlink() || meta.uid() != crate::sys::getuid() {
            return false;
        }
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).is_ok()
            && mode_of(path) == Some(mode)
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
        true
    }
}

/// Tworzy plik tylko, gdy nie istnieje (create_new), z trybem 0600.
/// Ok(true) = utworzony, Ok(false) = już istniał (nietknięty).
fn create_file_0600(path: &Path, content: &str) -> std::io::Result<bool> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(path) {
        Ok(mut file) => {
            file.write_all(content.as_bytes())?;
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e),
    }
}

/// Katalog roboczy: twórz brakujący, napraw luźne uprawnienia.
/// `private` = docelowo 0700; inaczej tylko zdejmij zapis grupy/innych.
fn doctor_dir(home: &Path, rel: &str, private: bool, fix: bool) -> Check {
    let path = home.join(rel);
    let label = format!("katalog {rel}");
    match path_kind(&path) {
        PathKind::Symlink => check(
            &label,
            Status::Warn,
            format!(
                "{} jest symlinkiem — doctor nie podąża za symlinkami",
                path.display()
            ),
            "usuń symlink ręcznie, jeśli to nie zamierzone",
        ),
        PathKind::File | PathKind::Socket | PathKind::Other => check(
            &label,
            Status::Fail,
            format!("{} istnieje, ale nie jest katalogiem", path.display()),
            "przenieś/usuń ten plik ręcznie",
        ),
        PathKind::Dir => {
            let mode = mode_of(&path).unwrap_or(0);
            let loose = if private {
                mode & 0o077 != 0
            } else {
                mode & 0o022 != 0
            };
            if !loose {
                return check(
                    &label,
                    Status::Ok,
                    format!("{} ({mode:03o})", path.display()),
                    "",
                );
            }
            let target = if private { 0o700 } else { mode & !0o022 };
            if fix && set_mode(&path, target) {
                check(
                    &label,
                    Status::Ok,
                    format!(
                        "{} (chmod {target:03o} naprawione z {mode:03o})",
                        path.display()
                    ),
                    "",
                )
            } else {
                check(
                    &label,
                    Status::Warn,
                    format!("{} ma luźne uprawnienia ({mode:03o})", path.display()),
                    &format!("chmod {target:03o} {}", path.display()),
                )
            }
        }
        PathKind::Missing => {
            if !fix {
                return check(
                    &label,
                    Status::Warn,
                    format!("brak {}", path.display()),
                    "doctor --fix utworzy katalogi",
                );
            }
            if has_symlink_ancestor(home, &path) {
                return check(
                    &label,
                    Status::Warn,
                    format!(
                        "{}: katalog nadrzędny jest symlinkiem — nie tworzę",
                        path.display()
                    ),
                    "usuń symlink ręcznie, jeśli to nie zamierzone",
                );
            }
            // Tworzenie krok po kroku: każdy brakujący katalog powstaje
            // z docelowym trybem, istniejący symlink przerywa naprawę.
            let create_result = (|| -> std::io::Result<()> {
                let mut current = home.to_path_buf();
                for component in Path::new(rel).components() {
                    if let std::path::Component::Normal(part) = component {
                        current.push(part);
                        match path_kind(&current) {
                            PathKind::Dir => {}
                            PathKind::Missing => {
                                if private {
                                    crate::secure_io::ensure_private_dir(&current)?;
                                } else {
                                    let mut builder = std::fs::DirBuilder::new();
                                    #[cfg(unix)]
                                    {
                                        use std::os::unix::fs::DirBuilderExt;
                                        builder.mode(0o755);
                                    }
                                    builder.create(&current)?;
                                }
                                if path_kind(&current) != PathKind::Dir {
                                    return Err(std::io::Error::new(
                                        std::io::ErrorKind::InvalidInput,
                                        "katalog zamieniony w trakcie tworzenia",
                                    ));
                                }
                            }
                            _ => {
                                return Err(std::io::Error::new(
                                    std::io::ErrorKind::InvalidInput,
                                    "ścieżka nie jest katalogiem",
                                ))
                            }
                        }
                    }
                }
                Ok(())
            })();
            match create_result {
                Ok(()) => {
                    let target = if private {
                        0o700
                    } else {
                        mode_of(&path).unwrap_or(0o755) & !0o022
                    };
                    check(
                        &label,
                        Status::Ok,
                        format!("utworzony {} ({target:03o})", path.display()),
                        "",
                    )
                }
                Err(e) => check(
                    &label,
                    Status::Fail,
                    format!("nie można utworzyć {}: {e}", path.display()),
                    "mkdir -p i chmod 700",
                ),
            }
        }
    }
}

/// Plik konfiguracyjny/historii: brakujący twórz z bezpieczną
/// treścią domyślną (0600, nigdy nie nadpisuj), luźne uprawnienia
/// istniejącego napraw do 0600.
fn doctor_file(home: &Path, label: &str, rel: &str, default_content: &str, fix: bool) -> Check {
    let path = home.join(rel);
    match path_kind(&path) {
        PathKind::Symlink => check(
            label,
            Status::Warn,
            format!("{} jest symlinkiem — doctor go nie rusza", path.display()),
            "usuń symlink ręcznie, jeśli to nie zamierzone",
        ),
        PathKind::Dir | PathKind::Socket | PathKind::Other => check(
            label,
            Status::Fail,
            format!("{} istnieje, ale nie jest plikiem", path.display()),
            "przenieś/usuń ręcznie",
        ),
        PathKind::File => {
            let mode = mode_of(&path).unwrap_or(0);
            if mode & 0o077 == 0 {
                return check(
                    label,
                    Status::Ok,
                    format!("{} ({mode:03o})", path.display()),
                    "",
                );
            }
            if fix && set_mode(&path, 0o600) {
                check(
                    label,
                    Status::Ok,
                    format!("{} (chmod 600 naprawione z {mode:03o})", path.display()),
                    "",
                )
            } else {
                check(
                    label,
                    Status::Warn,
                    format!("{} dostępny dla grupy/innych ({mode:03o})", path.display()),
                    &format!("chmod 600 {}", path.display()),
                )
            }
        }
        PathKind::Missing => {
            if !fix {
                return check(
                    label,
                    Status::Warn,
                    format!("brak {}", path.display()),
                    "doctor --fix utworzy z bezpiecznymi ustawieniami domyślnymi (0600)",
                );
            }
            if has_symlink_ancestor(home, &path) {
                return check(
                    label,
                    Status::Warn,
                    format!(
                        "{}: katalog nadrzędny jest symlinkiem — nie tworzę",
                        path.display()
                    ),
                    "usuń symlink ręcznie, jeśli to nie zamierzone",
                );
            }
            match create_file_0600(&path, default_content) {
                Ok(true) => check(
                    label,
                    Status::Ok,
                    format!("utworzony {} (0600, ustawienia domyślne)", path.display()),
                    "",
                ),
                Ok(false) => check(
                    label,
                    Status::Ok,
                    format!("{} już istnieje — nietknięty", path.display()),
                    "",
                ),
                Err(e) => check(
                    label,
                    Status::Fail,
                    format!("nie można utworzyć {}: {e}", path.display()),
                    "sprawdź uprawnienia katalogu nadrzędnego",
                ),
            }
        }
    }
}

/// Pliki prywatne (sesje, tokeny mux, schowek): luźne uprawnienia
/// napraw do 0600. Symlinki pomijamy i raportujemy, nie podążamy.
fn doctor_private_files(home: &Path, fix: bool) -> Option<Check> {
    let mut total = 0usize;
    let mut loose = 0usize;
    let mut fixed = 0usize;
    let mut symlinks = 0usize;
    for (dir_rel, suffix) in [
        (".zlom/sessions", ".rdza"),
        (".zlom/mux", ".token"),
        (".zlom/mux", "clipboard.txt"),
    ] {
        let dir = home.join(dir_rel);
        if path_kind(&dir) != PathKind::Dir {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.take(4096).filter_map(|e| e.ok()) {
            if total >= 4096 {
                break;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let wanted = if suffix.starts_with('.') {
                name.ends_with(suffix)
            } else {
                name == suffix
            };
            if !wanted {
                continue;
            }
            total += 1;
            match path_kind(&entry.path()) {
                PathKind::Symlink => symlinks += 1,
                PathKind::File => {
                    let mode = mode_of(&entry.path()).unwrap_or(0);
                    if mode & 0o077 != 0 {
                        loose += 1;
                        if fix && set_mode(&entry.path(), 0o600) {
                            fixed += 1;
                        }
                    }
                }
                _ => {}
            }
        }
    }
    if total == 0 {
        return None;
    }
    if loose == 0 && symlinks == 0 {
        return Some(check(
            "pliki sesji/tokeny",
            Status::Ok,
            format!("{total} plików, uprawnienia prywatne"),
            "",
        ));
    }
    if fix && fixed == loose && symlinks == 0 {
        return Some(check(
            "pliki sesji/tokeny",
            Status::Ok,
            format!("{total} plików, chmod 600 naprawione dla {fixed}"),
            "",
        ));
    }
    Some(check(
        "pliki sesji/tokeny",
        Status::Warn,
        format!("{total} plików, {loose} z luźnymi uprawnieniami, {symlinks} symlinków (pomijane)"),
        "doctor --fix ustawi chmod 600 (symlinki usuń ręcznie)",
    ))
}

/// Martwe sockety mux (~/.zlom/mux/*.sock): żywy odpowiada PING/PONG,
/// martwy odrzuca połączenie (ECONNREFUSED). Przy --fix usuwamy
/// tylko sockety (nie zwykłe pliki ani symlinki) i ich tokeny,
/// po ponownym sprawdzeniu tuż przed usunięciem.
fn doctor_mux_sockets(home: &Path, fix: bool) -> Check {
    if !crate::os::capabilities().mux {
        return check(
            "sockety mux",
            Status::Ok,
            format!(
                "mux niedostępny na tej platformie ({}); nie sprawdzam socketów unixowych",
                crate::os::capabilities_summary()
            ),
            "",
        );
    }
    let dir = home.join(".zlom").join("mux");
    let mut live = 0usize;
    let mut stale: Vec<PathBuf> = Vec::new();
    let mut other = 0usize;
    if path_kind(&dir) == PathKind::Dir {
        if let Ok(entries) = std::fs::read_dir(&dir) {
            // Cap sond: każdy martwy/żywy socket może czekać 300 ms.
            for entry in entries.take(512).filter_map(|e| e.ok()) {
                if live + stale.len() + other >= 128 {
                    other += 1;
                    break;
                }
                let name = entry.file_name().to_string_lossy().to_string();
                if !name.ends_with(".sock") {
                    continue;
                }
                let path = entry.path();
                if path_kind(&path) != PathKind::Socket {
                    other += 1;
                    continue;
                }
                match mux_socket_state(&path) {
                    MuxSocket::Live => live += 1,
                    MuxSocket::Stale => stale.push(path),
                    MuxSocket::Unknown => other += 1,
                }
            }
        }
    }
    if stale.is_empty() && other == 0 {
        return check(
            "sockety mux",
            Status::Ok,
            if live == 0 {
                "brak socketów".into()
            } else {
                format!("{live} żywych sesji mux")
            },
            "",
        );
    }
    if !fix {
        return check(
            "sockety mux",
            Status::Warn,
            format!(
                "{live} żywych, {} martwych, {other} innych plików .sock (nie ruszam)",
                stale.len()
            ),
            "doctor --fix usunie martwe sockety i ich tokeny",
        );
    }
    let mut removed = 0usize;
    for path in &stale {
        // Wyścig ze startującym daemonem: przed usunięciem socket
        // musi nadal być tym samym plikiem i nadal odrzucać.
        let before = std::fs::symlink_metadata(path).ok();
        if path_kind(path) != PathKind::Socket || mux_socket_state(path) != MuxSocket::Stale {
            continue;
        }
        let after = std::fs::symlink_metadata(path).ok();
        let same = match (&before, &after) {
            (Some(a), Some(b)) => a.len() == b.len() && a.modified().ok() == b.modified().ok(),
            _ => false,
        };
        if same && std::fs::remove_file(path).is_ok() {
            removed += 1;
            // Token martwej sesji to martwy sekret: usuń razem.
            if let Some(stem) = path.file_stem() {
                let token = dir.join(format!("{}.token", stem.to_string_lossy()));
                if path_kind(&token) == PathKind::File {
                    let _ = std::fs::remove_file(&token);
                }
            }
        }
    }
    if removed == stale.len() && other == 0 {
        check(
            "sockety mux",
            Status::Ok,
            format!("{live} żywych, usunięto {removed} martwych socketów (z tokenami)"),
            "",
        )
    } else {
        check(
            "sockety mux",
            Status::Warn,
            format!(
                "{live} żywych, usunięto {removed} z {} martwych, {other} innych plików .sock (nie ruszam)",
                stale.len()
            ),
            "sprawdź ręcznie ~/.zlom/mux",
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MuxSocket {
    Live,
    Stale,
    Unknown,
}

fn mux_socket_state(path: &Path) -> MuxSocket {
    #[cfg(unix)]
    {
        use std::io::{Read, Write};
        let mut stream = match std::os::unix::net::UnixStream::connect(path) {
            Ok(stream) => stream,
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
                return MuxSocket::Stale;
            }
            Err(_) => return MuxSocket::Unknown,
        };
        let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
        if stream.write_all(b"PING\n").is_err() {
            return MuxSocket::Unknown;
        }
        let mut buf = [0u8; 16];
        match stream.read(&mut buf) {
            Ok(n) if n >= 4 && &buf[..4] == b"PONG" => MuxSocket::Live,
            // Połączenie przyjęte, ale to nie daemon mux: nie ruszamy.
            _ => MuxSocket::Unknown,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        MuxSocket::Unknown
    }
}

pub fn doctor_checks(shell: Option<&Shell>, fix: bool) -> Vec<Check> {
    let home = home_of(shell);
    doctor_checks_at(Path::new(&home), shell, fix)
}

fn doctor_checks_at(home_path: &Path, shell: Option<&Shell>, fix: bool) -> Vec<Check> {
    let home = home_path.display().to_string();
    let mut checks = Vec::new();

    // Platforma
    match crate::platform::Platform::detect() {
        Some(p) => checks.push(check(
            "platforma",
            Status::Ok,
            format!("{p} ({})", p.rust_triple()),
            "",
        )),
        None => checks.push(check(
            "platforma",
            Status::Warn,
            format!(
                "niezadeklarowana ({}-{})",
                std::env::consts::OS,
                std::env::consts::ARCH
            ),
            "obsługiwane: android-arm/arm64, termux, linux-x86_64/amd64, linux-i386",
        )),
    }

    checks.push(check(
        "możliwości platformy",
        Status::Ok,
        crate::os::capabilities_summary(),
        "",
    ));

    // Programy środowiska RDZA
    for (name, required) in [
        ("zlom", true),
        ("rdza", true),
        ("cola", false),
        ("swapsrv", false),
        ("translate", false),
    ] {
        if name == "zlom" {
            checks.push(check(
                "program zlom",
                Status::Ok,
                format!("zlom {}", env!("CARGO_PKG_VERSION")),
                "",
            ));
            continue;
        }
        match find_tool(shell, name) {
            Some(path) => {
                let version = tool_version(&path).unwrap_or_else(|| "wersja nieznana".into());
                checks.push(check(
                    &format!("program {name}"),
                    Status::Ok,
                    format!("{} ({version})", path.display()),
                    "",
                ));
            }
            None => checks.push(check(
                &format!("program {name}"),
                if required { Status::Fail } else { Status::Warn },
                "nie znaleziono w PATH ani w Programs/".into(),
                "zbuduj program (cargo build --release) i dodaj katalog do PATH",
            )),
        }
    }

    // Katalogi robocze najpierw (configi lądują w środku).
    for (rel, private) in [
        (".zlom", true),
        (".zlom/plugins", true),
        (".zlom/mux", true),
        (".zlom/sessions", true),
        (".rdza", false),
        (".swapsrv", false),
    ] {
        checks.push(doctor_dir(home_path, rel, private, fix));
    }

    // Konfiguracje: brakujące --fix tworzy z bezpiecznymi
    // ustawieniami domyślnymi (0600), istniejących nigdy nie rusza
    // poza naprawą luźnych uprawnień.
    checks.push(doctor_file(
        home_path,
        "config zlom",
        ".zlom/config.rdza",
        &crate::config::example(),
        fix,
    ));
    checks.push(doctor_file(
        home_path,
        "zlomrc",
        ".zlomrc",
        "# ~/.zlomrc — plik startowy ZLOM (chmod 600).\n\
         # Komendy tu wpisane wykonują się przy starcie interaktywnej powłoki.\n",
        fix,
    ));
    checks.push(doctor_file(
        home_path,
        "config rdza",
        ".rdza/config.rdza",
        "# Konfiguracja RDZA — ~/.rdza/config.rdza (chmod 600).\n\
         # Brak aktywnych ustawień = wartości domyślne.\n\
         # Domyślny zestaw repozytoriów zapisze: rdza init\n",
        fix,
    ));
    checks.push(doctor_file(
        home_path,
        "config swapsrv",
        ".swapsrv/config.rdza",
        "# Konfiguracja SWAPSRV — ~/.swapsrv/config.rdza (chmod 600).\n\
         # Brak aktywnych ustawień = domyślnie http://127.0.0.1:7421.\n\
         # client {\n#     url = \"http://127.0.0.1:7421\"\n# }\n",
        fix,
    ));

    // Historia: plik 0600 (tworzony pusty, gdy brak), lock tylko
    // naprawiamy, gdy istnieje (powstaje przy użyciu).
    checks.push(doctor_file(home_path, "historia", ".zlom_history", "", fix));
    if path_kind(&home_path.join(".zlom_history.lock")) != PathKind::Missing {
        checks.push(doctor_file(
            home_path,
            "historia lock",
            ".zlom_history.lock",
            "",
            fix,
        ));
    }
    if let Some(check) = doctor_private_files(home_path, fix) {
        checks.push(check);
    }
    checks.push(doctor_mux_sockets(home_path, fix));

    // PATH
    let path_var = shell
        .and_then(|s| s.get_var("PATH").map(|v| v.to_string()))
        .or_else(|| std::env::var("PATH").ok())
        .unwrap_or_default();
    if path_var.is_empty() {
        checks.push(check(
            "PATH",
            Status::Fail,
            "pusty".into(),
            "export PATH=/usr/bin:/bin:$HOME/.local/bin",
        ));
    } else {
        let mut bad: Vec<String> = Vec::new();
        for dir in crate::os::split_path_list(&path_var).into_iter().take(256) {
            if dir.is_empty() {
                bad.push("(pusty wpis = cwd)".into());
            } else if !crate::os::path_entry_is_absolute(dir) {
                bad.push(format!(
                    "względny: {}",
                    crate::secure_io::sanitize_one_line(dir)
                ));
            } else if !Path::new(dir).is_dir() {
                bad.push(format!(
                    "brak katalogu: {}",
                    crate::secure_io::sanitize_one_line(dir)
                ));
            }
            if bad.len() >= 16 {
                break;
            }
        }
        if bad.is_empty() {
            checks.push(check(
                "PATH",
                Status::Ok,
                format!("{} wpisów", crate::os::split_path_list(&path_var).len()),
                "",
            ));
        } else {
            checks.push(check(
                "PATH",
                Status::Warn,
                bad.join(", "),
                "usuń puste/względne wpisy PATH",
            ));
        }
    }

    // Tor
    let proxy = shell
        .and_then(|s| s.get_var("ALL_PROXY").map(|v| v.to_string()))
        .or_else(|| std::env::var("ALL_PROXY").ok());
    let tor_reachable = std::net::TcpStream::connect_timeout(
        &"127.0.0.1:9050".parse().unwrap(),
        Duration::from_millis(300),
    )
    .is_ok();
    match (proxy, tor_reachable) {
        (Some(p), true) => checks.push(check(
            "tor",
            Status::Ok,
            format!("ALL_PROXY={}, SOCKS odpowiada", redact_proxy_url(&p)),
            "",
        )),
        (Some(p), false) => checks.push(check(
            "tor",
            Status::Fail,
            format!(
                "ALL_PROXY={}, ale 127.0.0.1:9050 nie odpowiada",
                redact_proxy_url(&p)
            ),
            "uruchom tor (pkg install tor; tor) albo tor off",
        )),
        (None, true) => checks.push(check(
            "tor",
            Status::Ok,
            "SOCKS 127.0.0.1:9050 odpowiada, proxy nieustawione (tor on włącza)".into(),
            "",
        )),
        (None, false) => checks.push(check(
            "tor",
            Status::Warn,
            "brak SOCKS 127.0.0.1:9050".into(),
            "opcjonalnie: pkg install tor / Orbot",
        )),
    }

    // HOME uprawnienia i dysk. --fix zdejmuje tylko zapis
    // grupy/innych (odczyt/wykonanie zostają: to decyzja użytkownika).
    if let Some(mode) = mode_of(home_path) {
        if mode & 0o022 != 0 {
            let target = mode & !0o022;
            if fix && path_kind(home_path) == PathKind::Dir && set_mode(home_path, target) {
                checks.push(check(
                    "HOME uprawnienia",
                    Status::Ok,
                    format!("{home} (chmod {target:03o} naprawione z {mode:03o})"),
                    "",
                ));
            } else {
                checks.push(check(
                    "HOME uprawnienia",
                    Status::Warn,
                    format!("{home} zapisywalny dla grupy/innych ({mode:03o})"),
                    &format!("chmod {target:03o} $HOME"),
                ));
            }
        } else {
            checks.push(check(
                "HOME uprawnienia",
                Status::Ok,
                format!("{home} ({mode:03o})"),
                "",
            ));
        }
    }
    match disk_free_kb(home_path) {
        Some((avail, total)) if total > 0 => {
            let used_pct = 100.0 * (1.0 - avail as f64 / total as f64);
            let status = if used_pct > 95.0 {
                Status::Fail
            } else if used_pct > 85.0 {
                Status::Warn
            } else {
                Status::Ok
            };
            checks.push(check(
                "dysk",
                status,
                format!(
                    "wolne {:.1} GiB z {:.1} GiB ({used_pct:.0}% zajęte)",
                    avail as f64 / 1048576.0,
                    total as f64 / 1048576.0
                ),
                "zwolnij miejsce (rdza cache-clean, cargo clean)",
            ));
        }
        _ => checks.push(check(
            "dysk",
            Status::Warn,
            "nie udało się odczytać df".into(),
            "sprawdź df -h",
        )),
    }

    checks
}

pub fn cmd_doctor(
    shell: Option<&Shell>,
    args: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let mut json = false;
    let mut fix = false;
    for arg in args {
        match arg.as_str() {
            "--json" => json = true,
            "--fix" => fix = true,
            "--help" | "-h" => {
                let _ = writeln!(out, "doctor [--json] [--fix] — diagnostyka środowiska RDZA: programy, configi, platforma, tor, PATH, uprawnienia, dysk");
                return 0;
            }
            other => {
                let _ = writeln!(err, "zlom: doctor: nieznana opcja {other}");
                return 2;
            }
        }
    }
    let checks = doctor_checks(shell, fix);
    let fails = checks.iter().filter(|c| c.status == Status::Fail).count();
    let warns = checks.iter().filter(|c| c.status == Status::Warn).count();
    if json {
        let items: Vec<String> = checks
            .iter()
            .map(|c| {
                format!(
                    "{{\"name\":\"{}\",\"status\":\"{}\",\"detail\":\"{}\",\"fix\":\"{}\"}}",
                    json_escape(&c.name),
                    c.status.label().to_lowercase(),
                    json_escape(&c.detail),
                    json_escape(&c.fix)
                )
            })
            .collect();
        let _ = writeln!(
            out,
            "{{\"checks\":[{}],\"fail\":{fails},\"warn\":{warns}}}",
            items.join(",")
        );
    } else {
        let _ = writeln!(out, "ZLOM Doctor — środowisko RDZA");
        for c in &checks {
            let _ = writeln!(
                out,
                "[{}] {}: {}",
                c.status.label(),
                crate::secure_io::sanitize_one_line(&c.name),
                crate::secure_io::sanitize_one_line(&c.detail)
            );
            if c.status != Status::Ok && !c.fix.is_empty() {
                let _ = writeln!(
                    out,
                    "       naprawa: {}",
                    crate::secure_io::sanitize_one_line(&c.fix)
                );
            }
        }
        let _ = writeln!(
            out,
            "podsumowanie: {} FAIL, {} WARN, {} OK",
            fails,
            warns,
            checks.len() - fails - warns
        );
    }
    if fails > 0 {
        1
    } else {
        0
    }
}

// ----------------------------------------------------------------- Watch

#[derive(Clone, PartialEq, Debug)]
pub struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
}

fn snapshot(paths: &[PathBuf], recursive: bool) -> BTreeMap<PathBuf, FileStamp> {
    let mut map = BTreeMap::new();
    let mut stack: Vec<PathBuf> = paths.to_vec();
    let mut visited = 0usize;
    while let Some(path) = stack.pop() {
        visited += 1;
        if visited > 20000 {
            break;
        }
        match std::fs::symlink_metadata(&path) {
            Ok(meta) => {
                map.insert(
                    path.clone(),
                    FileStamp {
                        len: meta.len(),
                        modified: meta.modified().ok(),
                    },
                );
                if recursive && meta.is_dir() && !meta.file_type().is_symlink() {
                    if let Ok(entries) = std::fs::read_dir(&path) {
                        for entry in entries.take(20000).filter_map(|e| e.ok()) {
                            if stack.len() + map.len() >= 20000 {
                                break;
                            }
                            stack.push(entry.path());
                        }
                    }
                }
            }
            Err(_) => {
                map.insert(
                    path.clone(),
                    FileStamp {
                        len: 0,
                        modified: None,
                    },
                );
            }
        }
    }
    map
}

pub fn diff_snapshots(
    old: &BTreeMap<PathBuf, FileStamp>,
    new: &BTreeMap<PathBuf, FileStamp>,
) -> Vec<PathBuf> {
    let mut changed = Vec::new();
    for (path, stamp) in new {
        if old.get(path) != Some(stamp) {
            changed.push(path.clone());
        }
    }
    for path in old.keys() {
        if !new.contains_key(path) {
            changed.push(path.clone());
        }
    }
    changed.sort();
    changed.dedup();
    changed
}

#[cfg(target_os = "linux")]
mod inotify {
    use std::ffi::CString;
    use std::os::unix::io::RawFd;
    use std::path::Path;

    extern "C" {
        fn inotify_init1(flags: i32) -> RawFd;
        fn inotify_add_watch(fd: RawFd, path: *const u8, mask: u32) -> i32;
        #[allow(improper_ctypes)]
        #[link_name = "read"]
        fn read_ffi(fd: RawFd, buf: *mut std::ffi::c_void, count: usize) -> isize;
        fn close(fd: RawFd) -> i32;
        #[link_name = "poll"]
        fn poll_ffi(fds: *mut std::ffi::c_void, nfds: u64, timeout: i32) -> i32;
    }
    #[repr(C)]
    struct PollFd {
        fd: RawFd,
        events: i16,
        revents: i16,
    }
    const IN_NONBLOCK: i32 = 0o4000;
    const IN_CLOEXEC: i32 = 0o2000000;
    const IN_MODIFY: u32 = 0x0000_0002;
    const IN_ATTRIB: u32 = 0x0000_0004;
    const IN_MOVED_FROM: u32 = 0x0000_0040;
    const IN_MOVED_TO: u32 = 0x0000_0080;
    const IN_CREATE: u32 = 0x0000_0100;
    const IN_DELETE: u32 = 0x0000_0200;
    const IN_DELETE_SELF: u32 = 0x0000_0400;
    const IN_MOVE_SELF: u32 = 0x0000_0800;

    pub struct Inotify {
        fd: RawFd,
    }
    impl Inotify {
        pub fn new(paths: &[std::path::PathBuf]) -> Option<Inotify> {
            let fd = unsafe { inotify_init1(IN_NONBLOCK | IN_CLOEXEC) };
            if fd < 0 {
                return None;
            }
            let mask = IN_MODIFY
                | IN_ATTRIB
                | IN_MOVED_FROM
                | IN_MOVED_TO
                | IN_CREATE
                | IN_DELETE
                | IN_DELETE_SELF
                | IN_MOVE_SELF;
            let mut added = 0;
            for path in paths {
                if add(fd, path, mask) {
                    added += 1;
                }
                // Dla pliku obserwuj też katalog nadrzędny (create/delete).
                if path.is_file() {
                    if let Some(parent) = path.parent() {
                        if add(fd, parent, mask) {
                            added += 1;
                        }
                    }
                }
            }
            if added == 0 {
                unsafe { close(fd) };
                return None;
            }
            Some(Inotify { fd })
        }
        /// Czeka do timeout_ms; true gdy przyszło zdarzenie.
        pub fn wait_event(&self, timeout_ms: i32) -> bool {
            let mut pfd = PollFd {
                fd: self.fd,
                events: 1, // POLLIN
                revents: 0,
            };
            let ready = unsafe {
                poll_ffi(
                    &mut pfd as *mut PollFd as *mut std::ffi::c_void,
                    1,
                    timeout_ms,
                )
            };
            if ready > 0 && pfd.revents & 1 != 0 {
                let mut buf = [0u8; 8192];
                let _ = unsafe {
                    read_ffi(
                        self.fd,
                        buf.as_mut_ptr() as *mut std::ffi::c_void,
                        buf.len(),
                    )
                };
                true
            } else {
                false
            }
        }
    }
    fn add(fd: RawFd, path: &Path, mask: u32) -> bool {
        let Ok(cpath) = CString::new(path.as_os_str().as_encoded_bytes()) else {
            return false;
        };
        unsafe { inotify_add_watch(fd, cpath.as_ptr() as *const u8, mask) >= 0 }
    }
    impl Drop for Inotify {
        fn drop(&mut self) {
            unsafe { close(self.fd) };
        }
    }
}

pub struct WatchOptions {
    pub paths: Vec<PathBuf>,
    pub command: Option<String>,
    pub interval_ms: u64,
    pub debounce_ms: u64,
    pub recursive: bool,
    pub max_events: Option<usize>,
    pub timeout_secs: Option<u64>,
    pub polling: bool,
    /// Powiadom (notify) o błędzie komendy --exec (opt-in flagą).
    pub notify_on_error: bool,
}

pub fn run_watch(opts: &WatchOptions, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    if opts.paths.is_empty() || opts.paths.len() > 1024 {
        let _ = writeln!(err, "zlom: watch: podaj 1..1024 ścieżek");
        return 2;
    }
    // Zakresy chronią przed busy-loop (0 ms), przepełnieniem poll i32
    // i debounce dłuższym niż cały timeout.
    let interval_ms = opts.interval_ms.clamp(10, 60_000);
    let debounce_ms = opts.debounce_ms.min(60_000);
    if opts.command.is_some() && crate::os::is_windows() {
        let _ = writeln!(
            err,
            "zlom: watch --exec: brak /bin/sh na Windows; monitorowanie bez komendy działa,              komendę uruchom w WSL/Termux"
        );
        return 126;
    }
    #[cfg(target_os = "linux")]
    let ino = if opts.polling {
        None
    } else {
        inotify::Inotify::new(&opts.paths)
    };
    #[cfg(not(target_os = "linux"))]
    let ino: Option<()> = None;
    let backend = if ino.is_some() { "inotify" } else { "polling" };
    let _ = writeln!(
        out,
        "watch ({backend}): {}",
        opts.paths
            .iter()
            .map(|p| crate::secure_io::sanitize_one_line(&p.to_string_lossy()))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let _ = out.flush();
    let mut current = snapshot(&opts.paths, opts.recursive);
    let start = Instant::now();
    let mut events = 0usize;
    loop {
        if let Some(timeout) = opts.timeout_secs {
            if start.elapsed() >= Duration::from_secs(timeout) {
                return 0;
            }
        }
        let wait_ms = match opts.timeout_secs {
            Some(timeout) => {
                let remaining = Duration::from_secs(timeout).saturating_sub(start.elapsed());
                if remaining.is_zero() {
                    return 0;
                }
                interval_ms.min(remaining.as_millis() as u64)
            }
            None => interval_ms,
        };
        #[cfg(target_os = "linux")]
        if let Some(ino) = &ino {
            ino.wait_event(wait_ms.min(i32::MAX as u64) as i32);
        } else {
            std::thread::sleep(Duration::from_millis(wait_ms));
        }
        #[cfg(not(target_os = "linux"))]
        std::thread::sleep(Duration::from_millis(wait_ms));
        let next = snapshot(&opts.paths, opts.recursive);
        let changed = diff_snapshots(&current, &next);
        if changed.is_empty() {
            current = next;
            continue;
        }
        // Debounce: czekaj aż zmiany ucichną.
        if debounce_ms > 0 {
            let sleep_ms = match opts.timeout_secs {
                Some(timeout) => debounce_ms.min(
                    Duration::from_secs(timeout)
                        .saturating_sub(start.elapsed())
                        .as_millis() as u64,
                ),
                None => debounce_ms,
            };
            std::thread::sleep(Duration::from_millis(sleep_ms));
        }
        let settled = snapshot(&opts.paths, opts.recursive);
        let changed = diff_snapshots(&current, &settled);
        current = settled;
        if changed.is_empty() {
            continue;
        }
        events += 1;
        for path in changed.iter().take(1000) {
            let _ = writeln!(
                out,
                "zmiana: {}",
                crate::secure_io::sanitize_one_line(&path.to_string_lossy())
            );
        }
        let _ = out.flush();
        if let Some(command) = &opts.command {
            let status = std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg(command)
                .env(
                    "ZLOM_WATCH_PATH",
                    changed
                        .first()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default(),
                )
                .env(
                    "ZLOM_WATCH_PATHS",
                    changed
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>()
                        .join(":"),
                )
                .status();
            match status {
                Ok(s) => {
                    let code = s.code().unwrap_or(-1);
                    let _ = writeln!(out, "watch: komenda status {code}");
                    if code != 0 && opts.notify_on_error {
                        crate::automation::notify_watch_error(
                            &format!("{command} zakończyło się statusem {code}"),
                            err,
                        );
                    }
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: watch: komenda: {e}");
                    if opts.notify_on_error {
                        crate::automation::notify_watch_error(
                            &format!("{command}: nie udało się uruchomić: {e}"),
                            err,
                        );
                    }
                }
            }
            let _ = out.flush();
        }
        if let Some(max) = opts.max_events {
            if events >= max {
                return 0;
            }
        }
    }
}

pub fn cmd_watch(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let mut opts = WatchOptions {
        paths: Vec::new(),
        command: None,
        interval_ms: 500,
        debounce_ms: 200,
        recursive: false,
        max_events: None,
        timeout_secs: None,
        polling: false,
        notify_on_error: false,
    };
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let take = |i: &mut usize| -> Option<String> {
            *i += 1;
            args.get(*i).cloned()
        };
        match arg.as_str() {
            "--help" | "-h" => {
                let _ = writeln!(out, "watch <ścieżka...> [--exec KOMENDA] [--interval MS] [--debounce MS] [-r] [--polling] [--max-events N] [--timeout S] [--notify-on-error]\n  monitoruje pliki (inotify, fallback polling), po zmianie uruchamia komendę ($ZLOM_WATCH_PATH); --notify-on-error powiadamia o jej błędzie (notify)");
                return 0;
            }
            "--exec" | "-e" => {
                opts.command = take(&mut i);
                if opts.command.is_none()
                    || opts
                        .command
                        .as_deref()
                        .map(|c| c.len() > 8192)
                        .unwrap_or(false)
                {
                    let _ = writeln!(err, "zlom: watch --exec: podaj komendę (max 8192 B)");
                    return 2;
                }
            }
            "--interval" => match take(&mut i).and_then(|v| v.parse::<u64>().ok()) {
                Some(value) if (10..=60_000).contains(&value) => opts.interval_ms = value,
                _ => {
                    let _ = writeln!(err, "zlom: watch --interval: zakres 10..60000 ms");
                    return 2;
                }
            },
            "--debounce" => match take(&mut i).and_then(|v| v.parse::<u64>().ok()) {
                Some(value) if value <= 60_000 => opts.debounce_ms = value,
                _ => {
                    let _ = writeln!(err, "zlom: watch --debounce: zakres 0..60000 ms");
                    return 2;
                }
            },
            "-r" | "--recursive" => opts.recursive = true,
            "--polling" => opts.polling = true,
            "--notify-on-error" => opts.notify_on_error = true,
            "--max-events" => match take(&mut i).and_then(|v| v.parse::<usize>().ok()) {
                Some(value) if (1..=100_000).contains(&value) => opts.max_events = Some(value),
                _ => {
                    let _ = writeln!(err, "zlom: watch --max-events: zakres 1..100000");
                    return 2;
                }
            },
            "--timeout" => match take(&mut i).and_then(|v| v.parse::<u64>().ok()) {
                Some(value) if (1..=86_400).contains(&value) => opts.timeout_secs = Some(value),
                _ => {
                    let _ = writeln!(err, "zlom: watch --timeout: zakres 1..86400 s");
                    return 2;
                }
            },
            "--" => {
                let rest: Vec<String> = args[i + 1..].to_vec();
                if !rest.is_empty() {
                    opts.command = Some(rest.join(" "));
                }
                break;
            }
            other if other.starts_with('-') => {
                let _ = writeln!(err, "zlom: watch: nieznana opcja {other}");
                return 2;
            }
            path => opts.paths.push(PathBuf::from(path)),
        }
        i += 1;
    }
    run_watch(&opts, out, err)
}

// --------------------------------------------------------------- Session

pub fn session_dir(shell: Option<&Shell>) -> PathBuf {
    if let Ok(dir) = std::env::var("ZLOM_SESSION_DIR") {
        let path = PathBuf::from(dir);
        if path.is_absolute() {
            return path;
        }
    }
    PathBuf::from(home_of(shell)).join(".zlom").join("sessions")
}

/// Czy zmienną wolno zapisać/przywrócić z sesji. Sesja może pochodzić
/// z rejestru, więc loader/PATH/HOME/edytor nie mogą się przez nią
/// wstrzyknąć; PATH tylko z samymi bezwzględnymi wpisami.
fn session_env_allowed(name: &str, value: &str) -> bool {
    if !crate::config::valid_env_name(name)
        || name.len() > 128
        || value.len() > 8192
        || sensitive_key(name)
        || sensitive_value(value)
        || crate::config::dangerous_env_name(name)
    {
        return false;
    }
    if name == "PATH" {
        return !crate::guard::path_has_unsafe_entry(value);
    }
    !crate::config::untrusted_env_name(name)
}

fn valid_alias_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('-')
        && !name.contains('/')
        && name.chars().all(|c| !c.is_whitespace() && !c.is_control())
}

#[derive(Default, Debug, PartialEq)]
pub struct SavedSession {
    pub name: String,
    pub cwd: String,
    pub vars: BTreeMap<String, String>,
    pub aliases: BTreeMap<String, String>,
    pub history: Vec<String>,
}

fn sensitive_key(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    [
        "TOKEN",
        "PASSWORD",
        "SECRET",
        "KEY",
        "PASSWD",
        "CREDENTIAL",
        "PROXY",
        "AUTH",
    ]
    .iter()
    .any(|needle| upper.contains(needle))
        || upper.starts_with("JARVIS_")
        || upper.starts_with("HATCH_")
}

/// Wartość z danymi logowania w URL (scheme://user:haslo@host)
/// nigdy nie trafia do zapisanej sesji.
fn sensitive_value(value: &str) -> bool {
    if let Some(rest) = value.split("://").nth(1) {
        let authority = rest.split('/').next().unwrap_or("");
        if authority.contains('@') && authority.contains(':') {
            return true;
        }
    }
    false
}

pub fn serialize_session(session: &SavedSession) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "session {{\n  name = \"{}\"\n  cwd = \"{}\"\n}}\n",
        json_escape(&session.name),
        json_escape(&session.cwd)
    ));
    out.push_str("env {\n");
    for (k, v) in &session.vars {
        out.push_str(&format!("  {} = \"{}\"\n", k, json_escape(v)));
    }
    out.push_str("}\naliases {\n");
    for (k, v) in &session.aliases {
        out.push_str(&format!("  {} = \"{}\"\n", k, json_escape(v)));
    }
    out.push_str("}\nhistory {\n");
    for entry in &session.history {
        out.push_str(&format!("  entry = \"{}\"\n", json_escape(entry)));
    }
    out.push_str("}\n");
    out
}

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub fn parse_session(text: &str) -> SavedSession {
    let mut session = SavedSession::default();
    let mut block = String::new();
    for line in text.lines().take(10_000) {
        if line.len() > 16 * 1024 {
            continue;
        }
        let line = line.trim();
        if let Some(name) = line.strip_suffix('{') {
            block = name.trim().to_string();
            continue;
        }
        if line == "}" {
            block.clear();
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            let key = key.trim().to_string();
            let raw = value.trim();
            let raw = raw
                .strip_prefix('"')
                .and_then(|r| r.strip_suffix('"'))
                .unwrap_or(raw);
            let value = unescape(raw);
            match block.as_str() {
                "session" if key == "name" && value.len() <= 128 => session.name = value,
                "session" if key == "cwd" && value.len() <= 4096 => session.cwd = value,
                "env" if session.vars.len() < 512 && key.len() <= 128 && value.len() <= 8192 => {
                    session.vars.insert(key, value);
                }
                "aliases"
                    if session.aliases.len() < 512
                        && valid_alias_name(&key)
                        && value.len() <= 4096 =>
                {
                    session.aliases.insert(key, value);
                }
                "history" if session.history.len() < 1000 && value.len() <= 8192 => {
                    session.history.push(value)
                }
                _ => {}
            }
        }
    }
    session
}

pub fn cmd_session(
    shell: Option<&mut Shell>,
    args: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let dir = session_dir(shell.as_deref());
    let sub = args.first().map(|s| s.as_str()).unwrap_or("list");
    match sub {
        "--help" | "-h" | "help" => {
            let _ = writeln!(out, "session list|save <nazwa> [--mux]|restore <nazwa>|show <nazwa>|delete <nazwa>|mux <nazwa>|publish <nazwa> [wersja]|fetch <nazwa> [wersja]\n  zapisane sesje: cwd/env/aliasy/historia w ~/.zlom/sessions/<nazwa>.rdza; mux = sesja multipleksera; publish/fetch = artefakt rdza-package w SWAPSRV");
            0
        }
        "list" => {
            let mut names = Vec::new();
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for entry in entries.take(4096).filter_map(|e| e.ok()) {
                    let file = entry.file_name().to_string_lossy().to_string();
                    if let Some(name) = file.strip_suffix(".rdza") {
                        if crate::mux::valid_session_name(name) {
                            names.push(name.to_string());
                        }
                    }
                }
            }
            names.sort();
            names.truncate(1024);
            for name in &names {
                let _ = writeln!(out, "sesja {name}");
            }
            if crate::os::capabilities().mux {
                for name in crate::mux::list_sessions() {
                    let _ = writeln!(
                        out,
                        "mux {} (aktywna)",
                        crate::secure_io::sanitize_one_line(&name)
                    );
                }
            } else {
                let _ = writeln!(
                    out,
                    "mux: niedostępny na tej platformie ({})",
                    crate::os::capabilities_summary()
                );
            }
            if names.is_empty() {
                let _ = writeln!(out, "brak zapisanych sesji (session save <nazwa>)");
            }
            0
        }
        "save" => {
            let Some(name) = args.get(1) else {
                let _ = writeln!(err, "zlom: session save: podaj nazwę");
                return 2;
            };
            if !crate::mux::valid_session_name(name) {
                let _ = writeln!(err, "zlom: session: nieprawidłowa nazwa {name}");
                return 2;
            }
            let cwd = std::env::current_dir()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            let mut session = SavedSession {
                name: name.clone(),
                cwd: cwd.clone(),
                ..Default::default()
            };
            if let Some(shell) = shell.as_deref() {
                for (k, v) in &shell.vars {
                    if shell.exported.contains(k)
                        && session_env_allowed(k, v)
                        && session.vars.len() < 512
                    {
                        session.vars.insert(k.clone(), v.clone());
                    }
                }
                for (k, v) in &shell.aliases {
                    if valid_alias_name(k) && v.len() <= 4096 && session.aliases.len() < 512 {
                        session.aliases.insert(k.clone(), v.clone());
                    }
                }
                let start = shell.history.len().saturating_sub(200);
                session.history = shell.history[start..]
                    .iter()
                    .filter(|entry| entry.len() <= 8192)
                    .cloned()
                    .collect();
            } else {
                for (k, v) in std::env::vars() {
                    if session_env_allowed(&k, &v) && session.vars.len() < 512 {
                        session.vars.insert(k, v);
                    }
                }
            }
            if let Err(e) = crate::secure_io::ensure_private_dir(&dir) {
                let _ = writeln!(err, "zlom: session: {e}");
                return 1;
            }
            let path = dir.join(format!("{name}.rdza"));
            match crate::secure_io::write_private_atomic(
                &path,
                serialize_session(&session).as_bytes(),
                0o600,
            ) {
                Ok(()) => {
                    let _ = writeln!(out, "sesja {name} zapisana: {}", path.display());
                    if args.iter().any(|a| a == "--mux") {
                        return crate::mux::run_cli(&[
                            "new".into(),
                            name.clone(),
                            cwd,
                            "-d".into(),
                        ]);
                    }
                    0
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: session: {e}");
                    1
                }
            }
        }
        "publish" | "fetch" => {
            // Artefakt sesji/narzędzia w SWAPSRV jako rdza-package.
            let Some(name) = args.get(1) else {
                let _ = writeln!(err, "zlom: session {sub}: podaj nazwę");
                return 2;
            };
            if !crate::mux::valid_session_name(name) {
                let _ = writeln!(err, "zlom: session: nieprawidłowa nazwa {name}");
                return 2;
            }
            let version = args.get(2).cloned().unwrap_or_else(|| "0.1.0".into());
            if !crate::plugin_api::valid_version(&version) {
                let _ = writeln!(err, "zlom: session {sub}: zła wersja: {version}");
                return 2;
            }
            let path = dir.join(format!("{name}.rdza"));
            if sub == "publish"
                && !std::fs::symlink_metadata(&path)
                    .map(|m| m.is_file() && !m.file_type().is_symlink())
                    .unwrap_or(false)
            {
                let _ = writeln!(err, "zlom: session publish: brak pliku sesji {name}");
                return 1;
            }
            if sub == "fetch"
                && std::fs::symlink_metadata(&path)
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(false)
            {
                let _ = writeln!(err, "zlom: session fetch: cel jest symlinkiem");
                return 1;
            }
            let a: Vec<String> = if sub == "publish" {
                vec![
                    "put".into(),
                    path.to_string_lossy().into_owned(),
                    "--name".into(),
                    format!("session-{name}"),
                    "--version".into(),
                    version,
                    "--kind".into(),
                    "rdza-package".into(),
                ]
            } else {
                if let Err(e) = crate::secure_io::ensure_private_dir(&dir) {
                    let _ = writeln!(err, "zlom: session: {e}");
                    return 1;
                }
                vec![
                    "get".into(),
                    format!("session-{name}"),
                    version,
                    "--kind".into(),
                    "rdza-package".into(),
                    "-o".into(),
                    path.to_string_lossy().into_owned(),
                ]
            };
            let Some(swapsrv) = find_tool(shell.as_deref(), "swapsrv") else {
                let _ = writeln!(err, "zlom: session: nie znaleziono zaufanego swapsrv");
                return 127;
            };
            let mut command = std::process::Command::new(swapsrv);
            command.args(&a).env_clear();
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
                "RDZA_TOR",
                "PREFIX",
                "TMPDIR",
            ] {
                let value = shell
                    .as_deref()
                    .and_then(|s| s.get_var(key).map(|v| v.to_string()))
                    .or_else(|| std::env::var(key).ok());
                if let Some(value) = value {
                    if key == "PATH" {
                        command.env(key, crate::sandbox::sanitize_path(&value));
                    } else {
                        command.env(key, value);
                    }
                }
            }
            match command.status() {
                Ok(st) => st.code().unwrap_or(1),
                Err(e) => {
                    let _ = writeln!(err, "zlom: session: swapsrv: {e}");
                    1
                }
            }
        }
        "show" | "restore" => {
            let Some(name) = args.get(1) else {
                let _ = writeln!(err, "zlom: session {sub}: podaj nazwę");
                return 2;
            };
            if !crate::mux::valid_session_name(name) {
                let _ = writeln!(err, "zlom: session: nieprawidłowa nazwa {name}");
                return 2;
            }
            let path = dir.join(format!("{name}.rdza"));
            let text = match crate::secure_io::read_capped_string(&path, 4 * 1024 * 1024) {
                Ok(text) => text,
                Err(e) => {
                    let _ = writeln!(err, "zlom: session {name}: {e}");
                    return 1;
                }
            };
            let session = parse_session(&text);
            if sub == "show" {
                let _ = write!(out, "{}", crate::secure_io::sanitize_display(&text));
                return 0;
            }
            // restore: cwd tylko bezwzględny katalog, env filtrowane
            // tak samo jak przy zapisie (sesja z rejestru nie wstrzyknie
            // LD_PRELOAD/PATH z cwd/HOME/edytora).
            if !session.cwd.is_empty()
                && (!Path::new(&session.cwd).is_absolute() || !Path::new(&session.cwd).is_dir())
            {
                let _ = writeln!(
                    err,
                    "zlom: session: cwd z sesji nie jest istniejącym katalogiem bezwzględnym: {}",
                    crate::secure_io::sanitize_one_line(&session.cwd)
                );
                return 1;
            }
            let mut skipped_env = 0usize;
            if let Some(shell) = shell {
                for (k, v) in &session.vars {
                    if session_env_allowed(k, v) {
                        shell.set_var(k, v, true);
                    } else {
                        skipped_env += 1;
                    }
                }
                for (k, v) in &session.aliases {
                    if valid_alias_name(k) && v.len() <= 4096 {
                        shell.aliases.insert(k.clone(), v.clone());
                    }
                }
                for entry in &session.history {
                    if shell.history.len() < 10_000 && !shell.history.contains(entry) {
                        shell.history.push(entry.clone());
                    }
                }
                if !session.cwd.is_empty() {
                    if let Err(e) = std::env::set_current_dir(&session.cwd) {
                        let _ = writeln!(err, "zlom: session: cd {}: {e}", session.cwd);
                        return 1;
                    }
                    shell.set_var("PWD", &session.cwd, true);
                }
                shell.set_var("ZLOM_SESSION", name, true);
            } else {
                for (k, v) in &session.vars {
                    if session_env_allowed(k, v) {
                        std::env::set_var(k, v);
                    } else {
                        skipped_env += 1;
                    }
                }
                if !session.cwd.is_empty() {
                    if let Err(e) = std::env::set_current_dir(&session.cwd) {
                        let _ = writeln!(err, "zlom: session: cd {}: {e}", session.cwd);
                        return 1;
                    }
                }
                let _ = writeln!(
                    out,
                    "cd {}",
                    crate::secure_io::sanitize_one_line(&session.cwd)
                );
            }
            if skipped_env > 0 {
                let _ = writeln!(
                    err,
                    "zlom: session: pominięto {skipped_env} niedozwolonych zmiennych env z sesji"
                );
            }
            let _ = writeln!(
                out,
                "sesja {name} przywrócona: {}",
                crate::secure_io::sanitize_one_line(&session.cwd)
            );
            0
        }
        "delete" | "rm" => {
            let Some(name) = args.get(1) else {
                return 2;
            };
            if !crate::mux::valid_session_name(name) {
                return 2;
            }
            let path = dir.join(format!("{name}.rdza"));
            if !std::fs::symlink_metadata(&path)
                .map(|m| m.is_file() && !m.file_type().is_symlink())
                .unwrap_or(false)
            {
                let _ = writeln!(err, "zlom: session: brak pliku sesji {name}");
                return 1;
            }
            match std::fs::remove_file(&path) {
                Ok(()) => {
                    let _ = writeln!(out, "sesja {name} usunięta");
                    0
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: session: {e}");
                    1
                }
            }
        }
        "mux" => {
            let Some(name) = args.get(1) else {
                return crate::mux::run_cli(&["list".into()]);
            };
            if !crate::mux::valid_session_name(name) {
                let _ = writeln!(err, "zlom: session: nieprawidłowa nazwa {name}");
                return 2;
            }
            if crate::os::capabilities().mux && crate::mux::list_sessions().contains(name) {
                crate::mux::run_cli(&["attach".into(), name.clone()])
            } else {
                // Przywróć cwd z zapisanej sesji, jeśli istnieje.
                let path = dir.join(format!("{name}.rdza"));
                let cwd = crate::secure_io::read_capped_string(&path, 4 * 1024 * 1024)
                    .map(|t| parse_session(&t).cwd)
                    .ok()
                    .filter(|c| {
                        !c.is_empty() && Path::new(c).is_absolute() && Path::new(c).is_dir()
                    })
                    .unwrap_or_else(|| {
                        std::env::current_dir()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|_| ".".into())
                    });
                crate::mux::run_cli(&["new".into(), name.clone(), cwd])
            }
        }
        other => {
            let _ = writeln!(
                err,
                "zlom: session: nieznana akcja {other} (list|save|restore|show|delete|mux)"
            );
            2
        }
    }
}

// ---------------------------------------------------------------- Sysmon

#[derive(Default, Clone, Debug)]
pub struct SysSnapshot {
    pub cpu_pct: f64,
    pub cpu_cores: usize,
    pub mem_total_kb: u64,
    pub mem_avail_kb: u64,
    pub swap_total_kb: u64,
    pub swap_free_kb: u64,
    pub load: [f64; 3],
    pub uptime_secs: u64,
    pub disk_used_pct: f64,
    pub disk_avail_kb: u64,
    pub net_rx_bytes: u64,
    pub net_tx_bytes: u64,
    pub processes: Vec<ProcInfo>,
}

#[derive(Clone, Debug)]
pub struct ProcInfo {
    pub pid: u32,
    pub name: String,
    pub cpu_ticks: u64,
    pub rss_kb: u64,
}

impl SysSnapshot {
    pub fn mem_used_pct(&self) -> f64 {
        if self.mem_total_kb == 0 {
            0.0
        } else {
            100.0 * (1.0 - self.mem_avail_kb as f64 / self.mem_total_kb as f64)
        }
    }
}

pub fn parse_cpu_times(stat: &str) -> Option<(u64, u64, usize)> {
    let mut total = None;
    let mut cores = 0usize;
    for line in stat.lines().take(4096) {
        if line.starts_with("cpu ") {
            let fields: Vec<u64> = line
                .strip_prefix("cpu ")
                .unwrap_or("")
                .split_whitespace()
                .filter_map(|f| f.parse().ok())
                .collect();
            if fields.len() >= 5 {
                let idle = fields[3].saturating_add(fields[4]); // idle + iowait
                total = Some((
                    fields.iter().fold(0u64, |acc, v| acc.saturating_add(*v)),
                    idle,
                ));
            }
        } else if line.starts_with("cpu") {
            cores += 1;
        }
    }
    total.map(|(t, idle)| (t, idle, cores))
}

pub fn cpu_percent(before: (u64, u64), after: (u64, u64)) -> f64 {
    let total_delta = after.0.saturating_sub(before.0) as f64;
    let idle_delta = after.1.saturating_sub(before.1) as f64;
    if total_delta <= 0.0 {
        0.0
    } else {
        (100.0 * (1.0 - idle_delta / total_delta)).clamp(0.0, 100.0)
    }
}

pub fn parse_meminfo(text: &str) -> BTreeMap<String, u64> {
    let mut map = BTreeMap::new();
    for line in text.lines().take(1024) {
        if let Some((key, rest)) = line.split_once(':') {
            if let Some(value) = rest.split_whitespace().next().and_then(|v| v.parse().ok()) {
                map.insert(key.to_string(), value);
            }
        }
    }
    map
}

pub fn parse_net_dev(text: &str) -> (u64, u64) {
    let mut rx = 0u64;
    let mut tx = 0u64;
    for line in text.lines().take(4096).skip(2) {
        let Some((iface, rest)) = line.split_once(':') else {
            continue;
        };
        if iface.trim() == "lo" {
            continue;
        }
        let fields: Vec<u64> = rest
            .split_whitespace()
            .filter_map(|f| f.parse().ok())
            .collect();
        if fields.len() >= 9 {
            rx = rx.saturating_add(fields[0]);
            tx = tx.saturating_add(fields[8]);
        }
    }
    (rx, tx)
}

pub fn parse_proc_stat(text: &str) -> Option<(u32, String, u64, u64)> {
    // pid (comm) state ppid ... utime(14) stime(15) ... rss(24, strony)
    let open = text.find('(')?;
    let close = text.rfind(')')?;
    if close <= open {
        return None;
    }
    let pid: u32 = text[..open].trim().parse().ok()?;
    let name = text[open + 1..close].chars().take(256).collect();
    let rest_text = text.get(close + 1..)?.trim_start();
    let rest: Vec<&str> = rest_text.split_whitespace().take(64).collect();
    // rest[0] = pole 3 (state); utime = pole 14 -> rest[11]
    let utime: u64 = rest.get(11)?.parse().ok()?;
    let stime: u64 = rest.get(12)?.parse().ok()?;
    let rss_pages: i64 = rest.get(21).and_then(|v| v.parse().ok()).unwrap_or(0);
    let rss_kb = if rss_pages > 0 {
        (rss_pages as u64).saturating_mul(4)
    } else {
        0
    };
    Some((pid, name, utime.saturating_add(stime), rss_kb))
}

fn read_processes(limit: usize) -> Vec<ProcInfo> {
    let mut procs = Vec::new();
    if let Ok(entries) = std::fs::read_dir("/proc") {
        for entry in entries.take(8192).filter_map(|e| e.ok()) {
            if procs.len() >= 4096 {
                break;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            if let Ok(text) =
                crate::secure_io::read_capped_string(&entry.path().join("stat"), 64 * 1024)
            {
                if let Some((pid, comm, ticks, rss_kb)) = parse_proc_stat(&text) {
                    procs.push(ProcInfo {
                        pid,
                        name: comm,
                        cpu_ticks: ticks,
                        rss_kb,
                    });
                }
            }
        }
    }
    procs.sort_by(|a, b| b.cpu_ticks.cmp(&a.cpu_ticks).then(b.rss_kb.cmp(&a.rss_kb)));
    procs.truncate(limit);
    procs
}

pub fn sys_snapshot(sample_ms: u64) -> SysSnapshot {
    let mut snap = SysSnapshot::default();
    let stat1 = crate::secure_io::read_capped_string(Path::new("/proc/stat"), 1024 * 1024)
        .unwrap_or_default();
    let before = parse_cpu_times(&stat1);
    if sample_ms > 0 {
        std::thread::sleep(Duration::from_millis(sample_ms.min(5000)));
    }
    let stat2 = crate::secure_io::read_capped_string(Path::new("/proc/stat"), 1024 * 1024)
        .unwrap_or_default();
    if let (Some((t1, i1, _)), Some((t2, i2, cores))) = (before, parse_cpu_times(&stat2)) {
        snap.cpu_pct = cpu_percent((t1, i1), (t2, i2));
        snap.cpu_cores = cores;
    }
    let mem = parse_meminfo(
        &crate::secure_io::read_capped_string(Path::new("/proc/meminfo"), 256 * 1024)
            .unwrap_or_default(),
    );
    snap.mem_total_kb = *mem.get("MemTotal").unwrap_or(&0);
    snap.mem_avail_kb = *mem
        .get("MemAvailable")
        .or_else(|| mem.get("MemFree"))
        .unwrap_or(&0);
    snap.swap_total_kb = *mem.get("SwapTotal").unwrap_or(&0);
    snap.swap_free_kb = *mem.get("SwapFree").unwrap_or(&0);
    if let Ok(load) = crate::secure_io::read_capped_string(Path::new("/proc/loadavg"), 4096) {
        let fields: Vec<f64> = load
            .split_whitespace()
            .take(3)
            .filter_map(|f| f.parse().ok())
            .collect();
        for (i, value) in fields.into_iter().enumerate() {
            snap.load[i] = value;
        }
    }
    if let Ok(uptime) = crate::secure_io::read_capped_string(Path::new("/proc/uptime"), 4096) {
        snap.uptime_secs = uptime
            .split_whitespace()
            .next()
            .and_then(|v| v.parse::<f64>().ok())
            .map(|v| v as u64)
            .unwrap_or(0);
    }
    if let Some((avail, total)) = disk_free_kb(Path::new("/")) {
        snap.disk_avail_kb = avail;
        if total > 0 {
            snap.disk_used_pct = 100.0 * (1.0 - avail as f64 / total as f64);
        }
    }
    let (rx, tx) = parse_net_dev(
        &crate::secure_io::read_capped_string(Path::new("/proc/net/dev"), 1024 * 1024)
            .unwrap_or_default(),
    );
    snap.net_rx_bytes = rx;
    snap.net_tx_bytes = tx;
    snap.processes = read_processes(10);
    snap
}

fn bar(pct: f64, width: usize) -> String {
    let filled = ((pct.clamp(0.0, 100.0) / 100.0) * width as f64).round() as usize;
    format!("[{}{}]", "#".repeat(filled), "-".repeat(width - filled))
}

pub fn format_snapshot(snap: &SysSnapshot) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "CPU  {} {:5.1}%  ({} rdzeni, load {:.2} {:.2} {:.2})\n",
        bar(snap.cpu_pct, 20),
        snap.cpu_pct,
        snap.cpu_cores,
        snap.load[0],
        snap.load[1],
        snap.load[2]
    ));
    out.push_str(&format!(
        "RAM  {} {:5.1}%  (wolne {:.1} GiB z {:.1} GiB, swap wolny {:.1} GiB)\n",
        bar(snap.mem_used_pct(), 20),
        snap.mem_used_pct(),
        snap.mem_avail_kb as f64 / 1048576.0,
        snap.mem_total_kb as f64 / 1048576.0,
        snap.swap_free_kb as f64 / 1048576.0
    ));
    out.push_str(&format!(
        "DYSK {} {:5.1}%  (wolne {:.1} GiB na /)\n",
        bar(snap.disk_used_pct, 20),
        snap.disk_used_pct,
        snap.disk_avail_kb as f64 / 1048576.0
    ));
    out.push_str(&format!(
        "SIEĆ rx {:.1} MiB  tx {:.1} MiB   uptime {}d {}h {}m\n",
        snap.net_rx_bytes as f64 / 1048576.0,
        snap.net_tx_bytes as f64 / 1048576.0,
        snap.uptime_secs / 86400,
        (snap.uptime_secs % 86400) / 3600,
        (snap.uptime_secs % 3600) / 60
    ));
    out.push_str("PID    RSS MiB  CPU ticki  NAZWA\n");
    for proc in &snap.processes {
        out.push_str(&format!(
            "{:<6} {:7.1}  {:9}  {}\n",
            proc.pid,
            proc.rss_kb as f64 / 1024.0,
            proc.cpu_ticks,
            crate::secure_io::sanitize_one_line(&proc.name)
        ));
    }
    out
}

pub fn snapshot_json(snap: &SysSnapshot) -> String {
    let procs: Vec<String> = snap
        .processes
        .iter()
        .map(|p| {
            format!(
                "{{\"pid\":{},\"name\":\"{}\",\"cpu_ticks\":{},\"rss_kb\":{}}}",
                p.pid,
                json_escape(&p.name),
                p.cpu_ticks,
                p.rss_kb
            )
        })
        .collect();
    format!(
        "{{\"cpu_pct\":{:.1},\"cpu_cores\":{},\"mem_total_kb\":{},\"mem_avail_kb\":{},\"mem_used_pct\":{:.1},\"swap_total_kb\":{},\"swap_free_kb\":{},\"load\":[{:.2},{:.2},{:.2}],\"uptime_secs\":{},\"disk_used_pct\":{:.1},\"disk_avail_kb\":{},\"net_rx_bytes\":{},\"net_tx_bytes\":{},\"processes\":[{}]}}",
        snap.cpu_pct,
        snap.cpu_cores,
        snap.mem_total_kb,
        snap.mem_avail_kb,
        snap.mem_used_pct(),
        snap.swap_total_kb,
        snap.swap_free_kb,
        snap.load[0],
        snap.load[1],
        snap.load[2],
        snap.uptime_secs,
        snap.disk_used_pct,
        snap.disk_avail_kb,
        snap.net_rx_bytes,
        snap.net_tx_bytes,
        procs.join(",")
    )
}

pub fn cmd_sysmon(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let mut json = false;
    let mut top = false;
    let mut count: usize = 1;
    let mut interval_ms: u64 = 1000;
    let mut cpu_max: Option<f64> = None;
    let mut mem_max: Option<f64> = None;
    let mut disk_max: Option<f64> = None;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let take = |i: &mut usize| -> Option<String> {
            *i += 1;
            args.get(*i).cloned()
        };
        match arg.as_str() {
            "--help" | "-h" => {
                let _ = writeln!(out, "sysmon [--json] [--top] [--count N] [--interval MS] [--cpu-max PCT] [--mem-max PCT] [--disk-max PCT]\n  monitoring systemu z /proc: CPU/RAM/dysk/sieć/procesy; przekroczenie progu = ALERT i status 2");
                return 0;
            }
            "--json" => json = true,
            "--top" => top = true,
            "--count" => match take(&mut i).and_then(|v| v.parse::<usize>().ok()) {
                Some(value) if (1..=100_000).contains(&value) => count = value,
                _ => {
                    let _ = writeln!(err, "zlom: sysmon --count: zakres 1..100000");
                    return 2;
                }
            },
            "--interval" => match take(&mut i).and_then(|v| v.parse::<u64>().ok()) {
                Some(value) if (100..=60_000).contains(&value) => interval_ms = value,
                _ => {
                    let _ = writeln!(err, "zlom: sysmon --interval: zakres 100..60000 ms");
                    return 2;
                }
            },
            "--cpu-max" | "--mem-max" | "--disk-max" => {
                let value = take(&mut i).and_then(|v| v.parse::<f64>().ok());
                match value {
                    Some(value) if (0.0..=100.0).contains(&value) => match arg.as_str() {
                        "--cpu-max" => cpu_max = Some(value),
                        "--mem-max" => mem_max = Some(value),
                        _ => disk_max = Some(value),
                    },
                    _ => {
                        let _ = writeln!(err, "zlom: sysmon {arg}: zakres 0..100");
                        return 2;
                    }
                }
            }
            other => {
                let _ = writeln!(err, "zlom: sysmon: nieznana opcja {other}");
                return 2;
            }
        }
        i += 1;
    }
    if !std::path::Path::new("/proc/stat").exists() {
        // Windows/macOS: brak /proc = jasny błąd, nie mylące zera.
        let _ = writeln!(
            err,
            "zlom: sysmon: niedostępny na tej platformie (wymaga /proc; Windows: użyj Menedżera zadań albo WSL)"
        );
        return 126;
    }
    if top && count == 1 {
        count = usize::MAX;
    }
    let mut status = 0;
    let mut done = 0usize;
    loop {
        let snap = sys_snapshot(200);
        if top && !json {
            let _ = writeln!(out, "\x1b[2J\x1b[HZLOM Sysmon (Ctrl-C kończy)");
        }
        if json {
            let _ = writeln!(out, "{}", snapshot_json(&snap));
        } else {
            let _ = write!(out, "{}", format_snapshot(&snap));
        }
        for (label, value, limit) in [
            ("cpu", snap.cpu_pct, cpu_max),
            ("mem", snap.mem_used_pct(), mem_max),
            ("disk", snap.disk_used_pct, disk_max),
        ] {
            if let Some(limit) = limit {
                if value > limit {
                    let _ = writeln!(out, "ALERT {label}: {value:.1}% > próg {limit:.1}%");
                    status = 2;
                }
            }
        }
        let _ = out.flush();
        done += 1;
        if done >= count {
            break;
        }
        std::thread::sleep(Duration::from_millis(interval_ms));
    }
    status
}

// ----------------------------------------------------------------- testy

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_parse_and_percent() {
        let stat = "cpu  100 0 100 800 0 0 0 0 0 0\ncpu0 50 0 50 400 0 0 0 0 0 0\ncpu1 50 0 50 400 0 0 0 0 0 0\n";
        let (total, idle, cores) = parse_cpu_times(stat).unwrap();
        assert_eq!((total, idle, cores), (1000, 800, 2));
        assert!((cpu_percent((1000, 800), (2000, 1300)) - 50.0).abs() < 0.01);
        assert_eq!(cpu_percent((1000, 800), (1000, 800)), 0.0);
    }

    #[test]
    fn meminfo_and_net_parse() {
        let mem = parse_meminfo("MemTotal: 1000 kB\nMemAvailable: 250 kB\n");
        assert_eq!(mem["MemTotal"], 1000);
        let net = "Inter-| Receive | Transmit\n face |bytes packets|bytes packets\n  eth0: 1000 1 0 0 0 0 0 0 2000 1 0 0 0 0 0 0\n    lo: 500 1 0 0 0 0 0 0 500 1 0 0 0 0 0 0\n";
        assert_eq!(parse_net_dev(net), (1000, 2000));
    }

    #[test]
    fn proc_stat_parse() {
        let line =
            "123 (zlom (test)) S 1 123 123 0 -1 0 0 0 0 0 30 10 0 0 20 0 1 0 100 1000000 250";
        let (pid, name, ticks, rss) = parse_proc_stat(line).unwrap();
        assert_eq!(pid, 123);
        assert_eq!(name, "zlom (test)");
        assert_eq!(ticks, 40);
        assert_eq!(rss, 1000);
    }

    #[test]
    fn session_roundtrip_and_sensitive() {
        let mut session = SavedSession {
            name: "projekt".into(),
            cwd: "/tmp/x".into(),
            ..Default::default()
        };
        session.vars.insert("FOO".into(), "bar \"q\"".into());
        session.aliases.insert("ll".into(), "ls -l".into());
        session.history.push("echo cześć".into());
        let parsed = parse_session(&serialize_session(&session));
        assert_eq!(parsed, session);
        assert!(sensitive_key("SWAPSRV_TOKEN"));
        assert!(sensitive_key("MY_SECRET"));
        assert!(!sensitive_key("PATH"));
    }

    #[test]
    fn snapshot_diff_detects_change() {
        let dir = std::env::temp_dir().join(format!("zlom-watch-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("a.txt");
        std::fs::write(&file, "jeden").unwrap();
        let before = snapshot(std::slice::from_ref(&dir), true);
        std::fs::write(&file, "jeden dwa trzy").unwrap();
        let after = snapshot(std::slice::from_ref(&dir), true);
        let changed = diff_snapshots(&before, &after);
        assert!(changed.contains(&file));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn doctor_json_and_checks() {
        let checks = doctor_checks(None, false);
        assert!(checks.iter().any(|c| c.name == "platforma"));
        assert!(checks
            .iter()
            .any(|c| c.name == "program zlom" && c.status == Status::Ok));
        let mut out: Vec<u8> = Vec::new();
        let mut err: Vec<u8> = Vec::new();
        let _ = cmd_doctor(None, &["--json".into()], &mut out, &mut err);
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with("{\"checks\":["));
    }

    #[test]
    fn redact_proxy_hides_credentials() {
        assert_eq!(
            redact_proxy_url("socks5h://user:haslo@127.0.0.1:9050"),
            "socks5h://***@127.0.0.1:9050"
        );
        assert_eq!(
            redact_proxy_url("http://127.0.0.1:3128"),
            "http://127.0.0.1:3128"
        );
        assert_eq!(redact_proxy_url("(brak)"), "(brak)");
    }

    #[cfg(unix)]
    fn doctor_temp_home(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("zlom-doctor-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(unix)]
    #[test]
    fn doctor_fix_creates_configs_dirs_history_0600() {
        use std::os::unix::fs::PermissionsExt;
        let home = doctor_temp_home("create");
        std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o777)).unwrap();
        // Bez --fix nic nie powstaje.
        let checks = doctor_checks_at(&home, None, false);
        assert!(checks
            .iter()
            .any(|c| c.name == "config zlom" && c.status == Status::Warn));
        assert!(!home.join(".zlom").exists());
        // Z --fix: katalogi, configi i historia, bezpieczne tryby.
        let checks = doctor_checks_at(&home, None, true);
        for name in [
            "config zlom",
            "zlomrc",
            "config rdza",
            "config swapsrv",
            "historia",
        ] {
            assert!(
                checks
                    .iter()
                    .any(|c| c.name == name && c.status == Status::Ok),
                "brak OK dla {name}: {checks:?}"
            );
        }
        for rel in [
            ".zlom/config.rdza",
            ".zlomrc",
            ".rdza/config.rdza",
            ".swapsrv/config.rdza",
            ".zlom_history",
        ] {
            assert_eq!(mode_of(&home.join(rel)), Some(0o600), "{rel}");
        }
        for rel in [".zlom", ".zlom/plugins", ".zlom/mux", ".zlom/sessions"] {
            assert_eq!(mode_of(&home.join(rel)), Some(0o700), "{rel}");
        }
        // HOME: zapis grupy/innych zdjęty, odczyt/wykonanie zostają.
        assert_eq!(mode_of(&home), Some(0o755));
        // Utworzony config zlom parsuje się bez ostrzeżeń o kluczach.
        let cfg = crate::config::load(home.to_str().unwrap());
        assert!(cfg.exists);
        // Drugi --fix niczego nie nadpisuje.
        std::fs::write(home.join(".zlomrc"), "# moje\n").unwrap();
        std::fs::set_permissions(home.join(".zlomrc"), std::fs::Permissions::from_mode(0o644))
            .unwrap();
        let _ = doctor_checks_at(&home, None, true);
        assert_eq!(
            std::fs::read_to_string(home.join(".zlomrc")).unwrap(),
            "# moje\n"
        );
        assert_eq!(mode_of(&home.join(".zlomrc")), Some(0o600));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn doctor_fix_removes_stale_mux_socket_and_token_only() {
        use std::os::unix::fs::PermissionsExt;
        let home = doctor_temp_home("mux");
        let mux = home.join(".zlom/mux");
        std::fs::create_dir_all(&mux).unwrap();
        // Martwy socket: listener zamknięty, plik zostaje.
        let dead = mux.join("dead.sock");
        {
            let _listener = std::os::unix::net::UnixListener::bind(&dead).unwrap();
        }
        std::fs::write(mux.join("dead.token"), "sekret guest\n").unwrap();
        std::fs::set_permissions(
            mux.join("dead.token"),
            std::fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        // Zwykły plik .sock i symlink: doctor ich nie usuwa.
        std::fs::write(mux.join("plain.sock"), "nie socket").unwrap();
        std::os::unix::fs::symlink("/etc/passwd", mux.join("link.sock")).unwrap();
        // Bez --fix martwy socket zostaje.
        let checks = doctor_checks_at(&home, None, false);
        assert!(checks
            .iter()
            .any(|c| c.name == "sockety mux" && c.status == Status::Warn));
        assert!(dead.exists());
        let checks = doctor_checks_at(&home, None, true);
        assert!(checks
            .iter()
            .any(|c| c.name == "sockety mux" && c.status == Status::Warn));
        assert!(!dead.exists(), "martwy socket usunięty");
        assert!(
            !mux.join("dead.token").exists(),
            "token martwej sesji usunięty"
        );
        assert!(mux.join("plain.sock").exists(), "zwykły plik nietknięty");
        assert!(mux.join("link.sock").exists(), "symlink nietknięty");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn doctor_fix_never_follows_symlinks() {
        let home = doctor_temp_home("symlink");
        let outside = doctor_temp_home("symlink-outside");
        std::os::unix::fs::symlink(&outside, home.join(".zlom")).unwrap();
        std::os::unix::fs::symlink(outside.join("rc"), home.join(".zlomrc")).unwrap();
        let checks = doctor_checks_at(&home, None, true);
        assert!(checks
            .iter()
            .any(|c| c.name == "katalog .zlom" && c.status == Status::Warn));
        assert!(checks
            .iter()
            .any(|c| c.name == "zlomrc" && c.status == Status::Warn));
        // Nic nie powstało po drugiej stronie symlinków.
        assert!(!outside.join("config.rdza").exists());
        assert!(!outside.join("rc").exists());
        assert!(!outside.join("plugins").exists());
        let _ = std::fs::remove_dir_all(&home);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[test]
    fn sysmon_snapshot_and_json() {
        let snap = sys_snapshot(10);
        assert!(snap.mem_total_kb > 0);
        let json = snapshot_json(&snap);
        assert!(json.contains("\"cpu_pct\""));
        assert!(format_snapshot(&snap).contains("CPU"));
    }

    #[test]
    fn session_env_restore_filter() {
        assert!(session_env_allowed("FOO", "bar"));
        assert!(session_env_allowed("PATH", "/usr/bin:/bin"));
        assert!(!session_env_allowed("PATH", ".:/usr/bin"));
        assert!(!session_env_allowed("LD_PRELOAD", "/tmp/evil.so"));
        assert!(!session_env_allowed("HOME", "/tmp"));
        assert!(!session_env_allowed("EDITOR", "/tmp/evil"));
        assert!(!session_env_allowed("ZLOM_SWAPSRV_BIN", "/tmp/evil"));
        assert!(!session_env_allowed("SWAPSRV_TOKEN", "sekret"));
    }

    #[test]
    fn proc_stat_malformed_no_panic() {
        assert!(parse_proc_stat("1 (x)").is_none());
        assert!(parse_proc_stat("1 x").is_none());
        assert!(parse_proc_stat("").is_none());
    }
}

//! Wspólne, ograniczone operacje IO używane przez podsystemy powłoki.
//!
//! Celem jest zamknąć powtarzające się klasy błędów: odczyt bez limitu,
//! zapis prywatnego pliku przez przewidywalny symlink, wykonywanie gołej
//! nazwy programu przez względny wpis PATH oraz przechwytywanie wyjścia
//! procesu pomocniczego bez limitu i timeoutu.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

pub const MAX_SCRIPT_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_CAPTURE_BYTES: usize = 16 * 1024 * 1024;

fn too_large(max: u64) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("plik przekracza limit {max} bajtów"),
    )
}

/// Czyta co najwyżej `max` bajtów. Nadmiar jest błędem, nie cichym
/// obcięciem: wywołujący nie wykona/wczyta połowy dokumentu.
pub fn read_capped(path: &Path, max: u64) -> io::Result<Vec<u8>> {
    let file = std::fs::File::open(path)?;
    read_capped_from(file, max)
}

pub fn read_capped_from<R: Read>(reader: R, max: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(max.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(too_large(max));
    }
    Ok(bytes)
}

pub fn read_capped_string(path: &Path, max: u64) -> io::Result<String> {
    let bytes = read_capped(path, max)?;
    String::from_utf8(bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Losowe bajty z systemu. Na Unixie brak `/dev/urandom` jest błędem
/// (fail closed), a nie powodem do przewidywalnego tokenu z czasu.
pub fn random_bytes<const N: usize>() -> io::Result<[u8; N]> {
    let mut bytes = [0u8; N];
    #[cfg(unix)]
    {
        std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    }
    #[cfg(not(unix))]
    {
        // Windows nie ma tu dostępnego CSPRNG bez dodatkowych zależności.
        // Ta ścieżka służy wyłącznie nazwom plików tymczasowych; tokeny
        // mux są funkcją unixową. Mieszamy czas, pid i adres stosu.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let mut state = (nanos as u64)
            ^ ((std::process::id() as u64) << 32)
            ^ (&bytes as *const _ as usize as u64);
        for byte in &mut bytes {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            *byte = state as u8;
        }
    }
    Ok(bytes)
}

pub fn random_hex(bytes: usize) -> io::Result<String> {
    let mut out = String::with_capacity(bytes * 2);
    let mut remaining = bytes;
    while remaining > 0 {
        let chunk = random_bytes::<16>()?;
        for byte in chunk.iter().take(remaining.min(16)) {
            out.push_str(&format!("{byte:02x}"));
        }
        remaining = remaining.saturating_sub(16);
    }
    Ok(out)
}

/// Usuwa znaki sterujące z danych pokazywanych na terminalu. Zachowuje
/// tabulator i nową linię; ESC/CR/BS itd. zamienia na znak zastępczy.
pub fn sanitize_display(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c == '\n' || c == '\t' || !c.is_control() {
                c
            } else {
                '\u{fffd}'
            }
        })
        .collect()
}

pub fn sanitize_one_line(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// Tworzy katalog prywatny, jeśli go nie ma. Zwraca true tylko gdy to
/// wywołanie go utworzyło. Istniejący symlink jest odrzucany; istniejącego
/// katalogu nie chmodujemy (mógł należeć do użytkownika/systemu).
pub fn ensure_private_dir(path: &Path) -> io::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{} nie jest katalogiem", path.display()),
                ));
            }
            return Ok(false);
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            // Wyścig: zaakceptuj tylko prawdziwy katalog, nie symlink.
            let meta = std::fs::symlink_metadata(path)?;
            if meta.file_type().is_symlink() || !meta.is_dir() {
                Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{} nie jest katalogiem", path.display()),
                ))
            } else {
                Ok(false)
            }
        }
        Err(e) => Err(e),
    }
}

/// Atomowy zapis prywatnego pliku: losowy plik tymczasowy w tym samym
/// katalogu, `create_new` i docelowy tryb od początku, potem rename.
/// Nie podąża za symlinkiem w miejscu docelowym (rename go zastępuje)
/// i nie zostawia okna z trybem wynikającym z umask.
pub fn write_private_atomic(path: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    let parent_path = parent.unwrap_or_else(|| Path::new("."));
    if let Ok(meta) = std::fs::symlink_metadata(parent_path) {
        if meta.file_type().is_symlink() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("katalog {} jest symlinkiem", parent_path.display()),
            ));
        }
    }
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "plik".to_string());
    for _ in 0..32 {
        let suffix = random_hex(8)?;
        let tmp = parent_path.join(format!(".{file_name}.zlom-tmp-{suffix}"));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(mode);
        }
        #[cfg(not(unix))]
        let _ = mode;
        let mut file = match options.open(&tmp) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        let result = (|| -> io::Result<()> {
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&tmp, path)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        return result;
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "nie udało się utworzyć pliku tymczasowego",
    ))
}

/// Czy ścieżka jest wykonywalnym plikiem (podąża za symlinkiem, jak exec).
pub fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
            && path
                .file_name()
                .map(|name| {
                    crate::os::has_executable_extension(
                        &name.to_string_lossy(),
                        std::env::var("PATHEXT").ok().as_deref(),
                    )
                })
                .unwrap_or(false)
    }
}

/// Rozwiązuje nazwę programu bez oddawania wyszukiwania systemowi:
/// puste/względne wpisy PATH są pomijane, więc `.` ani `bin` nigdy nie
/// wybiorą pliku z bieżącego katalogu. Nazwa ze slash jest jawna ścieżką.
pub fn resolve_program(name: &str, path_var: &str) -> Option<PathBuf> {
    if name.is_empty() || name.contains('\0') {
        return None;
    }
    if name.contains('/') || (crate::os::is_windows() && name.contains('\\')) {
        let path = PathBuf::from(name);
        return is_executable(&path).then_some(path);
    }
    for dir in crate::os::split_path_list(path_var) {
        if !crate::os::path_entry_is_absolute(dir) {
            continue;
        }
        for candidate_name in crate::os::exe_candidates(name) {
            let candidate = Path::new(dir).join(candidate_name);
            if is_executable(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn resolve_program_env(name: &str) -> Option<PathBuf> {
    let path = std::env::var("PATH").unwrap_or_default();
    resolve_program(name, &path)
}

/// Właściciel to my albo root i brak zapisu dla grupy/innych.
pub fn trusted_executable(path: &Path) -> bool {
    if !is_executable(path) {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(path)
            .map(|m| (m.uid() == crate::sys::getuid() || m.uid() == 0) && m.mode() & 0o022 == 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

#[derive(Debug)]
pub struct CapturedOutput {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    #[allow(dead_code)] // informacja dla wołających o ucięciu wyjścia
    pub stdout_truncated: bool,
    #[allow(dead_code)]
    pub stderr_truncated: bool,
    pub timed_out: bool,
}

fn spawn_reader<R: Read + Send + 'static>(
    mut reader: R,
    cap: usize,
) -> std::sync::mpsc::Receiver<(Vec<u8>, bool)> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut truncated = false;
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let room = cap.saturating_sub(kept.len());
                    if room > 0 {
                        kept.extend_from_slice(&buf[..n.min(room)]);
                    }
                    if n > room {
                        truncated = true;
                    }
                    // Dalej drenujemy, żeby dziecko nie zablokowało się
                    // na pełnym potoku tylko dlatego, że osiągnęliśmy cap.
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        let _ = tx.send((kept, truncated));
    });
    rx
}

/// Uruchamia proces pomocniczy z limitem czasu i osobnym limitem dla
/// stdout/stderr. Na Unixie dziecko dostaje własną grupę procesów, więc
/// timeout zabija też jego dzieci trzymające potoki.
pub fn run_captured(
    command: &mut Command,
    timeout: Duration,
    cap_each: usize,
) -> io::Result<CapturedOutput> {
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    unsafe {
        use std::os::unix::process::CommandExt;
        command.pre_exec(|| {
            crate::sys::setpgid(0, 0);
            Ok(())
        });
    }
    let mut child = command.spawn()?;
    let stdout_rx = child.stdout.take().map(|r| spawn_reader(r, cap_each));
    let stderr_rx = child.stderr.take().map(|r| spawn_reader(r, cap_each));
    let deadline = Instant::now() + timeout;
    let mut timed_out = false;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            timed_out = true;
            #[cfg(unix)]
            {
                let pid = child.id() as i32;
                if crate::sys::kill(-pid, crate::sys::SIGKILL).is_err() {
                    let _ = crate::sys::kill(pid, crate::sys::SIGKILL);
                }
            }
            #[cfg(not(unix))]
            {
                let _ = child.kill();
            }
            break child.wait()?;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let collect = |rx: Option<std::sync::mpsc::Receiver<(Vec<u8>, bool)>>| {
        rx.and_then(|rx| rx.recv_timeout(Duration::from_secs(2)).ok())
            .unwrap_or_default()
    };
    let (stdout, stdout_truncated) = collect(stdout_rx);
    let (stderr, stderr_truncated) = collect(stderr_rx);
    Ok(CapturedOutput {
        status,
        stdout,
        stderr,
        stdout_truncated,
        stderr_truncated,
        timed_out,
    })
}

/// Nazwa pliku bezpieczna jako pojedynczy komponent ścieżki.
pub fn valid_component_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name != "."
        && name != ".."
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && !name.contains("..")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capped_read_rejects_overflow_instead_of_truncating() {
        assert_eq!(read_capped_from(&b"abc"[..], 3).unwrap(), b"abc");
        assert!(read_capped_from(&b"abcd"[..], 3).is_err());
    }

    #[test]
    fn relative_path_entries_never_resolve() {
        let dir = std::env::temp_dir().join(format!("zlom-secure-io-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let tool = dir.join("narzedzie-testowe");
        std::fs::write(&tool, "#!/bin/sh\necho zly\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert_eq!(resolve_program("narzedzie-testowe", ".:bin:"), None);
        let absolute = dir.to_string_lossy().to_string();
        assert_eq!(
            resolve_program("narzedzie-testowe", &format!(".:{absolute}")),
            Some(tool)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn display_sanitizer_removes_terminal_escapes() {
        assert_eq!(
            sanitize_display("a\x1b[31mb\rc\nd"),
            "a\u{fffd}[31mb\u{fffd}c\nd"
        );
        assert_eq!(sanitize_one_line("a\nb\x1b"), "a b ");
    }

    #[cfg(unix)]
    #[test]
    fn private_atomic_write_does_not_follow_symlink() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let dir = std::env::temp_dir().join(format!("zlom-secure-io-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let victim = dir.join("victim");
        std::fs::write(&victim, "oryginal").unwrap();
        let target = dir.join("target");
        symlink(&victim, &target).unwrap();
        write_private_atomic(&target, b"nowe", 0o600).unwrap();
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "oryginal");
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "nowe");
        assert!(!std::fs::symlink_metadata(&target)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(
            std::fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

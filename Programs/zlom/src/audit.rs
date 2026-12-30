//! Dziennik audytu komend (`ZLOM_AUDIT`).
//!
//! - `ZLOM_AUDIT=1` -> `~/.zlom_audit.log`,
//! - `ZLOM_AUDIT=/ścieżka` (albo `~/ścieżka`) -> ta ścieżka,
//! - brak / pusty / `0` -> wyłączony.
//!
//! Dopisujemy jedną linię na wykonaną komendę: znacznik czasu lokalnego
//! i treść komendy (nowe linie w komendzie kodujemy jako `\n`, żeby
//! wpis zawsze był jedną linią). Zakres: REPL (po ekspansji historii),
//! `zlom -c ...` i `zlom skrypt` (nazwa skryptu + argumenty). Wnętrza
//! skryptów i komend z `source`/`eval` nie rozbijamy na osobne wpisy —
//! to dziennik tego, co użytkownik kazał wykonać, nie tracer.
//!
//! Plik tworzymy z uprawnieniami 0600 i zawężamy istniejący do 0600
//! (jak historia: komendy bywają wrażliwe). Błędy zapisu ignorujemy —
//! audyt nie może wywracać powłoki. Uwaga: dziennik jest tylko tak
//! wiarygodny, jak konto użytkownika; kto może pisać do pliku, może
//! go też edytować (to nie jest dziennik odporny na manipulacje).
//! Symlink jako plik dziennika odrzucamy (O_NOFOLLOW, jak historia),
//! znaki sterujące w komendzie kodujemy (ESC nie wstrzyknie sekwencji
//! terminala przy `cat` dziennika), a po 16 MiB przestajemy dopisywać
//! (rotacja należy do użytkownika/logrotate).

use std::io::Write;
use std::path::{Path, PathBuf};

/// Rozwiązuje wartość ZLOM_AUDIT na ścieżkę pliku (None = wyłączony).
pub fn audit_path(value: Option<&str>, home: Option<&str>) -> Option<PathBuf> {
    let value = value?.trim();
    match value {
        "" | "0" => None,
        "1" => home.map(|home| Path::new(home).join(".zlom_audit.log")),
        path => {
            if let Some(rest) = path.strip_prefix("~/") {
                home.map(|home| Path::new(home).join(rest))
            } else {
                Some(PathBuf::from(path))
            }
        }
    }
}

/// Znacznik czasu `RRRR-MM-DD GG:MM:SS` (czas lokalny).
pub fn timestamp_now() -> String {
    let (year, month, day, hour, minute, second) = crate::sys::now_local();
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}")
}

pub const MAX_AUDIT_BYTES: u64 = 16 * 1024 * 1024;

/// Jedna linia dziennika: `znacznik komenda` (komenda jednolinijkowa,
/// znaki sterujące zakodowane jako \xNN, ukośnik podwojony).
pub fn format_entry(timestamp: &str, command: &str) -> String {
    let mut escaped = String::new();
    for c in command.chars() {
        match c {
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\\' => escaped.push_str("\\\\"),
            c if c.is_control() => escaped.push_str(&format!("\\x{:02x}", c as u32)),
            other => escaped.push(other),
        }
    }
    format!("{timestamp} {escaped}")
}

/// Dopisuje wpis do pliku (0600). Cicho ignoruje błędy.
pub fn log_command(path: &Path, command: &str) {
    if command.trim().is_empty() {
        return;
    }
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
        options.custom_flags(0o400000); // O_NOFOLLOW
    }
    if let Ok(mut file) = options.open(path) {
        match file.metadata() {
            Ok(meta) if meta.is_file() && meta.len() < MAX_AUDIT_BYTES => {}
            _ => return,
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
        }
        let _ = writeln!(file, "{}", format_entry(&timestamp_now(), command));
    }
}

/// Punkt wejścia dla main.rs: loguje, gdy ZLOM_AUDIT włączony.
/// `value`/`home` bierzemy ze zmiennych powłoki (środowisko + .zlomrc).
pub fn maybe_log(value: Option<&str>, home: Option<&str>, command: &str) {
    if let Some(path) = audit_path(value, home) {
        log_command(&path, command);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_resolution() {
        assert_eq!(audit_path(None, Some("/home/a")), None);
        assert_eq!(audit_path(Some(""), Some("/home/a")), None);
        assert_eq!(audit_path(Some("0"), Some("/home/a")), None);
        assert_eq!(
            audit_path(Some("1"), Some("/home/a")),
            Some(PathBuf::from("/home/a/.zlom_audit.log"))
        );
        assert_eq!(audit_path(Some("1"), None), None);
        assert_eq!(
            audit_path(Some("/var/log/zlom.log"), Some("/home/a")),
            Some(PathBuf::from("/var/log/zlom.log"))
        );
        assert_eq!(
            audit_path(Some("~/audyt.log"), Some("/home/a")),
            Some(PathBuf::from("/home/a/audyt.log"))
        );
    }

    #[test]
    fn entry_format_escapes_newlines() {
        assert_eq!(
            format_entry("2026-12-30 11:31:22", "echo a\necho b"),
            "2026-12-30 11:31:22 echo a\\necho b"
        );
        let stamp = timestamp_now();
        assert_eq!(stamp.len(), 19, "{stamp}");
        assert_eq!(&stamp[4..5], "-");
        assert_eq!(&stamp[13..14], ":");
        assert_eq!(
            format_entry("2026-12-30 11:31:22", "echo \x1b[31mred\\x"),
            "2026-12-30 11:31:22 echo \\x1b[31mred\\\\x"
        );
    }

    #[test]
    fn log_appends_with_0600() {
        let dir = std::env::temp_dir().join(format!("zlom-audit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("audit.log");
        log_command(&path, "echo pierwsza");
        log_command(&path, "echo druga\nlinia");
        log_command(&path, "   "); // pusta: pomijana
        let content = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = content.lines().collect();
        assert_eq!(lines.len(), 2, "{content:?}");
        assert!(lines[0].ends_with("echo pierwsza"), "{lines:?}");
        assert!(lines[1].ends_with("echo druga\\nlinia"), "{lines:?}");
        // Znacznik na początku każdej linii.
        assert_eq!(lines[0].len() > 20, true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "mode={mode:o}");
        }
        // maybe_log z wyłączoną wartością nic nie tworzy.
        let other = dir.join("nie-ma.log");
        maybe_log(Some("0"), Some(dir.to_str().unwrap()), "echo x");
        assert!(!other.exists());
        maybe_log(
            Some(other.to_str().unwrap()),
            None,
            "echo przez maybe_log",
        );
        assert!(std::fs::read_to_string(&other)
            .unwrap()
            .contains("echo przez maybe_log"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

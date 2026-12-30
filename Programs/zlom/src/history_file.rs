//! Trwała historia REPL: `~/.zlom_history`.
//!
//! - wczytywana przy starcie REPL, dopisywana po każdej komendzie
//!   (append-per-command: awaria powłoki nie gubi historii sesji),
//! - plik zawsze z uprawnieniami 0600 (historia bywa wrażliwa),
//! - limit linii: `ZLOM_HISTSIZE` (domyślnie 1000); po przekroczeniu
//!   plik jest przepisywany do ostatnich N wpisów przez plik
//!   tymczasowy O_EXCL 0600 + rename,
//! - wpisy wielolinijkowe kodujemy jako jedną linię (`\n` -> `\\n`).

use std::io::Write;
use std::path::{Path, PathBuf};

pub const DEFAULT_HISTSIZE: usize = 1000;

pub fn history_path(home: &str) -> PathBuf {
    Path::new(home).join(".zlom_history")
}

pub fn histsize(value: Option<&str>) -> usize {
    value
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(DEFAULT_HISTSIZE)
}

/// Koduje wpis do jednej linii pliku.
pub fn encode_entry(entry: &str) -> String {
    let mut out = String::new();
    for c in entry.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out
}

pub fn decode_entry(line: &str) -> String {
    let mut out = String::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Wczytuje historię (ostatnie `cap` wpisów). Brak pliku = pusta.
pub fn load(path: &Path, cap: usize) -> Vec<String> {
    let content = match std::fs::read_to_string(path) {
        Ok(content) => content,
        Err(_) => return Vec::new(),
    };
    let mut entries: Vec<String> = content
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(decode_entry)
        .collect();
    if entries.len() > cap {
        entries.drain(..entries.len() - cap);
    }
    entries
}

fn open_append_0600(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path)?;
    // Istniejący plik mógł mieć szersze uprawnienia — zawęź do 0600.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(file)
}

/// Dopisuje wpis; gdy plik przekracza limit, przepisuje go do
/// ostatnich `cap` wpisów. Błędy zapisu ignorujemy (historia nie
/// może wywracać powłoki).
pub fn append(path: &Path, entry: &str, cap: usize) {
    if entry.trim().is_empty() {
        return;
    }
    if let Ok(mut file) = open_append_0600(path) {
        let _ = writeln!(file, "{}", encode_entry(entry));
    }
    // Egzekwuj limit: wczytaj i ewentualnie przepisz.
    let entries = load(path, usize::MAX);
    if entries.len() > cap {
        rewrite(path, &entries[entries.len() - cap..]);
    }
}

fn rewrite(path: &Path, entries: &[String]) {
    // Plik tymczasowy obok docelowego: O_EXCL (create_new) + 0600,
    // nieprzewidywalna nazwa (pid + czas), potem rename.
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    for attempt in 0..16 {
        let tmp = dir.join(format!(
            ".zlom_history.tmp-{}-{}-{}",
            std::process::id(),
            stamp,
            attempt
        ));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        if let Ok(mut file) = options.open(&tmp) {
            for entry in entries {
                let _ = writeln!(file, "{}", encode_entry(entry));
            }
            let _ = file.flush();
            drop(file);
            if std::fs::rename(&tmp, path).is_ok() {
                return;
            }
            let _ = std::fs::remove_file(&tmp);
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_decode_roundtrip() {
        for entry in [
            "echo hi",
            "for i in 1 2; do\necho $i\ndone",
            "echo 'a\\nb'",
            "ścieżka\\z\\backslash",
        ] {
            assert_eq!(decode_entry(&encode_entry(entry)), entry);
        }
        assert_eq!(histsize(None), 1000);
        assert_eq!(histsize(Some("50")), 50);
        assert_eq!(histsize(Some("0")), 1000);
        assert_eq!(histsize(Some("abc")), 1000);
    }

    #[test]
    fn append_load_cap_and_permissions() {
        let dir = std::env::temp_dir().join(format!("zlom-hist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(".zlom_history");
        for i in 0..5 {
            append(&path, &format!("cmd{i}"), 3);
        }
        assert_eq!(load(&path, 100), vec!["cmd2", "cmd3", "cmd4"]);
        append(&path, "multi\nline", 10);
        let entries = load(&path, 100);
        assert_eq!(entries.last().map(|s| s.as_str()), Some("multi\nline"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "mode={mode:o}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

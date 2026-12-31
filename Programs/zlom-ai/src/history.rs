//! Historia lokalna: jeden plik, prawa 0600, katalog 0700, ostatnie
//! 1000 wpisów. Nic nie wychodzi z urządzenia; `--no-history`
//! wyłącza zapis, `history clear` kasuje plik. Symlink jako plik
//! historii jest odrzucany (nie piszemy przez podstawiony link).

use std::io::{Read, Write};
use std::path::Path;

pub const MAX_ENTRIES: usize = 1000;
const MAX_FILE: u64 = 4 * 1024 * 1024;
const MAX_TEXT: usize = 8192;

#[derive(Debug, Clone, PartialEq)]
pub struct HistoryEntry {
    pub ts: u64,
    pub kind: String,
    pub text: String,
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().take(MAX_TEXT) {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn ensure_private_dir(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            let mut builder = std::fs::DirBuilder::new();
            builder.recursive(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder
                .create(parent)
                .map_err(|e| format!("historia {}: {e}", parent.display()))?;
        }
    }
    Ok(())
}

fn refuse_symlink(path: &Path) -> Result<(), String> {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err(format!(
                "historia {}: to symlink — odmawiam (prywatność)",
                path.display()
            ));
        }
    }
    Ok(())
}

fn set_private(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = path;
}

fn read_lines(path: &Path) -> Result<Vec<String>, String> {
    refuse_symlink(path)?;
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("historia {}: {e}", path.display())),
    };
    if !meta.is_file() {
        return Err(format!(
            "historia {}: nie jest zwykłym plikiem",
            path.display()
        ));
    }
    if meta.len() > MAX_FILE {
        return Err(format!(
            "historia {}: za duży plik (limit 4 MiB)",
            path.display()
        ));
    }
    let mut text = String::new();
    std::fs::File::open(path)
        .map_err(|e| format!("historia {}: {e}", path.display()))?
        .take(MAX_FILE + 1)
        .read_to_string(&mut text)
        .map_err(|e| format!("historia {}: {e}", path.display()))?;
    Ok(text.lines().map(|l| l.to_string()).collect())
}

fn write_all(path: &Path, lines: &[String]) -> Result<(), String> {
    ensure_private_dir(path)?;
    refuse_symlink(path)?;
    let tmp = path.with_extension("rdza.tmp");
    {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts
            .open(&tmp)
            .map_err(|e| format!("historia {}: {e}", tmp.display()))?;
        for line in lines {
            writeln!(file, "{line}").map_err(|e| format!("historia: {e}"))?;
        }
        file.sync_all().map_err(|e| format!("historia: {e}"))?;
    }
    set_private(&tmp);
    std::fs::rename(&tmp, path).map_err(|e| format!("historia {}: {e}", path.display()))?;
    set_private(path);
    Ok(())
}

/// Dopisuje wpis (ts, rodzaj, tekst) i przycina do ostatnich 1000.
pub fn append(path: &Path, kind: &str, text: &str) -> Result<(), String> {
    let mut lines = read_lines(path)?;
    lines.push(format!(
        "{}\t{}\t{}",
        now_secs(),
        escape(kind),
        escape(text)
    ));
    if lines.len() > MAX_ENTRIES {
        lines = lines.split_off(lines.len() - MAX_ENTRIES);
    }
    write_all(path, &lines)
}

pub fn load(path: &Path, limit: usize) -> Result<Vec<HistoryEntry>, String> {
    let lines = read_lines(path)?;
    let start = lines.len().saturating_sub(limit);
    Ok(lines[start..]
        .iter()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            let ts: u64 = parts.next()?.parse().ok()?;
            let kind = unescape(parts.next()?);
            let text = unescape(parts.next().unwrap_or(""));
            Some(HistoryEntry { ts, kind, text })
        })
        .collect())
}

/// Kasuje plik historii; zwraca, czy istniał.
pub fn clear(path: &Path) -> Result<bool, String> {
    refuse_symlink(path)?;
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("historia {}: {e}", path.display())),
    }
}

/// Prawa pliku historii na Unix (None: brak pliku / nie-Unix).
pub fn mode(path: &Path) -> Option<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .ok()
            .map(|m| m.permissions().mode() & 0o777)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_history(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir()
            .join(format!("zlom-ai-history-{tag}-{}", std::process::id()))
            .join("history.rdza")
    }

    #[test]
    fn append_load_clear_and_perms() {
        let path = temp_history("perms");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
        append(&path, "ask", "czym jest RDZA?\n-druga linia").unwrap();
        append(&path, "explain", "ls -la").unwrap();
        let entries = load(&path, 10).unwrap();
        assert_eq!(entries.len(), 2);
        assert!(entries[0].text.contains("druga linia"));
        assert_eq!(entries[1].kind, "explain");
        #[cfg(unix)]
        assert_eq!(mode(&path), Some(0o600));
        assert!(clear(&path).unwrap());
        assert!(!clear(&path).unwrap());
        assert!(load(&path, 10).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn symlink_history_refused() {
        let path = temp_history("link");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink("/etc/hosts", &path).unwrap();
        assert!(append(&path, "ask", "x").is_err());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}

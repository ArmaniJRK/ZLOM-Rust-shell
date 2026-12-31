//! ZLOM-EDIT — edytor tekstu/kodu środowiska ZLOM.
//!
//! Rdzeń Rust (bufor, undo/redo, szukaj/zamień, podświetlanie,
//! bezpieczny zapis atomowy) i rdzeń MOULD obok niego
//! ([`mould_core`]: `zlom-edit mould check|info|emit|run plik.mould`),
//! tak jak w pozostałych programach z `Programs/`.
//! Zero zależności poza własnymi crate'ami `mould` i `translations`.

pub mod highlight;
pub mod mould_core;
pub mod swapsrv_autostart;
pub mod tui;

pub use highlight::{highlight_line, highlight_text, strip_ansi, Language};

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Limit otwieranego pliku. Edytor trzyma treść + historię undo
/// w pamięci, więc ogromne pliki odrzucamy wprost zamiast
/// zawieszać telefon.
pub const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
/// Ile kroków undo trzymamy (migawki całego bufora).
pub const MAX_UNDO: usize = 200;

#[derive(Debug, Clone, Copy, Default)]
pub struct SaveOptions {
    /// Zezwól na zapis przez symlink (domyślnie odrzucany: zapis
    /// atomowy podmieniłby sam symlink albo po cichu pisał w cel).
    pub follow_symlinks: bool,
    /// Zapisz mimo zmiany pliku na dysku od otwarcia.
    pub force: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct Fingerprint {
    len: u64,
    modified: Option<SystemTime>,
}

fn fingerprint(path: &Path) -> Option<Fingerprint> {
    let meta = std::fs::metadata(path).ok()?;
    Some(Fingerprint {
        len: meta.len(),
        modified: meta.modified().ok(),
    })
}

/// Bufor edytora: linie bez znaków nowej linii, styl końca linii
/// wykryty z pliku, historia undo/redo migawek.
#[derive(Debug, Clone)]
pub struct Buffer {
    lines: Vec<String>,
    eol: &'static str,
    trailing_newline: bool,
    pub path: Option<PathBuf>,
    saved_text: String,
    opened: Option<Fingerprint>,
    undo: Vec<Vec<String>>,
    redo: Vec<Vec<String>>,
}

impl Default for Buffer {
    fn default() -> Self {
        Self::new()
    }
}

impl Buffer {
    pub fn new() -> Buffer {
        Buffer {
            lines: vec![String::new()],
            eol: "\n",
            trailing_newline: true,
            path: None,
            saved_text: String::new(),
            opened: None,
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    pub fn from_text(text: &str) -> Buffer {
        let mut buf = Buffer::new();
        buf.set_text(text);
        buf.saved_text = buf.text();
        buf
    }

    fn set_text(&mut self, text: &str) {
        self.eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
        self.trailing_newline = text.ends_with('\n') || text.is_empty();
        let normalized = text.replace("\r\n", "\n");
        let mut lines: Vec<String> = normalized.split('\n').map(|s| s.to_string()).collect();
        if self.trailing_newline && lines.len() > 1 {
            lines.pop(); // pusty ogon po końcowym \n
        }
        if lines.is_empty() {
            lines.push(String::new());
        }
        self.lines = lines;
    }

    /// Otwiera plik: tylko zwykły plik, UTF-8, bez bajtów NUL
    /// (binarki odrzucamy), do [`MAX_FILE_BYTES`]. Symlink jest
    /// otwierany do odczytu, ale zapis przez niego wymaga
    /// `SaveOptions::follow_symlinks`.
    pub fn open(path: &Path) -> Result<Buffer, String> {
        let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
        if !meta.is_file() {
            return Err(format!("{}: nie jest zwykłym plikiem", path.display()));
        }
        if meta.len() > MAX_FILE_BYTES {
            return Err(format!(
                "{}: plik za duży ({} B, limit {} MiB)",
                path.display(),
                meta.len(),
                MAX_FILE_BYTES / 1024 / 1024
            ));
        }
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        if bytes.contains(&0) {
            return Err(format!(
                "{}: wygląda na plik binarny (bajt NUL), nie otwieram",
                path.display()
            ));
        }
        let text = String::from_utf8(bytes)
            .map_err(|_| format!("{}: nie jest poprawnym UTF-8", path.display()))?;
        let mut buf = Buffer::from_text(&text);
        buf.path = Some(path.to_path_buf());
        buf.opened = fingerprint(path);
        Ok(buf)
    }

    /// Otwiera plik albo pusty bufor pod tą nazwą, gdy pliku
    /// jeszcze nie ma (jak `vim nowy.txt`).
    pub fn open_or_new(path: &Path) -> Result<Buffer, String> {
        if path.symlink_metadata().is_ok() {
            Buffer::open(path)
        } else {
            let mut buf = Buffer::new();
            buf.path = Some(path.to_path_buf());
            buf.saved_text = String::new();
            Ok(buf)
        }
    }

    pub fn language(&self) -> Language {
        self.path
            .as_deref()
            .map(Language::from_path)
            .unwrap_or(Language::Text)
    }

    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    pub fn text(&self) -> String {
        let mut out = self.lines.join(self.eol);
        if self.trailing_newline && !(self.lines.len() == 1 && self.lines[0].is_empty()) {
            out.push_str(self.eol);
        }
        out
    }

    pub fn is_dirty(&self) -> bool {
        self.text() != self.saved_text
    }

    fn checkpoint(&mut self) {
        self.undo.push(self.lines.clone());
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        match self.undo.pop() {
            Some(prev) => {
                self.redo.push(std::mem::replace(&mut self.lines, prev));
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self) -> bool {
        match self.redo.pop() {
            Some(next) => {
                self.undo.push(std::mem::replace(&mut self.lines, next));
                true
            }
            None => false,
        }
    }

    // --- operacje na liniach (numery 1-based, jak w CLI) ---

    /// Wstawia linię przed linią `n` (1-based); `n == line_count+1`
    /// dopisuje na końcu.
    pub fn insert_line(&mut self, n: usize, text: &str) -> Result<(), String> {
        if n == 0 || n > self.lines.len() + 1 {
            return Err(format!(
                "linia {n} poza zakresem 1..={}",
                self.lines.len() + 1
            ));
        }
        self.checkpoint();
        // Pusty bufor (jedna pusta linia) + wstawka na końcu nie
        // ma zostawiać pustej linii na górze.
        if self.lines.len() == 1 && self.lines[0].is_empty() && self.saved_text.is_empty() {
            self.lines[0] = text.to_string();
        } else {
            self.lines.insert(n - 1, text.to_string());
        }
        Ok(())
    }

    pub fn append_line(&mut self, text: &str) {
        let n = self.lines.len() + 1;
        let _ = self.insert_line(n, text);
    }

    pub fn replace_line(&mut self, n: usize, text: &str) -> Result<(), String> {
        if n == 0 || n > self.lines.len() {
            return Err(format!("linia {n} poza zakresem 1..={}", self.lines.len()));
        }
        self.checkpoint();
        self.lines[n - 1] = text.to_string();
        Ok(())
    }

    pub fn delete_line(&mut self, n: usize) -> Result<String, String> {
        if n == 0 || n > self.lines.len() {
            return Err(format!("linia {n} poza zakresem 1..={}", self.lines.len()));
        }
        self.checkpoint();
        let removed = self.lines.remove(n - 1);
        if self.lines.is_empty() {
            self.lines.push(String::new());
        }
        Ok(removed)
    }

    // --- operacje znakowe dla TUI (row/col 0-based, col w znakach) ---

    pub fn insert_text_at(&mut self, row: usize, col: usize, text: &str) {
        if row >= self.lines.len() {
            return;
        }
        self.checkpoint();
        let byte = char_to_byte(&self.lines[row], col);
        self.lines[row].insert_str(byte, text);
    }

    /// Enter: dzieli linię w miejscu kursora.
    pub fn split_line(&mut self, row: usize, col: usize) {
        if row >= self.lines.len() {
            return;
        }
        self.checkpoint();
        let byte = char_to_byte(&self.lines[row], col);
        let tail = self.lines[row].split_off(byte);
        self.lines.insert(row + 1, tail);
    }

    /// Backspace: zwraca nową pozycję kursora (row, col).
    pub fn backspace(&mut self, row: usize, col: usize) -> (usize, usize) {
        if row >= self.lines.len() {
            return (row, col);
        }
        if col > 0 {
            self.checkpoint();
            let byte = char_to_byte(&self.lines[row], col - 1);
            self.lines[row].remove(byte);
            (row, col - 1)
        } else if row > 0 {
            self.checkpoint();
            let line = self.lines.remove(row);
            let prev_len = self.lines[row - 1].chars().count();
            self.lines[row - 1].push_str(&line);
            (row - 1, prev_len)
        } else {
            (row, col)
        }
    }

    /// Delete: kasuje znak pod kursorem albo łączy z następną linią.
    pub fn delete_char(&mut self, row: usize, col: usize) {
        if row >= self.lines.len() {
            return;
        }
        let len = self.lines[row].chars().count();
        if col < len {
            self.checkpoint();
            let byte = char_to_byte(&self.lines[row], col);
            self.lines[row].remove(byte);
        } else if row + 1 < self.lines.len() {
            self.checkpoint();
            let next = self.lines.remove(row + 1);
            self.lines[row].push_str(&next);
        }
    }

    // --- szukaj / zamień ---

    /// Wszystkie wystąpienia: (linia 1-based, kolumna 1-based
    /// w znakach, treść linii).
    pub fn find(&self, pattern: &str, ignore_case: bool) -> Vec<(usize, usize, String)> {
        if pattern.is_empty() {
            return Vec::new();
        }
        let needle = if ignore_case {
            pattern.to_lowercase()
        } else {
            pattern.to_string()
        };
        let mut out = Vec::new();
        for (idx, line) in self.lines.iter().enumerate() {
            let hay = if ignore_case {
                line.to_lowercase()
            } else {
                line.clone()
            };
            let mut from = 0usize;
            while let Some(pos) = hay[from..].find(&needle) {
                let byte = from + pos;
                let col = hay[..byte].chars().count() + 1;
                out.push((idx + 1, col, line.clone()));
                from = byte + needle.len().max(1);
                if from > hay.len() {
                    break;
                }
            }
        }
        out
    }

    /// Zamienia wystąpienia (wszystkie albo pierwsze); zwraca
    /// liczbę zamian. Jedno cofnięcie undo cofa całość.
    pub fn replace(&mut self, old: &str, new: &str, all: bool) -> usize {
        if old.is_empty() || old == new {
            return 0;
        }
        let total: usize = self.lines.iter().map(|l| l.matches(old).count()).sum();
        if total == 0 {
            return 0;
        }
        self.checkpoint();
        if all {
            for line in &mut self.lines {
                if line.contains(old) {
                    *line = line.replace(old, new);
                }
            }
            total
        } else {
            for line in &mut self.lines {
                if line.contains(old) {
                    *line = line.replacen(old, new, 1);
                    break;
                }
            }
            1
        }
    }

    // --- zapis ---

    pub fn save(&mut self, opts: SaveOptions) -> Result<PathBuf, String> {
        let path = self
            .path
            .clone()
            .ok_or("bufor bez nazwy pliku (podaj nazwę przy zapisie)")?;
        self.save_as(&path, opts)
    }

    /// Bezpieczny zapis atomowy:
    /// - symlink odrzucany, chyba że `follow_symlinks` (wtedy
    ///   piszemy w kanoniczny cel, symlink zostaje);
    /// - istniejący plik: prawa dostępu zachowane; nowy: 0600;
    /// - treść idzie do pliku tymczasowego w tym samym katalogu
    ///   (O_EXCL, 0600), fsync, rename, fsync katalogu — czytelnik
    ///   widzi starą albo nową treść, nigdy połowę;
    /// - zmiana pliku na dysku od otwarcia = błąd, chyba że `force`.
    ///
    /// Uwaga uczciwości: rename nie zachowuje właściciela, xattr
    /// ani ACL — tylko prawa dostępu (mode).
    pub fn save_as(&mut self, path: &Path, opts: SaveOptions) -> Result<PathBuf, String> {
        let target = resolve_target(path, opts.follow_symlinks)?;
        if !opts.force {
            if let (Some(opened), Some(now)) = (&self.opened, fingerprint(&target)) {
                if self.path.as_deref() == Some(path) && *opened != now {
                    return Err(format!(
                        "{}: plik zmienił się na dysku od otwarcia \
                         (zapisz z --force, żeby nadpisać)",
                        path.display()
                    ));
                }
            }
        }
        let text = self.text();
        atomic_write(&target, text.as_bytes())?;
        self.path = Some(path.to_path_buf());
        self.saved_text = text;
        self.opened = fingerprint(&target);
        Ok(target)
    }
}

fn char_to_byte(s: &str, col: usize) -> usize {
    s.char_indices()
        .nth(col)
        .map(|(b, _)| b)
        .unwrap_or(s.len())
}

fn resolve_target(path: &Path, follow_symlinks: bool) -> Result<PathBuf, String> {
    match path.symlink_metadata() {
        Ok(meta) if meta.file_type().is_symlink() => {
            if follow_symlinks {
                std::fs::canonicalize(path).map_err(|e| format!("{}: {e}", path.display()))
            } else {
                Err(format!(
                    "{}: to symlink; zapis odrzucony \
                     (użyj --follow-symlinks, żeby pisać w cel)",
                    path.display()
                ))
            }
        }
        Ok(meta) if !meta.is_file() => {
            Err(format!("{}: nie jest zwykłym plikiem", path.display()))
        }
        _ => Ok(path.to_path_buf()),
    }
}

/// Atomowy zapis `bytes` pod `path` (patrz [`Buffer::save_as`]).
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    if !dir.is_dir() {
        return Err(format!("{}: katalog nie istnieje", dir.display()));
    }
    // Prawa istniejącego pliku zachowujemy, nowy dostaje 0600.
    #[cfg(unix)]
    let mode: u32 = {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|m| m.permissions().mode() & 0o7777)
            .unwrap_or(0o600)
    };

    let (tmp_path, mut tmp) = create_temp(&dir)?;
    let result = (|| -> Result<(), String> {
        tmp.write_all(bytes).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            tmp.set_permissions(std::fs::Permissions::from_mode(mode))
                .map_err(|e| e.to_string())?;
        }
        tmp.sync_all().map_err(|e| e.to_string())?;
        drop(tmp);
        std::fs::rename(&tmp_path, path).map_err(|e| format!("{}: {e}", path.display()))?;
        // fsync katalogu, żeby rename przeżył awarię zasilania.
        #[cfg(unix)]
        if let Ok(d) = std::fs::File::open(&dir) {
            let _ = d.sync_all();
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
    }
    result
}

fn create_temp(dir: &Path) -> Result<(PathBuf, std::fs::File), String> {
    use std::io::Read;
    for _ in 0..16 {
        let mut buf = [0u8; 8];
        let suffix =
            match std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut buf)) {
                Ok(()) => buf.iter().map(|b| format!("{b:02x}")).collect::<String>(),
                Err(_) => format!(
                    "{}-{}",
                    std::process::id(),
                    SystemTime::now()
                        .duration_since(SystemTime::UNIX_EPOCH)
                        .map(|d| d.as_nanos())
                        .unwrap_or(0)
                ),
            };
        let tmp = dir.join(format!(".zlom-edit-{suffix}.tmp"));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&tmp) {
            Ok(file) => return Ok((tmp, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("{}: {e}", tmp.display())),
        }
    }
    Err("nie mogę utworzyć unikalnego pliku tymczasowego".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffer_lines_and_text_roundtrip() {
        let buf = Buffer::from_text("ala\nma\nkota\n");
        assert_eq!(buf.line_count(), 3);
        assert_eq!(buf.text(), "ala\nma\nkota\n");
        assert!(!buf.is_dirty());
        let crlf = Buffer::from_text("a\r\nb\r\n");
        assert_eq!(crlf.text(), "a\r\nb\r\n");
        let no_nl = Buffer::from_text("a\nb");
        assert_eq!(no_nl.text(), "a\nb");
    }

    #[test]
    fn insert_replace_delete_and_undo_redo() {
        let mut buf = Buffer::from_text("jeden\ndwa\n");
        buf.insert_line(2, "półtora").unwrap();
        assert_eq!(buf.text(), "jeden\npółtora\ndwa\n");
        buf.replace_line(1, "JEDEN").unwrap();
        assert_eq!(buf.delete_line(3).unwrap(), "dwa");
        assert_eq!(buf.text(), "JEDEN\npółtora\n");
        assert!(buf.is_dirty());
        assert!(buf.undo() && buf.undo() && buf.undo());
        assert_eq!(buf.text(), "jeden\ndwa\n");
        assert!(!buf.can_undo());
        assert!(buf.redo());
        assert_eq!(buf.text(), "jeden\npółtora\ndwa\n");
        // Nowa edycja czyści redo.
        buf.append_line("trzy");
        assert!(!buf.can_redo());
        assert!(buf.insert_line(99, "x").is_err());
        assert!(buf.replace_line(0, "x").is_err());
        assert!(buf.delete_line(99).is_err());
    }

    #[test]
    fn char_ops_and_find_replace() {
        let mut buf = Buffer::from_text("fn main[] {\n    print[42];\n}\n");
        buf.insert_text_at(1, 12, " + 1");
        assert_eq!(buf.lines()[1], "    print[42 + 1];");
        let (row, col) = buf.backspace(1, 16);
        assert_eq!((row, col), (1, 15));
        buf.split_line(0, 9);
        assert_eq!(buf.lines()[0], "fn main[]");
        assert_eq!(buf.lines()[1], " {");
        let hits = buf.find("PRINT", true);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0, 3);
        assert_eq!(buf.replace("print", "drukuj", true), 1);
        assert!(buf.text().contains("drukuj["));
        assert_eq!(buf.replace("nie-ma", "x", true), 0);
        assert!(buf.undo()); // cofa zamianę w jednym kroku
        assert!(buf.text().contains("print["));
    }

    #[test]
    fn empty_buffer_append_has_no_leading_blank() {
        let mut buf = Buffer::new();
        buf.append_line("pierwsza");
        assert_eq!(buf.text(), "pierwsza\n");
    }
}

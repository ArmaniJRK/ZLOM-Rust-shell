//! Trwała historia REPL: `~/.zlom_history`.
//!
//! - wczytywana przy starcie REPL, dopisywana po każdej komendzie
//!   (append-per-command: awaria powłoki nie gubi historii sesji),
//! - plik zawsze z uprawnieniami 0600 (historia bywa wrażliwa),
//! - limit linii: `ZLOM_HISTSIZE` (domyślnie 1000); po przekroczeniu
//!   plik jest przepisywany do ostatnich N wpisów przez plik
//!   tymczasowy O_EXCL 0600 + rename,
//! - historia jest WSPÓLNA dla paneli/sesji mux i osobnych powłok:
//!   każdy panel to osobny proces z tym samym plikiem, więc dopisywanie
//!   i przycinanie odbywa się pod wyłączną blokadą `flock` na stabilnym
//!   pliku `~/.zlom_history.lock` (sam plik historii jest podmieniany
//!   przez rename przy przycinaniu, więc blokada na nim nie chroniłaby
//!   przed dopisaniem do starego inode'a i utratą wpisu). Kolejne
//!   identyczne komendy są deduplikowane (też między panelami: ogon
//!   pliku sprawdzamy pod blokadą). [`SharedHistory`] synchronizuje
//!   historię w pamięci przed promptem: wpisy z innych paneli pojawiają
//!   się bez restartu, a `history -c` nie jest cofane synchronizacją
//!   (śledzimy migawkę pliku, dokładamy tylko naprawdę nowe wpisy),
//! - wpisy wielolinijkowe kodujemy jako jedną linię (`\n` -> `\\n`),
//! - symlink jako plik historii odrzucamy (O_NOFOLLOW): dopisywanie
//!   przez podstawiony symlink mogłoby niszczyć inne pliki użytkownika
//!   (np. authorized_keys), a wczytywanie wyciekać ich treść do
//!   podpowiedzi. Limit odczytu 8 MiB (ogon pliku), wpis max 64 KiB.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub const DEFAULT_HISTSIZE: usize = 1000;
pub const MAX_HISTSIZE: usize = 100_000;
const MAX_HISTORY_BYTES: u64 = 8 * 1024 * 1024;
const MAX_ENTRY_BYTES: usize = 64 * 1024;

pub fn history_path(home: &str) -> PathBuf {
    Path::new(home).join(".zlom_history")
}

pub fn histsize(value: Option<&str>) -> usize {
    value
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|n| *n > 0)
        .map(|n| n.min(MAX_HISTSIZE))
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

/// Wczytuje historię (ostatnie `cap` wpisów). Brak pliku, symlink
/// albo plik niebędący zwykłym plikiem = pusta. Czytamy co najwyżej
/// ostatnie 8 MiB, żeby ogromny plik nie zjadał pamięci przy starcie.
pub fn load(path: &Path, cap: usize) -> Vec<String> {
    // Współdzielona blokada: nie czytamy pliku w połowie przycinania
    // (rename) przez inny panel. Best-effort: bez blokady też czytamy.
    let _lock = HistoryLock::acquire(path, false);
    load_unlocked(path, cap)
}

fn load_unlocked(path: &Path, cap: usize) -> Vec<String> {
    let cap = cap.min(MAX_HISTSIZE);
    let content = match read_tail(path) {
        Some(content) => content,
        None => return Vec::new(),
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

fn read_tail(path: &Path) -> Option<String> {
    // symlink_metadata: symlink odrzucamy wprost (też przy odczycie).
    if std::fs::symlink_metadata(path)
        .map(|m| m.file_type().is_symlink() || !m.is_file())
        .unwrap_or(true)
    {
        return None;
    }
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    if len > MAX_HISTORY_BYTES {
        file.seek(SeekFrom::Start(len - MAX_HISTORY_BYTES)).ok()?;
    }
    let mut bytes = Vec::new();
    file.take(MAX_HISTORY_BYTES).read_to_end(&mut bytes).ok()?;
    // Ogon mógł uciąć znak UTF-8 w połowie — lossy jest tu bezpieczne,
    // pierwsza (ucięta) linia i tak zwykle nie przejdzie jako wpis.
    Some(String::from_utf8_lossy(&bytes).to_string())
}

fn open_append_0600(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
        // O_NOFOLLOW (Linux/Android): symlink = błąd, nie dopisujemy
        // przez niego do cudzego pliku.
        options.custom_flags(0o400000);
    }
    let file = options.open(path)?;
    if !file.metadata().map(|m| m.is_file()).unwrap_or(false) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "historia: nie zwykły plik",
        ));
    }
    // Istniejący plik mógł mieć szersze uprawnienia — zawęź do 0600
    // na uchwycie (fchmod), nie po ścieżce (wyścig z symlinkiem).
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
    }
    Ok(file)
}

/// Dopisuje wpis pod wyłączną blokadą; gdy plik przekracza limit,
/// przepisuje go do ostatnich `cap` wpisów (rename też pod blokadą,
/// więc równoległy panel nie dopisze do podmienianego inode'a).
/// Kolejny identyczny wpis (też z innego panelu) jest pomijany —
/// dedup kolejnych duplikatów. Zwraca true, gdy wpis dopisano.
/// Błędy zapisu ignorujemy (historia nie może wywracać powłoki).
pub fn append(path: &Path, entry: &str, cap: usize) -> bool {
    if entry.trim().is_empty() || entry.len() > MAX_ENTRY_BYTES {
        return false;
    }
    let cap = cap.min(MAX_HISTSIZE);
    let _lock = HistoryLock::acquire(path, true);
    let existing = load_unlocked(path, MAX_HISTSIZE);
    if existing.last().map(|last| last.as_str()) == Some(entry) {
        return false;
    }
    let mut appended = false;
    if let Ok(mut file) = open_append_0600(path) {
        // Jeden write całej linii: przy O_APPEND linie z paneli się
        // nie przeplatają nawet, gdyby blokada była niedostępna.
        let line = format!("{}\n", encode_entry(entry));
        appended = file.write_all(line.as_bytes()).is_ok();
    }
    // Egzekwuj limit pod tą samą blokadą.
    if appended && existing.len() + 1 > cap {
        let mut entries = existing;
        entries.push(entry.to_string());
        rewrite(path, &entries[entries.len() - cap..]);
    }
    appended
}

/// Usuwa kolejne duplikaty (zachowuje kolejność i powtórki
/// niekolejne: `ls`, `cd`, `ls` zostają wszystkie).
pub fn dedup_consecutive(entries: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(entries.len());
    for entry in entries {
        if out.last() != Some(entry) {
            out.push(entry.clone());
        }
    }
    out
}

/// Wpisy dodane do pliku od migawki `old` do stanu `new`. Plik rośnie
/// tylko na końcu i jest przycinany z przodu, więc `new` to sufiks
/// `old` plus nowe wpisy: szukamy najdłuższego sufiksu `old`, który
/// jest prefiksem `new`. Gdy plik podmieniono w całości (brak
/// nakładki), dokładamy tylko wpisy, których liczba wystąpień w
/// `new` przewyższa liczbę w `old` (różnica multizbiorów).
pub fn added_entries(old: &[String], new: &[String]) -> Vec<String> {
    if new.is_empty() || new == old {
        return Vec::new();
    }
    // Samo przycięcie z przodu: nic nowego.
    if new.len() < old.len() && old[old.len() - new.len()..] == *new {
        return Vec::new();
    }
    let max_overlap = old.len().min(new.len());
    for overlap in (1..=max_overlap).rev() {
        if old[old.len() - overlap..] == new[..overlap] {
            return new[overlap..].to_vec();
        }
    }
    let mut remaining: Vec<&String> = old.iter().collect();
    let mut added = Vec::new();
    for entry in new {
        match remaining.iter().position(|seen| *seen == entry) {
            Some(pos) => {
                remaining.remove(pos);
            }
            None => added.push(entry.clone()),
        }
    }
    added
}

/// Łączy historię lokalną ze wspólną (plikową): kolejność pliku jest
/// chronologiczna, wpisy tylko lokalne (np. jeszcze niezapisane)
/// dokładamy na końcu, potem dedup kolejnych i limit `cap`.
pub fn merge_histories(local: &[String], shared: &[String], cap: usize) -> Vec<String> {
    let cap = cap.min(MAX_HISTSIZE);
    let mut merged: Vec<String> = shared.to_vec();
    merged.extend(added_entries(shared, local));
    let mut merged = dedup_consecutive(&merged);
    if merged.len() > cap {
        merged.drain(..merged.len() - cap);
    }
    merged
}

/// Wspólna historia paneli/sesji mux: śledzi migawkę pliku, przed
/// promptem dokłada wpisy z innych paneli ([`SharedHistory::sync`]),
/// a własną komendę zapisuje od razu ([`SharedHistory::record`]).
/// Bez ścieżki (brak HOME) działa tylko w pamięci, z tym samym
/// dedupem kolejnych i limitem.
pub struct SharedHistory {
    path: Option<PathBuf>,
    cap: usize,
    snapshot: Vec<String>,
}

impl SharedHistory {
    /// Otwiera wspólną historię; zwraca ją i wpisy startowe do
    /// `shell.history` (z pliku, bez kolejnych duplikatów).
    pub fn new(path: Option<PathBuf>, cap: usize) -> (SharedHistory, Vec<String>) {
        let cap = cap.min(MAX_HISTSIZE);
        let snapshot = path
            .as_deref()
            .map(|path| load(path, cap))
            .unwrap_or_default();
        let initial = dedup_consecutive(&snapshot);
        (
            SharedHistory {
                path,
                cap,
                snapshot,
            },
            initial,
        )
    }

    /// Dokłada do `local` wpisy dopisane przez inne panele/sesje od
    /// ostatniej synchronizacji. Nie cofa `history -c`: znane wpisy
    /// z migawki nie wracają, pojawiają się tylko naprawdę nowe.
    pub fn sync(&mut self, local: &mut Vec<String>) {
        let Some(path) = &self.path else { return };
        let file = load(path, self.cap);
        if file == self.snapshot {
            return;
        }
        if self.snapshot.is_empty() && !local.is_empty() {
            *local = merge_histories(local, &file, self.cap);
        } else {
            for entry in added_entries(&self.snapshot, &file) {
                if local.last() != Some(&entry) {
                    local.push(entry);
                }
            }
            if local.len() > self.cap {
                local.drain(..local.len() - self.cap);
            }
        }
        self.snapshot = file;
    }

    /// Zapisuje komendę: najpierw synchronizuje cudze wpisy (żeby
    /// kolejność w pamięci była chronologiczna), potem dokłada własną
    /// (bez kolejnych duplikatów) i dopisuje ją do wspólnego pliku.
    pub fn record(&mut self, local: &mut Vec<String>, entry: &str) {
        if entry.trim().is_empty() || entry.len() > MAX_ENTRY_BYTES {
            return;
        }
        self.sync(local);
        if local.last().map(|last| last.as_str()) != Some(entry) {
            local.push(entry.to_string());
            if local.len() > self.cap {
                local.drain(..local.len() - self.cap);
            }
        }
        if let Some(path) = &self.path {
            append(path, entry, self.cap);
            self.snapshot = load(path, self.cap);
        }
    }
}

/// Blokada pliku historii: `flock` na `~/.zlom_history.lock`
/// (0600, O_NOFOLLOW jak sama historia). Plik blokady nigdy nie jest
/// podmieniany, więc chroni też rename przy przycinaniu. Na
/// platformach bez flock (Windows) i przy błędzie otwarcia działamy
/// bez blokady — jeden write O_APPEND nadal nie przeplata linii,
/// a przycinanie może wtedy zgubić równoległy wpis (udokumentowany
/// limit; mux i tak jest unixowy).
struct HistoryLock {
    // Uchwyt trzyma blokadę do końca zakresu (RAII); zamykanie fd
    // zdejmuje flock, więc pole celowo nie jest czytane.
    #[cfg(unix)]
    #[allow(dead_code)]
    file: Option<std::fs::File>,
}

impl HistoryLock {
    fn acquire(path: &Path, exclusive: bool) -> HistoryLock {
        #[cfg(unix)]
        {
            let lock_path = lock_path(path);
            let mut options = std::fs::OpenOptions::new();
            options.create(true).write(true);
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
            options.custom_flags(0o400000); // O_NOFOLLOW
            let file = options
                .open(&lock_path)
                .ok()
                .filter(|file| file.metadata().map(|m| m.is_file()).unwrap_or(false));
            if let Some(file) = &file {
                use std::os::unix::io::AsRawFd;
                // LOCK_SH=1, LOCK_EX=2 (Linux/Android/macOS/BSD).
                let operation = if exclusive { 2 } else { 1 };
                for _ in 0..16 {
                    let rc = unsafe { flock_ffi(file.as_raw_fd(), operation) };
                    if rc == 0 || std::io::Error::last_os_error().raw_os_error() != Some(4) {
                        break; // sukces albo błąd inny niż EINTR: best-effort
                    }
                }
            }
            HistoryLock { file }
        }
        #[cfg(not(unix))]
        {
            let _ = (path, exclusive);
            HistoryLock {}
        }
    }
}

#[cfg(unix)]
extern "C" {
    #[link_name = "flock"]
    fn flock_ffi(fd: i32, operation: i32) -> i32;
}

fn lock_path(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    name.push(".lock");
    path.with_file_name(name)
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

    #[cfg(unix)]
    #[test]
    fn symlink_history_is_refused() {
        let dir = std::env::temp_dir().join(format!("zlom-hist-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("cel.txt");
        std::fs::write(&target, "oryginal\n").unwrap();
        let link = dir.join(".zlom_history");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        append(&link, "echo zlo", 10);
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "oryginal\n");
        assert!(load(&link, 10).is_empty());
        assert_eq!(histsize(Some("999999999")), MAX_HISTSIZE);
        let _ = std::fs::remove_dir_all(&dir);
    }
    fn temp_dir(name: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("zlom-hist-{name}-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn dedup_consecutive_and_append() {
        let dir = temp_dir("dedup");
        let path = dir.join(".zlom_history");
        assert!(append(&path, "ls", 100));
        assert!(!append(&path, "ls", 100), "kolejny duplikat pomijany");
        assert!(append(&path, "cd /tmp", 100));
        assert!(append(&path, "ls", 100), "niekolejna powtórka zostaje");
        assert_eq!(load(&path, 100), vec!["ls", "cd /tmp", "ls"]);
        let entries: Vec<String> = ["a", "a", "b", "a"].iter().map(|s| s.to_string()).collect();
        assert_eq!(dedup_consecutive(&entries), vec!["a", "b", "a"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn added_entries_and_merge() {
        let v = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // Dopisanie + przycięcie z przodu.
        assert_eq!(
            added_entries(&v(&["a", "b", "c"]), &v(&["b", "c", "d"])),
            v(&["d"])
        );
        assert_eq!(added_entries(&v(&["a", "b"]), &v(&["a", "b"])), v(&[]));
        assert_eq!(added_entries(&v(&["a", "b", "c"]), &v(&["b", "c"])), v(&[]));
        assert_eq!(added_entries(&v(&[]), &v(&["x"])), v(&["x"]));
        // Podmiana w całości: różnica multizbiorów.
        assert_eq!(
            added_entries(&v(&["a", "b"]), &v(&["b", "c", "c"])),
            v(&["c", "c"])
        );
        // Merge: kolejność pliku + tylko lokalne na końcu, dedup, limit.
        assert_eq!(
            merge_histories(&v(&["a", "lokalna"]), &v(&["a", "b", "b"]), 10),
            v(&["a", "b", "lokalna"])
        );
        assert_eq!(
            merge_histories(&v(&["a", "b", "c"]), &v(&["a"]), 2),
            v(&["b", "c"])
        );
    }

    #[test]
    fn shared_history_syncs_across_panes() {
        let dir = temp_dir("shared");
        let path = dir.join(".zlom_history");
        let (mut pane_a, mut hist_a) = SharedHistory::new(Some(path.clone()), 100);
        let (mut pane_b, mut hist_b) = SharedHistory::new(Some(path.clone()), 100);
        pane_a.record(&mut hist_a, "echo z-a");
        // Panel B widzi wpis A bez restartu, po synchronizacji.
        pane_b.sync(&mut hist_b);
        assert_eq!(hist_b, vec!["echo z-a"]);
        pane_b.record(&mut hist_b, "echo z-b");
        pane_a.sync(&mut hist_a);
        assert_eq!(hist_a, vec!["echo z-a", "echo z-b"]);
        // Ta sama komenda z rzędu w drugim panelu: dedup wspólny.
        pane_b.record(&mut hist_b, "echo z-b");
        assert_eq!(load(&path, 100), vec!["echo z-a", "echo z-b"]);
        // history -c w panelu A: sync nie wskrzesza znanych wpisów,
        // ale nowy wpis z B się pojawia.
        hist_a.clear();
        pane_a.sync(&mut hist_a);
        assert!(hist_a.is_empty());
        pane_b.record(&mut hist_b, "echo nowe");
        pane_a.sync(&mut hist_a);
        assert_eq!(hist_a, vec!["echo nowe"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_appends_lose_nothing_and_trim_safely() {
        let dir = temp_dir("concurrent");
        let path = dir.join(".zlom_history");
        // 8 "paneli" x 25 unikalnych wpisów, limit wymusza przycinanie
        // (rename) w trakcie równoległych dopisań.
        let mut handles = Vec::new();
        for pane in 0..8 {
            let path = path.clone();
            handles.push(std::thread::spawn(move || {
                for i in 0..25 {
                    append(&path, &format!("panel{pane}-cmd{i}"), 50);
                }
            }));
        }
        for handle in handles {
            handle.join().unwrap();
        }
        let entries = load(&path, 1000);
        assert_eq!(entries.len(), 50, "limit po przycinaniu: {entries:?}");
        // Żadna linia nie jest poszarpana przeplotem zapisów.
        for entry in &entries {
            assert!(
                entry.starts_with("panel") && entry.contains("-cmd"),
                "poszarpany wpis: {entry:?}"
            );
        }
        let mut unique = entries.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), entries.len(), "duplikaty: {entries:?}");
        // Bez przycinania nic nie ginie.
        let path2 = dir.join("hist2");
        let mut handles = Vec::new();
        for pane in 0..8 {
            let path = path2.clone();
            handles.push(std::thread::spawn(move || {
                for i in 0..25 {
                    append(&path, &format!("p{pane}c{i}"), 1000);
                }
            }));
        }
        for handle in handles {
            handle.join().unwrap();
        }
        assert_eq!(load(&path2, 1000).len(), 200);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

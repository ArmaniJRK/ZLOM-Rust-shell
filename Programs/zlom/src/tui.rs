//! Pełnoekranowe TUI powłoki: historia, pliki i zadania w tle.
//!
//! Pomysł (strażnik terminala przywracający stan przy Drop, filtrowana
//! lista, tryb szukania `/`, rysowanie w jednym przebiegu) zaadaptowany
//! z TUI RDZA (`RDZA-manager/src/tui.rs`), ale bez crossterma: ZLOM ma
//! zero zależności zewnętrznych, więc używamy sekwencji ANSI i własnego
//! FFI termios z `sys.rs` (`TermiosGuard`, `isatty`, `poll_readable`),
//! a klawisze czytamy bajt po bajcie jak edytor linii (`editor.rs`).
//! Jedyny zduplikowany kawałek FFI to ioctl TIOCGWINSZ po wysokość
//! terminala — `sys::terminal_width` zwraca tylko szerokość.
//!
//! Czysta logika stanu ([`TuiState::handle_key`], filtrowanie, listowanie
//! katalogu, budowanie klatki) jest oddzielona od IO i testowana
//! jednostkowo; IO to tylko raw mode, ekran alternatywny i czytanie
//! klawiszy. Szerokość znaków liczymy jako 1 na znak (ten sam uczciwy
//! limit co edytor linii).
//!
//! Widoki przełącza Tab / Shift-Tab albo klawisze 1/2/3:
//! - Historia: wpisy od najnowszego, `/` filtruje (podłańcuch, bez
//!   rozróżniania wielkości liter), strzałki/j/k wybierają,
//!   Enter zwraca [`TuiAction::Execute`] z wybraną komendą.
//! - Pliki: zawartość bieżącego katalogu (katalogi najpierw, ukryte
//!   też pokazujemy), Enter na katalogu zwraca [`TuiAction::Cd`],
//!   Enter na pliku tylko pokazuje ścieżkę w statusie (nie wykonujemy
//!   pliku ani nie zgadujemy edytora), `..`/Backspace/← idą wyżej
//!   wewnątrz TUI, `r` odświeża listę.
//! - Zadania: id/stan/komenda z `shell.jobs`, `r` odświeża przez
//!   `shell.poll_jobs()`.
//!
//! `q`/Esc/Ctrl-C wychodzą z [`TuiAction::None`]; Esc w trybie
//! szukania najpierw wychodzi z szukania (filtr zostaje, `/` wraca do
//! edycji zapytania, Ctrl-U je czyści). Terminal (ekran alternatywny,
//! kursor, tryb kanoniczny) przywraca strażnik przy Drop, więc także
//! przy błędzie i panice.

use crate::shell::Shell;
use crate::sys;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Wynik TUI dla wołającego builtina: nic, wykonaj komendę z historii
/// albo zmień katalog roboczy powłoki.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TuiAction {
    None,
    Execute(String),
    Cd(String),
}

/// Aktywny widok (zakładka) TUI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    History,
    Files,
    Jobs,
}

impl Tab {
    fn next(self) -> Tab {
        match self {
            Tab::History => Tab::Files,
            Tab::Files => Tab::Jobs,
            Tab::Jobs => Tab::History,
        }
    }

    fn prev(self) -> Tab {
        match self {
            Tab::History => Tab::Jobs,
            Tab::Files => Tab::History,
            Tab::Jobs => Tab::Files,
        }
    }
}

/// Wpis katalogu w widoku Pliki. `is_parent` oznacza pseudo-wpis `..`
/// (Enter na nim idzie wyżej wewnątrz TUI, nie zwraca `Cd`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub is_parent: bool,
}

impl FileEntry {
    fn display(&self) -> String {
        if self.is_parent {
            "../".to_string()
        } else if self.is_dir {
            format!("{}/", self.name)
        } else if self.is_symlink {
            format!("{}@", self.name)
        } else {
            self.name.clone()
        }
    }
}

/// Migawka zadania do wyświetlenia (bez pożyczania `shell.jobs`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobRow {
    pub id: usize,
    pub pid: u32,
    pub state: String,
    pub command: String,
}

/// Klawisz po zdekodowaniu bajtów terminala (jak `editor::Key`, ale
/// z PageUp/PageDown/Shift-Tab potrzebnymi liście).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Escape,
    Tab,
    BackTab,
    Backspace,
    Delete,
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Home,
    End,
    CtrlC,
    CtrlD,
    CtrlU,
    CtrlW,
    /// Zmiana rozmiaru terminala wykryta przy oczekiwaniu na klawisz.
    Resize,
    Unknown,
}

/// Skutek obsługi klawisza: nic, wyjście z akcją albo prośba do pętli
/// IO o odświeżenie zadań (tylko ona ma dostęp do `Shell`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyOutcome {
    None,
    Quit(TuiAction),
    RefreshJobs,
}

/// Stan TUI bez IO terminala: dane widoków, zaznaczenia, zapytanie
/// szukania i status. `history` trzymamy w kolejności wyświetlania
/// (od najnowszego wpisu).
pub struct TuiState {
    pub tab: Tab,
    pub history: Vec<String>,
    pub query: String,
    pub searching: bool,
    pub history_selected: usize,
    pub cwd: PathBuf,
    pub entries: Vec<FileEntry>,
    pub file_selected: usize,
    pub jobs: Vec<JobRow>,
    pub job_selected: usize,
    pub status: String,
}

impl TuiState {
    /// Nowy stan; listę plików wczytuje z `cwd` (błąd ląduje
    /// w statusie, lista zostaje z samym `..`, jeśli ma rodzica).
    pub fn new(history: Vec<String>, cwd: PathBuf, jobs: Vec<JobRow>) -> TuiState {
        let mut state = TuiState {
            tab: Tab::History,
            history,
            query: String::new(),
            searching: false,
            history_selected: 0,
            cwd,
            entries: Vec::new(),
            file_selected: 0,
            jobs,
            job_selected: 0,
            status: "Gotowe.".to_string(),
        };
        state.reload_files();
        state
    }

    /// Migawka ze stanu powłoki: historia od najnowszego, bieżący
    /// katalog procesu (awaryjnie `$PWD`), zadania bez odświeżania
    /// (`poll_jobs` robi dopiero `r` w widoku Zadań).
    pub fn from_shell(shell: &Shell) -> TuiState {
        let history = shell.history.iter().rev().cloned().collect();
        let cwd = std::env::current_dir()
            .ok()
            .or_else(|| shell.get_var("PWD").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("."));
        TuiState::new(history, cwd, jobs_from_shell(shell))
    }

    /// Wpisy historii pasujące do zapytania (podłańcuch bez
    /// rozróżniania wielkości liter), w kolejności wyświetlania.
    pub fn filtered_history(&self) -> Vec<&str> {
        filter_history(&self.history, &self.query)
    }

    /// Podmienia migawkę zadań (po `poll_jobs`), przycina zaznaczenie.
    pub fn set_jobs(&mut self, jobs: Vec<JobRow>) {
        self.jobs = jobs;
        self.job_selected = clamp_index(self.job_selected, self.jobs.len());
    }

    /// Przeładowuje listę plików bieżącego katalogu.
    pub fn reload_files(&mut self) {
        match list_files(&self.cwd) {
            Ok(entries) => {
                self.entries = entries;
                self.file_selected = clamp_index(self.file_selected, self.entries.len());
            }
            Err(message) => {
                self.entries = parent_entry(&self.cwd).into_iter().collect();
                self.file_selected = 0;
                self.status = message;
            }
        }
    }

    /// Obsługuje klawisz. Bez IO terminala; jedyny efekt uboczny to
    /// przeładowanie listy plików przy chodzeniu po katalogach.
    pub fn handle_key(&mut self, key: Key) -> KeyOutcome {
        if self.searching {
            return self.handle_search_key(key);
        }
        match key {
            Key::Char('q') | Key::Escape | Key::CtrlC | Key::CtrlD => {
                KeyOutcome::Quit(TuiAction::None)
            }
            Key::Tab => {
                self.tab = self.tab.next();
                KeyOutcome::None
            }
            Key::BackTab => {
                self.tab = self.tab.prev();
                KeyOutcome::None
            }
            Key::Char('1') => {
                self.tab = Tab::History;
                KeyOutcome::None
            }
            Key::Char('2') => {
                self.tab = Tab::Files;
                KeyOutcome::None
            }
            Key::Char('3') => {
                self.tab = Tab::Jobs;
                KeyOutcome::None
            }
            Key::Char('/') => {
                if self.tab == Tab::History {
                    self.searching = true;
                } else {
                    self.status = "Szukanie działa w Historii (klawisz 1).".to_string();
                }
                KeyOutcome::None
            }
            Key::Up | Key::Char('k') => {
                self.move_selection(-1);
                KeyOutcome::None
            }
            Key::Down | Key::Char('j') => {
                self.move_selection(1);
                KeyOutcome::None
            }
            Key::PageUp => {
                self.move_selection(-10);
                KeyOutcome::None
            }
            Key::PageDown => {
                self.move_selection(10);
                KeyOutcome::None
            }
            Key::Home | Key::Char('g') => {
                self.select_edge(false);
                KeyOutcome::None
            }
            Key::End | Key::Char('G') => {
                self.select_edge(true);
                KeyOutcome::None
            }
            Key::Enter => self.activate(),
            Key::Backspace | Key::Left | Key::Char('h') if self.tab == Tab::Files => {
                self.go_parent();
                KeyOutcome::None
            }
            Key::Right | Key::Char('l') if self.tab == Tab::Files => self.activate(),
            Key::Char('r') | Key::Char('R') => match self.tab {
                Tab::Jobs => KeyOutcome::RefreshJobs,
                Tab::Files => {
                    self.reload_files();
                    self.status = format!("Odświeżono: {}", self.cwd.display());
                    KeyOutcome::None
                }
                Tab::History => KeyOutcome::None,
            },
            _ => KeyOutcome::None,
        }
    }

    /// Klawisze w trybie szukania historii: znaki (też `q`, `1`..`3`,
    /// `j`/`k`) trafiają do zapytania, strzałki nadal wybierają,
    /// Enter wykonuje zaznaczenie, Esc wychodzi tylko z szukania.
    fn handle_search_key(&mut self, key: Key) -> KeyOutcome {
        match key {
            Key::Escape => {
                self.searching = false;
                KeyOutcome::None
            }
            Key::Tab => {
                self.searching = false;
                self.tab = self.tab.next();
                KeyOutcome::None
            }
            Key::CtrlC => KeyOutcome::Quit(TuiAction::None),
            Key::Enter => self.activate(),
            Key::Backspace => {
                self.query.pop();
                self.history_selected = 0;
                KeyOutcome::None
            }
            Key::Delete | Key::CtrlU => {
                self.query.clear();
                self.history_selected = 0;
                KeyOutcome::None
            }
            Key::CtrlW => {
                delete_last_word(&mut self.query);
                self.history_selected = 0;
                KeyOutcome::None
            }
            Key::Up => {
                self.move_selection(-1);
                KeyOutcome::None
            }
            Key::Down => {
                self.move_selection(1);
                KeyOutcome::None
            }
            Key::PageUp => {
                self.move_selection(-10);
                KeyOutcome::None
            }
            Key::PageDown => {
                self.move_selection(10);
                KeyOutcome::None
            }
            Key::Home => {
                self.select_edge(false);
                KeyOutcome::None
            }
            Key::End => {
                self.select_edge(true);
                KeyOutcome::None
            }
            Key::Char(c) => {
                self.query.push(c);
                self.history_selected = 0;
                KeyOutcome::None
            }
            _ => KeyOutcome::None,
        }
    }

    /// Długość listy aktywnego widoku (historia po filtrze).
    fn list_len(&self) -> usize {
        match self.tab {
            Tab::History => self.filtered_history().len(),
            Tab::Files => self.entries.len(),
            Tab::Jobs => self.jobs.len(),
        }
    }

    fn selected_mut(&mut self) -> &mut usize {
        match self.tab {
            Tab::History => &mut self.history_selected,
            Tab::Files => &mut self.file_selected,
            Tab::Jobs => &mut self.job_selected,
        }
    }

    /// Przesuwa zaznaczenie o `delta`, przycinając do listy
    /// (bez zawijania); pusta lista zeruje zaznaczenie.
    fn move_selection(&mut self, delta: isize) {
        let len = self.list_len();
        let selected = self.selected_mut();
        *selected = move_index(*selected, len, delta);
    }

    fn select_edge(&mut self, last: bool) {
        let len = self.list_len();
        let selected = self.selected_mut();
        *selected = if last { len.saturating_sub(1) } else { 0 };
    }

    /// Enter (i →/`l` w Plikach) na zaznaczeniu aktywnego widoku.
    fn activate(&mut self) -> KeyOutcome {
        match self.tab {
            Tab::History => {
                let selected = self
                    .filtered_history()
                    .get(self.history_selected)
                    .map(|entry| entry.to_string());
                match selected {
                    Some(command) => KeyOutcome::Quit(TuiAction::Execute(command)),
                    None => {
                        self.status = "Brak wpisu do wykonania.".to_string();
                        KeyOutcome::None
                    }
                }
            }
            Tab::Files => {
                let Some(entry) = self.entries.get(self.file_selected).cloned() else {
                    self.status = "Brak wpisu.".to_string();
                    return KeyOutcome::None;
                };
                if entry.is_parent {
                    self.go_parent();
                    KeyOutcome::None
                } else if entry.is_dir {
                    KeyOutcome::Quit(TuiAction::Cd(entry.path.to_string_lossy().to_string()))
                } else {
                    self.status =
                        format!("Plik: {} (Enter na katalogu = cd)", entry.path.display());
                    KeyOutcome::None
                }
            }
            Tab::Jobs => {
                match self.jobs.get(self.job_selected) {
                    Some(job) => {
                        self.status = format!(
                            "[{}] {} (pid {}) {}",
                            job.id, job.state, job.pid, job.command
                        );
                    }
                    None => self.status = "Brak zadań w tle.".to_string(),
                }
                KeyOutcome::None
            }
        }
    }

    /// Katalog wyżej wewnątrz TUI (bez zwracania `Cd`).
    fn go_parent(&mut self) {
        match self.cwd.parent() {
            Some(parent) => {
                self.cwd = parent.to_path_buf();
                self.file_selected = 0;
                self.reload_files();
                self.status = format!("Katalog: {}", self.cwd.display());
            }
            None => {
                self.status = "To już katalog główny.".to_string();
            }
        }
    }
}

fn jobs_from_shell(shell: &Shell) -> Vec<JobRow> {
    shell
        .jobs
        .iter()
        .map(|job| JobRow {
            id: job.id,
            pid: job.pid,
            state: job.state.label(),
            command: job.command.clone(),
        })
        .collect()
}

/// Filtr historii: podłańcuch bez rozróżniania wielkości liter;
/// puste zapytanie przepuszcza wszystko.
pub fn filter_history<'a>(history: &'a [String], query: &str) -> Vec<&'a str> {
    if query.is_empty() {
        return history.iter().map(|entry| entry.as_str()).collect();
    }
    let needle = query.to_lowercase();
    history
        .iter()
        .filter(|entry| entry.to_lowercase().contains(&needle))
        .map(|entry| entry.as_str())
        .collect()
}

/// Indeks przycięty do listy o długości `len` (0 dla pustej).
fn clamp_index(index: usize, len: usize) -> usize {
    if len == 0 {
        0
    } else {
        index.min(len - 1)
    }
}

/// Indeks po przesunięciu o `delta`, przycięty do `[0, len)`.
fn move_index(index: usize, len: usize, delta: isize) -> usize {
    if len == 0 {
        return 0;
    }
    let moved = index as isize + delta;
    moved.clamp(0, len as isize - 1) as usize
}

/// Usuwa ostatnie słowo zapytania (z poprzedzającymi spacjami),
/// jak Ctrl-W w edytorze linii.
fn delete_last_word(query: &mut String) {
    while query.ends_with(' ') {
        query.pop();
    }
    while !query.is_empty() && !query.ends_with(' ') {
        query.pop();
    }
}

/// Pseudo-wpis `..`, jeśli katalog ma rodzica.
fn parent_entry(dir: &Path) -> Option<FileEntry> {
    dir.parent().map(|parent| FileEntry {
        name: "..".to_string(),
        path: parent.to_path_buf(),
        is_dir: true,
        is_symlink: false,
        is_parent: true,
    })
}

/// Zawartość katalogu: `..` na górze (gdy jest rodzic), potem
/// katalogi, potem reszta; w grupie alfabetycznie bez rozróżniania
/// wielkości liter. Ukryte pliki pokazujemy. Dowiązanie do katalogu
/// liczy się jako katalog (metadata podąża za dowiązaniem), zepsute
/// dowiązanie jako plik.
pub fn list_files(dir: &Path) -> Result<Vec<FileEntry>, String> {
    let read_dir = std::fs::read_dir(dir)
        .map_err(|e| format!("Nie można odczytać katalogu {}: {e}", dir.display()))?;
    let mut entries: Vec<FileEntry> = Vec::new();
    for entry in read_dir.filter_map(|entry| entry.ok()) {
        let path = entry.path();
        let is_symlink = entry
            .file_type()
            .map(|kind| kind.is_symlink())
            .unwrap_or(false);
        let is_dir = std::fs::metadata(&path)
            .map(|meta| meta.is_dir())
            .unwrap_or(false);
        entries.push(FileEntry {
            name: entry.file_name().to_string_lossy().to_string(),
            path,
            is_dir,
            is_symlink,
            is_parent: false,
        });
    }
    sort_entries(&mut entries);
    if let Some(parent) = parent_entry(dir) {
        entries.insert(0, parent);
    }
    Ok(entries)
}

/// Sortowanie listy plików: katalogi najpierw, potem nazwa
/// (małe litery), przy remisie oryginalna nazwa.
fn sort_entries(entries: &mut [FileEntry]) {
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
}

// ---------------------------------------------------------------------------
// Rysowanie klatki (czysta funkcja; IO tylko ją wypisuje)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineStyle {
    Normal,
    Header,
    Selected,
    Dim,
    Status,
}

/// Usuwa znaki sterujące z tekstu pochodzącego z historii, nazw
/// plików i komend zadań — inaczej ESC w nazwie pliku mógłby
/// wstrzyknąć sekwencje ANSI do terminala.
fn sanitize(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// Przycina tekst do `width` znaków i dopełnia spacjami do `width`
/// (dopełnienie kasuje resztki poprzedniej klatki bez czyszczenia).
fn truncate_pad(text: &str, width: usize) -> String {
    let mut out: String = text.chars().take(width).collect();
    let shown = out.chars().count();
    if shown < width {
        out.push_str(&" ".repeat(width - shown));
    }
    out
}

fn styled_line(text: &str, width: usize, style: LineStyle) -> String {
    styled_line_themed(
        text,
        width,
        style,
        crate::theme::env_atom(),
        crate::theme::env_color_mode(),
    )
}

/// Zakładki/lista TUI: atom = nagłówek fioletowy, zaznaczenie na
/// tle selection One Dark, dim komentarzowy, status żółty;
/// bez atomu dotychczasowe style. NO_COLOR = czysty tekst.
fn styled_line_themed(
    text: &str,
    width: usize,
    style: LineStyle,
    atom_theme: bool,
    mode: crate::theme::ColorMode,
) -> String {
    use crate::theme::{atom, bg, fg, ColorMode, RESET};
    let plain = truncate_pad(&sanitize(text), width);
    if mode == ColorMode::None {
        return plain;
    }
    if atom_theme {
        return match style {
            LineStyle::Normal => format!("{}{plain}{RESET}", fg(mode, atom::FG, "")),
            LineStyle::Header => format!("{}{plain}{RESET}", fg(mode, atom::PURPLE, "1")),
            LineStyle::Selected => format!(
                "{}{}{plain}{RESET}",
                bg(mode, atom::SELECTION),
                fg(mode, atom::FG, "1")
            ),
            LineStyle::Dim => format!("{}{plain}{RESET}", fg(mode, atom::COMMENT, "3")),
            LineStyle::Status => format!("{}{plain}{RESET}", fg(mode, atom::YELLOW, "")),
        };
    }
    match style {
        LineStyle::Normal => plain,
        LineStyle::Header => format!("\x1b[1;36m{plain}\x1b[0m"),
        LineStyle::Selected => format!("\x1b[7m{plain}\x1b[0m"),
        LineStyle::Dim => format!("\x1b[2m{plain}\x1b[0m"),
        LineStyle::Status => format!("\x1b[33m{plain}\x1b[0m"),
    }
}

/// Wiersze listy aktywnego widoku i indeks zaznaczenia
/// (None = lista pusta, wiersz to komunikat).
fn list_rows(state: &TuiState) -> (Vec<String>, Option<usize>) {
    match state.tab {
        Tab::History => {
            let visible = state.filtered_history();
            if visible.is_empty() {
                let message = if state.history.is_empty() {
                    "(historia jest pusta)"
                } else {
                    "(brak wpisów pasujących do filtra)"
                };
                (vec![message.to_string()], None)
            } else {
                let selected = clamp_index(state.history_selected, visible.len());
                (
                    visible.iter().map(|entry| entry.to_string()).collect(),
                    Some(selected),
                )
            }
        }
        Tab::Files => {
            if state.entries.is_empty() {
                (vec!["(katalog jest pusty)".to_string()], None)
            } else {
                let selected = clamp_index(state.file_selected, state.entries.len());
                (
                    state.entries.iter().map(|entry| entry.display()).collect(),
                    Some(selected),
                )
            }
        }
        Tab::Jobs => {
            if state.jobs.is_empty() {
                (vec!["(brak zadań w tle)".to_string()], None)
            } else {
                let selected = clamp_index(state.job_selected, state.jobs.len());
                (
                    state
                        .jobs
                        .iter()
                        .map(|job| {
                            format!(
                                "[{}] {} (pid {}) {}",
                                job.id, job.state, job.pid, job.command
                            )
                        })
                        .collect(),
                    Some(selected),
                )
            }
        }
    }
}

fn header_line(state: &TuiState) -> String {
    let mark = |tab: Tab, label: &str| {
        if state.tab == tab {
            format!("[{label}]")
        } else {
            format!(" {label} ")
        }
    };
    format!(
        " ZLOM TUI  {} {} {}",
        mark(Tab::History, "1 Historia"),
        mark(Tab::Files, "2 Pliki"),
        mark(Tab::Jobs, "3 Zadania")
    )
}

fn context_line(state: &TuiState) -> String {
    match state.tab {
        Tab::History => {
            let visible = state.filtered_history().len();
            if state.query.is_empty() {
                format!(" Historia: {} wpisów", state.history.len())
            } else {
                format!(
                    " Historia: {visible}/{} wpisów, filtr: /{}",
                    state.history.len(),
                    state.query
                )
            }
        }
        Tab::Files => format!(" Katalog: {}", state.cwd.display()),
        Tab::Jobs => format!(" Zadania w tle: {} (r = odśwież)", state.jobs.len()),
    }
}

fn help_line(state: &TuiState) -> &'static str {
    if state.searching {
        " Szukanie: pisz, strzałki wybierają, Enter wykonuje, Esc kończy szukanie"
    } else {
        match state.tab {
            Tab::History => " Tab/1/2/3 widoki  / szukaj  ↑↓/j/k wybór  Enter wykonaj  q wyjście",
            Tab::Files => {
                " Tab/1/2/3 widoki  ↑↓/j/k wybór  Enter cd  Backspace wyżej  r odśwież  q wyjście"
            }
            Tab::Jobs => " Tab/1/2/3 widoki  ↑↓/j/k wybór  r odśwież  q wyjście",
        }
    }
}

/// Buduje całą klatkę jako tekst z sekwencjami ANSI, wiersze rozdzielone
/// `\r\n`, każdy przycięty/dopełniony do `width`. Małe terminale nie
/// panikują: przy wysokości < 5 ginie najpierw wiersz kontekstu,
/// potem pomocy, lista kurczy się do zera.
fn build_frame(state: &TuiState, width: usize, height: usize) -> String {
    if width == 0 || height == 0 {
        return String::new();
    }
    let mut lines: Vec<String> = Vec::new();
    lines.push(styled_line(&header_line(state), width, LineStyle::Header));
    if height == 1 {
        return lines.join("\r\n");
    }
    // Układ: nagłówek, [kontekst], lista, status, [pomoc].
    let show_context = height >= 5;
    let show_help = height >= 4;
    let reserved = 1 + usize::from(show_context) + 1 + usize::from(show_help);
    let list_height = height.saturating_sub(reserved);
    if show_context {
        lines.push(styled_line(&context_line(state), width, LineStyle::Dim));
    }
    let (rows, selected) = list_rows(state);
    // Przewijanie jak w RDZA: zaznaczenie zawsze widoczne, okno
    // przesuwa się dopiero, gdy wybór wyjdzie poza dół.
    let start = match selected {
        Some(index) if list_height > 0 && index >= list_height => index + 1 - list_height,
        _ => 0,
    };
    for offset in 0..list_height {
        match rows.get(start + offset) {
            Some(row) => {
                let index = start + offset;
                let marker = if selected == Some(index) { ">" } else { " " };
                let style = if selected == Some(index) {
                    LineStyle::Selected
                } else if selected.is_none() {
                    LineStyle::Dim
                } else {
                    LineStyle::Normal
                };
                lines.push(styled_line(&format!(" {marker} {row}"), width, style));
            }
            None => lines.push(styled_line("", width, LineStyle::Normal)),
        }
    }
    let status = if state.searching {
        format!(" /{}_", state.query)
    } else {
        format!(" {}", state.status)
    };
    lines.push(styled_line(&status, width, LineStyle::Status));
    if show_help {
        lines.push(styled_line(help_line(state), width, LineStyle::Dim));
    }
    lines.truncate(height);
    lines.join("\r\n")
}

// ---------------------------------------------------------------------------
// IO terminala: strażnik, rozmiar, czytanie klawiszy, pętla główna
// ---------------------------------------------------------------------------

/// Strażnik ekranu alternatywnego i trybu raw. Drop przywraca
/// kursor, atrybuty i ekran główny, a pole `_termios` (upuszczane
/// po Drop) przywraca tryb kanoniczny — na każdym wyjściu z `run`,
/// także przy błędzie i panice.
struct TerminalGuard {
    _termios: sys::TermiosGuard,
    active: bool,
}

impl TerminalGuard {
    fn enter() -> Result<TerminalGuard, String> {
        let termios = sys::TermiosGuard::raw(0)
            .ok_or_else(|| "tui: nie udało się włączyć trybu raw terminala".to_string())?;
        let guard = TerminalGuard {
            _termios: termios,
            active: true,
        };
        // Ekran alternatywny, ukryty kursor, czyszczenie.
        let stdout = std::io::stdout();
        let mut out = stdout.lock();
        write!(out, "\x1b[?1049h\x1b[?25l\x1b[H\x1b[2J")
            .and_then(|()| out.flush())
            .map_err(|e| format!("tui: nie udało się wejść w ekran alternatywny: {e}"))?;
        Ok(guard)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        if self.active {
            let stdout = std::io::stdout();
            let mut out = stdout.lock();
            let _ = write!(out, "\x1b[0m\x1b[?25h\x1b[?1049l");
            let _ = out.flush();
            self.active = false;
        }
    }
}

/// Rozmiar terminala (szerokość, wysokość). `sys` daje tylko
/// szerokość, więc wysokość bierzemy własnym ioctl TIOCGWINSZ
/// (duplikat minimalnego FFI z sys.rs); awaryjnie `$COLUMNS`/`$LINES`,
/// potem 80x24.
fn terminal_size() -> (usize, usize) {
    let mut width = sys::terminal_width(1).or_else(|| sys::terminal_width(0));
    let mut height = None;
    #[cfg(unix)]
    {
        // struct winsize: ws_row, ws_col, ws_xpixel, ws_ypixel (u16).
        let mut winsize = [0u16; 4];
        #[cfg(not(target_os = "macos"))]
        const TIOCGWINSZ: usize = 0x5413;
        #[cfg(target_os = "macos")]
        const TIOCGWINSZ: usize = 0x4008_7468;
        extern "C" {
            fn ioctl(fd: i32, request: usize, arg: *mut std::os::raw::c_void) -> i32;
        }
        for fd in [1, 0] {
            let result = unsafe {
                ioctl(
                    fd,
                    TIOCGWINSZ,
                    winsize.as_mut_ptr() as *mut std::os::raw::c_void,
                )
            };
            if result == 0 && winsize[0] > 0 {
                height = Some(winsize[0] as usize);
                if width.is_none() && winsize[1] > 0 {
                    width = Some(winsize[1] as usize);
                }
                break;
            }
        }
    }
    let env_size = |name: &str| {
        std::env::var(name)
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
            .filter(|value| *value > 0)
    };
    (
        width.or_else(|| env_size("COLUMNS")).unwrap_or(80),
        height.or_else(|| env_size("LINES")).unwrap_or(24),
    )
}

/// Dekoduje sekwencję po ESC (bez samego ESC): `[A`, `[5~`, `[Z`,
/// `[1;5B`, `OA` itd. Zwraca klawisz i liczbę zużytych bajtów;
/// None = za mało danych, czekaj na resztę sekwencji.
fn decode_escape(bytes: &[u8]) -> Option<(Key, usize)> {
    if bytes.is_empty() {
        return None;
    }
    match bytes[0] {
        b'[' => {
            if bytes.len() < 2 {
                return None;
            }
            // Bajt końcowy CSI to litera albo `~`; parametry to cyfry i `;`.
            let mut end = 1;
            while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b';') {
                end += 1;
            }
            if end >= bytes.len() {
                return None;
            }
            let key = match bytes[end] {
                b'A' => Key::Up,
                b'B' => Key::Down,
                b'C' => Key::Right,
                b'D' => Key::Left,
                b'H' => Key::Home,
                b'F' => Key::End,
                b'Z' => Key::BackTab,
                b'~' => {
                    let number: usize = std::str::from_utf8(&bytes[1..end])
                        .ok()
                        .and_then(|text| text.split(';').next())
                        .and_then(|text| text.parse().ok())
                        .unwrap_or(0);
                    match number {
                        1 | 7 => Key::Home,
                        4 | 8 => Key::End,
                        3 => Key::Delete,
                        5 => Key::PageUp,
                        6 => Key::PageDown,
                        _ => Key::Unknown,
                    }
                }
                _ => Key::Unknown,
            };
            Some((key, end + 1))
        }
        b'O' => {
            if bytes.len() < 2 {
                return None;
            }
            let key = match bytes[1] {
                b'A' => Key::Up,
                b'B' => Key::Down,
                b'C' => Key::Right,
                b'D' => Key::Left,
                b'H' => Key::Home,
                b'F' => Key::End,
                _ => Key::Unknown,
            };
            Some((key, 2))
        }
        _ => Some((Key::Unknown, 1)),
    }
}

/// Czyta jeden klawisz ze stdin (tryb raw, bajt po bajcie jak edytor).
/// None = EOF/błąd odczytu. Goły ESC odróżniamy od sekwencji krótkim
/// poll, tak jak `editor::read_line_raw_rprompt`.
fn read_key() -> Option<Key> {
    let byte = crate::exec::read_fd_byte(0)?;
    let key = match byte {
        b'\r' | b'\n' => Key::Enter,
        b'\t' => Key::Tab,
        0x7f | 0x08 => Key::Backspace,
        0x03 => Key::CtrlC,
        0x04 => Key::CtrlD,
        0x15 => Key::CtrlU,
        0x17 => Key::CtrlW,
        0x1b => {
            if !sys::poll_readable(0, 30) {
                Key::Escape
            } else {
                let mut pending: Vec<u8> = Vec::new();
                let mut key = Key::Unknown;
                for _ in 0..8 {
                    match crate::exec::read_fd_byte(0) {
                        Some(next) => {
                            pending.push(next);
                            if let Some((decoded, _)) = decode_escape(&pending) {
                                key = decoded;
                                break;
                            }
                        }
                        None => break,
                    }
                }
                key
            }
        }
        _ if byte < 0x20 => Key::Unknown,
        _ => {
            // Znak UTF-8: zbierz bajty kontynuacji.
            let mut bytes = vec![byte];
            let needed = if byte >= 0xf0 {
                3
            } else if byte >= 0xe0 {
                2
            } else if byte >= 0xc0 {
                1
            } else {
                0
            };
            for _ in 0..needed {
                if let Some(next) = crate::exec::read_fd_byte(0) {
                    bytes.push(next);
                }
            }
            match std::str::from_utf8(&bytes) {
                Ok(text) => text.chars().next().map(Key::Char).unwrap_or(Key::Unknown),
                Err(_) => Key::Unknown,
            }
        }
    };
    Some(key)
}

/// Czeka na klawisz, co 250 ms sprawdzając rozmiar terminala
/// (brak obsługi SIGWINCH — zmiana rozmiaru wraca jako `Key::Resize`
/// i pętla przerysowuje). None = EOF.
fn wait_key(last_size: &mut (usize, usize)) -> Option<Key> {
    loop {
        if sys::poll_readable(0, 250) {
            return read_key();
        }
        let size = terminal_size();
        if size != *last_size {
            *last_size = size;
            return Some(Key::Resize);
        }
    }
}

/// Uruchamia TUI na stanie powłoki i zwraca akcję do wykonania przez
/// wołającego (komenda z historii / zmiana katalogu / nic).
/// Wymaga tty na stdin i stdout; inaczej błąd po polsku.
pub fn run(shell: &mut Shell) -> Result<TuiAction, String> {
    if !crate::os::capabilities().raw_terminal {
        return Err(crate::os::unsupported_message("tui (tryb raw terminala)"));
    }
    if !sys::isatty(0) || !sys::isatty(1) {
        return Err("tui: wymaga terminala (stdin i stdout muszą być tty)".to_string());
    }
    let mut state = TuiState::from_shell(shell);
    let _guard = TerminalGuard::enter()?;
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let mut size;
    loop {
        size = terminal_size();
        let frame = build_frame(&state, size.0, size.1);
        write!(out, "\x1b[H{frame}")
            .and_then(|()| out.flush())
            .map_err(|e| format!("tui: błąd zapisu do terminala: {e}"))?;
        let Some(key) = wait_key(&mut size) else {
            // EOF na stdin: wychodzimy bez akcji, strażnik sprząta.
            return Ok(TuiAction::None);
        };
        match state.handle_key(key) {
            KeyOutcome::Quit(action) => return Ok(action),
            KeyOutcome::RefreshJobs => {
                let notes = shell.poll_jobs();
                state.set_jobs(jobs_from_shell(shell));
                state.status = if notes.is_empty() {
                    format!("Zadania odświeżone: {}", state.jobs.len())
                } else {
                    notes.join("; ")
                };
            }
            KeyOutcome::None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_with_history() -> TuiState {
        // Kolejność wyświetlania: od najnowszego.
        TuiState::new(
            vec![
                "git status".to_string(),
                "Echo Witaj".to_string(),
                "ls -la".to_string(),
                "git commit".to_string(),
            ],
            PathBuf::from("/"),
            Vec::new(),
        )
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("zlom-tui-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn type_query(state: &mut TuiState, text: &str) {
        for c in text.chars() {
            state.handle_key(Key::Char(c));
        }
    }

    #[test]
    fn history_filtering_case_insensitive() {
        let history = vec![
            "git status".to_string(),
            "Echo Witaj".to_string(),
            "ls -la".to_string(),
        ];
        assert_eq!(filter_history(&history, "").len(), 3);
        assert_eq!(filter_history(&history, "GIT"), vec!["git status"]);
        assert_eq!(filter_history(&history, "echo"), vec!["Echo Witaj"]);
        assert!(filter_history(&history, "nie-ma").is_empty());
    }

    #[test]
    fn selection_movement_clamps() {
        let mut state = state_with_history();
        assert_eq!(state.history_selected, 0);
        state.handle_key(Key::Up);
        assert_eq!(state.history_selected, 0, "bez zawijania w górę");
        state.handle_key(Key::Char('j'));
        state.handle_key(Key::Down);
        assert_eq!(state.history_selected, 2);
        state.handle_key(Key::PageDown);
        assert_eq!(state.history_selected, 3, "przycięte do końca");
        state.handle_key(Key::Down);
        assert_eq!(state.history_selected, 3, "bez zawijania w dół");
        state.handle_key(Key::Char('k'));
        assert_eq!(state.history_selected, 2);
        state.handle_key(Key::PageUp);
        assert_eq!(state.history_selected, 0);
        state.handle_key(Key::End);
        assert_eq!(state.history_selected, 3);
        state.handle_key(Key::Char('g'));
        assert_eq!(state.history_selected, 0);
        state.handle_key(Key::Char('G'));
        assert_eq!(state.history_selected, 3);
        state.handle_key(Key::Home);
        assert_eq!(state.history_selected, 0);
    }

    #[test]
    fn tab_switching() {
        let mut state = state_with_history();
        assert_eq!(state.tab, Tab::History);
        state.handle_key(Key::Tab);
        assert_eq!(state.tab, Tab::Files);
        state.handle_key(Key::Tab);
        assert_eq!(state.tab, Tab::Jobs);
        state.handle_key(Key::Tab);
        assert_eq!(state.tab, Tab::History, "Tab zawija");
        state.handle_key(Key::BackTab);
        assert_eq!(state.tab, Tab::Jobs, "Shift-Tab wstecz");
        state.handle_key(Key::Char('1'));
        assert_eq!(state.tab, Tab::History);
        state.handle_key(Key::Char('2'));
        assert_eq!(state.tab, Tab::Files);
        state.handle_key(Key::Char('3'));
        assert_eq!(state.tab, Tab::Jobs);
    }

    #[test]
    fn search_editing_and_escape_layers() {
        let mut state = state_with_history();
        state.handle_key(Key::Char('/'));
        assert!(state.searching);
        type_query(&mut state, "git");
        assert_eq!(state.query, "git");
        assert_eq!(state.filtered_history(), vec!["git status", "git commit"]);
        // q i cyfry w szukaniu to znaki zapytania, nie komendy.
        type_query(&mut state, "q1");
        assert_eq!(state.query, "gitq1");
        assert!(state.filtered_history().is_empty());
        state.handle_key(Key::Backspace);
        state.handle_key(Key::Backspace);
        assert_eq!(state.query, "git");
        // Strzałki wybierają w obrębie filtra.
        state.handle_key(Key::Down);
        assert_eq!(state.history_selected, 1);
        state.handle_key(Key::Down);
        assert_eq!(state.history_selected, 1, "przycięte do filtra");
        // Esc wychodzi tylko z szukania, filtr zostaje.
        assert_eq!(state.handle_key(Key::Escape), KeyOutcome::None);
        assert!(!state.searching);
        assert_eq!(state.query, "git");
        // Drugi Esc wychodzi z TUI.
        assert_eq!(
            state.handle_key(Key::Escape),
            KeyOutcome::Quit(TuiAction::None)
        );
        // Ctrl-U czyści zapytanie, Ctrl-W usuwa słowo.
        let mut state = state_with_history();
        state.handle_key(Key::Char('/'));
        type_query(&mut state, "git status");
        state.handle_key(Key::CtrlW);
        assert_eq!(state.query, "git ");
        state.handle_key(Key::CtrlU);
        assert_eq!(state.query, "");
        assert_eq!(state.filtered_history().len(), 4);
    }

    #[test]
    fn history_enter_executes_selected() {
        let mut state = state_with_history();
        state.handle_key(Key::Down);
        assert_eq!(
            state.handle_key(Key::Enter),
            KeyOutcome::Quit(TuiAction::Execute("Echo Witaj".to_string()))
        );
        // Enter w szukaniu wykonuje zaznaczone dopasowanie.
        let mut state = state_with_history();
        state.handle_key(Key::Char('/'));
        type_query(&mut state, "git");
        state.handle_key(Key::Down);
        assert_eq!(
            state.handle_key(Key::Enter),
            KeyOutcome::Quit(TuiAction::Execute("git commit".to_string()))
        );
        // Pusta historia: Enter nic nie robi.
        let mut state = TuiState::new(Vec::new(), PathBuf::from("/"), Vec::new());
        assert_eq!(state.handle_key(Key::Enter), KeyOutcome::None);
        // q wychodzi bez akcji.
        let mut state = state_with_history();
        assert_eq!(
            state.handle_key(Key::Char('q')),
            KeyOutcome::Quit(TuiAction::None)
        );
    }

    #[test]
    fn file_listing_sorts_dirs_first() {
        let dir = temp_dir("sort");
        std::fs::create_dir(dir.join("zeta-dir")).unwrap();
        std::fs::create_dir(dir.join("Alfa-dir")).unwrap();
        std::fs::write(dir.join("b.txt"), "x").unwrap();
        std::fs::write(dir.join("A.txt"), "x").unwrap();
        std::fs::write(dir.join(".ukryty"), "x").unwrap();
        let entries = list_files(&dir).unwrap();
        let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["..", "Alfa-dir", "zeta-dir", ".ukryty", "A.txt", "b.txt"]
        );
        assert!(entries[0].is_parent);
        assert!(entries[1].is_dir && entries[2].is_dir);
        assert!(!entries[3].is_dir);
        // Katalog główny nie ma `..`.
        let root = list_files(Path::new("/")).unwrap();
        assert!(root.iter().all(|entry| !entry.is_parent));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn files_enter_cd_parent_and_file_status() {
        let dir = temp_dir("nav");
        std::fs::create_dir(dir.join("pod")).unwrap();
        std::fs::write(dir.join("plik.txt"), "x").unwrap();
        let mut state = TuiState::new(Vec::new(), dir.clone(), Vec::new());
        state.handle_key(Key::Char('2'));
        // Wpisy: .., pod/, plik.txt
        assert_eq!(state.entries.len(), 3);
        // Enter na katalogu zwraca Cd z pełną ścieżką.
        state.handle_key(Key::Down);
        assert_eq!(
            state.handle_key(Key::Enter),
            KeyOutcome::Quit(TuiAction::Cd(dir.join("pod").to_string_lossy().to_string()))
        );
        // Enter na pliku: brak akcji, ścieżka w statusie.
        state.handle_key(Key::Down);
        assert_eq!(state.handle_key(Key::Enter), KeyOutcome::None);
        assert!(state.status.contains("plik.txt"), "{}", state.status);
        // Backspace idzie wyżej wewnątrz TUI.
        let parent = dir.parent().unwrap().to_path_buf();
        assert_eq!(state.handle_key(Key::Backspace), KeyOutcome::None);
        assert_eq!(state.cwd, parent);
        // Enter na `..` też idzie wyżej, nie zwraca Cd.
        let mut state = TuiState::new(Vec::new(), dir.clone(), Vec::new());
        state.handle_key(Key::Char('2'));
        assert_eq!(state.handle_key(Key::Enter), KeyOutcome::None);
        assert_eq!(state.cwd, parent);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn jobs_refresh_outcome_and_clamp() {
        let jobs = vec![
            JobRow {
                id: 1,
                pid: 100,
                state: "Running".to_string(),
                command: "sleep 10".to_string(),
            },
            JobRow {
                id: 2,
                pid: 101,
                state: "Stopped (sygnał 20)".to_string(),
                command: "sleep 20".to_string(),
            },
        ];
        let mut state = TuiState::new(Vec::new(), PathBuf::from("/"), jobs);
        state.handle_key(Key::Char('3'));
        state.handle_key(Key::End);
        assert_eq!(state.job_selected, 1);
        assert_eq!(state.handle_key(Key::Char('r')), KeyOutcome::RefreshJobs);
        // Po odświeżeniu lista krótsza: zaznaczenie przycięte.
        state.set_jobs(vec![JobRow {
            id: 1,
            pid: 100,
            state: "Running".to_string(),
            command: "sleep 10".to_string(),
        }]);
        assert_eq!(state.job_selected, 0);
        state.set_jobs(Vec::new());
        assert_eq!(state.job_selected, 0);
        assert_eq!(state.handle_key(Key::Enter), KeyOutcome::None);
    }

    #[test]
    fn escape_decoding() {
        assert_eq!(decode_escape(b"[A"), Some((Key::Up, 2)));
        assert_eq!(decode_escape(b"[B"), Some((Key::Down, 2)));
        assert_eq!(decode_escape(b"[Z"), Some((Key::BackTab, 2)));
        assert_eq!(decode_escape(b"[5~"), Some((Key::PageUp, 3)));
        assert_eq!(decode_escape(b"[6~"), Some((Key::PageDown, 3)));
        assert_eq!(decode_escape(b"[3~"), Some((Key::Delete, 3)));
        assert_eq!(decode_escape(b"[1;5B"), Some((Key::Down, 5)));
        assert_eq!(decode_escape(b"OA"), Some((Key::Up, 2)));
        assert_eq!(decode_escape(b"["), None);
        assert_eq!(decode_escape(b"[5"), None);
        assert_eq!(decode_escape(b""), None);
    }

    #[test]
    fn frame_truncates_and_survives_tiny_terminal() {
        let mut state = state_with_history();
        state.history[0] =
            "bardzo długa komenda z \x1b[31m wstrzyknięciem\ni nową linią".to_string();
        for (width, height) in [
            (80, 24),
            (20, 6),
            (10, 4),
            (5, 3),
            (3, 2),
            (1, 1),
            (0, 0),
            (40, 0),
        ] {
            let frame = build_frame(&state, width, height);
            if width == 0 || height == 0 {
                assert!(frame.is_empty());
                continue;
            }
            let lines: Vec<&str> = frame.split("\r\n").collect();
            assert!(
                lines.len() <= height,
                "{width}x{height}: {} linii",
                lines.len()
            );
            for line in lines {
                let visible = crate::editor::visible_width(line);
                assert_eq!(visible, width, "{width}x{height}: {line:?}");
            }
            // Wstrzyknięty ESC z historii nie przechodzi do klatki
            // (jedyne ESC to nasze style).
            assert!(!frame.contains("\x1b[31m"), "{frame:?}");
        }
        // Zaznaczenie poza oknem przewija listę tak, by było widać.
        let mut state = TuiState::new(
            (0..30).map(|i| format!("komenda-{i}")).collect(),
            PathBuf::from("/"),
            Vec::new(),
        );
        state.handle_key(Key::End);
        let frame = build_frame(&state, 40, 10);
        assert!(frame.contains("komenda-29"), "{frame:?}");
        assert!(!frame.contains("komenda-0 "), "{frame:?}");
    }
}

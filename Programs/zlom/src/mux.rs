//! Wbudowany multiplekser terminala ZLOM (`zlom mux`), w stylu tmux:
//! sesje z panelami, podział poziomy/pionowy, detach/reattach,
//! praca nad wieloma projektami (sesja = katalog projektu).
//!
//! Architektura: daemon sesji (osobny proces `zlom mux-daemon`)
//! trzyma panele na PTY i słucha na sockecie unix
//! `~/.zlom/mux/<nazwa>.sock` (katalog 0700). Klient `mux attach`
//! łączy się, wysyła surowe bajty klawiatury i rysuje klatki
//! od daemona. Detach zamyka klienta, daemon i panele żyją dalej;
//! attach odtwarza widok z siatek paneli.
//!
//! Prefix: Ctrl-B, potem: % podział pionowy, " poziomy, o następny
//! panel, x zamknij panel, d detach, Ctrl-B dosłownie.
//! Okna (jak tmux): c nowe okno, n/p następne/poprzednie okno,
//! 0-9 wybór okna, , zmiana nazwy okna, & zamknij okno.
//! Scrollback: Ctrl-B [ wchodzi w tryb kopiowania/przewijania
//! aktywnego panelu (k/j, strzałki, PgUp/PgDn, g/G, q/Esc wyjście;
//! limit linii: ZLOM_MUX_SCROLLBACK, domyślnie 1000, 0 wyłącza).
//! Kolory: emulator trzyma atrybuty SGR komórki (fg/bg 16/256/RGB,
//! bold/dim/italic/underline/reverse) i odtwarza je w klatce.
//!
//! Wielu klientów naraz na sesję; udostępnianie innemu
//! użytkownikowi: `mux share <nazwa> [--rw]` generuje token,
//! gość `mux attach <nazwa> --guest --token T` jest read-only
//! (wejście odrzucane poza Ctrl-B d), właściciel rozpoznawany
//! po UID socketa (SO_PEERCRED), `mux unshare` cofa. Daemon
//! przeżywa zamknięcie aplikacji klienta (setsid); układ
//! paneli autosave do `<nazwa>.layout.rdza`, odtwarzanie
//! `mux new <nazwa> --restore` (nowe procesy, ten sam układ/cwd).
//! Schowek: zaznaczanie w trybie kopiowania (v, ruch, y) i myszą
//! (przeciąganie), kopiowanie OSC 52 + clipboard.txt, wklejanie
//! Ctrl-B ]. Mysz/dotyk SGR: klik fokus, kółko scroll,
//! przeciąganie separatora zmienia proporcje podziału, klik
//! nazwy okna w pasku statusu przełącza okno, podwójny klik
//! panelu = zoom, szybki swipe pionowy przewija stronę;
//! aplikacja panelu ze zgłoszoną myszą dostaje zdarzenia sama
//! (separator i pasek statusu nadal należą do mux). Ekran
//! alternatywny (1049/47), region przewijania, IL/DL/DCH/ICH,
//! znaki szerokie Unicode (CJK/emoji = 2 komórki).
//!
//! Uczciwe limity wobec tmux: emulator minimalny (znaki łączące
//! pomijane, brak grapheme clusters i reflow przy resize,
//! copy/rename wspólne dla klientów właściciela, rozmiar sesji
//! pod najmniejszego właściciela, restore nie odtwarza procesów
//! ani scrollbacku), tylko Linux/Android (PTY /dev/ptmx).

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::unix::io::AsRawFd;
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};

// Windows: brak socketów unix/PTY w tym wydaniu. Stub pozwala
// skompilować resztę modułu (siatka VT, layout, testy), a run_cli/
// run_daemon_opts zgłaszają jasny błąd przed użyciem socketa.
#[cfg(not(unix))]
mod win_stub {
    use std::io::{Read, Write};
    use std::path::Path;

    pub trait AsRawFd {
        fn as_raw_fd(&self) -> i32;
    }
    impl AsRawFd for std::fs::File {
        fn as_raw_fd(&self) -> i32 {
            -1
        }
    }

    fn unsupported() -> std::io::Error {
        std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "mux: niedostępne na Windows (brak PTY/socketów unix)",
        )
    }

    pub struct UnixStream;
    impl UnixStream {
        pub fn connect<P: AsRef<Path>>(_path: P) -> std::io::Result<UnixStream> {
            Err(unsupported())
        }
        pub fn set_read_timeout(
            &self,
            _timeout: Option<std::time::Duration>,
        ) -> std::io::Result<()> {
            Err(unsupported())
        }
        pub fn set_nonblocking(&self, _nonblocking: bool) -> std::io::Result<()> {
            Err(unsupported())
        }
    }
    impl Read for UnixStream {
        fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
            Err(unsupported())
        }
    }
    impl Write for UnixStream {
        fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
            Err(unsupported())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Err(unsupported())
        }
    }
    impl AsRawFd for UnixStream {
        fn as_raw_fd(&self) -> i32 {
            -1
        }
    }

    pub struct UnixListener;
    impl UnixListener {
        pub fn bind<P: AsRef<Path>>(_path: P) -> std::io::Result<UnixListener> {
            Err(unsupported())
        }
        pub fn set_nonblocking(&self, _nonblocking: bool) -> std::io::Result<()> {
            Err(unsupported())
        }
        pub fn accept(&self) -> std::io::Result<(UnixStream, ())> {
            Err(unsupported())
        }
    }
    impl AsRawFd for UnixListener {
        fn as_raw_fd(&self) -> i32 {
            -1
        }
    }
}
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
#[cfg(not(unix))]
use win_stub::{AsRawFd, UnixListener, UnixStream};

// ---------------------------------------------------------------------------
// Siatka terminala (minimalny emulator VT)
// ---------------------------------------------------------------------------

/// Kolor SGR: indeks palety (0-255, w tym 16 kolorów podstawowych)
/// albo RGB 24-bit (`38;2;r;g;b`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Color {
    Indexed(u8),
    Rgb(u8, u8, u8),
}

/// Atrybuty SGR komórki. `None` = kolor domyślny terminala.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attr {
    pub fg: Option<Color>,
    pub bg: Option<Color>,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub reverse: bool,
}

impl Attr {
    pub fn is_default(&self) -> bool {
        *self == Attr::default()
    }

    /// Sekwencja SGR odtwarzająca atrybuty (od resetu), np. `\x1b[0;1;31m`.
    pub fn to_sgr(self) -> String {
        let mut codes: Vec<String> = vec!["0".to_string()];
        if self.bold {
            codes.push("1".into());
        }
        if self.dim {
            codes.push("2".into());
        }
        if self.italic {
            codes.push("3".into());
        }
        if self.underline {
            codes.push("4".into());
        }
        if self.reverse {
            codes.push("7".into());
        }
        match self.fg {
            Some(Color::Indexed(n)) if n < 8 => codes.push(format!("{}", 30 + n)),
            Some(Color::Indexed(n)) if n < 16 => codes.push(format!("{}", 90 + n - 8)),
            Some(Color::Indexed(n)) => codes.push(format!("38;5;{n}")),
            Some(Color::Rgb(r, g, b)) => codes.push(format!("38;2;{r};{g};{b}")),
            None => {}
        }
        match self.bg {
            Some(Color::Indexed(n)) if n < 8 => codes.push(format!("{}", 40 + n)),
            Some(Color::Indexed(n)) if n < 16 => codes.push(format!("{}", 100 + n - 8)),
            Some(Color::Indexed(n)) => codes.push(format!("48;5;{n}")),
            Some(Color::Rgb(r, g, b)) => codes.push(format!("48;2;{r};{g};{b}")),
            None => {}
        }
        format!("\x1b[{}m", codes.join(";"))
    }
}

/// Komórka siatki: znak + atrybuty SGR w chwili zapisu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub attr: Attr,
}

impl Default for Cell {
    fn default() -> Cell {
        Cell {
            ch: ' ',
            attr: Attr::default(),
        }
    }
}

pub const DEFAULT_SCROLLBACK: usize = 1000;
pub const MAX_SCROLLBACK: usize = 100_000;

pub fn scrollback_limit() -> usize {
    std::env::var("ZLOM_MUX_SCROLLBACK")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .map(|n| n.min(MAX_SCROLLBACK))
        .unwrap_or(DEFAULT_SCROLLBACK)
}

#[derive(Clone)]
pub struct Grid {
    pub cols: usize,
    pub rows: usize,
    pub cells: Vec<Vec<Cell>>,
    pub cx: usize,
    pub cy: usize,
    /// Linie, które wyszły górą ekranu (najstarsza pierwsza).
    pub scrollback: VecDeque<Vec<Cell>>,
    pub scrollback_cap: usize,
    /// Ile linii widok jest cofnięty w scrollback (0 = na żywo).
    pub scroll_offset: usize,
    cur: Attr,
    /// Bufor alternatywny (programy pełnoekranowe): zapisany ekran
    /// główny z kursorem, None = ekran główny aktywny.
    alt_saved: Option<(Vec<Vec<Cell>>, usize, usize)>,
    /// Tryb myszy zgłoszony przez aplikację: 0, 1000, 1002 albo 1003.
    pub mouse_mode: u16,
    pub sgr_mouse: bool,
    pub bracketed_paste: bool,
    pub cursor_visible: bool,
    scroll_top: usize,
    scroll_bottom: usize,
    pending: Vec<u8>,
    escape: Vec<u8>,
    in_escape: bool,
}

impl Grid {
    pub fn new(cols: usize, rows: usize) -> Grid {
        Grid::with_scrollback(cols, rows, scrollback_limit())
    }

    pub fn with_scrollback(cols: usize, rows: usize, cap: usize) -> Grid {
        let (cols, rows) = clamp_mux_size(cols, rows);
        Grid {
            cols,
            rows,
            cells: vec![vec![Cell::default(); cols]; rows],
            cx: 0,
            cy: 0,
            scrollback: VecDeque::new(),
            scrollback_cap: cap.min(MAX_SCROLLBACK),
            scroll_offset: 0,
            cur: Attr::default(),
            alt_saved: None,
            mouse_mode: 0,
            sgr_mouse: false,
            bracketed_paste: false,
            cursor_visible: true,
            scroll_top: 0,
            scroll_bottom: rows - 1,
            pending: Vec::new(),
            escape: Vec::new(),
            in_escape: false,
        }
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        let (cols, rows) = clamp_mux_size(cols, rows);
        // Zwężenie wysokości: nadmiarowe górne linie do scrollbacku,
        // żeby treść nie znikała przy zmniejszeniu terminala.
        if rows < self.rows {
            let excess = self.rows - rows;
            let drained: Vec<Vec<Cell>> = self.cells.drain(..excess).collect();
            for row in drained {
                self.push_scrollback(row);
            }
            self.cy = self.cy.saturating_sub(excess);
        }
        let mut cells = vec![vec![Cell::default(); cols]; rows];
        for y in 0..rows.min(self.cells.len()) {
            for x in 0..cols.min(self.cols) {
                cells[y][x] = self.cells[y][x];
            }
        }
        self.cells = cells;
        self.cols = cols;
        self.rows = rows;
        self.cx = self.cx.min(cols - 1);
        self.cy = self.cy.min(rows - 1);
        self.scroll_top = self.scroll_top.min(rows - 1);
        self.scroll_bottom = rows - 1;
        self.scroll_offset = self.scroll_offset.min(self.scrollback.len());
    }

    fn push_scrollback(&mut self, row: Vec<Cell>) {
        if self.scrollback_cap == 0 {
            return;
        }
        self.scrollback.push_back(row);
        while self.scrollback.len() > self.scrollback_cap {
            self.scrollback.pop_front();
        }
    }

    fn scroll_up(&mut self) {
        let top = self.cells.remove(0);
        self.push_scrollback(top);
        // Widok cofnięty w historię trzyma się tej samej treści:
        // nowe linie przesuwają offset, zamiast zrywać widok na żywo.
        if self.scroll_offset > 0 {
            self.scroll_offset = (self.scroll_offset + 1).min(self.scrollback.len());
        }
        let blank = Cell {
            ch: ' ',
            attr: Attr {
                bg: self.cur.bg,
                ..Attr::default()
            },
        };
        self.cells.push(vec![blank; self.cols]);
    }

    fn newline(&mut self) {
        self.cx = 0;
        if self.cy == self.scroll_bottom {
            self.scroll_region_up(1);
        } else if self.cy + 1 < self.rows {
            self.cy += 1;
        }
    }

    fn scroll_region_up(&mut self, n: usize) {
        for _ in 0..n {
            if self.scroll_top == 0 && self.scroll_bottom + 1 >= self.rows {
                self.scroll_up();
            } else {
                let top = self.cells.remove(self.scroll_top);
                let _ = top;
                let blank = vec![Cell::default(); self.cols];
                self.cells.insert(self.scroll_bottom, blank);
            }
        }
    }

    fn scroll_region_down(&mut self, n: usize) {
        for _ in 0..n {
            self.cells.remove(self.scroll_bottom);
            let blank = vec![Cell::default(); self.cols];
            self.cells.insert(self.scroll_top, blank);
        }
    }

    fn put_char(&mut self, c: char) {
        let width = char_width(c);
        if width == 0 {
            return; // znaki łączące: pomijane (komórka trzyma 1 znak)
        }
        if self.cx + width > self.cols {
            self.newline();
        }
        self.cells[self.cy][self.cx] = Cell {
            ch: c,
            attr: self.cur,
        };
        if width == 2 && self.cx + 1 < self.cols {
            // Komórka kontynuacji szerokiego znaku.
            self.cells[self.cy][self.cx + 1] = Cell {
                ch: '\0',
                attr: self.cur,
            };
        }
        self.cx += width;
    }

    #[allow(dead_code)]
    pub fn alt_active(&self) -> bool {
        self.alt_saved.is_some()
    }

    fn enter_alt(&mut self) {
        if self.alt_saved.is_none() {
            let blank = vec![vec![Cell::default(); self.cols]; self.rows];
            let saved = std::mem::replace(&mut self.cells, blank);
            self.alt_saved = Some((saved, self.cx, self.cy));
            self.cx = 0;
            self.cy = 0;
            self.scroll_offset = 0;
        }
    }

    fn exit_alt(&mut self) {
        if let Some((saved, cx, cy)) = self.alt_saved.take() {
            self.cells = saved;
            self.cx = cx.min(self.cols - 1);
            self.cy = cy.min(self.rows - 1);
            self.resize(self.cols, self.rows);
        }
    }

    /// Tekst zaznaczenia w koordynatach widoku (wiersze view_rows),
    /// końce włącznie, kolejność dowolna.
    pub fn extract_text(&self, x1: usize, y1: usize, x2: usize, y2: usize) -> String {
        let (mut ax, mut ay, mut bx, mut by) = (x1, y1, x2, y2);
        if (ay, ax) > (by, bx) {
            std::mem::swap(&mut ax, &mut bx);
            std::mem::swap(&mut ay, &mut by);
        }
        let rows = self.view_rows();
        let mut lines = Vec::new();
        for (y, row) in rows
            .iter()
            .enumerate()
            .take(by.min(rows.len().saturating_sub(1)) + 1)
            .skip(ay)
        {
            let row = *row;
            let from = if y == ay { ax } else { 0 };
            let to = if y == by {
                bx
            } else {
                row.len().saturating_sub(1)
            };
            let text: String = row
                .iter()
                .skip(from)
                .take(to.saturating_sub(from) + 1)
                .map(|c| c.ch)
                .filter(|c| *c != '\0')
                .collect();
            lines.push(text.trim_end().to_string());
        }
        lines.join("\n")
    }

    /// Przewija widok o `delta` linii (dodatnie = w historię).
    /// Zwraca nowy offset.
    pub fn scroll_view(&mut self, delta: isize) -> usize {
        let max = self.scrollback.len() as isize;
        let next = (self.scroll_offset as isize + delta).clamp(0, max);
        self.scroll_offset = next as usize;
        self.scroll_offset
    }

    pub fn scroll_to_top(&mut self) {
        self.scroll_offset = self.scrollback.len();
    }

    pub fn scroll_to_bottom(&mut self) {
        self.scroll_offset = 0;
    }

    /// Wiersze widoczne przy bieżącym offsecie: okno z
    /// scrollback+ekran, zawsze `rows` wierszy (krótsze wiersze
    /// scrollbacku z innej szerokości dopełniane przy renderze).
    pub fn view_rows(&self) -> Vec<&Vec<Cell>> {
        let total = self.scrollback.len() + self.rows;
        let start = total - self.rows - self.scroll_offset.min(self.scrollback.len());
        (start..start + self.rows)
            .map(|i| {
                if i < self.scrollback.len() {
                    &self.scrollback[i]
                } else {
                    &self.cells[i - self.scrollback.len()]
                }
            })
            .collect()
    }

    /// Atrybuty SGR: `ESC[...m`. Puste parametry = 0 (reset).
    fn apply_sgr(&mut self, nums: &[usize]) {
        let mut i = 0;
        let codes: &[usize] = if nums.is_empty() { &[0] } else { nums };
        while i < codes.len() {
            match codes[i] {
                0 => self.cur = Attr::default(),
                1 => self.cur.bold = true,
                2 => self.cur.dim = true,
                3 => self.cur.italic = true,
                4 => self.cur.underline = true,
                7 => self.cur.reverse = true,
                22 => {
                    self.cur.bold = false;
                    self.cur.dim = false;
                }
                23 => self.cur.italic = false,
                24 => self.cur.underline = false,
                27 => self.cur.reverse = false,
                30..=37 => self.cur.fg = Some(Color::Indexed((codes[i] - 30) as u8)),
                39 => self.cur.fg = None,
                40..=47 => self.cur.bg = Some(Color::Indexed((codes[i] - 40) as u8)),
                49 => self.cur.bg = None,
                90..=97 => self.cur.fg = Some(Color::Indexed((codes[i] - 90 + 8) as u8)),
                100..=107 => self.cur.bg = Some(Color::Indexed((codes[i] - 100 + 8) as u8)),
                38 | 48 => {
                    let is_fg = codes[i] == 38;
                    let color = match codes.get(i + 1) {
                        Some(5) => codes.get(i + 2).map(|n| {
                            i += 2;
                            Color::Indexed((*n).min(255) as u8)
                        }),
                        Some(2) => match (codes.get(i + 2), codes.get(i + 3), codes.get(i + 4)) {
                            (Some(r), Some(g), Some(b)) => {
                                let rgb = Color::Rgb(
                                    (*r).min(255) as u8,
                                    (*g).min(255) as u8,
                                    (*b).min(255) as u8,
                                );
                                i += 4;
                                Some(rgb)
                            }
                            _ => None,
                        },
                        _ => None,
                    };
                    if let Some(color) = color {
                        if is_fg {
                            self.cur.fg = Some(color);
                        } else {
                            self.cur.bg = Some(color);
                        }
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }

    /// Karmi emulator bajtami z PTY.
    pub fn feed(&mut self, bytes: &[u8]) {
        let mut data = std::mem::take(&mut self.pending);
        data.extend_from_slice(bytes);
        let mut i = 0;
        while i < data.len() {
            let byte = data[i];
            if self.in_escape {
                self.escape.push(byte);
                i += 1;
                if self.escape_complete() {
                    let escape = std::mem::take(&mut self.escape);
                    self.in_escape = false;
                    self.handle_escape(&escape);
                } else if self.escape.len() > 64 {
                    self.escape.clear();
                    self.in_escape = false;
                }
                continue;
            }
            match byte {
                0x1b => {
                    self.in_escape = true;
                    self.escape.clear();
                    i += 1;
                }
                b'\n' => {
                    self.newline();
                    i += 1;
                }
                b'\r' => {
                    self.cx = 0;
                    i += 1;
                }
                0x08 => {
                    self.cx = self.cx.saturating_sub(1);
                    i += 1;
                }
                b'\t' => {
                    let next = ((self.cx / 8) + 1) * 8;
                    self.cx = next.min(self.cols - 1);
                    i += 1;
                }
                0x07 | 0x00..=0x06 | 0x0b..=0x1a | 0x1c..=0x1f => {
                    i += 1;
                }
                _ => {
                    // Znak UTF-8 (może być urwany na granicy chunka).
                    let needed = if byte >= 0xf0 {
                        4
                    } else if byte >= 0xe0 {
                        3
                    } else if byte >= 0xc0 {
                        2
                    } else {
                        1
                    };
                    if i + needed > data.len() {
                        break;
                    }
                    match std::str::from_utf8(&data[i..i + needed]) {
                        Ok(text) => {
                            if let Some(c) = text.chars().next() {
                                self.put_char(c);
                            }
                        }
                        Err(_) => self.put_char('?'),
                    }
                    i += needed;
                }
            }
        }
        self.pending = data[i..].to_vec();
    }

    fn escape_complete(&self) -> bool {
        let e = &self.escape;
        if e.is_empty() {
            return false;
        }
        match e[0] {
            b'[' => e.len() >= 2 && (0x40..=0x7e).contains(e.last().unwrap()),
            b']' => e.last() == Some(&0x07) || e.ends_with(&[0x1b, b'\\']),
            b'(' | b')' | b'#' => e.len() >= 2,
            _ => true,
        }
    }

    fn handle_escape(&mut self, escape: &[u8]) {
        if escape.first() != Some(&b'[') || escape.len() < 2 {
            return;
        }
        let final_byte = *escape.last().unwrap();
        // ':' jak ';' — forma SGR 38:5:n / 38:2:r:g:b też działa.
        let params: String = escape[1..escape.len() - 1]
            .iter()
            .filter(|b| b.is_ascii_digit() || **b == b';' || **b == b':')
            .map(|b| if *b == b':' { ';' } else { *b as char })
            .collect();
        let nums: Vec<usize> = params.split(';').map(|p| p.parse().unwrap_or(0)).collect();
        let n = nums.first().copied().unwrap_or(0).max(1);
        // Tryby prywatne DEC: CSI ? ... h/l (alt screen, mysz, kursor).
        if escape.get(1) == Some(&b'?') && matches!(final_byte, b'h' | b'l') {
            let on = final_byte == b'h';
            for mode in &nums {
                match mode {
                    47 | 1047 | 1049 => {
                        if on {
                            self.enter_alt();
                        } else {
                            self.exit_alt();
                        }
                    }
                    25 => self.cursor_visible = on,
                    1000 | 1002 | 1003 => {
                        self.mouse_mode = if on { *mode as u16 } else { 0 };
                    }
                    1006 => self.sgr_mouse = on,
                    2004 => self.bracketed_paste = on,
                    _ => {}
                }
            }
            return;
        }
        match final_byte {
            b'A' => self.cy = self.cy.saturating_sub(n),
            b'B' => self.cy = (self.cy + n).min(self.rows - 1),
            b'C' => self.cx = (self.cx + n).min(self.cols - 1),
            b'D' => self.cx = self.cx.saturating_sub(n),
            b'E' => {
                self.cy = (self.cy + n).min(self.rows - 1);
                self.cx = 0;
            }
            b'F' => {
                self.cy = self.cy.saturating_sub(n);
                self.cx = 0;
            }
            b'G' => self.cx = n.saturating_sub(1).min(self.cols - 1),
            b'H' | b'f' => {
                self.cy = nums
                    .first()
                    .copied()
                    .unwrap_or(1)
                    .saturating_sub(1)
                    .min(self.rows - 1);
                self.cx = nums
                    .get(1)
                    .copied()
                    .unwrap_or(1)
                    .saturating_sub(1)
                    .min(self.cols - 1);
            }
            b'm' => self.apply_sgr(&nums),
            b'J' => {
                let mode = nums.first().copied().unwrap_or(0);
                let blank = Cell {
                    ch: ' ',
                    attr: Attr {
                        bg: self.cur.bg,
                        ..Attr::default()
                    },
                };
                if mode == 2 {
                    self.cells = vec![vec![blank; self.cols]; self.rows];
                } else if mode == 3 {
                    // ED 3: czyszczenie też scrollbacku (jak xterm).
                    self.cells = vec![vec![blank; self.cols]; self.rows];
                    self.scrollback.clear();
                    self.scroll_offset = 0;
                } else if mode == 0 {
                    for x in self.cx..self.cols {
                        self.cells[self.cy][x] = blank;
                    }
                    for y in self.cy + 1..self.rows {
                        self.cells[y] = vec![blank; self.cols];
                    }
                }
            }
            b'K' => {
                let mode = nums.first().copied().unwrap_or(0);
                let blank = Cell {
                    ch: ' ',
                    attr: Attr {
                        bg: self.cur.bg,
                        ..Attr::default()
                    },
                };
                let (from, to) = match mode {
                    1 => (0, self.cx + 1),
                    2 => (0, self.cols),
                    _ => (self.cx, self.cols),
                };
                for x in from..to.min(self.cols) {
                    self.cells[self.cy][x] = blank;
                }
            }
            b'r' => {
                // Region przewijania DECSTBM.
                let top = nums.first().copied().unwrap_or(1).saturating_sub(1);
                let bottom = nums
                    .get(1)
                    .copied()
                    .unwrap_or(self.rows)
                    .saturating_sub(1)
                    .min(self.rows - 1);
                if top < bottom {
                    self.scroll_top = top;
                    self.scroll_bottom = bottom;
                } else {
                    self.scroll_top = 0;
                    self.scroll_bottom = self.rows - 1;
                }
                self.cx = 0;
                self.cy = self.scroll_top;
            }
            b'L' => {
                // Wstaw linie w regionie (IL).
                if self.cy >= self.scroll_top && self.cy <= self.scroll_bottom {
                    for _ in 0..n.min(self.scroll_bottom - self.cy + 1) {
                        self.cells.remove(self.scroll_bottom);
                        self.cells.insert(self.cy, vec![Cell::default(); self.cols]);
                    }
                }
            }
            b'M' => {
                if self.cy >= self.scroll_top && self.cy <= self.scroll_bottom {
                    for _ in 0..n.min(self.scroll_bottom - self.cy + 1) {
                        self.cells.remove(self.cy);
                        self.cells
                            .insert(self.scroll_bottom, vec![Cell::default(); self.cols]);
                    }
                }
            }
            b'P' => {
                // Usuń znaki (DCH).
                let row = &mut self.cells[self.cy];
                for _ in 0..n.min(self.cols - self.cx) {
                    row.remove(self.cx);
                    row.push(Cell::default());
                }
            }
            b'@' => {
                // Wstaw puste znaki (ICH).
                let row = &mut self.cells[self.cy];
                for _ in 0..n.min(self.cols - self.cx) {
                    row.insert(self.cx, Cell::default());
                    row.truncate(self.cols);
                }
            }
            b'X' => {
                for x in self.cx..(self.cx + n).min(self.cols) {
                    self.cells[self.cy][x] = Cell::default();
                }
            }
            b'S' => self.scroll_region_up(n),
            b'T' => self.scroll_region_down(n),
            b'd' => self.cy = n.saturating_sub(1).min(self.rows - 1),
            b'`' | b'a' => self.cx = (self.cx + n).min(self.cols - 1),
            b'e' => self.cy = (self.cy + n).min(self.rows - 1),
            _ => {}
        }
    }

    #[allow(dead_code)]
    pub fn line(&self, y: usize) -> String {
        self.cells
            .get(y)
            .map(|row| {
                row.iter()
                    .map(|c| c.ch)
                    .filter(|c| *c != '\0')
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .unwrap_or_default()
    }

    /// Tekst wiersza widoku (z uwzględnieniem scroll_offset).
    #[allow(dead_code)]
    pub fn view_line(&self, y: usize) -> String {
        self.view_rows()
            .get(y)
            .map(|row| {
                row.iter()
                    .map(|c| c.ch)
                    .filter(|c| *c != '\0')
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .unwrap_or_default()
    }
}

/// Renderuje wiersz komórek do tekstu z sekwencjami SGR: sekwencja
/// tylko przy zmianie atrybutów, reset na końcu, gdy trzeba.
/// Końcowe puste komórki o domyślnych atrybutach są przycinane
/// (puste z tłem zostają — kolorowe tło ma być widoczne).
pub fn render_row(cells: &[Cell]) -> String {
    let mut end = cells.len();
    while end > 0 && cells[end - 1].ch == ' ' && cells[end - 1].attr.is_default() {
        end -= 1;
    }
    let mut out = String::new();
    let mut cur = Attr::default();
    for cell in &cells[..end] {
        if cell.ch == '\0' {
            continue;
        }
        if cell.attr != cur {
            out.push_str(&cell.attr.to_sgr());
            cur = cell.attr;
        }
        out.push(cell.ch);
    }
    if !cur.is_default() {
        out.push_str("\x1b[0m");
    }
    out
}

/// Szerokość znaku w komórkach terminala: 0 łączące, 2 szerokie
/// (CJK, emoji), 1 reszta. Zakresy wg Unicode East Asian Width.
pub fn char_width(c: char) -> usize {
    let cp = c as u32;
    if cp < 0x20 || (0x7f..0xa0).contains(&cp) {
        return 0;
    }
    if (0x300..0x370).contains(&cp) // znaki łączące
        || (0x483..0x48a).contains(&cp)
        || (0x591..0x5c8).contains(&cp)
        || (0x610..0x61b).contains(&cp)
        || (0x64b..0x660).contains(&cp)
        || (0x20d0..0x2100).contains(&cp)
        || (0xfe00..0xfe10).contains(&cp)
        || (0xfe20..0xfe30).contains(&cp)
        || cp == 0x200b
        || cp == 0xfeff
    {
        return 0;
    }
    if (0x1100..0x1160).contains(&cp)
        || (0x2e80..0xa4cf).contains(&cp)
        || (0xac00..0xd7a4).contains(&cp)
        || (0xf900..0xfaff).contains(&cp)
        || (0xfe10..0xfe19).contains(&cp)
        || (0xfe30..0xfe6f).contains(&cp)
        || (0xff00..0xff60).contains(&cp)
        || (0xffe0..0xffe6).contains(&cp)
        || (0x1f300..0x1f650).contains(&cp)
        || (0x1f900..0x1f9ff).contains(&cp)
        || (0x20000..0x3fffd).contains(&cp)
    {
        return 2;
    }
    1
}

pub fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        out.push(TABLE[(b[0] >> 2) as usize] as char);
        out.push(TABLE[(((b[0] & 3) << 4) | (b[1] >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(((b[1] & 15) << 2) | (b[2] >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(b[2] & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Sekwencja OSC 52: ustaw schowek terminala klienta.
pub fn osc52_copy(text: &str) -> String {
    format!("\x1b]52;c;{}\x07", base64_encode(text.as_bytes()))
}

// ---------------------------------------------------------------------------
// Układ paneli (drzewo podziałów)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum Layout {
    Leaf(usize),
    Split {
        vertical: bool,
        /// Procent obszaru (bez separatora) dla gałęzi `a`,
        /// przycinany do 10..=90 przy geometrii i zapisie.
        ratio: u16,
        a: Box<Layout>,
        b: Box<Layout>,
    },
}

/// Domyślna proporcja nowego podziału.
pub const DEFAULT_RATIO: u16 = 50;

pub fn clamp_ratio(ratio: u16) -> u16 {
    ratio.clamp(10, 90)
}

/// Przeciąganie separatora: ścieżka do węzła Split w drzewie
/// układu (false = gałąź a, true = gałąź b) i obszar tego węzła
/// z chwili naciśnięcia (przodkowie się nie zmieniają w trakcie
/// przeciągania, więc obszar zostaje ważny do puszczenia).
#[derive(Clone, Debug, PartialEq)]
struct BorderDrag {
    path: Vec<bool>,
    vertical: bool,
    area: Rect,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

impl Layout {
    pub fn leaves(&self, out: &mut Vec<usize>) {
        match self {
            Layout::Leaf(id) => out.push(*id),
            Layout::Split { a, b, .. } => {
                a.leaves(out);
                b.leaves(out);
            }
        }
    }

    /// Dzieli liść `target` na dwa (nowy panel `new_id`).
    pub fn split(&mut self, target: usize, new_id: usize, vertical: bool) -> bool {
        match self {
            Layout::Leaf(id) if *id == target => {
                *self = Layout::Split {
                    vertical,
                    ratio: DEFAULT_RATIO,
                    a: Box::new(Layout::Leaf(target)),
                    b: Box::new(Layout::Leaf(new_id)),
                };
                true
            }
            Layout::Split { a, b, .. } => {
                a.split(target, new_id, vertical) || b.split(target, new_id, vertical)
            }
            _ => false,
        }
    }

    /// Usuwa liść; zwraca nowy układ (None = brak paneli).
    pub fn remove(self, target: usize) -> Option<Layout> {
        match self {
            Layout::Leaf(id) => {
                if id == target {
                    None
                } else {
                    Some(Layout::Leaf(id))
                }
            }
            Layout::Split {
                vertical,
                ratio,
                a,
                b,
            } => {
                let a = a.remove(target);
                let b = b.remove(target);
                match (a, b) {
                    (Some(a), Some(b)) => Some(Layout::Split {
                        vertical,
                        ratio,
                        a: Box::new(a),
                        b: Box::new(b),
                    }),
                    (Some(only), None) | (None, Some(only)) => Some(only),
                    (None, None) => None,
                }
            }
        }
    }

    /// Kodowanie układu do zapisu: L<n> liść (indeks kolejności),
    /// V50(a,b) podział pionowy, H35(a,b) poziomy; liczba to
    /// procent gałęzi a. Stary zapis bez liczby (V(a,b)) czyta
    /// `decode` jako 50, więc stare pliki układu działają dalej.
    pub fn encode(&self, order: &[usize]) -> String {
        match self {
            Layout::Leaf(id) => format!("L{}", order.iter().position(|x| x == id).unwrap_or(0)),
            Layout::Split {
                vertical,
                ratio,
                a,
                b,
            } => format!(
                "{}{}({},{})",
                if *vertical { "V" } else { "H" },
                clamp_ratio(*ratio),
                a.encode(order),
                b.encode(order)
            ),
        }
    }

    pub fn decode(text: &str, ids: &[usize]) -> Option<Layout> {
        fn parse(chars: &[char], pos: &mut usize, ids: &[usize], depth: usize) -> Option<Layout> {
            if depth > 64 {
                return None;
            }
            match chars.get(*pos)? {
                'L' => {
                    *pos += 1;
                    let start = *pos;
                    while chars.get(*pos).map(|c| c.is_ascii_digit()).unwrap_or(false) {
                        *pos += 1;
                    }
                    let index: usize =
                        chars[start..*pos].iter().collect::<String>().parse().ok()?;
                    Some(Layout::Leaf(*ids.get(index)?))
                }
                kind @ ('V' | 'H') => {
                    let vertical = *kind == 'V';
                    *pos += 1;
                    // Opcjonalny procent: V50(...) nowy zapis,
                    // V(...) stary (domyślnie 50).
                    let start = *pos;
                    while chars.get(*pos).map(|c| c.is_ascii_digit()).unwrap_or(false) {
                        *pos += 1;
                    }
                    let ratio = if *pos > start {
                        let parsed: u16 =
                            chars[start..*pos].iter().collect::<String>().parse().ok()?;
                        clamp_ratio(parsed)
                    } else {
                        DEFAULT_RATIO
                    };
                    if chars.get(*pos) != Some(&'(') {
                        return None;
                    }
                    *pos += 1;
                    let a = parse(chars, pos, ids, depth + 1)?;
                    if chars.get(*pos) != Some(&',') {
                        return None;
                    }
                    *pos += 1;
                    let b = parse(chars, pos, ids, depth + 1)?;
                    if chars.get(*pos) != Some(&')') {
                        return None;
                    }
                    *pos += 1;
                    Some(Layout::Split {
                        vertical,
                        ratio,
                        a: Box::new(a),
                        b: Box::new(b),
                    })
                }
                _ => None,
            }
        }
        let chars: Vec<char> = text.chars().collect();
        let mut pos = 0;
        let layout = parse(&chars, &mut pos, ids, 0)?;
        if pos == chars.len() {
            Some(layout)
        } else {
            None
        }
    }

    /// Długość gałęzi a przy podziale `len` komórek (1 komórka
    /// na separator): procent z `len - 1`, co najmniej 1 komórka
    /// na stronę, gdy jest na to miejsce.
    fn split_a_len(len: usize, ratio: u16) -> usize {
        let usable = len.saturating_sub(1);
        let a = usable * clamp_ratio(ratio) as usize / 100;
        if usable >= 2 {
            a.clamp(1, usable - 1)
        } else {
            a
        }
    }

    /// Obszary gałęzi (a, b) węzła Split w `area`; separator
    /// zajmuje kolumnę/wiersz między nimi.
    fn child_areas(vertical: bool, ratio: u16, area: Rect) -> (Rect, Rect) {
        if vertical {
            let w = Self::split_a_len(area.w, ratio);
            (
                Rect { w, ..area },
                Rect {
                    x: area.x + w + 1,
                    w: area.w.saturating_sub(w + 1),
                    ..area
                },
            )
        } else {
            let h = Self::split_a_len(area.h, ratio);
            (
                Rect { h, ..area },
                Rect {
                    y: area.y + h + 1,
                    h: area.h.saturating_sub(h + 1),
                    ..area
                },
            )
        }
    }

    pub fn rects(&self, area: Rect, out: &mut HashMap<usize, Rect>) {
        match self {
            Layout::Leaf(id) => {
                out.insert(*id, area);
            }
            Layout::Split {
                vertical,
                ratio,
                a,
                b,
            } => {
                let (area_a, area_b) = Self::child_areas(*vertical, *ratio, area);
                a.rects(area_a, out);
                b.rects(area_b, out);
            }
        }
    }

    /// Separator pod punktem (x, y) w `area`: zwraca przeciąganie
    /// z ścieżką do węzła Split, którego separator trafiono.
    /// Separator zewnętrzny wygrywa na przecięciu z wewnętrznym.
    fn border_at(&self, area: Rect, x: usize, y: usize) -> Option<BorderDrag> {
        let Layout::Split {
            vertical,
            ratio,
            a,
            b,
        } = self
        else {
            return None;
        };
        let (area_a, area_b) = Self::child_areas(*vertical, *ratio, area);
        let on_separator = if *vertical {
            x == area_a.x + area_a.w && y >= area.y && y < area.y + area.h
        } else {
            y == area_a.y + area_a.h && x >= area.x && x < area.x + area.w
        };
        if on_separator {
            return Some(BorderDrag {
                path: Vec::new(),
                vertical: *vertical,
                area,
            });
        }
        // Punkt w jednej z gałęzi: szukaj separatora głębiej.
        let (child, child_area, step) =
            if x >= area_a.x && x < area_a.x + area_a.w && y >= area_a.y && y < area_a.y + area_a.h
            {
                (a, area_a, false)
            } else if x >= area_b.x
                && x < area_b.x + area_b.w
                && y >= area_b.y
                && y < area_b.y + area_b.h
            {
                (b, area_b, true)
            } else {
                return None;
            };
        let mut drag = child.border_at(child_area, x, y)?;
        drag.path.insert(0, step);
        Some(drag)
    }

    /// Ustawia ratio węzła Split wskazanego ścieżką z border_at.
    fn set_ratio_at(&mut self, path: &[bool], ratio: u16) -> bool {
        match self {
            Layout::Split {
                ratio: own, a, b, ..
            } => match path.split_first() {
                None => {
                    *own = clamp_ratio(ratio);
                    true
                }
                Some((false, rest)) => a.set_ratio_at(rest, ratio),
                Some((true, rest)) => b.set_ratio_at(rest, ratio),
            },
            Layout::Leaf(_) => false,
        }
    }
}

// ---------------------------------------------------------------------------
// PTY (FFI: /dev/ptmx + ioctl)
// ---------------------------------------------------------------------------

mod ffi {
    use std::os::raw::{c_int, c_void};
    #[cfg(unix)]
    extern "C" {
        pub fn ioctl(fd: c_int, request: usize, arg: *mut c_void) -> c_int;
        pub fn setsid() -> c_int;
        #[link_name = "poll"]
        pub fn poll_ffi(fds: *mut c_void, nfds: u64, timeout: c_int) -> c_int;
    }
    // Windows: te same sygnatury jako stuby (mux i tak zgłasza
    // jasny błąd wcześniej; chodzi o linkowanie bez symboli POSIX).
    #[cfg(not(unix))]
    pub unsafe fn ioctl(_fd: c_int, _request: usize, _arg: *mut c_void) -> c_int {
        -1
    }
    #[cfg(not(unix))]
    pub unsafe fn setsid() -> c_int {
        -1
    }
    #[cfg(not(unix))]
    pub unsafe fn poll_ffi(_fds: *mut c_void, _nfds: u64, _timeout: c_int) -> c_int {
        -1
    }
    #[repr(C)]
    pub struct PollFd {
        pub fd: c_int,
        pub events: i16,
        pub revents: i16,
    }
}

const TIOCGPTN: usize = 0x8004_5430;
const TIOCSPTLCK: usize = 0x4004_5431;
const TIOCSCTTY: usize = 0x540e;
const TIOCSWINSZ: usize = 0x5414;

fn set_winsize(fd: i32, cols: usize, rows: usize) {
    let winsize = [rows as u16, cols as u16, 0u16, 0u16];
    unsafe {
        ffi::ioctl(
            fd,
            TIOCSWINSZ,
            winsize.as_ptr() as *mut std::os::raw::c_void,
        );
    }
}

struct Pane {
    master: std::fs::File,
    child_pid: u32,
    grid: Grid,
    cwd: PathBuf,
}

fn spawn_pane(cwd: &Path, cols: usize, rows: usize, session: &str) -> Result<Pane, String> {
    let master = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/ptmx")
        .map_err(|e| format!("mux: /dev/ptmx: {e}"))?;
    let master_fd = master.as_raw_fd();
    let mut ptn: u32 = 0;
    let unlock: i32 = 0;
    unsafe {
        if ffi::ioctl(master_fd, TIOCGPTN, &mut ptn as *mut u32 as *mut _) != 0
            || ffi::ioctl(master_fd, TIOCSPTLCK, &unlock as *const i32 as *mut _) != 0
        {
            return Err("mux: ioctl PTY nie powiódł się".to_string());
        }
    }
    set_winsize(master_fd, cols, rows);
    let slave_path = format!("/dev/pts/{ptn}");
    let slave = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&slave_path)
        .map_err(|e| format!("mux: {slave_path}: {e}"))?;
    let slave_fd = slave.as_raw_fd();
    let exe = std::env::current_exe().map_err(|e| format!("mux: current_exe: {e}"))?;
    let mut command = Command::new(exe);
    command
        .current_dir(cwd)
        .env("ZLOM_MUX_SESSION", session)
        .env(
            "TERM",
            std::env::var("TERM").unwrap_or_else(|_| "xterm-256color".into()),
        )
        .stdin(Stdio::from(slave.try_clone().map_err(|e| e.to_string())?))
        .stdout(Stdio::from(slave.try_clone().map_err(|e| e.to_string())?))
        .stderr(Stdio::from(slave));
    #[cfg(unix)]
    unsafe {
        use std::os::unix::process::CommandExt;
        command.pre_exec(move || {
            ffi::setsid();
            ffi::ioctl(slave_fd, TIOCSCTTY, std::ptr::null_mut());
            Ok(())
        });
    }
    let child = command
        .spawn()
        .map_err(|e| format!("mux: start panelu: {e}"))?;
    Ok(Pane {
        master,
        child_pid: child.id(),
        grid: Grid::new(cols, rows),
        cwd: cwd.to_path_buf(),
    })
}

// ---------------------------------------------------------------------------
// Sesje: katalog, nazwy, klient
// ---------------------------------------------------------------------------

pub fn session_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("ZLOM_MUX_DIR") {
        return PathBuf::from(dir);
    }
    match crate::os::zlom_dir() {
        Some(dir) => dir.join("mux"),
        None => PathBuf::from(".zlom").join("mux"),
    }
}

pub fn valid_session_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && !name.starts_with('.')
        && !name.contains("..")
}

pub const MAX_MUX_CLIENTS: usize = 32;
pub const MAX_MUX_WINDOWS: usize = 64;
pub const MAX_MUX_PANES: usize = 64;
pub const MAX_MUX_COLS: usize = 1000;
pub const MAX_MUX_ROWS: usize = 500;

pub fn clamp_mux_size(cols: usize, rows: usize) -> (usize, usize) {
    (cols.clamp(1, MAX_MUX_COLS), rows.clamp(1, MAX_MUX_ROWS))
}

fn valid_token(token: &str) -> bool {
    token.len() == 32 && token.chars().all(|c| c.is_ascii_hexdigit())
}

fn owner_only(uid: u32, owner_uid: u32) -> bool {
    uid == owner_uid
}

fn socket_path(name: &str) -> PathBuf {
    session_dir().join(format!("{name}.sock"))
}

fn token_path(name: &str) -> PathBuf {
    session_dir().join(format!("{name}.token"))
}

fn layout_path(name: &str) -> PathBuf {
    session_dir().join(format!("{name}.layout.rdza"))
}

fn clipboard_path() -> PathBuf {
    session_dir().join("clipboard.txt")
}

pub fn read_clipboard() -> String {
    crate::secure_io::read_capped_string(&clipboard_path(), 1024 * 1024).unwrap_or_default()
}

pub fn write_clipboard(text: &str) {
    if ensure_session_dir().is_ok() && text.len() <= 1024 * 1024 {
        let _ = crate::secure_io::write_private_atomic(&clipboard_path(), text.as_bytes(), 0o600);
    }
}

/// Token udostępnienia: losowy hex z /dev/urandom, plik 0600.
/// Format pliku: "<token> guest|rw".
fn generate_token() -> Result<String, String> {
    crate::secure_io::random_hex(16).map_err(|e| format!("brak bezpiecznej losowości: {e}"))
}

fn read_token_file(name: &str) -> Option<(String, bool)> {
    let text = crate::secure_io::read_capped_string(&token_path(name), 256).ok()?;
    let mut parts = text.split_whitespace();
    let token = parts.next()?.to_string();
    if !valid_token(&token) {
        return None;
    }
    let rw = match parts.next() {
        Some("rw") => true,
        Some("guest") | None => false,
        Some(_) => return None,
    };
    if parts.next().is_some() {
        return None;
    }
    Some((token, rw))
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        diff |= (*a.get(i).unwrap_or(&0) ^ *b.get(i).unwrap_or(&0)) as usize;
    }
    diff == 0
}

/// UID procesu po drugiej stronie socketa (SO_PEERCRED, Linux/
/// Android). macOS/Windows: None (mux tam i tak niedostępny).
#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn peer_uid(_stream: &UnixStream) -> Option<u32> {
    None
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn peer_uid(stream: &UnixStream) -> Option<u32> {
    #[repr(C)]
    struct Ucred {
        pid: i32,
        uid: u32,
        gid: u32,
    }
    extern "C" {
        fn getsockopt(
            fd: i32,
            level: i32,
            optname: i32,
            optval: *mut std::os::raw::c_void,
            optlen: *mut u32,
        ) -> i32;
    }
    let mut cred = Ucred {
        pid: 0,
        uid: u32::MAX,
        gid: 0,
    };
    let mut len = std::mem::size_of::<Ucred>() as u32;
    let result = unsafe {
        getsockopt(
            stream.as_raw_fd(),
            1,  // SOL_SOCKET
            17, // SO_PEERCRED
            &mut cred as *mut Ucred as *mut std::os::raw::c_void,
            &mut len,
        )
    };
    if result == 0 {
        Some(cred.uid)
    } else {
        None
    }
}

fn ensure_session_dir() -> Result<PathBuf, String> {
    let dir = session_dir();
    crate::secure_io::ensure_private_dir(&dir)
        .map_err(|e| format!("mux: {}: {e}", dir.display()))?;
    Ok(dir)
}

fn ping(name: &str) -> bool {
    let Ok(mut stream) = UnixStream::connect(socket_path(name)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
    if stream.write_all(b"PING\n").is_err() {
        return false;
    }
    let mut buf = [0u8; 16];
    matches!(stream.read(&mut buf), Ok(n) if n >= 4 && &buf[..4] == b"PONG")
}

pub fn list_sessions() -> Vec<String> {
    let mut names = Vec::new();
    if let Ok(entries) = std::fs::read_dir(session_dir()) {
        for entry in entries.filter_map(|e| e.ok()).take(1024) {
            let file = entry.file_name().to_string_lossy().to_string();
            if let Some(name) = file.strip_suffix(".sock") {
                if !valid_session_name(name) {
                    continue;
                }
                if ping(name) {
                    names.push(name.to_string());
                } else if entry
                    .file_type()
                    .map(|kind| !kind.is_file() && !kind.is_symlink() && !kind.is_dir())
                    .unwrap_or(false)
                {
                    // Usuwamy tylko martwy socket, nie zwykły plik/symlink.
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
    }
    names.sort();
    names
}

fn start_daemon_opts(name: &str, cwd: &Path, restore: bool) -> Result<(), String> {
    ensure_session_dir()?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let log_path = session_dir().join(format!("{name}.log"));
    if std::fs::symlink_metadata(&log_path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err("mux: log sesji jest symlinkiem".to_string());
    }
    let _ = std::fs::remove_file(&log_path);
    let mut log_options = std::fs::OpenOptions::new();
    log_options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        log_options.mode(0o600);
    }
    let log = log_options.open(&log_path).map_err(|e| e.to_string())?;
    let mut command = Command::new(exe);
    command.args(["mux-daemon", name]).arg(cwd);
    if restore {
        command.arg("--restore");
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(log));
    #[cfg(unix)]
    unsafe {
        use std::os::unix::process::CommandExt;
        command.pre_exec(|| {
            ffi::setsid();
            Ok(())
        });
    }
    command.spawn().map_err(|e| format!("mux: daemon: {e}"))?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if ping(name) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(format!(
        "mux: daemon sesji {name} nie wystartował (log: {})",
        log_path.display()
    ))
}

fn attach(name: &str) -> i32 {
    attach_opts(name, None, false)
}

fn attach_opts(name: &str, token: Option<&str>, guest: bool) -> i32 {
    if !valid_session_name(name) {
        eprintln!("zlom mux: zła nazwa sesji: {name}");
        return 2;
    }
    if token.is_some_and(|token| !valid_token(token)) {
        eprintln!("zlom mux: nieprawidłowy token");
        return 2;
    }
    let mut stream = match UnixStream::connect(socket_path(name)) {
        Ok(stream) => stream,
        Err(e) => {
            eprintln!("zlom mux: sesja {name}: {e} (mux list pokazuje sesje)");
            return 1;
        }
    };
    let (cols, rows) = clamp_mux_size(
        crate::sys::terminal_width(1).unwrap_or(80),
        terminal_height().unwrap_or(24),
    );
    let hello = format!(
        "ATTACH {cols} {rows} {} {}\n",
        token.unwrap_or("-"),
        if guest { "guest" } else { "owner" }
    );
    if stream.write_all(hello.as_bytes()).is_err() {
        eprintln!("zlom mux: daemon nie odpowiada");
        return 1;
    }
    let _guard = crate::sys::TermiosGuard::raw(0);
    // Ekran alternatywny klienta + mysz SGR + bracketed paste.
    print!("\x1b[?1049h\x1b[H\x1b[2J\x1b[?1000h\x1b[?1002h\x1b[?1006h\x1b[?2004h");
    let _ = std::io::stdout().flush();
    let mut last_size = (cols, rows);
    let mut stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    let result = loop {
        let mut fds = [
            ffi::PollFd {
                fd: 0,
                events: 1,
                revents: 0,
            },
            ffi::PollFd {
                fd: stream.as_raw_fd(),
                events: 1,
                revents: 0,
            },
        ];
        let ready = unsafe { ffi::poll_ffi(fds.as_mut_ptr() as *mut std::os::raw::c_void, 2, 200) };
        if ready < 0 {
            break 1;
        }
        // Resize: klient melduje nowy rozmiar daemonowi.
        let size = clamp_mux_size(
            crate::sys::terminal_width(1).unwrap_or(last_size.0),
            terminal_height().unwrap_or(last_size.1),
        );
        if size != last_size {
            last_size = size;
            let _ = stream.write_all(format!("\0RESIZE {} {}\n", size.0, size.1).as_bytes());
        }
        if fds[0].revents & 1 != 0 {
            let mut buf = [0u8; 4096];
            match stdin.read(&mut buf) {
                Ok(0) | Err(_) => break 0,
                Ok(n) => {
                    if stream.write_all(&buf[..n]).is_err() {
                        break 0;
                    }
                }
            }
        }
        if fds[1].revents & 1 != 0 {
            let mut buf = [0u8; 16384];
            match stream.read(&mut buf) {
                Ok(0) | Err(_) => break 0,
                Ok(n) => {
                    let _ = stdout.write_all(&buf[..n]);
                    let _ = stdout.flush();
                }
            }
        }
        if fds[1].revents & 0x10 != 0 {
            break 0;
        }
    };
    print!("\x1b[?1000l\x1b[?1002l\x1b[?1006l\x1b[?2004l\x1b[?25h\x1b[0m\x1b[?1049l");
    let _ = std::io::stdout().flush();
    println!("[mux: odłączono od sesji {name}; mux attach {name} wraca]");
    result
}

fn terminal_height() -> Option<usize> {
    let mut winsize = [0u16; 4];
    let result =
        unsafe { ffi::ioctl(1, 0x5413, winsize.as_mut_ptr() as *mut std::os::raw::c_void) };
    if result == 0 && winsize[0] > 0 {
        Some(winsize[0] as usize)
    } else {
        None
    }
}

/// Pyta daemona o listę okien sesji (protokół: WINDOWS -> linie).
fn query_windows(name: &str) -> Result<String, String> {
    let text = query_daemon(name, "WINDOWS")?;
    if text.is_empty() {
        return Err("daemon nie zwrócił okien".to_string());
    }
    Ok(text)
}

fn query_daemon(name: &str, command: &str) -> Result<String, String> {
    if !valid_session_name(name) {
        return Err("zła nazwa sesji".to_string());
    }
    if command.contains(['\n', '\r', '\0']) {
        return Err("nieprawidłowa komenda protokołu mux".to_string());
    }
    let mut stream = UnixStream::connect(socket_path(name)).map_err(|e| e.to_string())?;
    stream
        .write_all(format!("{command}\n").as_bytes())
        .map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut bytes = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("daemon nie odpowiada (timeout)".to_string());
        }
        let _ = stream.set_read_timeout(Some(remaining));
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if bytes.len().saturating_add(n) > 64 * 1024 {
                    return Err("odpowiedź daemona przekracza limit".to_string());
                }
                bytes.extend_from_slice(&buf[..n]);
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(String::from_utf8_lossy(&bytes).to_string())
}

/// CLI `zlom mux ...` i builtin `mux ...`.
pub fn run_cli(args: &[String]) -> i32 {
    if !crate::os::capabilities().mux {
        eprintln!(
            "{}",
            crate::os::unsupported_message("mux (PTY + socket unix)")
        );
        return 1;
    }
    let usage = "użycie: mux new <nazwa> [katalog] [-d] [--restore] | mux attach <nazwa> [--guest] [--token T] | mux list | mux windows <nazwa> | mux clients <nazwa> | mux share <nazwa> [--rw] | mux unshare <nazwa> | mux save-layout <nazwa> | mux layout <nazwa> | mux clipboard | mux new-window <nazwa> [katalog] | mux detach | mux kill <nazwa>\n  w sesji: Ctrl-B % pionowy, Ctrl-B \" poziomy, Ctrl-B o następny panel, Ctrl-B x zamknij panel, Ctrl-B d detach\n  okna: Ctrl-B c nowe, n/p następne/poprzednie, 0-9 wybór, , nazwa, & zamknij okno, l poprzednie, </> przesuń okno\n  scrollback: Ctrl-B [ tryb kopiowania (k/j/h/l, v zaznacz, y kopiuj OSC52, PgUp/PgDn, g/G, q wyjście), Ctrl-B ] wklej, mysz: klik fokus, kółko scroll, przeciąganie zaznacza";
    if matches!(
        args.first().map(|s| s.as_str()),
        Some(
            "attach"
                | "a"
                | "windows"
                | "w"
                | "share"
                | "unshare"
                | "clients"
                | "save-layout"
                | "layout"
                | "new-window"
                | "kill"
        )
    ) {
        if let Some(name) = args.get(1) {
            if !valid_session_name(name) {
                eprintln!("zlom mux: zła nazwa sesji: {name}");
                return 2;
            }
        }
    }
    match args.first().map(|s| s.as_str()) {
        Some("new") => {
            let Some(name) = args.get(1) else {
                eprintln!("{usage}");
                return 2;
            };
            if !valid_session_name(name) {
                eprintln!("zlom mux: zła nazwa sesji: {name}");
                return 2;
            }
            if ping(name) {
                eprintln!("zlom mux: sesja {name} już istnieje (mux attach {name})");
                return 1;
            }
            let detached = args.iter().any(|a| a == "-d" || a == "--detach");
            let cwd = args
                .get(2)
                .filter(|a| !a.starts_with('-'))
                .map(PathBuf::from)
                .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
            let cwd = std::fs::canonicalize(&cwd).unwrap_or(cwd);
            match start_daemon_opts(name, &cwd, args.iter().any(|a| a == "--restore")) {
                Ok(()) => {
                    println!("mux: sesja {name} ({})", cwd.display());
                    if detached {
                        0
                    } else {
                        attach(name)
                    }
                }
                Err(e) => {
                    eprintln!("zlom {e}");
                    1
                }
            }
        }
        Some("attach") | Some("a") => match args.get(1) {
            Some(name) => {
                let guest = args.iter().any(|a| a == "--guest" || a == "-r");
                let token = args
                    .iter()
                    .position(|a| a == "--token")
                    .and_then(|i| args.get(i + 1))
                    .map(|s| s.as_str());
                attach_opts(name, token, guest)
            }
            None => {
                eprintln!("{usage}");
                2
            }
        },
        Some("list") | Some("ls") => {
            let sessions = list_sessions();
            if sessions.is_empty() {
                println!("mux: brak sesji (mux new <nazwa> [katalog])");
            }
            for name in sessions {
                println!("{name}");
            }
            0
        }
        Some("windows") | Some("w") => match args.get(1) {
            Some(name) => match query_windows(name) {
                Ok(text) => {
                    print!("{text}");
                    0
                }
                Err(e) => {
                    eprintln!("zlom mux: sesja {name}: {e}");
                    1
                }
            },
            None => {
                eprintln!("{usage}");
                2
            }
        },
        Some("detach") | Some("d") => {
            println!("mux: detach działa w sesji: Ctrl-B d");
            0
        }
        Some("share") => match args.get(1) {
            Some(name) if ping(name) => {
                let rw = args.iter().any(|a| a == "--rw");
                let token = match generate_token() {
                    Ok(token) => token,
                    Err(e) => {
                        eprintln!("zlom mux: token: {e}");
                        return 1;
                    }
                };
                let path = token_path(name);
                match crate::secure_io::write_private_atomic(
                    &path,
                    format!("{token} {}\n", if rw { "rw" } else { "guest" }).as_bytes(),
                    0o600,
                ) {
                    Ok(()) => {
                        #[cfg(unix)]
                        {
                            use std::os::unix::fs::PermissionsExt;
                            // Inny użytkownik musi dojść do socketa:
                            // katalog 0711, socket 0666, token chroni dostęp.
                            let _ = std::fs::set_permissions(
                                session_dir(),
                                std::fs::Permissions::from_mode(0o711),
                            );
                            let _ = std::fs::set_permissions(
                                socket_path(name),
                                std::fs::Permissions::from_mode(0o666),
                            );
                        }
                        println!(
                            "mux: sesja {name} udostępniona ({})",
                            if rw {
                                "pełny dostęp"
                            } else {
                                "gość read-only"
                            }
                        );
                        println!("mux attach {name} --guest --token {token}");
                        0
                    }
                    Err(e) => {
                        eprintln!("zlom mux: token: {e}");
                        1
                    }
                }
            }
            Some(name) => {
                eprintln!("zlom mux: brak sesji {name}");
                1
            }
            None => {
                eprintln!("{usage}");
                2
            }
        },
        Some("unshare") => match args.get(1) {
            Some(name) => {
                let _ = std::fs::remove_file(token_path(name));
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(
                        session_dir(),
                        std::fs::Permissions::from_mode(0o700),
                    );
                    let _ = std::fs::set_permissions(
                        socket_path(name),
                        std::fs::Permissions::from_mode(0o600),
                    );
                }
                println!("mux: sesja {name} nie jest już udostępniona");
                0
            }
            None => {
                eprintln!("{usage}");
                2
            }
        },
        Some("clients") => match args.get(1) {
            Some(name) => match query_daemon(name, "CLIENTS") {
                Ok(text) => {
                    print!("{text}");
                    0
                }
                Err(e) => {
                    eprintln!("zlom mux: sesja {name}: {e}");
                    1
                }
            },
            None => {
                eprintln!("{usage}");
                2
            }
        },
        Some("save-layout") => match args.get(1) {
            Some(name) => match query_daemon(name, "SAVE_LAYOUT") {
                Ok(text) => {
                    print!("{text}");
                    0
                }
                Err(e) => {
                    eprintln!("zlom mux: sesja {name}: {e}");
                    1
                }
            },
            None => {
                eprintln!("{usage}");
                2
            }
        },
        Some("layout") => match args.get(1) {
            Some(name) => {
                match crate::secure_io::read_capped_string(&layout_path(name), 256 * 1024) {
                    Ok(text) => {
                        print!("{}", crate::secure_io::sanitize_display(&text));
                        0
                    }
                    Err(e) => {
                        eprintln!("zlom mux: układ {name}: {e}");
                        1
                    }
                }
            }
            None => {
                eprintln!("{usage}");
                2
            }
        },
        Some("clipboard") => {
            print!("{}", crate::secure_io::sanitize_display(&read_clipboard()));
            0
        }
        Some("new-window") => match args.get(1) {
            Some(name) => {
                let cwd = args.get(2).cloned().unwrap_or_default();
                if cwd.chars().any(|c| c.is_control() || c.is_whitespace()) {
                    eprintln!("zlom mux: katalog ze znakami sterującymi/białymi nie jest obsługiwany w protokole");
                    return 2;
                }
                match query_daemon(name, &format!("NEW_WINDOW {cwd}")) {
                    Ok(text) => {
                        print!("{text}");
                        0
                    }
                    Err(e) => {
                        eprintln!("zlom mux: sesja {name}: {e}");
                        1
                    }
                }
            }
            None => {
                eprintln!("{usage}");
                2
            }
        },
        Some("kill") => match args.get(1) {
            Some(name) => {
                if let Ok(mut stream) = UnixStream::connect(socket_path(name)) {
                    let _ = stream.write_all(b"KILL\n");
                    println!("mux: sesja {name} zakończona");
                    0
                } else {
                    eprintln!("zlom mux: brak sesji {name}");
                    1
                }
            }
            None => {
                eprintln!("{usage}");
                2
            }
        },
        Some("--help") | Some("-h") | Some("help") | None => {
            println!("{usage}");
            0
        }
        Some(other) => {
            eprintln!("zlom mux: nieznana komenda {other}\n{usage}");
            2
        }
    }
}

// ---------------------------------------------------------------------------
// Daemon sesji
// ---------------------------------------------------------------------------

/// Okno multipleksera (jak tmux): własny układ paneli i aktywny
/// panel; panele wszystkich okien żyją w `Session::panes`.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub name: String,
    pub layout: Option<Layout>,
    pub active: usize,
}

impl Window {
    pub fn leaves(&self) -> Vec<usize> {
        let mut out = Vec::new();
        if let Some(layout) = &self.layout {
            layout.leaves(&mut out);
        }
        out
    }
}

/// Następny indeks okna przy kroku +/-1 (zawijanie jak tmux n/p).
pub fn window_step(current: usize, len: usize, delta: isize) -> usize {
    if len == 0 {
        return 0;
    }
    (current as isize + delta).rem_euclid(len as isize) as usize
}

struct Session {
    name: String,
    panes: HashMap<usize, Pane>,
    windows: Vec<Window>,
    active_window: usize,
    last_window: usize,
    next_id: usize,
    cols: usize,
    rows: usize,
    prefix_pending: bool,
    /// Tryb kopiowania/przewijania aktywnego panelu (Ctrl-B [).
    copy_mode: bool,
    /// Sekwencja ESC zbierana w trybie kopiowania (strzałki/PgUp).
    copy_esc: Vec<u8>,
    /// Bufor zmiany nazwy okna (Ctrl-B ,), None = tryb wyłączony.
    rename: Option<Vec<u8>>,
    dirty: bool,
    /// Kursor trybu kopiowania w koordynatach ekranu (x, y).
    copy_cursor: (usize, usize),
    /// Zaznaczenie: (start, koniec) w koordynatach ekranu.
    selection: Option<((usize, usize), (usize, usize))>,
    /// Tekst do wysłania klientom jako OSC 52 przy następnej klatce.
    clipboard_pending: Option<String>,
    /// Ostatnio zapisany układ (autosave przy zmianie).
    saved_layout: String,
    /// Aktywne przeciąganie separatora paneli, jeśli trwa.
    border_drag: Option<BorderDrag>,
    /// Naciśnięcie lewego przycisku w panelu (zaznaczanie,
    /// swipe, forwarding do aplikacji panelu).
    mouse_down: Option<MouseDown>,
    /// Rozpoznawanie gestów dotyku/myszy (tap, double-tap, swipe).
    gestures: crate::mouse::GestureTracker,
    /// Zoom aktywnego panelu na cały obszar (podwójny klik);
    /// wychodzi przy zmianie okna i podziale panelu.
    zoomed: bool,
}

/// Stan naciśnięcia w panelu do czasu puszczenia przycisku.
struct MouseDown {
    pane: usize,
    /// Aplikacja panelu ma własną mysz: zdarzenia idą do niej,
    /// bez zaznaczania/swipe/zoom po stronie mux.
    app_mouse: bool,
    started_ms: u64,
}

/// Czas w ms do gestów (testy: zdarzenia pod rząd są
/// szybkie, jak prawdziwy double-tap/swipe).
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl Session {
    fn window(&self) -> Option<&Window> {
        self.windows.get(self.active_window)
    }

    fn active_pane(&self) -> Option<usize> {
        self.window().map(|w| w.active)
    }

    /// Obszar paneli: cały ekran bez wiersza statusu.
    fn pane_area(&self) -> Rect {
        Rect {
            x: 0,
            y: 0,
            w: self.cols,
            h: self.rows.saturating_sub(1),
        }
    }

    fn rects(&self) -> HashMap<usize, Rect> {
        let mut out = HashMap::new();
        if self.zoomed {
            // Zoom: tylko aktywny panel, na cały obszar.
            if let Some(id) = self.active_pane() {
                out.insert(id, self.pane_area());
            }
            return out;
        }
        if let Some(layout) = self.window().and_then(|w| w.layout.as_ref()) {
            layout.rects(self.pane_area(), &mut out);
        }
        out
    }

    fn resize_panes(&mut self) {
        // Panele wszystkich okien dostają rozmiar swojego układu,
        // żeby po przełączeniu okna proces miał poprawny winsize.
        // W zoomie aktywny panel dostaje cały obszar, a pozostałe
        // panele bieżącego okna zachowują rozmiar z układu.
        let area = self.pane_area();
        let mut all = HashMap::new();
        for (index, window) in self.windows.iter().enumerate() {
            if self.zoomed && index == self.active_window {
                all.insert(window.active, area);
            } else if let Some(layout) = &window.layout {
                layout.rects(area, &mut all);
            }
        }
        for (id, rect) in all {
            if let Some(pane) = self.panes.get_mut(&id) {
                pane.grid.resize(rect.w, rect.h);
                set_winsize(pane.master.as_raw_fd(), rect.w, rect.h);
            }
        }
        self.dirty = true;
    }

    fn spawn(&mut self, cwd: &Path) -> Option<usize> {
        if self.panes.len() >= MAX_MUX_PANES {
            eprintln!("mux daemon: limit paneli ({MAX_MUX_PANES})");
            return None;
        }
        let id = self.next_id;
        match spawn_pane(cwd, self.cols, self.rows.saturating_sub(1), &self.name) {
            Ok(pane) => {
                self.next_id += 1;
                self.panes.insert(id, pane);
                Some(id)
            }
            Err(e) => {
                eprintln!("mux daemon: {e}");
                None
            }
        }
    }

    fn active_cwd(&self) -> PathBuf {
        self.active_pane()
            .and_then(|id| self.panes.get(&id))
            .map(|p| p.cwd.clone())
            .unwrap_or_else(|| PathBuf::from("."))
    }

    /// Podział aktywnego panelu bieżącego okna (Ctrl-B % / ").
    fn add_pane(&mut self, vertical: bool) {
        if self.windows.is_empty() {
            self.new_window(None);
            return;
        }
        let cwd = self.active_cwd();
        let Some(id) = self.spawn(&cwd) else { return };
        let window = &mut self.windows[self.active_window];
        match &mut window.layout {
            Some(layout) => {
                layout.split(window.active, id, vertical);
            }
            None => window.layout = Some(Layout::Leaf(id)),
        }
        window.active = id;
        self.zoomed = false;
        self.border_drag = None;
        self.mouse_down = None;
        self.resize_panes();
    }

    /// Nowe okno z jednym panelem (Ctrl-B c).
    fn new_window(&mut self, cwd: Option<PathBuf>) {
        if self.windows.len() >= MAX_MUX_WINDOWS {
            eprintln!("mux daemon: limit okien ({MAX_MUX_WINDOWS})");
            return;
        }
        let cwd = cwd.unwrap_or_else(|| self.active_cwd());
        let Some(id) = self.spawn(&cwd) else { return };
        self.last_window = self.active_window;
        self.windows.push(Window {
            name: "zlom".to_string(),
            layout: Some(Layout::Leaf(id)),
            active: id,
        });
        self.active_window = self.windows.len() - 1;
        self.copy_mode = false;
        self.zoomed = false;
        self.border_drag = None;
        self.mouse_down = None;
        self.resize_panes();
    }

    fn select_window(&mut self, index: usize) {
        if index < self.windows.len() && index != self.active_window {
            self.last_window = self.active_window;
            self.active_window = index;
            self.copy_mode = false;
            self.zoomed = false;
            self.border_drag = None;
            self.mouse_down = None;
            self.resize_panes();
        }
    }

    fn close_pane(&mut self, id: usize) {
        if let Some(pane) = self.panes.remove(&id) {
            crate::sys::kill(pane.child_pid as i32, 1).ok();
        }
        for window in &mut self.windows {
            if let Some(layout) = window.layout.take() {
                window.layout = layout.remove(id);
            }
            if window.active == id {
                window.active = window.leaves().first().copied().unwrap_or(0);
            }
        }
        // Puste okna znikają; indeksy aktywnego/poprzedniego w zakresie.
        self.windows.retain(|w| w.layout.is_some());
        if self.active_window >= self.windows.len() {
            self.active_window = self.windows.len().saturating_sub(1);
        }
        if self.last_window >= self.windows.len() {
            self.last_window = self.active_window;
        }
        self.copy_mode = false;
        self.zoomed = false;
        self.border_drag = None;
        self.mouse_down = None;
        self.resize_panes();
    }

    /// Zamknięcie całego bieżącego okna (Ctrl-B &).
    fn close_window(&mut self) {
        let Some(window) = self.window().cloned() else {
            return;
        };
        for id in window.leaves() {
            if let Some(pane) = self.panes.remove(&id) {
                crate::sys::kill(pane.child_pid as i32, 1).ok();
            }
        }
        self.windows.remove(self.active_window);
        if self.active_window >= self.windows.len() {
            self.active_window = self.windows.len().saturating_sub(1);
        }
        self.last_window = self.active_window;
        self.copy_mode = false;
        self.zoomed = false;
        self.border_drag = None;
        self.mouse_down = None;
        self.resize_panes();
    }

    /// Lista okien do protokołu daemona (`mux windows <sesja>`).
    fn windows_text(&self) -> String {
        let mut out = String::new();
        for (i, window) in self.windows.iter().enumerate() {
            out.push_str(&format!(
                "{}: {}{} panele={} aktywny={}\n",
                i,
                window.name,
                if i == self.active_window { "*" } else { "" },
                window.leaves().len(),
                window.active
            ));
        }
        out
    }

    /// Początek paska statusu przed segmentami okien:
    /// ` mux:NAZWA ` (frame i kliknięcie liczą od tego samego).
    fn status_prefix(&self) -> String {
        format!(" mux:{} ", self.name)
    }

    /// Segmenty okien paska statusu: `0:win 1:win* 2:win-`
    /// (* aktywne, - poprzednie), rozdzielane jedną spacją.
    fn status_windows(&self) -> Vec<String> {
        self.windows
            .iter()
            .enumerate()
            .map(|(i, w)| {
                format!(
                    "{}:{}{}",
                    i,
                    w.name,
                    if i == self.active_window {
                        "*"
                    } else if i == self.last_window && self.windows.len() > 1 {
                        "-"
                    } else {
                        ""
                    }
                )
            })
            .collect()
    }

    /// Okno pod kolumną `x` (0-based) paska statusu, jeśli klik
    /// trafia w segment `i:nazwa`; spacje między segmentami i
    /// reszta paska zwracają None. Szerokości liczone w znakach,
    /// jak przycinanie statusu w frame().
    fn status_window_at(&self, x: usize) -> Option<usize> {
        if self.rename.is_some() {
            return None;
        }
        let mut pos = self.status_prefix().chars().count();
        for (i, segment) in self.status_windows().iter().enumerate() {
            let width = segment.chars().count();
            if x >= pos && x < pos + width {
                return Some(i);
            }
            pos += width + 1; // segment + spacja rozdzielająca
        }
        None
    }

    #[allow(clippy::needless_range_loop)] // indeksy prostokatow paneli na siatce ekranu
    fn frame(&self) -> String {
        let rects = self.rects();
        let mut screen = vec![vec![Cell::default(); self.cols]; self.rows];
        for (id, rect) in &rects {
            if let Some(pane) = self.panes.get(id) {
                // Widok panelu z uwzględnieniem scrollbacku.
                for (y, row) in pane.grid.view_rows().iter().enumerate().take(rect.h) {
                    for x in 0..rect.w {
                        if let Some(cell) = row.get(x) {
                            if rect.y + y < self.rows && rect.x + x < self.cols {
                                screen[rect.y + y][rect.x + x] = *cell;
                            }
                        }
                    }
                }
            }
        }
        // Separatory paneli.
        if rects.len() > 1 {
            let sep = Attr {
                dim: true,
                ..Attr::default()
            };
            for rect in rects.values() {
                if rect.x > 0 {
                    for y in rect.y..(rect.y + rect.h).min(self.rows) {
                        screen[y][rect.x - 1] = Cell {
                            ch: '│', attr: sep
                        };
                    }
                }
                if rect.y > 0 {
                    for x in rect.x..(rect.x + rect.w).min(self.cols) {
                        screen[rect.y - 1][x] = Cell {
                            ch: '─', attr: sep
                        };
                    }
                }
            }
        }
        // Zaznaczenie: odwrócone wideo na komórkach zakresu.
        if let Some(((ax, ay), (bx, by))) = self.selection {
            let (mut sx, mut sy, mut ex, mut ey) = (ax, ay, bx, by);
            if (sy, sx) > (ey, ex) {
                std::mem::swap(&mut sx, &mut ex);
                std::mem::swap(&mut sy, &mut ey);
            }
            for y in sy..=ey.min(self.rows.saturating_sub(2)) {
                let from = if y == sy { sx } else { 0 };
                let to = if y == ey { ex } else { self.cols - 1 };
                for x in from..=to.min(self.cols - 1) {
                    screen[y][x].attr.reverse = !screen[y][x].attr.reverse;
                }
            }
        }
        let mut out = String::new();
        if let Some(text) = &self.clipboard_pending {
            out.push_str(&osc52_copy(text));
        }
        out.push_str("\x1b[H");
        for y in 0..self.rows.saturating_sub(1) {
            out.push_str(&format!(
                "\x1b[{};1H{}\x1b[K",
                y + 1,
                render_row(&screen[y])
            ));
        }
        let windows = self.status_windows();
        let zoom = if self.zoomed { " [zoom]" } else { "" };
        let active = self.active_pane().unwrap_or(0);
        let scroll = self
            .active_pane()
            .and_then(|id| self.panes.get(&id))
            .map(|p| (p.grid.scroll_offset, p.grid.scrollback.len()))
            .unwrap_or((0, 0));
        let status = if let Some(buf) = &self.rename {
            format!(
                " nazwa okna: {}_ (Enter=ok, Esc=anuluj) ",
                String::from_utf8_lossy(buf)
            )
        } else if self.copy_mode {
            format!(
                "{} {}{} [copy -{}/{}] k/j PgUp/PgDn g/G q=wyjście ",
                self.status_prefix().trim_end(),
                windows.join(" "),
                zoom,
                scroll.0,
                scroll.1
            )
        } else {
            format!(
                "{} {}{} panele:{} aktywny:{}  Ctrl-B c okno, n/p, %/\" podział, [ scroll, d detach ",
                self.status_prefix().trim_end(),
                windows.join(" "),
                zoom,
                self.window().map(|w| w.leaves().len()).unwrap_or(0),
                active
            )
        };
        // Pasek statusu: atom One Dark albo odwrócone wideo.
        let (status_open, status_close) = crate::theme::mux_status_style(
            crate::theme::env_atom(),
            crate::theme::env_color_mode(),
        );
        out.push_str(&format!(
            "\x1b[{};1H{status_open}{}{status_close}\x1b[K",
            self.rows,
            status.chars().take(self.cols).collect::<String>()
        ));
        // Kursor: ukryty w trybie kopiowania / przy cofniętym widoku.
        if self.copy_mode {
            out.push_str(&format!(
                "\x1b[?25h\x1b[{};{}H",
                self.copy_cursor.1 + 1,
                self.copy_cursor.0 + 1
            ));
        } else if scroll.0 > 0 {
            out.push_str("\x1b[?25l");
        } else if let Some(id) = self.active_pane() {
            if let (Some(rect), Some(pane)) = (rects.get(&id), self.panes.get(&id)) {
                out.push_str(&format!(
                    "\x1b[?25h\x1b[{};{}H",
                    rect.y + pane.grid.cy + 1,
                    rect.x + pane.grid.cx + 1
                ));
            }
        }
        out
    }

    fn active_grid(&mut self) -> Option<&mut Grid> {
        let id = self.active_pane()?;
        self.panes.get_mut(&id).map(|p| &mut p.grid)
    }

    /// Bajt w trybie kopiowania: przewijanie, bez wysyłki do panelu.
    fn copy_byte(&mut self, byte: u8) {
        let page = self.rows.saturating_sub(2).max(1) as isize;
        let half = (self.rows.saturating_sub(1) / 2).max(1) as isize;
        // Sekwencje ESC [ A/B (strzałki) i ESC [ 5~/6~ (PgUp/PgDn).
        if !self.copy_esc.is_empty() || byte == 0x1b {
            self.copy_esc.push(byte);
            let esc = self.copy_esc.clone();
            let done = match esc.as_slice() {
                [0x1b] => false,
                [0x1b, b'['] => false,
                [0x1b, b'[', b'A'] => {
                    if let Some(g) = self.active_grid() {
                        g.scroll_view(1);
                    }
                    true
                }
                [0x1b, b'[', b'B'] => {
                    if let Some(g) = self.active_grid() {
                        g.scroll_view(-1);
                    }
                    true
                }
                [0x1b, b'[', b'5', b'~'] => {
                    if let Some(g) = self.active_grid() {
                        g.scroll_view(page);
                    }
                    true
                }
                [0x1b, b'[', b'6', b'~'] => {
                    if let Some(g) = self.active_grid() {
                        g.scroll_view(-page);
                    }
                    true
                }
                [0x1b, b'[', ..] if esc.len() >= 4 => true,
                [0x1b, _] => {
                    // Sam Esc (i następny bajt) kończy tryb kopiowania.
                    self.exit_copy();
                    true
                }
                _ => true,
            };
            if done {
                self.copy_esc.clear();
            }
            self.dirty = true;
            return;
        }
        match byte {
            b'q' => self.exit_copy(),
            b'h' => {
                self.copy_cursor.0 = self.copy_cursor.0.saturating_sub(1);
                self.update_selection();
            }
            b'l' => {
                self.copy_cursor.0 = (self.copy_cursor.0 + 1).min(self.cols - 1);
                self.update_selection();
            }
            b'v' | b'V' => {
                if self.selection.is_some() {
                    self.selection = None;
                } else {
                    self.selection = Some((self.copy_cursor, self.copy_cursor));
                }
            }
            b'y' | b'\r' | b'\n' => self.yank_selection(),
            b'k' => {
                if self.copy_cursor.1 > 0 {
                    self.copy_cursor.1 -= 1;
                } else if let Some(g) = self.active_grid() {
                    g.scroll_view(1);
                }
                self.update_selection();
            }
            b'j' => {
                if self.copy_cursor.1 + 1 < self.rows.saturating_sub(1) {
                    self.copy_cursor.1 += 1;
                } else if let Some(g) = self.active_grid() {
                    g.scroll_view(-1);
                }
                self.update_selection();
            }
            0x15 | b'u' => {
                if let Some(g) = self.active_grid() {
                    g.scroll_view(half);
                }
            }
            0x04 | b'd' | b' ' => {
                if let Some(g) = self.active_grid() {
                    g.scroll_view(-half);
                }
            }
            b'b' => {
                if let Some(g) = self.active_grid() {
                    g.scroll_view(page);
                }
            }
            b'g' => {
                if let Some(g) = self.active_grid() {
                    g.scroll_to_top();
                }
            }
            b'G' => {
                if let Some(g) = self.active_grid() {
                    g.scroll_to_bottom();
                }
            }
            _ => {}
        }
        self.dirty = true;
    }

    fn update_selection(&mut self) {
        if let Some((start, _)) = self.selection {
            self.selection = Some((start, self.copy_cursor));
        }
    }

    /// Kopiuje zaznaczenie (albo bieżącą linię) do schowka:
    /// OSC 52 do klientów + plik clipboard.txt.
    fn yank_selection(&mut self) {
        let text = self.selection_text();
        if !text.is_empty() {
            write_clipboard(&text);
            self.clipboard_pending = Some(text);
        }
        self.selection = None;
        self.exit_copy();
    }

    fn selection_text(&self) -> String {
        let rects = self.rects();
        let Some(id) = self.active_pane() else {
            return String::new();
        };
        let (Some(rect), Some(pane)) = (rects.get(&id), self.panes.get(&id)) else {
            return String::new();
        };
        let ((ax, ay), (bx, by)) = self
            .selection
            .unwrap_or((self.copy_cursor, (self.cols - 1, self.copy_cursor.1)));
        let clamp = |x: usize, y: usize| {
            (
                x.saturating_sub(rect.x).min(rect.w.saturating_sub(1)),
                y.saturating_sub(rect.y).min(rect.h.saturating_sub(1)),
            )
        };
        let (x1, y1) = clamp(ax, ay);
        let (x2, y2) = clamp(bx, by);
        pane.grid.extract_text(x1, y1, x2, y2)
    }

    /// Wkleja schowek do aktywnego panelu (bracketed paste, gdy
    /// aplikacja go zgłosiła).
    fn paste_clipboard(&mut self) {
        let text = read_clipboard();
        if text.is_empty() {
            return;
        }
        let bracketed = self
            .active_pane()
            .and_then(|id| self.panes.get(&id))
            .map(|p| p.grid.bracketed_paste)
            .unwrap_or(false);
        if bracketed {
            self.write_active(b"\x1b[200~");
            self.write_active(text.as_bytes());
            self.write_active(b"\x1b[201~");
        } else {
            self.write_active(text.as_bytes());
        }
    }

    /// Wysyła zdarzenie myszy do aplikacji panelu (współrzędne
    /// względem panelu, przycięte do jego prostokąta).
    fn forward_mouse(&mut self, id: usize, button: u16, sx: usize, sy: usize, pressed: bool) {
        let (rx, ry) = match self.rects().get(&id) {
            Some(rect) => (
                sx.saturating_sub(rect.x).min(rect.w.saturating_sub(1)) + 1,
                sy.saturating_sub(rect.y).min(rect.h.saturating_sub(1)) + 1,
            ),
            None => (1, 1),
        };
        let seq = format!(
            "\x1b[<{};{};{}{}",
            button,
            rx,
            ry,
            if pressed { 'M' } else { 'm' }
        );
        if let Some(pane) = self.panes.get_mut(&id) {
            let _ = pane.master.write_all(seq.as_bytes());
        }
    }

    /// Przeciąganie separatora do punktu (sx, sy): ratio węzła
    /// z pozycji wskaźnika, potem resize paneli. Zapis układu
    /// robi autosave daemona (layout_text zmienia się z ratio).
    fn border_drag_to(&mut self, sx: usize, sy: usize) {
        let Some(drag) = self.border_drag.clone() else {
            return;
        };
        let (pos, start, len) = if drag.vertical {
            (sx, drag.area.x, drag.area.w)
        } else {
            (sy, drag.area.y, drag.area.h)
        };
        let usable = len.saturating_sub(1);
        if usable == 0 {
            return;
        }
        let a_len = pos.saturating_sub(start).min(usable);
        let ratio = ((a_len * 100 + usable / 2) / usable) as u16;
        if let Some(layout) = self
            .windows
            .get_mut(self.active_window)
            .and_then(|w| w.layout.as_mut())
        {
            layout.set_ratio_at(&drag.path, ratio);
        }
        self.resize_panes();
    }

    /// Puszczenie lewego przycisku po naciśnięciu w panelu:
    /// szybki swipe pionowy przewija stronę, podwójny klik
    /// przełącza zoom, inaczej zaznaczenie kopiuje się jak dotąd.
    fn mouse_release(&mut self, button: u16, sx: usize, sy: usize) {
        let Some(down) = self.mouse_down.take() else {
            // Puszczenie bez zapisanego naciśnięcia (np. zaznaczenie
            // z klawiatury): zachowanie jak przed gestami.
            if let Some((start, end)) = self.selection {
                if start != end {
                    self.yank_selection();
                } else {
                    self.selection = None;
                }
            }
            self.dirty = true;
            return;
        };
        if down.app_mouse {
            self.forward_mouse(down.pane, button, sx, sy, false);
            self.dirty = true;
            return;
        }
        let now = now_ms();
        let gesture = self.gestures.feed(
            crate::mouse::MouseEvent {
                button,
                x: sx + 1,
                y: sy + 1,
                pressed: false,
            },
            now,
        );
        // Szybki, głównie pionowy swipe >= 6 wierszy: przewijanie
        // strony zamiast kopiowania zaznaczenia. Palec w dół
        // ciągnie historię w dół (starsze linie), palec w górę
        // wraca ku żywemu widokowi. Wolne przeciągnięcie dalej
        // zaznacza tekst, też pionowo.
        let swipe = match gesture {
            Some(crate::mouse::Gesture::Swipe { dir, dx, dy })
                if dy.abs() >= 6
                    && dy.abs() >= dx.abs() * 2
                    && now.saturating_sub(down.started_ms) <= 800 =>
            {
                Some(dir)
            }
            _ => None,
        };
        if let Some(dir) = swipe {
            let page = self.rows.saturating_sub(2).max(1) as isize;
            if let Some(window) = self.windows.get_mut(self.active_window) {
                if window.leaves().contains(&down.pane) {
                    window.active = down.pane;
                }
            }
            self.copy_mode = true;
            self.selection = None;
            self.copy_cursor = (
                sx.min(self.cols.saturating_sub(1)),
                sy.min(self.rows.saturating_sub(2)),
            );
            if let Some(g) = self.active_grid() {
                g.scroll_view(match dir {
                    crate::mouse::SwipeDir::Down => page,
                    _ => -page,
                });
            }
        } else if matches!(
            gesture,
            Some(crate::mouse::Gesture::Tap { double: true, .. })
        ) {
            // Podwójny klik panelu: zoom na cały obszar / powrót.
            if let Some(window) = self.windows.get_mut(self.active_window) {
                if window.leaves().contains(&down.pane) {
                    window.active = down.pane;
                }
            }
            self.zoomed = !self.zoomed;
            self.selection = None;
            self.copy_mode = false;
            if let Some(g) = self.active_grid() {
                g.scroll_to_bottom();
            }
            self.resize_panes();
        } else if let Some((start, end)) = self.selection {
            if start != end {
                self.yank_selection();
            } else {
                self.selection = None;
            }
        }
        self.dirty = true;
    }

    /// Zdarzenie myszy SGR: button, x, y (1-based), pressed.
    /// Kolejność: przeciągany separator > pasek statusu >
    /// separator (resize, też nad panelem z własną myszą) >
    /// aplikacja panelu ze zgłoszoną myszą > fokus/zaznaczanie/
    /// kółko/swipe/zoom po stronie mux.
    fn mouse_event(&mut self, button: u16, x: usize, y: usize, pressed: bool) {
        use crate::mouse::{MouseEvent, MouseKind};
        let (sx, sy) = (x.saturating_sub(1), y.saturating_sub(1));
        let kind = MouseEvent {
            button,
            x,
            y,
            pressed,
        }
        .kind();
        // Trwające przeciąganie separatora przejmuje ruch i puszczenie.
        if self.border_drag.is_some() {
            match kind {
                MouseKind::Drag if pressed => self.border_drag_to(sx, sy),
                MouseKind::Left if !pressed => {
                    self.border_drag_to(sx, sy);
                    self.border_drag = None;
                }
                _ => {}
            }
            self.dirty = true;
            return;
        }
        // Pasek statusu: klik segmentu okna przełącza okno.
        if self.rows > 0 && sy == self.rows - 1 {
            if kind == MouseKind::Left && pressed {
                if let Some(index) = self.status_window_at(sx) {
                    self.select_window(index);
                }
            }
            self.dirty = true;
            return;
        }
        // Puszczenie i przeciąganie należą do panelu naciśnięcia,
        // nawet gdy wskaźnik wyszedł poza jego prostokąt.
        if kind == MouseKind::Left && !pressed && self.mouse_down.is_some() {
            self.mouse_release(button, sx, sy);
            return;
        }
        if kind == MouseKind::Drag && pressed {
            if let Some(down) = &self.mouse_down {
                let (pane, app_mouse) = (down.pane, down.app_mouse);
                if app_mouse {
                    self.forward_mouse(pane, button, sx, sy, pressed);
                } else {
                    self.copy_cursor = (
                        sx.min(self.cols.saturating_sub(1)),
                        sy.min(self.rows.saturating_sub(2)),
                    );
                    self.update_selection();
                }
                self.dirty = true;
                return;
            }
        }
        // Naciśnięcie separatora zaczyna resize i wygrywa z
        // fokusem/zaznaczaniem oraz myszą aplikacji panelu.
        if kind == MouseKind::Left && pressed && !self.zoomed {
            let drag = self
                .window()
                .and_then(|w| w.layout.as_ref())
                .and_then(|layout| layout.border_at(self.pane_area(), sx, sy));
            if let Some(drag) = drag {
                self.border_drag = Some(drag);
                self.mouse_down = None;
                self.selection = None;
                self.dirty = true;
                return;
            }
        }
        let rects = self.rects();
        let hit = rects
            .iter()
            .find(|(_, r)| sx >= r.x && sx < r.x + r.w && sy >= r.y && sy < r.y + r.h)
            .map(|(id, r)| (*id, *r));
        let Some((id, _rect)) = hit else {
            if kind == MouseKind::Left && !pressed {
                self.mouse_release(button, sx, sy);
            }
            return;
        };
        // Aplikacja pełnoekranowa z myszą dostaje zdarzenie sama
        // (klik przy okazji ustawia fokus na jej panel).
        let app_mouse = self
            .panes
            .get(&id)
            .map(|p| p.grid.mouse_mode != 0 && p.grid.sgr_mouse)
            .unwrap_or(false);
        if app_mouse && !self.copy_mode {
            if let Some(window) = self.windows.get_mut(self.active_window) {
                window.active = id;
            }
            if kind == MouseKind::Left && pressed {
                self.mouse_down = Some(MouseDown {
                    pane: id,
                    app_mouse: true,
                    started_ms: now_ms(),
                });
            }
            self.forward_mouse(id, button, sx, sy, pressed);
            self.dirty = true;
            return;
        }
        match kind {
            MouseKind::WheelUp if pressed => {
                if let Some(window) = self.windows.get_mut(self.active_window) {
                    window.active = id;
                }
                self.copy_mode = true;
                self.copy_cursor = (sx, sy);
                if let Some(g) = self.active_grid() {
                    g.scroll_view(3);
                }
            }
            MouseKind::WheelDown if pressed => {
                let offset = self
                    .panes
                    .get(&id)
                    .map(|p| p.grid.scroll_offset)
                    .unwrap_or(0);
                if let Some(window) = self.windows.get_mut(self.active_window) {
                    window.active = id;
                }
                if offset > 0 {
                    self.copy_mode = true;
                }
                self.copy_cursor = (sx, sy);
                if let Some(g) = self.active_grid() {
                    g.scroll_view(-3);
                }
            }
            MouseKind::Left if pressed => {
                if let Some(window) = self.windows.get_mut(self.active_window) {
                    window.active = id;
                }
                self.copy_mode = true;
                self.copy_cursor = (sx, sy);
                self.selection = Some(((sx, sy), (sx, sy)));
                let now = now_ms();
                self.mouse_down = Some(MouseDown {
                    pane: id,
                    app_mouse: false,
                    started_ms: now,
                });
                self.gestures.feed(
                    MouseEvent {
                        button,
                        x,
                        y,
                        pressed: true,
                    },
                    now,
                );
            }
            MouseKind::Drag if pressed => {
                // Przeciąganie bez zapisanego naciśnięcia (np.
                // zaznaczenie zaczęte z klawiatury w copy mode).
                self.copy_cursor = (sx, sy);
                self.update_selection();
            }
            MouseKind::Left if !pressed => {
                self.mouse_release(button, sx, sy);
                return;
            }
            _ => {}
        }
        self.dirty = true;
    }

    /// Serializacja układu: okna, panele (cwd), aktywne okno/panel.
    fn layout_text(&self) -> String {
        let mut out =
            String::from("# układ paneli mux; procesy nie są odtwarzane, tylko panele i cwd\n");
        out.push_str(&format!(
            "session {{\n    active_window = {}\n}}\n",
            self.active_window
        ));
        for window in &self.windows {
            let leaves = window.leaves();
            let layout = window
                .layout
                .as_ref()
                .map(|l| l.encode(&leaves))
                .unwrap_or_default();
            let active_index = leaves
                .iter()
                .position(|id| *id == window.active)
                .unwrap_or(0);
            out.push_str(&format!(
                "window {{\n    name = {:?}\n    layout = {:?}\n    active = {}\n",
                window.name, layout, active_index
            ));
            for id in &leaves {
                let cwd = self
                    .panes
                    .get(id)
                    .map(|p| p.cwd.display().to_string())
                    .unwrap_or_default();
                out.push_str(&format!("    pane {{ cwd = {cwd:?} }}\n"));
            }
            out.push_str("}\n");
        }
        out
    }

    fn save_layout(&mut self) -> String {
        let text = self.layout_text();
        self.saved_layout = text.clone();
        let path = layout_path(&self.name);
        match crate::secure_io::write_private_atomic(&path, text.as_bytes(), 0o600) {
            Ok(()) => format!("mux: układ zapisany: {}\n", path.display()),
            Err(e) => format!("mux: zapis układu: {e}\n"),
        }
    }

    /// Odtwarza okna/panele z zapisanego układu (nowe procesy).
    fn restore_layout(&mut self, text: &str) -> bool {
        #[derive(Default)]
        struct WinSpec {
            name: String,
            layout: String,
            active: usize,
            cwds: Vec<PathBuf>,
        }
        if text.len() > 256 * 1024 {
            return false;
        }
        let mut specs: Vec<WinSpec> = Vec::new();
        let mut active_window = 0usize;
        let mut pane_total = 0usize;
        for line in text.lines().take(10_000) {
            let line = line.trim();
            if line.starts_with("window {") {
                if specs.len() >= MAX_MUX_WINDOWS {
                    return false;
                }
                specs.push(WinSpec::default());
            } else if let Some(rest) = line.strip_prefix("active_window =") {
                active_window = rest.trim().parse().unwrap_or(0);
            } else if let Some(spec) = specs.last_mut() {
                if let Some(rest) = line.strip_prefix("name =") {
                    spec.name = rest
                        .trim()
                        .trim_matches('"')
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(64)
                        .collect();
                } else if let Some(rest) = line.strip_prefix("layout =") {
                    spec.layout = rest.trim().trim_matches('"').chars().take(8192).collect();
                } else if let Some(rest) = line.strip_prefix("active =") {
                    spec.active = rest.trim().parse().unwrap_or(0);
                } else if line.starts_with("pane {") {
                    if let Some(start) = line.find("cwd =") {
                        let cwd = line[start + 5..]
                            .trim()
                            .trim_end_matches('}')
                            .trim()
                            .trim_matches('"')
                            .to_string();
                        pane_total += 1;
                        if pane_total > MAX_MUX_PANES || cwd.len() > 4096 {
                            return false;
                        }
                        spec.cwds.push(PathBuf::from(cwd));
                    }
                }
            }
        }
        if specs.is_empty() {
            return false;
        }
        // Zamknij dotychczasowe panele.
        let old: Vec<usize> = self.panes.keys().copied().collect();
        for id in old {
            if let Some(pane) = self.panes.remove(&id) {
                crate::sys::kill(pane.child_pid as i32, 1).ok();
            }
        }
        self.windows.clear();
        for spec in specs {
            let mut ids = Vec::new();
            for cwd in &spec.cwds {
                let cwd = if cwd.is_dir() {
                    cwd.clone()
                } else {
                    PathBuf::from(".")
                };
                if let Some(id) = self.spawn(&cwd) {
                    ids.push(id);
                }
            }
            if ids.is_empty() {
                continue;
            }
            let layout = Layout::decode(&spec.layout, &ids).unwrap_or(Layout::Leaf(ids[0]));
            let active = ids.get(spec.active).copied().unwrap_or(ids[0]);
            self.windows.push(Window {
                name: if spec.name.is_empty() {
                    "zlom".into()
                } else {
                    spec.name
                },
                layout: Some(layout),
                active,
            });
        }
        if self.windows.is_empty() {
            return false;
        }
        self.active_window = active_window.min(self.windows.len() - 1);
        self.last_window = self.active_window;
        self.zoomed = false;
        self.border_drag = None;
        self.mouse_down = None;
        self.resize_panes();
        true
    }

    fn exit_copy(&mut self) {
        self.copy_mode = false;
        self.selection = None;
        self.copy_esc.clear();
        if let Some(g) = self.active_grid() {
            g.scroll_to_bottom();
        }
        self.dirty = true;
    }

    /// Bajt od klienta. Zwraca false, gdy klient ma się odłączyć.
    fn client_byte(&mut self, byte: u8) -> bool {
        if self.rename.is_some() {
            match byte {
                b'\r' | b'\n' => {
                    let buf = self.rename.take().unwrap_or_default();
                    let name: String = String::from_utf8_lossy(&buf)
                        .trim()
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(32)
                        .collect();
                    if !name.is_empty() {
                        if let Some(window) = self.windows.get_mut(self.active_window) {
                            window.name = name;
                        }
                    }
                }
                0x1b => {
                    self.rename = None;
                }
                0x7f | 0x08 => {
                    if let Some(buf) = &mut self.rename {
                        // Usuń ostatni znak UTF-8, nie bajt.
                        while buf.pop().map(|b| b & 0xc0 == 0x80).unwrap_or(false) {}
                    }
                }
                _ => {
                    if let Some(buf) = &mut self.rename {
                        if buf.len() < 96 {
                            buf.push(byte);
                        }
                    }
                }
            }
            self.dirty = true;
            return true;
        }
        if self.copy_mode {
            // Prefix w trybie kopiowania też działa (np. Ctrl-B d).
            if self.prefix_pending {
                self.prefix_pending = false;
                if byte == b'd' {
                    return false;
                }
                self.copy_mode = false;
                return self.prefix_byte(byte);
            }
            if byte == 0x02 {
                self.prefix_pending = true;
                return true;
            }
            self.copy_byte(byte);
            return true;
        }
        if self.prefix_pending {
            self.prefix_pending = false;
            return self.prefix_byte(byte);
        }
        if byte == 0x02 {
            self.prefix_pending = true;
            return true;
        }
        // Pisanie wraca widokiem na żywo (jak tmux po wyjściu z copy).
        if let Some(g) = self.active_grid() {
            if g.scroll_offset > 0 {
                g.scroll_to_bottom();
                self.dirty = true;
            }
        }
        self.write_active(&[byte]);
        true
    }

    fn prefix_byte(&mut self, byte: u8) -> bool {
        match byte {
            b'd' => return false,
            b'%' => self.add_pane(true),
            b'"' => self.add_pane(false),
            b'c' => self.new_window(None),
            b'x' => {
                if let Some(id) = self.active_pane() {
                    self.close_pane(id);
                }
            }
            b'&' => self.close_window(),
            b'n' => {
                let next = window_step(self.active_window, self.windows.len(), 1);
                self.select_window(next);
            }
            b'p' => {
                let prev = window_step(self.active_window, self.windows.len(), -1);
                self.select_window(prev);
            }
            b'l' => {
                let last = self.last_window;
                self.select_window(last);
            }
            b'0'..=b'9' => self.select_window((byte - b'0') as usize),
            b',' => {
                let name = self.window().map(|w| w.name.clone()).unwrap_or_default();
                self.rename = Some(name.into_bytes());
                self.dirty = true;
            }
            b'[' => {
                self.copy_mode = true;
                self.copy_esc.clear();
                self.selection = None;
                if let Some(id) = self.active_pane() {
                    let rects = self.rects();
                    if let (Some(rect), Some(pane)) = (rects.get(&id), self.panes.get(&id)) {
                        self.copy_cursor = (rect.x + pane.grid.cx, rect.y + pane.grid.cy);
                    }
                }
                self.dirty = true;
            }
            b']' => self.paste_clipboard(),
            b'<' | b'>' => {
                // Przesuń bieżące okno w lewo/prawo.
                let delta: isize = if byte == b'<' { -1 } else { 1 };
                let target = self.active_window as isize + delta;
                if target >= 0 && (target as usize) < self.windows.len() {
                    self.windows.swap(self.active_window, target as usize);
                    self.active_window = target as usize;
                    self.dirty = true;
                }
            }
            b'o' => {
                if let Some(window) = self.windows.get_mut(self.active_window) {
                    let leaves = window.leaves();
                    if let Some(pos) = leaves.iter().position(|id| *id == window.active) {
                        window.active = leaves[(pos + 1) % leaves.len()];
                        self.dirty = true;
                    }
                    if self.zoomed {
                        self.resize_panes();
                    }
                }
            }
            0x02 => self.write_active(&[0x02]),
            _ => {}
        }
        true
    }

    fn write_active(&mut self, bytes: &[u8]) {
        if let Some(id) = self.active_pane() {
            if let Some(pane) = self.panes.get_mut(&id) {
                let _ = pane.master.write_all(bytes);
            }
        }
    }
}

/// Klient podłączony do sesji. Wielu klientów naraz; gość
/// (guest) jest read-only: widzi klatki, wejście odrzucane
/// poza Ctrl-B d (detach).
struct ClientConn {
    stream: UnixStream,
    cols: usize,
    rows: usize,
    guest: bool,
    uid: u32,
    buf: Vec<u8>,
    prefix_pending: bool,
    paste: bool,
}

#[allow(dead_code)]
pub fn run_daemon(name: &str, cwd: &Path) -> i32 {
    run_daemon_opts(name, cwd, false)
}

pub fn run_daemon_opts(name: &str, cwd: &Path, restore: bool) -> i32 {
    if !crate::os::capabilities().mux {
        eprintln!(
            "{}",
            crate::os::unsupported_message("mux-daemon (PTY + socket unix)")
        );
        return 1;
    }
    if !valid_session_name(name) {
        return 2;
    }
    if ensure_session_dir().is_err() {
        return 1;
    }
    let path = socket_path(name);
    if ping(name) {
        eprintln!("mux daemon: sesja {name} już działa");
        return 1;
    }
    if let Ok(meta) = std::fs::symlink_metadata(&path) {
        let is_socket = !meta.is_file() && !meta.is_dir() && !meta.file_type().is_symlink();
        if !is_socket {
            eprintln!(
                "mux daemon: {} istnieje i nie jest socketem",
                path.display()
            );
            return 1;
        }
        let _ = std::fs::remove_file(&path);
    }
    let listener = match UnixListener::bind(&path) {
        Ok(listener) => listener,
        Err(e) => {
            eprintln!("mux daemon: {}: {e}", path.display());
            return 1;
        }
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Udostępniona sesja (plik tokenu) = socket 0666, inaczej 0600.
        let mode = if read_token_file(name).is_some() {
            0o666
        } else {
            0o600
        };
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode));
    }
    let _ = listener.set_nonblocking(true);
    let mut session = Session {
        name: name.to_string(),
        panes: HashMap::new(),
        windows: Vec::new(),
        active_window: 0,
        last_window: 0,
        next_id: 0,
        cols: 80,
        rows: 24,
        prefix_pending: false,
        copy_mode: false,
        copy_esc: Vec::new(),
        rename: None,
        dirty: true,
        copy_cursor: (0, 0),
        selection: None,
        clipboard_pending: None,
        saved_layout: String::new(),
        border_drag: None,
        mouse_down: None,
        gestures: crate::mouse::GestureTracker::new(),
        zoomed: false,
    };
    // Trwała sesja: daemon żyje po zamknięciu aplikacji klienta
    // (setsid przy starcie); układ odtwarzany na życzenie.
    let restored = restore
        && crate::secure_io::read_capped_string(&layout_path(name), 256 * 1024)
            .map(|text| session.restore_layout(&text))
            .unwrap_or(false);
    if !restored {
        session.new_window(Some(cwd.to_path_buf()));
    }
    session.saved_layout = session.layout_text();
    let mut clients: Vec<ClientConn> = Vec::new();
    'main: loop {
        if session.panes.is_empty() {
            break;
        }
        let pane_ids: Vec<usize> = session.panes.keys().copied().collect();
        let mut fds: Vec<ffi::PollFd> = Vec::new();
        fds.push(ffi::PollFd {
            fd: listener.as_raw_fd(),
            events: 1,
            revents: 0,
        });
        for client in &clients {
            fds.push(ffi::PollFd {
                fd: client.stream.as_raw_fd(),
                events: 1,
                revents: 0,
            });
        }
        for id in &pane_ids {
            fds.push(ffi::PollFd {
                fd: session.panes[id].master.as_raw_fd(),
                events: 1,
                revents: 0,
            });
        }
        let ready = unsafe {
            ffi::poll_ffi(
                fds.as_mut_ptr() as *mut std::os::raw::c_void,
                fds.len() as u64,
                100,
            )
        };
        if ready < 0 {
            break;
        }
        // Nowe połączenie.
        if fds[0].revents & 1 != 0 {
            if let Ok((mut stream, _)) = listener.accept() {
                let uid = peer_uid(&stream).unwrap_or(u32::MAX);
                let owner_uid = crate::sys::getuid();
                let handshake_deadline = Instant::now() + Duration::from_secs(2);
                let mut line = Vec::new();
                let mut byte = [0u8; 1];
                while line.len() < 256 {
                    let remaining = handshake_deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        break;
                    }
                    let _ = stream.set_read_timeout(Some(remaining));
                    match stream.read(&mut byte) {
                        Ok(1) if byte[0] == b'\n' => break,
                        Ok(1) => line.push(byte[0]),
                        _ => break,
                    }
                }
                let text = String::from_utf8_lossy(&line).to_string();
                let parts: Vec<&str> = text.split_whitespace().collect();
                match parts.first().copied() {
                    Some("PING") => {
                        let _ = stream.write_all(b"PONG\n");
                    }
                    Some("WINDOWS") => {
                        if owner_only(uid, owner_uid) {
                            let _ = stream.write_all(session.windows_text().as_bytes());
                        } else {
                            let _ = stream.write_all(b"ERR tylko wlasciciel\n");
                        }
                    }
                    Some("CLIENTS") if !owner_only(uid, owner_uid) => {
                        let _ = stream.write_all(b"ERR tylko wlasciciel\n");
                    }
                    Some("CLIENTS") => {
                        let mut out = String::new();
                        for (i, client) in clients.iter().enumerate() {
                            out.push_str(&format!(
                                "{}: uid={} {} {}x{}\n",
                                i,
                                client.uid,
                                if client.guest { "guest" } else { "owner" },
                                client.cols,
                                client.rows
                            ));
                        }
                        if clients.is_empty() {
                            out.push_str("brak podłączonych klientów\n");
                        }
                        let _ = stream.write_all(out.as_bytes());
                    }
                    Some("SAVE_LAYOUT") => {
                        if owner_only(uid, owner_uid) {
                            let _ = stream.write_all(session.save_layout().as_bytes());
                        } else {
                            let _ = stream.write_all(b"ERR tylko wlasciciel\n");
                        }
                    }
                    Some("NEW_WINDOW") => {
                        if owner_only(uid, owner_uid) {
                            let cwd = parts.get(1).map(PathBuf::from).filter(|p| p.is_dir());
                            session.new_window(cwd);
                            let _ = stream.write_all(b"mux: nowe okno\n");
                        } else {
                            let _ = stream.write_all(b"ERR tylko wlasciciel\n");
                        }
                    }
                    Some("KILL") => {
                        // Tylko właściciel może zabić sesję.
                        if uid == owner_uid {
                            let _ = stream.write_all(b"BYE\n");
                            break 'main;
                        }
                        let _ = stream.write_all(b"ERR tylko wlasciciel\n");
                    }
                    Some("ATTACH") => {
                        let (cols, rows) = clamp_mux_size(
                            parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(80),
                            parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(24),
                        );
                        let token = parts.get(3).copied().unwrap_or("-");
                        let want_guest = parts.get(4) == Some(&"guest");
                        // Autoryzacja: właściciel po UID, inny użytkownik
                        // tylko z tokenem udostępnienia.
                        let guest = if uid == owner_uid && !want_guest {
                            Some(false)
                        } else if let Some((expected, rw)) = read_token_file(name) {
                            if constant_time_eq(token, &expected) {
                                Some(want_guest || !rw)
                            } else {
                                None
                            }
                        } else if uid == owner_uid {
                            Some(true) // własny gość read-only
                        } else {
                            None
                        };
                        match guest {
                            Some(guest) if clients.len() >= MAX_MUX_CLIENTS => {
                                let _ = stream.write_all(b"ERR limit klientow\n");
                                let _ = guest;
                            }
                            Some(guest) => {
                                let _ = stream.set_read_timeout(None);
                                let _ = stream.set_nonblocking(true);
                                clients.push(ClientConn {
                                    stream,
                                    cols,
                                    rows,
                                    guest,
                                    uid,
                                    buf: Vec::new(),
                                    prefix_pending: false,
                                    paste: false,
                                });
                                // Rozmiar sesji = najmniejszy klient właściciela.
                                apply_client_size(&mut session, &clients);
                                session.dirty = true;
                            }
                            None => {
                                let _ =
                                    stream.write_all(b"ERR brak dostepu (token udostepnienia)\n");
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        // Dane od klientów (tylko ci obecni przy budowie fds;
        // nowo przyjęci poczekają do następnej iteracji).
        let client_count = fds.len() - 1 - pane_ids.len();
        let mut drop_clients: Vec<usize> = Vec::new();
        for index in 0..client_count {
            if fds[1 + index].revents & 0x11 == 0 {
                continue;
            }
            let mut buf = [0u8; 4096];
            let read = clients[index].stream.read(&mut buf);
            match read {
                Ok(0) | Err(_) => {
                    drop_clients.push(index);
                    continue;
                }
                Ok(n) => clients[index].buf.extend_from_slice(&buf[..n]),
            }
            let guest = clients[index].guest;
            let mut detach = false;
            let mut i = 0;
            while i < clients[index].buf.len() {
                let data = &clients[index].buf;
                // \0RESIZE cols rows\n
                if data[i] == 0 {
                    if let Some(end) = data[i..].iter().position(|b| *b == b'\n') {
                        let text = String::from_utf8_lossy(&data[i + 1..i + end]).to_string();
                        let parts: Vec<&str> = text.split_whitespace().collect();
                        if parts.first() == Some(&"RESIZE") {
                            let (cols, rows) = clamp_mux_size(
                                parts
                                    .get(1)
                                    .and_then(|v| v.parse().ok())
                                    .unwrap_or(clients[index].cols),
                                parts
                                    .get(2)
                                    .and_then(|v| v.parse().ok())
                                    .unwrap_or(clients[index].rows),
                            );
                            clients[index].cols = cols;
                            clients[index].rows = rows;
                            apply_client_size(&mut session, &clients);
                        }
                        i += end + 1;
                        continue;
                    }
                    break;
                }
                // Mysz SGR: ESC [ < b ; x ; y M/m (wspólny parser
                // mouse::parse_sgr; niedokończony raport czeka na
                // resztę bajtów w buforze klienta).
                if data[i..].starts_with(b"\x1b[<") {
                    match crate::mouse::parse_sgr(&data[i + 1..]) {
                        Some((event, used)) => {
                            if !guest {
                                session.mouse_event(event.button, event.x, event.y, event.pressed);
                            }
                            i += 1 + used;
                            continue;
                        }
                        None => {
                            // Brak terminatora M/m = raport urwany
                            // na granicy chunka; z terminatorem to
                            // obca sekwencja, przepuść bajt dalej.
                            if data[i..].iter().any(|b| *b == b'M' || *b == b'm') {
                                // spada do obsługi bajtu poniżej
                            } else {
                                break;
                            }
                        }
                    }
                }
                // Bracketed paste: treść wklejania bez interpretacji
                // prefixu, prosto do panelu.
                if data[i..].starts_with(b"\x1b[200~") {
                    clients[index].paste = true;
                    if !guest {
                        session.write_active(b"\x1b[200~");
                    }
                    i += 6;
                    continue;
                }
                if data[i..].starts_with(b"\x1b[201~") {
                    clients[index].paste = false;
                    if !guest {
                        session.write_active(b"\x1b[201~");
                    }
                    i += 6;
                    continue;
                }
                if clients[index].paste {
                    if !guest {
                        let byte = clients[index].buf[i];
                        session.write_active(&[byte]);
                    }
                    i += 1;
                    continue;
                }
                let byte = clients[index].buf[i];
                if guest {
                    // Gość read-only: tylko Ctrl-B d (detach).
                    if clients[index].prefix_pending {
                        clients[index].prefix_pending = false;
                        if byte == b'd' {
                            detach = true;
                        }
                    } else if byte == 0x02 {
                        clients[index].prefix_pending = true;
                    }
                    i += 1;
                    continue;
                }
                if !session.client_byte(byte) {
                    detach = true;
                }
                i += 1;
            }
            clients[index].buf.drain(..i);
            if clients[index].buf.len() > 64 * 1024 {
                detach = true;
            }
            if detach {
                drop_clients.push(index);
            }
        }
        if !drop_clients.is_empty() {
            drop_clients.sort_unstable();
            drop_clients.dedup();
            for index in drop_clients.into_iter().rev() {
                clients.remove(index);
            }
            apply_client_size(&mut session, &clients);
            session.dirty = true;
        }
        // Dane z paneli.
        let pane_offset = 1 + client_count;
        for (index, id) in pane_ids.iter().enumerate() {
            if fds[pane_offset + index].revents & 0x11 != 0 {
                let mut buf = [0u8; 16384];
                let read = session
                    .panes
                    .get_mut(id)
                    .map(|pane| pane.master.read(&mut buf));
                match read {
                    Some(Ok(0)) | Some(Err(_)) => session.close_pane(*id),
                    Some(Ok(n)) => {
                        if let Some(pane) = session.panes.get_mut(id) {
                            pane.grid.feed(&buf[..n]);
                        }
                        session.dirty = true;
                    }
                    None => {}
                }
            }
        }
        // Autosave układu przy zmianie (trwałość po zamknięciu).
        let layout_now = session.layout_text();
        if layout_now != session.saved_layout {
            session.save_layout();
        }
        if session.dirty {
            if !clients.is_empty() {
                let frame = session.frame();
                session.clipboard_pending = None;
                let mut failed = Vec::new();
                for (index, client) in clients.iter_mut().enumerate() {
                    if client.stream.write_all(frame.as_bytes()).is_err() {
                        failed.push(index);
                    }
                }
                for index in failed.into_iter().rev() {
                    clients.remove(index);
                }
            } else {
                session.clipboard_pending = None;
            }
            session.dirty = false;
        }
    }
    let _ = std::fs::remove_file(socket_path(name));
    0
}

/// Rozmiar sesji pod najmniejszego klienta właściciela (jak tmux);
/// goście nie wpływają na układ.
fn apply_client_size(session: &mut Session, clients: &[ClientConn]) {
    let owners: Vec<&ClientConn> = clients.iter().filter(|c| !c.guest).collect();
    if let Some(first) = owners.first() {
        let (cols, rows) = clamp_mux_size(
            owners.iter().map(|c| c.cols).min().unwrap_or(first.cols),
            owners.iter().map(|c| c.rows).min().unwrap_or(first.rows),
        );
        session.cols = cols;
        session.rows = rows;
        session.resize_panes();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_emulator_basics() {
        let mut grid = Grid::new(10, 3);
        grid.feed(b"echo hi\r\n$ ");
        assert_eq!(grid.line(0), "echo hi");
        assert_eq!(grid.line(1), "$");
        grid.feed(b"\x1b[31mred\x1b[0m");
        assert_eq!(grid.line(1), "$ red");
        grid.feed(b"\r\x1b[Kx");
        assert_eq!(grid.line(1), "x");
        grid.feed("zażółć".as_bytes());
        assert!(grid.line(1).contains("zażółć"));
        let mut grid = Grid::new(5, 2);
        grid.feed(b"a\nb\nc");
        assert_eq!(grid.line(0), "b");
        assert_eq!(grid.line(1), "c");
    }

    #[test]
    fn layout_split_remove_rects() {
        let mut layout = Layout::Leaf(0);
        assert!(layout.split(0, 1, true));
        assert!(layout.split(1, 2, false));
        let mut rects = HashMap::new();
        layout.rects(
            Rect {
                x: 0,
                y: 0,
                w: 81,
                h: 23,
            },
            &mut rects,
        );
        assert_eq!(rects[&0].w, 40);
        assert_eq!(rects[&1].x, 41);
        assert_eq!(rects[&2].y, 12);
        let layout = layout.remove(1).unwrap();
        let mut leaves = Vec::new();
        layout.leaves(&mut leaves);
        assert_eq!(leaves, vec![0, 2]);
        assert!(Layout::Leaf(0).remove(0).is_none());
    }

    #[test]
    fn sgr_colors_and_attrs() {
        let mut grid = Grid::new(20, 2);
        grid.feed(b"\x1b[1;31mR\x1b[0mN\x1b[38;5;196mX\x1b[48;2;1;2;3mY\x1b[39;49mZ");
        assert_eq!(grid.line(0), "RNXYZ");
        assert!(grid.cells[0][0].attr.bold);
        assert_eq!(grid.cells[0][0].attr.fg, Some(Color::Indexed(1)));
        assert_eq!(grid.cells[0][1].attr, Attr::default());
        assert_eq!(grid.cells[0][2].attr.fg, Some(Color::Indexed(196)));
        assert_eq!(grid.cells[0][3].attr.bg, Some(Color::Rgb(1, 2, 3)));
        assert_eq!(grid.cells[0][4].attr.fg, None);
        assert_eq!(grid.cells[0][4].attr.bg, None);
        // Jasne kolory, podkreślenie i jego wyłączenie, forma z ':'.
        grid.feed(b"\r\n\x1b[4;92;103mA\x1b[24mB\x1b[38:5:200mC");
        assert!(grid.cells[1][0].attr.underline);
        assert_eq!(grid.cells[1][0].attr.fg, Some(Color::Indexed(10)));
        assert_eq!(grid.cells[1][0].attr.bg, Some(Color::Indexed(11)));
        assert!(!grid.cells[1][1].attr.underline);
        assert_eq!(grid.cells[1][2].attr.fg, Some(Color::Indexed(200)));
        // Render odtwarza SGR i resetuje na końcu wiersza.
        let rendered = render_row(&grid.cells[0]);
        assert!(rendered.contains("\x1b[0;1;31mR"), "{rendered:?}");
        assert!(rendered.contains("38;5;196"), "{rendered:?}");
        assert!(rendered.contains("48;2;1;2;3"), "{rendered:?}");
    }

    #[test]
    fn scrollback_cap_view_and_clear() {
        let mut grid = Grid::with_scrollback(5, 2, 3);
        grid.feed(b"a\nb\nc\nd\ne");
        // Ekran: d,e; scrollback trzyma ostatnie 3 (a,b,c).
        assert_eq!(grid.line(0), "d");
        assert_eq!(grid.scrollback.len(), 3);
        assert_eq!(grid.view_line(0), "d");
        assert_eq!(grid.scroll_view(2), 2);
        assert_eq!(grid.view_line(0), "b");
        assert_eq!(grid.view_line(1), "c");
        assert_eq!(grid.scroll_view(99), 3);
        assert_eq!(grid.view_line(0), "a");
        // Nowe wyjście przy cofniętym widoku nie zrywa widoku.
        grid.feed(b"\nf");
        assert_eq!(grid.view_line(0), "b");
        grid.scroll_to_bottom();
        assert_eq!(grid.view_line(0), "e");
        assert_eq!(grid.view_line(1), "f");
        // ED 3 czyści też scrollback.
        grid.feed(b"\x1b[3J");
        assert!(grid.scrollback.is_empty());
        assert_eq!(grid.scroll_offset, 0);
        // Cap 0 = scrollback wyłączony.
        let mut grid = Grid::with_scrollback(5, 1, 0);
        grid.feed(b"a\nb\nc");
        assert!(grid.scrollback.is_empty());
        assert_eq!(grid.line(0), "c");
    }

    fn test_session() -> Session {
        let mut panes = HashMap::new();
        for id in 0..2 {
            let mut grid = Grid::with_scrollback(10, 3, 100);
            grid.feed(b"l1\nl2\nl3\nl4\nl5");
            panes.insert(
                id,
                Pane {
                    master: std::fs::File::open("/dev/null").unwrap(),
                    child_pid: 0,
                    grid,
                    cwd: PathBuf::from("."),
                },
            );
        }
        Session {
            name: "test".into(),
            panes,
            windows: vec![
                Window {
                    name: "jeden".into(),
                    layout: Some(Layout::Leaf(0)),
                    active: 0,
                },
                Window {
                    name: "dwa".into(),
                    layout: Some(Layout::Leaf(1)),
                    active: 1,
                },
            ],
            active_window: 0,
            last_window: 0,
            next_id: 2,
            cols: 40,
            rows: 10,
            prefix_pending: false,
            copy_mode: false,
            copy_esc: Vec::new(),
            rename: None,
            dirty: false,
            copy_cursor: (0, 0),
            selection: None,
            clipboard_pending: None,
            saved_layout: String::new(),
            border_drag: None,
            mouse_down: None,
            gestures: crate::mouse::GestureTracker::new(),
            zoomed: false,
        }
    }

    #[test]
    fn windows_switch_rename_copy_mode() {
        assert_eq!(window_step(0, 3, -1), 2);
        assert_eq!(window_step(2, 3, 1), 0);
        assert_eq!(window_step(0, 0, 1), 0);
        let mut session = test_session();
        let feed = |s: &mut Session, bytes: &[u8]| {
            for b in bytes {
                assert!(s.client_byte(*b));
            }
        };
        feed(&mut session, b"\x02n");
        assert_eq!(session.active_window, 1);
        feed(&mut session, b"\x02n");
        assert_eq!(session.active_window, 0);
        feed(&mut session, b"\x02p");
        assert_eq!(session.active_window, 1);
        feed(&mut session, b"\x020");
        assert_eq!(session.active_window, 0);
        feed(&mut session, b"\x02l");
        assert_eq!(session.active_window, 1);
        // Zmiana nazwy okna: Ctrl-B , kasuj, wpisz, Enter.
        feed(&mut session, b"\x02,");
        feed(&mut session, &[0x7f, 0x7f, 0x7f]);
        feed(&mut session, b"logi\r");
        assert_eq!(session.windows[1].name, "logi");
        assert!(session.windows_text().contains("1: logi*"));
        // Tryb kopiowania: przewijanie bez wysyłki do panelu.
        feed(&mut session, b"\x02[");
        assert!(session.copy_mode);
        // k porusza kursorem kopiowania; na górze przewija historię.
        feed(&mut session, b"kk");
        assert_eq!(session.copy_cursor.1, 0);
        feed(&mut session, b"kk");
        assert_eq!(session.panes[&1].grid.scroll_offset, 2);
        feed(&mut session, b"\x1b[A");
        // Offset ograniczony długością scrollbacku (2 linie).
        assert_eq!(session.panes[&1].grid.scroll_offset, 2);
        feed(&mut session, b"g");
        assert_eq!(
            session.panes[&1].grid.scroll_offset,
            session.panes[&1].grid.scrollback.len()
        );
        feed(&mut session, b"q");
        assert!(!session.copy_mode);
        assert_eq!(session.panes[&1].grid.scroll_offset, 0);
        // Klatka pokazuje okna i kolory statusu.
        let frame = session.frame();
        assert!(frame.contains("0:jeden"), "{frame:?}");
        assert!(frame.contains("1:logi*"), "{frame:?}");
    }

    #[test]
    fn unicode_width_and_wide_chars() {
        assert_eq!(char_width('a'), 1);
        assert_eq!(char_width('ż'), 1);
        assert_eq!(char_width('漢'), 2);
        assert_eq!(char_width('😀'), 2);
        assert_eq!(char_width('\u{301}'), 0);
        let mut grid = Grid::new(10, 2);
        grid.feed("a漢b".as_bytes());
        assert_eq!(grid.line(0), "a漢b");
        assert_eq!(grid.cx, 4);
        assert_eq!(render_row(&grid.cells[0]), "a漢b");
        // Szeroki znak na końcu wiersza zawija się.
        let mut grid = Grid::new(3, 2);
        grid.feed("ab漢".as_bytes());
        assert_eq!(grid.line(0), "ab");
        assert_eq!(grid.line(1), "漢");
    }

    #[test]
    fn alternate_screen_and_modes() {
        let mut grid = Grid::new(10, 3);
        grid.feed(b"shell$ ");
        grid.feed(b"\x1b[?1049h\x1b[Hvim");
        assert!(grid.alt_active());
        assert_eq!(grid.line(0), "vim");
        grid.feed(b"\x1b[?1049l");
        assert!(!grid.alt_active());
        assert_eq!(grid.line(0), "shell$");
        // Tryby myszy, bracketed paste, kursor.
        grid.feed(b"\x1b[?1002h\x1b[?1006h\x1b[?2004h\x1b[?25l");
        assert_eq!(grid.mouse_mode, 1002);
        assert!(grid.sgr_mouse);
        assert!(grid.bracketed_paste);
        assert!(!grid.cursor_visible);
        grid.feed(b"\x1b[?1002l\x1b[?25h");
        assert_eq!(grid.mouse_mode, 0);
        assert!(grid.cursor_visible);
        // Region przewijania + wstawianie/usuwanie linii i znaków.
        let mut grid = Grid::new(5, 4);
        grid.feed(b"a\r\nb\r\nc\r\nd");
        grid.feed(b"\x1b[2;3r\x1b[2;1H\x1b[L");
        assert_eq!(grid.line(0), "a");
        assert_eq!(grid.line(1), "");
        assert_eq!(grid.line(2), "b");
        assert_eq!(grid.line(3), "d");
        grid.feed(b"\x1b[1;1H\x1b[P");
        assert_eq!(grid.line(0), "");
        grid.feed(b"xy\x1b[1;1H\x1b[@");
        assert_eq!(grid.line(0), " xy");
    }

    #[test]
    fn layout_encode_decode_and_selection() {
        let mut layout = Layout::Leaf(5);
        layout.split(5, 7, true);
        layout.split(7, 9, false);
        let order = vec![5, 7, 9];
        let encoded = layout.encode(&order);
        assert_eq!(encoded, "V50(L0,H50(L1,L2))");
        assert_eq!(Layout::decode(&encoded, &order), Some(layout));
        assert_eq!(Layout::decode("V(L0,", &order), None);
        assert_eq!(Layout::decode("L9", &order), None);
        // Zaznaczenie i OSC 52.
        let mut grid = Grid::new(10, 3);
        grid.feed(b"hello\r\nworld");
        assert_eq!(grid.extract_text(0, 0, 4, 1), "hello\nworld");
        assert_eq!(grid.extract_text(4, 1, 0, 0), "hello\nworld");
        assert_eq!(osc52_copy("hi"), "\x1b]52;c;aGk=\x07");
        assert!(constant_time_eq("abc", "abc"));
        assert!(!constant_time_eq("abc", "abd"));
        assert!(!constant_time_eq("abc", "abcd"));
    }

    #[test]
    fn mouse_focus_wheel_selection_and_layout_roundtrip() {
        let mut session = test_session();
        session.cols = 40;
        session.rows = 10;
        // Klik w panel okna 0 + przeciąganie zaznacza, puszczenie kopiuje.
        session.mouse_event(0, 1, 1, true);
        assert!(session.copy_mode);
        session.mouse_event(32, 3, 1, true);
        assert!(session.selection.is_some());
        session.mouse_event(0, 3, 1, false);
        assert!(!session.copy_mode);
        assert!(session.clipboard_pending.is_some());
        // Kółko w górę wchodzi w scroll.
        session.mouse_event(64, 1, 1, true);
        assert!(session.copy_mode);
        assert!(session.panes[&0].grid.scroll_offset > 0);
        // Układ: serializacja i odtworzenie struktury (bez procesów:
        // restore podmienia panele, tu sprawdzamy sam tekst).
        let text = session.layout_text();
        assert!(text.contains("window {"), "{text}");
        assert!(text.contains("layout = \"L0\""), "{text}");
        assert!(text.contains("pane { cwd ="), "{text}");
    }

    /// Sesja z jednym oknem podzielonym pionowo 50/50 (panele 0, 1),
    /// 41x10: separator w kolumnie x=20 (0-based), panele po 20.
    fn split_session() -> Session {
        let mut session = test_session();
        session.windows = vec![Window {
            name: "jeden".into(),
            layout: Layout::decode("V50(L0,L1)", &[0, 1]),
            active: 0,
        }];
        session.cols = 41;
        session.rows = 10;
        session
    }

    #[test]
    fn layout_ratio_rects_and_encode_decode_compat() {
        let order = vec![5, 7, 9];
        // Stary zapis bez procentu czyta się jako 50 i zapisuje nowy.
        let old = Layout::decode("V(L0,H(L1,L2))", &order).unwrap();
        assert_eq!(old.encode(&order), "V50(L0,H50(L1,L2))");
        // Nowy zapis: roundtrip i geometria wg procentów.
        let layout = Layout::decode("V35(L0,H90(L1,L2))", &order).unwrap();
        assert_eq!(layout.encode(&order), "V35(L0,H90(L1,L2))");
        let mut rects = HashMap::new();
        layout.rects(
            Rect {
                x: 0,
                y: 0,
                w: 101,
                h: 51,
            },
            &mut rects,
        );
        assert_eq!(rects[&5].w, 35);
        assert_eq!(rects[&7].x, 36);
        assert_eq!(rects[&7].w, 65);
        assert_eq!(rects[&7].h, 45);
        assert_eq!(rects[&9].y, 46);
        assert_eq!(rects[&9].h, 5);
        // Procent przycinany do 10..=90, śmieci odrzucane.
        assert_eq!(
            Layout::decode("V5(L0,L1)", &order).unwrap().encode(&order),
            "V10(L0,L1)"
        );
        assert_eq!(
            Layout::decode("V200(L0,L1)", &order)
                .unwrap()
                .encode(&order),
            "V90(L0,L1)"
        );
        assert_eq!(Layout::decode("Vx(L0,L1)", &order), None);
        assert_eq!(Layout::decode("V50(L0,)", &order), None);
        // Separator zagnieżdżony: ścieżka do węzła, zewnętrzny
        // wygrywa na przecięciu, wnętrze panelu to nie separator.
        let mut layout = Layout::decode("V50(L0,H50(L1,L2))", &order).unwrap();
        let area = Rect {
            x: 0,
            y: 0,
            w: 81,
            h: 23,
        };
        let inner = layout.border_at(area, 50, 11).unwrap();
        assert_eq!(inner.path, vec![true]);
        assert!(!inner.vertical);
        let outer = layout.border_at(area, 40, 11).unwrap();
        assert!(outer.path.is_empty());
        assert!(outer.vertical);
        assert!(layout.border_at(area, 10, 10).is_none());
        assert!(layout.set_ratio_at(&[true], 30));
        assert_eq!(layout.encode(&order), "V50(L0,H30(L1,L2))");
    }

    #[test]
    fn border_drag_resizes_panes() {
        let mut session = split_session();
        session.windows[0].active = 1;
        // Naciśnięcie separatora (x=21 w 1-based): bez fokusu i zaznaczania.
        session.mouse_event(0, 21, 1, true);
        assert!(session.border_drag.is_some());
        assert_eq!(session.windows[0].active, 1);
        assert!(session.selection.is_none());
        assert!(!session.copy_mode);
        // Przeciągnięcie do x=30 (0-based): 30/40 = 75%.
        session.mouse_event(32, 31, 5, true);
        let rects = session.rects();
        assert_eq!(rects[&0].w, 30);
        assert_eq!(rects[&1].x, 31);
        assert_eq!(rects[&1].w, 10);
        session.mouse_event(0, 31, 5, false);
        assert!(session.border_drag.is_none());
        // Ratio trafia do zapisu układu (autosave daemona).
        assert!(session.layout_text().contains("V75(L0,L1)"));
        // Separator działa też, gdy panele mają własną mysz aplikacji.
        for id in [0, 1] {
            let grid = &mut session.panes.get_mut(&id).unwrap().grid;
            grid.mouse_mode = 1002;
            grid.sgr_mouse = true;
        }
        session.mouse_event(0, 31, 1, true);
        assert!(session.border_drag.is_some());
        session.mouse_event(32, 11, 1, true);
        session.mouse_event(0, 11, 1, false);
        assert_eq!(session.rects()[&0].w, 10);
        assert!(session.layout_text().contains("V25(L0,L1)"));
        // Separator poziomy: obszar 40x10, separator y=4 (0-based).
        let mut session = split_session();
        session.windows[0].layout = Layout::decode("H50(L0,L1)", &[0, 1]);
        session.cols = 40;
        session.rows = 11;
        session.mouse_event(0, 1, 5, true);
        assert!(session.border_drag.is_some());
        session.mouse_event(32, 1, 8, true);
        session.mouse_event(0, 1, 8, false);
        assert_eq!(session.rects()[&0].h, 7);
        assert!(session.layout_text().contains("H78(L0,L1)"));
    }

    #[test]
    fn status_bar_click_selects_window() {
        let mut session = test_session();
        // Status: " mux:test 0:jeden* 1:dwa ..." (kolumny 0-based).
        assert!(session.frame().contains(" mux:test 0:jeden* 1:dwa"));
        assert_eq!(session.status_window_at(9), None);
        assert_eq!(session.status_window_at(10), Some(0));
        assert_eq!(session.status_window_at(17), Some(0));
        assert_eq!(session.status_window_at(18), None);
        assert_eq!(session.status_window_at(19), Some(1));
        assert_eq!(session.status_window_at(23), Some(1));
        assert_eq!(session.status_window_at(24), None);
        // Klik segmentu okna 1 w wierszu statusu (y = rows, 1-based)
        // przełącza okno i wychodzi z zoomu.
        session.zoomed = true;
        session.mouse_event(0, 20, 10, true);
        assert_eq!(session.active_window, 1);
        assert!(!session.zoomed);
        session.mouse_event(0, 20, 10, false);
        assert_eq!(session.active_window, 1);
        // Klik bieżącego okna nie przełącza ani nie zdejmuje zoomu.
        session.zoomed = true;
        session.mouse_event(0, 20, 10, true);
        assert_eq!(session.active_window, 1);
        assert!(session.zoomed);
    }

    #[test]
    fn double_click_toggles_zoom() {
        let mut session = split_session();
        let click = |s: &mut Session| {
            s.mouse_event(0, 2, 2, true);
            s.mouse_event(0, 2, 2, false);
        };
        click(&mut session);
        assert!(!session.zoomed);
        click(&mut session);
        assert!(session.zoomed);
        let rects = session.rects();
        assert_eq!(rects.len(), 1);
        assert_eq!(
            rects[&0],
            Rect {
                x: 0,
                y: 0,
                w: 41,
                h: 9
            }
        );
        assert_eq!(session.panes[&0].grid.cols, 41);
        assert!(session.frame().contains("[zoom]"));
        click(&mut session);
        click(&mut session);
        assert!(!session.zoomed);
        assert_eq!(session.rects().len(), 2);
        assert_eq!(session.rects()[&0].w, 20);
        assert!(!session.frame().contains("[zoom]"));
    }

    #[test]
    fn swipe_scrolls_page_instead_of_yank() {
        let mut session = test_session();
        session.cols = 40;
        session.rows = 10;
        // Swipe w dół (palec w dół, 7 wierszy): strona w historię,
        // bez kopiowania zaznaczenia.
        session.mouse_event(0, 5, 2, true);
        session.mouse_event(32, 5, 8, true);
        session.mouse_event(0, 5, 9, false);
        assert!(session.copy_mode);
        assert!(session.selection.is_none());
        assert!(session.clipboard_pending.is_none());
        assert_eq!(
            session.panes[&0].grid.scroll_offset,
            session.panes[&0].grid.scrollback.len()
        );
        // Swipe w górę: strona z powrotem do żywego widoku.
        session.mouse_event(0, 5, 9, true);
        session.mouse_event(32, 5, 3, true);
        session.mouse_event(0, 5, 2, false);
        assert_eq!(session.panes[&0].grid.scroll_offset, 0);
        assert!(session.clipboard_pending.is_none());
        // Wolne przeciągnięcie pionowe dalej zaznacza i kopiuje.
        session.mouse_event(0, 1, 1, true);
        if let Some(down) = &mut session.mouse_down {
            down.started_ms = down.started_ms.saturating_sub(5000);
        }
        session.mouse_event(32, 1, 8, true);
        session.mouse_event(0, 1, 9, false);
        assert!(session.clipboard_pending.is_some());
        assert!(!session.copy_mode);
    }

    #[test]
    fn session_names_validated() {
        assert!(valid_session_name("projekt-1"));
        assert!(valid_session_name("rdza_test"));
        assert!(!valid_session_name("../etc"));
        assert!(!valid_session_name("a/b"));
        assert!(!valid_session_name(""));
        assert!(!valid_session_name(".hidden"));
    }
    #[test]
    fn mux_security_limits() {
        assert_eq!(clamp_mux_size(usize::MAX, usize::MAX), (1000, 500));
        assert!(!valid_session_name("../../tmp/x"));
        assert!(!valid_session_name("a..b"));
        assert!(valid_token("0123456789abcdef0123456789abcdef"));
        assert!(!valid_token("abc\nKILL"));
        assert!(owner_only(1000, 1000));
        assert!(!owner_only(1001, 1000));
        let deep = format!("{}L0{}", "V50(".repeat(200), ",L0)".repeat(200));
        assert_eq!(Layout::decode(&deep, &[0]), None);
        let grid = Grid::new(usize::MAX, usize::MAX);
        assert_eq!((grid.cols, grid.rows), (1000, 500));
    }
}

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
//! Uczciwe limity wobec tmux: emulator terminala jest minimalny
//! (siatka komórek z SGR, kursor, czyszczenie, scrollback;
//! ekran alternatywny jest ignorowany, więc programy pełnoekranowe
//! rysują w głównym buforze i ich wyjście trafia do scrollbacku;
//! znaki szerokie liczone jako 1, brak myszy i kopiowania zaznaczenia
//! do schowka — tryb kopiowania tylko przewija), jeden klient
//! na sesję, okna bez nazw automatycznych z komendy i bez
//! przesuwania/łączenia okien, tylko Linux/Android (PTY /dev/ptmx).

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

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
    pending: Vec<u8>,
    escape: Vec<u8>,
    in_escape: bool,
}

impl Grid {
    pub fn new(cols: usize, rows: usize) -> Grid {
        Grid::with_scrollback(cols, rows, scrollback_limit())
    }

    pub fn with_scrollback(cols: usize, rows: usize, cap: usize) -> Grid {
        Grid {
            cols: cols.max(1),
            rows: rows.max(1),
            cells: vec![vec![Cell::default(); cols.max(1)]; rows.max(1)],
            cx: 0,
            cy: 0,
            scrollback: VecDeque::new(),
            scrollback_cap: cap.min(MAX_SCROLLBACK),
            scroll_offset: 0,
            cur: Attr::default(),
            pending: Vec::new(),
            escape: Vec::new(),
            in_escape: false,
        }
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        let (cols, rows) = (cols.max(1), rows.max(1));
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
        if self.cy + 1 >= self.rows {
            self.scroll_up();
        } else {
            self.cy += 1;
        }
    }

    fn put_char(&mut self, c: char) {
        if self.cx >= self.cols {
            self.newline();
        }
        self.cells[self.cy][self.cx] = Cell {
            ch: c,
            attr: self.cur,
        };
        self.cx += 1;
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

// ---------------------------------------------------------------------------
// Układ paneli (drzewo podziałów)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum Layout {
    Leaf(usize),
    Split {
        vertical: bool,
        a: Box<Layout>,
        b: Box<Layout>,
    },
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
            Layout::Split { vertical, a, b } => {
                let a = a.remove(target);
                let b = b.remove(target);
                match (a, b) {
                    (Some(a), Some(b)) => Some(Layout::Split {
                        vertical,
                        a: Box::new(a),
                        b: Box::new(b),
                    }),
                    (Some(only), None) | (None, Some(only)) => Some(only),
                    (None, None) => None,
                }
            }
        }
    }

    pub fn rects(&self, area: Rect, out: &mut HashMap<usize, Rect>) {
        match self {
            Layout::Leaf(id) => {
                out.insert(*id, area);
            }
            Layout::Split { vertical, a, b } => {
                if *vertical {
                    let w = area.w.saturating_sub(1) / 2;
                    a.rects(Rect { w, ..area }, out);
                    b.rects(
                        Rect {
                            x: area.x + w + 1,
                            w: area.w.saturating_sub(w + 1),
                            ..area
                        },
                        out,
                    );
                } else {
                    let h = area.h.saturating_sub(1) / 2;
                    a.rects(Rect { h, ..area }, out);
                    b.rects(
                        Rect {
                            y: area.y + h + 1,
                            h: area.h.saturating_sub(h + 1),
                            ..area
                        },
                        out,
                    );
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// PTY (FFI: /dev/ptmx + ioctl)
// ---------------------------------------------------------------------------

mod ffi {
    use std::os::raw::{c_int, c_void};
    extern "C" {
        pub fn ioctl(fd: c_int, request: usize, arg: *mut c_void) -> c_int;
        pub fn setsid() -> c_int;
        #[link_name = "poll"]
        pub fn poll_ffi(fds: *mut c_void, nfds: u64, timeout: c_int) -> c_int;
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
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".zlom").join("mux")
}

pub fn valid_session_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && !name.starts_with('.')
}

fn socket_path(name: &str) -> PathBuf {
    session_dir().join(format!("{name}.sock"))
}

fn ensure_session_dir() -> Result<PathBuf, String> {
    let dir = session_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("mux: {}: {e}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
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
        for entry in entries.filter_map(|e| e.ok()) {
            let file = entry.file_name().to_string_lossy().to_string();
            if let Some(name) = file.strip_suffix(".sock") {
                if ping(name) {
                    names.push(name.to_string());
                } else {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
    }
    names.sort();
    names
}

fn start_daemon(name: &str, cwd: &Path) -> Result<(), String> {
    ensure_session_dir()?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let log_path = session_dir().join(format!("{name}.log"));
    let log = std::fs::File::create(&log_path).map_err(|e| e.to_string())?;
    let mut command = Command::new(exe);
    command
        .args(["mux-daemon", name])
        .arg(cwd)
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
    let mut stream = match UnixStream::connect(socket_path(name)) {
        Ok(stream) => stream,
        Err(e) => {
            eprintln!("zlom mux: sesja {name}: {e} (mux list pokazuje sesje)");
            return 1;
        }
    };
    let cols = crate::sys::terminal_width(1).unwrap_or(80);
    let rows = terminal_height().unwrap_or(24);
    if stream
        .write_all(format!("ATTACH {cols} {rows}\n").as_bytes())
        .is_err()
    {
        eprintln!("zlom mux: daemon nie odpowiada");
        return 1;
    }
    let _guard = crate::sys::TermiosGuard::raw(0);
    print!("\x1b[?1049h\x1b[H\x1b[2J");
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
        let size = (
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
    print!("\x1b[?25h\x1b[0m\x1b[?1049l");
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
    let mut stream = UnixStream::connect(socket_path(name)).map_err(|e| e.to_string())?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    stream.write_all(b"WINDOWS\n").map_err(|e| e.to_string())?;
    let mut text = String::new();
    stream
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    if text.is_empty() {
        return Err("daemon nie zwrócił okien".to_string());
    }
    Ok(text)
}

/// CLI `zlom mux ...` i builtin `mux ...`.
pub fn run_cli(args: &[String]) -> i32 {
    let usage = "użycie: mux new <nazwa> [katalog] [-d] | mux attach <nazwa> | mux list | mux windows <nazwa> | mux detach | mux kill <nazwa>\n  w sesji: Ctrl-B % pionowy, Ctrl-B \" poziomy, Ctrl-B o następny panel, Ctrl-B x zamknij panel, Ctrl-B d detach\n  okna: Ctrl-B c nowe, n/p następne/poprzednie, 0-9 wybór, , nazwa, & zamknij okno, l poprzednie\n  scrollback: Ctrl-B [ tryb kopiowania (k/j, PgUp/PgDn, g/G, q wyjście), limit ZLOM_MUX_SCROLLBACK";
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
            match start_daemon(name, &cwd) {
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
            Some(name) => attach(name),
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
}

impl Session {
    fn window(&self) -> Option<&Window> {
        self.windows.get(self.active_window)
    }

    fn active_pane(&self) -> Option<usize> {
        self.window().map(|w| w.active)
    }

    fn rects(&self) -> HashMap<usize, Rect> {
        let mut out = HashMap::new();
        if let Some(layout) = self.window().and_then(|w| w.layout.as_ref()) {
            layout.rects(
                Rect {
                    x: 0,
                    y: 0,
                    w: self.cols,
                    h: self.rows.saturating_sub(1),
                },
                &mut out,
            );
        }
        out
    }

    fn resize_panes(&mut self) {
        // Panele wszystkich okien dostają rozmiar swojego układu,
        // żeby po przełączeniu okna proces miał poprawny winsize.
        let area = Rect {
            x: 0,
            y: 0,
            w: self.cols,
            h: self.rows.saturating_sub(1),
        };
        let mut all = HashMap::new();
        for window in &self.windows {
            if let Some(layout) = &window.layout {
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
        self.resize_panes();
    }

    /// Nowe okno z jednym panelem (Ctrl-B c).
    fn new_window(&mut self, cwd: Option<PathBuf>) {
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
        self.resize_panes();
    }

    fn select_window(&mut self, index: usize) {
        if index < self.windows.len() && index != self.active_window {
            self.last_window = self.active_window;
            self.active_window = index;
            self.copy_mode = false;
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
        let mut out = String::from("\x1b[H");
        for y in 0..self.rows.saturating_sub(1) {
            out.push_str(&format!(
                "\x1b[{};1H{}\x1b[K",
                y + 1,
                render_row(&screen[y])
            ));
        }
        let windows: Vec<String> = self
            .windows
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
            .collect();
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
                " mux:{} {} [copy -{}/{}] k/j PgUp/PgDn g/G q=wyjście ",
                self.name,
                windows.join(" "),
                scroll.0,
                scroll.1
            )
        } else {
            format!(
                " mux:{} {} panele:{} aktywny:{}  Ctrl-B c okno, n/p, %/\" podział, [ scroll, d detach ",
                self.name,
                windows.join(" "),
                rects.len(),
                active
            )
        };
        out.push_str(&format!(
            "\x1b[{};1H\x1b[7m{}\x1b[0m\x1b[K",
            self.rows,
            status.chars().take(self.cols).collect::<String>()
        ));
        // Kursor: ukryty w trybie kopiowania / przy cofniętym widoku.
        if self.copy_mode || scroll.0 > 0 {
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
            b'k' => {
                if let Some(g) = self.active_grid() {
                    g.scroll_view(1);
                }
            }
            b'j' => {
                if let Some(g) = self.active_grid() {
                    g.scroll_view(-1);
                }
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

    fn exit_copy(&mut self) {
        self.copy_mode = false;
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
                self.dirty = true;
            }
            b'o' => {
                if let Some(window) = self.windows.get_mut(self.active_window) {
                    let leaves = window.leaves();
                    if let Some(pos) = leaves.iter().position(|id| *id == window.active) {
                        window.active = leaves[(pos + 1) % leaves.len()];
                        self.dirty = true;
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

pub fn run_daemon(name: &str, cwd: &Path) -> i32 {
    if !valid_session_name(name) {
        return 2;
    }
    if ensure_session_dir().is_err() {
        return 1;
    }
    let path = socket_path(name);
    let _ = std::fs::remove_file(&path);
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
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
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
    };
    session.new_window(Some(cwd.to_path_buf()));
    let mut client: Option<UnixStream> = None;
    let mut client_buf: Vec<u8> = Vec::new();
    loop {
        if session.panes.is_empty() {
            break;
        }
        // Zbuduj listę fd do poll: listener, klient, panele.
        let pane_ids: Vec<usize> = session.panes.keys().copied().collect();
        let mut fds: Vec<ffi::PollFd> = Vec::new();
        fds.push(ffi::PollFd {
            fd: listener.as_raw_fd(),
            events: 1,
            revents: 0,
        });
        fds.push(ffi::PollFd {
            fd: client.as_ref().map(|c| c.as_raw_fd()).unwrap_or(-1),
            events: 1,
            revents: 0,
        });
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
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut line = Vec::new();
                let mut byte = [0u8; 1];
                while line.len() < 128 {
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
                        let _ = stream.write_all(session.windows_text().as_bytes());
                    }
                    Some("KILL") => {
                        let _ = stream.write_all(b"BYE\n");
                        break;
                    }
                    Some("ATTACH") => {
                        session.cols = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(80);
                        session.rows = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(24);
                        session.resize_panes();
                        let _ = stream.set_read_timeout(None);
                        let _ = stream.set_nonblocking(true);
                        client = Some(stream);
                        session.dirty = true;
                    }
                    _ => {}
                }
            }
        }
        // Dane od klienta.
        if fds[1].revents & 1 != 0 {
            if let Some(stream) = &mut client {
                let mut buf = [0u8; 4096];
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => client = None,
                    Ok(n) => client_buf.extend_from_slice(&buf[..n]),
                }
            }
            let mut detach = false;
            let mut i = 0;
            while i < client_buf.len() {
                if client_buf[i] == 0 {
                    // \0RESIZE cols rows\n
                    if let Some(end) = client_buf[i..].iter().position(|b| *b == b'\n') {
                        let text = String::from_utf8_lossy(&client_buf[i + 1..i + end]).to_string();
                        let parts: Vec<&str> = text.split_whitespace().collect();
                        if parts.first() == Some(&"RESIZE") {
                            session.cols = parts
                                .get(1)
                                .and_then(|v| v.parse().ok())
                                .unwrap_or(session.cols);
                            session.rows = parts
                                .get(2)
                                .and_then(|v| v.parse().ok())
                                .unwrap_or(session.rows);
                            session.resize_panes();
                        }
                        i += end + 1;
                        continue;
                    }
                    break;
                }
                if !session.client_byte(client_buf[i]) {
                    detach = true;
                }
                i += 1;
            }
            client_buf.drain(..i);
            if detach {
                client = None;
            }
        }
        // Dane z paneli.
        for (index, id) in pane_ids.iter().enumerate() {
            if fds[2 + index].revents & 0x11 != 0 {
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
        if session.dirty {
            if let Some(stream) = &mut client {
                let frame = session.frame();
                if stream.write_all(frame.as_bytes()).is_err() {
                    client = None;
                }
            }
            session.dirty = false;
        }
    }
    let _ = std::fs::remove_file(socket_path(name));
    0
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
    fn session_names_validated() {
        assert!(valid_session_name("projekt-1"));
        assert!(valid_session_name("rdza_test"));
        assert!(!valid_session_name("../etc"));
        assert!(!valid_session_name("a/b"));
        assert!(!valid_session_name(""));
        assert!(!valid_session_name(".hidden"));
    }
}

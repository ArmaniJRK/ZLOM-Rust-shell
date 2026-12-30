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
//! panel, c nowy panel, x zamknij panel, d detach, Ctrl-B dosłownie.
//!
//! Uczciwe limity wobec tmux: emulator terminala jest minimalny
//! (siatka znaków, kursor, czyszczenie; kolory SGR i ekran
//! alternatywny są ignorowane, znaki szerokie liczone jako 1),
//! jeden klient na sesję, brak okien/zakładek i scrollbacku
//! przewijanego myszą, tylko Linux/Android (PTY /dev/ptmx).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// Siatka terminala (minimalny emulator VT)
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct Grid {
    pub cols: usize,
    pub rows: usize,
    pub cells: Vec<Vec<char>>,
    pub cx: usize,
    pub cy: usize,
    pending: Vec<u8>,
    escape: Vec<u8>,
    in_escape: bool,
}

impl Grid {
    pub fn new(cols: usize, rows: usize) -> Grid {
        Grid {
            cols: cols.max(1),
            rows: rows.max(1),
            cells: vec![vec![' '; cols.max(1)]; rows.max(1)],
            cx: 0,
            cy: 0,
            pending: Vec::new(),
            escape: Vec::new(),
            in_escape: false,
        }
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        let (cols, rows) = (cols.max(1), rows.max(1));
        let mut cells = vec![vec![' '; cols]; rows];
        for y in 0..rows.min(self.rows) {
            for x in 0..cols.min(self.cols) {
                cells[y][x] = self.cells[y][x];
            }
        }
        self.cells = cells;
        self.cols = cols;
        self.rows = rows;
        self.cx = self.cx.min(cols - 1);
        self.cy = self.cy.min(rows - 1);
    }

    fn scroll_up(&mut self) {
        self.cells.remove(0);
        self.cells.push(vec![' '; self.cols]);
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
        self.cells[self.cy][self.cx] = c;
        self.cx += 1;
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
        let params: String = escape[1..escape.len() - 1]
            .iter()
            .filter(|b| b.is_ascii_digit() || **b == b';')
            .map(|b| *b as char)
            .collect();
        let nums: Vec<usize> = params
            .split(';')
            .map(|p| p.parse().unwrap_or(0))
            .collect();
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
                self.cy = nums.first().copied().unwrap_or(1).saturating_sub(1).min(self.rows - 1);
                self.cx = nums.get(1).copied().unwrap_or(1).saturating_sub(1).min(self.cols - 1);
            }
            b'J' => {
                let mode = nums.first().copied().unwrap_or(0);
                if mode == 2 || mode == 3 {
                    self.cells = vec![vec![' '; self.cols]; self.rows];
                } else if mode == 0 {
                    for x in self.cx..self.cols {
                        self.cells[self.cy][x] = ' ';
                    }
                    for y in self.cy + 1..self.rows {
                        self.cells[y] = vec![' '; self.cols];
                    }
                }
            }
            b'K' => {
                let mode = nums.first().copied().unwrap_or(0);
                let (from, to) = match mode {
                    1 => (0, self.cx + 1),
                    2 => (0, self.cols),
                    _ => (self.cx, self.cols),
                };
                for x in from..to.min(self.cols) {
                    self.cells[self.cy][x] = ' ';
                }
            }
            _ => {}
        }
    }

    #[allow(dead_code)]
    pub fn line(&self, y: usize) -> String {
        self.cells
            .get(y)
            .map(|row| row.iter().collect::<String>().trim_end().to_string())
            .unwrap_or_default()
    }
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
        pub fn poll(fds: *mut PollFd, nfds: usize, timeout: c_int) -> c_int;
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
        ffi::ioctl(fd, TIOCSWINSZ, winsize.as_ptr() as *mut std::os::raw::c_void);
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
        .env("TERM", std::env::var("TERM").unwrap_or_else(|_| "xterm-256color".into()))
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
            ffi::PollFd { fd: 0, events: 1, revents: 0 },
            ffi::PollFd { fd: stream.as_raw_fd(), events: 1, revents: 0 },
        ];
        let ready = unsafe { ffi::poll(fds.as_mut_ptr(), 2, 200) };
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
    print!("\x1b[?1049l");
    let _ = std::io::stdout().flush();
    println!("[mux: odłączono od sesji {name}; mux attach {name} wraca]");
    result
}

fn terminal_height() -> Option<usize> {
    let mut winsize = [0u16; 4];
    let result = unsafe {
        ffi::ioctl(1, 0x5413, winsize.as_mut_ptr() as *mut std::os::raw::c_void)
    };
    if result == 0 && winsize[0] > 0 {
        Some(winsize[0] as usize)
    } else {
        None
    }
}

/// CLI `zlom mux ...` i builtin `mux ...`.
pub fn run_cli(args: &[String]) -> i32 {
    let usage = "użycie: mux new <nazwa> [katalog] [-d] | mux attach <nazwa> | mux list | mux detach | mux kill <nazwa>\n  w sesji: Ctrl-B % pionowy, Ctrl-B \" poziomy, Ctrl-B o następny, Ctrl-B c nowy, Ctrl-B x zamknij, Ctrl-B d detach";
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

struct Session {
    name: String,
    panes: HashMap<usize, Pane>,
    layout: Option<Layout>,
    active: usize,
    next_id: usize,
    cols: usize,
    rows: usize,
    prefix_pending: bool,
    dirty: bool,
}

impl Session {
    fn rects(&self) -> HashMap<usize, Rect> {
        let mut out = HashMap::new();
        if let Some(layout) = &self.layout {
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
        for (id, rect) in self.rects() {
            if let Some(pane) = self.panes.get_mut(&id) {
                pane.grid.resize(rect.w, rect.h);
                set_winsize(pane.master.as_raw_fd(), rect.w, rect.h);
            }
        }
        self.dirty = true;
    }

    fn add_pane(&mut self, vertical: bool) {
        let cwd = self
            .panes
            .get(&self.active)
            .map(|p| p.cwd.clone())
            .unwrap_or_else(|| PathBuf::from("."));
        let id = self.next_id;
        self.next_id += 1;
        match spawn_pane(&cwd, self.cols, self.rows.saturating_sub(1), &self.name) {
            Ok(pane) => {
                self.panes.insert(id, pane);
                match &mut self.layout {
                    Some(layout) => {
                        layout.split(self.active, id, vertical);
                    }
                    None => self.layout = Some(Layout::Leaf(id)),
                }
                self.active = id;
                self.resize_panes();
            }
            Err(e) => eprintln!("mux daemon: {e}"),
        }
    }

    fn close_pane(&mut self, id: usize) {
        if let Some(pane) = self.panes.remove(&id) {
            crate::sys::kill(pane.child_pid as i32, 1).ok();
        }
        if let Some(layout) = self.layout.take() {
            self.layout = layout.remove(id);
        }
        if self.active == id {
            let mut leaves = Vec::new();
            if let Some(layout) = &self.layout {
                layout.leaves(&mut leaves);
            }
            self.active = leaves.first().copied().unwrap_or(0);
        }
        self.resize_panes();
    }

    fn frame(&self) -> String {
        let rects = self.rects();
        let mut screen = vec![vec![' '; self.cols]; self.rows];
        for (id, rect) in &rects {
            if let Some(pane) = self.panes.get(id) {
                for y in 0..rect.h {
                    for x in 0..rect.w {
                        if let Some(c) = pane.grid.cells.get(y).and_then(|row| row.get(x)) {
                            if rect.y + y < self.rows && rect.x + x < self.cols {
                                screen[rect.y + y][rect.x + x] = *c;
                            }
                        }
                    }
                }
            }
        }
        // Separatory paneli.
        if rects.len() > 1 {
            for rect in rects.values() {
                if rect.x > 0 {
                    for y in rect.y..(rect.y + rect.h).min(self.rows) {
                        screen[y][rect.x - 1] = '│';
                    }
                }
                if rect.y > 0 {
                    for x in rect.x..(rect.x + rect.w).min(self.cols) {
                        screen[rect.y - 1][x] = '─';
                    }
                }
            }
        }
        let mut out = String::from("\x1b[H");
        for y in 0..self.rows.saturating_sub(1) {
            let line: String = screen[y].iter().collect();
            out.push_str(&format!("\x1b[{};1H\x1b[K{}", y + 1, line.trim_end()));
        }
        let leaves = {
            let mut v = Vec::new();
            if let Some(layout) = &self.layout {
                layout.leaves(&mut v);
            }
            v.len()
        };
        let status = format!(
            " mux:{} panele:{} aktywny:{}  Ctrl-B %/\" podział, o następny, d detach ",
            self.name, leaves, self.active
        );
        out.push_str(&format!(
            "\x1b[{};1H\x1b[7m{}\x1b[0m",
            self.rows,
            status.chars().take(self.cols).collect::<String>()
        ));
        if let Some(rect) = rects.get(&self.active) {
            if let Some(pane) = self.panes.get(&self.active) {
                out.push_str(&format!(
                    "\x1b[{};{}H",
                    rect.y + pane.grid.cy + 1,
                    rect.x + pane.grid.cx + 1
                ));
            }
        }
        out
    }

    /// Bajt od klienta. Zwraca false, gdy klient ma się odłączyć.
    fn client_byte(&mut self, byte: u8) -> bool {
        if self.prefix_pending {
            self.prefix_pending = false;
            match byte {
                b'd' => return false,
                b'%' => self.add_pane(true),
                b'"' => self.add_pane(false),
                b'c' => self.add_pane(true),
                b'x' => self.close_pane(self.active),
                b'o' => {
                    let mut leaves = Vec::new();
                    if let Some(layout) = &self.layout {
                        layout.leaves(&mut leaves);
                    }
                    if let Some(pos) = leaves.iter().position(|id| *id == self.active) {
                        self.active = leaves[(pos + 1) % leaves.len()];
                        self.dirty = true;
                    }
                }
                0x02 => self.write_active(&[0x02]),
                _ => {}
            }
            return true;
        }
        if byte == 0x02 {
            self.prefix_pending = true;
            return true;
        }
        self.write_active(&[byte]);
        true
    }

    fn write_active(&mut self, bytes: &[u8]) {
        if let Some(pane) = self.panes.get_mut(&self.active) {
            let _ = pane.master.write_all(bytes);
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
        layout: None,
        active: 0,
        next_id: 0,
        cols: 80,
        rows: 24,
        prefix_pending: false,
        dirty: true,
    };
    session.add_pane(true);
    let mut client: Option<UnixStream> = None;
    let mut client_buf: Vec<u8> = Vec::new();
    loop {
        if session.panes.is_empty() {
            break;
        }
        // Zbuduj listę fd do poll: listener, klient, panele.
        let pane_ids: Vec<usize> = session.panes.keys().copied().collect();
        let mut fds: Vec<ffi::PollFd> = Vec::new();
        fds.push(ffi::PollFd { fd: listener.as_raw_fd(), events: 1, revents: 0 });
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
        let ready = unsafe { ffi::poll(fds.as_mut_ptr(), fds.len(), 100) };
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
                        let text =
                            String::from_utf8_lossy(&client_buf[i + 1..i + end]).to_string();
                        let parts: Vec<&str> = text.split_whitespace().collect();
                        if parts.first() == Some(&"RESIZE") {
                            session.cols =
                                parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(session.cols);
                            session.rows =
                                parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(session.rows);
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
        layout.rects(Rect { x: 0, y: 0, w: 81, h: 23 }, &mut rects);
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
    fn session_names_validated() {
        assert!(valid_session_name("projekt-1"));
        assert!(valid_session_name("rdza_test"));
        assert!(!valid_session_name("../etc"));
        assert!(!valid_session_name("a/b"));
        assert!(!valid_session_name(""));
        assert!(!valid_session_name(".hidden"));
    }
}

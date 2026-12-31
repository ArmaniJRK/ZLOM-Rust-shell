//! Terminalowe TUI edytora: tryb raw, ekran alternatywny, numery
//! linii, podświetlanie składni, pasek statusu.
//!
//! Zero zależności: tryb raw ustawiamy przez zewnętrzne `stty`
//! (jest w Termux i każdym Linuksie), rozmiar terminala przez
//! `stty size`. Poprzednie ustawienia terminala (`stty -g`)
//! przywracamy zawsze — też przy panice edytora (guard w Drop).
//! Bez TTY albo bez `stty` TUI odmawia i odsyła do trybu
//! liniowego (`zlom-edit line PLIK`) i komend nieinteraktywnych.

use std::io::{IsTerminal, Read, Write};
use std::process::{Command, Stdio};

use crate::{highlight_line, Buffer, Language, SaveOptions};

struct RawGuard {
    saved: String,
}

impl RawGuard {
    fn enter() -> Result<RawGuard, String> {
        let out = Command::new("stty")
            .arg("-g")
            .stdin(Stdio::inherit())
            .output()
            .map_err(|e| format!("stty: {e} (brak stty? użyj: zlom-edit line PLIK)"))?;
        if !out.status.success() {
            return Err("stty -g nie działa (to nie terminal?)".into());
        }
        let saved = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let status = Command::new("stty")
            .args(["raw", "-echo"])
            .stdin(Stdio::inherit())
            .status()
            .map_err(|e| format!("stty: {e}"))?;
        if !status.success() {
            return Err("stty raw -echo nie powiodło się".into());
        }
        Ok(RawGuard { saved })
    }
}

impl Drop for RawGuard {
    fn drop(&mut self) {
        let _ = Command::new("stty")
            .arg(&self.saved)
            .stdin(Stdio::inherit())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

fn terminal_size() -> (usize, usize) {
    if let Ok(out) = Command::new("stty")
        .arg("size")
        .stdin(Stdio::inherit())
        .output()
    {
        let text = String::from_utf8_lossy(&out.stdout);
        let mut it = text.split_whitespace();
        if let (Some(rows), Some(cols)) = (it.next(), it.next()) {
            if let (Ok(r), Ok(c)) = (rows.parse::<usize>(), cols.parse::<usize>()) {
                if r >= 4 && c >= 20 {
                    return (r, c);
                }
            }
        }
    }
    let cols = std::env::var("COLUMNS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(80);
    let rows = std::env::var("LINES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(24);
    (rows.max(4), cols.max(20))
}

#[derive(Debug, Clone, PartialEq)]
enum Key {
    Char(char),
    Enter,
    Backspace,
    Delete,
    Tab,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Ctrl(char),
    Esc,
    Unknown,
    Eof,
}

struct KeyReader {
    stdin: std::io::Stdin,
    pending: Vec<u8>,
}

impl KeyReader {
    fn read_byte(&mut self) -> Option<u8> {
        if let Some(b) = self.pending.pop() {
            return Some(b);
        }
        let mut buf = [0u8; 1];
        match self.stdin.read(&mut buf) {
            Ok(1) => Some(buf[0]),
            _ => None,
        }
    }

    fn read_key(&mut self) -> Key {
        let Some(b) = self.read_byte() else {
            return Key::Eof;
        };
        match b {
            b'\r' | b'\n' => Key::Enter,
            0x7f | 0x08 => Key::Backspace,
            b'\t' => Key::Tab,
            0x1b => self.read_escape(),
            0x01..=0x1a => Key::Ctrl((b'a' + b - 1) as char),
            _ => {
                // Znak UTF-8 (też polskie litery).
                let mut bytes = vec![b];
                let need = if b >= 0xf0 {
                    3
                } else if b >= 0xe0 {
                    2
                } else if b >= 0xc0 {
                    1
                } else {
                    0
                };
                for _ in 0..need {
                    match self.read_byte() {
                        Some(x) => bytes.push(x),
                        None => break,
                    }
                }
                match std::str::from_utf8(&bytes) {
                    Ok(s) => s.chars().next().map(Key::Char).unwrap_or(Key::Unknown),
                    Err(_) => Key::Unknown,
                }
            }
        }
    }

    fn read_escape(&mut self) -> Key {
        // Sekwencje CSI: ESC [ ... litera. Samo ESC = Esc.
        // Czytamy blokująco; terminal wysyła sekwencję naraz.
        match self.read_byte() {
            Some(b'[') => {}
            Some(other) => {
                self.pending.push(other);
                return Key::Esc;
            }
            None => return Key::Esc,
        }
        let mut params = String::new();
        loop {
            match self.read_byte() {
                Some(b) if (0x40..=0x7e).contains(&b) => {
                    return match (params.as_str(), b) {
                        (_, b'A') => Key::Up,
                        (_, b'B') => Key::Down,
                        (_, b'C') => Key::Right,
                        (_, b'D') => Key::Left,
                        (_, b'H') => Key::Home,
                        (_, b'F') => Key::End,
                        ("3", b'~') => Key::Delete,
                        ("5", b'~') => Key::PageUp,
                        ("6", b'~') => Key::PageDown,
                        ("1", b'~') | ("7", b'~') => Key::Home,
                        ("4", b'~') | ("8", b'~') => Key::End,
                        _ => Key::Unknown,
                    };
                }
                Some(b) => params.push(b as char),
                None => return Key::Esc,
            }
        }
    }
}

#[derive(PartialEq)]
enum Prompt {
    None,
    Find,
    ReplaceOld,
    ReplaceNew(String),
    SaveAs,
}

/// Uruchamia TUI na buforze. Zwraca komunikat końcowy do wypisania
/// po wyjściu (np. zapisana ścieżka) albo błąd.
pub fn run(buf: &mut Buffer, opts: SaveOptions) -> Result<String, String> {
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Err(
            "TUI potrzebuje terminala (TTY); bez niego użyj: \
             zlom-edit cat|line|insert|replace-line PLIK ..."
                .into(),
        );
    }
    let _raw = RawGuard::enter()?;
    let mut out = std::io::stdout().lock();
    // Ekran alternatywny + czyszczenie; przywracany na końcu.
    let _ = write!(out, "\x1b[?1049h\x1b[2J");
    let result = editor_loop(buf, opts, &mut out);
    let _ = write!(out, "\x1b[?1049l");
    let _ = out.flush();
    result
}

fn editor_loop(
    buf: &mut Buffer,
    opts: SaveOptions,
    out: &mut impl Write,
) -> Result<String, String> {
    let lang = buf.language();
    let mut keys = KeyReader {
        stdin: std::io::stdin(),
        pending: Vec::new(),
    };
    let (mut row, mut col) = (0usize, 0usize);
    let (mut top, mut left) = (0usize, 0usize);
    let mut message = String::from(
        "Ctrl-S zapisz · Ctrl-Q wyjście · Ctrl-F szukaj · Ctrl-R zamień · Ctrl-Z cofnij · Ctrl-T sprawdź MOULD",
    );
    let mut prompt = Prompt::None;
    let mut prompt_text = String::new();
    let mut quit_armed = false;
    let (mut rows, mut cols) = terminal_size();

    loop {
        // Kursor zawsze w granicach bufora.
        row = row.min(buf.line_count() - 1);
        col = col.min(buf.lines()[row].chars().count());
        let view_h = rows.saturating_sub(2).max(1);
        if row < top {
            top = row;
        }
        if row >= top + view_h {
            top = row + 1 - view_h;
        }
        let gutter = buf.line_count().to_string().len() + 1;
        let text_w = cols.saturating_sub(gutter + 1).max(1);
        if col < left {
            left = col;
        }
        if col >= left + text_w {
            left = col + 1 - text_w;
        }

        render(
            out, buf, lang, top, left, view_h, cols, gutter, row, col, &message, &prompt,
            &prompt_text,
        )?;

        let key = keys.read_key();
        if key != Key::Ctrl('q') {
            quit_armed = false;
        }

        if prompt != Prompt::None {
            match key {
                Key::Enter => {
                    let text = std::mem::take(&mut prompt_text);
                    match std::mem::replace(&mut prompt, Prompt::None) {
                        Prompt::Find => {
                            message = jump_to_find(buf, &text, &mut row, &mut col);
                        }
                        Prompt::ReplaceOld => {
                            if text.is_empty() {
                                message = "pusty wzorzec, zamiana anulowana".into();
                            } else {
                                prompt = Prompt::ReplaceNew(text);
                            }
                        }
                        Prompt::ReplaceNew(old) => {
                            let n = buf.replace(&old, &text, true);
                            message = format!("zamieniono {n} wystąpień");
                        }
                        Prompt::SaveAs => {
                            if text.trim().is_empty() {
                                message = "pusta nazwa, nie zapisano".into();
                            } else {
                                let path = std::path::PathBuf::from(text.trim());
                                message = match buf.save_as(&path, opts) {
                                    Ok(p) => format!("zapisano {}", p.display()),
                                    Err(e) => e,
                                };
                            }
                        }
                        Prompt::None => {}
                    }
                }
                Key::Esc | Key::Ctrl('c') => {
                    prompt = Prompt::None;
                    prompt_text.clear();
                    message = "anulowano".into();
                }
                Key::Backspace => {
                    prompt_text.pop();
                }
                Key::Char(c) => prompt_text.push(c),
                _ => {}
            }
            continue;
        }

        match key {
            Key::Eof => return Ok("koniec wejścia".into()),
            Key::Ctrl('q') => {
                if buf.is_dirty() && !quit_armed {
                    quit_armed = true;
                    message =
                        "niezapisane zmiany! Ctrl-S zapisz albo Ctrl-Q jeszcze raz = wyjdź bez zapisu"
                            .into();
                } else {
                    return Ok(if buf.is_dirty() {
                        "wyjście bez zapisu".into()
                    } else {
                        "do zobaczenia".into()
                    });
                }
            }
            Key::Ctrl('s') => {
                if buf.path.is_none() {
                    prompt = Prompt::SaveAs;
                    prompt_text.clear();
                } else {
                    message = match buf.save(opts) {
                        Ok(p) => format!("zapisano {}", p.display()),
                        Err(e) => e,
                    };
                }
            }
            Key::Ctrl('f') => {
                prompt = Prompt::Find;
                prompt_text.clear();
            }
            Key::Ctrl('r') => {
                prompt = Prompt::ReplaceOld;
                prompt_text.clear();
            }
            Key::Ctrl('z') => {
                message = if buf.undo() {
                    "cofnięto".into()
                } else {
                    "nie ma czego cofać".into()
                };
            }
            Key::Ctrl('y') => {
                message = if buf.redo() {
                    "ponowiono".into()
                } else {
                    "nie ma czego ponawiać".into()
                };
            }
            Key::Ctrl('t') => {
                message = if lang == Language::Mould {
                    match crate::mould_core::check_source(&buf.text()) {
                        Ok(info) => format!(
                            "MOULD ok · kształty: {} · capability: {}",
                            if info.shapes.is_empty() {
                                "-".into()
                            } else {
                                info.shapes.join(", ")
                            },
                            if info.capabilities.is_empty() {
                                "-".into()
                            } else {
                                info.capabilities.join(", ")
                            }
                        ),
                        Err(e) => format!("MOULD błąd: {}", e.lines().next().unwrap_or(&e)),
                    }
                } else {
                    format!("Ctrl-T sprawdza tylko pliki MOULD (ten: {})", lang.name())
                };
            }
            Key::Ctrl('l') => {
                let size = terminal_size();
                rows = size.0;
                cols = size.1;
                message = format!("terminal {cols}x{rows}");
            }
            Key::Ctrl('a') => col = 0,
            Key::Ctrl('e') => col = buf.lines()[row].chars().count(),
            Key::Ctrl('k') => {
                // Kasuj linię (jak w nano), undo ją przywraca.
                let _ = buf.delete_line(row + 1);
                col = 0;
            }
            Key::Up => row = row.saturating_sub(1),
            Key::Down => row = (row + 1).min(buf.line_count() - 1),
            Key::Left => {
                if col > 0 {
                    col -= 1;
                } else if row > 0 {
                    row -= 1;
                    col = buf.lines()[row].chars().count();
                }
            }
            Key::Right => {
                if col < buf.lines()[row].chars().count() {
                    col += 1;
                } else if row + 1 < buf.line_count() {
                    row += 1;
                    col = 0;
                }
            }
            Key::Home => col = 0,
            Key::End => col = buf.lines()[row].chars().count(),
            Key::PageUp => row = row.saturating_sub(view_h),
            Key::PageDown => row = (row + view_h).min(buf.line_count() - 1),
            Key::Enter => {
                buf.split_line(row, col);
                row += 1;
                col = 0;
            }
            Key::Tab => {
                buf.insert_text_at(row, col, "    ");
                col += 4;
            }
            Key::Backspace => {
                let pos = buf.backspace(row, col);
                row = pos.0;
                col = pos.1;
            }
            Key::Delete => buf.delete_char(row, col),
            Key::Char(c) => {
                let mut s = String::new();
                s.push(c);
                buf.insert_text_at(row, col, &s);
                col += 1;
            }
            _ => {}
        }
    }
}

fn jump_to_find(buf: &Buffer, pattern: &str, row: &mut usize, col: &mut usize) -> String {
    if pattern.is_empty() {
        return "pusty wzorzec".into();
    }
    let hits = buf.find(pattern, false);
    if hits.is_empty() {
        return format!("nie znaleziono: {pattern}");
    }
    // Następne trafienie za kursorem, z zawijaniem na początek.
    let next = hits
        .iter()
        .find(|(l, c, _)| (*l - 1, *c - 1) > (*row, *col))
        .or_else(|| hits.first())
        .unwrap();
    *row = next.0 - 1;
    *col = next.1 - 1;
    format!("{} trafień, linia {} kolumna {}", hits.len(), next.0, next.1)
}

#[allow(clippy::too_many_arguments)]
fn render(
    out: &mut impl Write,
    buf: &Buffer,
    lang: Language,
    top: usize,
    left: usize,
    view_h: usize,
    cols: usize,
    gutter: usize,
    row: usize,
    col: usize,
    message: &str,
    prompt: &Prompt,
    prompt_text: &str,
) -> Result<(), String> {
    let mut frame = String::from("\x1b[H");
    for i in 0..view_h {
        let idx = top + i;
        frame.push_str("\x1b[2K");
        if idx < buf.line_count() {
            frame.push_str(&format!("\x1b[2;37m{:>gutter$}\x1b[0m ", idx + 1));
            let line: String = buf.lines()[idx].chars().skip(left).collect();
            let highlighted = highlight_line(&line.replace('\t', "    "), lang);
            frame.push_str(&truncate_ansi(&highlighted, cols.saturating_sub(gutter + 1)));
        } else {
            frame.push_str(&format!("\x1b[2;37m{:>gutter$}\x1b[0m ~", ""));
        }
        frame.push_str("\r\n");
    }
    // Pasek statusu (odwrócone kolory).
    let name = buf
        .path
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "[bez nazwy]".into());
    let dirty = if buf.is_dirty() { " *" } else { "" };
    let status = format!(
        " {name}{dirty} · {} · Ln {}, Kol {} · {} linii ",
        lang.name(),
        row + 1,
        col + 1,
        buf.line_count()
    );
    frame.push_str("\x1b[2K\x1b[7m");
    frame.push_str(&truncate_plain(&status, cols));
    frame.push_str("\x1b[0m\r\n");
    // Linia komunikatu / promptu.
    frame.push_str("\x1b[2K");
    let prompt_label = match prompt {
        Prompt::None => None,
        Prompt::Find => Some("Szukaj: "),
        Prompt::ReplaceOld => Some("Zamień: "),
        Prompt::ReplaceNew(_) => Some("Na: "),
        Prompt::SaveAs => Some("Zapisz jako: "),
    };
    if let Some(label) = prompt_label {
        frame.push_str(&truncate_plain(&format!("{label}{prompt_text}"), cols));
    } else {
        frame.push_str(&truncate_plain(message, cols));
    }
    // Kursor na miejscu edycji (albo na końcu promptu).
    if prompt_label.is_some() {
        let label_len = prompt_label.unwrap().chars().count();
        let x = (label_len + prompt_text.chars().count() + 1).min(cols);
        frame.push_str(&format!("\x1b[{};{}H", view_h + 2, x));
    } else {
        let y = row - top + 1;
        let x = gutter + 1 + (col - left) + 1;
        frame.push_str(&format!("\x1b[{y};{}H", x.min(cols)));
    }
    out.write_all(frame.as_bytes()).map_err(|e| e.to_string())?;
    out.flush().map_err(|e| e.to_string())
}

fn truncate_plain(s: &str, width: usize) -> String {
    s.chars().take(width).collect()
}

/// Przycina tekst z kodami ANSI do `width` widocznych znaków.
fn truncate_ansi(s: &str, width: usize) -> String {
    let mut out = String::new();
    let mut visible = 0usize;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            out.push(c);
            // '[' samo jest w zakresie bajtów końcowych CSI, więc
            // najpierw je zjadamy, potem parametry do litery.
            if chars.peek() == Some(&'[') {
                out.push(chars.next().unwrap());
                for d in chars.by_ref() {
                    out.push(d);
                    if ('\x40'..='\x7e').contains(&d) {
                        break;
                    }
                }
            }
            continue;
        }
        if visible >= width {
            break;
        }
        out.push(c);
        visible += 1;
    }
    out.push_str("\x1b[0m");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_ansi_counts_visible_only() {
        let s = "\x1b[31mabcdef\x1b[0m";
        assert_eq!(crate::strip_ansi(&truncate_ansi(s, 3)), "abc");
        assert_eq!(crate::strip_ansi(&truncate_ansi(s, 99)), "abcdef");
    }

    #[test]
    fn jump_to_find_wraps() {
        let buf = Buffer::from_text("ala\nma\nala\n");
        let (mut row, mut col) = (0, 0);
        let msg = jump_to_find(&buf, "ala", &mut row, &mut col);
        assert_eq!((row, col), (2, 0));
        assert!(msg.contains("2 trafień"));
        let _ = jump_to_find(&buf, "ala", &mut row, &mut col);
        assert_eq!((row, col), (0, 0)); // zawinięcie
        assert!(jump_to_find(&buf, "zzz", &mut row, &mut col).contains("nie znaleziono"));
    }
}

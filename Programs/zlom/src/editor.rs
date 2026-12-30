//! Edytor linii REPL + dopełnianie Tab, napisane od zera
//! (bez rustyline — zero zależności). Tryb raw terminala przez
//! własne FFI termios (patrz `sys::TermiosGuard`).
//!
//! Czysta logika (stan edytora, dekodowanie klawiszy, dopełnianie)
//! jest oddzielona od IO i testowana jednostkowo; IO to tylko
//! czytanie bajtów ze stdin i przerysowywanie linii.
//!
//! Klawisze: strzałki, Home/End/Delete, Backspace, Ctrl-A/E/K/U/W/L,
//! historia góra/dół, Tab = dopełnianie (drugi Tab = lista kandydatów),
//! Ctrl-C anuluje linię (nie powłokę), Ctrl-D na pustej linii = EOF.
//! Szerokość znaków liczymy jako 1 na znak (znaki szerokie/łączące
//! mogą rozjechać kursor — uczciwy limit).

use crate::shell::Shell;
use crate::sys;
use std::io::Write;

// ---------------------------------------------------------------------------
// Klawisze i stan edytora (czysta logika)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Key {
    Char(char),
    Enter,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    Tab,
    CtrlA,
    CtrlC,
    CtrlD,
    CtrlE,
    CtrlK,
    CtrlL,
    CtrlU,
    CtrlW,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    None,
    Submit,
    Cancel,
    Eof,
    Complete,
    ClearScreen,
}

/// Dekoduje sekwencję escape po ESC (bez samego ESC): `[A` itd.
/// Zwraca klawisz i liczbę zużytych bajtów; None = za mało danych.
pub fn decode_escape(bytes: &[u8]) -> Option<(Key, usize)> {
    if bytes.is_empty() {
        return None;
    }
    match bytes[0] {
        b'[' => {
            if bytes.len() < 2 {
                return None;
            }
            match bytes[1] {
                b'A' => Some((Key::Up, 2)),
                b'B' => Some((Key::Down, 2)),
                b'C' => Some((Key::Right, 2)),
                b'D' => Some((Key::Left, 2)),
                b'H' => Some((Key::Home, 2)),
                b'F' => Some((Key::End, 2)),
                b'1'..=b'8' => {
                    if bytes.len() < 3 {
                        return None;
                    }
                    if bytes[2] != b'~' {
                        return Some((Key::Unknown, 3));
                    }
                    let key = match bytes[1] {
                        b'1' | b'7' => Key::Home,
                        b'4' | b'8' => Key::End,
                        b'3' => Key::Delete,
                        _ => Key::Unknown,
                    };
                    Some((key, 3))
                }
                _ => Some((Key::Unknown, 2)),
            }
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

pub struct Editor {
    pub buf: Vec<char>,
    pub pos: usize,
    history_index: Option<usize>,
    saved_line: String,
    /// Ostatni klawisz to Tab bez postępu (drugi Tab listuje).
    pub tab_pending: bool,
}

impl Editor {
    pub fn new() -> Editor {
        Editor {
            buf: Vec::new(),
            pos: 0,
            history_index: None,
            saved_line: String::new(),
            tab_pending: false,
        }
    }

    pub fn line(&self) -> String {
        self.buf.iter().collect()
    }

    fn set_line(&mut self, line: &str) {
        self.buf = line.chars().collect();
        self.pos = self.buf.len();
    }

    /// Obsługuje klawisz. `history` = historia sesji (do góra/dół).
    pub fn handle(&mut self, key: Key, history: &[String]) -> Action {
        if key != Key::Tab {
            self.tab_pending = false;
        }
        match key {
            Key::Char(c) => {
                self.buf.insert(self.pos, c);
                self.pos += 1;
                Action::None
            }
            Key::Enter => Action::Submit,
            Key::Backspace => {
                if self.pos > 0 {
                    self.pos -= 1;
                    self.buf.remove(self.pos);
                }
                Action::None
            }
            Key::Delete => {
                if self.pos < self.buf.len() {
                    self.buf.remove(self.pos);
                }
                Action::None
            }
            Key::Left => {
                self.pos = self.pos.saturating_sub(1);
                Action::None
            }
            Key::Right => {
                if self.pos < self.buf.len() {
                    self.pos += 1;
                }
                Action::None
            }
            Key::Home | Key::CtrlA => {
                self.pos = 0;
                Action::None
            }
            Key::End | Key::CtrlE => {
                self.pos = self.buf.len();
                Action::None
            }
            Key::CtrlK => {
                self.buf.truncate(self.pos);
                Action::None
            }
            Key::CtrlU => {
                self.buf.drain(..self.pos);
                self.pos = 0;
                Action::None
            }
            Key::CtrlW => {
                // Usuń słowo wstecz (z poprzedzającymi spacjami).
                let mut end = self.pos;
                while end > 0 && self.buf[end - 1] == ' ' {
                    end -= 1;
                }
                while end > 0 && self.buf[end - 1] != ' ' {
                    end -= 1;
                }
                self.buf.drain(end..self.pos);
                self.pos = end;
                Action::None
            }
            Key::CtrlL => Action::ClearScreen,
            Key::CtrlC => Action::Cancel,
            Key::CtrlD => {
                if self.buf.is_empty() {
                    Action::Eof
                } else {
                    // Jak Delete, gdy linia niepusta.
                    if self.pos < self.buf.len() {
                        self.buf.remove(self.pos);
                    }
                    Action::None
                }
            }
            Key::Tab => Action::Complete,
            Key::Up => {
                if !history.is_empty() {
                    match self.history_index {
                        None => {
                            self.saved_line = self.line();
                            self.history_index = Some(history.len() - 1);
                        }
                        Some(0) => {}
                        Some(i) => self.history_index = Some(i - 1),
                    }
                    if let Some(i) = self.history_index {
                        let entry = history[i].clone();
                        self.set_line(&entry);
                    }
                }
                Action::None
            }
            Key::Down => {
                match self.history_index {
                Some(i) if i + 1 < history.len() => {
                    self.history_index = Some(i + 1);
                    let entry = history[i + 1].clone();
                    self.set_line(&entry);
                }
                Some(_) => {
                    self.history_index = None;
                    let saved = std::mem::take(&mut self.saved_line);
                    self.set_line(&saved);
                }
                None => {}
                }
                Action::None
            }
            Key::Unknown => Action::None,
        }
    }
}

// ---------------------------------------------------------------------------
// Dopełnianie (czysta logika + listowanie katalogów)
// ---------------------------------------------------------------------------

pub struct CompletionContext {
    /// Nazwy do dopełniania w pozycji komendy: builtiny, funkcje,
    /// aliasy, słowa kluczowe.
    pub commands: Vec<String>,
    /// Katalogi PATH (bez pustych i `.` — bezpieczeństwo).
    pub path_dirs: Vec<String>,
    /// Nazwy zmiennych do $VAR.
    pub variables: Vec<String>,
    pub home: Option<String>,
}

impl CompletionContext {
    pub fn from_shell(shell: &Shell) -> CompletionContext {
        let mut commands: Vec<String> = crate::builtins::BUILTINS
            .iter()
            .map(|(name, _)| name.to_string())
            .collect();
        commands.push(".".to_string());
        commands.push("[".to_string());
        for keyword in [
            "if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case",
            "esac", "in", "function", "select", "time", "local", "declare", "export", "readonly",
            "command", "builtin", "exec",
        ] {
            commands.push(keyword.to_string());
        }
        commands.extend(shell.functions.keys().cloned());
        commands.extend(shell.aliases.keys().cloned());
        commands.sort();
        commands.dedup();
        let path_dirs = shell
            .get_var("PATH")
            .unwrap_or("")
            .split(':')
            .filter(|entry| !entry.is_empty() && *entry != ".")
            .map(|entry| entry.to_string())
            .collect();
        let mut variables: Vec<String> = shell.vars.keys().cloned().collect();
        variables.extend(shell.arrays.keys().cloned());
        variables.sort();
        variables.dedup();
        CompletionContext {
            commands,
            path_dirs,
            variables,
            home: shell.get_var("HOME").map(|s| s.to_string()),
        }
    }
}

pub struct Completion {
    /// Początek dopełnianego słowa (indeks znaku w linii).
    pub start: usize,
    /// Kandydaci (pełne słowa zastępujące fragment od `start`).
    pub candidates: Vec<String>,
}

/// Wspólny prefiks listy kandydatów.
pub fn common_prefix(candidates: &[String]) -> String {
    let mut iter = candidates.iter();
    let Some(first) = iter.next() else {
        return String::new();
    };
    let mut prefix: Vec<char> = first.chars().collect();
    for candidate in iter {
        let chars: Vec<char> = candidate.chars().collect();
        let mut len = 0;
        while len < prefix.len() && len < chars.len() && prefix[len] == chars[len] {
            len += 1;
        }
        prefix.truncate(len);
        if prefix.is_empty() {
            break;
        }
    }
    prefix.iter().collect()
}

fn is_executable_file(path: &std::path::Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// Dopełnia słowo pod kursorem. Pierwsze słowo segmentu (po | ; & ()
/// to komenda (builtiny/funkcje/aliasy/PATH), słowo z `/` i pozostałe
/// pozycje to ścieżki plików (katalogi z `/` na końcu), `$` to zmienne.
pub fn complete(line: &str, pos: usize, ctx: &CompletionContext) -> Completion {
    let chars: Vec<char> = line.chars().collect();
    let pos = pos.min(chars.len());
    // Początek bieżącego słowa.
    let mut start = pos;
    while start > 0 {
        let c = chars[start - 1];
        if c.is_whitespace() || matches!(c, '|' | ';' | '&' | '(' | ')' | '<' | '>') {
            break;
        }
        start -= 1;
    }
    let word: String = chars[start..pos].iter().collect();
    // Czy to pierwsze słowo segmentu?
    let before: String = chars[..start].iter().collect();
    let segment = before
        .rsplit(|c| matches!(c, '|' | ';' | '&' | '('))
        .next()
        .unwrap_or("")
        .trim();
    let first_word = segment.is_empty()
        || matches!(segment, "then" | "do" | "else" | "!" | "time" | "command" | "builtin");

    let mut candidates: Vec<String> = Vec::new();
    if let Some(var_prefix) = word.strip_prefix('$') {
        if !var_prefix.contains('{') {
            for var in &ctx.variables {
                if var.starts_with(var_prefix) {
                    candidates.push(format!("${var}"));
                }
            }
        }
    } else if first_word && !word.contains('/') {
        for name in &ctx.commands {
            if name.starts_with(&word) {
                candidates.push(name.clone());
            }
        }
        for dir in &ctx.path_dirs {
            if let Ok(entries) = std::fs::read_dir(dir) {
                for entry in entries.filter_map(|e| e.ok()) {
                    let name = entry.file_name().to_string_lossy().to_string();
                    if name.starts_with(&word) && is_executable_file(&entry.path()) {
                        candidates.push(name);
                    }
                }
            }
        }
    } else {
        candidates = complete_path(&word, ctx.home.as_deref());
    }
    candidates.sort();
    candidates.dedup();
    Completion { start, candidates }
}

fn complete_path(word: &str, home: Option<&str>) -> Vec<String> {
    // Rozdziel na część katalogową (z końcowym /) i prefiks nazwy.
    let (dir_part, base) = match word.rfind('/') {
        Some(idx) => (&word[..=idx], &word[idx + 1..]),
        None => ("", word),
    };
    let list_dir = if dir_part.is_empty() {
        ".".to_string()
    } else if let Some(rest) = dir_part.strip_prefix("~/") {
        match home {
            Some(home) => format!("{home}/{rest}"),
            None => return Vec::new(),
        }
    } else if dir_part == "~/" {
        match home {
            Some(home) => home.to_string(),
            None => return Vec::new(),
        }
    } else {
        dir_part.to_string()
    };
    let show_hidden = base.starts_with('.');
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&list_dir) {
        for entry in entries.filter_map(|e| e.ok()) {
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.starts_with(base) {
                continue;
            }
            if name.starts_with('.') && !show_hidden {
                continue;
            }
            let is_dir = entry
                .file_type()
                .map(|t| t.is_dir())
                .unwrap_or_else(|_| entry.path().is_dir());
            out.push(format!(
                "{dir_part}{name}{}",
                if is_dir { "/" } else { "" }
            ));
        }
    }
    out
}

/// Stosuje dopełnienie do edytora. Zwraca listę kandydatów do
/// wyświetlenia, gdy drugi Tab ma je pokazać; None, gdy linia
/// została uzupełniona (albo brak kandydatów).
pub fn apply_completion(
    editor: &mut Editor,
    ctx: &CompletionContext,
) -> Option<Vec<String>> {
    let line = editor.line();
    let completion = complete(&line, editor.pos, ctx);
    if completion.candidates.is_empty() {
        editor.tab_pending = false;
        return None;
    }
    let current: String = editor.buf[completion.start..editor.pos].iter().collect();
    if completion.candidates.len() == 1 {
        let mut replacement = completion.candidates[0].clone();
        if !replacement.ends_with('/') {
            replacement.push(' ');
        }
        replace_word(editor, completion.start, &replacement);
        editor.tab_pending = false;
        return None;
    }
    let prefix = common_prefix(&completion.candidates);
    if prefix.len() > current.len() {
        replace_word(editor, completion.start, &prefix);
        editor.tab_pending = false;
        None
    } else if editor.tab_pending {
        editor.tab_pending = false;
        Some(completion.candidates)
    } else {
        editor.tab_pending = true;
        None
    }
}

fn replace_word(editor: &mut Editor, start: usize, replacement: &str) {
    let tail: Vec<char> = editor.buf[editor.pos..].to_vec();
    editor.buf.truncate(start);
    editor.buf.extend(replacement.chars());
    editor.pos = editor.buf.len();
    editor.buf.extend(tail);
}

// ---------------------------------------------------------------------------
// IO: czytanie linii z terminala w trybie raw
// ---------------------------------------------------------------------------

pub enum ReadResult {
    Line(String),
    /// Ctrl-C: linia anulowana, powłoka działa dalej.
    Cancelled,
    /// Ctrl-D na pustej linii / EOF.
    Eof,
}

fn redraw(stdout: &mut dyn Write, prompt: &str, editor: &Editor) {
    let line = editor.line();
    let _ = write!(stdout, "\r\x1b[K{prompt}{line}");
    let back = editor.buf.len() - editor.pos;
    if back > 0 {
        let _ = write!(stdout, "\x1b[{back}D");
    }
    let _ = stdout.flush();
}

/// Czyta jedną fizyczną linię edytorem raw. Zakłada, że stdin to tty.
/// Przywraca termios przed powrotem (komendy działają w trybie
/// kanonicznym, Ctrl-C/Ctrl-Z znów są sygnałami dla zadania).
pub fn read_line_raw(prompt: &str, shell: &Shell) -> ReadResult {
    let Some(_guard) = sys::TermiosGuard::raw(0) else {
        // Nie udało się ustawić raw: zwykłe czytanie linii.
        return match crate::exec::read_stdin_line() {
            Some(line) => ReadResult::Line(line),
            None => ReadResult::Eof,
        };
    };
    let ctx = CompletionContext::from_shell(shell);
    let mut editor = Editor::new();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let _ = write!(out, "{prompt}");
    let _ = out.flush();
    let mut pending: Vec<u8> = Vec::new();
    loop {
        let Some(byte) = crate::exec::read_fd_byte(0) else {
            let _ = writeln!(out);
            return ReadResult::Eof;
        };
        let key = match byte {
            b'\r' | b'\n' => Key::Enter,
            0x7f | 0x08 => Key::Backspace,
            b'\t' => Key::Tab,
            0x01 => Key::CtrlA,
            0x03 => Key::CtrlC,
            0x04 => Key::CtrlD,
            0x05 => Key::CtrlE,
            0x0b => Key::CtrlK,
            0x0c => Key::CtrlL,
            0x15 => Key::CtrlU,
            0x17 => Key::CtrlW,
            0x1b => {
                // Sekwencja escape: doczytaj bajty (read jest blokujący;
                // goły ESC zawiesiłby edytor, ale terminale wysyłają
                // sekwencje w całości).
                pending.clear();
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
        match editor.handle(key, &shell.history) {
            Action::Submit => {
                let _ = writeln!(out);
                let _ = out.flush();
                return ReadResult::Line(editor.line());
            }
            Action::Cancel => {
                let _ = writeln!(out, "^C");
                let _ = out.flush();
                return ReadResult::Cancelled;
            }
            Action::Eof => {
                let _ = writeln!(out);
                let _ = out.flush();
                return ReadResult::Eof;
            }
            Action::ClearScreen => {
                let _ = write!(out, "\x1b[H\x1b[2J");
                redraw(&mut out, prompt, &editor);
            }
            Action::Complete => {
                if let Some(candidates) = apply_completion(&mut editor, &ctx) {
                    let _ = writeln!(out);
                    let _ = writeln!(out, "{}", candidates.join("  "));
                }
                redraw(&mut out, prompt, &editor);
            }
            Action::None => redraw(&mut out, prompt, &editor),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_text(editor: &mut Editor, text: &str) {
        for c in text.chars() {
            editor.handle(Key::Char(c), &[]);
        }
    }

    #[test]
    fn editing_keys() {
        let mut ed = Editor::new();
        type_text(&mut ed, "echo abc");
        ed.handle(Key::Left, &[]);
        ed.handle(Key::Left, &[]);
        type_text(&mut ed, "X");
        assert_eq!(ed.line(), "echo aXbc");
        ed.handle(Key::CtrlA, &[]);
        type_text(&mut ed, "> ");
        assert_eq!(ed.line(), "> echo aXbc");
        ed.handle(Key::CtrlE, &[]);
        ed.handle(Key::Backspace, &[]);
        assert_eq!(ed.line(), "> echo aXb");
        ed.handle(Key::CtrlW, &[]);
        assert_eq!(ed.line(), "> echo ");
        ed.handle(Key::CtrlU, &[]);
        assert_eq!(ed.line(), "");
        type_text(&mut ed, "abcdef");
        ed.handle(Key::Home, &[]);
        ed.handle(Key::Right, &[]);
        ed.handle(Key::CtrlK, &[]);
        assert_eq!(ed.line(), "a");
        ed.handle(Key::End, &[]);
        ed.handle(Key::Delete, &[]);
        assert_eq!(ed.line(), "a");
    }

    #[test]
    fn cancel_and_eof() {
        let mut ed = Editor::new();
        assert_eq!(ed.handle(Key::CtrlD, &[]), Action::Eof);
        type_text(&mut ed, "ls");
        assert_eq!(ed.handle(Key::CtrlC, &[]), Action::Cancel);
        // Ctrl-D na niepustej linii kasuje znak pod kursorem.
        ed.handle(Key::Home, &[]);
        assert_eq!(ed.handle(Key::CtrlD, &[]), Action::None);
        assert_eq!(ed.line(), "s");
    }

    #[test]
    fn history_navigation() {
        let history = vec!["echo a".to_string(), "echo b".to_string()];
        let mut ed = Editor::new();
        type_text(&mut ed, "robocza");
        ed.handle(Key::Up, &history);
        assert_eq!(ed.line(), "echo b");
        ed.handle(Key::Up, &history);
        assert_eq!(ed.line(), "echo a");
        ed.handle(Key::Up, &history);
        assert_eq!(ed.line(), "echo a");
        ed.handle(Key::Down, &history);
        assert_eq!(ed.line(), "echo b");
        ed.handle(Key::Down, &history);
        assert_eq!(ed.line(), "robocza");
    }

    #[test]
    fn escape_decoding() {
        assert_eq!(decode_escape(b"[A"), Some((Key::Up, 2)));
        assert_eq!(decode_escape(b"[D"), Some((Key::Left, 2)));
        assert_eq!(decode_escape(b"[H"), Some((Key::Home, 2)));
        assert_eq!(decode_escape(b"[3~"), Some((Key::Delete, 3)));
        assert_eq!(decode_escape(b"[1~"), Some((Key::Home, 3)));
        assert_eq!(decode_escape(b"[4~"), Some((Key::End, 3)));
        assert_eq!(decode_escape(b"OA"), Some((Key::Up, 2)));
        assert_eq!(decode_escape(b"["), None);
        assert_eq!(decode_escape(b""), None);
    }

    fn test_ctx(dir: &std::path::Path) -> CompletionContext {
        CompletionContext {
            commands: vec!["echo".into(), "exit".into(), "export".into(), "jobs".into()],
            path_dirs: vec![dir.to_string_lossy().to_string()],
            variables: vec!["HOME".into(), "HOSTNAME".into(), "PATH".into()],
            home: Some(dir.to_string_lossy().to_string()),
        }
    }

    #[test]
    fn completion_commands_and_paths() {
        let dir = std::env::temp_dir().join(format!("zlom-comp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("podkatalog")).unwrap();
        std::fs::write(dir.join("plik.txt"), "x").unwrap();
        std::fs::write(dir.join("program"), "x").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(
                dir.join("program"),
                std::fs::Permissions::from_mode(0o755),
            )
            .unwrap();
        }
        let ctx = test_ctx(&dir);

        // Pierwsze słowo: builtiny + PATH.
        let c = complete("ec", 2, &ctx);
        assert_eq!(c.candidates, vec!["echo"]);
        let c = complete("ex", 2, &ctx);
        assert_eq!(c.candidates, vec!["exit", "export"]);
        assert_eq!(common_prefix(&c.candidates), "ex");
        let c = complete("prog", 4, &ctx);
        assert_eq!(c.candidates, vec!["program"]);
        // Po potoku znów komenda.
        let c = complete("echo x | jo", 11, &ctx);
        assert_eq!(c.candidates, vec!["jobs"]);
        assert_eq!(c.start, 9);
        // Argument: ścieżki, katalog z /.
        let prefix = format!("cat {}/pl", dir.display());
        let c = complete(&prefix, prefix.chars().count(), &ctx);
        assert_eq!(c.candidates, vec![format!("{}/plik.txt", dir.display())]);
        let prefix = format!("cd {}/pod", dir.display());
        let c = complete(&prefix, prefix.chars().count(), &ctx);
        assert_eq!(c.candidates, vec![format!("{}/podkatalog/", dir.display())]);
        // Zmienne.
        let c = complete("echo $HO", 8, &ctx);
        assert_eq!(c.candidates, vec!["$HOME", "$HOSTNAME"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn completion_apply_and_second_tab() {
        let dir = std::env::temp_dir().join(format!("zlom-comp2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = test_ctx(&dir);
        // Jedyny kandydat: uzupełnij + spacja.
        let mut ed = Editor::new();
        type_text(&mut ed, "ec");
        assert_eq!(apply_completion(&mut ed, &ctx), None);
        assert_eq!(ed.line(), "echo ");
        // Wielu kandydatów bez postępu: pierwszy Tab nic, drugi lista.
        let mut ed = Editor::new();
        type_text(&mut ed, "ex");
        assert_eq!(apply_completion(&mut ed, &ctx), None);
        assert_eq!(ed.line(), "ex");
        let listed = apply_completion(&mut ed, &ctx);
        assert_eq!(listed, Some(vec!["exit".to_string(), "export".to_string()]));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

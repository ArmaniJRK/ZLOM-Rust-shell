//! Ekspansja słów: tylda, zmienne, dzielenie na pola, glob.
//!
//! Kolejność jak w sh: ~ na początku słowa, potem $VAR/${VAR}/$?/$$,
//! dzielenie niecytowanych wyników na pola po białych znakach,
//! na końcu glob (* ? [...]) tylko dla niecytowanych znaków specjalnych.
//! Brak dopasowania glob zostawia wzorzec literalnie, jak w sh.

use crate::lexer::{Part, Word};
use crate::shell::Shell;

struct Field {
    text: String,
    glob: bool,
}

/// Rozwija słowo do listy pól (argumentów). Może dać zero pól,
/// np. samo `$NIE_ISTNIEJE` bez cudzysłowu.
pub fn expand_word(shell: &Shell, word: &Word) -> Vec<String> {
    let fields = expand_fields(shell, word);
    let mut out = Vec::new();
    for field in fields {
        if field.glob && has_glob_chars(&field.text) {
            let matches = glob(&field.text);
            if matches.is_empty() {
                out.push(field.text);
            } else {
                out.extend(matches);
            }
        } else {
            out.push(field.text);
        }
    }
    out
}

/// Rozwija słowo do jednego stringa (wartość przypisania, cel przekierowania):
/// bez dzielenia na pola i bez glob, jak w sh dla przypisań.
pub fn expand_word_single(shell: &Shell, word: &Word) -> String {
    let mut out = String::new();
    let mut first = true;
    for part in &word.parts {
        match part {
            Part::Lit { text, quoted } => {
                if first && !quoted {
                    out.push_str(&expand_tilde(shell, text));
                } else {
                    out.push_str(text);
                }
            }
            Part::Var { name, .. } => out.push_str(shell.get_var(name).unwrap_or("")),
            Part::Status { .. } => out.push_str(&shell.last_status.to_string()),
            Part::Pid { .. } => out.push_str(&std::process::id().to_string()),
        }
        first = false;
    }
    out
}

fn expand_fields(shell: &Shell, word: &Word) -> Vec<Field> {
    let mut fields: Vec<Field> = Vec::new();
    let mut current: Option<Field> = None;

    let push_text = |current: &mut Option<Field>, fields: &mut Vec<Field>, text: &str, quoted: bool| {
        if quoted {
            let field = current.get_or_insert_with(|| Field {
                text: String::new(),
                glob: false,
            });
            field.text.push_str(text);
        } else {
            // Niecytowany tekst: białe znaki dzielą na pola.
            let mut first_chunk = true;
            for chunk in split_whitespace_keep(text) {
                if chunk.is_whitespace {
                    if let Some(field) = current.take() {
                        fields.push(field);
                    }
                } else {
                    if !first_chunk {
                        if let Some(field) = current.take() {
                            fields.push(field);
                        }
                    }
                    let field = current.get_or_insert_with(|| Field {
                        text: String::new(),
                        glob: false,
                    });
                    field.text.push_str(chunk.text);
                    if has_glob_chars(chunk.text) {
                        field.glob = true;
                    }
                }
                first_chunk = false;
            }
        }
    };

    let mut first = true;
    for part in &word.parts {
        match part {
            Part::Lit { text, quoted } => {
                if first && !quoted {
                    let expanded = expand_tilde(shell, text);
                    // Tylda rozwija się do HOME; wynik nie podlega globowi,
                    // ale reszta słowa po ~/ już tak — uproszczenie: całość
                    // traktujemy jak cytowaną tylko gdy była sama tylda.
                    if expanded != *text {
                        let field = current.get_or_insert_with(|| Field {
                            text: String::new(),
                            glob: false,
                        });
                        field.text.push_str(&expanded);
                        if has_glob_chars(text) {
                            field.glob = true;
                        }
                    } else {
                        push_text(&mut current, &mut fields, text, false);
                    }
                } else {
                    push_text(&mut current, &mut fields, text, *quoted);
                }
            }
            Part::Var { name, quoted } => {
                let value = shell.get_var(name).unwrap_or("").to_string();
                push_text(&mut current, &mut fields, &value, *quoted);
            }
            Part::Status { quoted } => {
                let value = shell.last_status.to_string();
                push_text(&mut current, &mut fields, &value, *quoted);
            }
            Part::Pid { quoted } => {
                let value = std::process::id().to_string();
                push_text(&mut current, &mut fields, &value, *quoted);
            }
        }
        first = false;
    }
    if let Some(field) = current.take() {
        fields.push(field);
    }
    fields
}

struct Chunk<'a> {
    text: &'a str,
    is_whitespace: bool,
}

fn split_whitespace_keep(text: &str) -> Vec<Chunk<'_>> {
    let mut chunks = Vec::new();
    let mut start = 0;
    let mut in_ws: Option<bool> = None;
    for (idx, c) in text.char_indices() {
        let ws = c == ' ' || c == '\t' || c == '\n';
        match in_ws {
            None => in_ws = Some(ws),
            Some(prev) if prev != ws => {
                chunks.push(Chunk {
                    text: &text[start..idx],
                    is_whitespace: prev,
                });
                start = idx;
                in_ws = Some(ws);
            }
            _ => {}
        }
    }
    if start < text.len() {
        chunks.push(Chunk {
            text: &text[start..],
            is_whitespace: in_ws.unwrap_or(false),
        });
    }
    chunks
}

fn expand_tilde(shell: &Shell, text: &str) -> String {
    if text == "~" {
        if let Some(home) = shell.get_var("HOME") {
            return home.to_string();
        }
    } else if let Some(rest) = text.strip_prefix("~/") {
        if let Some(home) = shell.get_var("HOME") {
            return format!("{home}/{rest}");
        }
    }
    text.to_string()
}

fn has_glob_chars(text: &str) -> bool {
    text.contains('*') || text.contains('?') || (text.contains('[') && text.contains(']'))
}

/// Prosty glob: wzorzec może zawierać katalogi oddzielone `/`.
/// Zwraca posortowane dopasowania; ukryte pliki (.) tylko gdy wzorzec
/// zaczyna się od kropki, jak w sh.
pub fn glob(pattern: &str) -> Vec<String> {
    let (dir, base) = match pattern.rfind('/') {
        Some(idx) => {
            let dir = if idx == 0 { "/" } else { &pattern[..idx] };
            (dir.to_string(), pattern[idx + 1..].to_string())
        }
        None => (".".to_string(), pattern.to_string()),
    };
    if !has_glob_chars(&base) {
        // Glob tylko w części katalogowej nie jest obsługiwany w v0.1.
        return Vec::new();
    }
    let mut matches = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') && !base.starts_with('.') {
                continue;
            }
            if pattern_match(&base, &name) {
                if dir == "." {
                    matches.push(name);
                } else if dir == "/" {
                    matches.push(format!("/{name}"));
                } else {
                    matches.push(format!("{dir}/{name}"));
                }
            }
        }
    }
    matches.sort();
    matches
}

/// Dopasowanie wzorca z * ? [...] do nazwy. Rekurencja z memoizacją indeksów.
pub fn pattern_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    match_here(&p, 0, &t, 0)
}

fn match_here(p: &[char], mut pi: usize, t: &[char], mut ti: usize) -> bool {
    while pi < p.len() {
        match p[pi] {
            '*' => {
                // Zwiń kolejne gwiazdki.
                while pi < p.len() && p[pi] == '*' {
                    pi += 1;
                }
                if pi == p.len() {
                    return true;
                }
                for skip in ti..=t.len() {
                    if match_here(p, pi, t, skip) {
                        return true;
                    }
                }
                return false;
            }
            '?' => {
                if ti >= t.len() {
                    return false;
                }
                pi += 1;
                ti += 1;
            }
            '[' => {
                if ti >= t.len() {
                    return false;
                }
                let (matched, next_pi) = match_class(p, pi, t[ti]);
                match next_pi {
                    Some(next) => {
                        if !matched {
                            return false;
                        }
                        pi = next;
                        ti += 1;
                    }
                    None => {
                        // Brak ] — [ jest literalne.
                        if t[ti] != '[' {
                            return false;
                        }
                        pi += 1;
                        ti += 1;
                    }
                }
            }
            c => {
                if ti >= t.len() || t[ti] != c {
                    return false;
                }
                pi += 1;
                ti += 1;
            }
        }
    }
    ti == t.len()
}

/// Klasa znaków `[...]` od pozycji `pi` (znak `[`).
/// Zwraca (czy pasuje, pozycja za `]`), albo None gdy brak zamknięcia.
fn match_class(p: &[char], pi: usize, c: char) -> (bool, Option<usize>) {
    let mut i = pi + 1;
    let negate = if i < p.len() && (p[i] == '!' || p[i] == '^') {
        i += 1;
        true
    } else {
        false
    };
    let mut matched = false;
    let mut first = true;
    while i < p.len() && (first || p[i] != ']') {
        first = false;
        if i + 2 < p.len() && p[i + 1] == '-' && p[i + 2] != ']' {
            if p[i] <= c && c <= p[i + 2] {
                matched = true;
            }
            i += 3;
        } else {
            if p[i] == c {
                matched = true;
            }
            i += 1;
        }
    }
    if i >= p.len() {
        return (false, None);
    }
    (matched != negate, Some(i + 1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::tokenize;

    fn shell_with(vars: &[(&str, &str)]) -> Shell {
        let mut shell = Shell::new(false);
        for (k, v) in vars {
            shell.set_var(k, v, false);
        }
        shell
    }

    fn expand(shell: &Shell, line: &str) -> Vec<String> {
        let toks = tokenize(line).unwrap();
        match &toks[0] {
            crate::lexer::Token::Word(w) => expand_word(shell, w),
            _ => panic!("nie słowo"),
        }
    }

    #[test]
    fn var_expansion_and_splitting() {
        let shell = shell_with(&[("X", "a b"), ("HOME", "/home/test")]);
        assert_eq!(expand(&shell, "$X"), vec!["a", "b"]);
        assert_eq!(expand(&shell, "\"$X\""), vec!["a b"]);
        assert_eq!(expand(&shell, "'$X'"), vec!["$X"]);
        assert_eq!(expand(&shell, "${X}c"), vec!["a", "bc"]);
        assert!(expand(&shell, "$NIE_MA_TAKIEJ").is_empty());
        assert_eq!(expand(&shell, "\"$NIE_MA_TAKIEJ\""), vec![""]);
    }

    #[test]
    fn tilde_and_status() {
        let mut shell = shell_with(&[("HOME", "/home/test")]);
        shell.last_status = 7;
        assert_eq!(expand(&shell, "~"), vec!["/home/test"]);
        assert_eq!(expand(&shell, "~/bin"), vec!["/home/test/bin"]);
        assert_eq!(expand(&shell, "\"~\""), vec!["~"]);
        assert_eq!(expand(&shell, "$?"), vec!["7"]);
    }

    #[test]
    fn glob_pattern_matching() {
        assert!(pattern_match("*.rs", "main.rs"));
        assert!(!pattern_match("*.rs", "main.txt"));
        assert!(pattern_match("a?c", "abc"));
        assert!(pattern_match("[a-c]x", "bx"));
        assert!(!pattern_match("[!a-c]x", "bx"));
        assert!(pattern_match("*", ""));
        assert!(!pattern_match("a*b", "ac"));
    }

    #[test]
    fn glob_in_temp_dir() {
        let dir = std::env::temp_dir().join(format!("zlom-glob-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a.txt", "b.txt", "c.rs", ".hidden.txt"] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        let pattern = format!("{}/*.txt", dir.display());
        let matches = glob(&pattern);
        assert_eq!(matches.len(), 2);
        assert!(matches[0].ends_with("a.txt"));
        std::fs::remove_dir_all(&dir).ok();
    }
}

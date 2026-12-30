//! Wspólny lekser dla wszystkich języków źródłowych.
//! Różnice (komentarze, interpolacja) wybiera parametr `Language`.

use crate::{Error, Language};

#[derive(Debug, Clone, PartialEq)]
pub enum RawPart {
    Text(String),
    /// Kod wyrażenia wewnątrz interpolacji, parsowany później parserem wyrażeń.
    Code(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Ident(String),
    Number(String),
    Str(String),
    Interp(Vec<RawPart>),
    Sym(String),
    Newline,
    Comment(String),
    Eof,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub tok: Tok,
    pub line: usize,
    pub col: usize,
}

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('0') => out.push('\0'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Dzieli treść stringa interpolowanego na części tekst/kod.
/// marker: "#{...}" (Ruby), "${...}" (JS/Kotlin), "{...}" (Python f-string),
/// "$nazwa" (Kotlin) obsługiwane osobno flagą dollar_ident.
fn split_interp(raw: &str, open: &str, dollar_ident: bool) -> Vec<RawPart> {
    let mut parts = Vec::new();
    let mut text = String::new();
    let bytes: Vec<char> = raw.chars().collect();
    let open_chars: Vec<char> = open.chars().collect();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == '\\' && i + 1 < bytes.len() {
            text.push(bytes[i]);
            text.push(bytes[i + 1]);
            i += 2;
            continue;
        }
        if bytes[i..].starts_with(&open_chars) {
            // znajdź pasujący '}' z zagnieżdżeniem
            let mut depth = 1;
            let mut j = i + open_chars.len();
            let mut code = String::new();
            while j < bytes.len() && depth > 0 {
                match bytes[j] {
                    '{' => {
                        depth += 1;
                        code.push(bytes[j]);
                    }
                    '}' => {
                        depth -= 1;
                        if depth > 0 {
                            code.push(bytes[j]);
                        }
                    }
                    c => code.push(c),
                }
                j += 1;
            }
            if !text.is_empty() {
                parts.push(RawPart::Text(unescape(&text)));
                text.clear();
            }
            parts.push(RawPart::Code(code.trim().to_string()));
            i = j;
            continue;
        }
        if dollar_ident
            && bytes[i] == '$'
            && i + 1 < bytes.len()
            && (bytes[i + 1].is_ascii_alphabetic() || bytes[i + 1] == '_')
        {
            let mut j = i + 1;
            let mut name = String::new();
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == '_') {
                name.push(bytes[j]);
                j += 1;
            }
            if !text.is_empty() {
                parts.push(RawPart::Text(unescape(&text)));
                text.clear();
            }
            parts.push(RawPart::Code(name));
            i = j;
            continue;
        }
        text.push(bytes[i]);
        i += 1;
    }
    if !text.is_empty() {
        parts.push(RawPart::Text(unescape(&text)));
    }
    parts
}

pub fn tokenize(source: &str, lang: Language) -> Result<Vec<Token>, Error> {
    let chars: Vec<char> = source.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    let mut line = 1usize;
    let mut line_start = 0usize;
    let hash_comment = matches!(lang, Language::Python | Language::Ruby);

    while i < chars.len() {
        let c = chars[i];
        let col = i - line_start;
        if c == '\n' {
            tokens.push(Token { tok: Tok::Newline, line, col });
            i += 1;
            line += 1;
            line_start = i;
            continue;
        }
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        // komentarze
        if hash_comment && c == '#' {
            let mut text = String::new();
            i += 1;
            while i < chars.len() && chars[i] != '\n' {
                text.push(chars[i]);
                i += 1;
            }
            tokens.push(Token { tok: Tok::Comment(text.trim().to_string()), line, col });
            continue;
        }
        if !hash_comment && c == '/' && chars.get(i + 1) == Some(&'/') {
            let mut text = String::new();
            i += 2;
            while i < chars.len() && chars[i] != '\n' {
                text.push(chars[i]);
                i += 1;
            }
            tokens.push(Token { tok: Tok::Comment(text.trim().to_string()), line, col });
            continue;
        }
        if !hash_comment && c == '/' && chars.get(i + 1) == Some(&'*') {
            let start_line = line;
            i += 2;
            let mut text = String::new();
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                if chars[i] == '\n' {
                    line += 1;
                    line_start = i + 1;
                    text.push(' ');
                } else {
                    text.push(chars[i]);
                }
                i += 1;
            }
            i += 2;
            tokens.push(Token {
                tok: Tok::Comment(text.trim().to_string()),
                line: start_line,
                col,
            });
            continue;
        }
        // Python f-string: f"..." / f'...'
        let fstring = lang == Language::Python
            && (c == 'f' || c == 'F')
            && matches!(chars.get(i + 1), Some('"') | Some('\''));
        if fstring {
            i += 1;
        }
        let c = chars[i];
        if c == '"' || c == '\'' || (c == '`' && lang == Language::JavaScript) {
            let quote = c;
            let start_line = line;
            i += 1;
            let mut raw = String::new();
            let mut closed = false;
            while i < chars.len() {
                let ch = chars[i];
                if ch == '\\' && i + 1 < chars.len() {
                    raw.push(ch);
                    raw.push(chars[i + 1]);
                    i += 2;
                    continue;
                }
                if ch == quote {
                    closed = true;
                    i += 1;
                    break;
                }
                if ch == '\n' && quote != '`' {
                    break;
                }
                if ch == '\n' {
                    line += 1;
                    line_start = i + 1;
                }
                raw.push(ch);
                i += 1;
            }
            if !closed {
                return Err(Error::at(start_line, "unterminated string"));
            }
            let tok = if fstring {
                Tok::Interp(split_interp(&raw, "{", false))
            } else if quote == '`' {
                Tok::Interp(split_interp(&raw, "${", false))
            } else if quote == '"' && lang == Language::Ruby {
                Tok::Interp(split_interp(&raw, "#{", false))
            } else if quote == '"' && lang == Language::Kotlin {
                Tok::Interp(split_interp(&raw, "${", true))
            } else {
                Tok::Str(unescape(&raw))
            };
            // Interpolacja bez kodu to zwykły string.
            let tok = match tok {
                Tok::Interp(parts) if parts.iter().all(|p| matches!(p, RawPart::Text(_))) => {
                    let mut s = String::new();
                    for p in parts {
                        if let RawPart::Text(t) = p {
                            s.push_str(&t);
                        }
                    }
                    Tok::Str(s)
                }
                other => other,
            };
            tokens.push(Token { tok, line: start_line, col });
            continue;
        }
        if c.is_ascii_digit() {
            let mut num = String::new();
            let mut seen_dot = false;
            while i < chars.len() {
                let ch = chars[i];
                if ch.is_ascii_digit() || ch == '_' {
                    if ch != '_' {
                        num.push(ch);
                    }
                    i += 1;
                } else if ch == '.' && !seen_dot
                    && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit())
                {
                    seen_dot = true;
                    num.push(ch);
                    i += 1;
                } else {
                    break;
                }
            }
            // sufiksy typów: 42L, 1.5f, 10u32 — odrzucamy
            while i < chars.len() && (chars[i].is_ascii_alphabetic()) {
                i += 1;
            }
            tokens.push(Token { tok: Tok::Number(num), line, col });
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' || c == '$' && lang == Language::Ruby {
            let mut name = String::new();
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric() || chars[i] == '_' || chars[i] == '$')
            {
                name.push(chars[i]);
                i += 1;
            }
            // Ruby: puts? / empty? — '?' na końcu nazwy metody odrzucamy z nazwą
            tokens.push(Token { tok: Tok::Ident(name), line, col });
            continue;
        }
        // symbole, najdłuższe najpierw
        let rest: String = chars[i..].iter().take(3).collect();
        let syms = [
            "..=", "...", "**=", "//=", "==", "!=", "<=", ">=", "&&", "||", "+=", "-=", "*=",
            "/=", "%=", "++", "--", "->", "=>", "<<", ">>", "::", "**", "//", "..",
        ];
        let mut matched: Option<&str> = None;
        for s in syms {
            if rest.starts_with(s) {
                // "//" w językach z komentarzem // już obsłużone wyżej;
                // tu trafia tylko Python (floor div) i Ruby (rzadkie).
                matched = Some(s);
                break;
            }
        }
        if let Some(s) = matched {
            tokens.push(Token { tok: Tok::Sym(s.to_string()), line, col });
            i += s.len();
            continue;
        }
        if "(){}[],:;.=<>+-*/%!&|?".contains(c) {
            tokens.push(Token { tok: Tok::Sym(c.to_string()), line, col });
            i += 1;
            continue;
        }
        return Err(Error::at(line, &format!("unexpected character '{c}'")));
    }
    tokens.push(Token { tok: Tok::Eof, line, col: 0 });
    Ok(tokens)
}

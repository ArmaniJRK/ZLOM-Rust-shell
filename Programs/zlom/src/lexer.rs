//! Lekser ZLOM-a: zamienia linię tekstu na tokeny.
//!
//! Słowo (`Word`) składa się z części (`Part`), żeby ekspansja wiedziała,
//! co było w cudzysłowie, a co nie: w apostrofach nic się nie rozwija,
//! w cudzysłowie rozwijają się zmienne, ale nie glob ani dzielenie na pola.

#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    /// Tekst literalny. `quoted` = był w apostrofach/cudzysłowie albo po `\`.
    Lit { text: String, quoted: bool },
    /// `$VAR` albo `${VAR}`. `quoted` = w cudzysłowie (bez dzielenia na pola).
    Var { name: String, quoted: bool },
    /// `$?` — status ostatniej komendy.
    Status { quoted: bool },
    /// `$$` — PID powłoki.
    Pid { quoted: bool },
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Word {
    pub parts: Vec<Part>,
}

impl Word {
    /// Surowy tekst słowa, jeśli składa się tylko z literałów (np. nazwa komendy).
    pub fn as_literal(&self) -> Option<String> {
        let mut out = String::new();
        for part in &self.parts {
            match part {
                Part::Lit { text, .. } => out.push_str(text),
                _ => return None,
            }
        }
        Some(out)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    Word(Word),
    Pipe,       // |
    Or,         // ||
    And,        // &&
    Semi,       // ;
    Amp,        // &
    Gt,         // >
    GtGt,       // >>
    Lt,         // <
    ErrGt,      // 2>
    ErrGtGt,    // 2>>
}

pub fn tokenize(line: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = line.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0usize;

    while i < chars.len() {
        let c = chars[i];
        if c == ' ' || c == '\t' || c == '\r' || c == '\n' {
            i += 1;
            continue;
        }
        // Komentarz tylko na początku słowa.
        if c == '#' {
            break;
        }
        match c {
            '|' => {
                if chars.get(i + 1) == Some(&'|') {
                    tokens.push(Token::Or);
                    i += 2;
                } else {
                    tokens.push(Token::Pipe);
                    i += 1;
                }
            }
            '&' => {
                if chars.get(i + 1) == Some(&'&') {
                    tokens.push(Token::And);
                    i += 2;
                } else {
                    tokens.push(Token::Amp);
                    i += 1;
                }
            }
            ';' => {
                tokens.push(Token::Semi);
                i += 1;
            }
            '<' => {
                tokens.push(Token::Lt);
                i += 1;
            }
            '>' => {
                if chars.get(i + 1) == Some(&'>') {
                    tokens.push(Token::GtGt);
                    i += 2;
                } else {
                    tokens.push(Token::Gt);
                    i += 1;
                }
            }
            '2' if chars.get(i + 1) == Some(&'>') => {
                if chars.get(i + 2) == Some(&'>') {
                    tokens.push(Token::ErrGtGt);
                    i += 3;
                } else {
                    tokens.push(Token::ErrGt);
                    i += 2;
                }
            }
            _ => {
                let (word, next) = lex_word(&chars, i)?;
                tokens.push(Token::Word(word));
                i = next;
            }
        }
    }
    Ok(tokens)
}

fn is_word_end(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n' | '|' | '&' | ';' | '<' | '>')
}

/// Czyta jedno słowo od pozycji `start`, zwraca słowo i pozycję za nim.
fn lex_word(chars: &[char], start: usize) -> Result<(Word, usize), String> {
    let mut parts: Vec<Part> = Vec::new();
    let mut lit = String::new();
    let mut i = start;

    // Pomocniczo: zamknij bieżący literał przed dodaniem innej części.
    macro_rules! flush {
        ($quoted:expr) => {
            if !lit.is_empty() {
                parts.push(Part::Lit {
                    text: std::mem::take(&mut lit),
                    quoted: $quoted,
                });
            }
        };
    }

    while i < chars.len() {
        let c = chars[i];
        if is_word_end(c) {
            break;
        }
        match c {
            '\'' => {
                flush!(false);
                i += 1;
                let mut text = String::new();
                while i < chars.len() && chars[i] != '\'' {
                    text.push(chars[i]);
                    i += 1;
                }
                if i >= chars.len() {
                    return Err("brak zamykającego apostrofu".to_string());
                }
                i += 1; // zamykający apostrof
                parts.push(Part::Lit { text, quoted: true });
            }
            '"' => {
                flush!(false);
                i += 1;
                let mut text = String::new();
                let mut closed = false;
                while i < chars.len() {
                    let d = chars[i];
                    if d == '"' {
                        closed = true;
                        i += 1;
                        break;
                    }
                    if d == '\\' {
                        // W cudzysłowie \ działa tylko przed $ ` " \ i nową linią.
                        match chars.get(i + 1) {
                            Some(&n @ ('$' | '`' | '"' | '\\')) => {
                                text.push(n);
                                i += 2;
                            }
                            Some('\n') => i += 2,
                            _ => {
                                text.push('\\');
                                i += 1;
                            }
                        }
                        continue;
                    }
                    if d == '$' {
                        if !text.is_empty() {
                            parts.push(Part::Lit {
                                text: std::mem::take(&mut text),
                                quoted: true,
                            });
                        }
                        i = lex_dollar(chars, i, true, &mut parts, &mut text)?;
                        continue;
                    }
                    text.push(d);
                    i += 1;
                }
                if !closed {
                    return Err("brak zamykającego cudzysłowu".to_string());
                }
                // Nawet pusty cudzysłów "" to jedno puste pole.
                parts.push(Part::Lit { text, quoted: true });
            }
            '\\' => {
                flush!(false);
                match chars.get(i + 1) {
                    Some('\n') => i += 2,
                    Some(&n) => {
                        parts.push(Part::Lit {
                            text: n.to_string(),
                            quoted: true,
                        });
                        i += 2;
                    }
                    None => {
                        lit.push('\\');
                        i += 1;
                    }
                }
            }
            '$' => {
                flush!(false);
                let mut sink = String::new();
                i = lex_dollar(chars, i, false, &mut parts, &mut sink)?;
                if !sink.is_empty() {
                    lit.push_str(&sink);
                }
            }
            _ => {
                lit.push(c);
                i += 1;
            }
        }
    }
    flush!(false);
    Ok((Word { parts }, i))
}

/// Obsługuje `$...` od pozycji `i` (znak `$`). Zwraca pozycję za wyrażeniem.
/// Samotny `$` bez poprawnej nazwy trafia do `sink` jako literał.
fn lex_dollar(
    chars: &[char],
    i: usize,
    quoted: bool,
    parts: &mut Vec<Part>,
    sink: &mut String,
) -> Result<usize, String> {
    match chars.get(i + 1) {
        Some('?') => {
            parts.push(Part::Status { quoted });
            Ok(i + 2)
        }
        Some('$') => {
            parts.push(Part::Pid { quoted });
            Ok(i + 2)
        }
        Some('{') => {
            let mut j = i + 2;
            let mut name = String::new();
            while j < chars.len() && chars[j] != '}' {
                name.push(chars[j]);
                j += 1;
            }
            if j >= chars.len() {
                return Err("brak zamykającego } w ${...}".to_string());
            }
            if name == "?" {
                parts.push(Part::Status { quoted });
            } else if name == "$" {
                parts.push(Part::Pid { quoted });
            } else if is_valid_name(&name) {
                parts.push(Part::Var { name, quoted });
            } else {
                return Err(format!("nieprawidłowa nazwa zmiennej: ${{{name}}}"));
            }
            Ok(j + 1)
        }
        Some(&n) if n.is_ascii_alphabetic() || n == '_' => {
            let mut j = i + 1;
            let mut name = String::new();
            while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
                name.push(chars[j]);
                j += 1;
            }
            parts.push(Part::Var { name, quoted });
            Ok(j)
        }
        _ => {
            sink.push('$');
            Ok(i + 1)
        }
    }
}

pub fn is_valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<Word> {
        tokenize(line)
            .unwrap()
            .into_iter()
            .filter_map(|t| match t {
                Token::Word(w) => Some(w),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn operators_and_words() {
        let toks = tokenize("echo a | grep b && echo c; echo d &").unwrap();
        assert_eq!(toks.len(), 12);
        assert_eq!(toks[2], Token::Pipe);
        assert_eq!(toks[5], Token::And);
        assert_eq!(toks[8], Token::Semi);
        assert_eq!(toks[11], Token::Amp);
    }

    #[test]
    fn quotes_and_escapes() {
        let w = words(r#"echo 'a $HOME' "b $HOME" c\ d"#);
        assert_eq!(w[1].as_literal().unwrap(), "a $HOME");
        assert!(matches!(w[2].parts[1], Part::Var { quoted: true, .. }));
        assert_eq!(w[3].as_literal().unwrap(), "c d");
    }

    #[test]
    fn comment_and_redirects() {
        let toks = tokenize("echo x >out 2>>err # komentarz | nie").unwrap();
        assert_eq!(toks.len(), 6);
        assert_eq!(toks[2], Token::Gt);
        assert_eq!(toks[4], Token::ErrGtGt);
    }

    #[test]
    fn unclosed_quote_is_error() {
        assert!(tokenize("echo 'abc").is_err());
        assert!(tokenize("echo \"abc").is_err());
        assert!(tokenize("echo ${ABC").is_err());
    }

    #[test]
    fn status_and_braced_var() {
        let w = words("echo $? ${HOME}x");
        assert!(matches!(w[1].parts[0], Part::Status { .. }));
        assert!(matches!(&w[2].parts[0], Part::Var { name, .. } if name == "HOME"));
    }
}

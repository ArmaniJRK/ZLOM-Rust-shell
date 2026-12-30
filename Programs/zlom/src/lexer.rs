//! Lekser ZLOM-a: zamienia tekst (linię, skrypt, konstrukcję wielolinijkową)
//! na tokeny.
//!
//! Słowo (`Word`) składa się z części (`Part`), żeby ekspansja wiedziała,
//! co było w cudzysłowie, a co nie: w apostrofach nic się nie rozwija,
//! w cudzysłowie rozwijają się zmienne, ale nie glob ani dzielenie na pola.
//!
//! Błędy dzielą się na `Incomplete` (niedomknięty cudzysłów, `$(`, `${`,
//! heredoc — REPL dokłada kolejną linię z promptem PS2) i `Syntax`.

#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    /// Tekst literalny. `quoted` = był w apostrofach/cudzysłowie albo po `\`.
    Lit { text: String, quoted: bool },
    /// `$VAR`. `quoted` = w cudzysłowie (bez dzielenia na pola).
    Var { name: String, quoted: bool },
    /// `${...}` — surowa zawartość nawiasów, interpretuje ekspansja
    /// (tablice, `${#arr[@]}`, `${x:-domyślna}`, wycinanie itd.).
    Param { raw: String, quoted: bool },
    /// Parametry specjalne: `? $ # @ * ! - _ 0..9`.
    Special { kind: char, quoted: bool },
    /// `$(...)` albo backticki — skrypt do wykonania w podpowłoce.
    CmdSub { script: String, quoted: bool },
    /// `$((...))` — wyrażenie arytmetyczne.
    Arith { expr: String, quoted: bool },
    /// `(a b c)` w przypisaniu tablicy `arr=(a b c)`.
    ArrayLit { elems: Vec<Word> },
    /// `<(cmd)` / `>(cmd)` — podstawienie procesu, rozwija się do /dev/fd/N.
    ProcSub { script: String, output: bool },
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

    /// Literał bez żadnego cytowania — tak rozpoznajemy słowa kluczowe
    /// (`if`, `do`, ...) i nazwy w przypisaniach.
    pub fn as_unquoted_literal(&self) -> Option<String> {
        let mut out = String::new();
        for part in &self.parts {
            match part {
                Part::Lit {
                    text,
                    quoted: false,
                } => out.push_str(text),
                _ => return None,
            }
        }
        Some(out)
    }

    /// Przybliżona rekonstrukcja tekstu słowa (opis zadania, xtrace).
    pub fn raw_text(&self) -> String {
        let mut out = String::new();
        for part in &self.parts {
            match part {
                Part::Lit { text, .. } => out.push_str(text),
                Part::Var { name, .. } => {
                    out.push('$');
                    out.push_str(name);
                }
                Part::Param { raw, .. } => {
                    out.push_str("${");
                    out.push_str(raw);
                    out.push('}');
                }
                Part::Special { kind, .. } => {
                    out.push('$');
                    out.push(*kind);
                }
                Part::CmdSub { script, .. } => {
                    out.push_str("$(");
                    out.push_str(script);
                    out.push(')');
                }
                Part::Arith { expr, .. } => {
                    out.push_str("$((");
                    out.push_str(expr);
                    out.push_str("))");
                }
                Part::ProcSub { script, output } => {
                    out.push(if *output { '>' } else { '<' });
                    out.push('(');
                    out.push_str(script);
                    out.push(')');
                }
                Part::ArrayLit { elems } => {
                    out.push('(');
                    let texts: Vec<String> = elems.iter().map(|e| e.raw_text()).collect();
                    out.push_str(&texts.join(" "));
                    out.push(')');
                }
            }
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum RedirKind {
    Read,       // <
    Write,      // >
    Append,     // >>
    ReadWrite,  // <>
    Herestring, // <<<
    /// `2>&1`, `>&2`, `>&-` (None = zamknij).
    Dup(Option<i32>),
    /// `>&${COPROC[1]}`, `<&$fd` — numer fd z ekspansji słowa-celu
    /// (słowo stoi w Redirect.target, parser je dokleja).
    DupWord,
    /// `&>` / `&>>` — stdout i stderr do tego samego pliku.
    WriteBoth,
    AppendBoth,
    Heredoc {
        body: String,
        /// Czy rozwijać $zmienne w treści (delimiter bez cudzysłowu).
        expand: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct RedirOp {
    pub fd: Option<i32>,
    /// `{nazwa}>plik` — bash przydziela wolny fd >= 10 i zapisuje
    /// jego numer do zmiennej `nazwa`. Wtedy `fd` jest None.
    pub fd_var: Option<String>,
    pub kind: RedirKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    Word(Word),
    Pipe,     // |
    PipeBoth, // |&
    Or,       // ||
    And,      // &&
    Semi,     // ;
    DSemi,    // ;;  (case)
    SemiAmp,  // ;&  (case: wykonaj następną gałąź)
    DSemiAmp, // ;;& (case: sprawdź następne wzorce)
    Amp,      // &
    Newline,
    LParen,
    RParen,
    LBrace,
    RBrace,
    CondStart, // [[
    CondEnd,   // ]]
    /// `((wyrażenie))` — komenda arytmetyczna albo nagłówek `for ((...))`.
    ArithCmd(String),
    Redirect(RedirOp),
}

/// Pozycja w źródle (1-based): linia i kolumna początku tokenu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pos {
    pub line: usize,
    pub col: usize,
}

impl Pos {
    /// Przesuwa pozycję o początek segmentu w całym źródle
    /// (segment zaczyna się w linii `base_line`, kolumnie `base_col`).
    pub fn shifted(self, base_line: usize, base_col: usize) -> Pos {
        if self.line == 1 {
            Pos {
                line: base_line,
                col: base_col + self.col - 1,
            }
        } else {
            Pos {
                line: base_line + self.line - 1,
                col: self.col,
            }
        }
    }
}

impl std::fmt::Display for Pos {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "linia {}, kolumna {}", self.line, self.col)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum LexError {
    /// Wejście urwane w środku konstrukcji — można dokleić kolejną linię.
    Incomplete(String, Option<Pos>),
    Syntax(String, Option<Pos>),
}

impl LexError {
    pub fn message(&self) -> &str {
        match self {
            LexError::Incomplete(m, _) | LexError::Syntax(m, _) => m,
        }
    }
    pub fn is_incomplete(&self) -> bool {
        matches!(self, LexError::Incomplete(_, _))
    }
    pub fn pos(&self) -> Option<Pos> {
        match self {
            LexError::Incomplete(_, pos) | LexError::Syntax(_, pos) => *pos,
        }
    }
    /// Dokleja pozycję, jeśli błąd jeszcze jej nie ma (pozycja
    /// początku słowa/operatora, w którym błąd wystąpił).
    pub fn with_pos(mut self, pos: Pos) -> LexError {
        match &mut self {
            LexError::Incomplete(_, slot) | LexError::Syntax(_, slot) => {
                if slot.is_none() {
                    *slot = Some(pos);
                }
            }
        }
        self
    }
    /// Ten sam błąd z pozycją przesuniętą o początek segmentu.
    pub fn shifted(mut self, base_line: usize, base_col: usize) -> LexError {
        match &mut self {
            LexError::Incomplete(_, slot) | LexError::Syntax(_, slot) => {
                if let Some(pos) = slot {
                    *pos = pos.shifted(base_line, base_col);
                }
            }
        }
        self
    }
}

impl std::fmt::Display for LexError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.pos() {
            Some(pos) => write!(f, "{pos}: {}", self.message()),
            None => write!(f, "{}", self.message()),
        }
    }
}

fn incomplete(msg: &str) -> LexError {
    LexError::Incomplete(msg.to_string(), None)
}

pub fn tokenize(line: &str) -> Result<Vec<Token>, LexError> {
    Ok(tokenize_pos(line)?
        .into_iter()
        .map(|(token, _)| token)
        .collect())
}

/// Jak [`tokenize`], ale każdy token niesie pozycję (linia/kolumna)
/// swojego początku — do komunikatów błędów składni.
pub fn tokenize_pos(line: &str) -> Result<Vec<(Token, Pos)>, LexError> {
    let chars: Vec<char> = line.chars().collect();
    // Pozycja każdego znaku (i pozycji za ostatnim).
    let mut positions: Vec<Pos> = Vec::with_capacity(chars.len() + 1);
    let (mut pos_line, mut pos_col) = (1usize, 1usize);
    for c in &chars {
        positions.push(Pos {
            line: pos_line,
            col: pos_col,
        });
        if *c == '\n' {
            pos_line += 1;
            pos_col = 1;
        } else {
            pos_col += 1;
        }
    }
    positions.push(Pos {
        line: pos_line,
        col: pos_col,
    });
    let mut tokens: Vec<(Token, Pos)> = Vec::new();
    // Indeksy tokenów heredoc czekających na treść po znaku nowej linii,
    // wraz z delimiterem, flagą <<- (ucinanie tabulatorów) i pozycją.
    let mut pending_heredocs: Vec<(usize, String, bool, Pos)> = Vec::new();
    let mut in_cond = false;
    let mut expect_regex = false;
    let mut i = 0usize;

    macro_rules! push_tok {
        ($start:expr, $token:expr) => {
            tokens.push(($token, positions[$start]))
        };
    }
    while i < chars.len() {
        let c = chars[i];
        let start = i;
        if c == ' ' || c == '\t' || c == '\r' {
            i += 1;
            continue;
        }
        if c == '\n' {
            push_tok!(start, Token::Newline);
            i += 1;
            // Treści heredoców stoją po końcu linii z operatorem <<.
            for (idx, delim, strip_tabs, heredoc_pos) in std::mem::take(&mut pending_heredocs) {
                let (body, next) = read_heredoc_body(&chars, i, &delim, strip_tabs)
                    .map_err(|e| e.with_pos(heredoc_pos))?;
                i = next;
                if let Token::Redirect(op) = &mut tokens[idx].0 {
                    if let RedirKind::Heredoc { body: slot, .. } = &mut op.kind {
                        *slot = body;
                    }
                }
            }
            continue;
        }
        // Komentarz tylko na początku słowa.
        if c == '#' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        // Regex po =~ w [[ ]]: jedno słowo, też gdy zaczyna się od
        // ( | cyfry itd. (operatory w środku są literalne).
        if expect_regex {
            let (word, next) =
                lex_word(&chars, i, Mode::Regex).map_err(|e| e.with_pos(positions[start]))?;
            expect_regex = false;
            push_tok!(start, Token::Word(word));
            i = next;
            continue;
        }
        // Przekierowanie z przydziałem fd: {nazwa}>plik, {nazwa}<plik,
        // {nazwa}>&- (zamknij fd spod zmiennej) itd. jak w bashu.
        if c == '{' && !in_cond {
            if let Some((name, op_at)) = scan_fd_var(&chars, i) {
                let (op, next, heredoc) = lex_redirect(&chars, op_at, None, Some(name))
                    .map_err(|e| e.with_pos(positions[start]))?;
                if let Some((delim, strip)) = heredoc {
                    pending_heredocs.push((tokens.len(), delim, strip, positions[start]));
                }
                push_tok!(start, Token::Redirect(op));
                i = next;
                continue;
            }
        }
        // Przekierowanie z numerem fd: 2> 0< 2>> 2>&1 ...
        if c.is_ascii_digit() {
            let mut j = i;
            while j < chars.len() && chars[j].is_ascii_digit() {
                j += 1;
            }
            if j < chars.len() && (chars[j] == '>' || chars[j] == '<') {
                let fd: i32 = chars[i..j]
                    .iter()
                    .collect::<String>()
                    .parse()
                    .map_err(|_| LexError::Syntax("zły numer fd".to_string(), None))?;
                let (op, next, heredoc) = lex_redirect(&chars, j, Some(fd), None)
                    .map_err(|e| e.with_pos(positions[start]))?;
                if let Some((delim, strip)) = heredoc {
                    pending_heredocs.push((tokens.len(), delim, strip, positions[start]));
                }
                push_tok!(start, Token::Redirect(op));
                i = next;
                continue;
            }
        }
        match c {
            '|' => {
                if chars.get(i + 1) == Some(&'|') {
                    push_tok!(start, Token::Or);
                    i += 2;
                } else if chars.get(i + 1) == Some(&'&') {
                    push_tok!(start, Token::PipeBoth);
                    i += 2;
                } else {
                    push_tok!(start, Token::Pipe);
                    i += 1;
                }
            }
            '&' => {
                if chars.get(i + 1) == Some(&'&') {
                    push_tok!(start, Token::And);
                    i += 2;
                } else if chars.get(i + 1) == Some(&'>') {
                    if chars.get(i + 2) == Some(&'>') {
                        push_tok!(
                            start,
                            Token::Redirect(RedirOp {
                                fd: None,
                                fd_var: None,
                                kind: RedirKind::AppendBoth,
                            })
                        );
                        i += 3;
                    } else {
                        push_tok!(
                            start,
                            Token::Redirect(RedirOp {
                                fd: None,
                                fd_var: None,
                                kind: RedirKind::WriteBoth,
                            })
                        );
                        i += 2;
                    }
                } else {
                    push_tok!(start, Token::Amp);
                    i += 1;
                }
            }
            ';' => {
                if chars.get(i + 1) == Some(&';') && chars.get(i + 2) == Some(&'&') {
                    push_tok!(start, Token::DSemiAmp);
                    i += 3;
                } else if chars.get(i + 1) == Some(&';') {
                    push_tok!(start, Token::DSemi);
                    i += 2;
                } else if chars.get(i + 1) == Some(&'&') {
                    push_tok!(start, Token::SemiAmp);
                    i += 2;
                } else {
                    push_tok!(start, Token::Semi);
                    i += 1;
                }
            }
            '<' | '>' if chars.get(i + 1) == Some(&'(') && !in_cond => {
                let (word, next) =
                    lex_word(&chars, i, Mode::Normal).map_err(|e| e.with_pos(positions[start]))?;
                push_tok!(start, Token::Word(word));
                i = next;
            }
            '<' | '>' => {
                let (op, next, heredoc) = lex_redirect(&chars, i, None, None)
                    .map_err(|e| e.with_pos(positions[start]))?;
                if let Some((delim, strip)) = heredoc {
                    pending_heredocs.push((tokens.len(), delim, strip, positions[start]));
                }
                push_tok!(start, Token::Redirect(op));
                i = next;
            }
            '(' => {
                if chars.get(i + 1) == Some(&'(') {
                    match scan_arith(&chars, i + 2) {
                        Ok(Some((expr, next))) => {
                            push_tok!(start, Token::ArithCmd(expr));
                            i = next;
                            continue;
                        }
                        Ok(None) => {
                            // To nie arytmetyka, tylko zagnieżdżone podpowłoki.
                            push_tok!(start, Token::LParen);
                            i += 1;
                            continue;
                        }
                        Err(e) => return Err(e.with_pos(positions[start])),
                    }
                }
                push_tok!(start, Token::LParen);
                i += 1;
            }
            ')' => {
                push_tok!(start, Token::RParen);
                i += 1;
            }
            '{' if is_delimiter(chars.get(i + 1)) => {
                push_tok!(start, Token::LBrace);
                i += 1;
            }
            '}' if is_delimiter(chars.get(i + 1)) => {
                push_tok!(start, Token::RBrace);
                i += 1;
            }
            '[' if chars.get(i + 1) == Some(&'[') && is_delimiter(chars.get(i + 2)) => {
                push_tok!(start, Token::CondStart);
                in_cond = true;
                i += 2;
            }
            ']' if chars.get(i + 1) == Some(&']') && is_delimiter(chars.get(i + 2)) => {
                push_tok!(start, Token::CondEnd);
                in_cond = false;
                expect_regex = false;
                i += 2;
            }
            _ => {
                let mode = if expect_regex {
                    Mode::Regex
                } else {
                    Mode::Normal
                };
                let (word, next) =
                    lex_word(&chars, i, mode).map_err(|e| e.with_pos(positions[start]))?;
                expect_regex = in_cond && word.as_unquoted_literal().as_deref() == Some("=~");
                push_tok!(start, Token::Word(word));
                i = next;
            }
        }
    }
    if let Some((_, _, _, heredoc_pos)) = pending_heredocs.first() {
        return Err(incomplete("brak końca heredoca").with_pos(*heredoc_pos));
    }
    Ok(tokens)
}

/// `{nazwa}` tuż przed operatorem przekierowania `<`/`>`:
/// zwraca nazwę zmiennej i pozycję operatora. Inaczej None
/// (zwykłe słowo albo grupa `{ ...; }`).
fn scan_fd_var(chars: &[char], i: usize) -> Option<(String, usize)> {
    let mut j = i + 1;
    if j >= chars.len() || !(chars[j].is_ascii_alphabetic() || chars[j] == '_') {
        return None;
    }
    let name_start = j;
    while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
        j += 1;
    }
    if chars.get(j) != Some(&'}') {
        return None;
    }
    let op_at = j + 1;
    match chars.get(op_at) {
        Some('<') | Some('>') => {
            let name: String = chars[name_start..j].iter().collect();
            Some((name, op_at))
        }
        _ => None,
    }
}

fn is_delimiter(c: Option<&char>) -> bool {
    match c {
        None => true,
        Some(c) => matches!(
            c,
            ' ' | '\t' | '\r' | '\n' | ';' | '&' | '|' | '(' | ')' | '<' | '>'
        ),
    }
}

/// Operator przekierowania od pozycji `i` (znak `<` albo `>`).
/// Zwraca operator, pozycję za nim i ewentualny (delimiter, <<-) heredoca,
/// którego treść wczyta `tokenize` po końcu linii.
type LexRedirect = Result<(RedirOp, usize, Option<(String, bool)>), LexError>;

fn lex_redirect(chars: &[char], i: usize, fd: Option<i32>, fd_var: Option<String>) -> LexRedirect {
    // Przy {nazwa}>... numer fd przydziela wykonawca, nie lekser.
    let fd = if fd_var.is_some() { None } else { fd };
    let c = chars[i];
    let next = chars.get(i + 1).copied();
    if c == '>' {
        match next {
            Some('>') => Ok((
                RedirOp {
                    fd,
                    fd_var: fd_var.clone(),
                    kind: RedirKind::Append,
                },
                i + 2,
                None,
            )),
            Some('&') => {
                // >&2, 2>&1, >&-
                let mut j = i + 2;
                if chars.get(j) == Some(&'-') {
                    return Ok((
                        RedirOp {
                            fd: if fd_var.is_some() {
                                None
                            } else {
                                fd.or(Some(1))
                            },
                            fd_var: fd_var.clone(),
                            kind: RedirKind::Dup(None),
                        },
                        j + 1,
                        None,
                    ));
                }
                if chars.get(j) == Some(&'$') {
                    // >&${COPROC[1]} / >&$fd — cel dokleja parser.
                    return Ok((
                        RedirOp {
                            fd: if fd_var.is_some() {
                                None
                            } else {
                                fd.or(Some(1))
                            },
                            fd_var: fd_var.clone(),
                            kind: RedirKind::DupWord,
                        },
                        j,
                        None,
                    ));
                }
                let start = j;
                while j < chars.len() && chars[j].is_ascii_digit() {
                    j += 1;
                }
                if start == j {
                    // >&plik to w bashu to samo co &>plik.
                    return Ok((
                        RedirOp {
                            fd,
                            fd_var: fd_var.clone(),
                            kind: RedirKind::WriteBoth,
                        },
                        i + 2,
                        None,
                    ));
                }
                let target: i32 = chars[start..j]
                    .iter()
                    .collect::<String>()
                    .parse()
                    .map_err(|_| LexError::Syntax("zły numer fd".to_string(), None))?;
                Ok((
                    RedirOp {
                        fd: if fd_var.is_some() {
                            None
                        } else {
                            fd.or(Some(1))
                        },
                        fd_var: fd_var.clone(),
                        kind: RedirKind::Dup(Some(target)),
                    },
                    j,
                    None,
                ))
            }
            Some('|') => Ok((
                RedirOp {
                    fd,
                    fd_var: fd_var.clone(),
                    kind: RedirKind::Write,
                },
                i + 2,
                None,
            )),
            _ => Ok((
                RedirOp {
                    fd,
                    fd_var: fd_var.clone(),
                    kind: RedirKind::Write,
                },
                i + 1,
                None,
            )),
        }
    } else {
        match next {
            Some('<') => {
                if chars.get(i + 2) == Some(&'<') {
                    return Ok((
                        RedirOp {
                            fd,
                            fd_var: fd_var.clone(),
                            kind: RedirKind::Herestring,
                        },
                        i + 3,
                        None,
                    ));
                }
                // Heredoc: <<[-]DELIM, delimiter może być cytowany.
                let mut j = i + 2;
                let strip_tabs = if chars.get(j) == Some(&'-') {
                    j += 1;
                    true
                } else {
                    false
                };
                while j < chars.len() && (chars[j] == ' ' || chars[j] == '\t') {
                    j += 1;
                }
                let mut delim = String::new();
                let mut quoted = false;
                while j < chars.len() && !is_delimiter(Some(&chars[j])) {
                    match chars[j] {
                        '\'' | '"' => {
                            quoted = true;
                            let q = chars[j];
                            j += 1;
                            while j < chars.len() && chars[j] != q {
                                delim.push(chars[j]);
                                j += 1;
                            }
                            if j >= chars.len() {
                                return Err(incomplete("brak zamykającego cudzysłowu"));
                            }
                            j += 1;
                        }
                        '\\' => {
                            quoted = true;
                            if j + 1 < chars.len() {
                                delim.push(chars[j + 1]);
                                j += 2;
                            } else {
                                j += 1;
                            }
                        }
                        ch => {
                            delim.push(ch);
                            j += 1;
                        }
                    }
                }
                if delim.is_empty() {
                    return Err(LexError::Syntax(
                        "brak delimitera heredoca".to_string(),
                        None,
                    ));
                }
                Ok((
                    RedirOp {
                        fd,
                        fd_var: fd_var.clone(),
                        kind: RedirKind::Heredoc {
                            body: String::new(),
                            expand: !quoted,
                        },
                    },
                    j,
                    Some((delim, strip_tabs)),
                ))
            }
            Some('&') => {
                let mut j = i + 2;
                if chars.get(j) == Some(&'-') {
                    return Ok((
                        RedirOp {
                            fd: if fd_var.is_some() {
                                None
                            } else {
                                fd.or(Some(0))
                            },
                            fd_var: fd_var.clone(),
                            kind: RedirKind::Dup(None),
                        },
                        j + 1,
                        None,
                    ));
                }
                if chars.get(j) == Some(&'$') {
                    return Ok((
                        RedirOp {
                            fd: if fd_var.is_some() {
                                None
                            } else {
                                fd.or(Some(0))
                            },
                            fd_var: fd_var.clone(),
                            kind: RedirKind::DupWord,
                        },
                        j,
                        None,
                    ));
                }
                let start = j;
                while j < chars.len() && chars[j].is_ascii_digit() {
                    j += 1;
                }
                if start == j {
                    return Err(LexError::Syntax("brak fd po <&".to_string(), None));
                }
                let target: i32 = chars[start..j]
                    .iter()
                    .collect::<String>()
                    .parse()
                    .map_err(|_| LexError::Syntax("zły numer fd".to_string(), None))?;
                Ok((
                    RedirOp {
                        fd: if fd_var.is_some() {
                            None
                        } else {
                            fd.or(Some(0))
                        },
                        fd_var: fd_var.clone(),
                        kind: RedirKind::Dup(Some(target)),
                    },
                    j,
                    None,
                ))
            }
            Some('>') => Ok((
                RedirOp {
                    fd,
                    fd_var: fd_var.clone(),
                    kind: RedirKind::ReadWrite,
                },
                i + 2,
                None,
            )),
            _ => Ok((
                RedirOp {
                    fd,
                    fd_var: fd_var.clone(),
                    kind: RedirKind::Read,
                },
                i + 1,
                None,
            )),
        }
    }
}

fn read_heredoc_body(
    chars: &[char],
    mut i: usize,
    delim: &str,
    strip_tabs: bool,
) -> Result<(String, usize), LexError> {
    let mut body = String::new();
    loop {
        if i >= chars.len() {
            return Err(incomplete("brak końca heredoca"));
        }
        let start = i;
        while i < chars.len() && chars[i] != '\n' {
            i += 1;
        }
        let mut line: String = chars[start..i].iter().collect();
        if i < chars.len() {
            i += 1; // znak nowej linii
        }
        if strip_tabs {
            line = line.trim_start_matches('\t').to_string();
        }
        if line == delim {
            return Ok((body, i));
        }
        body.push_str(&line);
        body.push('\n');
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// Zwykłe słowo w linii komend.
    Normal,
    /// Fragment z `${x:-...}`: spacje i operatory są literalne,
    /// cytowanie i $ działają jak zwykle.
    Fragment,
    /// Treść heredoca: cytowanie nie działa, `\` tylko przed $ ` \ i \n.
    Heredoc,
    /// Wyrażenie regularne po =~ w [[ ]]: kończy je tylko biały znak,
    /// nawiasy i | są literalne, $ i cytowanie działają.
    Regex,
}

fn is_word_end(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t' | '\r' | '\n' | '|' | '&' | ';' | '<' | '>' | '(' | ')'
    )
}

/// Czyta jedno słowo od pozycji `start`, zwraca słowo i pozycję za nim.
fn lex_word(chars: &[char], start: usize, mode: Mode) -> Result<(Word, usize), LexError> {
    let mut parts: Vec<Part> = Vec::new();
    let mut lit = String::new();
    let mut i = start;
    // Głębokość grupy extglob ?(...) *(...) +(...) @(...) !(...):
    // w środku | ( ) spacje itd. są częścią słowa, a $ i cytowanie
    // działają normalnie.
    let mut extglob_depth = 0usize;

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
        let procsub_start = mode == Mode::Normal
            && extglob_depth == 0
            && matches!(c, '<' | '>')
            && chars.get(i + 1) == Some(&'(');
        if extglob_depth == 0
            && !procsub_start
            && ((mode == Mode::Normal && is_word_end(c))
                || (mode == Mode::Regex && matches!(c, ' ' | '\t' | '\r' | '\n')))
        {
            // Literał tablicy: arr=(a b c), arr+=(a), arr[2]=(...) nie istnieje,
            // ale nazwa= albo nazwa+= tuż przed ( otwiera listę elementów.
            if c == '(' && parts.is_empty() && is_array_assign_prefix(&lit) {
                flush!(false);
                let (elems, next) = lex_array_literal(chars, i)?;
                parts.push(Part::ArrayLit { elems });
                i = next;
                continue;
            }
            break;
        }
        if mode == Mode::Normal
            && matches!(c, '?' | '*' | '+' | '@' | '!')
            && chars.get(i + 1) == Some(&'(')
        {
            lit.push(c);
            lit.push('(');
            extglob_depth += 1;
            i += 2;
            continue;
        }
        if extglob_depth > 0 && matches!(c, '(' | ')') {
            if c == '(' {
                extglob_depth += 1;
            } else {
                extglob_depth -= 1;
            }
            lit.push(c);
            i += 1;
            continue;
        }
        match c {
            '<' | '>'
                if mode == Mode::Normal && extglob_depth == 0 && chars.get(i + 1) == Some(&'(') =>
            {
                flush!(false);
                // <( i $( mają tę samą długość prefiksu, więc skaner
                // podstawienia komendy działa bez zmian.
                let (script, next) = scan_cmdsub(chars, i)?;
                parts.push(Part::ProcSub {
                    script,
                    output: c == '>',
                });
                i = next;
            }
            '\'' if mode != Mode::Heredoc => {
                flush!(false);
                i += 1;
                let mut text = String::new();
                while i < chars.len() && chars[i] != '\'' {
                    text.push(chars[i]);
                    i += 1;
                }
                if i >= chars.len() {
                    return Err(incomplete("brak zamykającego apostrofu"));
                }
                i += 1;
                parts.push(Part::Lit { text, quoted: true });
            }
            '"' if mode != Mode::Heredoc => {
                flush!(false);
                i = lex_double_quote(chars, i, &mut parts)?;
            }
            '\\' => {
                if mode == Mode::Heredoc {
                    match chars.get(i + 1) {
                        Some(&n @ ('$' | '`' | '\\')) => {
                            lit.push(n);
                            i += 2;
                        }
                        Some('\n') => i += 2,
                        _ => {
                            lit.push('\\');
                            i += 1;
                        }
                    }
                } else {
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
                        None => return Err(incomplete("ukośnik na końcu linii")),
                    }
                }
            }
            '`' => {
                flush!(false);
                let (script, next) = scan_backtick(chars, i)?;
                parts.push(Part::CmdSub {
                    script,
                    quoted: false,
                });
                i = next;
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
    if extglob_depth > 0 {
        return Err(incomplete("brak zamykającego ) w extglob"));
    }
    flush!(false);
    Ok((Word { parts }, i))
}

fn is_array_assign_prefix(lit: &str) -> bool {
    match lit.strip_suffix('=') {
        Some(base) => is_valid_name(base.strip_suffix('+').unwrap_or(base)),
        None => false,
    }
}

/// `(elem elem ...)` — elementy to słowa, mogą być wielolinijkowe,
/// w formie `[indeks]=wartość` też (rozpoznaje ekspansja przypisania).
fn lex_array_literal(chars: &[char], start: usize) -> Result<(Vec<Word>, usize), LexError> {
    let mut elems = Vec::new();
    let mut i = start + 1; // za (
    loop {
        // Białe znaki, nowe linie i komentarze między elementami.
        loop {
            while i < chars.len() && matches!(chars[i], ' ' | '\t' | '\r' | '\n') {
                i += 1;
            }
            if i < chars.len() && chars[i] == '#' {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            break;
        }
        if i >= chars.len() {
            return Err(incomplete("brak zamykającego ) w tablicy"));
        }
        if chars[i] == ')' {
            return Ok((elems, i + 1));
        }
        let (word, next) = lex_word(chars, i, Mode::Normal)?;
        if next == i {
            return Err(LexError::Syntax(
                format!("nieoczekiwany znak w tablicy: {}", chars[i]),
                None,
            ));
        }
        elems.push(word);
        i = next;
    }
}

/// Cudzysłów od pozycji `i` (znak `"`): dopisuje części do `parts`,
/// zwraca pozycję za zamykającym cudzysłowem.
fn lex_double_quote(
    chars: &[char],
    mut i: usize,
    parts: &mut Vec<Part>,
) -> Result<usize, LexError> {
    i += 1;
    let parts_at_start = parts.len();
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
        if d == '$' || d == '`' {
            if !text.is_empty() {
                parts.push(Part::Lit {
                    text: std::mem::take(&mut text),
                    quoted: true,
                });
            }
            if d == '`' {
                let (script, next) = scan_backtick(chars, i)?;
                parts.push(Part::CmdSub {
                    script,
                    quoted: true,
                });
                i = next;
            } else {
                let mut sink = String::new();
                i = lex_dollar(chars, i, true, parts, &mut sink)?;
                text.push_str(&sink);
            }
            continue;
        }
        text.push(d);
        i += 1;
    }
    if !closed {
        return Err(incomplete("brak zamykającego cudzysłowu"));
    }
    // Pusty cudzysłów "" to jedno puste pole, ale po "$@" / "${arr[@]}"
    // nie dokładamy pustego literału — pusta lista ma dać zero pól.
    if !text.is_empty() || parts.len() == parts_at_start {
        parts.push(Part::Lit { text, quoted: true });
    }
    Ok(i)
}

/// Obsługuje `$...` od pozycji `i` (znak `$`). Zwraca pozycję za wyrażeniem.
/// Samotny `$` bez poprawnej nazwy trafia do `sink` jako literał.
fn lex_dollar(
    chars: &[char],
    i: usize,
    quoted: bool,
    parts: &mut Vec<Part>,
    sink: &mut String,
) -> Result<usize, LexError> {
    match chars.get(i + 1) {
        Some('(') => {
            if chars.get(i + 2) == Some(&'(') {
                if let Some((expr, next)) = scan_arith(chars, i + 3)? {
                    parts.push(Part::Arith { expr, quoted });
                    return Ok(next);
                }
                // Nie arytmetyka: $((cmd); ...) — zwykłe podstawienie komendy.
            }
            let (script, next) = scan_cmdsub(chars, i)?;
            parts.push(Part::CmdSub { script, quoted });
            Ok(next)
        }
        Some('{') => {
            let (raw, next) = scan_braced(chars, i)?;
            parts.push(Part::Param { raw, quoted });
            Ok(next)
        }
        Some('\'') if !quoted => {
            // $'...' — cytowanie ANSI-C.
            let mut j = i + 2;
            let mut text = String::new();
            loop {
                if j >= chars.len() {
                    return Err(incomplete("brak zamykającego apostrofu"));
                }
                match chars[j] {
                    '\'' => {
                        j += 1;
                        break;
                    }
                    '\\' => {
                        let (ch, next) = ansi_escape(chars, j)?;
                        if let Some(ch) = ch {
                            text.push(ch);
                        }
                        j = next;
                    }
                    c => {
                        text.push(c);
                        j += 1;
                    }
                }
            }
            parts.push(Part::Lit { text, quoted: true });
            Ok(j)
        }
        Some('"') if !quoted => {
            // $"..." — jak zwykły cudzysłów (bez lokalizacji).
            lex_double_quote(chars, i + 1, parts)
        }
        Some(&n)
            if matches!(n, '?' | '$' | '#' | '@' | '*' | '!' | '-' | '_') || n.is_ascii_digit() =>
        {
            parts.push(Part::Special { kind: n, quoted });
            Ok(i + 2)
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

fn ansi_escape(chars: &[char], i: usize) -> Result<(Option<char>, usize), LexError> {
    // chars[i] == '\\'
    let n = match chars.get(i + 1) {
        Some(&n) => n,
        None => return Err(incomplete("brak zamykającego apostrofu")),
    };
    let simple = match n {
        'n' => Some('\n'),
        't' => Some('\t'),
        'r' => Some('\r'),
        'a' => Some('\x07'),
        'b' => Some('\x08'),
        'e' | 'E' => Some('\x1b'),
        'f' => Some('\x0c'),
        'v' => Some('\x0b'),
        '\\' => Some('\\'),
        '\'' => Some('\''),
        '"' => Some('"'),
        '?' => Some('?'),
        _ => None,
    };
    if let Some(ch) = simple {
        return Ok((Some(ch), i + 2));
    }
    match n {
        'x' => {
            let mut j = i + 2;
            let mut value = 0u32;
            let mut digits = 0;
            while j < chars.len() && digits < 2 {
                match chars[j].to_digit(16) {
                    Some(d) => {
                        value = value * 16 + d;
                        digits += 1;
                        j += 1;
                    }
                    None => break,
                }
            }
            if digits == 0 {
                return Ok((Some('x'), i + 2));
            }
            Ok((char::from_u32(value), j))
        }
        '0'..='7' => {
            let mut j = i + 1;
            let mut value = 0u32;
            let mut digits = 0;
            while j < chars.len() && digits < 3 {
                match chars[j].to_digit(8) {
                    Some(d) => {
                        value = value * 8 + d;
                        digits += 1;
                        j += 1;
                    }
                    None => break,
                }
            }
            Ok((char::from_u32(value), j))
        }
        'u' | 'U' => {
            let max = if n == 'u' { 4 } else { 8 };
            let mut j = i + 2;
            let mut value = 0u32;
            let mut digits = 0;
            while j < chars.len() && digits < max {
                match chars[j].to_digit(16) {
                    Some(d) => {
                        value = value * 16 + d;
                        digits += 1;
                        j += 1;
                    }
                    None => break,
                }
            }
            Ok((char::from_u32(value), j))
        }
        _ => Ok((Some(n), i + 2)),
    }
}

/// Skanuje wyrażenie arytmetyczne po `((` (pozycja `start` = pierwszy znak
/// wyrażenia). Zwraca treść i pozycję za `))`, albo `None`, gdy to nie
/// arytmetyka, tylko zagnieżdżona podpowłoka (`$((echo hi); ...)`):
/// pojedyncze `)` na głębokości 0 bez drugiego `)` za nim.
fn scan_arith(chars: &[char], start: usize) -> Result<Option<(String, usize)>, LexError> {
    let mut depth = 1usize;
    let mut i = start;
    while i < chars.len() {
        match chars[i] {
            '\'' => {
                i += 1;
                while i < chars.len() && chars[i] != '\'' {
                    i += 1;
                }
                if i >= chars.len() {
                    return Err(incomplete("brak zamykającego apostrofu"));
                }
                i += 1;
            }
            '"' => {
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    if chars[i] == '\\' {
                        i += 1;
                    }
                    i += 1;
                }
                if i >= chars.len() {
                    return Err(incomplete("brak zamykającego cudzysłowu"));
                }
                i += 1;
            }
            '(' => {
                depth += 1;
                i += 1;
            }
            ')' => {
                depth -= 1;
                if depth == 0 {
                    if chars.get(i + 1) == Some(&')') {
                        let expr: String = chars[start..i].iter().collect();
                        return Ok(Some((expr, i + 2)));
                    }
                    return Ok(None);
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    Err(incomplete("brak zamykającego ))"))
}

/// Skanuje `$(...)` od znaku `$`. Zwraca skrypt i pozycję za `)`.
/// Pilnuje cytowania, backticków, zagnieżdżonych $( ) i ${ }.
fn scan_cmdsub(chars: &[char], start: usize) -> Result<(String, usize), LexError> {
    #[derive(Clone, Copy, PartialEq)]
    enum Ctx {
        Normal,
        Single,
        Double,
        Backtick,
    }
    let mut stack: Vec<Ctx> = vec![Ctx::Normal];
    let mut paren_depth = 1usize;
    let mut brace_depth = 0usize;
    let mut i = start + 2;
    while i < chars.len() {
        let c = chars[i];
        match stack.last().copied().unwrap_or(Ctx::Normal) {
            Ctx::Single => {
                if c == '\'' {
                    stack.pop();
                }
                i += 1;
            }
            Ctx::Backtick => {
                if c == '\\' {
                    i += 2;
                } else {
                    if c == '`' {
                        stack.pop();
                    }
                    i += 1;
                }
            }
            Ctx::Double => match c {
                '"' => {
                    stack.pop();
                    i += 1;
                }
                '\\' => i += 2,
                '`' => {
                    stack.push(Ctx::Backtick);
                    i += 1;
                }
                '$' if chars.get(i + 1) == Some(&'(') => {
                    paren_depth += 1;
                    stack.push(Ctx::Normal);
                    i += 2;
                }
                '$' if chars.get(i + 1) == Some(&'{') => {
                    brace_depth += 1;
                    i += 2;
                }
                '}' if brace_depth > 0 => {
                    brace_depth -= 1;
                    i += 1;
                }
                _ => i += 1,
            },
            Ctx::Normal => match c {
                '\'' => {
                    stack.push(Ctx::Single);
                    i += 1;
                }
                '"' => {
                    stack.push(Ctx::Double);
                    i += 1;
                }
                '`' => {
                    stack.push(Ctx::Backtick);
                    i += 1;
                }
                '\\' => i += 2,
                '#' if i == start + 2
                    || matches!(chars[i - 1], ' ' | '\t' | '\n' | ';' | '|' | '&' | '(') =>
                {
                    while i < chars.len() && chars[i] != '\n' {
                        i += 1;
                    }
                }
                '$' if chars.get(i + 1) == Some(&'{') => {
                    brace_depth += 1;
                    i += 2;
                }
                '}' if brace_depth > 0 => {
                    brace_depth -= 1;
                    i += 1;
                }
                '(' => {
                    paren_depth += 1;
                    i += 1;
                }
                ')' => {
                    paren_depth -= 1;
                    if paren_depth == 0 {
                        let script: String = chars[start + 2..i].iter().collect();
                        return Ok((script, i + 1));
                    }
                    if stack.len() > 1 {
                        stack.pop();
                    }
                    i += 1;
                }
                _ => i += 1,
            },
        }
    }
    Err(incomplete("brak zamykającego ) w $(...)"))
}

/// Skanuje `${...}` od znaku `$`. Zwraca surową zawartość i pozycję za `}`.
fn scan_braced(chars: &[char], start: usize) -> Result<(String, usize), LexError> {
    let mut depth = 1usize;
    let mut i = start + 2;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 2,
            '\'' => {
                i += 1;
                while i < chars.len() && chars[i] != '\'' {
                    i += 1;
                }
                if i >= chars.len() {
                    return Err(incomplete("brak zamykającego apostrofu"));
                }
                i += 1;
            }
            '"' => {
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    if chars[i] == '\\' {
                        i += 1;
                    }
                    i += 1;
                }
                if i >= chars.len() {
                    return Err(incomplete("brak zamykającego cudzysłowu"));
                }
                i += 1;
            }
            '$' if chars.get(i + 1) == Some(&'(') => {
                // $(...) w środku może zawierać } — przeskocz całe.
                let (_, next) = scan_cmdsub(chars, i)?;
                i = next;
            }
            '$' if chars.get(i + 1) == Some(&'{') => {
                depth += 1;
                i += 2;
            }
            '}' => {
                depth -= 1;
                if depth == 0 {
                    let raw: String = chars[start + 2..i].iter().collect();
                    return Ok((raw, i + 1));
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    Err(incomplete("brak zamykającego } w ${...}"))
}

/// Skanuje backticki od znaku `` ` ``. W środku `\` zachowuje znaczenie
/// tylko przed `$`, `` ` `` i `\` (jak w bashu).
fn scan_backtick(chars: &[char], start: usize) -> Result<(String, usize), LexError> {
    let mut script = String::new();
    let mut i = start + 1;
    while i < chars.len() {
        match chars[i] {
            '`' => return Ok((script, i + 1)),
            '\\' => match chars.get(i + 1) {
                Some(&n @ ('$' | '`' | '\\')) => {
                    script.push(n);
                    i += 2;
                }
                _ => {
                    script.push('\\');
                    i += 1;
                }
            },
            c => {
                script.push(c);
                i += 1;
            }
        }
    }
    Err(incomplete("brak zamykającego backticka"))
}

/// Leksuje fragment tekstu jako jedno słowo: `${x:-a b}` (wartość domyślna)
/// albo treść heredoca. Spacje nie dzielą słowa.
pub fn lex_fragment(text: &str) -> Result<Word, LexError> {
    let chars: Vec<char> = text.chars().collect();
    let (word, _) = lex_word(&chars, 0, Mode::Fragment)?;
    Ok(word)
}

pub fn lex_heredoc_body(text: &str) -> Result<Word, LexError> {
    let chars: Vec<char> = text.chars().collect();
    let (word, _) = lex_word(&chars, 0, Mode::Heredoc)?;
    Ok(word)
}

pub fn is_valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Nazwa funkcji: jak zmienna, ale bash dopuszcza też `-` i `.`.
pub fn is_valid_function_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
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
        assert!(matches!(&toks[2], Token::Redirect(op) if op.kind == RedirKind::Write));
        assert!(
            matches!(&toks[4], Token::Redirect(op) if op.fd == Some(2) && op.kind == RedirKind::Append)
        );
    }

    #[test]
    fn unclosed_is_incomplete() {
        assert!(tokenize("echo 'abc").unwrap_err().is_incomplete());
        assert!(tokenize("echo \"abc").unwrap_err().is_incomplete());
        assert!(tokenize("echo ${ABC").unwrap_err().is_incomplete());
        assert!(tokenize("echo $(abc").unwrap_err().is_incomplete());
        assert!(tokenize("echo `abc").unwrap_err().is_incomplete());
        assert!(tokenize("echo abc\\").unwrap_err().is_incomplete());
    }

    #[test]
    fn special_params_and_braced() {
        let w = words("echo $? $1 $@ $# ${HOME}x ${arr[0]}");
        assert!(matches!(w[1].parts[0], Part::Special { kind: '?', .. }));
        assert!(matches!(w[2].parts[0], Part::Special { kind: '1', .. }));
        assert!(matches!(w[3].parts[0], Part::Special { kind: '@', .. }));
        assert!(matches!(w[5].parts[0], Part::Param { ref raw, .. } if raw == "HOME"));
        assert!(matches!(w[6].parts[0], Part::Param { ref raw, .. } if raw == "arr[0]"));
    }

    #[test]
    fn cmdsub_arith_backtick() {
        let w = words("echo $(echo $(echo x)) $((1 + 2)) `echo y`");
        assert!(
            matches!(&w[1].parts[0], Part::CmdSub { script, .. } if script == "echo $(echo x)")
        );
        assert!(matches!(&w[2].parts[0], Part::Arith { expr, .. } if expr == "1 + 2"));
        assert!(matches!(&w[3].parts[0], Part::CmdSub { script, .. } if script == "echo y"));
        // $((cmd); ...) to podstawienie komendy z podpowłoką, nie arytmetyka.
        let w = words("echo $((echo hi); echo yo)");
        assert!(
            matches!(&w[1].parts[0], Part::CmdSub { script, .. } if script == "(echo hi); echo yo")
        );
    }

    #[test]
    fn array_literal_and_arith_cmd() {
        let w = words("arr=(a 'b c' $x)");
        assert!(matches!(&w[0].parts[1], Part::ArrayLit { elems } if elems.len() == 3));
        let toks = tokenize("((i = 0; i < 3; i++))").unwrap();
        assert!(matches!(&toks[0], Token::ArithCmd(expr) if expr == "i = 0; i < 3; i++"));
        // Zagnieżdżona podpowłoka to nie arytmetyka.
        let toks = tokenize("((echo hi); echo yo)").unwrap();
        assert_eq!(toks[0], Token::LParen);
    }

    #[test]
    fn heredoc_and_herestring() {
        let toks = tokenize("cat <<EOF\nwitaj $HOME\nEOF\necho koniec").unwrap();
        let body = toks.iter().find_map(|t| match t {
            Token::Redirect(op) => match &op.kind {
                RedirKind::Heredoc { body, expand } => Some((body.clone(), *expand)),
                _ => None,
            },
            _ => None,
        });
        assert_eq!(body, Some(("witaj $HOME\n".to_string(), true)));
        let toks = tokenize("cat <<<'tekst'").unwrap();
        assert!(matches!(&toks[1], Token::Redirect(op) if op.kind == RedirKind::Herestring));
        assert!(tokenize("cat <<EOF\nbrak konca\n")
            .unwrap_err()
            .is_incomplete());
    }

    #[test]
    fn extglob_and_dup_word() {
        // extglob to jedno słowo, też w case i [[ == ]].
        let w = words("echo @(a|b).txt !(x*)");
        assert_eq!(w[1].as_literal().unwrap(), "@(a|b).txt");
        assert_eq!(w[2].as_literal().unwrap(), "!(x*)");
        assert!(tokenize("echo @(a|b").unwrap_err().is_incomplete());
        // >&${COPROC[1]}: operator DupWord + słowo celu.
        let toks = tokenize("echo hi >&${COPROC[1]}; read x <&${COPROC[0]}").unwrap();
        assert!(matches!(&toks[2], Token::Redirect(op) if op.kind == RedirKind::DupWord));
        assert!(matches!(&toks[7], Token::Redirect(op) if op.kind == RedirKind::DupWord));
    }

    #[test]
    fn token_positions_and_fd_var() {
        let toks = tokenize_pos("echo a\n  echo b | cat").unwrap();
        assert_eq!(toks[0].1, Pos { line: 1, col: 1 });
        assert_eq!(toks[3].1, Pos { line: 2, col: 3 });
        assert_eq!(toks[5].1, Pos { line: 2, col: 10 });
        // Błąd leksera niesie pozycję początku słowa.
        let err = tokenize("echo \"abc").unwrap_err();
        assert_eq!(err.pos(), Some(Pos { line: 1, col: 6 }));
        // {fd}>plik to przekierowanie z przydziałem, nie grupa.
        let toks = tokenize("exec {fd}>out {in}<in.txt").unwrap();
        assert!(matches!(&toks[1], Token::Redirect(op) if op.fd_var.as_deref() == Some("fd")));
        assert!(matches!(&toks[3], Token::Redirect(op) if op.fd_var.as_deref() == Some("in")));
        // Zwykła grupa i słowo {fd} bez operatora zostają jak były.
        let toks = tokenize("{ echo hi; }").unwrap();
        assert_eq!(toks[0], Token::LBrace);
    }

    #[test]
    fn dup_redirects() {
        let toks = tokenize("cmd >out 2>&1 >&2").unwrap();
        assert!(
            matches!(&toks[3], Token::Redirect(op) if op.fd == Some(2) && op.kind == RedirKind::Dup(Some(1)))
        );
        assert!(
            matches!(&toks[4], Token::Redirect(op) if op.fd == Some(1) && op.kind == RedirKind::Dup(Some(2)))
        );
    }
}

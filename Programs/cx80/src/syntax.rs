//! Frontend CX80: pomieszana składnia 11 języków w jednym programie.
//!
//! CX80 — język x11: kuma wszystko, pisze wszystko (nazwa CX80
//! zostaje, marka C+x8+0; od 0.3.0 w środku 11 rdzeni: 8 z
//! Translations plus go/java/php tylko w CX80). Jedna przestrzeń
//! nazw: zmienna ustawiona składnią Pythona jest widoczna w linii
//! składni Rusta/MOULD/Ruby/Node, funkcja zdefiniowana jedną
//! składnią jest wywoływalna inną (`def dodaj(a, b):` i potem
//! `dodaj[1, 2]` oraz `println!("{}", dodaj(3, 4))`). Nawiasy `()`
//! i `[]` są wymienne przy wywołaniach, bloki to `{}` albo wcięcia
//! albo `end`, komentarze `#`, `//` i `/* */`, średniki opcjonalne.
//!
//! Podzbiór zgodny z IR Translations: zmienne, funkcje, if/while/
//! for, print we wszystkich smakach, listy, interpolacje stringów.
//! Poza podzbiorem (klasy, async, generyki, domknięcia) — jasny
//! błąd z numerem linii, bez zgadywania. AST generuje kanoniczny
//! Python, a Translations tłumaczy go dalej na Rust (build/run)
//! i na każdy z 8 języków Translations (`cx80 emit`); emit go/java/php
//! robią własne generatory w tym module (`to_go`/`to_java`/`to_php`).

use std::collections::BTreeSet;

// ---------------------------------------------------------------------
// AST
// ---------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Lit(String),
    Expr(Box<Expr>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    pub kind: ExprKind,
    pub line: usize,
}

impl Expr {
    fn new(kind: ExprKind, line: usize) -> Self {
        Expr { kind, line }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExprKind {
    Int(i64),
    Float(String),
    Str(Vec<Part>),
    Bool(bool),
    Null,
    Var(String),
    List(Vec<Expr>),
    Index(Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
    /// `nazwa[args]` — wywołanie stylem MOULD albo indeksowanie;
    /// rozstrzygane po zebraniu nazw funkcji (jedna przestrzeń nazw).
    Bracket(String, Vec<Expr>),
    Bin(Box<Expr>, String, Box<Expr>),
    Unary(String, Box<Expr>),
    Len(Box<Expr>),
    Input,
    Pop(Box<Expr>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stmt {
    pub kind: StmtKind,
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StmtKind {
    Assign(String, Expr),
    AugAssign(String, String, Expr),
    Print(Vec<Part>),
    If(Vec<(Expr, Vec<Stmt>)>, Option<Vec<Stmt>>),
    While(Expr, Vec<Stmt>),
    ForRange {
        var: String,
        start: Expr,
        end: Expr,
        step: Option<Expr>,
        inclusive: bool,
        body: Vec<Stmt>,
    },
    ForEach {
        var: String,
        iter: Expr,
        body: Vec<Stmt>,
    },
    Return(Option<Expr>),
    Break,
    Continue,
    CallStmt(Expr),
    Append(String, Expr),
}

#[derive(Debug, Clone, PartialEq)]
pub struct FuncDef {
    pub name: String,
    pub params: Vec<String>,
    pub body: Vec<Stmt>,
    pub line: usize,
    pub origin: String,
    pub module: Option<String>,
}

/// Wpis mapy składni: która linia, jaką składnią napisana, co to jest.
#[derive(Debug, Clone, PartialEq)]
pub struct SyntaxEntry {
    pub line: usize,
    pub origin: String,
    pub kind: String,
    pub module: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Program {
    pub functions: Vec<FuncDef>,
    pub body: Vec<Stmt>,
    pub map: Vec<SyntaxEntry>,
}

// ---------------------------------------------------------------------
// Lekser
// ---------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum RawPart {
    Lit(String),
    ExprSrc(String),
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Int(i64),
    Float(String),
    Str(Vec<RawPart>),
    Sym(String),
    Newline,
    Eof,
}

#[derive(Debug, Clone)]
struct Token {
    tok: Tok,
    line: usize,
    indent: usize,
    first_in_line: bool,
}

struct Lexed {
    tokens: Vec<Token>,
    comments: Vec<(usize, &'static str)>,
}

fn unescape_char(c: char, out: &mut String) {
    match c {
        'n' => out.push('\n'),
        't' => out.push('\t'),
        'r' => out.push('\r'),
        '0' => out.push('\0'),
        '\\' => out.push('\\'),
        '"' => out.push('"'),
        '\'' => out.push('\''),
        '`' => out.push('`'),
        '$' => out.push('$'),
        '{' => out.push('{'),
        '}' => out.push('}'),
        '#' => out.push('#'),
        '%' => out.push('%'),
        other => {
            out.push('\\');
            out.push(other);
        }
    }
}

struct Lexer {
    chars: Vec<char>,
    pos: usize,
    line: usize,
    line_indent: usize,
    at_line_start: bool,
    comments: Vec<(usize, &'static str)>,
    src_name: String,
}

impl Lexer {
    fn new(source: &str, src_name: &str, line_offset: usize) -> Self {
        Lexer {
            chars: source.chars().collect(),
            pos: 0,
            line: line_offset,
            line_indent: 0,
            at_line_start: true,
            comments: Vec::new(),
            src_name: src_name.to_string(),
        }
    }
    fn err(&self, msg: &str) -> String {
        format!("{}:{}: {msg}", self.src_name, self.line)
    }
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }
    fn peek2(&self) -> Option<char> {
        self.chars.get(self.pos + 1).copied()
    }
    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += 1;
        if c == '\n' {
            self.line += 1;
            self.at_line_start = true;
            self.line_indent = 0;
        }
        Some(c)
    }

    fn lex_string(&mut self, quote: char, fstring: bool, raw: bool) -> Result<Tok, String> {
        // potrójny cudzysłów Pythona
        let triple = self.peek() == Some(quote) && self.peek2() == Some(quote);
        if triple {
            self.bump();
            self.bump();
        }
        let mut parts: Vec<RawPart> = Vec::new();
        let mut lit = String::new();
        let interp = quote != '\'';
        loop {
            let c = match self.peek() {
                Some(c) => c,
                None => return Err(self.err("niedomknięty string")),
            };
            if c == quote {
                if triple {
                    if self.peek2() == Some(quote)
                        && self.chars.get(self.pos + 2).copied() == Some(quote)
                    {
                        self.bump();
                        self.bump();
                        self.bump();
                        break;
                    }
                } else {
                    self.bump();
                    break;
                }
            }
            if c == '\n' && !triple {
                return Err(self.err("niedomknięty string (koniec linii)"));
            }
            // interpolacje: ${...}, #{...}, f-string {...}, kotlin $nazwa
            if interp && !raw {
                let is_dollar_brace = c == '$' && self.peek2() == Some('{');
                let is_hash_brace = c == '#' && self.peek2() == Some('{');
                // PHP: "{$x}" — klamra przed dolarem
                let is_php_brace = c == '{' && self.peek2() == Some('$');
                let is_f_brace = fstring && c == '{' && self.peek2() != Some('{');
                if is_dollar_brace || is_hash_brace || is_f_brace || is_php_brace {
                    if is_f_brace || is_php_brace {
                        self.bump();
                    } else {
                        self.bump();
                        self.bump();
                    }
                    let expr_src = self.lex_interp_expr()?;
                    if !lit.is_empty() {
                        parts.push(RawPart::Lit(std::mem::take(&mut lit)));
                    }
                    parts.push(RawPart::ExprSrc(expr_src));
                    continue;
                }
                if fstring && c == '{' && self.peek2() == Some('{') {
                    self.bump();
                    self.bump();
                    lit.push('{');
                    continue;
                }
                if fstring && c == '}' && self.peek2() == Some('}') {
                    self.bump();
                    self.bump();
                    lit.push('}');
                    continue;
                }
                if c == '$'
                    && quote == '"'
                    && self
                        .peek2()
                        .map(|n| n.is_alphabetic() || n == '_')
                        .unwrap_or(false)
                {
                    self.bump();
                    let mut name = String::new();
                    while let Some(n) = self.peek() {
                        if n.is_alphanumeric() || n == '_' {
                            name.push(n);
                            self.bump();
                        } else {
                            break;
                        }
                    }
                    if !lit.is_empty() {
                        parts.push(RawPart::Lit(std::mem::take(&mut lit)));
                    }
                    parts.push(RawPart::ExprSrc(name));
                    continue;
                }
            }
            self.bump();
            if c == '\\' && !raw {
                match self.peek() {
                    Some(esc) => {
                        self.bump();
                        unescape_char(esc, &mut lit);
                    }
                    None => return Err(self.err("niedomknięty string")),
                }
            } else {
                lit.push(c);
            }
        }
        if !lit.is_empty() || parts.is_empty() {
            parts.push(RawPart::Lit(lit));
        }
        Ok(Tok::Str(parts))
    }

    fn lex_interp_expr(&mut self) -> Result<String, String> {
        let mut depth = 1usize;
        let mut src = String::new();
        loop {
            let c = match self.peek() {
                Some(c) => c,
                None => return Err(self.err("niedomknięta interpolacja stringa")),
            };
            match c {
                '{' => {
                    depth += 1;
                    src.push(c);
                    self.bump();
                }
                '}' => {
                    depth -= 1;
                    self.bump();
                    if depth == 0 {
                        return Ok(src);
                    }
                    src.push(c);
                }
                '"' | '\'' | '`' => {
                    // string wewnątrz interpolacji: przepisz w całości
                    let q = c;
                    src.push(c);
                    self.bump();
                    loop {
                        match self.peek() {
                            None => return Err(self.err("niedomknięty string w interpolacji")),
                            Some(ch) => {
                                src.push(ch);
                                self.bump();
                                if ch == '\\' {
                                    if let Some(n) = self.peek() {
                                        src.push(n);
                                        self.bump();
                                    }
                                } else if ch == q {
                                    break;
                                }
                            }
                        }
                    }
                }
                _ => {
                    src.push(c);
                    self.bump();
                }
            }
        }
    }

    fn lex_number(&mut self) -> Result<Tok, String> {
        let mut s = String::new();
        if self.peek() == Some('0') && matches!(self.peek2(), Some('x') | Some('X')) {
            self.bump();
            self.bump();
            let mut hex = String::new();
            while let Some(c) = self.peek() {
                if c.is_ascii_hexdigit() || c == '_' {
                    if c != '_' {
                        hex.push(c);
                    }
                    self.bump();
                } else {
                    break;
                }
            }
            let v =
                i64::from_str_radix(&hex, 16).map_err(|_| self.err("zła liczba szesnastkowa"))?;
            return Ok(Tok::Int(v));
        }
        let mut is_float = false;
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() || c == '_' {
                if c != '_' {
                    s.push(c);
                }
                self.bump();
            } else if c == '.' && self.peek2().map(|n| n.is_ascii_digit()).unwrap_or(false) {
                is_float = true;
                s.push(c);
                self.bump();
            } else if (c == 'e' || c == 'E')
                && self
                    .peek2()
                    .map(|n| n.is_ascii_digit() || n == '-' || n == '+')
                    .unwrap_or(false)
            {
                is_float = true;
                s.push(c);
                self.bump();
                if matches!(self.peek(), Some('-') | Some('+')) {
                    s.push(self.bump().unwrap());
                }
            } else {
                break;
            }
        }
        // sufiksy typów: 42i64, 42L, 1.5f, 10u32
        while let Some(c) = self.peek() {
            if c.is_ascii_alphabetic() {
                self.bump();
            } else {
                break;
            }
        }
        if is_float {
            Ok(Tok::Float(s))
        } else {
            s.parse::<i64>()
                .map(Tok::Int)
                .map_err(|_| self.err("liczba całkowita poza zakresem i64"))
        }
    }

    fn run(mut self) -> Result<Lexed, String> {
        let mut tokens: Vec<Token> = Vec::new();
        loop {
            // białe znaki i wcięcie na początku linii
            let mut first_in_line = self.at_line_start;
            while let Some(' ') | Some('\t') | Some('\r') = self.peek() {
                if self.at_line_start {
                    self.line_indent += if self.peek() == Some('\t') { 4 } else { 1 };
                }
                self.pos += 1;
            }
            let c = match self.peek() {
                Some(c) => c,
                None => break,
            };
            let line = self.line;
            let indent = self.line_indent;
            if c == '\n' {
                self.bump();
                tokens.push(Token {
                    tok: Tok::Newline,
                    line,
                    indent,
                    first_in_line,
                });
                continue;
            }
            self.at_line_start = false;
            // komentarze wymienne: #, //, /* */
            if c == '#' {
                self.comments.push((line, "python/ruby/php"));
                while let Some(ch) = self.peek() {
                    if ch == '\n' {
                        break;
                    }
                    self.bump();
                }
                continue;
            }
            if c == '/' && self.peek2() == Some('/') {
                self.comments.push((line, "rust/c/node/go/java/php"));
                while let Some(ch) = self.peek() {
                    if ch == '\n' {
                        break;
                    }
                    self.bump();
                }
                continue;
            }
            if c == '/' && self.peek2() == Some('*') {
                self.comments.push((line, "c/cpp/go/java/php"));
                self.bump();
                self.bump();
                let mut closed = false;
                while let Some(ch) = self.peek() {
                    if ch == '*' && self.peek2() == Some('/') {
                        self.bump();
                        self.bump();
                        closed = true;
                        break;
                    }
                    self.bump();
                }
                if !closed {
                    return Err(self.err("niedomknięty komentarz /* */"));
                }
                continue;
            }
            let tok = if c == '"' || c == '\'' || c == '`' {
                self.bump();
                self.lex_string(c, false, false)?
            } else if (c == 'f' || c == 'F' || c == 'r' || c == 'R')
                && matches!(self.peek2(), Some('"') | Some('\''))
            {
                let fstring = c == 'f' || c == 'F';
                self.bump();
                let q = self.bump().unwrap();
                self.lex_string(q, fstring, !fstring)?
            } else if c.is_ascii_digit() {
                self.lex_number()?
            } else if c.is_alphabetic() || c == '_' {
                let mut s = String::new();
                while let Some(ch) = self.peek() {
                    if ch.is_alphanumeric() || ch == '_' {
                        s.push(ch);
                        self.bump();
                    } else {
                        break;
                    }
                }
                // makro Rusta: println! / print! — '!' doklejony do nazwy
                if (s == "println" || s == "print") && self.peek() == Some('!') {
                    self.bump();
                    s.push('!');
                }
                Tok::Ident(s)
            } else {
                // operatory, najdłuższe najpierw
                let rest: String = self.chars[self.pos..].iter().take(3).collect();
                let ops = [
                    "...", "..=", ":=", ".=", "==", "!=", "<=", ">=", "&&", "||", "+=", "-=", "*=",
                    "/=", "%=", "++", "--", "->", "=>", "<<", ">>", "**", "::", "..",
                ];
                let mut matched: Option<&str> = None;
                for op in ops {
                    if rest.starts_with(op) {
                        matched = Some(op);
                        break;
                    }
                }
                match matched {
                    Some(op) => {
                        for _ in 0..op.len() {
                            self.bump();
                        }
                        Tok::Sym(op.to_string())
                    }
                    None => {
                        self.bump();
                        Tok::Sym(c.to_string())
                    }
                }
            };
            tokens.push(Token {
                tok,
                line,
                indent,
                first_in_line,
            });
            first_in_line = false;
            let _ = first_in_line;
        }
        tokens.push(Token {
            tok: Tok::Eof,
            line: self.line,
            indent: 0,
            first_in_line: true,
        });
        Ok(Lexed {
            tokens,
            comments: self.comments,
        })
    }
}

// ---------------------------------------------------------------------
// Parser pomieszanej składni
// ---------------------------------------------------------------------

/// (start, koniec, krok, włączny koniec) zakresu pętli for.
type RangeParts = (Expr, Expr, Option<Expr>, bool);

#[derive(Clone, Copy, PartialEq)]
enum BlockStyle {
    Brace,
    Indent,
    End,
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    src_name: String,
    hint: Option<String>,
    map: Vec<SyntaxEntry>,
    functions: Vec<FuncDef>,
    in_function: usize,
    loop_depth: usize,
}

const TYPE_WORDS: &[&str] = &[
    "int",
    "long",
    "short",
    "char",
    "float",
    "double",
    "bool",
    "boolean",
    "void",
    "auto",
    "String",
    "string",
    "str",
    "i8",
    "i16",
    "i32",
    "i64",
    "i128",
    "u8",
    "u16",
    "u32",
    "u64",
    "usize",
    "isize",
    "f32",
    "f64",
    "Int",
    "Long",
    "Double",
    "Float",
    "Boolean",
    "unsigned",
    "signed",
    "size_t",
    "byte",
    "var",
    "float64",
    "float32",
    "int64",
    "int32",
    "int16",
    "int8",
    "uint",
    "uint64",
    "uint32",
    "rune",
    "Object",
    "interface",
];

impl Parser {
    fn cur(&self) -> &Token {
        &self.tokens[self.pos.min(self.tokens.len() - 1)]
    }
    fn peek_at(&self, n: usize) -> &Token {
        &self.tokens[(self.pos + n).min(self.tokens.len() - 1)]
    }
    fn bump(&mut self) -> Token {
        let t = self.cur().clone();
        if self.pos < self.tokens.len() - 1 {
            self.pos += 1;
        }
        t
    }
    fn err(&self, msg: &str) -> String {
        format!("{}:{}: {msg}", self.src_name, self.cur().line)
    }
    fn err_at(&self, line: usize, msg: &str) -> String {
        format!("{}:{line}: {msg}", self.src_name)
    }
    fn is_sym(&self, s: &str) -> bool {
        matches!(&self.cur().tok, Tok::Sym(x) if x == s)
    }
    fn is_ident(&self, s: &str) -> bool {
        matches!(&self.cur().tok, Tok::Ident(x) if x == s)
    }
    fn ident_name(&self) -> Option<String> {
        match &self.cur().tok {
            Tok::Ident(x) => Some(x.clone()),
            _ => None,
        }
    }
    fn eat_sym(&mut self, s: &str) -> bool {
        if self.is_sym(s) {
            self.bump();
            true
        } else {
            false
        }
    }
    fn expect_sym(&mut self, s: &str) -> Result<(), String> {
        if self.eat_sym(s) {
            Ok(())
        } else {
            Err(self.err(&format!("oczekiwano '{s}'")))
        }
    }
    fn skip_newlines(&mut self) {
        while matches!(self.cur().tok, Tok::Newline) {
            self.bump();
        }
    }
    fn skip_separators(&mut self) {
        loop {
            if matches!(self.cur().tok, Tok::Newline) || self.is_sym(";") {
                self.bump();
            } else {
                break;
            }
        }
    }
    fn note(&mut self, line: usize, detected: &str, kind: &str) {
        let origin = if detected == "wspolna" {
            self.hint.clone().unwrap_or_else(|| "wspolna".to_string())
        } else if detected.contains('/')
            && self
                .hint
                .as_deref()
                .map(|h| detected.split('/').any(|part| part == h))
                .unwrap_or(false)
        {
            // np. `let` w module rust: rust, nie rust/node
            self.hint.clone().unwrap()
        } else {
            detected.to_string()
        };
        self.map.push(SyntaxEntry {
            line,
            origin,
            kind: kind.to_string(),
            module: None,
        });
    }
    /// Koniec prostej instrukcji: średnik opcjonalny, nowa linia,
    /// `}`, `end`/`else` albo EOF. Inaczej jasny błąd.
    fn end_of_statement(&mut self) -> Result<(), String> {
        if self.eat_sym(";") {
            return Ok(());
        }
        match &self.cur().tok {
            Tok::Newline | Tok::Eof => Ok(()),
            Tok::Sym(s) if s == "}" => Ok(()),
            Tok::Ident(k) if k == "end" || k == "else" || k == "elif" || k == "elsif" || k == "elseif" => Ok(()),
            _ => Err(self.err(
                "oczekiwano końca instrukcji (nowa linia albo ';') — konstrukcja poza podzbiorem CX80?",
            )),
        }
    }
    fn skip_to_eol(&mut self) {
        while !matches!(self.cur().tok, Tok::Newline | Tok::Eof) {
            self.bump();
        }
    }

    /// Lista instrukcji do `}` / słów końca / dedentu poniżej min_indent.
    fn parse_statements(
        &mut self,
        min_indent: usize,
        stop_words: &[&str],
    ) -> Result<Vec<Stmt>, String> {
        let mut out = Vec::new();
        loop {
            self.skip_separators();
            match &self.cur().tok {
                Tok::Eof => break,
                Tok::Sym(s) if s == "}" => break,
                Tok::Ident(k) if stop_words.contains(&k.as_str()) => break,
                _ => {}
            }
            if self.cur().indent < min_indent {
                break;
            }
            if let Some(stmt) = self.parse_statement()? {
                out.push(stmt);
            }
        }
        Ok(out)
    }

    /// Blok po nagłówku if/while/for/funkcji: `{...}`, `: wcięcie`
    /// albo nowa linia ... `end`. Zwraca ciało i styl bloku.
    fn parse_block(&mut self, stmt_indent: usize) -> Result<(Vec<Stmt>, BlockStyle), String> {
        if self.eat_sym("{") {
            let body = self.parse_statements(0, &[])?;
            self.expect_sym("}")?;
            return Ok((body, BlockStyle::Brace));
        }
        if self.eat_sym(":") {
            if !matches!(self.cur().tok, Tok::Newline | Tok::Eof) {
                // jedna instrukcja w tej samej linii: if x: print(x)
                let mut body = Vec::new();
                if let Some(s) = self.parse_statement()? {
                    body.push(s);
                }
                return Ok((body, BlockStyle::Indent));
            }
            self.skip_newlines();
            let block_indent = self.cur().indent;
            if matches!(self.cur().tok, Tok::Eof) || block_indent <= stmt_indent {
                return Err(self.err("oczekiwano wciętego bloku po ':'"));
            }
            let body = self.parse_statements(block_indent, &[])?;
            return Ok((body, BlockStyle::Indent));
        }
        if matches!(self.cur().tok, Tok::Newline) {
            self.skip_newlines();
            let body = self.parse_statements(0, &["else", "elif", "elsif", "end"])?;
            return Ok((body, BlockStyle::End));
        }
        Err(self.err("oczekiwano bloku: '{', ':' z wcięciem albo nowej linii z 'end'"))
    }

    fn expect_end(&mut self) -> Result<(), String> {
        self.skip_separators();
        if self.is_ident("end") {
            self.bump();
            Ok(())
        } else {
            Err(self.err("oczekiwano 'end' zamykającego blok"))
        }
    }

    /// Czy następne else/elif należy do tego if (wcięcie zgodne albo
    /// else w tej samej linii co `}`)?
    fn else_belongs(&mut self, stmt_indent: usize) -> bool {
        let save = self.pos;
        // średniki pomijamy, nowe linie tylko gdy po nich jest else/elif
        while self.is_sym(";") {
            self.bump();
        }
        let mut skipped_newline = false;
        while matches!(self.cur().tok, Tok::Newline) {
            skipped_newline = true;
            self.bump();
        }
        let is_else = matches!(&self.cur().tok, Tok::Ident(k)
            if k == "else" || k == "elif" || k == "elsif" || k == "elseif");
        if !is_else {
            self.pos = save;
            return false;
        }
        if skipped_newline && self.cur().first_in_line && self.cur().indent != stmt_indent {
            self.pos = save;
            return false;
        }
        true
    }

    fn parse_condition(&mut self) -> Result<Expr, String> {
        // warunek w nawiasach stylu C: if (x > 0) { }
        if self.is_sym("(") {
            let mut depth = 0usize;
            let mut i = self.pos;
            loop {
                match &self.tokens[i.min(self.tokens.len() - 1)].tok {
                    Tok::Sym(s) if s == "(" || s == "[" => depth += 1,
                    Tok::Sym(s) if s == ")" || s == "]" => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    Tok::Eof => break,
                    _ => {}
                }
                i += 1;
            }
            let after = &self.tokens[(i + 1).min(self.tokens.len() - 1)].tok;
            let paren_cond = matches!(after, Tok::Sym(s) if s == "{" || s == ":")
                || matches!(after, Tok::Newline)
                || matches!(after, Tok::Ident(k) if k == "do" || k == "then");
            if paren_cond {
                self.bump();
                let e = self.parse_expr()?;
                self.expect_sym(")")?;
                return Ok(e);
            }
        }
        self.parse_expr()
    }

    fn parse_if(&mut self) -> Result<Stmt, String> {
        let line = self.cur().line;
        let indent = self.cur().indent;
        self.bump(); // if
        let mut branches: Vec<(Expr, Vec<Stmt>)> = Vec::new();
        let mut else_body: Option<Vec<Stmt>> = None;
        let mut need_end = false;
        let mut detected = "wspolna";
        loop {
            let cond = self.parse_condition()?;
            if self.is_ident("then") {
                self.bump();
                detected = "ruby";
            }
            let (body, style) = self.parse_block(indent)?;
            detected = match style {
                BlockStyle::Indent => "python",
                BlockStyle::End => "ruby",
                BlockStyle::Brace => detected,
            };
            if style == BlockStyle::End {
                need_end = true;
            }
            branches.push((cond, body));
            if !self.else_belongs(indent) {
                break;
            }
            let kw = self.ident_name().unwrap_or_default();
            self.bump();
            if kw == "elif" || kw == "elsif" || kw == "elseif" {
                detected = match kw.as_str() {
                    "elif" => "python",
                    "elseif" => "php",
                    _ => "ruby",
                };
                continue;
            }
            // else: może być else if
            if self.is_ident("if") {
                self.bump();
                continue;
            }
            let (body, _style) = self.parse_block(indent)?;
            else_body = Some(body);
            break;
        }
        if need_end {
            self.expect_end()?;
        }
        self.note(line, detected, "if");
        Ok(Stmt {
            kind: StmtKind::If(branches, else_body),
            line,
        })
    }

    fn parse_while(&mut self) -> Result<Stmt, String> {
        let line = self.cur().line;
        let indent = self.cur().indent;
        self.bump(); // while
        let cond = self.parse_condition()?;
        let mut detected = "wspolna";
        if self.is_ident("do") {
            self.bump();
            detected = "ruby";
        }
        self.loop_depth += 1;
        let block = self.parse_block(indent);
        self.loop_depth -= 1;
        let (body, style) = block?;
        detected = match style {
            BlockStyle::Indent => "python",
            BlockStyle::End => "ruby",
            BlockStyle::Brace => detected,
        };
        if style == BlockStyle::End {
            self.expect_end()?;
        }
        self.note(line, detected, "while");
        Ok(Stmt {
            kind: StmtKind::While(cond, body),
            line,
        })
    }

    /// Zakres for: a..b, a..=b, a until b, range(...). Zwraca
    /// Some((start, end, step, inclusive)), gdy iterowane jest zakresem.
    fn try_parse_range(&mut self, first: Expr) -> Result<Option<RangeParts>, String> {
        if self.is_sym("..") || self.is_sym("..=") {
            let inclusive = self.is_sym("..=");
            self.bump();
            let end = self.parse_expr()?;
            let step = if self.is_ident("step") {
                self.bump();
                Some(self.parse_expr()?)
            } else {
                None
            };
            return Ok(Some((first, end, step, inclusive)));
        }
        if self.is_ident("until") || self.is_ident("downTo") {
            let down = self.is_ident("downTo");
            self.bump();
            let end = self.parse_expr()?;
            let step = if self.is_ident("step") {
                self.bump();
                Some(self.parse_expr()?)
            } else if down {
                Some(Expr::new(ExprKind::Int(-1), end.line))
            } else {
                None
            };
            // until: wyłączny; downTo: włączny w dół (end-1 przy kroku -1)
            return Ok(Some((first, end, step, down)));
        }
        if let ExprKind::Call(name, args) = &first.kind {
            if name == "range" {
                let args = args.clone();
                let line = first.line;
                let zero = Expr::new(ExprKind::Int(0), line);
                return match args.len() {
                    1 => Ok(Some((zero, args[0].clone(), None, false))),
                    2 => Ok(Some((args[0].clone(), args[1].clone(), None, false))),
                    3 => Ok(Some((
                        args[0].clone(),
                        args[1].clone(),
                        Some(args[2].clone()),
                        false,
                    ))),
                    _ => Err(self.err_at(line, "range() przyjmuje 1-3 argumenty")),
                };
            }
        }
        Ok(None)
    }

    fn parse_for(&mut self) -> Result<Stmt, String> {
        let line = self.cur().line;
        let indent = self.cur().indent;
        self.bump(); // for
        let mut detected = "wspolna";
        // for ( ... ) — styl C albo kotlin/node w nawiasach
        let mut c_style: Option<(String, Expr, Expr, Option<Expr>, bool)> = None;
        let var: String;
        let mut range: Option<RangeParts> = None;
        let mut iter: Option<Expr> = None;
        // Go: for warunek { } oraz for { } to while
        let mut go_while: Option<Expr> = None;
        if self.is_sym("(") {
            // czy w nawiasie są średniki na poziomie 0? wtedy styl C
            let mut depth = 0usize;
            let mut has_semi = false;
            let mut i = self.pos;
            loop {
                match &self.tokens[i.min(self.tokens.len() - 1)].tok {
                    Tok::Sym(s) if s == "(" || s == "[" => depth += 1,
                    Tok::Sym(s) if s == ")" || s == "]" => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    Tok::Sym(s) if s == ";" && depth == 1 => has_semi = true,
                    Tok::Eof => break,
                    _ => {}
                }
                i += 1;
            }
            self.bump(); // (
            if has_semi {
                detected = "c/node";
                c_style = Some(self.parse_c_for_header(line)?);
                var = c_style.as_ref().unwrap().0.clone();
            } else {
                // for (let x of xs) / for (i in 1..4)
                if matches!(
                    self.ident_name().as_deref(),
                    Some("let" | "var" | "val" | "const")
                ) {
                    self.bump();
                }
                var = self
                    .ident_name()
                    .ok_or_else(|| self.err("oczekiwano zmiennej pętli for"))?;
                self.bump();
                if self.is_ident("in") || self.is_ident("of") {
                    detected = if self.is_ident("of") {
                        "node"
                    } else {
                        "kotlin"
                    };
                    self.bump();
                } else {
                    return Err(self.err("oczekiwano 'in' albo 'of' w pętli for"));
                }
                let first = self.parse_iter_first()?;
                match self.try_parse_range(first.clone())? {
                    Some(r) => range = Some(r),
                    None => iter = Some(first),
                }
                self.expect_sym(")")?;
            }
        } else if self.is_sym("{") {
            // Go: for { } — pętla nieskończona jak while true
            detected = "go";
            var = "_".to_string();
            go_while = Some(Expr::new(ExprKind::Bool(true), line));
        } else if self.ident_name().is_some()
            && matches!(&self.peek_at(1).tok, Tok::Sym(op)
                if ["<", "<=", ">", ">=", "==", "!=", "&&", "||"].contains(&op.as_str()))
        {
            // Go: for warunek { } — while bez słowa while
            detected = "go";
            var = "_".to_string();
            go_while = Some(self.parse_expr()?);
        } else {
            var = self
                .ident_name()
                .ok_or_else(|| self.err("oczekiwano zmiennej pętli for"))?;
            self.bump();
            if self.eat_sym(",") {
                // Go: for _, v := range xs { } / for i, v := range xs { }
                let value_var = self
                    .ident_name()
                    .ok_or_else(|| self.err("oczekiwano zmiennej wartości po ',' w for range"))?;
                self.bump();
                if !self.eat_sym(":=") {
                    return Err(self.err("oczekiwano ':=' w Go for range"));
                }
                if !self.is_ident("range") {
                    return Err(self.err("oczekiwano 'range' w Go for range"));
                }
                self.bump();
                detected = "go";
                iter = Some(self.parse_expr()?);
                // zmienna wartości jest tą widoczną w ciele (indeks pomijany)
                let body_var = value_var;
                if self.is_ident("do") {
                    self.bump();
                }
                self.loop_depth += 1;
                let block = self.parse_block(indent);
                self.loop_depth -= 1;
                let (body, style) = block?;
                if style == BlockStyle::End {
                    self.expect_end()?;
                }
                self.note(line, detected, "for");
                return Ok(Stmt {
                    kind: StmtKind::ForEach {
                        var: body_var,
                        iter: iter.unwrap(),
                        body,
                    },
                    line,
                });
            }
            if self.is_sym(":=") || self.is_sym("=") {
                // Go: for i := 0; i < 3; i++ { } (bez nawiasów)
                let go_assign = self.is_sym(":=");
                self.bump();
                if self.is_ident("range") {
                    return Err(self.err_at(
                        line,
                        "Go for v := range daje indeks, nie element — użyj for _, v := range xs",
                    ));
                }
                if !go_assign {
                    // samo '=' bez ';' to nie nagłówek for
                    let mut has_semi = false;
                    let mut depth = 0usize;
                    let mut i = self.pos;
                    loop {
                        match &self.tokens[i.min(self.tokens.len() - 1)].tok {
                            Tok::Sym(x) if x == "(" || x == "[" => depth += 1,
                            Tok::Sym(x) if x == ")" || x == "]" => depth = depth.saturating_sub(1),
                            Tok::Sym(x) if x == ";" && depth == 0 => {
                                has_semi = true;
                                break;
                            }
                            Tok::Sym(x) if x == "{" && depth == 0 => break,
                            Tok::Newline | Tok::Eof => break,
                            _ => {}
                        }
                        i += 1;
                    }
                    if !has_semi {
                        return Err(self.err("oczekiwano 'in' albo 'of' w pętli for"));
                    }
                }
                detected = "go";
                let start = self.parse_expr()?;
                self.expect_sym(";")?;
                let cond = self.parse_expr()?;
                self.expect_sym(";")?;
                let step_name = self.ident_name().unwrap_or_default();
                if step_name != var {
                    return Err(self.err_at(line, "krok Go for musi dotyczyć zmiennej pętli"));
                }
                self.bump();
                let step = if self.eat_sym("++") {
                    Expr::new(ExprKind::Int(1), line)
                } else if self.eat_sym("--") {
                    Expr::new(ExprKind::Int(-1), line)
                } else if self.eat_sym("+=") {
                    self.parse_expr()?
                } else if self.eat_sym("-=") {
                    let e = self.parse_expr()?;
                    Expr::new(ExprKind::Unary("-".to_string(), Box::new(e)), line)
                } else {
                    return Err(self.err_at(
                        line,
                        "krok Go for poza podzbiorem (i++, i--, i += k, i -= k)",
                    ));
                };
                let (end, inclusive) = match &cond.kind {
                    ExprKind::Bin(lhs, op, rhs) if matches!(&lhs.kind, ExprKind::Var(v) if v == &var) => {
                        match op.as_str() {
                            "<" | ">" => ((**rhs).clone(), false),
                            "<=" | ">=" => ((**rhs).clone(), true),
                            _ => {
                                return Err(self.err_at(
                                    line,
                                    "warunek Go for poza podzbiorem (i < n, i <= n, i > n, i >= n)",
                                ))
                            }
                        }
                    }
                    _ => {
                        return Err(self.err_at(
                            line,
                            "warunek Go for poza podzbiorem (i < n, i <= n, i > n, i >= n)",
                        ))
                    }
                };
                c_style = Some((var.clone(), start, end, Some(step), inclusive));
            } else if self.is_ident("in") || self.is_ident("of") {
                if self.is_ident("of") {
                    detected = "node";
                }
                self.bump();
                let first = self.parse_iter_first()?;
                match self.try_parse_range(first.clone())? {
                    Some(r) => {
                        detected = "rust/kotlin";
                        range = Some(r);
                    }
                    None => iter = Some(first),
                }
            } else {
                return Err(self.err("oczekiwano 'in' albo 'of' w pętli for"));
            }
        }
        if self.is_ident("do") {
            self.bump();
            detected = "ruby";
        }
        self.loop_depth += 1;
        let block = self.parse_block(indent);
        self.loop_depth -= 1;
        let (body, style) = block?;
        if style == BlockStyle::Indent {
            detected = "python";
        }
        if style == BlockStyle::End {
            self.expect_end()?;
        }
        self.note(line, detected, "for");
        if let Some(cond) = go_while {
            return Ok(Stmt {
                kind: StmtKind::While(cond, body),
                line,
            });
        }
        if let Some((v, start, end, step, inclusive)) = c_style {
            return Ok(Stmt {
                kind: StmtKind::ForRange {
                    var: v,
                    start,
                    end,
                    step,
                    inclusive,
                    body,
                },
                line,
            });
        }
        if let Some((start, end, step, inclusive)) = range {
            return Ok(Stmt {
                kind: StmtKind::ForRange {
                    var,
                    start,
                    end,
                    step,
                    inclusive,
                    body,
                },
                line,
            });
        }
        Ok(Stmt {
            kind: StmtKind::ForEach {
                var,
                iter: iter.unwrap(),
                body,
            },
            line,
        })
    }

    /// Pierwsze wyrażenie iterowane w for; range(...) dozwolone
    /// tylko tutaj, więc omijamy zakaz z make_call.
    fn parse_iter_first(&mut self) -> Result<Expr, String> {
        if self.is_ident("range") && matches!(&self.peek_at(1).tok, Tok::Sym(s) if s == "(") {
            let line = self.cur().line;
            self.bump();
            let args = self.parse_args()?;
            return Ok(Expr::new(ExprKind::Call("range".to_string(), args), line));
        }
        self.parse_expr()
    }

    /// PHP: foreach ($xs as $x) { } — ForEach, jedna przestrzeń nazw.
    fn parse_foreach(&mut self) -> Result<Stmt, String> {
        let line = self.cur().line;
        let indent = self.cur().indent;
        self.bump(); // foreach
        self.expect_sym("(")?;
        let iter = self.parse_expr()?;
        if !self.is_ident("as") {
            return Err(self.err("oczekiwano 'as' w PHP foreach ($xs as $x)"));
        }
        self.bump();
        // $x albo $k => $x (klucz pomijany, wartość widoczna w ciele)
        let mut var = self.parse_php_var_name()?;
        if self.eat_sym("=>") {
            var = self.parse_php_var_name()?;
        }
        self.expect_sym(")")?;
        self.loop_depth += 1;
        let block = self.parse_block(indent);
        self.loop_depth -= 1;
        let (body, style) = block?;
        if style == BlockStyle::End {
            self.expect_end()?;
        }
        self.note(line, "php", "for");
        Ok(Stmt {
            kind: StmtKind::ForEach { var, iter, body },
            line,
        })
    }

    /// Nazwa zmiennej PHP `$x` (sam `$` jest osobnym tokenem).
    fn parse_php_var_name(&mut self) -> Result<String, String> {
        if self.eat_sym("$") {
            let name = self
                .ident_name()
                .ok_or_else(|| self.err("oczekiwano nazwy zmiennej po '$' (PHP)"))?;
            self.bump();
            Ok(name)
        } else {
            let name = self
                .ident_name()
                .ok_or_else(|| self.err("oczekiwano zmiennej PHP $nazwa"))?;
            self.bump();
            Ok(name)
        }
    }

    /// Nagłówek for w stylu C po otwarciu '(': let i = 0; i < n; i++)
    /// Transformacja do zakresu; złożone formy = jasny błąd.
    fn parse_c_for_header(
        &mut self,
        line: usize,
    ) -> Result<(String, Expr, Expr, Option<Expr>, bool), String> {
        if matches!(self.ident_name().as_deref(), Some("let" | "var" | "const")) {
            self.bump();
        }
        // opcjonalny typ C: int i = 0
        while matches!(self.ident_name().as_deref(), Some(t) if TYPE_WORDS.contains(&t))
            && matches!(&self.peek_at(1).tok, Tok::Ident(_))
        {
            self.bump();
        }
        // PHP: for ($i = 0; $i < 3; $i++)
        let var = if self.is_sym("$") {
            self.parse_php_var_name()?
        } else {
            let var = self
                .ident_name()
                .ok_or_else(|| self.err("oczekiwano zmiennej w for w stylu C"))?;
            self.bump();
            var
        };
        self.expect_sym("=")?;
        let start = self.parse_expr()?;
        self.expect_sym(";")?;
        let cond = self.parse_expr()?;
        self.expect_sym(";")?;
        // krok: i++ / i-- / i += k / i -= k / ++i
        let step: Expr = if self.is_sym("++") || self.is_sym("--") {
            let inc = self.is_sym("++");
            self.bump();
            let name = if self.is_sym("$") {
                self.parse_php_var_name().unwrap_or_default()
            } else {
                let n = self.ident_name().unwrap_or_default();
                self.bump();
                n
            };
            if name != var {
                return Err(self.err_at(line, "krok for w stylu C musi dotyczyć zmiennej pętli"));
            }
            Expr::new(ExprKind::Int(if inc { 1 } else { -1 }), line)
        } else {
            let name = if self.is_sym("$") {
                self.parse_php_var_name().unwrap_or_default()
            } else {
                let n = self.ident_name().unwrap_or_default();
                self.bump();
                n
            };
            if name != var {
                return Err(self.err_at(line, "krok for w stylu C musi dotyczyć zmiennej pętli"));
            }
            if self.eat_sym("++") {
                Expr::new(ExprKind::Int(1), line)
            } else if self.eat_sym("--") {
                Expr::new(ExprKind::Int(-1), line)
            } else if self.eat_sym("+=") {
                self.parse_expr()?
            } else if self.eat_sym("-=") {
                let e = self.parse_expr()?;
                Expr::new(ExprKind::Unary("-".to_string(), Box::new(e)), line)
            } else {
                return Err(self.err_at(
                    line,
                    "krok for w stylu C poza podzbiorem (i++, i--, i += k, i -= k)",
                ));
            }
        };
        self.expect_sym(")")?;
        // warunek: var < end / var <= end / var > end / var >= end
        let (end, inclusive) = match &cond.kind {
            ExprKind::Bin(lhs, op, rhs) if matches!(&lhs.kind, ExprKind::Var(v) if v == &var) => {
                match op.as_str() {
                    "<" | ">" => ((**rhs).clone(), false),
                    "<=" | ">=" => ((**rhs).clone(), true),
                    _ => {
                        return Err(self.err_at(
                            line,
                            "warunek for w stylu C poza podzbiorem (i < n, i <= n, i > n, i >= n)",
                        ))
                    }
                }
            }
            _ => {
                return Err(self.err_at(
                    line,
                    "warunek for w stylu C poza podzbiorem (i < n, i <= n, i > n, i >= n)",
                ))
            }
        };
        Ok((var, start, end, Some(step), inclusive))
    }

    /// Parametry funkcji w () albo [] (styl MOULD). Typy i adnotacje
    /// są pomijane; wartości domyślne poza podzbiorem.
    fn parse_params(&mut self) -> Result<Vec<String>, String> {
        let close = if self.eat_sym("(") {
            ")"
        } else if self.eat_sym("[") {
            "]"
        } else {
            return Ok(Vec::new());
        };
        let mut params = Vec::new();
        loop {
            self.skip_newlines();
            if self.eat_sym(close) {
                break;
            }
            // zbierz tokeny jednego parametru do ',' albo zamknięcia
            let mut idents: Vec<String> = Vec::new();
            let mut depth = 0usize;
            loop {
                match &self.cur().tok {
                    Tok::Sym(s) if s == "(" || s == "[" => {
                        depth += 1;
                        self.bump();
                    }
                    Tok::Sym(s) if (s == ")" || s == "]") && depth == 0 => break,
                    Tok::Sym(s) if s == ")" || s == "]" => {
                        depth -= 1;
                        self.bump();
                    }
                    Tok::Sym(s) if s == "," && depth == 0 => break,
                    Tok::Sym(s) if s == "=" && depth == 0 => {
                        return Err(self.err("wartości domyślne parametrów poza podzbiorem CX80"))
                    }
                    Tok::Ident(name) => {
                        idents.push(name.clone());
                        self.bump();
                    }
                    Tok::Eof => return Err(self.err("niedomknięta lista parametrów")),
                    _ => {
                        self.bump();
                    }
                }
            }
            // nazwa parametru: ostatni ident niebędący typem/modyfikatorem,
            // a przy adnotacji `a: Int` pierwszy ident
            let name =
                if idents.len() >= 2 && TYPE_WORDS.contains(&idents[idents.len() - 1].as_str()) {
                    Some(idents[0].clone())
                } else {
                    idents
                        .iter()
                        .rev()
                        .find(|n| {
                            !TYPE_WORDS.contains(&n.as_str())
                                && !matches!(n.as_str(), "mut" | "val" | "const" | "final" | "ref")
                        })
                        .cloned()
                };
            if let Some(name) = name {
                if name != "self" && name != "this" {
                    params.push(name);
                }
            }
            self.skip_newlines();
            if !self.eat_sym(",") {
                self.expect_sym(close)?;
                break;
            }
        }
        Ok(params)
    }

    fn skip_return_type(&mut self) {
        // po -> albo : Typ, do { / = / nowej linii / :
        loop {
            match &self.cur().tok {
                Tok::Ident(_) => {
                    self.bump();
                }
                Tok::Sym(s) if s == "[" || s == "]" || s == "<" || s == ">" || s == "::" => {
                    self.bump();
                }
                _ => break,
            }
        }
    }

    /// Definicja funkcji dowolną składnią. `main` to punkt wejścia:
    /// jego ciało trafia do programu głównego w miejscu definicji.
    fn parse_function(
        &mut self,
        detected: &str,
        name: String,
        line: usize,
        indent: usize,
    ) -> Result<Option<Stmt>, String> {
        let bracket_params = self.is_sym("[");
        let params = self.parse_params()?;
        let detected = if bracket_params && detected == "rust/mould" {
            "mould"
        } else if !bracket_params && detected == "rust/mould" {
            "rust"
        } else {
            detected
        };
        // typ zwracany: -> Typ, kotlin/php : Typ przed {, albo
        // Go goły typ przed {: func f(a int) int { }
        if self.eat_sym("->") {
            self.skip_return_type();
        } else if self.is_sym("(") {
            return Err(self.err_at(
                line,
                "wielokrotne wartości zwracane Go (int, error) poza podzbiorem CX80",
            ));
        } else if self.ident_name().is_some()
            && matches!(&self.peek_at(1).tok, Tok::Sym(x) if x == "{")
        {
            // goły typ zwracany Go/Java-style przed blokiem
            self.bump();
        } else if self.is_sym("[") && matches!(&self.peek_at(1).tok, Tok::Sym(x) if x == "]") {
            // Go: func f() []int { }
            self.bump();
            self.bump();
            self.skip_return_type();
        } else if self.is_sym(":")
            && matches!(&self.peek_at(1).tok, Tok::Ident(_))
            && matches!(&self.peek_at(2).tok, Tok::Sym(s) if s == "{" || s == "=")
        {
            self.bump();
            self.skip_return_type();
        }
        self.in_function += 1;
        let body_result = if self.eat_sym("=") {
            // kotlin: fun f() = wyrażenie
            match self.parse_expr() {
                Ok(e) => Ok((
                    vec![Stmt {
                        kind: StmtKind::Return(Some(e)),
                        line,
                    }],
                    BlockStyle::Brace,
                )),
                Err(e) => Err(e),
            }
        } else {
            self.parse_block(indent)
        };
        self.in_function -= 1;
        let (body, style) = body_result?;
        let mut detected = detected.to_string();
        if style == BlockStyle::Indent && detected.contains('/') {
            detected = "python".to_string();
        }
        if style == BlockStyle::End {
            if detected.contains('/') {
                detected = "ruby".to_string();
            }
            self.expect_end()?;
        }
        self.note(line, &detected, "funkcja");
        if name == "main" {
            if self.functions.iter().any(|f| f.name == "main") {
                return Err(self.err_at(line, "duplikat definicji funkcji 'main'"));
            }
            // znacznik main w functions (puste ciało) do wykrywania duplikatów;
            // prawdziwe ciało idzie do programu głównego jako blok if true
            self.functions.push(FuncDef {
                name: "main".to_string(),
                params: Vec::new(),
                body: Vec::new(),
                line,
                origin: detected,
                module: None,
            });
            return Ok(Some(Stmt {
                kind: StmtKind::If(vec![(Expr::new(ExprKind::Bool(true), line), body)], None),
                line,
            }));
        }
        self.functions.push(FuncDef {
            name,
            params,
            body,
            line,
            origin: detected,
            module: None,
        });
        Ok(None)
    }

    /// Argumenty wywołania w () albo [].
    fn parse_args(&mut self) -> Result<Vec<Expr>, String> {
        let close = if self.eat_sym("(") {
            ")"
        } else if self.eat_sym("[") {
            "]"
        } else {
            return Err(self.err("oczekiwano '(' albo '[' z argumentami"));
        };
        let mut args = Vec::new();
        loop {
            self.skip_newlines();
            if self.eat_sym(close) {
                break;
            }
            // argument nazwany poza podzbiorem (poza print end=, obsłużonym wcześniej)
            if matches!(&self.cur().tok, Tok::Ident(_))
                && matches!(&self.peek_at(1).tok, Tok::Sym(s) if s == "=")
            {
                return Err(self.err("argumenty nazwane poza podzbiorem CX80"));
            }
            args.push(self.parse_expr()?);
            self.skip_newlines();
            if !self.eat_sym(",") {
                self.expect_sym(close)?;
                break;
            }
        }
        Ok(args)
    }

    /// Części print z formatu: {} / {nazwa} / {0} (Rust) albo
    /// %d %s %lld %% (C). Zwraca części i zużyte argumenty.
    fn format_parts(
        &self,
        fmt: &str,
        args: &[Expr],
        line: usize,
        style: &str,
    ) -> Result<Vec<Part>, String> {
        let mut parts: Vec<Part> = Vec::new();
        let mut lit = String::new();
        let mut arg_idx = 0usize;
        let chars: Vec<char> = fmt.chars().collect();
        let mut i = 0usize;
        let push_lit = |lit: &mut String, parts: &mut Vec<Part>| {
            if !lit.is_empty() {
                parts.push(Part::Lit(std::mem::take(lit)));
            }
        };
        while i < chars.len() {
            let c = chars[i];
            if style == "rust" && c == '{' {
                if chars.get(i + 1) == Some(&'{') {
                    lit.push('{');
                    i += 2;
                    continue;
                }
                // znajdź }
                let mut j = i + 1;
                let mut inside = String::new();
                while j < chars.len() && chars[j] != '}' {
                    inside.push(chars[j]);
                    j += 1;
                }
                if j >= chars.len() {
                    return Err(self.err_at(line, "niedomknięte {} w formacie println!"));
                }
                push_lit(&mut lit, &mut parts);
                if inside.is_empty() {
                    let arg = args.get(arg_idx).ok_or_else(|| {
                        self.err_at(line, "za mało argumentów do formatu println!")
                    })?;
                    arg_idx += 1;
                    parts.push(Part::Expr(Box::new(arg.clone())));
                } else if let Ok(n) = inside.parse::<usize>() {
                    let arg = args.get(n).ok_or_else(|| {
                        self.err_at(line, "indeks argumentu formatu poza zakresem")
                    })?;
                    parts.push(Part::Expr(Box::new(arg.clone())));
                } else if inside.chars().all(|ch| ch.is_alphanumeric() || ch == '_') {
                    parts.push(Part::Expr(Box::new(Expr::new(ExprKind::Var(inside), line))));
                } else {
                    return Err(self.err_at(
                        line,
                        "specyfikacja formatu poza podzbiorem (tylko {}, {nazwa}, {0})",
                    ));
                }
                i = j + 1;
                continue;
            }
            if style == "rust" && c == '}' && chars.get(i + 1) == Some(&'}') {
                lit.push('}');
                i += 2;
                continue;
            }
            if style == "c" && c == '%' {
                // %d %i %u %ld %lld %s %f %g %c %%
                let mut j = i + 1;
                let mut conv = String::new();
                while j < chars.len() && "lhz".contains(chars[j]) {
                    j += 1;
                }
                if j >= chars.len() {
                    return Err(self.err_at(line, "niedokończony format printf %"));
                }
                conv.push(chars[j]);
                if conv == "%" {
                    lit.push('%');
                    i = j + 1;
                    continue;
                }
                if !"diusfgcvq".contains(&conv) {
                    return Err(self.err_at(
                        line,
                        "format printf poza podzbiorem (tylko %d %lld %s %f %c %v %q %%)",
                    ));
                }
                push_lit(&mut lit, &mut parts);
                let arg = args
                    .get(arg_idx)
                    .ok_or_else(|| self.err_at(line, "za mało argumentów do formatu printf"))?;
                arg_idx += 1;
                parts.push(Part::Expr(Box::new(arg.clone())));
                i = j + 1;
                continue;
            }
            lit.push(c);
            i += 1;
        }
        push_lit(&mut lit, &mut parts);
        Ok(parts)
    }

    /// Instrukcja print dowolnym smakiem; None, gdy to nie print.
    fn try_parse_print(&mut self) -> Result<Option<Stmt>, String> {
        let line = self.cur().line;
        let name = match self.ident_name() {
            Some(n) => n,
            None => return Ok(None),
        };
        // std::cout << a << b << std::endl; / cout << a;
        if name == "std" || name == "cout" || name == "cerr" {
            let save = self.pos;
            if name == "std" {
                self.bump();
                if !(self.eat_sym("::")
                    && matches!(self.ident_name().as_deref(), Some("cout" | "cerr")))
                {
                    self.pos = save;
                    return Ok(None);
                }
                self.bump();
            } else {
                self.bump();
            }
            if !self.is_sym("<<") {
                self.pos = save;
                return Ok(None);
            }
            let mut parts: Vec<Part> = Vec::new();
            while self.eat_sym("<<") {
                self.skip_newlines();
                // std::endl / endl kończy linię (print zawsze z nową linią)
                if self.is_ident("std")
                    && matches!(&self.peek_at(1).tok, Tok::Sym(s) if s == "::")
                    && matches!(&self.peek_at(2).tok, Tok::Ident(k) if k == "endl")
                {
                    self.bump();
                    self.bump();
                    self.bump();
                    continue;
                }
                if self.is_ident("endl") {
                    self.bump();
                    continue;
                }
                let e = self.parse_expr()?;
                match e.kind {
                    ExprKind::Str(sp) => parts.extend(sp),
                    _ => parts.push(Part::Expr(Box::new(e))),
                }
            }
            self.note(line, "cpp", "print");
            self.end_of_statement()?;
            return Ok(Some(Stmt {
                kind: StmtKind::Print(parts),
                line,
            }));
        }
        // Go: fmt.Println(x) / fmt.Print(x) / fmt.Printf("%d\n", x)
        if name == "fmt" {
            let save = self.pos;
            self.bump();
            let ok = self.eat_sym(".")
                && matches!(
                    self.ident_name().as_deref(),
                    Some("Println" | "Print" | "Printf")
                );
            if !ok {
                self.pos = save;
                return Ok(None);
            }
            let method = self.ident_name().unwrap();
            self.bump();
            let args = self.parse_args()?;
            self.note(line, "go", "print");
            self.end_of_statement()?;
            let parts = if method == "Printf" {
                match args.first() {
                    Some(Expr {
                        kind: ExprKind::Str(sp),
                        ..
                    }) if sp.len() == 1 && matches!(sp[0], Part::Lit(_)) => {
                        let fmt = match &sp[0] {
                            Part::Lit(s) => s.clone(),
                            _ => unreachable!(),
                        };
                        let mut parts = self.format_parts(&fmt, &args[1..], line, "c")?;
                        if let Some(Part::Lit(last)) = parts.last_mut() {
                            if last.ends_with('\n') {
                                last.pop();
                            }
                        }
                        parts
                    }
                    _ => args_to_parts(args),
                }
            } else {
                args_to_parts(args)
            };
            return Ok(Some(Stmt {
                kind: StmtKind::Print(parts),
                line,
            }));
        }
        // System.out.println(x) / System.out.printf("%d%n", x) (Java)
        if name == "System" {
            let save = self.pos;
            self.bump();
            let ok = self.eat_sym(".")
                && self.is_ident("out")
                && {
                    self.bump();
                    self.eat_sym(".")
                }
                && matches!(
                    self.ident_name().as_deref(),
                    Some("println" | "print" | "printf")
                );
            if !ok {
                self.pos = save;
                return Ok(None);
            }
            let method = self.ident_name().unwrap();
            self.bump();
            let args = self.parse_args()?;
            self.note(line, "java", "print");
            self.end_of_statement()?;
            let parts = if method == "printf" {
                match args.first() {
                    Some(Expr {
                        kind: ExprKind::Str(sp),
                        ..
                    }) if sp.len() == 1 && matches!(sp[0], Part::Lit(_)) => {
                        let fmt = match &sp[0] {
                            Part::Lit(s) => s.clone().replace("%n", "\n"),
                            _ => unreachable!(),
                        };
                        let mut parts = self.format_parts(&fmt, &args[1..], line, "c")?;
                        if let Some(Part::Lit(last)) = parts.last_mut() {
                            if last.ends_with('\n') {
                                last.pop();
                            }
                        }
                        parts
                    }
                    _ => args_to_parts(args),
                }
            } else {
                args_to_parts(args)
            };
            return Ok(Some(Stmt {
                kind: StmtKind::Print(parts),
                line,
            }));
        }
        // console.log(x)
        if name == "console" {
            let save = self.pos;
            self.bump();
            let ok = self.eat_sym(".")
                && matches!(self.ident_name().as_deref(), Some("log" | "info" | "error"));
            if !ok {
                self.pos = save;
                return Ok(None);
            }
            self.bump();
            let args = self.parse_args()?;
            self.note(line, "node", "print");
            self.end_of_statement()?;
            return Ok(Some(Stmt {
                kind: StmtKind::Print(args_to_parts(args)),
                line,
            }));
        }
        match name.as_str() {
            "println!" | "print!" => {
                self.bump();
                let args = self.parse_args()?;
                self.note(line, "rust", "print");
                self.end_of_statement()?;
                let parts = match args.first() {
                    Some(Expr {
                        kind: ExprKind::Str(sp),
                        ..
                    }) if sp.len() == 1 && matches!(sp[0], Part::Lit(_)) => {
                        let fmt = match &sp[0] {
                            Part::Lit(s) => s.clone(),
                            _ => unreachable!(),
                        };
                        self.format_parts(&fmt, &args[1..], line, "rust")?
                    }
                    _ => args_to_parts(args),
                };
                Ok(Some(Stmt {
                    kind: StmtKind::Print(parts),
                    line,
                }))
            }
            "printf" => {
                self.bump();
                let args = self.parse_args()?;
                self.note(line, "c", "print");
                self.end_of_statement()?;
                let parts = match args.first() {
                    Some(Expr {
                        kind: ExprKind::Str(sp),
                        ..
                    }) if sp.len() == 1 && matches!(sp[0], Part::Lit(_)) => {
                        let fmt = match &sp[0] {
                            Part::Lit(s) => s.clone(),
                            _ => unreachable!(),
                        };
                        let mut parts = self.format_parts(&fmt, &args[1..], line, "c")?;
                        // printf bez \n: CX80 print zawsze kończy linię;
                        // końcowe \n z formatu zdejmujemy (print je doda)
                        if let Some(Part::Lit(last)) = parts.last_mut() {
                            if last.ends_with('\n') {
                                last.pop();
                            }
                        }
                        parts
                    }
                    _ => args_to_parts(args),
                };
                Ok(Some(Stmt {
                    kind: StmtKind::Print(parts),
                    line,
                }))
            }
            "print" | "println" | "puts" | "echo" => {
                let detected = match name.as_str() {
                    "puts" => "ruby",
                    "println" => "kotlin",
                    "echo" => "php",
                    _ => "python/mould",
                };
                self.bump();
                // print[x] styl MOULD, print(x), puts x, print x
                let parts = if name != "echo" && (self.is_sym("(") || self.is_sym("[")) {
                    let mould_style = self.is_sym("[");
                    let args = self.parse_args()?;
                    if mould_style {
                        self.note(line, "mould", "print");
                    } else {
                        self.note(line, detected, "print");
                    }
                    args_to_parts(args)
                } else if matches!(self.cur().tok, Tok::Newline | Tok::Eof)
                    || self.is_sym(";")
                    || self.is_sym("}")
                {
                    self.note(line, detected, "print");
                    Vec::new()
                } else if name == "echo" {
                    // PHP: echo $x . "\n"; / echo $x, $y;
                    let mut args = vec![self.parse_expr()?];
                    while self.eat_sym(",") {
                        args.push(self.parse_expr()?);
                    }
                    self.note(line, detected, "print");
                    let mut parts = args_to_parts(args);
                    // końcowe \n zdejmujemy: CX80 print sam kończy linię
                    if let Some(Part::Lit(last)) = parts.last_mut() {
                        if last.ends_with('\n') {
                            last.pop();
                        }
                    }
                    parts
                } else {
                    let e = self.parse_expr()?;
                    self.note(line, detected, "print");
                    args_to_parts(vec![e])
                };
                self.end_of_statement()?;
                Ok(Some(Stmt {
                    kind: StmtKind::Print(parts),
                    line,
                }))
            }
            _ => Ok(None),
        }
    }

    /// Przypisanie z transformacją Go `xs = append(xs, v)` na Append.
    fn assign_stmt(&self, name: String, expr: Expr, line: usize) -> Result<Stmt, String> {
        if let ExprKind::Call(fname, args) = &expr.kind {
            if fname == "__cx80_append__" && args.len() == 2 {
                if matches!(&args[0].kind, ExprKind::Var(v) if v == &name) {
                    return Ok(Stmt {
                        kind: StmtKind::Append(name, args[1].clone()),
                        line,
                    });
                }
                return Err(self.err_at(
                    line,
                    "append(xs, v) przypisz do tej samej listy: xs = append(xs, v)",
                ));
            }
        }
        Ok(Stmt {
            kind: StmtKind::Assign(name, expr),
            line,
        })
    }

    /// Deklaracja/przypisanie; None, gdy to nie to.
    fn try_parse_assign(&mut self) -> Result<Option<Stmt>, String> {
        let line = self.cur().line;
        // PHP: $x = 42; / $x .= "..."; / $xs[] = 1; / $x++;
        if self.is_sym("$") {
            self.bump();
            let var = self
                .ident_name()
                .ok_or_else(|| self.err("oczekiwano nazwy zmiennej po '$' (PHP)"))?;
            self.bump();
            if self.is_sym("[")
                && matches!(&self.peek_at(1).tok, Tok::Sym(x) if x == "]")
                && matches!(&self.peek_at(2).tok, Tok::Sym(x) if x == "=")
            {
                self.bump();
                self.bump();
                self.bump();
                let expr = self.parse_expr()?;
                self.note(line, "php", "przypisanie");
                self.end_of_statement()?;
                return Ok(Some(Stmt {
                    kind: StmtKind::Append(var, expr),
                    line,
                }));
            }
            if matches!(&self.cur().tok, Tok::Sym(op)
                if ["=", "+=", "-=", "*=", "/=", "%=", ".=", "++", "--"].contains(&op.as_str()))
            {
                let op = match self.bump().tok {
                    Tok::Sym(op) => op,
                    _ => unreachable!(),
                };
                self.note(line, "php", "przypisanie");
                if op == "++" || op == "--" {
                    self.end_of_statement()?;
                    return Ok(Some(Stmt {
                        kind: StmtKind::AugAssign(
                            var,
                            if op == "++" { "+".into() } else { "-".into() },
                            Expr::new(ExprKind::Int(1), line),
                        ),
                        line,
                    }));
                }
                let expr = self.parse_expr()?;
                self.end_of_statement()?;
                if op == "=" {
                    return Ok(Some(self.assign_stmt(var, expr, line)?));
                }
                if op == ".=" {
                    let concat = Expr::new(
                        ExprKind::Bin(
                            Box::new(Expr::new(ExprKind::Var(var.clone()), line)),
                            "+".to_string(),
                            Box::new(expr),
                        ),
                        line,
                    );
                    return Ok(Some(Stmt {
                        kind: StmtKind::Assign(var, concat),
                        line,
                    }));
                }
                return Ok(Some(Stmt {
                    kind: StmtKind::AugAssign(var, op.trim_end_matches('=').to_string(), expr),
                    line,
                }));
            }
            return Ok(None);
        }
        let name = match self.ident_name() {
            Some(n) => n,
            None => return Ok(None),
        };
        // let/var/val/const [mut] nazwa [: typ] [= wyrażenie]
        if matches!(name.as_str(), "let" | "var" | "val" | "const") {
            let detected = match name.as_str() {
                "let" => "rust/node",
                "val" => "kotlin",
                "const" => "node/go",
                _ => "kotlin/node/java/go",
            };
            self.bump();
            let mut detected = detected;
            if self.is_ident("mut") {
                self.bump();
                detected = "rust";
            }
            let var = self
                .ident_name()
                .ok_or_else(|| self.err("oczekiwano nazwy zmiennej po let/var/val/const"))?;
            self.bump();
            let mut type_name: Option<String> = None;
            if self.eat_sym(":") {
                detected = "rust/kotlin";
                type_name = self.ident_name();
                self.skip_return_type();
            } else if matches!(self.ident_name().as_deref(), Some(t) if TYPE_WORDS.contains(&t))
                || (self.is_sym("[") && matches!(&self.peek_at(1).tok, Tok::Sym(x) if x == "]"))
            {
                // Go: var x int = 42 / var xs []int = []int{1, 2}
                detected = "go";
                while self.is_sym("[") || self.is_sym("]") {
                    self.bump();
                }
                type_name = self.ident_name();
                self.skip_return_type();
            }
            let expr = if self.eat_sym("=") {
                self.parse_expr()?
            } else {
                default_value(type_name.as_deref(), line)
            };
            self.note(line, detected, "przypisanie");
            self.end_of_statement()?;
            return Ok(Some(self.assign_stmt(var, expr, line)?));
        }
        // deklaracja typu C/Java: int x = 1; long long x; String s = "...";
        if TYPE_WORDS.contains(&name.as_str()) && name != "var" {
            let save = self.pos;
            let mut type_words = Vec::new();
            while matches!(self.ident_name().as_deref(), Some(t) if TYPE_WORDS.contains(&t)) {
                type_words.push(self.ident_name().unwrap());
                self.bump();
            }
            // Java: int[] t = {1, 2}; — [] po typie
            let java_array =
                self.is_sym("[") && matches!(&self.peek_at(1).tok, Tok::Sym(x) if x == "]");
            if java_array {
                self.bump();
                self.bump();
            }
            if let Some(var) = self.ident_name() {
                // funkcja C: int f(...) { } obsłużona w dyspozycji wcześniej
                self.bump();
                let expr = if self.eat_sym("=") {
                    if java_array && self.is_sym("{") {
                        self.bump();
                        let mut items = Vec::new();
                        loop {
                            self.skip_newlines();
                            if self.eat_sym("}") {
                                break;
                            }
                            items.push(self.parse_expr()?);
                            self.skip_newlines();
                            if !self.eat_sym(",") {
                                self.expect_sym("}")?;
                                break;
                            }
                        }
                        Expr::new(ExprKind::List(items), line)
                    } else {
                        self.parse_expr()?
                    }
                } else if java_array {
                    Expr::new(ExprKind::List(Vec::new()), line)
                } else {
                    default_value(type_words.last().map(|s| s.as_str()), line)
                };
                self.note(
                    line,
                    if java_array { "java" } else { "c/cpp/java" },
                    "przypisanie",
                );
                // int a = 1, b = 2; — kolejne deklaracje jako osobne instrukcje
                let mut stmts = vec![Stmt {
                    kind: StmtKind::Assign(var, expr),
                    line,
                }];
                while self.eat_sym(",") {
                    let var2 = self
                        .ident_name()
                        .ok_or_else(|| self.err("oczekiwano nazwy zmiennej po ','"))?;
                    self.bump();
                    let expr2 = if self.eat_sym("=") {
                        self.parse_expr()?
                    } else {
                        default_value(type_words.last().map(|s| s.as_str()), line)
                    };
                    stmts.push(Stmt {
                        kind: StmtKind::Assign(var2, expr2),
                        line,
                    });
                }
                self.end_of_statement()?;
                if stmts.len() == 1 {
                    let only = stmts.pop().unwrap();
                    if let StmtKind::Assign(var, expr) = only.kind {
                        return Ok(Some(self.assign_stmt(var, expr, line)?));
                    }
                    return Ok(Some(only));
                }
                return Ok(Some(Stmt {
                    kind: StmtKind::If(vec![(Expr::new(ExprKind::Bool(true), line), stmts)], None),
                    line,
                }));
            }
            self.pos = save;
            return Ok(None);
        }
        // samo przypisanie: x = 1 / x += 1 / x++ / x-- / Go x := 1
        let next = &self.peek_at(1).tok;
        if matches!(next, Tok::Sym(s) if s == "=" || s == ":=" || s == "+=" || s == "-=" || s == "*=" || s == "/=" || s == "%=")
        {
            self.bump();
            let op = match self.bump().tok {
                Tok::Sym(s) => s,
                _ => unreachable!(),
            };
            let expr = self.parse_expr()?;
            self.note(
                line,
                if op == ":=" { "go" } else { "python/ruby" },
                "przypisanie",
            );
            self.end_of_statement()?;
            if op == "=" || op == ":=" {
                return Ok(Some(self.assign_stmt(name, expr, line)?));
            }
            return Ok(Some(Stmt {
                kind: StmtKind::AugAssign(name, op.trim_end_matches('=').to_string(), expr),
                line,
            }));
        }
        if matches!(next, Tok::Sym(s) if s == "++" || s == "--") {
            self.bump();
            let inc = self.is_sym("++");
            self.bump();
            self.note(line, "c/node", "przypisanie");
            self.end_of_statement()?;
            return Ok(Some(Stmt {
                kind: StmtKind::AugAssign(
                    name,
                    if inc { "+".into() } else { "-".into() },
                    Expr::new(ExprKind::Int(1), line),
                ),
                line,
            }));
        }
        Ok(None)
    }
}

fn default_value(type_name: Option<&str>, line: usize) -> Expr {
    match type_name {
        Some("bool") | Some("Boolean") | Some("boolean") => Expr::new(ExprKind::Bool(false), line),
        Some("float") | Some("double") | Some("f32") | Some("f64") | Some("Float")
        | Some("Double") => Expr::new(ExprKind::Float("0.0".to_string()), line),
        Some("String") | Some("string") | Some("str") | Some("char") => {
            Expr::new(ExprKind::Str(vec![Part::Lit(String::new())]), line)
        }
        _ => Expr::new(ExprKind::Int(0), line),
    }
}

fn args_to_parts(args: Vec<Expr>) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    for (i, arg) in args.into_iter().enumerate() {
        if i > 0 {
            parts.push(Part::Lit(" ".to_string()));
        }
        match arg.kind {
            ExprKind::Str(sp) => parts.extend(sp),
            _ => parts.push(Part::Expr(Box::new(arg))),
        }
    }
    parts
}

impl Parser {
    fn parse_statement(&mut self) -> Result<Option<Stmt>, String> {
        let line = self.cur().line;
        let indent = self.cur().indent;
        // ++x / --x jako instrukcja
        if self.is_sym("++") || self.is_sym("--") {
            let inc = self.is_sym("++");
            self.bump();
            let name = self
                .ident_name()
                .ok_or_else(|| self.err("oczekiwano zmiennej po ++/--"))?;
            self.bump();
            self.note(line, "c/node", "przypisanie");
            self.end_of_statement()?;
            return Ok(Some(Stmt {
                kind: StmtKind::AugAssign(
                    name,
                    if inc { "+".into() } else { "-".into() },
                    Expr::new(ExprKind::Int(1), line),
                ),
                line,
            }));
        }
        // PHP: instrukcja zaczyna się od $zmiennej
        if self.is_sym("$") {
            if let Some(stmt) = self.try_parse_assign()? {
                return Ok(Some(stmt));
            }
            return Err(
                self.err("instrukcja PHP poza podzbiorem CX80 ($x = ..., $x++, $xs[] = ...)")
            );
        }
        let name = match self.ident_name() {
            Some(n) => n,
            None => {
                return Err(self.err(
                    "instrukcja poza podzbiorem CX80 (zmienne, funkcje, if/while/for, print, wywołania)",
                ))
            }
        };
        match name.as_str() {
            // linie kleju między językami: importy/include/using
            "import" | "from" | "using" | "package" | "use" | "require" | "include" => {
                let detected = match name.as_str() {
                    "import" | "from" => "python/kotlin",
                    "using" => "cpp",
                    "use" => "rust",
                    "require" => "ruby",
                    _ => "wspolna",
                };
                self.note(line, detected, "import");
                self.bump();
                if self.is_sym("(") {
                    // Go: import ( "fmt" "os" ) — blok importów
                    let mut depth = 0usize;
                    loop {
                        match &self.cur().tok {
                            Tok::Sym(x) if x == "(" => depth += 1,
                            Tok::Sym(x) if x == ")" => {
                                depth -= 1;
                                self.bump();
                                if depth == 0 {
                                    break;
                                }
                                continue;
                            }
                            Tok::Eof => break,
                            _ => {}
                        }
                        self.bump();
                    }
                } else {
                    self.skip_to_eol();
                }
                Ok(None)
            }
            "if" => Ok(Some(self.parse_if()?)),
            "while" => Ok(Some(self.parse_while()?)),
            "for" => Ok(Some(self.parse_for()?)),
            "foreach" => Ok(Some(self.parse_foreach()?)),
            "return" => {
                self.bump();
                let expr = if matches!(self.cur().tok, Tok::Newline | Tok::Eof)
                    || self.is_sym(";")
                    || self.is_sym("}")
                    || self.is_ident("end")
                {
                    None
                } else {
                    Some(self.parse_expr()?)
                };
                self.note(line, "wspolna", "return");
                self.end_of_statement()?;
                if self.in_function == 0 {
                    // return w main/programie głównym: koniec programu, ignorowany
                    return Ok(None);
                }
                Ok(Some(Stmt {
                    kind: StmtKind::Return(expr),
                    line,
                }))
            }
            "break" | "continue" => {
                if self.loop_depth == 0 {
                    return Err(self.err_at(line, &format!("'{name}' poza pętlą")));
                }
                self.bump();
                self.note(line, "wspolna", &name.clone());
                self.end_of_statement()?;
                Ok(Some(Stmt {
                    kind: if name == "break" {
                        StmtKind::Break
                    } else {
                        StmtKind::Continue
                    },
                    line,
                }))
            }
            "fn" | "fun" | "function" | "def" | "func" => {
                let detected = match name.as_str() {
                    "fn" => "rust/mould",
                    "fun" => "kotlin",
                    "func" => "go",
                    "function" => {
                        // PHP function f($a) vs node function f(a):
                        // $ w parametrach rozstrzyga
                        let mut php = false;
                        let mut i = self.pos + 1;
                        loop {
                            match &self.tokens[i.min(self.tokens.len() - 1)].tok {
                                Tok::Sym(x) if x == "$" => {
                                    php = true;
                                    break;
                                }
                                Tok::Sym(x) if x == "{" || x == ":" => break,
                                Tok::Newline | Tok::Eof => break,
                                _ => {}
                            }
                            i += 1;
                        }
                        if php {
                            "php"
                        } else {
                            "node"
                        }
                    }
                    _ => "python/ruby",
                };
                self.bump();
                let fname = self
                    .ident_name()
                    .ok_or_else(|| self.err("oczekiwano nazwy funkcji"))?;
                self.bump();
                // def f a, b (ruby bez nawiasów)
                let stmt = if name == "def"
                    && !self.is_sym("(")
                    && !self.is_sym("[")
                    && !self.is_sym(":")
                    && !matches!(self.cur().tok, Tok::Newline)
                {
                    let mut params = Vec::new();
                    loop {
                        let p = self
                            .ident_name()
                            .ok_or_else(|| self.err("oczekiwano parametru funkcji"))?;
                        params.push(p);
                        self.bump();
                        if !self.eat_sym(",") {
                            break;
                        }
                    }
                    self.in_function += 1;
                    let block = self.parse_block(indent);
                    self.in_function -= 1;
                    let (body, style) = block?;
                    if style == BlockStyle::End {
                        self.expect_end()?;
                    }
                    self.note(line, "ruby", "funkcja");
                    if fname == "main" {
                        return Err(self.err_at(line, "main definiuj składnią z blokiem {} albo :"));
                    }
                    self.functions.push(FuncDef {
                        name: fname,
                        params,
                        body,
                        line,
                        origin: "ruby".to_string(),
                        module: None,
                    });
                    None
                } else {
                    self.parse_function(detected, fname, line, indent)?
                };
                Ok(stmt)
            }
            // modyfikatory przed funkcją/deklaracją C/Java
            "public" | "private" | "protected" | "static" | "final" | "abstract" => {
                self.bump();
                self.parse_statement()
            }
            "class" => {
                // Java: public class Main { ... } to przezroczysta
                // otoczka emitowanego programu; inne klasy poza
                // podzbiorem CX80.
                self.bump();
                let cname = self.ident_name().unwrap_or_default();
                if cname != "Main" {
                    return Err(self.err_at(
                        line,
                        &format!(
                            "klasa '{cname}' poza podzbiorem CX80 (tylko otoczka public class Main z emitu Java; zmienne, funkcje, if/while/for, print, listy)"
                        ),
                    ));
                }
                self.bump();
                self.skip_newlines();
                self.expect_sym("{")?;
                let body = self.parse_statements(0, &[])?;
                self.expect_sym("}")?;
                self.note(line, "java", "klasa Main");
                Ok(Some(Stmt {
                    kind: StmtKind::If(
                        vec![(Expr::new(ExprKind::Bool(true), line), body)],
                        None,
                    ),
                    line,
                }))
            }
            "struct" | "interface" | "enum" | "trait" | "impl" | "mould" | "try"
            | "switch" | "match" | "do" | "async" | "await" | "yield" | "throw" | "raise"
            | "with" | "lambda" | "object" | "namespace" | "template" | "extends" | "go"
            | "defer" | "select" | "chan" | "type" => Err(self
                .err_at(
                    line,
                    &format!(
                        "'{name}' poza podzbiorem CX80 (zmienne, funkcje, if/while/for, print, listy) — klasy/async/generyki nie są mieszane"
                    ),
                )),
            "end" | "else" | "elif" | "elsif" => Err(self.err_at(
                line,
                &format!("'{name}' bez pasującego bloku if/while/for/funkcji"),
            )),
            _ => {
                // funkcja w stylu C/Java: typ nazwa(parametry) { }
                if TYPE_WORDS.contains(&name.as_str()) && name != "var" {
                    let save = self.pos;
                    let mut i = self.pos;
                    while matches!(&self.tokens[i.min(self.tokens.len()-1)].tok,
                        Tok::Ident(t) if TYPE_WORDS.contains(&t.as_str()))
                    {
                        i += 1;
                    }
                    let fname_tok = &self.tokens[i.min(self.tokens.len() - 1)].tok;
                    let after = &self.tokens[(i + 1).min(self.tokens.len() - 1)].tok;
                    if let Tok::Ident(fname) = fname_tok {
                        if matches!(after, Tok::Sym(s) if s == "(") {
                            let fname = fname.clone();
                            self.pos = i + 1;
                            return self.parse_function("c/cpp", fname, line, indent);
                        }
                    }
                    self.pos = save;
                }
                if let Some(stmt) = self.try_parse_print()? {
                    return Ok(Some(stmt));
                }
                if let Some(stmt) = self.try_parse_assign()? {
                    return Ok(Some(stmt));
                }
                // wywołanie funkcji / append jako instrukcja
                let expr = self.parse_expr()?;
                self.note(line, "wspolna", "wywołanie");
                self.end_of_statement()?;
                match &expr.kind {
                    ExprKind::Call(_, _) | ExprKind::Bracket(_, _) => Ok(Some(Stmt {
                        kind: StmtKind::CallStmt(expr),
                        line,
                    })),
                    _ => Err(self.err_at(
                        line,
                        "instrukcja poza podzbiorem CX80 (oczekiwano wywołania funkcji)",
                    )),
                }
            }
        }
    }

    // -----------------------------------------------------------------
    // Wyrażenia
    // -----------------------------------------------------------------

    fn parse_expr(&mut self) -> Result<Expr, String> {
        self.parse_or()
    }

    fn binary_op(&mut self, ops: &[&str]) -> Option<String> {
        match &self.cur().tok {
            Tok::Sym(s) if ops.contains(&s.as_str()) => {
                let op = s.clone();
                self.bump();
                self.skip_newlines();
                Some(op)
            }
            Tok::Ident(k) if ops.contains(&k.as_str()) => {
                let op = k.clone();
                self.bump();
                self.skip_newlines();
                Some(op)
            }
            _ => None,
        }
    }

    fn parse_or(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_and()?;
        while let Some(op) = self.binary_op(&["||", "or"]) {
            let line = lhs.line;
            let rhs = self.parse_and()?;
            lhs = Expr::new(ExprKind::Bin(Box::new(lhs), op, Box::new(rhs)), line);
        }
        Ok(lhs)
    }

    fn parse_and(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_equality()?;
        while let Some(op) = self.binary_op(&["&&", "and"]) {
            let line = lhs.line;
            let rhs = self.parse_equality()?;
            lhs = Expr::new(ExprKind::Bin(Box::new(lhs), op, Box::new(rhs)), line);
        }
        Ok(lhs)
    }

    fn parse_equality(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_comparison()?;
        loop {
            // is / is not / in / not in
            let op = if self.is_ident("is") {
                self.bump();
                if self.is_ident("not") {
                    self.bump();
                    Some("!=".to_string())
                } else {
                    Some("==".to_string())
                }
            } else if self.is_ident("in") {
                self.bump();
                Some("in".to_string())
            } else if self.is_ident("not")
                && matches!(&self.peek_at(1).tok, Tok::Ident(k) if k == "in")
            {
                self.bump();
                self.bump();
                Some("not in".to_string())
            } else {
                self.binary_op(&["==", "!="])
            };
            match op {
                Some(op) => {
                    self.skip_newlines();
                    let line = lhs.line;
                    let rhs = self.parse_comparison()?;
                    lhs = Expr::new(ExprKind::Bin(Box::new(lhs), op, Box::new(rhs)), line);
                }
                None => break,
            }
        }
        Ok(lhs)
    }

    fn parse_comparison(&mut self) -> Result<Expr, String> {
        let lhs = self.parse_additive()?;
        if let Some(op) = self.binary_op(&["<", "<=", ">", ">="]) {
            let line = lhs.line;
            let rhs = self.parse_additive()?;
            if matches!(&self.cur().tok, Tok::Sym(s) if ["<", "<=", ">", ">="].contains(&s.as_str()))
            {
                return Err(self.err("porównania łańcuchowe (a < b < c) poza podzbiorem CX80"));
            }
            return Ok(Expr::new(
                ExprKind::Bin(Box::new(lhs), op, Box::new(rhs)),
                line,
            ));
        }
        Ok(lhs)
    }

    fn parse_additive(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_multiplicative()?;
        // PHP konkatenacja kropką: $x . "y" — we wspólnym IR to +
        while let Some(op) = self.binary_op(&["+", "-", "."]) {
            let line = lhs.line;
            let rhs = self.parse_multiplicative()?;
            let op = if op == "." { "+".to_string() } else { op };
            lhs = Expr::new(ExprKind::Bin(Box::new(lhs), op, Box::new(rhs)), line);
        }
        Ok(lhs)
    }

    fn parse_multiplicative(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_power()?;
        while let Some(op) = self.binary_op(&["*", "/", "%"]) {
            let line = lhs.line;
            let rhs = self.parse_power()?;
            lhs = Expr::new(ExprKind::Bin(Box::new(lhs), op, Box::new(rhs)), line);
        }
        Ok(lhs)
    }

    fn parse_power(&mut self) -> Result<Expr, String> {
        let lhs = self.parse_unary()?;
        if self.is_sym("**") {
            self.bump();
            self.skip_newlines();
            let line = lhs.line;
            let rhs = self.parse_power()?;
            return Ok(Expr::new(
                ExprKind::Bin(Box::new(lhs), "**".to_string(), Box::new(rhs)),
                line,
            ));
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<Expr, String> {
        let line = self.cur().line;
        if self.is_sym("-") || self.is_sym("!") || self.is_sym("+") {
            let op = match self.bump().tok {
                Tok::Sym(s) => s,
                _ => unreachable!(),
            };
            if op == "+" {
                return self.parse_unary();
            }
            let e = self.parse_unary()?;
            return Ok(Expr::new(ExprKind::Unary(op, Box::new(e)), line));
        }
        if self.is_ident("not") {
            self.bump();
            let e = self.parse_unary()?;
            return Ok(Expr::new(
                ExprKind::Unary("not".to_string(), Box::new(e)),
                line,
            ));
        }
        if self.is_sym("++") || self.is_sym("--") {
            return Err(
                self.err("++/-- wewnątrz wyrażenia poza podzbiorem CX80 (użyj jako instrukcji)")
            );
        }
        // rzutowanie C/C++: (long long)(x), (int)x — rdzenie c/cpp
        // emitują je z Translations; we wspólnym IR rzutowanie znika
        if self.is_sym("(") {
            let mut i = 1;
            let mut saw_type = false;
            loop {
                match &self.peek_at(i).tok {
                    Tok::Ident(w) if TYPE_WORDS.contains(&w.as_str()) => {
                        saw_type = true;
                        i += 1;
                    }
                    Tok::Sym(x) if x == "*" => i += 1,
                    _ => break,
                }
            }
            if saw_type && matches!(&self.peek_at(i).tok, Tok::Sym(x) if x == ")") {
                for _ in 0..=i {
                    self.bump();
                }
                return self.parse_unary();
            }
        }
        self.parse_postfix()
    }

    fn parse_postfix(&mut self) -> Result<Expr, String> {
        let mut expr = self.parse_primary()?;
        loop {
            if self.is_sym("[") {
                // indeksowanie wyrażenia złożonego: xs[0][1], f()[0]
                // (nazwa[args] obsłużona w primary jako Bracket)
                let line = self.cur().line;
                self.bump();
                self.skip_newlines();
                let idx = self.parse_expr()?;
                self.skip_newlines();
                if self.is_sym(":") {
                    return Err(self.err("wycinki list (xs[a:b]) poza podzbiorem CX80"));
                }
                self.expect_sym("]")?;
                expr = Expr::new(ExprKind::Index(Box::new(expr), Box::new(idx)), line);
                continue;
            }
            if self.is_sym(".") && matches!(&self.peek_at(1).tok, Tok::Ident(_)) {
                let line = self.cur().line;
                self.bump();
                let method = self
                    .ident_name()
                    .ok_or_else(|| self.err("oczekiwano nazwy metody po '.'"))?;
                self.bump();
                match method.as_str() {
                    "len" | "length" | "size" | "count" => {
                        if self.is_sym("(") {
                            let args = self.parse_args()?;
                            if !args.is_empty() {
                                return Err(self.err_at(line, "len()/length()/size() bez argumentów"));
                            }
                        }
                        expr = Expr::new(ExprKind::Len(Box::new(expr)), line);
                    }
                    "push" | "append" | "add" => {
                        let args = self.parse_args()?;
                        if args.len() != 1 {
                            return Err(self.err_at(line, "push/append przyjmuje 1 argument"));
                        }
                        // tylko jako instrukcja: znacznik przez CallStmt w dyspozycji
                        expr = Expr::new(
                            ExprKind::Call(
                                "__cx80_append__".to_string(),
                                vec![expr, args.into_iter().next().unwrap()],
                            ),
                            line,
                        );
                    }
                    "pop" => {
                        let args = self.parse_args()?;
                        if !args.is_empty() {
                            return Err(self.err_at(line, "pop() bez argumentów w podzbiorze CX80"));
                        }
                        expr = Expr::new(ExprKind::Pop(Box::new(expr)), line);
                    }
                    "to_string" | "toString" | "to_str" => {
                        if self.is_sym("(") {
                            let _ = self.parse_args()?;
                        }
                        expr = Expr::new(
                            ExprKind::Call("str".to_string(), vec![expr]),
                            line,
                        );
                    }
                    _ => {
                        return Err(self.err_at(
                            line,
                            &format!(
                                "metoda '.{method}' poza podzbiorem CX80 (len/length/size, push/append, pop, to_string)"
                            ),
                        ))
                    }
                }
                continue;
            }
            if self.is_sym("++") || self.is_sym("--") {
                return Err(self
                    .err("++/-- wewnątrz wyrażenia poza podzbiorem CX80 (użyj jako instrukcji)"));
            }
            break;
        }
        Ok(expr)
    }

    fn parse_string_parts(&mut self, raw: Vec<RawPart>, line: usize) -> Result<Vec<Part>, String> {
        let mut parts = Vec::new();
        for part in raw {
            match part {
                RawPart::Lit(s) => parts.push(Part::Lit(s)),
                RawPart::ExprSrc(src) => {
                    let lexed = Lexer::new(&src, &self.src_name, line).run()?;
                    let mut sub = Parser {
                        tokens: lexed.tokens,
                        pos: 0,
                        src_name: self.src_name.clone(),
                        hint: self.hint.clone(),
                        map: Vec::new(),
                        functions: Vec::new(),
                        in_function: self.in_function,
                        loop_depth: 0,
                    };
                    let e = sub.parse_expr()?;
                    sub.skip_newlines();
                    if !matches!(sub.cur().tok, Tok::Eof) {
                        return Err(self.err_at(line, "złe wyrażenie w interpolacji stringa"));
                    }
                    parts.push(Part::Expr(Box::new(e)));
                }
            }
        }
        Ok(parts)
    }

    fn parse_primary(&mut self) -> Result<Expr, String> {
        let token = self.cur().clone();
        let line = token.line;
        match token.tok {
            Tok::Int(v) => {
                self.bump();
                Ok(Expr::new(ExprKind::Int(v), line))
            }
            Tok::Float(s) => {
                self.bump();
                Ok(Expr::new(ExprKind::Float(s), line))
            }
            Tok::Str(raw) => {
                self.bump();
                let parts = self.parse_string_parts(raw, line)?;
                Ok(Expr::new(ExprKind::Str(parts), line))
            }
            Tok::Sym(s) if s == "(" => {
                self.bump();
                self.skip_newlines();
                let e = self.parse_expr()?;
                self.skip_newlines();
                if self.is_sym(",") {
                    return Err(self.err("krotki (a, b) poza podzbiorem CX80"));
                }
                self.expect_sym(")")?;
                Ok(e)
            }
            Tok::Sym(s) if s == "[" => {
                // Go: []int{1, 2} / [3]int{1, 2, 3} / []string{"a"}
                let go_slice = {
                    let mut i = 1usize;
                    if matches!(&self.peek_at(i).tok, Tok::Int(_)) {
                        i += 1;
                    }
                    matches!(&self.peek_at(i).tok, Tok::Sym(x) if x == "]")
                        && matches!(&self.peek_at(i + 1).tok, Tok::Ident(_))
                        && (matches!(&self.peek_at(i + 2).tok, Tok::Sym(x) if x == "{")
                            || (matches!(&self.peek_at(i + 2).tok, Tok::Sym(x) if x == "{")
                                && matches!(&self.peek_at(i + 3).tok, Tok::Sym(x) if x == "}")))
                };
                if go_slice {
                    // zjedz [..]typ oraz opcjonalne {} z []interface{}
                    self.bump(); // [
                    if matches!(self.cur().tok, Tok::Int(_)) {
                        self.bump();
                    }
                    self.expect_sym("]")?;
                    self.bump(); // typ elementu
                    if self.is_sym("{")
                        && matches!(&self.peek_at(1).tok, Tok::Sym(x) if x == "}")
                        && matches!(&self.peek_at(2).tok, Tok::Sym(x) if x == "{")
                    {
                        self.bump();
                        self.bump();
                    }
                    self.expect_sym("{")?;
                    let mut items = Vec::new();
                    loop {
                        self.skip_newlines();
                        if self.eat_sym("}") {
                            break;
                        }
                        items.push(self.parse_expr()?);
                        self.skip_newlines();
                        if !self.eat_sym(",") {
                            self.expect_sym("}")?;
                            break;
                        }
                    }
                    return Ok(Expr::new(ExprKind::List(items), line));
                }
                self.bump();
                let mut items = Vec::new();
                loop {
                    self.skip_newlines();
                    if self.eat_sym("]") {
                        break;
                    }
                    items.push(self.parse_expr()?);
                    self.skip_newlines();
                    if !self.eat_sym(",") {
                        self.expect_sym("]")?;
                        break;
                    }
                }
                Ok(Expr::new(ExprKind::List(items), line))
            }
            Tok::Sym(s) if s == "$" => {
                // PHP: $x / $xs[0] / $f()
                self.bump();
                let name = self
                    .ident_name()
                    .ok_or_else(|| self.err("oczekiwano nazwy zmiennej po '$' (PHP)"))?;
                self.bump();
                if self.is_sym("(") {
                    let args = self.parse_args()?;
                    return self.make_call(name, args, line);
                }
                if self.is_sym("[") {
                    let args = self.parse_args()?;
                    if args.len() == 1 {
                        return Ok(Expr::new(
                            ExprKind::Index(
                                Box::new(Expr::new(ExprKind::Var(name), line)),
                                Box::new(args.into_iter().next().unwrap()),
                            ),
                            line,
                        ));
                    }
                    return Ok(Expr::new(ExprKind::Bracket(name, args), line));
                }
                Ok(Expr::new(ExprKind::Var(name), line))
            }
            Tok::Sym(s) if s == "{" => Err(self.err_at(
                line,
                "słowniki/zbiory { } poza podzbiorem CX80 (listy [ ] są obsługiwane)",
            )),
            Tok::Ident(name) => {
                match name.as_str() {
                    "true" | "True" => {
                        self.bump();
                        return Ok(Expr::new(ExprKind::Bool(true), line));
                    }
                    "false" | "False" => {
                        self.bump();
                        return Ok(Expr::new(ExprKind::Bool(false), line));
                    }
                    "null" | "nil" | "None" | "nullptr" | "undefined" => {
                        self.bump();
                        return Ok(Expr::new(ExprKind::Null, line));
                    }
                    "lambda" | "fn" | "function" | "fun" => {
                        return Err(self.err_at(line, "domknięcia/lambda poza podzbiorem CX80"))
                    }
                    _ => {}
                }
                if name == "new" {
                    return self.parse_new(line);
                }
                // wywołania kropkowe nowych rdzeni: fmt.Sprintf,
                // String.format, Math.pow/abs/min/max, slices.Contains,
                // java.util.List.of
                if matches!(&self.peek_at(1).tok, Tok::Sym(x) if x == ".")
                    && matches!(&self.peek_at(2).tok, Tok::Ident(_))
                {
                    if let Some(expr) = self.try_parse_dotted_call(&name, line)? {
                        return Ok(expr);
                    }
                }
                self.bump();
                if self.is_sym("(") {
                    let args = self.parse_args()?;
                    return self.make_call(name, args, line);
                }
                if self.is_sym("[") {
                    // nazwa[args]: wywołanie MOULD albo indeksowanie
                    let args = self.parse_args()?;
                    if name == "len" && args.len() == 1 {
                        return Ok(Expr::new(
                            ExprKind::Len(Box::new(args.into_iter().next().unwrap())),
                            line,
                        ));
                    }
                    if (name == "input" || name == "read_line") && args.is_empty() {
                        return Ok(Expr::new(ExprKind::Input, line));
                    }
                    return Ok(Expr::new(ExprKind::Bracket(name, args), line));
                }
                Ok(Expr::new(ExprKind::Var(name), line))
            }
            _ => Err(self.err("oczekiwano wyrażenia (liczba, string, zmienna, wywołanie, lista)")),
        }
    }

    /// Java `new`: tylko tablice i ArrayList z emitu CX80;
    /// inne klasy poza podzbiorem (jasny błąd z linią).
    fn parse_new(&mut self, line: usize) -> Result<Expr, String> {
        self.bump(); // new
                     // nazwa typu, ewentualnie kropkowana: java.util.ArrayList
        let mut type_name = String::new();
        loop {
            let part = self
                .ident_name()
                .ok_or_else(|| self.err("oczekiwano typu po 'new'"))?;
            if !type_name.is_empty() {
                type_name.push('.');
            }
            type_name.push_str(&part);
            self.bump();
            if self.is_sym(".")
                && matches!(&self.peek_at(1).tok, Tok::Ident(_))
                && !matches!(&self.peek_at(2).tok, Tok::Sym(x) if x == "(")
            {
                self.bump();
                continue;
            }
            break;
        }
        // parametry generyczne <> / <Long> z emitu ArrayList
        if self.eat_sym("<") {
            let mut depth = 1usize;
            while depth > 0 {
                match &self.cur().tok {
                    Tok::Sym(x) if x == "<" => depth += 1,
                    Tok::Sym(x) if x == ">" => depth -= 1,
                    Tok::Sym(x) if x == ">>" => depth = depth.saturating_sub(2),
                    Tok::Eof => return Err(self.err("niedomknięte <> po new")),
                    _ => {}
                }
                self.bump();
            }
        }
        if self.is_sym("[") {
            // new int[]{1, 2} albo new int[3]
            self.bump();
            if self.eat_sym("]") {
                self.expect_sym("{")?;
                let mut items = Vec::new();
                loop {
                    self.skip_newlines();
                    if self.eat_sym("}") {
                        break;
                    }
                    items.push(self.parse_expr()?);
                    self.skip_newlines();
                    if !self.eat_sym(",") {
                        self.expect_sym("}")?;
                        break;
                    }
                }
                return Ok(Expr::new(ExprKind::List(items), line));
            }
            let size = self.parse_expr()?;
            self.expect_sym("]")?;
            if let ExprKind::Int(n) = size.kind {
                if (0..=100_000).contains(&n) {
                    return Ok(Expr::new(
                        ExprKind::List((0..n).map(|_| Expr::new(ExprKind::Int(0), line)).collect()),
                        line,
                    ));
                }
            }
            return Err(self.err_at(
                line,
                "new typ[rozmiar] tylko ze stałym rozmiarem w podzbiorze CX80",
            ));
        }
        if self.is_sym("(") {
            let args = self.parse_args()?;
            if type_name.ends_with("ArrayList") {
                return match args.len() {
                    0 => Ok(Expr::new(ExprKind::List(Vec::new()), line)),
                    1 => Ok(args.into_iter().next().unwrap()),
                    _ => Err(self.err_at(line, "new ArrayList poza podzbiorem CX80")),
                };
            }
            return Err(self.err_at(
                line,
                &format!(
                    "new {type_name}(...) poza podzbiorem CX80 (klasy Java poza listami nie są mieszane)"
                ),
            ));
        }
        Err(self.err_at(line, &format!("new {type_name} poza podzbiorem CX80")))
    }

    /// Wywołania kropkowe: fmt.Sprintf, String.format, Math.*,
    /// slices.Contains, java.util.List.of. None = nie to (parser
    /// wraca do zwykłej zmiennej i postfix zgłosi metodę).
    fn try_parse_dotted_call(&mut self, name: &str, line: usize) -> Result<Option<Expr>, String> {
        // zbierz łańcuch a.b.c bez zjadania, jeśli nie pasuje
        let save = self.pos;
        let mut chain: Vec<String> = vec![name.to_string()];
        self.bump(); // pierwsza nazwa
        while self.is_sym(".") && matches!(&self.peek_at(1).tok, Tok::Ident(_)) {
            self.bump(); // .
            chain.push(self.ident_name().unwrap());
            self.bump();
        }
        if !self.is_sym("(") {
            self.pos = save;
            return Ok(None);
        }
        let joined = chain.join(".");
        let known = matches!(
            joined.as_str(),
            "fmt.Sprintf"
                | "String.format"
                | "Math.pow"
                | "Math.sqrt"
                | "Math.abs"
                | "Math.min"
                | "Math.max"
                | "Math.round"
                | "slices.Contains"
                | "java.util.List.of"
                | "List.of"
                | "Arrays.asList"
                | "java.util.Arrays.asList"
        );
        if !known {
            self.pos = save;
            return Ok(None);
        }
        let args = self.parse_args()?;
        let expr = match joined.as_str() {
            "fmt.Sprintf" | "String.format" => {
                let fmt = match args.first() {
                    Some(Expr {
                        kind: ExprKind::Str(sp),
                        ..
                    }) if sp.len() == 1 && matches!(sp[0], Part::Lit(_)) => match &sp[0] {
                        Part::Lit(s) => s.clone().replace("%n", "\n"),
                        _ => unreachable!(),
                    },
                    _ => {
                        return Err(self.err_at(
                            line,
                            "Sprintf/String.format: pierwszy argument to format string",
                        ))
                    }
                };
                Expr::new(
                    ExprKind::Str(self.format_parts(&fmt, &args[1..], line, "c")?),
                    line,
                )
            }
            "Math.pow" => {
                if args.len() != 2 {
                    return Err(self.err_at(line, "Math.pow przyjmuje 2 argumenty"));
                }
                let mut it = args.into_iter();
                Expr::new(
                    ExprKind::Bin(
                        Box::new(it.next().unwrap()),
                        "**".to_string(),
                        Box::new(it.next().unwrap()),
                    ),
                    line,
                )
            }
            "Math.sqrt" => {
                if args.len() != 1 {
                    return Err(self.err_at(line, "Math.sqrt przyjmuje 1 argument"));
                }
                Expr::new(
                    ExprKind::Bin(
                        Box::new(args.into_iter().next().unwrap()),
                        "**".to_string(),
                        Box::new(Expr::new(ExprKind::Float("0.5".to_string()), line)),
                    ),
                    line,
                )
            }
            "Math.abs" | "Math.min" | "Math.max" | "Math.round" => {
                let fname = joined.trim_start_matches("Math.").to_string();
                Expr::new(ExprKind::Call(fname, args), line)
            }
            "slices.Contains" => {
                if args.len() != 2 {
                    return Err(self.err_at(line, "slices.Contains przyjmuje 2 argumenty"));
                }
                let mut it = args.into_iter();
                let list = it.next().unwrap();
                let item = it.next().unwrap();
                Expr::new(
                    ExprKind::Bin(Box::new(item), "in".to_string(), Box::new(list)),
                    line,
                )
            }
            _ => Expr::new(ExprKind::List(args), line),
        };
        Ok(Some(expr))
    }

    fn make_call(&mut self, name: String, args: Vec<Expr>, line: usize) -> Result<Expr, String> {
        match name.as_str() {
            "len" => {
                if args.len() != 1 {
                    return Err(self.err_at(line, "len() przyjmuje 1 argument"));
                }
                Ok(Expr::new(
                    ExprKind::Len(Box::new(args.into_iter().next().unwrap())),
                    line,
                ))
            }
            "input" | "read_line" => {
                if !args.is_empty() {
                    return Err(self.err_at(
                        line,
                        "input() bez argumentu w podzbiorze CX80 (prompt wypisz osobnym print)",
                    ));
                }
                Ok(Expr::new(ExprKind::Input, line))
            }
            "range" => Err(self.err_at(line, "range() tylko w pętli for")),
            "print" | "println" | "puts" | "printf" | "echo" => {
                Err(self.err_at(line, "print tylko jako instrukcja, nie wewnątrz wyrażenia"))
            }
            "count" => {
                // PHP count($t) jak len
                if args.len() != 1 {
                    return Err(self.err_at(line, "count() przyjmuje 1 argument"));
                }
                Ok(Expr::new(
                    ExprKind::Len(Box::new(args.into_iter().next().unwrap())),
                    line,
                ))
            }
            "array" => Ok(Expr::new(ExprKind::List(args), line)),
            "append" => {
                // Go append(xs, v); jako instrukcja albo xs = append(xs, v)
                if args.len() != 2 {
                    return Err(self.err_at(line, "append() przyjmuje 2 argumenty"));
                }
                Ok(Expr::new(
                    ExprKind::Call("__cx80_append__".to_string(), args),
                    line,
                ))
            }
            "intdiv" => {
                if args.len() != 2 {
                    return Err(self.err_at(line, "intdiv() przyjmuje 2 argumenty"));
                }
                let mut it = args.into_iter();
                Ok(Expr::new(
                    ExprKind::Bin(
                        Box::new(it.next().unwrap()),
                        "/".to_string(),
                        Box::new(it.next().unwrap()),
                    ),
                    line,
                ))
            }
            "array_pop" => {
                if args.len() != 1 {
                    return Err(self.err_at(line, "array_pop() przyjmuje 1 argument"));
                }
                Ok(Expr::new(
                    ExprKind::Pop(Box::new(args.into_iter().next().unwrap())),
                    line,
                ))
            }
            "fgets" => Ok(Expr::new(ExprKind::Input, line)),
            "trim" => {
                if args.len() == 1 && matches!(args[0].kind, ExprKind::Input) {
                    Ok(Expr::new(ExprKind::Input, line))
                } else {
                    Err(self.err_at(line, "trim() tylko na input w podzbiorze CX80"))
                }
            }
            "in_array" => {
                if args.len() != 2 {
                    return Err(self.err_at(line, "in_array() przyjmuje 2 argumenty"));
                }
                let mut it = args.into_iter();
                let item = it.next().unwrap();
                let list = it.next().unwrap();
                Ok(Expr::new(
                    ExprKind::Bin(Box::new(item), "in".to_string(), Box::new(list)),
                    line,
                ))
            }
            "isset" | "empty" | "unset" => {
                Err(self.err_at(line, &format!("{name}() poza podzbiorem CX80")))
            }
            "sqrt" => {
                if args.len() != 1 {
                    return Err(self.err_at(line, "sqrt() przyjmuje 1 argument"));
                }
                Ok(Expr::new(
                    ExprKind::Bin(
                        Box::new(args.into_iter().next().unwrap()),
                        "**".to_string(),
                        Box::new(Expr::new(ExprKind::Float("0.5".to_string()), line)),
                    ),
                    line,
                ))
            }
            "pow" => {
                if args.len() != 2 {
                    return Err(self.err_at(line, "pow() przyjmuje 2 argumenty"));
                }
                let mut it = args.into_iter();
                Ok(Expr::new(
                    ExprKind::Bin(
                        Box::new(it.next().unwrap()),
                        "**".to_string(),
                        Box::new(it.next().unwrap()),
                    ),
                    line,
                ))
            }
            _ => Ok(Expr::new(ExprKind::Call(name, args), line)),
        }
    }
}

// ---------------------------------------------------------------------
// Sekcje @jezyk, łączenie modułów, walidacja jednej przestrzeni nazw
// ---------------------------------------------------------------------

/// Dzieli źródło na sekcje nagłówkowe `@<jezyk> [nazwa]`. Bez
/// nagłówków: jedna sekcja pomieszana. Zwraca (podpowiedź języka,
/// tekst sekcji, linia startu 1-based).
fn split_sections(
    source: &str,
    src_name: &str,
) -> Result<Vec<(Option<String>, String, usize)>, String> {
    let mut sections: Vec<(Option<String>, Vec<String>, usize)> = Vec::new();
    let mut current: Option<(Option<String>, Vec<String>, usize)> = None;
    let mut saw_header = false;
    for (idx, raw) in source.lines().enumerate() {
        let lineno = idx + 1;
        // PHP: znaczniki <?php / ?> są opcjonalnym klejem, nie kodem
        let raw_owned;
        let raw = {
            let t = raw.trim_start();
            if let Some(rest) = t.strip_prefix("<?php") {
                raw_owned = format!("     {rest}");
                &raw_owned
            } else if t == "?>" {
                raw_owned = String::new();
                &raw_owned
            } else {
                raw
            }
        };
        let line = raw.trim_end();
        if let Some(rest) = line.strip_prefix('@') {
            let parts: Vec<&str> = rest.split_whitespace().collect();
            let header_like = (parts.len() == 1 || parts.len() == 2)
                && parts[0]
                    .chars()
                    .all(|c| c.is_ascii_alphabetic() || c == '+' || c == '#' || c == '.');
            if header_like {
                let lang_word = parts[0].to_ascii_lowercase();
                // sekcja @jezyk rozstrzygana przez rejestr 11 rdzeni silnika
                let Some(core) = crate::cores::core_for_name(&lang_word) else {
                    return Err(format!(
                        "{src_name}:{lineno}: nieznany język '@{}' (znane: {})",
                        parts[0],
                        crate::cores::core_labels().join(", ")
                    ));
                };
                saw_header = true;
                if let Some(done) = current.take() {
                    sections.push(done);
                }
                let label = core.label().to_string();
                current = Some((Some(label), Vec::new(), lineno + 1));
                continue;
            }
        }
        match &mut current {
            Some((_, lines, _)) => lines.push(raw.to_string()),
            None => {
                let t = line.trim();
                if saw_header || (!t.is_empty() && !t.starts_with('#')) {
                    // treść przed pierwszym nagłówkiem: jeśli dalej jest
                    // nagłówek, to błąd; bez nagłówków to zwykły program.
                    // Decyzję podejmujemy po przeskanowaniu całości:
                    // zbieramy jako sekcję bez podpowiedzi.
                    current = Some((None, vec![raw.to_string()], lineno));
                }
            }
        }
    }
    if let Some(done) = current.take() {
        sections.push(done);
    }
    if saw_header {
        if let Some((None, lines, start)) = sections.first() {
            if lines.iter().any(|l| {
                let t = l.trim();
                !t.is_empty() && !t.starts_with('#')
            }) {
                return Err(format!(
                    "{src_name}:{start}: treść przed pierwszym nagłówkiem @<jezyk> (albo usuń nagłówki i mieszaj składnię bez nich)"
                ));
            }
            sections.remove(0);
        }
        for (_, lines, start) in &sections {
            if lines.iter().all(|l| l.trim().is_empty()) {
                return Err(format!("{src_name}:{}: pusty blok @jezyk", start - 1));
            }
        }
    }
    if sections.is_empty() {
        return Err(format!("{src_name}: pusty program CX80"));
    }
    Ok(sections
        .into_iter()
        .map(|(hint, lines, start)| (hint, lines.join("\n"), start))
        .collect())
}

/// Parsuje jedno źródło (moduł pakietu albo plik .cx80): składnia
/// może mieszać się linia po linii, sekcje `@jezyk` są opcjonalne.
pub fn parse_program(source: &str, src_name: &str, hint: Option<&str>) -> Result<Program, String> {
    let sections = split_sections(source, src_name)?;
    let mut programs: Vec<Program> = Vec::new();
    for (section_hint, text, start_line) in sections {
        let effective_hint = section_hint.as_deref().or(hint);
        let lexed = Lexer::new(&text, src_name, start_line).run()?;
        let mut parser = Parser {
            tokens: lexed.tokens,
            pos: 0,
            src_name: src_name.to_string(),
            hint: effective_hint.map(|s| s.to_string()),
            map: Vec::new(),
            functions: Vec::new(),
            in_function: 0,
            loop_depth: 0,
        };
        let body = parser.parse_statements(0, &[])?;
        parser.skip_separators();
        if !matches!(parser.cur().tok, Tok::Eof) {
            return Err(parser.err("nieoczekiwana treść po końcu programu"));
        }
        let mut map = parser.map;
        for (line, origin) in lexed.comments {
            map.push(SyntaxEntry {
                line,
                origin: origin.to_string(),
                kind: "komentarz".to_string(),
                module: None,
            });
        }
        map.sort_by_key(|e| e.line);
        programs.push(Program {
            functions: parser.functions,
            body,
            map,
        });
    }
    merge_programs(programs.into_iter().map(|p| (None, p)).collect())
}

/// Łączy programy modułów/sekcji w jeden program, jedną przestrzeń
/// nazw. Duplikat definicji funkcji = błąd (BLOCK w check).
pub fn merge_programs(parts: Vec<(Option<String>, Program)>) -> Result<Program, String> {
    let mut merged = Program::default();
    for (module, part) in parts {
        for mut f in part.functions {
            if let Some(prev) = merged.functions.iter().find(|p| p.name == f.name) {
                return Err(format!(
                    "duplikat definicji funkcji '{}' ({}:{} i {}:{}) — jedna przestrzeń nazw CX80, zmień nazwę jednej z nich",
                    f.name,
                    prev.module.as_deref().unwrap_or("-"),
                    prev.line,
                    module.as_deref().unwrap_or("-"),
                    f.line
                ));
            }
            f.module = module.clone();
            merged.functions.push(f);
        }
        merged.body.extend(part.body);
        for mut entry in part.map {
            entry.module = module.clone();
            merged.map.push(entry);
        }
    }
    // mapa w kolejności modułów/sekcji, w module po liniach
    Ok(merged)
}

const BUILTINS: &[&str] = &["str", "int", "float", "abs", "min", "max", "round"];

/// Rozstrzyga `nazwa[args]` (wywołanie MOULD vs indeksowanie) i
/// sprawdza jedną przestrzeń nazw: nieznane zmienne/funkcje to
/// jasne błędy z linią, funkcje nie widzą zmiennych globalnych.
pub fn resolve_and_validate(program: &mut Program) -> Result<(), String> {
    let func_names: BTreeSet<String> = program
        .functions
        .iter()
        .filter(|f| f.name != "main")
        .map(|f| f.name.clone())
        .collect();
    for f in &mut program.functions {
        resolve_stmts(&mut f.body, &func_names)?;
    }
    resolve_stmts(&mut program.body, &func_names)?;
    // zakres globalny: sekwencyjne przypisania programu głównego
    let mut globals: BTreeSet<String> = BTreeSet::new();
    validate_stmts(&program.body, &mut globals, &func_names, None)?;
    for f in &program.functions {
        if f.name == "main" {
            continue;
        }
        let mut locals: BTreeSet<String> = f.params.iter().cloned().collect();
        validate_stmts(&f.body, &mut locals, &func_names, Some(&globals))?;
    }
    Ok(())
}

fn resolve_stmts(stmts: &mut [Stmt], funcs: &BTreeSet<String>) -> Result<(), String> {
    for stmt in stmts {
        resolve_stmt(stmt, funcs)?;
    }
    Ok(())
}

fn resolve_stmt(stmt: &mut Stmt, funcs: &BTreeSet<String>) -> Result<(), String> {
    match &mut stmt.kind {
        StmtKind::Assign(_, e) | StmtKind::AugAssign(_, _, e) | StmtKind::CallStmt(e) => {
            resolve_expr(e, funcs)
        }
        StmtKind::Append(_, e) => resolve_expr(e, funcs),
        StmtKind::Print(parts) => {
            for part in parts {
                if let Part::Expr(e) = part {
                    resolve_expr(e, funcs)?;
                }
            }
            Ok(())
        }
        StmtKind::If(branches, else_body) => {
            for (cond, body) in branches {
                resolve_expr(cond, funcs)?;
                resolve_stmts(body, funcs)?;
            }
            if let Some(body) = else_body {
                resolve_stmts(body, funcs)?;
            }
            Ok(())
        }
        StmtKind::While(cond, body) => {
            resolve_expr(cond, funcs)?;
            resolve_stmts(body, funcs)
        }
        StmtKind::ForRange {
            start,
            end,
            step,
            body,
            ..
        } => {
            resolve_expr(start, funcs)?;
            resolve_expr(end, funcs)?;
            if let Some(step) = step {
                resolve_expr(step, funcs)?;
            }
            resolve_stmts(body, funcs)
        }
        StmtKind::ForEach { iter, body, .. } => {
            resolve_expr(iter, funcs)?;
            resolve_stmts(body, funcs)
        }
        StmtKind::Return(Some(e)) => resolve_expr(e, funcs),
        StmtKind::Return(None) | StmtKind::Break | StmtKind::Continue => Ok(()),
    }
}

fn resolve_expr(expr: &mut Expr, funcs: &BTreeSet<String>) -> Result<(), String> {
    match &mut expr.kind {
        ExprKind::Bracket(name, args) => {
            for arg in args.iter_mut() {
                resolve_expr(arg, funcs)?;
            }
            if funcs.contains(name) || BUILTINS.contains(&name.as_str()) {
                let name = name.clone();
                let args = std::mem::take(args);
                expr.kind = ExprKind::Call(name, args);
                Ok(())
            } else if args.len() == 1 {
                let name = name.clone();
                let idx = args.pop().unwrap();
                expr.kind = ExprKind::Index(
                    Box::new(Expr::new(ExprKind::Var(name), expr.line)),
                    Box::new(idx),
                );
                Ok(())
            } else {
                Err(format!(
                    "linia {}: '{}[...]' z {} argumentami, ale funkcja '{}' nie jest zdefiniowana (indeksowanie przyjmuje 1 indeks)",
                    expr.line,
                    name,
                    args.len(),
                    name
                ))
            }
        }
        ExprKind::Call(_, args) | ExprKind::List(args) => {
            for arg in args {
                resolve_expr(arg, funcs)?;
            }
            Ok(())
        }
        ExprKind::Index(a, b) | ExprKind::Bin(a, _, b) => {
            resolve_expr(a, funcs)?;
            resolve_expr(b, funcs)
        }
        ExprKind::Unary(_, e) | ExprKind::Len(e) | ExprKind::Pop(e) => resolve_expr(e, funcs),
        ExprKind::Str(parts) => {
            for part in parts {
                if let Part::Expr(e) = part {
                    resolve_expr(e, funcs)?;
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn validate_stmts(
    stmts: &[Stmt],
    scope: &mut BTreeSet<String>,
    funcs: &BTreeSet<String>,
    globals: Option<&BTreeSet<String>>,
) -> Result<(), String> {
    for stmt in stmts {
        validate_stmt(stmt, scope, funcs, globals)?;
    }
    Ok(())
}

fn validate_stmt(
    stmt: &Stmt,
    scope: &mut BTreeSet<String>,
    funcs: &BTreeSet<String>,
    globals: Option<&BTreeSet<String>>,
) -> Result<(), String> {
    match &stmt.kind {
        StmtKind::Assign(name, e) => {
            validate_expr(e, scope, funcs, globals)?;
            scope.insert(name.clone());
            Ok(())
        }
        StmtKind::AugAssign(name, _, e) => {
            if !scope.contains(name) {
                return Err(format!(
                    "linia {}: zmienna '{name}' użyta przed przypisaniem",
                    stmt.line
                ));
            }
            validate_expr(e, scope, funcs, globals)
        }
        StmtKind::Append(name, e) => {
            if !scope.contains(name) {
                return Err(format!(
                    "linia {}: zmienna '{name}' użyta przed przypisaniem",
                    stmt.line
                ));
            }
            validate_expr(e, scope, funcs, globals)
        }
        StmtKind::Print(parts) => {
            for part in parts {
                if let Part::Expr(e) = part {
                    validate_expr(e, scope, funcs, globals)?;
                }
            }
            Ok(())
        }
        StmtKind::CallStmt(e) => validate_expr(e, scope, funcs, globals),
        StmtKind::If(branches, else_body) => {
            for (cond, body) in branches {
                validate_expr(cond, scope, funcs, globals)?;
                validate_stmts(body, scope, funcs, globals)?;
            }
            if let Some(body) = else_body {
                validate_stmts(body, scope, funcs, globals)?;
            }
            Ok(())
        }
        StmtKind::While(cond, body) => {
            validate_expr(cond, scope, funcs, globals)?;
            validate_stmts(body, scope, funcs, globals)
        }
        StmtKind::ForRange {
            var,
            start,
            end,
            step,
            body,
            ..
        } => {
            validate_expr(start, scope, funcs, globals)?;
            validate_expr(end, scope, funcs, globals)?;
            if let Some(step) = step {
                validate_expr(step, scope, funcs, globals)?;
            }
            scope.insert(var.clone());
            validate_stmts(body, scope, funcs, globals)
        }
        StmtKind::ForEach { var, iter, body } => {
            validate_expr(iter, scope, funcs, globals)?;
            scope.insert(var.clone());
            validate_stmts(body, scope, funcs, globals)
        }
        StmtKind::Return(Some(e)) => validate_expr(e, scope, funcs, globals),
        StmtKind::Return(None) | StmtKind::Break | StmtKind::Continue => Ok(()),
    }
}

fn validate_expr(
    expr: &Expr,
    scope: &BTreeSet<String>,
    funcs: &BTreeSet<String>,
    globals: Option<&BTreeSet<String>>,
) -> Result<(), String> {
    match &expr.kind {
        ExprKind::Var(name) => {
            if scope.contains(name) {
                Ok(())
            } else if globals.map(|g| g.contains(name)).unwrap_or(false) {
                Err(format!(
                    "linia {}: funkcja używa zmiennej globalnej '{name}' — poza podzbiorem CX80, przekaż ją jako parametr",
                    expr.line
                ))
            } else {
                Err(format!(
                    "linia {}: zmienna '{name}' użyta przed przypisaniem (jedna przestrzeń nazw: najpierw ustaw ją dowolną składnią)",
                    expr.line
                ))
            }
        }
        ExprKind::Call(name, args) => {
            if name == "__cx80_append__" {
                // args[0] to lista, args[1] wartość
                for arg in args {
                    validate_expr(arg, scope, funcs, globals)?;
                }
                return Ok(());
            }
            if !funcs.contains(name) && !BUILTINS.contains(&name.as_str()) {
                return Err(format!(
                    "linia {}: wywołanie niezdefiniowanej funkcji '{name}'",
                    expr.line
                ));
            }
            for arg in args {
                validate_expr(arg, scope, funcs, globals)?;
            }
            Ok(())
        }
        ExprKind::Bracket(name, _) => Err(format!(
            "linia {}: nierozstrzygnięte '{name}[...]'",
            expr.line
        )),
        ExprKind::List(items) => {
            for item in items {
                validate_expr(item, scope, funcs, globals)?;
            }
            Ok(())
        }
        ExprKind::Index(a, b) | ExprKind::Bin(a, _, b) => {
            validate_expr(a, scope, funcs, globals)?;
            validate_expr(b, scope, funcs, globals)
        }
        ExprKind::Unary(_, e) | ExprKind::Len(e) | ExprKind::Pop(e) => {
            validate_expr(e, scope, funcs, globals)
        }
        ExprKind::Str(parts) => {
            for part in parts {
                if let Part::Expr(e) = part {
                    validate_expr(e, scope, funcs, globals)?;
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

// ---------------------------------------------------------------------
// Generowanie kanonicznego Pythona (dalej: Translations -> Rust itd.)
// ---------------------------------------------------------------------

fn py_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn is_string_expr(e: &Expr) -> bool {
    matches!(e.kind, ExprKind::Str(_))
}

fn gen_expr(e: &Expr) -> String {
    match &e.kind {
        ExprKind::Int(v) => v.to_string(),
        ExprKind::Float(s) => {
            if s.contains('.') || s.contains('e') || s.contains('E') {
                s.clone()
            } else {
                format!("{s}.0")
            }
        }
        ExprKind::Bool(b) => if *b { "True" } else { "False" }.to_string(),
        // null/nil/None/nullptr: wartownik stringowy (IR nie ma None);
        // print i porównania == null działają, prawdziwość w if nie.
        ExprKind::Null => "\"null\"".to_string(),
        ExprKind::Var(name) => name.clone(),
        ExprKind::Str(parts) => gen_parts_concat(parts),
        ExprKind::List(items) => {
            let inner: Vec<String> = items.iter().map(gen_expr).collect();
            format!("[{}]", inner.join(", "))
        }
        ExprKind::Index(a, b) => format!("{}[{}]", gen_expr(a), gen_expr(b)),
        ExprKind::Call(name, args) => {
            if name == "__cx80_append__" && args.len() == 2 {
                return format!("{}.append({})", gen_expr(&args[0]), gen_expr(&args[1]));
            }
            let inner: Vec<String> = args.iter().map(gen_expr).collect();
            format!("{name}({})", inner.join(", "))
        }
        ExprKind::Bracket(name, args) => {
            // po resolve nie powinno wystąpić; bezpieczny fallback
            let inner: Vec<String> = args.iter().map(gen_expr).collect();
            format!("{name}({})", inner.join(", "))
        }
        ExprKind::Bin(a, op, b) => {
            let py_op = match op.as_str() {
                "&&" => "and",
                "||" => "or",
                // dzielenie jak w Rust/C: całkowite dla liczb całkowitych
                "/" => "//",
                other => other,
            };
            if op == "+" && (is_string_expr(a) || is_string_expr(b)) {
                let mut parts: Vec<Part> = Vec::new();
                for side in [a, b] {
                    match &side.kind {
                        ExprKind::Str(sp) => parts.extend(sp.iter().cloned()),
                        _ => parts.push(Part::Expr(side.clone())),
                    }
                }
                return gen_parts_concat(&parts);
            }
            format!("({} {py_op} {})", gen_expr(a), gen_expr(b))
        }
        ExprKind::Unary(op, e) => {
            let py_op = match op.as_str() {
                "!" => "not ",
                "not" => "not ",
                other => other,
            };
            format!("({py_op}{})", gen_expr(e))
        }
        ExprKind::Len(e) => format!("len({})", gen_expr(e)),
        ExprKind::Input => "input()".to_string(),
        ExprKind::Pop(e) => format!("{}.pop()", gen_expr(e)),
    }
}

fn gen_parts_concat(parts: &[Part]) -> String {
    if parts.is_empty() {
        return "\"\"".to_string();
    }
    if parts.len() == 1 {
        if let Part::Lit(s) = &parts[0] {
            return py_string(s);
        }
    }
    // f-string kanoniczny: Translations tłumaczy go też na C/C++
    // (str() konwersja liczby nie jest tam obsługiwana)
    let mut fstring = String::from("f\"");
    let mut ok = true;
    for part in parts {
        match part {
            Part::Lit(s) => {
                for c in s.chars() {
                    match c {
                        '"' => fstring.push_str("\\\""),
                        '\\' => fstring.push_str("\\\\"),
                        '\n' => fstring.push_str("\\n"),
                        '\t' => fstring.push_str("\\t"),
                        '{' => fstring.push_str("{{"),
                        '}' => fstring.push_str("}}"),
                        c => fstring.push(c),
                    }
                }
            }
            Part::Expr(e) => {
                let code = gen_expr(e);
                if code.contains('"') {
                    ok = false;
                    break;
                }
                fstring.push('{');
                fstring.push_str(&code);
                fstring.push('}');
            }
        }
    }
    if ok {
        fstring.push('"');
        return fstring;
    }
    let pieces: Vec<String> = parts
        .iter()
        .filter(|p| !matches!(p, Part::Lit(s) if s.is_empty()))
        .map(|p| match p {
            Part::Lit(s) => py_string(s),
            Part::Expr(e) => {
                if is_string_expr(e) {
                    gen_expr(e)
                } else {
                    format!("str({})", gen_expr(e))
                }
            }
        })
        .collect();
    format!("({})", pieces.join(" + "))
}

struct Gen {
    out: String,
}

impl Gen {
    fn line(&mut self, indent: usize, text: &str) {
        for _ in 0..indent {
            self.out.push_str("    ");
        }
        self.out.push_str(text);
        self.out.push('\n');
    }

    fn stmts(&mut self, stmts: &[Stmt], indent: usize, continue_fix: Option<&str>) {
        if stmts.is_empty() {
            self.line(indent, "pass");
            return;
        }
        for stmt in stmts {
            self.stmt(stmt, indent, continue_fix);
        }
    }

    fn stmt(&mut self, stmt: &Stmt, indent: usize, continue_fix: Option<&str>) {
        match &stmt.kind {
            StmtKind::Assign(name, e) => {
                self.line(indent, &format!("{name} = {}", gen_expr(e)));
            }
            StmtKind::AugAssign(name, op, e) => {
                let py_op = if op == "/" { "//" } else { op.as_str() };
                self.line(indent, &format!("{name} {py_op}= {}", gen_expr(e)));
            }
            StmtKind::Append(name, e) => {
                self.line(indent, &format!("{name}.append({})", gen_expr(e)));
            }
            StmtKind::Print(parts) => {
                if parts.is_empty() {
                    self.line(indent, "print(\"\")");
                } else if parts.len() == 1 {
                    match &parts[0] {
                        Part::Lit(s) => self.line(indent, &format!("print({})", py_string(s))),
                        Part::Expr(e) => self.line(indent, &format!("print({})", gen_expr(e))),
                    }
                } else {
                    self.line(indent, &format!("print({})", gen_parts_concat(parts)));
                }
            }
            StmtKind::CallStmt(e) => {
                if let ExprKind::Call(name, args) = &e.kind {
                    if name == "__cx80_append__" && args.len() == 2 {
                        self.line(
                            indent,
                            &format!("{}.append({})", gen_expr(&args[0]), gen_expr(&args[1])),
                        );
                        return;
                    }
                }
                self.line(indent, &gen_expr(e));
            }
            StmtKind::Return(Some(e)) => {
                self.line(indent, &format!("return {}", gen_expr(e)));
            }
            StmtKind::Return(None) => self.line(indent, "return"),
            StmtKind::Break => self.line(indent, "break"),
            StmtKind::Continue => {
                if let Some(fix) = continue_fix {
                    self.line(indent, fix);
                }
                self.line(indent, "continue");
            }
            StmtKind::If(branches, else_body) => {
                for (i, (cond, body)) in branches.iter().enumerate() {
                    let kw = if i == 0 { "if" } else { "elif" };
                    self.line(indent, &format!("{kw} {}:", gen_expr(cond)));
                    self.stmts(body, indent + 1, continue_fix);
                }
                if let Some(body) = else_body {
                    self.line(indent, "else:");
                    self.stmts(body, indent + 1, continue_fix);
                }
            }
            StmtKind::While(cond, body) => {
                self.line(indent, &format!("while {}:", gen_expr(cond)));
                self.stmts(body, indent + 1, None);
            }
            StmtKind::ForEach { var, iter, body } => {
                self.line(indent, &format!("for {var} in {}:", gen_expr(iter)));
                self.stmts(body, indent + 1, None);
            }
            StmtKind::ForRange {
                var,
                start,
                end,
                step,
                inclusive,
                body,
            } => {
                let step_val = match step {
                    Some(Expr {
                        kind: ExprKind::Int(v),
                        ..
                    }) => Some(*v),
                    _ => None,
                };
                let descending = matches!(step_val, Some(v) if v < 0);
                if descending {
                    // range z ujemnym krokiem źle tłumaczy się w IR;
                    // generujemy while z poprawką continue
                    let step_expr = gen_expr(step.as_ref().unwrap());
                    let cmp = if *inclusive { ">=" } else { ">" };
                    self.line(indent, &format!("{var} = {}", gen_expr(start)));
                    self.line(indent, &format!("while {var} {cmp} {}:", gen_expr(end)));
                    let fix = format!("{var} += {step_expr}");
                    self.stmts(body, indent + 1, Some(&fix));
                    self.line(indent + 1, &fix);
                } else {
                    let end_expr = if *inclusive {
                        format!("({} + 1)", gen_expr(end))
                    } else {
                        gen_expr(end)
                    };
                    match step {
                        Some(step) => self.line(
                            indent,
                            &format!(
                                "for {var} in range({}, {end_expr}, {}):",
                                gen_expr(start),
                                gen_expr(step)
                            ),
                        ),
                        None => self.line(
                            indent,
                            &format!("for {var} in range({}, {end_expr}):", gen_expr(start)),
                        ),
                    }
                    self.stmts(body, indent + 1, None);
                }
            }
        }
    }
}

/// Kanoniczny Python całego pomieszanego programu: funkcje najpierw,
/// potem program główny. Dalej tłumaczy Translations.
pub fn to_canonical_python(program: &Program) -> String {
    let mut gen = Gen { out: String::new() };
    for f in &program.functions {
        if f.name == "main" {
            continue;
        }
        gen.line(0, &format!("def {}({}):", f.name, f.params.join(", ")));
        gen.stmts(&f.body, 1, None);
        gen.out.push('\n');
    }
    gen.stmts(&program.body, 0, None);
    gen.out
}

// ---------------------------------------------------------------------
// Generatory Go / Java / PHP (rdzenie tylko w CX80, poza Translations)
// ---------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
enum Ty {
    Int,
    Float,
    Bool,
    Str,
    List,
    Null,
    Unknown,
}

fn infer_ty(e: &Expr, types: &std::collections::BTreeMap<String, Ty>) -> Ty {
    match &e.kind {
        ExprKind::Int(_) => Ty::Int,
        ExprKind::Float(_) => Ty::Float,
        ExprKind::Bool(_) => Ty::Bool,
        ExprKind::Str(_) => Ty::Str,
        ExprKind::List(_) => Ty::List,
        ExprKind::Null => Ty::Null,
        ExprKind::Var(name) => types.get(name).copied().unwrap_or(Ty::Unknown),
        ExprKind::Len(_) => Ty::Int,
        ExprKind::Input => Ty::Str,
        ExprKind::Index(a, _) => {
            let _ = a;
            Ty::Unknown
        }
        ExprKind::Pop(_) => Ty::Unknown,
        ExprKind::Call(name, _) => match name.as_str() {
            "str" => Ty::Str,
            "int" | "round" => Ty::Int,
            "float" => Ty::Float,
            _ => Ty::Unknown,
        },
        ExprKind::Bracket(_, _) => Ty::Unknown,
        ExprKind::Unary(op, inner) => {
            if op == "!" || op == "not" {
                Ty::Bool
            } else {
                infer_ty(inner, types)
            }
        }
        ExprKind::Bin(a, op, b) => match op.as_str() {
            "&&" | "||" | "==" | "!=" | "<" | "<=" | ">" | ">=" | "in" | "not in" => Ty::Bool,
            "+" if infer_ty(a, types) == Ty::Str || infer_ty(b, types) == Ty::Str => Ty::Str,
            "**" => Ty::Float,
            _ => {
                if infer_ty(a, types) == Ty::Float || infer_ty(b, types) == Ty::Float {
                    Ty::Float
                } else {
                    Ty::Int
                }
            }
        },
    }
}

fn return_ty(stmts: &[Stmt]) -> Ty {
    let types = std::collections::BTreeMap::new();
    fn scan(stmts: &[Stmt], types: &std::collections::BTreeMap<String, Ty>) -> Option<Ty> {
        for stmt in stmts {
            match &stmt.kind {
                StmtKind::Return(Some(e)) => return Some(infer_ty(e, types)),
                StmtKind::If(branches, else_body) => {
                    for (_, body) in branches {
                        if let Some(t) = scan(body, types) {
                            return Some(t);
                        }
                    }
                    if let Some(body) = else_body {
                        if let Some(t) = scan(body, types) {
                            return Some(t);
                        }
                    }
                }
                StmtKind::While(_, body)
                | StmtKind::ForEach { body, .. }
                | StmtKind::ForRange { body, .. } => {
                    if let Some(t) = scan(body, types) {
                        return Some(t);
                    }
                }
                _ => {}
            }
        }
        None
    }
    scan(stmts, &types).unwrap_or(Ty::Null)
}

fn has_return_value(stmts: &[Stmt]) -> bool {
    stmts.iter().any(|stmt| match &stmt.kind {
        StmtKind::Return(Some(_)) => true,
        StmtKind::If(branches, else_body) => {
            branches.iter().any(|(_, b)| has_return_value(b))
                || else_body
                    .as_ref()
                    .map(|b| has_return_value(b))
                    .unwrap_or(false)
        }
        StmtKind::While(_, body)
        | StmtKind::ForEach { body, .. }
        | StmtKind::ForRange { body, .. } => has_return_value(body),
        _ => false,
    })
}

// --- Go ---------------------------------------------------------------

struct GoGen {
    out: String,
    declared: BTreeSet<String>,
    types: std::collections::BTreeMap<String, Ty>,
}

impl GoGen {
    fn line(&mut self, indent: usize, text: &str) {
        for _ in 0..indent {
            self.out.push('\t');
        }
        self.out.push_str(text);
        self.out.push('\n');
    }

    fn expr(&mut self, e: &Expr) -> String {
        match &e.kind {
            ExprKind::Int(v) => v.to_string(),
            ExprKind::Float(s) => {
                if s.contains('.') || s.contains('e') || s.contains('E') {
                    s.clone()
                } else {
                    format!("{s}.0")
                }
            }
            ExprKind::Bool(b) => b.to_string(),
            ExprKind::Null => "nil".to_string(),
            ExprKind::Var(name) => name.clone(),
            ExprKind::Str(parts) => self.str_parts(parts),
            ExprKind::List(items) => {
                let elem = match items.first().map(|i| infer_ty(i, &self.types)) {
                    Some(Ty::Str) => "string",
                    Some(Ty::Float) => "float64",
                    Some(Ty::Bool) => "bool",
                    Some(Ty::List) => "interface{}",
                    _ => "int64",
                };
                let inner: Vec<String> = items.iter().map(|i| self.expr(i)).collect();
                format!("[]{elem}{{{}}}", inner.join(", "))
            }
            ExprKind::Index(a, b) => {
                let (a, b) = (self.expr(a), self.expr(b));
                format!("{a}[{b}]")
            }
            ExprKind::Call(name, args) | ExprKind::Bracket(name, args) => {
                let inner: Vec<String> = args.iter().map(|a| self.expr(a)).collect();
                match name.as_str() {
                    "__cx80_append__" => format!("append({})", inner.join(", ")),
                    "str" => format!("fmt.Sprint({})", inner.join(", ")),
                    "int" => format!("int64({})", inner.join(", ")),
                    "float" => format!("float64({})", inner.join(", ")),
                    "abs" => format!("int64(math.Abs(float64({})))", inner.join(", ")),
                    _ => format!("{name}({})", inner.join(", ")),
                }
            }
            ExprKind::Bin(a, op, b) => {
                if op == "**" {
                    let (a, b) = (self.expr(a), self.expr(b));
                    return format!("math.Pow(float64({a}), float64({b}))");
                }
                if op == "in" || op == "not in" {
                    let (a, b) = (self.expr(a), self.expr(b));
                    let core = format!("slices.Contains({b}, {a})");
                    return if op == "in" { core } else { format!("!{core}") };
                }
                if op == "+"
                    && (infer_ty(a, &self.types) == Ty::Str || infer_ty(b, &self.types) == Ty::Str)
                {
                    let (a, b) = (self.expr(a), self.expr(b));
                    return format!("fmt.Sprintf(\"%v%v\", {a}, {b})");
                }
                let (a, b) = (self.expr(a), self.expr(b));
                format!("({a} {op} {b})")
            }
            ExprKind::Unary(op, inner) => {
                let inner = self.expr(inner);
                if op == "not" {
                    format!("(!{inner})")
                } else {
                    format!("({op}{inner})")
                }
            }
            ExprKind::Len(inner) => {
                let inner = self.expr(inner);
                format!("len({inner})")
            }
            ExprKind::Input => "cx80Input()".to_string(),
            ExprKind::Pop(inner) => {
                let inner = self.expr(inner);
                format!("{inner}[len({inner})-1]")
            }
        }
    }

    fn str_parts(&mut self, parts: &[Part]) -> String {
        if parts.iter().all(|p| matches!(p, Part::Lit(_))) {
            let lit: String = parts
                .iter()
                .map(|p| match p {
                    Part::Lit(s) => s.clone(),
                    _ => unreachable!(),
                })
                .collect();
            return py_string(&lit);
        }
        let mut fmt = String::new();
        let mut args: Vec<String> = Vec::new();
        for part in parts {
            match part {
                Part::Lit(s) => fmt.push_str(&s.replace('%', "%%")),
                Part::Expr(e) => {
                    fmt.push_str("%v");
                    args.push(self.expr(e));
                }
            }
        }
        format!("fmt.Sprintf({}, {})", py_string(&fmt), args.join(", "))
    }

    fn stmts(&mut self, stmts: &[Stmt], indent: usize) {
        for stmt in stmts {
            self.stmt(stmt, indent);
        }
    }

    fn stmt(&mut self, stmt: &Stmt, indent: usize) {
        match &stmt.kind {
            StmtKind::Assign(name, e) => {
                let ty = infer_ty(e, &self.types);
                let value = self.expr(e);
                if self.declared.contains(name) {
                    self.line(indent, &format!("{name} = {value}"));
                } else {
                    self.declared.insert(name.clone());
                    self.line(indent, &format!("{name} := {value}"));
                }
                self.types.insert(name.clone(), ty);
            }
            StmtKind::AugAssign(name, op, e) => {
                let value = self.expr(e);
                self.line(indent, &format!("{name} {op}= {value}"));
            }
            StmtKind::Append(name, e) => {
                let value = self.expr(e);
                self.line(indent, &format!("{name} = append({name}, {value})"));
            }
            StmtKind::Print(parts) => {
                if parts.is_empty() {
                    self.line(indent, "fmt.Println()");
                } else if parts.len() == 1 {
                    match &parts[0] {
                        Part::Lit(s) => {
                            self.line(indent, &format!("fmt.Println({})", py_string(s)))
                        }
                        Part::Expr(e) => {
                            let value = self.expr(e);
                            self.line(indent, &format!("fmt.Println({value})"));
                        }
                    }
                } else {
                    let value = self.str_parts(parts);
                    self.line(indent, &format!("fmt.Println({value})"));
                }
            }
            StmtKind::CallStmt(e) => {
                if let ExprKind::Call(name, args) = &e.kind {
                    if name == "__cx80_append__" && args.len() == 2 {
                        if let ExprKind::Var(var) = &args[0].kind {
                            let value = self.expr(&args[1]);
                            self.line(indent, &format!("{var} = append({var}, {value})"));
                            return;
                        }
                    }
                }
                let value = self.expr(e);
                self.line(indent, &value);
            }
            StmtKind::Return(Some(e)) => {
                let value = self.expr(e);
                self.line(indent, &format!("return {value}"));
            }
            StmtKind::Return(None) => self.line(indent, "return"),
            StmtKind::Break => self.line(indent, "break"),
            StmtKind::Continue => self.line(indent, "continue"),
            StmtKind::If(branches, else_body) => {
                for (i, (cond, body)) in branches.iter().enumerate() {
                    let cond = self.expr(cond);
                    if i == 0 {
                        self.line(indent, &format!("if {cond} {{"));
                    } else {
                        self.line(indent, &format!("}} else if {cond} {{"));
                    }
                    self.stmts(body, indent + 1);
                }
                if let Some(body) = else_body {
                    self.line(indent, "} else {");
                    self.stmts(body, indent + 1);
                }
                self.line(indent, "}");
            }
            StmtKind::While(cond, body) => {
                let cond = self.expr(cond);
                self.line(indent, &format!("for {cond} {{"));
                self.stmts(body, indent + 1);
                self.line(indent, "}");
            }
            StmtKind::ForEach { var, iter, body } => {
                let iter = self.expr(iter);
                self.declared.insert(var.clone());
                self.line(indent, &format!("for _, {var} := range {iter} {{"));
                self.stmts(body, indent + 1);
                self.line(indent, "}");
            }
            StmtKind::ForRange {
                var,
                start,
                end,
                step,
                inclusive,
                body,
            } => {
                let (start, end) = (self.expr(start), self.expr(end));
                let descending = matches!(
                    step.as_ref().map(|s| &s.kind),
                    Some(ExprKind::Int(v)) if *v < 0
                ) || matches!(
                    step.as_ref().map(|s| &s.kind),
                    Some(ExprKind::Unary(op, _)) if op == "-"
                );
                let cmp = match (descending, inclusive) {
                    (false, false) => "<",
                    (false, true) => "<=",
                    (true, false) => ">",
                    (true, true) => ">=",
                };
                let step_code = match step {
                    None => format!("{var}++"),
                    Some(Expr {
                        kind: ExprKind::Int(1),
                        ..
                    }) => format!("{var}++"),
                    Some(Expr {
                        kind: ExprKind::Int(-1),
                        ..
                    }) => format!("{var}--"),
                    Some(s) => {
                        let s = self.expr(s);
                        format!("{var} += {s}")
                    }
                };
                self.declared.insert(var.clone());
                self.line(
                    indent,
                    &format!("for {var} := {start}; {var} {cmp} {end}; {step_code} {{"),
                );
                self.stmts(body, indent + 1);
                self.line(indent, "}");
            }
        }
    }
}

/// Emit Go: kompletny program `package main` z importami tylko
/// gdy potrzebne. Wykonanie CX80 dalej idzie przez Rust, nie Go.
pub fn to_go(program: &Program) -> String {
    let mut body = String::new();
    for f in &program.functions {
        if f.name == "main" {
            continue;
        }
        let mut gen = GoGen {
            out: String::new(),
            declared: f.params.iter().cloned().collect(),
            types: std::collections::BTreeMap::new(),
        };
        let params: Vec<String> = f.params.iter().map(|p| format!("{p} int64")).collect();
        let ret = if has_return_value(&f.body) {
            match return_ty(&f.body) {
                Ty::Str => " string",
                Ty::Bool => " bool",
                Ty::Float => " float64",
                Ty::List => " []int64",
                _ => " int64",
            }
        } else {
            ""
        };
        gen.line(
            0,
            &format!("func {}({}){ret} {{", f.name, params.join(", ")),
        );
        gen.stmts(&f.body, 1);
        gen.line(0, "}");
        body.push_str(&gen.out);
        body.push('\n');
    }
    let mut gen = GoGen {
        out: String::new(),
        declared: BTreeSet::new(),
        types: std::collections::BTreeMap::new(),
    };
    gen.line(0, "func main() {");
    gen.stmts(&program.body, 1);
    gen.line(0, "}");
    body.push_str(&gen.out);
    let mut imports: Vec<&str> = Vec::new();
    if body.contains("fmt.") {
        imports.push("fmt");
    }
    if body.contains("math.") {
        imports.push("math");
    }
    if body.contains("slices.") {
        imports.push("slices");
    }
    if body.contains("cx80Input()") {
        imports.extend(["bufio", "os", "strings"]);
    }
    let mut out = String::from(
        "// CX80 silnik: rdzeń go emituje program ze wspólnego IR x11\npackage main\n\n",
    );
    if imports.len() == 1 {
        out.push_str(&format!("import \"{}\"\n\n", imports[0]));
    } else if !imports.is_empty() {
        out.push_str("import (\n");
        for imp in &imports {
            out.push_str(&format!("\t\"{imp}\"\n"));
        }
        out.push_str(")\n\n");
    }
    out.push_str(&body);
    if body.contains("cx80Input()") {
        out.push_str(
            "\nfunc cx80Input() string {\n\tline, _ := bufio.NewReader(os.Stdin).ReadString('\\n')\n\treturn strings.TrimRight(line, \"\\r\\n\")\n}\n",
        );
    }
    out
}

// --- Java -------------------------------------------------------------

struct JavaGen {
    out: String,
    declared: BTreeSet<String>,
    types: std::collections::BTreeMap<String, Ty>,
}

impl JavaGen {
    fn line(&mut self, indent: usize, text: &str) {
        for _ in 0..indent {
            self.out.push_str("    ");
        }
        self.out.push_str(text);
        self.out.push('\n');
    }

    fn expr(&mut self, e: &Expr) -> String {
        match &e.kind {
            ExprKind::Int(v) => v.to_string(),
            ExprKind::Float(s) => {
                if s.contains('.') || s.contains('e') || s.contains('E') {
                    s.clone()
                } else {
                    format!("{s}.0")
                }
            }
            ExprKind::Bool(b) => b.to_string(),
            ExprKind::Null => "null".to_string(),
            ExprKind::Var(name) => name.clone(),
            ExprKind::Str(parts) => self.str_parts(parts),
            ExprKind::List(items) => {
                if items.is_empty() {
                    "new java.util.ArrayList<Long>()".to_string()
                } else {
                    let inner: Vec<String> = items.iter().map(|i| self.expr(i)).collect();
                    format!(
                        "new java.util.ArrayList<>(java.util.List.of({}))",
                        inner.join(", ")
                    )
                }
            }
            ExprKind::Index(a, b) => {
                let is_list =
                    matches!(&a.kind, ExprKind::Var(n) if self.types.get(n) == Some(&Ty::List));
                let (a, b) = (self.expr(a), self.expr(b));
                if is_list {
                    format!("{a}.get((int) ({b}))")
                } else {
                    format!("{a}[(int) ({b})]")
                }
            }
            ExprKind::Call(name, args) | ExprKind::Bracket(name, args) => {
                let inner: Vec<String> = args.iter().map(|a| self.expr(a)).collect();
                match name.as_str() {
                    "__cx80_append__" if inner.len() == 2 => {
                        format!("{}.add({})", inner[0], inner[1])
                    }
                    "str" => format!("String.valueOf({})", inner.join(", ")),
                    "int" => format!("Long.parseLong(String.valueOf({}))", inner.join(", ")),
                    "float" => {
                        format!("Double.parseDouble(String.valueOf({}))", inner.join(", "))
                    }
                    "abs" => format!("Math.abs({})", inner.join(", ")),
                    "min" => format!("Math.min({})", inner.join(", ")),
                    "max" => format!("Math.max({})", inner.join(", ")),
                    "round" => format!("Math.round({})", inner.join(", ")),
                    _ => format!("{name}({})", inner.join(", ")),
                }
            }
            ExprKind::Bin(a, op, b) => {
                if op == "**" {
                    let (a, b) = (self.expr(a), self.expr(b));
                    return format!("Math.pow({a}, {b})");
                }
                if op == "in" || op == "not in" {
                    let (a, b) = (self.expr(a), self.expr(b));
                    let core = format!("({b}).contains({a})");
                    return if op == "in" { core } else { format!("!{core}") };
                }
                let (a, b) = (self.expr(a), self.expr(b));
                format!("({a} {op} {b})")
            }
            ExprKind::Unary(op, inner) => {
                let inner = self.expr(inner);
                if op == "not" {
                    format!("(!{inner})")
                } else {
                    format!("({op}{inner})")
                }
            }
            ExprKind::Len(inner) => {
                let ty = infer_ty(inner, &self.types);
                let inner = self.expr(inner);
                match ty {
                    Ty::Str => format!("({inner}).length()"),
                    Ty::List => format!("({inner}).size()"),
                    _ => format!("({inner}).length"),
                }
            }
            ExprKind::Input => "cx80Input()".to_string(),
            ExprKind::Pop(inner) => {
                let inner = self.expr(inner);
                format!("{inner}.remove({inner}.size() - 1)")
            }
        }
    }

    fn str_parts(&mut self, parts: &[Part]) -> String {
        if parts.is_empty() {
            return "\"\"".to_string();
        }
        let pieces: Vec<String> = parts
            .iter()
            .map(|part| match part {
                Part::Lit(s) => py_string(s),
                Part::Expr(e) => format!("({})", self.expr(e)),
            })
            .collect();
        format!("({})", pieces.join(" + "))
    }

    fn stmts(&mut self, stmts: &[Stmt], indent: usize) {
        for stmt in stmts {
            self.stmt(stmt, indent);
        }
    }

    fn stmt(&mut self, stmt: &Stmt, indent: usize) {
        match &stmt.kind {
            StmtKind::Assign(name, e) => {
                let ty = infer_ty(e, &self.types);
                let value = self.expr(e);
                if self.declared.contains(name) {
                    self.line(indent, &format!("{name} = {value};"));
                } else {
                    self.declared.insert(name.clone());
                    let decl = match ty {
                        Ty::Str => "String",
                        Ty::Bool => "boolean",
                        Ty::Float => "double",
                        Ty::Int => "long",
                        Ty::Null => "Object",
                        Ty::List | Ty::Unknown => "var",
                    };
                    self.line(indent, &format!("{decl} {name} = {value};"));
                }
                self.types.insert(name.clone(), ty);
            }
            StmtKind::AugAssign(name, op, e) => {
                let value = self.expr(e);
                self.line(indent, &format!("{name} {op}= {value};"));
            }
            StmtKind::Append(name, e) => {
                let value = self.expr(e);
                self.line(indent, &format!("{name}.add({value});"));
            }
            StmtKind::Print(parts) => {
                if parts.is_empty() {
                    self.line(indent, "System.out.println();");
                } else if parts.len() == 1 {
                    match &parts[0] {
                        Part::Lit(s) => {
                            self.line(indent, &format!("System.out.println({});", py_string(s)))
                        }
                        Part::Expr(e) => {
                            let value = self.expr(e);
                            self.line(indent, &format!("System.out.println({value});"));
                        }
                    }
                } else {
                    let value = self.str_parts(parts);
                    self.line(indent, &format!("System.out.println({value});"));
                }
            }
            StmtKind::CallStmt(e) => {
                let value = self.expr(e);
                self.line(indent, &format!("{value};"));
            }
            StmtKind::Return(Some(e)) => {
                let value = self.expr(e);
                self.line(indent, &format!("return {value};"));
            }
            StmtKind::Return(None) => self.line(indent, "return;"),
            StmtKind::Break => self.line(indent, "break;"),
            StmtKind::Continue => self.line(indent, "continue;"),
            StmtKind::If(branches, else_body) => {
                for (i, (cond, body)) in branches.iter().enumerate() {
                    let cond = self.expr(cond);
                    if i == 0 {
                        self.line(indent, &format!("if ({cond}) {{"));
                    } else {
                        self.line(indent, &format!("}} else if ({cond}) {{"));
                    }
                    self.stmts(body, indent + 1);
                }
                if let Some(body) = else_body {
                    self.line(indent, "} else {");
                    self.stmts(body, indent + 1);
                }
                self.line(indent, "}");
            }
            StmtKind::While(cond, body) => {
                let cond = self.expr(cond);
                self.line(indent, &format!("while ({cond}) {{"));
                self.stmts(body, indent + 1);
                self.line(indent, "}");
            }
            StmtKind::ForEach { var, iter, body } => {
                let iter = self.expr(iter);
                self.declared.insert(var.clone());
                self.line(indent, &format!("for (var {var} : {iter}) {{"));
                self.stmts(body, indent + 1);
                self.line(indent, "}");
            }
            StmtKind::ForRange {
                var,
                start,
                end,
                step,
                inclusive,
                body,
            } => {
                let (start, end) = (self.expr(start), self.expr(end));
                let descending = matches!(
                    step.as_ref().map(|s| &s.kind),
                    Some(ExprKind::Int(v)) if *v < 0
                ) || matches!(
                    step.as_ref().map(|s| &s.kind),
                    Some(ExprKind::Unary(op, _)) if op == "-"
                );
                let cmp = match (descending, inclusive) {
                    (false, false) => "<",
                    (false, true) => "<=",
                    (true, false) => ">",
                    (true, true) => ">=",
                };
                let step_code = match step {
                    None => format!("{var}++"),
                    Some(Expr {
                        kind: ExprKind::Int(1),
                        ..
                    }) => format!("{var}++"),
                    Some(Expr {
                        kind: ExprKind::Int(-1),
                        ..
                    }) => format!("{var}--"),
                    Some(s) => {
                        let s = self.expr(s);
                        format!("{var} += {s}")
                    }
                };
                self.declared.insert(var.clone());
                self.line(
                    indent,
                    &format!("for (long {var} = {start}; {var} {cmp} {end}; {step_code}) {{"),
                );
                self.stmts(body, indent + 1);
                self.line(indent, "}");
            }
        }
    }
}

/// Emit Java: kompletna `public class Main` z metodami statycznymi
/// i main. Wykonanie CX80 dalej idzie przez Rust, nie JVM.
pub fn to_java(program: &Program) -> String {
    let mut out = String::from(
        "// CX80 silnik: rdzeń java emituje program ze wspólnego IR x11\npublic class Main {\n",
    );
    for f in &program.functions {
        if f.name == "main" {
            continue;
        }
        let mut gen = JavaGen {
            out: String::new(),
            declared: f.params.iter().cloned().collect(),
            types: std::collections::BTreeMap::new(),
        };
        let params: Vec<String> = f.params.iter().map(|p| format!("long {p}")).collect();
        let ret = if has_return_value(&f.body) {
            match return_ty(&f.body) {
                Ty::Str => "String",
                Ty::Bool => "boolean",
                Ty::Float => "double",
                Ty::List => "java.util.ArrayList<Long>",
                _ => "long",
            }
        } else {
            "void"
        };
        gen.line(
            1,
            &format!("public static {ret} {}({}) {{", f.name, params.join(", ")),
        );
        gen.stmts(&f.body, 2);
        gen.line(1, "}");
        out.push_str(&gen.out);
    }
    let mut gen = JavaGen {
        out: String::new(),
        declared: BTreeSet::new(),
        types: std::collections::BTreeMap::new(),
    };
    gen.line(1, "public static void main(String[] args) {");
    gen.stmts(&program.body, 2);
    gen.line(1, "}");
    out.push_str(&gen.out);
    if out.contains("cx80Input()") {
        out.push_str(
            "    private static String cx80Input() {\n        return new java.util.Scanner(System.in).nextLine();\n    }\n",
        );
    }
    out.push_str("}\n");
    out
}

// --- PHP --------------------------------------------------------------

struct PhpGen {
    out: String,
    types: std::collections::BTreeMap<String, Ty>,
}

impl PhpGen {
    fn line(&mut self, indent: usize, text: &str) {
        for _ in 0..indent {
            self.out.push_str("    ");
        }
        self.out.push_str(text);
        self.out.push('\n');
    }

    fn expr(&mut self, e: &Expr) -> String {
        match &e.kind {
            ExprKind::Int(v) => v.to_string(),
            ExprKind::Float(s) => {
                if s.contains('.') || s.contains('e') || s.contains('E') {
                    s.clone()
                } else {
                    format!("{s}.0")
                }
            }
            ExprKind::Bool(b) => b.to_string(),
            ExprKind::Null => "null".to_string(),
            ExprKind::Var(name) => format!("${name}"),
            ExprKind::Str(parts) => self.str_parts(parts),
            ExprKind::List(items) => {
                let inner: Vec<String> = items.iter().map(|i| self.expr(i)).collect();
                format!("[{}]", inner.join(", "))
            }
            ExprKind::Index(a, b) => {
                let (a, b) = (self.expr(a), self.expr(b));
                format!("{a}[{b}]")
            }
            ExprKind::Call(name, args) | ExprKind::Bracket(name, args) => {
                let inner: Vec<String> = args.iter().map(|a| self.expr(a)).collect();
                match name.as_str() {
                    "__cx80_append__" if inner.len() == 2 => {
                        format!("array_merge({}, [{}])", inner[0], inner[1])
                    }
                    "str" => format!("strval({})", inner.join(", ")),
                    "int" => format!("intval({})", inner.join(", ")),
                    "float" => format!("floatval({})", inner.join(", ")),
                    _ => format!("{name}({})", inner.join(", ")),
                }
            }
            ExprKind::Bin(a, op, b) => {
                if op == "in" || op == "not in" {
                    let (a, b) = (self.expr(a), self.expr(b));
                    let core = format!("in_array({a}, {b})");
                    return if op == "in" { core } else { format!("!{core}") };
                }
                if op == "/"
                    && infer_ty(a, &self.types) != Ty::Float
                    && infer_ty(b, &self.types) != Ty::Float
                {
                    let (a, b) = (self.expr(a), self.expr(b));
                    return format!("intdiv({a}, {b})");
                }
                let php_op = if op == "+"
                    && (infer_ty(a, &self.types) == Ty::Str || infer_ty(b, &self.types) == Ty::Str)
                {
                    "."
                } else {
                    op.as_str()
                };
                let (a, b) = (self.expr(a), self.expr(b));
                format!("({a} {php_op} {b})")
            }
            ExprKind::Unary(op, inner) => {
                let inner = self.expr(inner);
                if op == "not" {
                    format!("(!{inner})")
                } else {
                    format!("({op}{inner})")
                }
            }
            ExprKind::Len(inner) => {
                let ty = infer_ty(inner, &self.types);
                let inner = self.expr(inner);
                if ty == Ty::Str {
                    format!("strlen({inner})")
                } else {
                    format!("count({inner})")
                }
            }
            ExprKind::Input => "trim(fgets(STDIN))".to_string(),
            ExprKind::Pop(inner) => {
                let inner = self.expr(inner);
                format!("array_pop({inner})")
            }
        }
    }

    fn str_parts(&mut self, parts: &[Part]) -> String {
        if parts.is_empty() {
            return "\"\"".to_string();
        }
        let pieces: Vec<String> = parts
            .iter()
            .map(|part| match part {
                Part::Lit(s) => py_string(s),
                Part::Expr(e) => format!("({})", self.expr(e)),
            })
            .collect();
        format!("({})", pieces.join(" . "))
    }

    fn stmts(&mut self, stmts: &[Stmt], indent: usize) {
        for stmt in stmts {
            self.stmt(stmt, indent);
        }
    }

    fn stmt(&mut self, stmt: &Stmt, indent: usize) {
        match &stmt.kind {
            StmtKind::Assign(name, e) => {
                let ty = infer_ty(e, &self.types);
                let value = self.expr(e);
                self.line(indent, &format!("${name} = {value};"));
                self.types.insert(name.clone(), ty);
            }
            StmtKind::AugAssign(name, op, e) => {
                let php_op = if op == "+"
                    && (self.types.get(name) == Some(&Ty::Str)
                        || infer_ty(e, &self.types) == Ty::Str)
                {
                    ".="
                } else {
                    match op.as_str() {
                        "+" => "+=",
                        "-" => "-=",
                        "*" => "*=",
                        "/" => "/=",
                        "%" => "%=",
                        other => other,
                    }
                };
                let value = self.expr(e);
                self.line(indent, &format!("${name} {php_op} {value};"));
            }
            StmtKind::Append(name, e) => {
                let value = self.expr(e);
                self.line(indent, &format!("${name}[] = {value};"));
            }
            StmtKind::Print(parts) => {
                if parts.is_empty() {
                    self.line(indent, "echo \"\\n\";");
                } else if parts.len() == 1 {
                    match &parts[0] {
                        Part::Lit(s) => {
                            self.line(indent, &format!("echo {} . \"\\n\";", py_string(s)))
                        }
                        Part::Expr(e) => {
                            let value = if infer_ty(e, &self.types) == Ty::Bool {
                                let v = self.expr(e);
                                format!("({v} ? \"true\" : \"false\")")
                            } else {
                                self.expr(e)
                            };
                            self.line(indent, &format!("echo {value} . \"\\n\";"));
                        }
                    }
                } else {
                    let value = self.str_parts(parts);
                    self.line(indent, &format!("echo {value} . \"\\n\";"));
                }
            }
            StmtKind::CallStmt(e) => {
                if let ExprKind::Call(name, args) = &e.kind {
                    if name == "__cx80_append__" && args.len() == 2 {
                        if let ExprKind::Var(var) = &args[0].kind {
                            let value = self.expr(&args[1]);
                            self.line(indent, &format!("${var}[] = {value};"));
                            return;
                        }
                    }
                }
                let value = self.expr(e);
                self.line(indent, &format!("{value};"));
            }
            StmtKind::Return(Some(e)) => {
                let value = self.expr(e);
                self.line(indent, &format!("return {value};"));
            }
            StmtKind::Return(None) => self.line(indent, "return;"),
            StmtKind::Break => self.line(indent, "break;"),
            StmtKind::Continue => self.line(indent, "continue;"),
            StmtKind::If(branches, else_body) => {
                for (i, (cond, body)) in branches.iter().enumerate() {
                    let cond = self.expr(cond);
                    if i == 0 {
                        self.line(indent, &format!("if ({cond}) {{"));
                    } else {
                        self.line(indent, &format!("}} elseif ({cond}) {{"));
                    }
                    self.stmts(body, indent + 1);
                }
                if let Some(body) = else_body {
                    self.line(indent, "} else {");
                    self.stmts(body, indent + 1);
                }
                self.line(indent, "}");
            }
            StmtKind::While(cond, body) => {
                let cond = self.expr(cond);
                self.line(indent, &format!("while ({cond}) {{"));
                self.stmts(body, indent + 1);
                self.line(indent, "}");
            }
            StmtKind::ForEach { var, iter, body } => {
                let iter = self.expr(iter);
                self.line(indent, &format!("foreach ({iter} as ${var}) {{"));
                self.stmts(body, indent + 1);
                self.line(indent, "}");
            }
            StmtKind::ForRange {
                var,
                start,
                end,
                step,
                inclusive,
                body,
            } => {
                let (start, end) = (self.expr(start), self.expr(end));
                let descending = matches!(
                    step.as_ref().map(|s| &s.kind),
                    Some(ExprKind::Int(v)) if *v < 0
                ) || matches!(
                    step.as_ref().map(|s| &s.kind),
                    Some(ExprKind::Unary(op, _)) if op == "-"
                );
                let cmp = match (descending, inclusive) {
                    (false, false) => "<",
                    (false, true) => "<=",
                    (true, false) => ">",
                    (true, true) => ">=",
                };
                let step_code = match step {
                    None => format!("${var}++"),
                    Some(Expr {
                        kind: ExprKind::Int(1),
                        ..
                    }) => format!("${var}++"),
                    Some(Expr {
                        kind: ExprKind::Int(-1),
                        ..
                    }) => format!("${var}--"),
                    Some(s) => {
                        let s = self.expr(s);
                        format!("${var} += {s}")
                    }
                };
                self.line(
                    indent,
                    &format!("for (${var} = {start}; ${var} {cmp} {end}; {step_code}) {{"),
                );
                self.stmts(body, indent + 1);
                self.line(indent, "}");
            }
        }
    }
}

/// Emit PHP: kompletny plik `<?php`. Wykonanie CX80 dalej idzie
/// przez Rust, nie interpreter PHP.
pub fn to_php(program: &Program) -> String {
    let mut out =
        String::from("<?php\n// CX80 silnik: rdzeń php emituje program ze wspólnego IR x11\n");
    for f in &program.functions {
        if f.name == "main" {
            continue;
        }
        let mut gen = PhpGen {
            out: String::new(),
            types: std::collections::BTreeMap::new(),
        };
        let params: Vec<String> = f.params.iter().map(|p| format!("${p}")).collect();
        gen.line(0, &format!("function {}({}) {{", f.name, params.join(", ")));
        gen.stmts(&f.body, 1);
        gen.line(0, "}");
        out.push_str(&gen.out);
    }
    let mut gen = PhpGen {
        out: String::new(),
        types: std::collections::BTreeMap::new(),
    };
    gen.stmts(&program.body, 0);
    out.push_str(&gen.out);
    out
}

/// Podsumowanie mapy składni: ile linii jaką składnią.
pub fn syntax_summary(map: &[SyntaxEntry]) -> Vec<(String, usize)> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for entry in map {
        if entry.kind == "komentarz" {
            continue;
        }
        if let Some(pair) = counts.iter_mut().find(|(o, _)| o == &entry.origin) {
            pair.1 += 1;
        } else {
            counts.push((entry.origin.clone(), 1));
        }
    }
    counts.sort_by_key(|a| std::cmp::Reverse(a.1));
    counts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canonical(src: &str) -> String {
        let mut program = parse_program(src, "test.cx80", None).unwrap();
        resolve_and_validate(&mut program).unwrap();
        to_canonical_python(&program)
    }

    #[test]
    fn shared_variable_across_syntaxes() {
        let py = canonical("x = 20\nlet y = x + 22;\nprint[y]\nputs y\nconsole.log(y)\n");
        assert!(py.contains("x = 20"), "{py}");
        assert!(py.contains("y = (x + 22)"), "{py}");
        assert_eq!(py.matches("print(y)").count(), 3, "{py}");
    }

    #[test]
    fn function_defined_one_syntax_called_another() {
        let py = canonical(
            "def dodaj(a, b):\n    return a + b\nprintln(\"{}\", dodaj[1, 2])\nprint(dodaj(3, 4))\n",
        );
        assert!(py.contains("def dodaj(a, b):"), "{py}");
        assert!(py.contains("dodaj(1, 2)"), "{py}");
        assert!(py.contains("dodaj(3, 4)"), "{py}");
    }

    #[test]
    fn bracket_index_vs_call() {
        let py = canonical("xs = [10, 20, 30]\nprint(xs[1])\nprint(len(xs))\nprint(xs.len())\n");
        assert!(py.contains("xs[1]"), "{py}");
        assert_eq!(py.matches("len(xs)").count(), 2, "{py}");
    }

    #[test]
    fn comments_and_values_exchange() {
        let py = canonical(
            "# python\n// rust\n/* c */\na = True\nb = None\nif a and not False:\n    print(\"ok\")\nif b == null:\n    print(\"null\")\n",
        );
        assert!(py.contains("a = True"), "{py}");
        assert!(py.contains("b = \"null\""), "{py}");
        assert!(py.contains("and"), "{py}");
    }

    #[test]
    fn interpolations_all_flavours() {
        let py = canonical(
            "y = 42\nprint(f\"py {y}\")\nputs \"ruby #{y}\"\nconsole.log(`node ${y}`)\nprintln(\"kotlin $y\")\nprintf(\"c %d\\n\", y)\nprintln!(\"rust {}\", y)\n",
        );
        for label in ["py ", "ruby ", "node ", "kotlin ", "c ", "rust "] {
            assert!(py.contains(label), "{label} w {py}");
        }
    }

    #[test]
    fn blocks_brace_indent_end() {
        let py = canonical(
            "x = 1\nif x > 0 {\n    print(\"brace\")\n}\nif x > 0:\n    print(\"indent\")\nif x > 0\n    print(\"end\")\nend\nwhile x < 3:\n    x += 1\nprint(x)\n",
        );
        assert_eq!(py.matches("if (x > 0):").count(), 3, "{py}");
        assert!(py.contains("while (x < 3):"), "{py}");
    }

    #[test]
    fn for_variants() {
        let py = canonical(
            "for i in range(3):\n    print(i)\nfor j in 0..3 {\n    print(j)\n}\nfor (let k = 0; k < 3; k++) {\n    print(k)\n}\nfor v in [7, 8] {\n    print(v)\n}\n",
        );
        assert!(py.contains("range(0, 3)"), "{py}");
        assert!(py.contains("for v in [7, 8]:"), "{py}");
    }

    #[test]
    fn duplicate_function_is_error() {
        let err = parse_program(
            "def f():\n    return 1\nfn f() {\n    return 2;\n}\n",
            "test.cx80",
            None,
        );
        // duplikat wykrywa merge w parse_program sekcji? jedna sekcja:
        // funkcje zbiera parser, duplikat łapie merge_programs przy module;
        // tu sprawdzamy przez merge dwóch programów
        let p1 = parse_program("def f():\n    return 1\n", "a.cx80", None).unwrap();
        let p2 = parse_program("fn f() {\n    return 2;\n}\n", "b.cx80", None).unwrap();
        let merged = merge_programs(vec![(Some("a".into()), p1), (Some("b".into()), p2)]);
        assert!(merged
            .unwrap_err()
            .contains("duplikat definicji funkcji 'f'"));
        let _ = err;
    }

    #[test]
    fn unknown_constructs_clear_errors() {
        assert!(parse_program("class Foo {\n}\n", "t.cx80", None)
            .unwrap_err()
            .contains("poza podzbiorem"));
        let mut p = parse_program("print(nie_ma)\n", "t.cx80", None).unwrap();
        assert!(resolve_and_validate(&mut p)
            .unwrap_err()
            .contains("przed przypisaniem"));
    }

    #[test]
    fn syntax_map_origins() {
        let program = parse_program(
            "x = 1\nprint[x]\nconsole.log(x)\nputs x\nprintf(\"%d\\n\", x)\n",
            "t.cx80",
            None,
        )
        .unwrap();
        let origins: Vec<&str> = program.map.iter().map(|e| e.origin.as_str()).collect();
        assert!(origins.contains(&"mould"), "{origins:?}");
        assert!(origins.contains(&"node"), "{origins:?}");
        assert!(origins.contains(&"ruby"), "{origins:?}");
        assert!(origins.contains(&"c"), "{origins:?}");
    }

    #[test]
    fn go_java_php_mix_with_rest() {
        let py = canonical(
            "x := 40\nprintln!(\"{}\", x + 2)\nprint[x + 2]\nfmt.Println(x + 2)\nint j = x + 2;\nSystem.out.println(j);\n$p = $x + 2;\necho $p . \"\\n\";\necho \"php: {$p}\";\n",
        );
        assert!(py.contains("x = 40"), "{py}");
        assert!(py.contains("j = (x + 2)"), "{py}");
        assert!(py.contains("p = (x + 2)"), "{py}");
        assert!(py.contains("php: "), "{py}");
        assert!(py.contains("f\"php: {p}\""), "{py}");
    }

    #[test]
    fn go_java_php_functions_called_other_syntax() {
        let py = canonical(
            "func dodajGo(a int, b int) int { return a + b }\npublic static int dodajJava(int a, int b) { return a + b; }\nfunction dodajPhp($a, $b) { return $a + $b; }\nprint[dodajGo(20, 22)]\nprintln!(\"{}\", dodajJava(20, 22))\nfmt.Println(dodajPhp(20, 22))\necho dodajGo[1, 2];\n",
        );
        for name in ["dodajGo", "dodajJava", "dodajPhp"] {
            assert!(py.contains(&format!("def {name}(a, b):")), "{py}");
        }
        assert!(py.contains("dodajGo(1, 2)"), "{py}");
    }

    #[test]
    fn go_java_php_loops_and_lists() {
        let py = canonical(
            "xs := []int{1, 2, 3}\nfmt.Println(len(xs))\nfor i := 0; i < 3; i++ { fmt.Println(xs[i]) }\nint[] t = {4, 5};\nSystem.out.println(t.length);\nfor (int k = 0; k < 2; k++) { System.out.println(t[k]); }\n$u = [7, 8];\necho count($u);\nforeach ($u as $v) { echo $v; }\nfor ($m = 0; $m < 2; $m++) { echo $u[$m]; }\nn := 0\nfor n < 2 { n += 1 }\nfmt.Println(n)\n",
        );
        assert!(py.contains("xs = [1, 2, 3]"), "{py}");
        assert!(py.contains("len(xs)"), "{py}");
        assert!(py.contains("t = [4, 5]"), "{py}");
        assert!(py.contains("u = [7, 8]"), "{py}");
        assert!(py.contains("for v in u:"), "{py}");
        assert!(py.contains("while (n < 2):"), "{py}");
    }

    #[test]
    fn go_java_php_sections_one_namespace() {
        let py = canonical(
            "@go\nx := 20\n@java\nint y = x + 22;\nSystem.out.println(y);\n@php\necho $y . \"\\n\";\n",
        );
        assert!(py.contains("y = (x + 22)"), "{py}");
    }

    #[test]
    fn go_java_php_outside_subset_clear_errors() {
        assert!(parse_program("go func() { }\n", "t.cx80", None)
            .unwrap_err()
            .contains("poza podzbiorem"));
        assert!(parse_program("class Foo { }\n", "t.cx80", None)
            .unwrap_err()
            .contains("poza podzbiorem"));
        assert!(parse_program("namespace Foo;\n", "t.cx80", None)
            .unwrap_err()
            .contains("poza podzbiorem"));
        assert!(
            parse_program("func f() (int, error) { return 1 }\n", "t.cx80", None)
                .unwrap_err()
                .contains("poza podzbiorem")
        );
    }

    #[test]
    fn emit_go_java_php_complete_and_reparse() {
        let mut program = parse_program(
            "def dodaj(a, b):\n    return a + b\nx = 20\ny = dodaj(x, 22)\nprint(y)\nfor i in 0..3 { print[i] }\n",
            "t.cx80",
            None,
        )
        .unwrap();
        resolve_and_validate(&mut program).unwrap();
        let go = to_go(&program);
        assert!(go.contains("package main"), "{go}");
        assert!(go.contains("import \"fmt\""), "{go}");
        assert!(go.contains("func dodaj(a int64, b int64) int64"), "{go}");
        let java = to_java(&program);
        assert!(java.contains("public class Main"), "{java}");
        assert!(
            java.contains("public static long dodaj(long a, long b)"),
            "{java}"
        );
        assert!(
            java.contains("public static void main(String[] args)"),
            "{java}"
        );
        let php = to_php(&program);
        assert!(php.starts_with("<?php"), "{php}");
        assert!(php.contains("function dodaj($a, $b)"), "{php}");
        for (label, text) in [("go", go), ("java", java), ("php", php)] {
            let mut reparsed = parse_program(&text, label, Some(label))
                .unwrap_or_else(|e| panic!("emit {label} reparse: {e}\n{text}"));
            resolve_and_validate(&mut reparsed).unwrap();
        }
    }

    #[test]
    fn section_headers_still_one_namespace() {
        let py = canonical("@python\nx = 20\n@rust\nlet y = x + 22;\nprintln!(\"{}\", y);\n");
        assert!(py.contains("y = (x + 22)"), "{py}");
    }
}

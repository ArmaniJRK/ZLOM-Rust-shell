//! Parser wyrażeń (Pratt) i wspólne narzędzia parserów instrukcji.

use crate::ir::{Expr, Part, Type};
use crate::lexer::{tokenize, RawPart, Tok, Token};
use crate::{Error, Language, MAX_DEPTH};

pub struct Parser {
    pub tokens: Vec<Token>,
    pub pos: usize,
    pub lang: Language,
    /// Bieżąca głębokość rekurencji (wyrażenia + instrukcje).
    /// Limit MAX_DEPTH chroni stos przed stack overflow na
    /// złośliwie zagnieżdżonym wejściu (audyt 2026-12-30).
    pub depth: usize,
}

impl Parser {
    pub fn new(source: &str, lang: Language) -> Result<Self, Error> {
        Ok(Parser { tokens: tokenize(source, lang)?, pos: 0, lang, depth: 0 })
    }

    pub fn cur(&self) -> &Token {
        &self.tokens[self.pos.min(self.tokens.len() - 1)]
    }
    pub fn peek(&self, n: usize) -> &Token {
        &self.tokens[(self.pos + n).min(self.tokens.len() - 1)]
    }
    pub fn bump(&mut self) -> Token {
        let t = self.cur().clone();
        if self.pos < self.tokens.len() - 1 {
            self.pos += 1;
        }
        t
    }
    pub fn at_eof(&self) -> bool {
        matches!(self.cur().tok, Tok::Eof)
    }
    pub fn is_sym(&self, s: &str) -> bool {
        matches!(&self.cur().tok, Tok::Sym(x) if x == s)
    }
    pub fn peek_is_sym(&self, n: usize, s: &str) -> bool {
        matches!(&self.peek(n).tok, Tok::Sym(x) if x == s)
    }
    pub fn eat_sym(&mut self, s: &str) -> bool {
        if self.is_sym(s) {
            self.bump();
            true
        } else {
            false
        }
    }
    pub fn expect_sym(&mut self, s: &str) -> Result<(), Error> {
        if self.eat_sym(s) {
            Ok(())
        } else {
            Err(self.err(&format!("expected '{s}'")))
        }
    }
    pub fn is_ident(&self, s: &str) -> bool {
        matches!(&self.cur().tok, Tok::Ident(x) if x == s)
    }
    pub fn peek_is_ident(&self, n: usize, s: &str) -> bool {
        matches!(&self.peek(n).tok, Tok::Ident(x) if x == s)
    }
    pub fn eat_ident(&mut self, s: &str) -> bool {
        if self.is_ident(s) {
            self.bump();
            true
        } else {
            false
        }
    }
    pub fn ident(&mut self) -> Result<String, Error> {
        match self.bump().tok {
            Tok::Ident(name) => Ok(name),
            _ => Err(self.err("expected a name")),
        }
    }
    pub fn err(&self, msg: &str) -> Error {
        Error::at_col(self.cur().line, self.cur().col + 1, msg)
    }
    pub fn err_construct(&self, construct: &str, msg: &str) -> Error {
        Error::construct(self.cur().line, self.cur().col + 1, construct, msg)
    }
    /// Wejście w poziom zagnieżdżenia; błąd zamiast stack overflow.
    pub fn enter(&mut self) -> Result<(), Error> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            self.depth -= 1;
            return Err(self.err(&format!(
                "nesting too deep (limit {MAX_DEPTH})"
            )));
        }
        Ok(())
    }
    pub fn leave(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    pub fn skip_newlines(&mut self) {
        while matches!(self.cur().tok, Tok::Newline) {
            self.bump();
        }
    }
    /// Pomija separatory instrukcji: nowe linie i średniki.
    pub fn skip_seps(&mut self) {
        while matches!(self.cur().tok, Tok::Newline) || self.is_sym(";") {
            self.bump();
        }
    }

    fn bin_prec(&self, op: &str) -> Option<u8> {
        Some(match op {
            "||" | "or" => 1,
            "&&" | "and" => 2,
            "==" | "!=" => 3,
            "<" | ">" | "<=" | ">=" => 4,
            "+" | "-" => 5,
            "*" | "/" | "%" | "//" => 6,
            "**" => 7,
            _ => return None,
        })
    }

    fn cur_bin_op(&self) -> Option<String> {
        match &self.cur().tok {
            Tok::Sym(s) if self.bin_prec(s).is_some() => Some(s.clone()),
            Tok::Ident(s) if (s == "and" || s == "or") && self.lang == Language::Python => {
                Some(s.clone())
            }
            _ => None,
        }
    }

    pub fn expr(&mut self) -> Result<Expr, Error> {
        self.enter()?;
        let result = self.expr_prec(0);
        self.leave();
        result
    }

    fn expr_prec(&mut self, min_prec: u8) -> Result<Expr, Error> {
        let mut lhs = self.unary()?;
        // Łańcuch a+b+c+... buduje lewostronnie głębokie drzewo bez
        // rekurencji parsera, ale emitter/Drop chodzą po nim
        // rekurencyjnie — ograniczamy długość łańcucha na poziomie.
        let mut chain = 0usize;
        loop {
            chain += 1;
            if chain > 128 {
                return Err(self.err(&format!(
                    "expression chain too long (limit {} operators)",
                    128
                )));
            }
            let op = match self.cur_bin_op() {
                Some(op) => op,
                None => break,
            };
            let prec = self.bin_prec(&op).unwrap();
            if prec < min_prec {
                break;
            }
            self.bump();
            let rhs = self.expr_prec(prec + 1)?;
            let op = match op.as_str() {
                "and" => "&&".to_string(),
                "or" => "||".to_string(),
                other => other.to_string(),
            };
            lhs = Expr::Bin(Box::new(lhs), op, Box::new(rhs));
        }
        Ok(lhs)
    }

    fn unary(&mut self) -> Result<Expr, Error> {
        // Guard tylko przy rekurencji przez operator unarny, nie przy
        // każdym wywołaniu — inaczej nawias/wywołanie zjadałyby 2
        // poziomy limitu (expr + unary) zamiast jednego.
        if self.eat_sym("-") {
            // -liczba składamy w literal, żeby emitery nie robiły -(-5)
            self.enter()?;
            let result = self.unary();
            self.leave();
            let e = result?;
            return Ok(match e {
                Expr::Int(n) => Expr::Int(format!("-{n}")),
                Expr::Float(n) => Expr::Float(format!("-{n}")),
                other => Expr::Unary("-".into(), Box::new(other)),
            });
        }
        if self.eat_sym("!") || (self.lang == Language::Python && self.eat_ident("not")) {
            self.enter()?;
            let result = self.unary();
            self.leave();
            let e = result?;
            return Ok(Expr::Unary("!".into(), Box::new(e)));
        }
        if self.eat_sym("+") {
            self.enter()?;
            let result = self.unary();
            self.leave();
            return result;
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Result<Expr, Error> {
        let mut e = self.primary()?;
        // a[0][0]... / a.upper().upper()... — głębokie drzewo bez
        // rekurencji parsera; ograniczamy jak łańcuch operatorów.
        let mut chain = 0usize;
        loop {
            chain += 1;
            if chain > 128 {
                return Err(self.err(&format!(
                    "postfix chain too long (limit {})",
                    128
                )));
            }
            if self.is_sym("[") {
                self.bump();
                let idx = self.expr()?;
                self.expect_sym("]")?;
                e = Expr::Index(Box::new(e), Box::new(idx));
                continue;
            }
            if self.is_sym(".") && matches!(self.peek(1).tok, Tok::Ident(_)) {
                let line = self.cur().line;
                let col = self.cur().col + 1;
                let method = match &self.peek(1).tok {
                    Tok::Ident(m) => m.clone(),
                    _ => unreachable!(),
                };
                // właściwości długości: xs.length / xs.size / s.length
                if ["length", "size", "count"].contains(&method.as_str())
                    && !self.peek_is_sym(2, "(")
                {
                    self.bump(); self.bump();
                    e = Expr::Method(Box::new(e), "len".into(), Vec::new());
                    continue;
                }
                if !self.peek_is_sym(2, "(") {
                    return Err(Error::construct(line, col, &format!("property '.{method}'"),
                        &format!("unsupported construct: property '.{method}'")));
                }
                self.bump(); self.bump();
                let args = self.arg_list()?;
                let canon = match method.as_str() {
                    "to_string" | "toString" | "to_s" | "clone" => { continue; }
                    "upper" | "toUpperCase" | "upcase" => "upper",
                    "lower" | "toLowerCase" | "downcase" => "lower",
                    "strip" | "trim" => "trim",
                    "split" => "split",
                    "join" => "join",
                    "replace" => "replace",
                    "contains" | "includes" | "include" => "contains",
                    "starts_with" | "startsWith" | "start_with" => "starts_with",
                    "ends_with" | "endsWith" | "end_with" => "ends_with",
                    "append" | "push" | "add" | "push_back" => "append",
                    "pop" => "pop",
                    "len" | "length" | "size" | "count" => "len",
                    "keys" => "keys",
                    "values" => "values",
                    "sort" | "sorted" => "sort",
                    "reverse" | "reversed" => "reverse",
                    other => return Err(Error::construct(line, col,
                        &format!("method '.{other}()'"),
                        &format!("unsupported construct: method '.{other}(...)'"))),
                };
                e = Expr::Method(Box::new(e), canon.into(), args);
                continue;
            }
            break;
        }
        Ok(e)
    }

    fn primary(&mut self) -> Result<Expr, Error> {
        let token = self.bump();
        match token.tok {
            Tok::Number(n) => Ok(if n.contains('.') {
                Expr::Float(n)
            } else {
                Expr::Int(n)
            }),
            Tok::Str(s) => Ok(Expr::Str(s)),
            Tok::Interp(parts) => {
                let mut out = Vec::new();
                for part in parts {
                    match part {
                        RawPart::Text(t) => out.push(Part::Text(t)),
                        RawPart::Code(code) => {
                            let mut sub = Parser::new(&code, self.lang)?;
                            // Subparser interpolacji dziedziczy głębokość,
                            // inaczej zagnieżdżone interpolacje resetowałyby limit.
                            sub.depth = self.depth;
                            out.push(Part::Expr(Box::new(sub.expr()?)));
                        }
                    }
                }
                Ok(Expr::Interp(out))
            }
            Tok::Sym(ref s) if s == "(" => {
                let e = self.expr()?;
                self.expect_sym(")")?;
                Ok(e)
            }
            Tok::Sym(ref s) if s == "[" => {
                let mut items = Vec::new();
                if !self.is_sym("]") {
                    loop {
                        items.push(self.expr()?);
                        if !self.eat_sym(",") { break; }
                        if self.is_sym("]") { break; }
                    }
                }
                self.expect_sym("]")?;
                Ok(Expr::List(items))
            }
            Tok::Sym(ref s) if s == "{" && matches!(self.lang, Language::Python | Language::Ruby | Language::JavaScript) => {
                let mut pairs = Vec::new();
                if !self.is_sym("}") {
                    loop {
                        // JS: {klucz: v} — goła nazwa to string
                        let key = if self.lang == Language::JavaScript
                            && matches!(self.cur().tok, Tok::Ident(_)) && self.peek_is_sym(1, ":") {
                            match self.bump().tok { Tok::Ident(n) => Expr::Str(n), _ => unreachable!() }
                        } else { self.expr()? };
                        if !self.eat_sym(":") && !self.eat_sym("=>") {
                            return Err(Error::construct(token.line, token.col + 1, "set literal",
                                "unsupported construct: set literal '{...}' without ':'"));
                        }
                        let value = self.expr()?;
                        pairs.push((key, value));
                        if !self.eat_sym(",") { break; }
                        if self.is_sym("}") { break; }
                    }
                }
                self.expect_sym("}")?;
                Ok(Expr::Dict(pairs))
            }
            Tok::Ident(name) => match name.as_str() {
                "true" | "True" => Ok(Expr::Bool(true)),
                "false" | "False" => Ok(Expr::Bool(false)),
                "None" | "nil" | "null" | "nullptr" => {
                    Err(Error::at(token.line, "unsupported: null/None value"))
                }
                _ => {
                    // std::string / std::cout — nazwa kwalifikowana
                    let mut name = name;
                    while self.is_sym("::") && matches!(self.peek(1).tok, Tok::Ident(_)) {
                        self.bump();
                        if let Tok::Ident(part) = self.bump().tok {
                            name = format!("{name}::{part}");
                        }
                    }
                    if name == "vec" && self.is_sym("!") && self.peek_is_sym(1, "[") {
                        self.bump(); self.bump();
                        let mut items = Vec::new();
                        if !self.is_sym("]") {
                            loop {
                                items.push(self.expr()?);
                                if !self.eat_sym(",") { break; }
                                if self.is_sym("]") { break; }
                            }
                        }
                        self.expect_sym("]")?;
                        return Ok(Expr::List(items));
                    }
                    if (name == "Math" || name == "math") && self.is_sym(".")
                        && matches!(self.peek(1).tok, Tok::Ident(_)) {
                        self.bump();
                        let m = self.ident()?;
                        let args = self.arg_list()?;
                        return Ok(Expr::Call(m, args));
                    }
                    if self.is_sym("(") {
                        self.bump();
                        let mut args = Vec::new();
                        if !self.is_sym(")") {
                            loop {
                                args.push(self.expr()?);
                                if !self.eat_sym(",") {
                                    break;
                                }
                            }
                        }
                        self.expect_sym(")")?;
                        // konwersje przezroczyste
                        if ["str", "String", "to_string"].contains(&name.as_str())
                            && args.len() == 1
                        {
                            return Ok(args.into_iter().next().unwrap());
                        }
                        if name == "format" && self.lang == Language::Rust {
                            return parse_format_call(args, token.line);
                        }
                        let name = name.rsplit("::").next().unwrap_or(&name).to_string();
                        Ok(Expr::Call(name, args))
                    } else {
                        Ok(Expr::Var(name))
                    }
                }
            },
            _ => Err(Error::at(token.line, "expected an expression")),
        }
    }

    /// Lista argumentów w nawiasach: (a, b, c) — bieżący token to '('.
    pub fn arg_list(&mut self) -> Result<Vec<Expr>, Error> {
        self.expect_sym("(")?;
        let mut args = Vec::new();
        if !self.is_sym(")") {
            loop {
                args.push(self.expr()?);
                if !self.eat_sym(",") {
                    break;
                }
                if self.is_sym(")") {
                    break;
                }
            }
        }
        self.expect_sym(")")?;
        Ok(args)
    }
}

/// format!("tekst {} i {}", a, b) -> Interp
pub fn parse_format_call(args: Vec<Expr>, line: usize) -> Result<Expr, Error> {
    let mut iter = args.into_iter();
    let fmt = match iter.next() {
        Some(Expr::Str(s)) => s,
        _ => return Err(Error::at(line, "unsupported: format! without string literal")),
    };
    let values: Vec<Expr> = iter.collect();
    interp_from_format(&fmt, values, line)
}

/// printf-style: "tekst %d i %s\n" + wartości -> (Interp, czy newline na końcu)
pub fn interp_from_printf(fmt: &str, values: Vec<Expr>, line: usize) -> Result<(Expr, bool), Error> {
    let mut parts = Vec::new();
    let mut text = String::new();
    let mut values = values.into_iter();
    let chars: Vec<char> = fmt.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '%' && i + 1 < chars.len() {
            let spec = chars[i + 1];
            if spec == '%' {
                text.push('%');
                i += 2;
                continue;
            }
            // modyfikatory długości/szerokości: %lld, %5d, %.2f
            let mut j = i + 1;
            while j < chars.len() && "lhzt0123456789.".contains(chars[j]) {
                j += 1;
            }
            let spec = if j < chars.len() { chars[j] } else { spec };
            if "difscg".contains(spec) {
                if !text.is_empty() {
                    parts.push(Part::Text(std::mem::take(&mut text)));
                }
                let v = values
                    .next()
                    .ok_or_else(|| Error::at(line, "printf: not enough arguments"))?;
                parts.push(Part::Expr(Box::new(v)));
                i = j + 1;
                continue;
            }
            return Err(Error::at(line, &format!("unsupported: printf specifier %{spec}")));
        }
        text.push(chars[i]);
        i += 1;
    }
    let mut newline = false;
    if text.ends_with('\n') {
        newline = true;
        text.pop();
    }
    if !text.is_empty() || parts.is_empty() {
        parts.push(Part::Text(text));
    }
    let expr = if parts.len() == 1 {
        match parts.into_iter().next().unwrap() {
            Part::Text(t) => Expr::Str(t),
            Part::Expr(e) => *e,
        }
    } else {
        Expr::Interp(parts)
    };
    Ok((expr, newline))
}

fn interp_from_format(fmt: &str, values: Vec<Expr>, line: usize) -> Result<Expr, Error> {
    let mut parts = Vec::new();
    let mut text = String::new();
    let mut values = values.into_iter();
    let chars: Vec<char> = fmt.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '{' && chars.get(i + 1) == Some(&'}') {
            if !text.is_empty() {
                parts.push(Part::Text(std::mem::take(&mut text)));
            }
            let v = values
                .next()
                .ok_or_else(|| Error::at(line, "format!: not enough arguments"))?;
            parts.push(Part::Expr(Box::new(v)));
            i += 2;
        } else if chars[i] == '{' && chars.get(i + 1) == Some(&'{') {
            text.push('{');
            i += 2;
        } else if chars[i] == '}' && chars.get(i + 1) == Some(&'}') {
            text.push('}');
            i += 2;
        } else {
            text.push(chars[i]);
            i += 1;
        }
    }
    if !text.is_empty() || parts.is_empty() {
        parts.push(Part::Text(text));
    }
    Ok(if parts.len() == 1 {
        match parts.into_iter().next().unwrap() {
            Part::Text(t) => Expr::Str(t),
            Part::Expr(e) => *e,
        }
    } else {
        Expr::Interp(parts)
    })
}

/// Nazwa typu źródłowego -> IR Type (None = nieznany/nieobsługiwany).
pub fn type_from_name(name: &str) -> Option<Type> {
    Some(match name {
        "i64" | "i32" | "i16" | "i8" | "u64" | "u32" | "u16" | "u8" | "isize" | "usize"
        | "int" | "long" | "short" | "Int" | "Long" | "Short" | "Byte" => Type::Int,
        "f64" | "f32" | "double" | "float" | "Double" | "Float" => Type::Float,
        "String" | "str" | "char" => Type::Str,
        "bool" | "Boolean" => Type::Bool,
        "void" | "Unit" | "()" => Type::Void,
        _ => return None,
    })
}

pub const UNSUPPORTED_KEYWORDS: &[&str] = &[
    "class", "struct", "enum", "interface", "trait", "impl", "import", "from", "require",
    "include", "using", "namespace", "package", "async", "await", "yield", "lambda", "match",
    "switch", "throws", "new", "delete", "public", "private",
    "protected", "static", "virtual", "template", "module", "extends", "implements", "object",
    "companion", "data", "sealed", "abstract", "final", "override", "suspend", "global",
    "nonlocal", "with", "del", "assert", "case", "when",
    "until", "unless", "elsif", "loop", "do", "goto", "typedef", "union", "extern", "volatile",
    "register", "sizeof", "typeof", "instanceof", "in", "of",
];

pub fn check_unsupported(p: &Parser) -> Result<(), Error> {
    if let Tok::Ident(name) = &p.cur().tok {
        // 'in'/'of'/'do' są legalne w nagłówkach pętli — sprawdzamy tylko
        // na początku instrukcji, gdzie frontend ich nie oczekuje.
        if UNSUPPORTED_KEYWORDS.contains(&name.as_str()) {
            return Err(p.err_construct(name, &format!("unsupported construct: '{name}'")));
        }
    }
    Ok(())
}

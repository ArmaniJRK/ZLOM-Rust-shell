//! Parser wyrażeń (Pratt) i wspólne narzędzia parserów instrukcji.

use crate::ir::{Expr, Part, Type};
use crate::lexer::{tokenize, RawPart, Tok, Token};
use crate::{Error, Language};

pub struct Parser {
    pub tokens: Vec<Token>,
    pub pos: usize,
    pub lang: Language,
}

impl Parser {
    pub fn new(source: &str, lang: Language) -> Result<Self, Error> {
        Ok(Parser { tokens: tokenize(source, lang)?, pos: 0, lang })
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
        Error::at(self.cur().line, msg)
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
        self.expr_prec(0)
    }

    fn expr_prec(&mut self, min_prec: u8) -> Result<Expr, Error> {
        let mut lhs = self.unary()?;
        loop {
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
        if self.eat_sym("-") {
            // -liczba składamy w literal, żeby emitery nie robiły -(-5)
            let e = self.unary()?;
            return Ok(match e {
                Expr::Int(n) => Expr::Int(format!("-{n}")),
                Expr::Float(n) => Expr::Float(format!("-{n}")),
                other => Expr::Unary("-".into(), Box::new(other)),
            });
        }
        if self.eat_sym("!") || (self.lang == Language::Python && self.eat_ident("not")) {
            let e = self.unary()?;
            return Ok(Expr::Unary("!".into(), Box::new(e)));
        }
        if self.eat_sym("+") {
            return self.unary();
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Result<Expr, Error> {
        let e = self.primary()?;
        loop {
            // wywołanie metody: obj.metoda(args) — obsługujemy znane wzorce
            // printów w parserach instrukcji; tu błąd jasny zamiast cichego.
            if self.is_sym(".") && matches!(self.peek(1).tok, Tok::Ident(_)) {
                let line = self.cur().line;
                let method = match &self.peek(1).tok {
                    Tok::Ident(m) => m.clone(),
                    _ => unreachable!(),
                };
                // .to_string() / .toString() / .to_s / str(...) — przezroczyste
                if ["to_string", "toString", "to_s", "clone"].contains(&method.as_str())
                    && self.peek_is_sym(2, "(")
                {
                    self.bump();
                    self.bump();
                    self.bump();
                    self.expect_sym(")")?;
                    continue;
                }
                return Err(Error::at(
                    line,
                    &format!("unsupported: method call '.{method}(...)'"),
                ));
            }
            if self.is_sym("[") {
                return Err(self.err("unsupported: indexing 'a[i]'"));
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
    "switch", "try", "catch", "throw", "throws", "new", "delete", "public", "private",
    "protected", "static", "virtual", "template", "module", "extends", "implements", "object",
    "companion", "data", "sealed", "abstract", "final", "override", "suspend", "global",
    "nonlocal", "with", "del", "assert", "raise", "rescue", "ensure", "begin", "case", "when",
    "until", "unless", "elsif", "loop", "do", "goto", "typedef", "union", "extern", "volatile",
    "register", "sizeof", "typeof", "instanceof", "in", "of",
];

pub fn check_unsupported(p: &Parser) -> Result<(), Error> {
    if let Tok::Ident(name) = &p.cur().tok {
        // 'in'/'of'/'do' są legalne w nagłówkach pętli — sprawdzamy tylko
        // na początku instrukcji, gdzie frontend ich nie oczekuje.
        if UNSUPPORTED_KEYWORDS.contains(&name.as_str()) {
            return Err(p.err(&format!("unsupported construct: '{name}'")));
        }
    }
    Ok(())
}

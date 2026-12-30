//! Parser wyrażeń (Pratt) i wspólne narzędzia parserów instrukcji.

use crate::ir::{Class, Expr, Part, Stmt, Type};
use crate::lexer::{tokenize, RawPart, Tok, Token};
use crate::{Error, Language, MAX_DEPTH};
use std::collections::{HashMap, HashSet};

/// Parser bloku instrukcji `{ ... }` języków klamrowych; drugi
/// argument to nazwy parametrów domknięcia (seed zakresu).
pub type BraceBlockFn = fn(&mut Parser, &[String]) -> Result<Vec<Stmt>, Error>;
/// Parser bloku Ruby `{ |x| ... }` / `do |x| ... end`.
pub type RubyBlockFn = fn(&mut Parser) -> Result<(Vec<(String, Option<Type>)>, Vec<Stmt>), Error>;

pub struct Parser {
    pub tokens: Vec<Token>,
    pub pos: usize,
    pub lang: Language,
    /// Bieżąca głębokość rekurencji (wyrażenia + instrukcje).
    /// Limit MAX_DEPTH chroni stos przed stack overflow na
    /// złośliwie zagnieżdżonym wejściu (audyt 2026-12-30).
    pub depth: usize,
    /// Klasy zdefiniowane wcześniej w programie: nazwa -> kolejność pól.
    /// Pozwala odróżnić konstrukcję Counter(5) od wywołania funkcji.
    pub classes: HashMap<String, Vec<String>>,
    /// Metody klas (do rozpoznania wywołań Ruby bez nawiasów).
    pub class_methods: HashMap<String, Vec<String>>,
    pub brace_block: Option<BraceBlockFn>,
    pub ruby_block: Option<RubyBlockFn>,
}

impl Parser {
    pub fn new(source: &str, lang: Language) -> Result<Self, Error> {
        Ok(Parser {
            tokens: tokenize(source, lang)?,
            pos: 0,
            lang,
            depth: 0,
            classes: HashMap::new(),
            class_methods: HashMap::new(),
            brace_block: None,
            ruby_block: None,
        })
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
    pub fn register_class(&mut self, name: &str, fields: Vec<String>) {
        self.classes.insert(name.to_string(), fields);
    }
    pub fn register_class_methods(&mut self, name: &str, methods: Vec<String>) {
        self.class_methods.insert(name.to_string(), methods);
    }
    pub fn is_class(&self, name: &str) -> bool {
        self.classes.contains_key(name)
    }
    /// Blok `{ ... }` przez callback frontendu klamrowego.
    pub fn brace_block(&mut self, params: &[String]) -> Result<Vec<Stmt>, Error> {
        match self.brace_block {
            Some(f) => f(self, params),
            None => Err(self.err("unsupported: closure block in this language")),
        }
    }
    /// Blok Ruby przez callback frontendu Ruby.
    #[allow(clippy::type_complexity)]
    pub fn ruby_block(&mut self) -> Result<(Vec<(String, Option<Type>)>, Vec<Stmt>), Error> {
        match self.ruby_block {
            Some(f) => f(self),
            None => Err(self.err("unsupported: block in this language")),
        }
    }
    /// Wejście w poziom zagnieżdżenia; błąd zamiast stack overflow.
    pub fn enter(&mut self) -> Result<(), Error> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            self.depth -= 1;
            return Err(self.err(&format!("nesting too deep (limit {MAX_DEPTH})")));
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
            "==" | "!=" | "===" | "!==" => 3,
            "<" | ">" | "<=" | ">=" | "in" | "not_in" | "to" => 4,
            ".." | "..=" | "..." | "until" | "step" | "?" | "if_expr" => 0,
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
            Tok::Ident(s)
                if s == "in"
                    && matches!(
                        self.lang,
                        Language::Python | Language::Kotlin | Language::JavaScript
                    ) =>
            {
                Some(s.clone())
            }
            Tok::Ident(s)
                if s == "not" && self.lang == Language::Python && self.peek_is_ident(1, "in") =>
            {
                Some("not_in".to_string())
            }
            Tok::Ident(s) if s == "until" && self.lang == Language::Kotlin => Some(s.clone()),
            Tok::Ident(s) if s == "step" && self.lang == Language::Kotlin => Some(s.clone()),
            Tok::Ident(s) if s == "to" && self.lang == Language::Kotlin => Some(s.clone()),
            Tok::Ident(s) if s == "if" && self.lang == Language::Python => {
                Some("if_expr".to_string())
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
            // Zakresy tylko tam, gdzie są składnią wartości; w innych
            // językach '..' kończy wyrażenie (nagłówki pętli frontendu).
            let is_range_op = matches!(op.as_str(), ".." | "..=" | "..." | "until" | "step");
            if is_range_op
                && !matches!(
                    self.lang,
                    Language::Rust | Language::Kotlin | Language::Ruby
                )
            {
                break;
            }
            if op == "step" && !matches!(lhs, Expr::Range { .. }) {
                break;
            }
            if op == "if_expr" {
                // a if cond else b
                self.bump();
                let cond = self.expr_prec(1)?;
                if !self.eat_ident("else") {
                    return Err(self.err("expected 'else' in conditional expression"));
                }
                let els = self.expr_prec(0)?;
                lhs = Expr::IfExpr {
                    cond: Box::new(cond),
                    then: Box::new(lhs),
                    els: Box::new(els),
                };
                continue;
            }
            if op == "?"
                && matches!(
                    self.lang,
                    Language::JavaScript | Language::C | Language::Cpp | Language::Ruby
                )
            {
                self.bump();
                let then = self.expr_prec(0)?;
                self.expect_sym(":")?;
                let els = self.expr_prec(0)?;
                lhs = Expr::IfExpr {
                    cond: Box::new(lhs),
                    then: Box::new(then),
                    els: Box::new(els),
                };
                continue;
            }
            if op == "?" {
                break;
            }
            self.bump();
            if op == "not_in" {
                self.bump(); // 'in' po 'not'
            }
            let rhs = self.expr_prec(prec + 1)?;
            lhs = match op.as_str() {
                // '..' jest wyłączne w Rust, włączne w Ruby/Kotlinie;
                // '...' (Ruby) i 'until' (Kotlin) są wyłączne.
                ".." if matches!(self.lang, Language::Ruby | Language::Kotlin) => Expr::Range {
                    start: Box::new(lhs),
                    end: Box::new(Expr::Bin(
                        Box::new(rhs),
                        "+".into(),
                        Box::new(Expr::Int("1".into())),
                    )),
                    step: None,
                },
                ".." | "..." | "until" => Expr::Range {
                    start: Box::new(lhs),
                    end: Box::new(rhs),
                    step: None,
                },
                "..=" => Expr::Range {
                    start: Box::new(lhs),
                    end: Box::new(Expr::Bin(
                        Box::new(rhs),
                        "+".into(),
                        Box::new(Expr::Int("1".into())),
                    )),
                    step: None,
                },
                "step" => match lhs {
                    Expr::Range { start, end, .. } => Expr::Range {
                        start,
                        end,
                        step: Some(Box::new(rhs)),
                    },
                    other => other,
                },
                "and" => Expr::Bin(Box::new(lhs), "&&".into(), Box::new(rhs)),
                "or" => Expr::Bin(Box::new(lhs), "||".into(), Box::new(rhs)),
                "===" => Expr::Bin(Box::new(lhs), "==".into(), Box::new(rhs)),
                "!==" => Expr::Bin(Box::new(lhs), "!=".into(), Box::new(rhs)),
                other => Expr::Bin(Box::new(lhs), other.to_string(), Box::new(rhs)),
            };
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
        // Referencja/adres i dereferencja: semantyka wartości IR
        // nie rozróżnia &x / *p od x / p (limity w README).
        if (self.is_sym("&") || self.is_sym("*"))
            && matches!(self.lang, Language::Rust | Language::C | Language::Cpp)
        {
            self.bump();
            self.eat_ident("mut");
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
                return Err(self.err(&format!("postfix chain too long (limit {})", 128)));
            }
            if self.is_sym("[") {
                self.bump();
                // wycinek xs[a:b] (Python) / xs[a..b]
                if self.is_sym(":") {
                    self.bump();
                    let end = if self.is_sym("]") {
                        Expr::Method(Box::new(e.clone()), "len".into(), Vec::new())
                    } else {
                        self.expr()?
                    };
                    self.expect_sym("]")?;
                    e = Expr::Method(
                        Box::new(e),
                        "slice".into(),
                        vec![Expr::Int("0".into()), end],
                    );
                    continue;
                }
                let idx = self.expr()?;
                if self.eat_sym(":") {
                    let end = if self.is_sym("]") {
                        Expr::Method(Box::new(e.clone()), "len".into(), Vec::new())
                    } else {
                        self.expr()?
                    };
                    self.expect_sym("]")?;
                    e = Expr::Method(Box::new(e), "slice".into(), vec![idx, end]);
                    continue;
                }
                self.expect_sym("]")?;
                e = match idx {
                    Expr::Range { start, end, .. } => {
                        Expr::Method(Box::new(e), "slice".into(), vec![*start, *end])
                    }
                    idx => Expr::Index(Box::new(e), Box::new(idx)),
                };
                continue;
            }
            // Wywołanie wyniku wyrażenia: (lambda)(x), f()(x)
            if self.is_sym("(") {
                let args = self.arg_list()?;
                e = match e {
                    Expr::Var(name) => Expr::Call(name, args),
                    other => Expr::CallExpr(Box::new(other), args),
                };
                continue;
            }
            // Rust/C++: Name::new(args) / Name::metoda_statyczna(args)
            if self.is_sym("::") && matches!(self.peek(1).tok, Tok::Ident(_)) {
                if let Expr::Var(class) = &e {
                    let class = class.clone();
                    self.bump();
                    let method = self.ident()?;
                    if self.is_sym("(") {
                        let args = self.arg_list()?;
                        e = if method == "new" {
                            Expr::New(class, args)
                        } else {
                            Expr::MethodCall(Box::new(Expr::Var(class)), method, args)
                        };
                        continue;
                    }
                    return Err(self.err("unsupported: associated constant"));
                }
            }
            // C/C++: obj->field / obj->method(args)
            if matches!(self.lang, Language::C | Language::Cpp)
                && self.is_sym("->")
                && matches!(self.peek(1).tok, Tok::Ident(_))
            {
                self.bump();
                let member = self.ident()?;
                if self.is_sym("(") {
                    let args = self.arg_list()?;
                    e = match canonical_method(&member)
                        .filter(|canon| stdlib_arity_ok(canon, args.len()))
                    {
                        Some(canon) => Expr::Method(Box::new(e), canon.into(), args),
                        None => Expr::MethodCall(Box::new(e), member, args),
                    };
                } else {
                    e = Expr::Field(Box::new(e), member);
                }
                continue;
            }
            if self.is_sym(".") && matches!(self.peek(1).tok, Tok::Ident(_)) {
                let line = self.cur().line;
                let col = self.cur().col + 1;
                let mut method = match &self.peek(1).tok {
                    Tok::Ident(m) => m.clone(),
                    _ => unreachable!(),
                };
                // Ruby: empty? / include?(x) / any? { ... }
                let ruby_q = self.lang == Language::Ruby && self.peek_is_sym(2, "?");
                if ruby_q {
                    method.push('?');
                }
                let after = if ruby_q { 3 } else { 2 };
                // Właściwości długości: xs.length / xs.size. Pole o tej
                // nazwie na self/this jest polem, nie długością; 'count'
                // bez nawiasów też jest polem (xs.count() to len).
                if ["length", "size"].contains(&method.as_str())
                    && !self.peek_is_sym(after, "(")
                    && !matches!(&e, Expr::Var(n) if n == "self")
                {
                    for _ in 0..after {
                        self.bump();
                    }
                    e = Expr::Method(Box::new(e), "len".into(), Vec::new());
                    continue;
                }
                // Counter.new(args) — konstrukcja w Ruby
                if method == "new" && self.peek_is_sym(after, "(") {
                    if let Expr::Var(class) = &e {
                        let class = class.clone();
                        for _ in 0..after {
                            self.bump();
                        }
                        let args = self.arg_list()?;
                        e = Expr::New(class, args);
                        continue;
                    }
                }
                // f.call(args) — wywołanie domknięcia w Ruby
                if method == "call" && self.peek_is_sym(after, "(") {
                    if let Expr::Var(name) = &e {
                        let name = name.clone();
                        for _ in 0..after {
                            self.bump();
                        }
                        let args = self.arg_list()?;
                        e = Expr::Call(name, args);
                        continue;
                    }
                }
                if self.peek_is_sym(after, "(") {
                    for _ in 0..after {
                        self.bump();
                    }
                    let mut args = self.arg_list()?;
                    // Ruby/Kotlin: xs.reduce(0) { |a, x| ... } / xs.fold(0) { ... }
                    if ((self.lang == Language::Ruby && (self.is_sym("{") || self.is_ident("do")))
                        || (self.lang == Language::Kotlin && self.is_sym("{")))
                        && matches!(
                            canonical_method(&method),
                            Some("reduce" | "map" | "filter" | "any" | "all" | "find" | "each")
                        )
                    {
                        let mut lambda = self.trailing_lambda()?;
                        if self.lang == Language::Ruby {
                            if let Expr::Lambda { body, .. } = &mut lambda {
                                *body = implicit_return(std::mem::take(body));
                            }
                        }
                        args.push(lambda);
                    }
                    // fold(init, f) / reduce(init) { } -> kanonicznie [f, init]
                    if canonical_method(&method) == Some("reduce")
                        && args.len() == 2
                        && matches!(
                            self.lang,
                            Language::Rust | Language::Kotlin | Language::Ruby
                        )
                    {
                        args.swap(0, 1);
                    }
                    // konwersje przezroczyste / na listę
                    if [
                        "to_string",
                        "toString",
                        "to_s",
                        "clone",
                        "dup",
                        "toList",
                        "toMutableList",
                        "to_a",
                        "to_vec",
                        "collect",
                        "iter",
                        "into_iter",
                        "cloned",
                        "copied",
                    ]
                    .contains(&method.as_str())
                        && args.is_empty()
                    {
                        continue;
                    }
                    if method == "step_by" && args.len() == 1 {
                        if let Expr::Range { start, end, .. } = e {
                            e = Expr::Range {
                                start,
                                end,
                                step: Some(Box::new(args.into_iter().next().unwrap())),
                            };
                            continue;
                        }
                    }
                    e = if method == "count" && args.len() == 1 {
                        Expr::Method(Box::new(e), "count_of".into(), args)
                    } else if method == "add" && args.len() == 2 {
                        Expr::Method(Box::new(e), "insert".into(), args)
                    } else {
                        match canonical_method(&method)
                            .filter(|canon| stdlib_arity_ok(canon, args.len()))
                        {
                            Some(canon) => Expr::Method(Box::new(e), canon.into(), args),
                            None => Expr::MethodCall(Box::new(e), method, args),
                        }
                    };
                    continue;
                }
                // Trailing lambda: xs.map { |x| ... } (Ruby),
                // xs.map { it * 2 } (Kotlin), xs.map do |x| ... end
                let trailing = (self.lang == Language::Ruby
                    && (self.peek_is_sym(after, "{") || self.peek_is_ident(after, "do")))
                    || (self.lang == Language::Kotlin && self.peek_is_sym(after, "{"));
                if trailing {
                    for _ in 0..after {
                        self.bump();
                    }
                    let mut lambda = self.trailing_lambda()?;
                    if self.lang == Language::Ruby
                        && matches!(
                            canonical_method(&method),
                            Some("map" | "filter" | "any" | "all" | "find" | "reduce")
                        )
                    {
                        if let Expr::Lambda { body, .. } = &mut lambda {
                            *body = implicit_return(std::mem::take(body));
                        }
                    }
                    e = match canonical_method(&method) {
                        Some(canon) => Expr::Method(Box::new(e), canon.into(), vec![lambda]),
                        None => Expr::MethodCall(Box::new(e), method, vec![lambda]),
                    };
                    continue;
                }
                // Ruby: wywołanie bez nawiasów — metoda stdlib bez
                // argumentów (xs.sum) albo znana metoda klasy (c.inc),
                // o ile nazwa nie jest polem żadnej klasy.
                if self.lang == Language::Ruby && !matches!(&e, Expr::Var(n) if n == "self") {
                    if let Some(canon) = canonical_method(&method) {
                        // count/length/size bez nawiasów to pole/metoda
                        // użytkownika, nie długość (c.count)
                        if stdlib_arity_ok(canon, 0) && !["len"].contains(&canon) {
                            for _ in 0..after {
                                self.bump();
                            }
                            e = Expr::Method(Box::new(e), canon.into(), Vec::new());
                            continue;
                        }
                    }
                    let is_method = self.class_methods.values().any(|ms| ms.contains(&method));
                    let is_field = self.classes.values().any(|fs| fs.contains(&method));
                    if is_method && !is_field {
                        for _ in 0..after {
                            self.bump();
                        }
                        e = Expr::MethodCall(Box::new(e), method, Vec::new());
                        continue;
                    }
                }
                // Dostęp do pola: obj.field / self.field / this.field
                let _ = (line, col);
                for _ in 0..after {
                    self.bump();
                }
                e = Expr::Field(Box::new(e), method.trim_end_matches('?').to_string());
                continue;
            }
            break;
        }
        Ok(e)
    }

    /// Domknięcie trailing: bieżący token to '{' (Ruby/Kotlin)
    /// albo 'do' (Ruby).
    pub fn trailing_lambda(&mut self) -> Result<Expr, Error> {
        self.enter()?;
        let result = (|| {
            if self.lang == Language::Ruby {
                let (params, body) = self.ruby_block()?;
                Ok(Expr::Lambda { params, body })
            } else {
                // Kotlin: { x: Int -> ... } / { it * 2 } / { ... }
                self.parse_kotlin_lambda()
            }
        })();
        self.leave();
        result
    }

    /// Lambda Kotlina; bieżący token to '{'.
    #[allow(clippy::while_let_loop)] // skanowanie tokenow z indeksem scan
    pub fn parse_kotlin_lambda(&mut self) -> Result<Expr, Error> {
        self.expect_sym("{")?;
        // Skan: ident (':' typ)? (',' ...)* '->' przed końcem bloku?
        let mut params: Vec<(String, Option<Type>)> = Vec::new();
        let mut scan = self.pos;
        let mut has_arrow = false;
        loop {
            match &self.tokens[scan.min(self.tokens.len() - 1)].tok {
                Tok::Ident(name) => {
                    let mut ty = None;
                    let mut next = scan + 1;
                    if matches!(&self.tokens[next.min(self.tokens.len() - 1)].tok, Tok::Sym(s) if s == ":")
                    {
                        if let Tok::Ident(t) =
                            &self.tokens[(next + 1).min(self.tokens.len() - 1)].tok
                        {
                            ty = Some(type_from_name_or_named(t));
                            next += 2;
                        }
                    }
                    params.push((name.clone(), ty));
                    scan = next;
                    match &self.tokens[scan.min(self.tokens.len() - 1)].tok {
                        Tok::Sym(s) if s == "," => scan += 1,
                        Tok::Sym(s) if s == "->" => {
                            has_arrow = true;
                            scan += 1;
                            break;
                        }
                        _ => break,
                    }
                }
                _ => break,
            }
        }
        if has_arrow {
            self.pos = scan;
        } else {
            // brak strzałki: parametr `it`, gdy ciało go używa
            params = if self.block_uses_ident("it") {
                vec![("it".to_string(), None)]
            } else {
                Vec::new()
            };
        }
        let names: Vec<String> = params.iter().map(|(n, _)| n.clone()).collect();
        // Ciało lambdy: instrukcje do '}' (callback zjada klamry,
        // więc dokładamy sztuczną '{' przez cofnięcie o jeden token
        // nie działa — parsujemy własną pętlą przez callback z '{').
        let body = self.kotlin_lambda_body(&names)?;
        // Ostatnie wyrażenie lambdy Kotlina jest wartością zwracaną.
        let body = implicit_return(body);
        Ok(Expr::Lambda { params, body })
    }

    fn block_uses_ident(&self, name: &str) -> bool {
        let mut depth = 1usize;
        let mut i = self.pos;
        while i < self.tokens.len() {
            match &self.tokens[i].tok {
                Tok::Sym(s) if s == "{" => depth += 1,
                Tok::Sym(s) if s == "}" => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                Tok::Ident(n) if n == name => return true,
                Tok::Eof => break,
                _ => {}
            }
            i += 1;
        }
        false
    }

    fn kotlin_lambda_body(&mut self, params: &[String]) -> Result<Vec<Stmt>, Error> {
        // Callback brace_block oczekuje '{'; wstawiamy go, cofając
        // pozycję na token '{' sprzed parametrów nie jest możliwe,
        // więc frontend wystawia osobny tryb: brace_block z bieżącą
        // pozycją wewnątrz bloku rozpoznaje po braku '{' na wejściu.
        self.brace_block(params)
    }

    fn primary(&mut self) -> Result<Expr, Error> {
        // --- domknięcia zaczynające się symbolem ---
        if self.lang == Language::Rust && (self.is_sym("|") || self.is_sym("||")) {
            return self.parse_rust_closure();
        }
        if self.lang == Language::Ruby && self.is_sym("->") {
            return self.parse_ruby_stabby();
        }
        if self.lang == Language::Kotlin && self.is_sym("{") {
            self.enter()?;
            let result = self.parse_kotlin_lambda();
            self.leave();
            return result;
        }
        if self.lang == Language::Cpp && self.is_sym("[") && self.cpp_lambda_ahead() {
            return self.parse_cpp_lambda();
        }
        if self.lang == Language::JavaScript && self.is_sym("(") && self.js_arrow_ahead() {
            return self.parse_js_arrow_paren();
        }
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
                            sub.classes = self.classes.clone();
                            sub.class_methods = self.class_methods.clone();
                            sub.brace_block = self.brace_block;
                            sub.ruby_block = self.ruby_block;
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
                        if !self.eat_sym(",") {
                            break;
                        }
                        if self.is_sym("]") {
                            break;
                        }
                    }
                }
                self.expect_sym("]")?;
                Ok(Expr::List(items))
            }
            Tok::Sym(ref s)
                if s == "{"
                    && matches!(
                        self.lang,
                        Language::Python | Language::Ruby | Language::JavaScript
                    ) =>
            {
                let mut pairs = Vec::new();
                if !self.is_sym("}") {
                    loop {
                        // JS: {klucz: v} — goła nazwa to string
                        let key = if self.lang == Language::JavaScript
                            && matches!(self.cur().tok, Tok::Ident(_))
                            && self.peek_is_sym(1, ":")
                        {
                            match self.bump().tok {
                                Tok::Ident(n) => Expr::Str(n),
                                _ => unreachable!(),
                            }
                        } else {
                            self.expr()?
                        };
                        if !self.eat_sym(":") && !self.eat_sym("=>") {
                            return Err(Error::construct(
                                token.line,
                                token.col + 1,
                                "set literal",
                                "unsupported construct: set literal '{...}' without ':'",
                            ));
                        }
                        let value = self.expr()?;
                        pairs.push((key, value));
                        if !self.eat_sym(",") {
                            break;
                        }
                        if self.is_sym("}") {
                            break;
                        }
                    }
                }
                self.expect_sym("}")?;
                Ok(Expr::Dict(pairs))
            }
            Tok::Ident(name) => self.primary_ident(name, token.line, token.col + 1),
            _ => Err(Error::at(token.line, "expected an expression")),
        }
    }

    fn primary_ident(&mut self, name: String, line: usize, col: usize) -> Result<Expr, Error> {
        match name.as_str() {
            "true" | "True" => return Ok(Expr::Bool(true)),
            "false" | "False" => return Ok(Expr::Bool(false)),
            "None" | "nil" | "null" | "nullptr" => {
                return Err(Error::at(line, "unsupported: null/None value"));
            }
            // self/this normalizowane do Var("self")
            "self" | "this" => return Ok(Expr::Var("self".into())),
            "lambda" if self.lang == Language::Python => {
                return self.parse_python_lambda();
            }
            "lambda" | "proc" if self.lang == Language::Ruby => {
                self.enter()?;
                let result = self.ruby_block();
                self.leave();
                let (params, body) = result?;
                return Ok(Expr::Lambda {
                    params,
                    body: implicit_return(body),
                });
            }
            "function" if self.lang == Language::JavaScript => {
                // function [nazwa] (params) { ... }
                if matches!(self.cur().tok, Tok::Ident(_)) {
                    self.bump();
                }
                let params = self.parse_closure_params()?;
                let names: Vec<String> = params.iter().map(|(n, _)| n.clone()).collect();
                self.enter()?;
                let body = self.brace_block(&names);
                self.leave();
                return Ok(Expr::Lambda {
                    params,
                    body: body?,
                });
            }
            "new" if matches!(self.lang, Language::JavaScript | Language::Cpp) => {
                let class = self.ident()?;
                let args = if self.is_sym("(") {
                    self.arg_list()?
                } else if self.is_sym("{") {
                    self.brace_args()?
                } else {
                    Vec::new()
                };
                return Ok(Expr::New(class, args));
            }
            "move" if self.lang == Language::Rust && self.is_sym("|") => {
                return self.parse_rust_closure();
            }
            "if" if matches!(self.lang, Language::Kotlin | Language::Rust) => {
                return self.parse_if_expr();
            }
            _ => {}
        }
        if let Some(field) = name.strip_prefix('@') {
            if field.starts_with('@') {
                return Err(Error::construct(
                    line,
                    col,
                    "class variable",
                    "unsupported construct: class variable '@@...'",
                ));
            }
            // Ruby @pole
            return Ok(Expr::Field(
                Box::new(Expr::Var("self".into())),
                field.to_string(),
            ));
        }
        // JS: x => wyrażenie / x => { ... }
        if self.lang == Language::JavaScript && self.is_sym("=>") {
            self.bump();
            let params = vec![(name, None)];
            let body = self.js_arrow_body(&params)?;
            return Ok(Expr::Lambda { params, body });
        }
        // std::string / std::cout — nazwa kwalifikowana (poza klasami:
        // Counter::new obsługuje postfix)
        let mut name = name;
        if !self.is_class(&name) {
            while self.is_sym("::") && matches!(self.peek(1).tok, Tok::Ident(_)) {
                // Nazwa::metoda(args) dla klasy spoza rejestru też
                // zostawiamy postfixowi, gdy po metodzie jest '('.
                if name.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                    && self.peek_is_sym(2, "(")
                {
                    break;
                }
                self.bump();
                if let Tok::Ident(part) = self.bump().tok {
                    name = format!("{name}::{part}");
                }
            }
        }
        if name == "vec" && self.is_sym("!") && self.peek_is_sym(1, "[") {
            self.bump();
            self.bump();
            let mut items = Vec::new();
            if !self.is_sym("]") {
                loop {
                    items.push(self.expr()?);
                    if !self.eat_sym(",") {
                        break;
                    }
                    if self.is_sym("]") {
                        break;
                    }
                }
            }
            self.expect_sym("]")?;
            return Ok(Expr::List(items));
        }
        if (name == "Math" || name == "math")
            && self.is_sym(".")
            && matches!(self.peek(1).tok, Tok::Ident(_))
        {
            self.bump();
            let m = self.ident()?;
            let args = self.arg_list()?;
            return Ok(Expr::Call(m, args));
        }
        // Rust: literał struktury Counter { count: 5 }
        if self.lang == Language::Rust
            && self.is_sym("{")
            && matches!(self.peek(1).tok, Tok::Ident(_))
            && self.peek_is_sym(2, ":")
        {
            return self.parse_struct_literal(name);
        }
        // C++: agregat Counter{5}
        if self.lang == Language::Cpp && self.is_sym("{") && self.is_class(&name) {
            let args = self.brace_args()?;
            return Ok(Expr::New(name, args));
        }
        if self.is_sym("(") {
            let args = self.arg_list()?;
            return self.call_or_new(name, args, line);
        }
        Ok(Expr::Var(name))
    }

    /// Wywołanie nazwy: konstrukcja klasy, funkcje stdlib o innej
    /// kolejności argumentów, konwersje, zwykłe wywołanie.
    fn call_or_new(
        &mut self,
        name: String,
        mut args: Vec<Expr>,
        line: usize,
    ) -> Result<Expr, Error> {
        if name == "format" && self.lang == Language::Rust {
            return parse_format_call(args, line);
        }
        if self.is_class(&name) {
            return Ok(Expr::New(name, args));
        }
        match (self.lang, name.as_str()) {
            // Python: map(f, xs) / filter(f, xs) -> metoda xs.map(f)
            (Language::Python, "map" | "filter") if args.len() == 2 => {
                let iter = args.remove(1);
                let f = args.remove(0);
                return Ok(Expr::Method(Box::new(iter), name, vec![f]));
            }
            (Language::Python, "sorted") if args.len() == 1 => {
                return Ok(Expr::Method(
                    Box::new(args.remove(0)),
                    "sort".into(),
                    Vec::new(),
                ));
            }
            (Language::Python, "reversed") if args.len() == 1 => {
                return Ok(Expr::Method(
                    Box::new(args.remove(0)),
                    "reverse".into(),
                    Vec::new(),
                ));
            }
            (Language::Python, "sum" | "any" | "all") if args.len() == 1 => {
                return Ok(Expr::Method(Box::new(args.remove(0)), name, Vec::new()));
            }
            (Language::Python, "range") => {
                let (start, end, step) = match args.len() {
                    1 => (Expr::Int("0".into()), args.remove(0), None),
                    2 => {
                        let start = args.remove(0);
                        (start, args.remove(0), None)
                    }
                    3 => {
                        let start = args.remove(0);
                        let end = args.remove(0);
                        (start, end, Some(Box::new(args.remove(0))))
                    }
                    _ => return Err(Error::at(line, "range() takes 1-3 arguments")),
                };
                return Ok(Expr::Range {
                    start: Box::new(start),
                    end: Box::new(end),
                    step,
                });
            }
            _ => {}
        }
        if ["mutableListOf", "listOf", "arrayOf"].contains(&name.as_str()) {
            return Ok(Expr::List(args));
        }
        if ["mutableMapOf", "mapOf"].contains(&name.as_str()) {
            let mut pairs = Vec::new();
            for arg in args {
                match arg {
                    Expr::Bin(k, op, v) if op == "to" => pairs.push((*k, *v)),
                    _ => return Err(Error::at(line, "unsupported: mapOf entry without 'to'")),
                }
            }
            return Ok(Expr::Dict(pairs));
        }
        if name == "list" && args.len() == 1 {
            // list(map(...)) / list(range(...)): wynik już jest listą IR
            match &args[0] {
                Expr::Range { .. } => return Ok(args.remove(0)),
                Expr::Method(_, m, _)
                    if [
                        "map", "filter", "sort", "reverse", "slice", "split", "keys", "values",
                    ]
                    .contains(&m.as_str()) =>
                {
                    return Ok(args.remove(0))
                }
                _ => {}
            }
        }
        if ["str", "String", "to_string"].contains(&name.as_str()) && args.len() == 1 {
            return Ok(Expr::Call("str".into(), args));
        }
        let short = name.rsplit("::").next().unwrap_or(&name).to_string();
        Ok(Expr::Call(short, args))
    }

    /// Argumenty w klamrach: {a, b} (C++ agregat / new).
    fn brace_args(&mut self) -> Result<Vec<Expr>, Error> {
        self.expect_sym("{")?;
        let mut args = Vec::new();
        if !self.is_sym("}") {
            loop {
                args.push(self.expr()?);
                if !self.eat_sym(",") {
                    break;
                }
                if self.is_sym("}") {
                    break;
                }
            }
        }
        self.expect_sym("}")?;
        Ok(args)
    }

    fn parse_struct_literal(&mut self, name: String) -> Result<Expr, Error> {
        self.expect_sym("{")?;
        let mut named: Vec<(String, Expr)> = Vec::new();
        loop {
            let field = self.ident()?;
            self.expect_sym(":")?;
            let value = self.expr()?;
            named.push((field, value));
            if !self.eat_sym(",") || self.is_sym("}") {
                break;
            }
        }
        self.expect_sym("}")?;
        // Kolejność pól z rejestru klasy; bez rejestru kolejność zapisu.
        if let Some(order) = self.classes.get(&name).cloned() {
            let mut args = Vec::new();
            for field in &order {
                match named.iter().position(|(n, _)| n == field) {
                    Some(i) => args.push(named.remove(i).1),
                    None => {
                        return Err(self.err(&format!(
                            "unsupported: struct literal missing field '{field}'"
                        )))
                    }
                }
            }
            if !named.is_empty() {
                return Err(self.err("unsupported: struct literal with unknown field"));
            }
            Ok(Expr::New(name, args))
        } else {
            Ok(Expr::New(name, named.into_iter().map(|(_, v)| v).collect()))
        }
    }

    /// Kotlin/Rust: if (cond) a else b / if cond { a } else { b }.
    fn parse_if_expr(&mut self) -> Result<Expr, Error> {
        let cond = if self.lang == Language::Kotlin {
            self.expect_sym("(")?;
            let cond = self.expr()?;
            self.expect_sym(")")?;
            cond
        } else {
            self.expr()?
        };
        let branch = |p: &mut Self| -> Result<Expr, Error> {
            if p.is_sym("{") {
                let body = p.brace_block(&[])?;
                match body.as_slice() {
                    [Stmt::Return(Some(e))] | [Stmt::ExprStmt(e)] => Ok(e.clone()),
                    _ => Err(p.err("unsupported: multi-statement branch in if expression")),
                }
            } else {
                p.expr()
            }
        };
        let then = branch(self)?;
        if !self.eat_ident("else") {
            return Err(self.err("expected 'else' in if expression"));
        }
        let els = if self.is_ident("if") {
            self.bump();
            self.parse_if_expr()?
        } else {
            branch(self)?
        };
        Ok(Expr::IfExpr {
            cond: Box::new(cond),
            then: Box::new(then),
            els: Box::new(els),
        })
    }

    /// Parametry domknięcia w nawiasach: (a, b: Int, c: i64).
    pub fn parse_closure_params(&mut self) -> Result<Vec<(String, Option<Type>)>, Error> {
        self.expect_sym("(")?;
        let mut params = Vec::new();
        if !self.is_sym(")") {
            loop {
                // C++: typ nazwa (też long long / std::string);
                // Rust/Kotlin/JS: nazwa [: typ]
                let first = self.ident()?;
                if matches!(self.lang, Language::C | Language::Cpp)
                    && (matches!(self.cur().tok, Tok::Ident(_)) || self.is_sym("::"))
                {
                    let mut type_words = vec![first];
                    while self.is_sym("::") && matches!(self.peek(1).tok, Tok::Ident(_)) {
                        self.bump();
                        type_words.push(self.ident()?);
                    }
                    // kolejne słowa typu, dopóki za nimi jest jeszcze nazwa
                    while matches!(self.cur().tok, Tok::Ident(_))
                        && matches!(self.peek(1).tok, Tok::Ident(_))
                    {
                        type_words.push(self.ident()?);
                    }
                    self.eat_sym("*");
                    self.eat_sym("&");
                    let pname = self.ident()?;
                    let ty = Some(match type_words.join("::").as_str() {
                        "std::string" | "string" => Type::Str,
                        "double" | "float" => Type::Float,
                        "bool" => Type::Bool,
                        "auto" => Type::Unknown,
                        other => {
                            type_from_name_or_named(other.rsplit("::").next().unwrap_or(other))
                        }
                    });
                    params.push((pname, ty));
                } else if self.eat_sym(":") {
                    self.eat_sym("&");
                    self.eat_ident("mut");
                    let t = self.ident()?;
                    params.push((first, Some(type_from_name_or_named(&t))));
                } else {
                    params.push((first, None));
                }
                if !self.eat_sym(",") {
                    break;
                }
                if self.is_sym(")") {
                    break;
                }
            }
        }
        self.expect_sym(")")?;
        Ok(params)
    }

    fn js_arrow_body(&mut self, params: &[(String, Option<Type>)]) -> Result<Vec<Stmt>, Error> {
        self.enter()?;
        let result = if self.is_sym("{") {
            let names: Vec<String> = params.iter().map(|(n, _)| n.clone()).collect();
            self.brace_block(&names)
        } else {
            Ok(vec![Stmt::Return(Some(self.expr()?))])
        };
        self.leave();
        result
    }

    /// Czy '(' zaczyna listę parametrów strzałki JS: skan do
    /// pasującego ')' i sprawdzenie '=>' za nim.
    fn js_arrow_ahead(&self) -> bool {
        let mut depth = 0usize;
        let mut i = self.pos;
        while i < self.tokens.len() {
            match &self.tokens[i].tok {
                Tok::Sym(s) if s == "(" => depth += 1,
                Tok::Sym(s) if s == ")" => {
                    depth -= 1;
                    if depth == 0 {
                        return matches!(
                            self.tokens.get(i + 1).map(|t| &t.tok),
                            Some(Tok::Sym(s)) if s == "=>"
                        );
                    }
                }
                Tok::Newline | Tok::Eof => return false,
                _ => {}
            }
            i += 1;
        }
        false
    }

    fn parse_js_arrow_paren(&mut self) -> Result<Expr, Error> {
        let params = self.parse_closure_params()?;
        self.expect_sym("=>")?;
        let body = self.js_arrow_body(&params)?;
        Ok(Expr::Lambda { params, body })
    }

    fn parse_python_lambda(&mut self) -> Result<Expr, Error> {
        // lambda [a, b]: wyrażenie
        let mut params = Vec::new();
        if !self.is_sym(":") {
            loop {
                let param = self.ident()?;
                if self.eat_sym("=") {
                    return Err(self.err("unsupported: default lambda parameter value"));
                }
                params.push((param, None));
                if !self.eat_sym(",") {
                    break;
                }
            }
        }
        self.expect_sym(":")?;
        self.enter()?;
        let result = self.expr();
        self.leave();
        Ok(Expr::Lambda {
            params,
            body: vec![Stmt::Return(Some(result?))],
        })
    }

    fn parse_rust_closure(&mut self) -> Result<Expr, Error> {
        // |a, b: i64| wyrażenie / |a| { ... } / || wyrażenie
        let mut params = Vec::new();
        if self.eat_sym("||") {
            // bez parametrów
        } else {
            self.expect_sym("|")?;
            if !self.is_sym("|") {
                loop {
                    self.eat_ident("mut");
                    let param = self.ident()?;
                    let ty = if self.eat_sym(":") {
                        self.eat_sym("&");
                        self.eat_ident("mut");
                        let t = self.ident()?;
                        Some(type_from_name_or_named(&t))
                    } else {
                        None
                    };
                    params.push((param, ty));
                    if !self.eat_sym(",") {
                        break;
                    }
                }
            }
            self.expect_sym("|")?;
        }
        // typ zwracany |x| -> i64 { ... }
        if self.eat_sym("->") {
            let _ = self.ident()?;
        }
        self.enter()?;
        let result = if self.is_sym("{") {
            let names: Vec<String> = params.iter().map(|(n, _)| n.clone()).collect();
            self.brace_block(&names)
        } else {
            Ok(vec![Stmt::Return(Some(self.expr()?))])
        };
        self.leave();
        Ok(Expr::Lambda {
            params,
            body: result?,
        })
    }

    fn parse_ruby_stabby(&mut self) -> Result<Expr, Error> {
        // ->(a, b) { ... } / -> { ... } / ->(a) do ... end
        self.expect_sym("->")?;
        let params = if self.is_sym("(") {
            self.parse_closure_params()?
        } else {
            Vec::new()
        };
        self.enter()?;
        let result = self.ruby_block();
        self.leave();
        let (block_params, body) = result?;
        let params = if params.is_empty() {
            block_params
        } else {
            params
        };
        Ok(Expr::Lambda {
            params,
            body: implicit_return(body),
        })
    }

    /// Czy '[' zaczyna lambdę C++: [capture] (params) ...
    fn cpp_lambda_ahead(&self) -> bool {
        let mut i = self.pos + 1;
        while i < self.tokens.len() {
            match &self.tokens[i].tok {
                Tok::Sym(s) if s == "]" => {
                    return matches!(
                        self.tokens.get(i + 1).map(|t| &t.tok),
                        Some(Tok::Sym(s)) if s == "("
                    );
                }
                Tok::Newline | Tok::Eof => return false,
                _ => i += 1,
            }
        }
        false
    }

    fn parse_cpp_lambda(&mut self) -> Result<Expr, Error> {
        // [capture] (params) [-> typ] { ... } — capture ignorowane:
        // IR przechwytuje przez referencję (limit w README).
        self.expect_sym("[")?;
        while !self.is_sym("]") && !self.at_eof() {
            self.bump();
        }
        self.expect_sym("]")?;
        let params = self.parse_closure_params()?;
        if self.eat_sym("->") {
            let _ = self.ident()?;
        }
        let names: Vec<String> = params.iter().map(|(n, _)| n.clone()).collect();
        self.enter()?;
        let body = self.brace_block(&names);
        self.leave();
        Ok(Expr::Lambda {
            params,
            body: body?,
        })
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
        _ => {
            return Err(Error::at(
                line,
                "unsupported: format! without string literal",
            ))
        }
    };
    let values: Vec<Expr> = iter.collect();
    interp_from_format(&fmt, values, line)
}

/// printf-style: "tekst %d i %s\n" + wartości -> (Interp, czy newline na końcu)
pub fn interp_from_printf(
    fmt: &str,
    values: Vec<Expr>,
    line: usize,
) -> Result<(Expr, bool), Error> {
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
            return Err(Error::at(
                line,
                &format!("unsupported: printf specifier %{spec}"),
            ));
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
        "i64" | "i32" | "i16" | "i8" | "u64" | "u32" | "u16" | "u8" | "isize" | "usize" | "int"
        | "long" | "short" | "Int" | "Long" | "Short" | "Byte" => Type::Int,
        "f64" | "f32" | "double" | "float" | "Double" | "Float" => Type::Float,
        "String" | "str" | "char" => Type::Str,
        "bool" | "Boolean" => Type::Bool,
        "void" | "Unit" | "()" => Type::Void,
        "list" | "List" | "Vec" | "Array" => Type::list_of(Type::Unknown),
        "dict" | "Dict" | "Map" | "HashMap" => {
            Type::Dict(Box::new(Type::Str), Box::new(Type::Unknown))
        }
        _ => return None,
    })
}

/// Typ z adnotacji: znany typ prosty albo nazwa klasy (Named).
pub fn type_from_name_or_named(name: &str) -> Type {
    type_from_name(name).unwrap_or_else(|| Type::Named(name.to_string()))
}

/// Nazwa metody źródłowej -> kanoniczna nazwa metody IR (stdlib),
/// albo None dla metody użytkownika. Nazwy z tej listy są
/// zarezerwowane: metoda klasy o tej nazwie jest traktowana
/// jako stdlib (limit w README).
pub fn canonical_method(name: &str) -> Option<&'static str> {
    Some(match name {
        "upper" | "toUpperCase" | "upcase" | "uppercase" => "upper",
        "lower" | "toLowerCase" | "downcase" | "lowercase" => "lower",
        "strip" | "trim" => "trim",
        "split" => "split",
        "join" => "join",
        "replace" => "replace",
        "contains" | "includes" | "include" | "include?" => "contains",
        "starts_with" | "startsWith" | "start_with" | "start_with?" => "starts_with",
        "ends_with" | "endsWith" | "end_with" | "end_with?" => "ends_with",
        "append" | "push" | "add" | "push_back" => "append",
        "pop" => "pop",
        "len" | "length" | "size" | "count" => "len",
        "keys" => "keys",
        "values" => "values",
        "sort" | "sorted" => "sort",
        "reverse" | "reversed" => "reverse",
        "map" | "collect" => "map",
        "filter" | "select" => "filter",
        "sum" => "sum",
        "min" => "min",
        "max" => "max",
        "first" => "first",
        "last" => "last",
        "index_of" | "indexOf" | "index" | "find_index" => "index_of",
        "insert" => "insert",
        "remove_at" | "delete_at" | "removeAt" => "remove_at",
        "slice" | "substring" | "substr" => "slice",
        "capitalize" => "capitalize",
        "title" => "title",
        "is_empty" | "isEmpty" | "empty" | "empty?" => "is_empty",
        "get" => "get",
        "has_key" | "hasKey" | "contains_key" | "containsKey" | "key" | "key?" => "has_key",
        "repeat" => "repeat",
        "any" | "some" | "any?" => "any",
        "all" | "every" | "all?" => "all",
        "each" | "forEach" => "each",
        "find" | "detect" => "find",
        "count_of" => "count_of",
        "abs" => "abs",
        "reduce" | "fold" => "reduce",
        _ => return None,
    })
}

/// Czy liczba argumentów pasuje do metody stdlib; inaczej to
/// metoda użytkownika o tej samej nazwie (np. c.get() bez argumentów).
pub fn stdlib_arity_ok(canon: &str, argc: usize) -> bool {
    match canon {
        "upper" | "lower" | "trim" | "len" | "keys" | "values" | "sort" | "reverse" | "sum"
        | "min" | "max" | "first" | "last" | "capitalize" | "title" | "is_empty" | "abs" => {
            argc == 0
        }
        "split" | "pop" | "any" | "all" => argc <= 1,
        "join" | "contains" | "starts_with" | "ends_with" | "append" | "index_of" | "remove_at"
        | "has_key" | "repeat" | "count_of" | "map" | "filter" | "find" | "each" => argc == 1,
        "replace" | "insert" | "slice" => argc == 2,
        "get" => (1..=2).contains(&argc),
        "reduce" => (1..=2).contains(&argc),
        _ => true,
    }
}

/// Ostatnie wyrażenie bloku jako wartość zwracana (Ruby/Kotlin lambda).
pub fn implicit_return(mut body: Vec<Stmt>) -> Vec<Stmt> {
    if let Some(Stmt::ExprStmt(e)) = body.last().cloned() {
        let n = body.len();
        body[n - 1] = Stmt::Return(Some(e));
    }
    body
}

/// Przemianowanie parametru self o innej nazwie na kanoniczne "self".
pub fn rename_var_stmts(stmts: &mut [Stmt], from: &str, to: &str) {
    fn expr(e: &mut Expr, from: &str, to: &str) {
        match e {
            Expr::Var(name) if name == from => *name = to.to_string(),
            Expr::Bin(l, _, r) => {
                expr(l, from, to);
                expr(r, from, to);
            }
            Expr::Unary(_, inner) | Expr::Field(inner, _) => expr(inner, from, to),
            Expr::Call(_, args) | Expr::New(_, args) => {
                for a in args {
                    expr(a, from, to);
                }
            }
            Expr::CallExpr(f, args) => {
                expr(f, from, to);
                for a in args {
                    expr(a, from, to);
                }
            }
            Expr::Method(obj, _, args) | Expr::MethodCall(obj, _, args) => {
                expr(obj, from, to);
                for a in args {
                    expr(a, from, to);
                }
            }
            Expr::Index(obj, idx) => {
                expr(obj, from, to);
                expr(idx, from, to);
            }
            Expr::List(items) => {
                for i in items {
                    expr(i, from, to);
                }
            }
            Expr::Dict(pairs) => {
                for (k, v) in pairs {
                    expr(k, from, to);
                    expr(v, from, to);
                }
            }
            Expr::Interp(parts) => {
                for part in parts {
                    if let Part::Expr(inner) = part {
                        expr(inner, from, to);
                    }
                }
            }
            Expr::Lambda { params, body } => {
                if !params.iter().any(|(n, _)| n == from) {
                    rename_var_stmts(body, from, to);
                }
            }
            Expr::Range { start, end, step } => {
                expr(start, from, to);
                expr(end, from, to);
                if let Some(step) = step {
                    expr(step, from, to);
                }
            }
            Expr::IfExpr { cond, then, els } => {
                expr(cond, from, to);
                expr(then, from, to);
                expr(els, from, to);
            }
            _ => {}
        }
    }
    for stmt in stmts {
        match stmt {
            Stmt::Let { value, .. } | Stmt::Assign { value, .. } => expr(value, from, to),
            Stmt::Print { args, .. } => {
                for a in args {
                    expr(a, from, to);
                }
            }
            Stmt::If { cond, then, els } => {
                expr(cond, from, to);
                rename_var_stmts(then, from, to);
                rename_var_stmts(els, from, to);
            }
            Stmt::While { cond, body } => {
                expr(cond, from, to);
                rename_var_stmts(body, from, to);
            }
            Stmt::ForRange {
                start,
                end,
                step,
                body,
                ..
            } => {
                expr(start, from, to);
                expr(end, from, to);
                if let Some(step) = step {
                    expr(step, from, to);
                }
                rename_var_stmts(body, from, to);
            }
            Stmt::ForEach { iter, body, .. } => {
                expr(iter, from, to);
                rename_var_stmts(body, from, to);
            }
            Stmt::Return(Some(e)) | Stmt::ExprStmt(e) | Stmt::Throw(e) => expr(e, from, to),
            Stmt::Try {
                body,
                handler,
                finally,
                ..
            } => {
                rename_var_stmts(body, from, to);
                rename_var_stmts(handler, from, to);
                rename_var_stmts(finally, from, to);
            }
            Stmt::SetIndex {
                target,
                index,
                value,
                ..
            } => {
                expr(target, from, to);
                expr(index, from, to);
                expr(value, from, to);
            }
            Stmt::SetField { target, value, .. } => {
                expr(target, from, to);
                expr(value, from, to);
            }
            _ => {}
        }
    }
}

/// Pola używane przez self w ciałach klasy (kolejność pierwszego użycia).
pub fn infer_fields(class: &mut Class) {
    fn expr(e: &Expr, out: &mut Vec<String>) {
        match e {
            Expr::Field(obj, field) => {
                if matches!(&**obj, Expr::Var(n) if n == "self") && !out.contains(field) {
                    out.push(field.clone());
                }
                expr(obj, out);
            }
            Expr::Bin(l, _, r) => {
                expr(l, out);
                expr(r, out);
            }
            Expr::Unary(_, inner) => expr(inner, out),
            Expr::Call(_, args) | Expr::New(_, args) => {
                for a in args {
                    expr(a, out);
                }
            }
            Expr::CallExpr(f, args) => {
                expr(f, out);
                for a in args {
                    expr(a, out);
                }
            }
            Expr::Method(obj, _, args) | Expr::MethodCall(obj, _, args) => {
                expr(obj, out);
                for a in args {
                    expr(a, out);
                }
            }
            Expr::Index(obj, idx) => {
                expr(obj, out);
                expr(idx, out);
            }
            Expr::List(items) => {
                for i in items {
                    expr(i, out);
                }
            }
            Expr::Dict(pairs) => {
                for (k, v) in pairs {
                    expr(k, out);
                    expr(v, out);
                }
            }
            Expr::Interp(parts) => {
                for part in parts {
                    if let Part::Expr(inner) = part {
                        expr(inner, out);
                    }
                }
            }
            Expr::Lambda { body, .. } => stmts(body, out),
            Expr::Range { start, end, step } => {
                expr(start, out);
                expr(end, out);
                if let Some(step) = step {
                    expr(step, out);
                }
            }
            Expr::IfExpr { cond, then, els } => {
                expr(cond, out);
                expr(then, out);
                expr(els, out);
            }
            _ => {}
        }
    }
    fn stmts(list: &[Stmt], out: &mut Vec<String>) {
        for stmt in list {
            match stmt {
                Stmt::Let { value, .. } | Stmt::Assign { value, .. } => expr(value, out),
                Stmt::Print { args, .. } => {
                    for a in args {
                        expr(a, out);
                    }
                }
                Stmt::If { cond, then, els } => {
                    expr(cond, out);
                    stmts(then, out);
                    stmts(els, out);
                }
                Stmt::While { cond, body } => {
                    expr(cond, out);
                    stmts(body, out);
                }
                Stmt::ForRange {
                    start,
                    end,
                    step,
                    body,
                    ..
                } => {
                    expr(start, out);
                    expr(end, out);
                    if let Some(step) = step {
                        expr(step, out);
                    }
                    stmts(body, out);
                }
                Stmt::ForEach { iter, body, .. } => {
                    expr(iter, out);
                    stmts(body, out);
                }
                Stmt::Return(Some(e)) | Stmt::ExprStmt(e) | Stmt::Throw(e) => expr(e, out),
                Stmt::Try {
                    body,
                    handler,
                    finally,
                    ..
                } => {
                    stmts(body, out);
                    stmts(handler, out);
                    stmts(finally, out);
                }
                Stmt::SetIndex {
                    target,
                    index,
                    value,
                    ..
                } => {
                    expr(target, out);
                    expr(index, out);
                    expr(value, out);
                }
                Stmt::SetField {
                    target,
                    field,
                    value,
                    ..
                } => {
                    if matches!(target, Expr::Var(n) if n == "self") && !out.contains(field) {
                        out.push(field.clone());
                    }
                    expr(target, out);
                    expr(value, out);
                }
                _ => {}
            }
        }
    }
    let mut found: Vec<String> = Vec::new();
    if let Some(ctor) = &class.ctor {
        stmts(&ctor.body, &mut found);
    }
    for m in &class.methods {
        stmts(&m.body, &mut found);
    }
    for name in found {
        if !class.fields.iter().any(|f| f.name == name) {
            class.fields.push(crate::ir::Field {
                name,
                ty: None,
                default: None,
            });
        }
    }
}

/// Normalizacja ciała klasy: gołe nazwy pól/metod (Kotlin, C++, Ruby)
/// na Field(self, ...) / MethodCall(self, ...), z pominięciem
/// parametrów i zmiennych lokalnych przesłaniających pola.
pub fn normalize_class(class: &mut Class, bare_fields: bool, bare_methods: bool) {
    let fields: HashSet<String> = class.fields.iter().map(|f| f.name.clone()).collect();
    let methods: HashSet<String> = class.methods.iter().map(|m| m.name.clone()).collect();
    // parametry każdego ciała osobno: przetwarzamy po kolei
    let mut param_sets: Vec<HashSet<String>> = Vec::new();
    if let Some(ctor) = &class.ctor {
        param_sets.push(ctor.params.iter().map(|(n, _)| n.clone()).collect());
    }
    for m in &class.methods {
        if !m.is_static {
            param_sets.push(m.params.iter().map(|(n, _)| n.clone()).collect());
        }
    }
    let mut bodies: Vec<&mut Vec<Stmt>> = Vec::new();
    if let Some(ctor) = &mut class.ctor {
        bodies.push(&mut ctor.body);
    }
    for m in &mut class.methods {
        if !m.is_static {
            bodies.push(&mut m.body);
        }
    }
    for (body, params) in bodies.into_iter().zip(param_sets) {
        let mut locals = params;
        normalize_stmts(
            body,
            &fields,
            &methods,
            bare_fields,
            bare_methods,
            &mut locals,
        );
    }
}

fn normalize_stmts(
    stmts: &mut [Stmt],
    fields: &HashSet<String>,
    methods: &HashSet<String>,
    bare_fields: bool,
    bare_methods: bool,
    locals: &mut HashSet<String>,
) {
    for stmt in stmts.iter_mut() {
        match stmt {
            Stmt::Let { name, value, .. } => {
                normalize_expr(value, fields, methods, bare_fields, bare_methods, locals);
                if bare_fields && fields.contains(name) && !locals.contains(name) {
                    let value = std::mem::replace(value, Expr::Int("0".into()));
                    *stmt = Stmt::SetField {
                        target: Expr::Var("self".into()),
                        field: name.clone(),
                        op: None,
                        value,
                    };
                } else {
                    locals.insert(name.clone());
                }
            }
            Stmt::Assign { name, op, value } => {
                normalize_expr(value, fields, methods, bare_fields, bare_methods, locals);
                if bare_fields && fields.contains(name) && !locals.contains(name) {
                    let value = std::mem::replace(value, Expr::Int("0".into()));
                    *stmt = Stmt::SetField {
                        target: Expr::Var("self".into()),
                        field: name.clone(),
                        op: op.take(),
                        value,
                    };
                }
            }
            Stmt::Print { args, .. } => {
                for a in args {
                    normalize_expr(a, fields, methods, bare_fields, bare_methods, locals);
                }
            }
            Stmt::If { cond, then, els } => {
                normalize_expr(cond, fields, methods, bare_fields, bare_methods, locals);
                normalize_stmts(then, fields, methods, bare_fields, bare_methods, locals);
                normalize_stmts(els, fields, methods, bare_fields, bare_methods, locals);
            }
            Stmt::While { cond, body } => {
                normalize_expr(cond, fields, methods, bare_fields, bare_methods, locals);
                normalize_stmts(body, fields, methods, bare_fields, bare_methods, locals);
            }
            Stmt::ForRange {
                var,
                start,
                end,
                step,
                body,
            } => {
                normalize_expr(start, fields, methods, bare_fields, bare_methods, locals);
                normalize_expr(end, fields, methods, bare_fields, bare_methods, locals);
                if let Some(step) = step {
                    normalize_expr(step, fields, methods, bare_fields, bare_methods, locals);
                }
                let mut inner = locals.clone();
                inner.insert(var.clone());
                normalize_stmts(body, fields, methods, bare_fields, bare_methods, &mut inner);
            }
            Stmt::ForEach { var, iter, body } => {
                normalize_expr(iter, fields, methods, bare_fields, bare_methods, locals);
                let mut inner = locals.clone();
                inner.insert(var.clone());
                normalize_stmts(body, fields, methods, bare_fields, bare_methods, &mut inner);
            }
            Stmt::Return(Some(e)) | Stmt::ExprStmt(e) | Stmt::Throw(e) => {
                normalize_expr(e, fields, methods, bare_fields, bare_methods, locals)
            }
            Stmt::Try {
                body,
                handler,
                finally,
                ..
            } => {
                normalize_stmts(body, fields, methods, bare_fields, bare_methods, locals);
                normalize_stmts(handler, fields, methods, bare_fields, bare_methods, locals);
                normalize_stmts(finally, fields, methods, bare_fields, bare_methods, locals);
            }
            Stmt::SetIndex {
                target,
                index,
                value,
                ..
            } => {
                normalize_expr(target, fields, methods, bare_fields, bare_methods, locals);
                normalize_expr(index, fields, methods, bare_fields, bare_methods, locals);
                normalize_expr(value, fields, methods, bare_fields, bare_methods, locals);
            }
            Stmt::SetField { target, value, .. } => {
                normalize_expr(target, fields, methods, bare_fields, bare_methods, locals);
                normalize_expr(value, fields, methods, bare_fields, bare_methods, locals);
            }
            _ => {}
        }
    }
}

fn normalize_expr(
    e: &mut Expr,
    fields: &HashSet<String>,
    methods: &HashSet<String>,
    bare_fields: bool,
    bare_methods: bool,
    locals: &HashSet<String>,
) {
    match e {
        Expr::Var(name) => {
            if bare_fields && fields.contains(name) && !locals.contains(name) {
                *e = Expr::Field(Box::new(Expr::Var("self".into())), name.clone());
            }
        }
        Expr::Call(name, args) => {
            for a in args.iter_mut() {
                normalize_expr(a, fields, methods, bare_fields, bare_methods, locals);
            }
            if bare_methods && methods.contains(name) && !locals.contains(name) {
                let name = name.clone();
                let args = std::mem::take(args);
                *e = Expr::MethodCall(Box::new(Expr::Var("self".into())), name, args);
            }
        }
        Expr::Bin(l, _, r) => {
            normalize_expr(l, fields, methods, bare_fields, bare_methods, locals);
            normalize_expr(r, fields, methods, bare_fields, bare_methods, locals);
        }
        Expr::Unary(_, inner) | Expr::Field(inner, _) => {
            normalize_expr(inner, fields, methods, bare_fields, bare_methods, locals)
        }
        Expr::Interp(parts) => {
            for part in parts {
                if let Part::Expr(inner) = part {
                    normalize_expr(inner, fields, methods, bare_fields, bare_methods, locals);
                }
            }
        }
        Expr::List(items) => {
            for i in items {
                normalize_expr(i, fields, methods, bare_fields, bare_methods, locals);
            }
        }
        Expr::Dict(pairs) => {
            for (k, v) in pairs {
                normalize_expr(k, fields, methods, bare_fields, bare_methods, locals);
                normalize_expr(v, fields, methods, bare_fields, bare_methods, locals);
            }
        }
        Expr::Index(obj, idx) => {
            normalize_expr(obj, fields, methods, bare_fields, bare_methods, locals);
            normalize_expr(idx, fields, methods, bare_fields, bare_methods, locals);
        }
        Expr::Method(obj, _, args) | Expr::MethodCall(obj, _, args) => {
            normalize_expr(obj, fields, methods, bare_fields, bare_methods, locals);
            for a in args {
                normalize_expr(a, fields, methods, bare_fields, bare_methods, locals);
            }
        }
        Expr::New(_, args) | Expr::CallExpr(_, args) => {
            for a in args {
                normalize_expr(a, fields, methods, bare_fields, bare_methods, locals);
            }
        }
        Expr::Lambda { params, body } => {
            let mut inner = locals.clone();
            for (n, _) in params {
                inner.insert(n.clone());
            }
            normalize_stmts(body, fields, methods, bare_fields, bare_methods, &mut inner);
        }
        Expr::Range { start, end, step } => {
            normalize_expr(start, fields, methods, bare_fields, bare_methods, locals);
            normalize_expr(end, fields, methods, bare_fields, bare_methods, locals);
            if let Some(step) = step {
                normalize_expr(step, fields, methods, bare_fields, bare_methods, locals);
            }
        }
        Expr::IfExpr { cond, then, els } => {
            normalize_expr(cond, fields, methods, bare_fields, bare_methods, locals);
            normalize_expr(then, fields, methods, bare_fields, bare_methods, locals);
            normalize_expr(els, fields, methods, bare_fields, bare_methods, locals);
        }
        _ => {}
    }
}

pub const UNSUPPORTED_KEYWORDS: &[&str] = &[
    "class",
    "struct",
    "enum",
    "interface",
    "trait",
    "impl",
    "import",
    "from",
    "require",
    "include",
    "using",
    "namespace",
    "package",
    "async",
    "await",
    "yield",
    "match",
    "switch",
    "throws",
    "delete",
    "public",
    "private",
    "protected",
    "static",
    "virtual",
    "template",
    "module",
    "extends",
    "implements",
    "object",
    "companion",
    "data",
    "sealed",
    "abstract",
    "final",
    "override",
    "suspend",
    "with",
    "del",
    "assert",
    "case",
    "when",
    "until",
    "unless",
    "elsif",
    "loop",
    "do",
    "goto",
    "typedef",
    "union",
    "extern",
    "volatile",
    "register",
    "sizeof",
    "typeof",
    "instanceof",
    "in",
    "of",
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

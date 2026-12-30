//! MOULD w Translations: frontend `.mould` -> IR (składnia nawiasów
//! kwadratowych, kształty `mould`, manifest i capability w źródle)
//! oraz backend IR -> `.mould`. Parser współdzielony z Programs/mould.

use crate::ir::{Class, Expr, Field, Function, Item, Part, Program, Stmt, Type};
use crate::{Error, Language};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Int(String),
    Float(String),
    Str(String),
    Sym(String),
    Comment(String),
    Eof,
}
#[derive(Debug, Clone)]
struct Token {
    tok: Tok,
    line: usize,
    col: usize,
}

fn lex(src: &str) -> Result<Vec<Token>, String> {
    let b: Vec<char> = src.chars().collect();
    let (mut i, mut line, mut col) = (0usize, 1usize, 1usize);
    let mut out = Vec::new();
    while i < b.len() {
        let c = b[i];
        if c == '\n' {
            i += 1;
            line += 1;
            col = 1;
            continue;
        }
        if c.is_whitespace() {
            i += 1;
            col += 1;
            continue;
        }
        if c == '#' || (c == '/' && b.get(i + 1) == Some(&'/')) {
            let start = i;
            while i < b.len() && b[i] != '\n' {
                i += 1;
                col += 1;
            }
            let text: String = b[start..i].iter().collect();
            out.push(Token {
                tok: Tok::Comment(text.trim_end().to_string()),
                line,
                col: col - (i - start),
            });
            continue;
        }
        let (l, cc) = (line, col);
        if c.is_alphabetic() || c == '_' {
            let s = i;
            while i < b.len() && (b[i].is_alphanumeric() || b[i] == '_') {
                i += 1;
                col += 1;
            }
            // Polskie znaki w nazwach transliterowane do ASCII
            // (łódź -> lodz), bo IR/Rust emitowany przyjmuje ASCII.
            let name: String = b[s..i]
                .iter()
                .map(|c| match c {
                    'ą' => 'a',
                    'ć' => 'c',
                    'ę' => 'e',
                    'ł' => 'l',
                    'ń' => 'n',
                    'ó' => 'o',
                    'ś' => 's',
                    'ź' | 'ż' => 'z',
                    'Ą' => 'A',
                    'Ć' => 'C',
                    'Ę' => 'E',
                    'Ł' => 'L',
                    'Ń' => 'N',
                    'Ó' => 'O',
                    'Ś' => 'S',
                    'Ź' | 'Ż' => 'Z',
                    other => *other,
                })
                .collect();
            if !name.is_ascii() {
                return Err(format!(
                    "line {l}:{cc}: identifier must be ASCII or Polish letters"
                ));
            }
            out.push(Token {
                tok: Tok::Ident(name),
                line: l,
                col: cc,
            });
        } else if c.is_ascii_digit() {
            let s = i;
            let mut fl = false;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == '_') {
                i += 1;
                col += 1;
            }
            if i < b.len() && b[i] == '.' && b.get(i + 1).is_some_and(|x| x.is_ascii_digit()) {
                fl = true;
                i += 1;
                col += 1;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                    col += 1;
                }
            }
            let text: String = b[s..i].iter().collect::<String>().replace('_', "");
            out.push(Token {
                tok: if fl { Tok::Float(text) } else { Tok::Int(text) },
                line: l,
                col: cc,
            });
        } else if c == '"' {
            i += 1;
            col += 1;
            let mut s = String::new();
            loop {
                if i >= b.len() {
                    return Err(format!("line {l}:{cc}: unterminated string"));
                }
                let ch = b[i];
                i += 1;
                col += 1;
                if ch == '"' {
                    break;
                }
                if ch == '\\' && i < b.len() {
                    let e = b[i];
                    i += 1;
                    col += 1;
                    s.push(match e {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        '"' => '"',
                        '\\' => '\\',
                        '0' => '\0',
                        other => other,
                    });
                } else {
                    if ch == '\n' {
                        line += 1;
                        col = 1;
                    }
                    s.push(ch);
                }
            }
            out.push(Token {
                tok: Tok::Str(s),
                line: l,
                col: cc,
            });
        } else {
            let two: String = b[i..(i + 2).min(b.len())].iter().collect();
            if [
                "->", "=>", "==", "!=", "<=", ">=", "&&", "||", "+=", "-=", "*=", "/=", "..",
            ]
            .contains(&two.as_str())
            {
                i += 2;
                col += 2;
                out.push(Token {
                    tok: Tok::Sym(two),
                    line: l,
                    col: cc,
                });
            } else if "{}()[],:;.=<>+-*/%!|?@".contains(c) {
                i += 1;
                col += 1;
                out.push(Token {
                    tok: Tok::Sym(c.to_string()),
                    line: l,
                    col: cc,
                });
            } else {
                return Err(format!("line {l}:{cc}: unexpected character '{c}'"));
            }
        }
        if out.len() > 200_000 {
            return Err("source too large: token limit".into());
        }
    }
    out.push(Token {
        tok: Tok::Eof,
        line,
        col,
    });
    Ok(out)
}

/// Informacje ze źródła MOULD: manifest .rdza wbudowany w kod,
/// zadeklarowane capability i kształty mould.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SourceInfo {
    pub manifest_name: Option<String>,
    pub manifest_version: Option<String>,
    pub capabilities: Vec<String>,
    pub shapes: Vec<String>,
}

struct Parser {
    toks: Vec<Token>,
    pos: usize,
    classes: HashSet<String>,
    callables: HashSet<String>,
    depth: usize,
    expr_depth: usize,
    info: SourceInfo,
    shape_fields: ShapeFields,
}
impl Parser {
    fn cur(&self) -> &Token {
        &self.toks[self.pos.min(self.toks.len() - 1)]
    }
    fn peek(&self, n: usize) -> &Token {
        &self.toks[(self.pos + n).min(self.toks.len() - 1)]
    }
    fn bump(&mut self) -> Token {
        let t = self.cur().clone();
        if self.pos < self.toks.len() - 1 {
            self.pos += 1;
        }
        t
    }
    fn err(&self, m: &str) -> String {
        format!("line {}:{}: {}", self.cur().line, self.cur().col, m)
    }
    fn is_sym(&self, s: &str) -> bool {
        matches!(&self.cur().tok, Tok::Sym(x) if x == s)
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
            Err(self.err(&format!("expected '{s}'")))
        }
    }
    /// Nawiasy MOULD to kwadratowe: fn main[] { }, print[x].
    /// Stara forma okrągła () jest przyjmowana, formatter ją zamienia.
    fn open_bracket(&mut self) -> Result<&'static str, String> {
        if self.eat_sym("[") {
            Ok("]")
        } else if self.eat_sym("(") {
            Ok(")")
        } else {
            Err(self.err("expected '['"))
        }
    }
    fn is_open_bracket(&self) -> bool {
        self.is_sym("[") || self.is_sym("(")
    }
    fn is_ident(&self, s: &str) -> bool {
        matches!(&self.cur().tok, Tok::Ident(x) if x == s)
    }
    fn eat_ident(&mut self, s: &str) -> bool {
        if self.is_ident(s) {
            self.bump();
            true
        } else {
            false
        }
    }
    fn ident(&mut self) -> Result<String, String> {
        const RESERVED: &[&str] = &[
            "fn",
            "class",
            "mould",
            "manifest",
            "capabilities",
            "let",
            "var",
            "mut",
            "if",
            "else",
            "while",
            "for",
            "in",
            "return",
            "break",
            "continue",
            "try",
            "catch",
            "finally",
            "throw",
            "raise",
            "static",
            "true",
            "false",
            "and",
            "or",
            "not",
        ];
        let token = self.bump();
        match token.tok {
            Tok::Ident(s) if RESERVED.contains(&s.as_str()) => Err(format!(
                "line {}:{}: '{s}' is a reserved keyword",
                token.line, token.col
            )),
            Tok::Ident(s) => Ok(s),
            _ => Err(format!(
                "line {}:{}: expected identifier",
                token.line, token.col
            )),
        }
    }
    fn semi(&mut self) {
        while self.eat_sym(";") {}
    }
    fn add_capability(&mut self, capability: String) -> Result<(), String> {
        const KNOWN: &[&str] = &["fs_read", "fs_write", "exec", "network", "env"];
        if !KNOWN.contains(&capability.as_str()) {
            return Err(self.err(&format!(
                "unknown capability '{capability}' (known: {})",
                KNOWN.join(", ")
            )));
        }
        if !self.info.capabilities.contains(&capability) {
            self.info.capabilities.push(capability);
        }
        Ok(())
    }

    fn parse_program(&mut self) -> Result<Program, String> {
        // Pre-scan class names for constructor recognition.
        for w in self.toks.windows(2) {
            if matches!(&w[0].tok, Tok::Ident(x) if x == "class" || x == "mould") {
                if let Tok::Ident(n) = &w[1].tok {
                    self.classes.insert(n.clone());
                    self.callables.insert(n.clone());
                }
            }
            if matches!(&w[0].tok, Tok::Ident(x) if x == "fn") {
                if let Tok::Ident(n) = &w[1].tok {
                    self.callables.insert(n.clone());
                }
            }
        }
        // Zmienne z domknięciem: let f = |v| ... -> f[21] to wywołanie,
        // nie indeksowanie.
        for w in self.toks.windows(4) {
            if matches!(&w[0].tok, Tok::Ident(x) if x == "let" || x == "var")
                && matches!(&w[2].tok, Tok::Sym(x) if x == "=")
                && matches!(&w[3].tok, Tok::Sym(x) if x == "|")
            {
                if let Tok::Ident(n) = &w[1].tok {
                    self.callables.insert(n.clone());
                }
            }
        }
        for name in [
            "print",
            "len",
            "abs",
            "sqrt",
            "floor",
            "ceil",
            "round",
            "pow",
            "min",
            "max",
            "int",
            "float",
            "str",
            "range",
            "sin",
            "cos",
            "tan",
            "log",
            "exp",
            "read_file",
            "write_file",
            "exec_cmd",
            "net_fetch",
            "env_get",
        ] {
            self.callables.insert(name.to_string());
        }
        let mut items = Vec::new();
        while !matches!(self.cur().tok, Tok::Eof) {
            self.semi();
            if matches!(self.cur().tok, Tok::Eof) {
                break;
            }
            if self.is_ident("manifest") {
                self.parse_manifest()?;
            } else if self.is_ident("capabilities") {
                self.bump();
                loop {
                    let c = self.ident()?;
                    self.add_capability(c)?;
                    if !self.eat_sym(",") {
                        break;
                    }
                }
                self.semi();
            } else if self.is_sym("@") {
                // @capability[fs_read] / @permission[network] przed fn/class
                self.bump();
                let kind = self.ident()?;
                if kind != "capability" && kind != "permission" {
                    return Err(self.err("expected @capability[...] or @permission[...]"));
                }
                let close = self.open_bracket()?;
                loop {
                    let c = self.ident()?;
                    self.add_capability(c)?;
                    if !self.eat_sym(",") {
                        break;
                    }
                }
                self.expect_sym(close)?;
            } else if self.is_ident("fn") {
                items.push(Item::Function(self.parse_fn(false)?));
            } else if self.is_ident("class") || self.is_ident("mould") {
                items.push(Item::Class(self.parse_class()?));
            } else {
                items.push(Item::Stmt(self.parse_stmt()?));
            }
        }
        Ok(Program { items })
    }

    /// manifest { name = "app"; version = "0.1.0"; permissions = [fs_read] }
    /// Manifest .rdza jako część źródła MOULD.
    fn parse_manifest(&mut self) -> Result<(), String> {
        self.bump(); // manifest
        self.expect_sym("{")?;
        while !self.eat_sym("}") {
            self.semi();
            if self.is_sym("}") {
                continue;
            }
            let key = self.ident()?;
            self.expect_sym("=")?;
            // Czysta forma bez nawiasów: permissions = fs_read, exec
            // (stara forma permissions = [fs_read] dalej działa).
            if (key == "permissions" || key == "capabilities")
                && matches!(&self.cur().tok, Tok::Ident(_))
            {
                loop {
                    let capability = self.ident()?;
                    self.add_capability(capability)?;
                    if !self.eat_sym(",") {
                        break;
                    }
                }
                self.semi();
                continue;
            }
            match self.bump().tok {
                Tok::Str(v) => {
                    if key == "name" {
                        self.info.manifest_name = Some(v.clone());
                    }
                    if key == "version" {
                        self.info.manifest_version = Some(v.clone());
                    }
                }
                Tok::Sym(ref x) if x == "[" => {
                    while !self.eat_sym("]") {
                        match self.bump().tok {
                            Tok::Ident(c) | Tok::Str(c) => {
                                if key == "permissions" || key == "capabilities" {
                                    self.add_capability(c)?;
                                }
                            }
                            Tok::Sym(ref y) if y == "," => {}
                            _ => return Err(self.err("manifest: expected list item")),
                        }
                    }
                }
                Tok::Ident(_) | Tok::Int(_) | Tok::Float(_) => {}
                _ => return Err(self.err("manifest: expected value")),
            }
            self.semi();
        }
        Ok(())
    }
    fn parse_type(&mut self) -> Result<Type, String> {
        let name = self.ident()?;
        Ok(match name.as_str() {
            "int" | "i64" => Type::Int,
            "float" | "f64" => Type::Float,
            "bool" => Type::Bool,
            "string" | "str" => Type::Str,
            "void" | "unit" => Type::Void,
            "list" => {
                self.expect_sym("[")?;
                let t = self.parse_type()?;
                self.expect_sym("]")?;
                Type::list_of(t)
            }
            "dict" | "map" => {
                self.expect_sym("[")?;
                let k = self.parse_type()?;
                self.expect_sym(",")?;
                let v = self.parse_type()?;
                self.expect_sym("]")?;
                Type::Dict(Box::new(k), Box::new(v))
            }
            _ => Type::Named(name),
        })
    }
    fn opt_type(&mut self) -> Result<Option<Type>, String> {
        if self.eat_sym(":") {
            Ok(Some(self.parse_type()?))
        } else {
            Ok(None)
        }
    }
    fn params(&mut self) -> Result<Vec<(String, Option<Type>)>, String> {
        let close = self.open_bracket()?;
        let mut out = Vec::new();
        if !self.is_sym(close) {
            loop {
                let name = self.ident()?;
                if name != "self" {
                    let ty = self.opt_type()?;
                    out.push((name, ty));
                }
                if !self.eat_sym(",") {
                    break;
                }
            }
        }
        self.expect_sym(close)?;
        Ok(out)
    }
    fn parse_fn(&mut self, is_static: bool) -> Result<Function, String> {
        self.bump(); // fn
        let name = self.ident()?;
        let params = self.params()?;
        let ret = if self.eat_sym("->") {
            Some(self.parse_type()?)
        } else {
            None
        };
        let body = self.block()?;
        let mut f = Function::new(name, params, ret, body);
        f.is_static = is_static;
        Ok(f)
    }
    fn parse_class(&mut self) -> Result<Class, String> {
        let is_mould = self.is_ident("mould");
        self.bump(); // class | mould
        let name = self.ident()?;
        self.expect_sym("{")?;
        let (mut fields, mut ctor, mut methods) = (Vec::new(), None, Vec::new());
        while !self.eat_sym("}") {
            self.semi();
            if self.is_sym("}") {
                continue;
            }
            let is_static = self.eat_ident("static");
            if self.is_ident("fn") {
                let f = self.parse_fn(is_static)?;
                if f.name == "new" || f.name == "init" || f.name == name {
                    ctor = Some(Function::new(name.clone(), f.params, None, f.body));
                } else {
                    methods.push(f);
                }
            } else {
                let fname = self.ident()?;
                let ty = self.opt_type()?;
                let default = if self.eat_sym("=") {
                    Some(self.expr()?)
                } else {
                    None
                };
                fields.push(Field {
                    name: fname,
                    ty,
                    default,
                });
                self.semi();
            }
        }
        if is_mould {
            // Kształt mould: kompilator formuje konstruktor z pól,
            // w kolejności deklaracji, sprawdzany przy konstrukcji.
            self.info.shapes.push(name.clone());
            self.shape_fields.insert(
                name.clone(),
                fields
                    .iter()
                    .map(|f| (f.name.clone(), f.ty.clone()))
                    .collect(),
            );
            if ctor.is_none() {
                let params: Vec<(String, Option<Type>)> = fields
                    .iter()
                    .map(|f| (f.name.clone(), f.ty.clone()))
                    .collect();
                let body: Vec<Stmt> = fields
                    .iter()
                    .map(|f| Stmt::SetField {
                        target: Expr::Var("self".into()),
                        field: f.name.clone(),
                        op: None,
                        value: Expr::Var(f.name.clone()),
                    })
                    .collect();
                ctor = Some(Function::new(name.clone(), params, None, body));
            }
        }
        Ok(Class {
            name,
            fields,
            ctor,
            methods,
        })
    }
    fn block(&mut self) -> Result<Vec<Stmt>, String> {
        self.expect_sym("{")?;
        self.depth += 1;
        if self.depth > 64 {
            return Err(self.err("nesting too deep"));
        }
        let mut out = Vec::new();
        while !self.eat_sym("}") {
            if matches!(self.cur().tok, Tok::Eof) {
                return Err(self.err("unterminated block"));
            }
            self.semi();
            if self.is_sym("}") {
                continue;
            }
            out.push(self.parse_stmt()?);
        }
        self.depth -= 1;
        Ok(out)
    }
    fn parse_stmt(&mut self) -> Result<Stmt, String> {
        if self.eat_ident("let") || self.eat_ident("var") {
            let _mut = self.eat_ident("mut");
            let name = self.ident()?;
            let ty = self.opt_type()?;
            self.expect_sym("=")?;
            let value = self.expr()?;
            self.semi();
            return Ok(Stmt::Let { name, ty, value });
        }
        if self.eat_ident("return") {
            if self.eat_sym(";") || self.is_sym("}") {
                return Ok(Stmt::Return(None));
            }
            let v = self.expr()?;
            self.semi();
            return Ok(Stmt::Return(Some(v)));
        }
        if self.eat_ident("if") {
            let cond = self.expr()?;
            let then = self.block()?;
            let els = if self.eat_ident("else") {
                if self.is_ident("if") {
                    vec![self.parse_stmt()?]
                } else {
                    self.block()?
                }
            } else {
                Vec::new()
            };
            return Ok(Stmt::If { cond, then, els });
        }
        if self.eat_ident("while") {
            let cond = self.expr()?;
            let body = self.block()?;
            return Ok(Stmt::While { cond, body });
        }
        if self.eat_ident("for") {
            let var = self.ident()?;
            if !self.eat_ident("in") {
                return Err(self.err("expected 'in' in for"));
            }
            let iter = self.expr()?;
            let body = self.block()?;
            return Ok(match iter {
                Expr::Range { start, end, step } => Stmt::ForRange {
                    var,
                    start: *start,
                    end: *end,
                    step: step.map(|s| *s),
                    body,
                },
                other => Stmt::ForEach {
                    var,
                    iter: other,
                    body,
                },
            });
        }
        if self.eat_ident("break") {
            self.semi();
            return Ok(Stmt::Break);
        }
        if self.eat_ident("continue") {
            self.semi();
            return Ok(Stmt::Continue);
        }
        if self.eat_ident("try") {
            let body = self.block()?;
            let mut err_var = None;
            let mut handler = Vec::new();
            let mut finally = Vec::new();
            if self.eat_ident("catch") {
                if self.is_open_bracket() {
                    let close = self.open_bracket()?;
                    err_var = Some(self.ident()?);
                    self.expect_sym(close)?;
                }
                handler = self.block()?;
            }
            if self.eat_ident("finally") {
                finally = self.block()?;
            }
            return Ok(Stmt::Try {
                body,
                err_var,
                handler,
                finally,
            });
        }
        if self.eat_ident("throw") || self.eat_ident("raise") {
            let v = self.expr()?;
            self.semi();
            return Ok(Stmt::Throw(v));
        }
        // print statement
        if self.is_ident("print")
            && matches!(&self.peek(1).tok, Tok::Sym(s) if s == "[" || s == "(")
        {
            self.bump();
            let args = self.args()?;
            self.semi();
            return Ok(Stmt::Print {
                args,
                newline: true,
            });
        }
        let e = self.expr()?;
        for op in ["+=", "-=", "*=", "/="] {
            if self.eat_sym(op) {
                let value = self.expr()?;
                self.semi();
                let o = Some(op[..1].to_string());
                return Ok(match e {
                    Expr::Var(name) => Stmt::Assign { name, op: o, value },
                    Expr::Index(t, i) => Stmt::SetIndex {
                        target: *t,
                        index: *i,
                        op: o,
                        value,
                    },
                    Expr::Field(t, f) => Stmt::SetField {
                        target: *t,
                        field: f,
                        op: o,
                        value,
                    },
                    _ => return Err(self.err("invalid assignment target")),
                });
            }
        }
        if self.eat_sym("=") {
            let value = self.expr()?;
            self.semi();
            return Ok(match e {
                Expr::Var(name) => Stmt::Assign {
                    name,
                    op: None,
                    value,
                },
                Expr::Index(t, i) => Stmt::SetIndex {
                    target: *t,
                    index: *i,
                    op: None,
                    value,
                },
                Expr::Field(t, f) => Stmt::SetField {
                    target: *t,
                    field: f,
                    op: None,
                    value,
                },
                _ => return Err(self.err("invalid assignment target")),
            });
        }
        self.semi();
        Ok(Stmt::ExprStmt(e))
    }
    fn args(&mut self) -> Result<Vec<Expr>, String> {
        let close = self.open_bracket()?;
        let mut out = Vec::new();
        if !self.is_sym(close) {
            loop {
                out.push(self.expr()?);
                if !self.eat_sym(",") {
                    break;
                }
            }
        }
        self.expect_sym(close)?;
        Ok(out)
    }
    fn expr(&mut self) -> Result<Expr, String> {
        self.expr_depth += 1;
        if self.expr_depth > 128 {
            self.expr_depth -= 1;
            return Err(self.err("expression nested too deep"));
        }
        let result = self.expr_or();
        self.expr_depth -= 1;
        result
    }
    fn expr_or(&mut self) -> Result<Expr, String> {
        let mut e = self.expr_and()?;
        while self.eat_sym("||") || self.eat_ident("or") {
            let r = self.expr_and()?;
            e = Expr::Bin(Box::new(e), "||".into(), Box::new(r));
        }
        Ok(e)
    }
    fn expr_and(&mut self) -> Result<Expr, String> {
        let mut e = self.expr_cmp()?;
        while self.eat_sym("&&") || self.eat_ident("and") {
            let r = self.expr_cmp()?;
            e = Expr::Bin(Box::new(e), "&&".into(), Box::new(r));
        }
        Ok(e)
    }
    fn expr_cmp(&mut self) -> Result<Expr, String> {
        let mut e = self.expr_range()?;
        loop {
            let op = ["==", "!=", "<=", ">=", "<", ">"]
                .iter()
                .find(|op| self.is_sym(op))
                .map(|s| s.to_string());
            match op {
                Some(op) => {
                    self.bump();
                    let r = self.expr_range()?;
                    e = Expr::Bin(Box::new(e), op, Box::new(r));
                }
                None => break,
            }
        }
        Ok(e)
    }
    fn expr_range(&mut self) -> Result<Expr, String> {
        let e = self.expr_add()?;
        if self.eat_sym("..") {
            let end = self.expr_add()?;
            return Ok(Expr::Range {
                start: Box::new(e),
                end: Box::new(end),
                step: None,
            });
        }
        Ok(e)
    }
    fn expr_add(&mut self) -> Result<Expr, String> {
        let mut e = self.expr_mul()?;
        let mut chain = 0usize;
        loop {
            chain += 1;
            if chain > 128 {
                return Err(self.err("expression too long"));
            }
            if self.eat_sym("+") {
                let r = self.expr_mul()?;
                e = Expr::Bin(Box::new(e), "+".into(), Box::new(r));
            } else if self.eat_sym("-") {
                let r = self.expr_mul()?;
                e = Expr::Bin(Box::new(e), "-".into(), Box::new(r));
            } else {
                break;
            }
        }
        Ok(e)
    }
    fn expr_mul(&mut self) -> Result<Expr, String> {
        let mut e = self.expr_unary()?;
        loop {
            let op = ["*", "/", "%"]
                .iter()
                .find(|op| self.is_sym(op))
                .map(|s| s.to_string());
            match op {
                Some(op) => {
                    self.bump();
                    let r = self.expr_unary()?;
                    e = Expr::Bin(Box::new(e), op, Box::new(r));
                }
                None => break,
            }
        }
        Ok(e)
    }
    fn expr_unary(&mut self) -> Result<Expr, String> {
        // Guard głębokości: !!!!... i ----... nie mogą przepełnić stosu.
        self.expr_depth += 1;
        if self.expr_depth > 128 {
            self.expr_depth -= 1;
            return Err(self.err("expression nested too deep"));
        }
        let result = if self.eat_sym("-") {
            self.expr_unary()
                .map(|inner| Expr::Unary("-".into(), Box::new(inner)))
        } else if self.eat_sym("!") || self.eat_ident("not") {
            self.expr_unary()
                .map(|inner| Expr::Unary("!".into(), Box::new(inner)))
        } else {
            self.expr_postfix()
        };
        self.expr_depth -= 1;
        result
    }
    fn expr_postfix(&mut self) -> Result<Expr, String> {
        let mut e = self.expr_primary()?;
        let mut chain = 0usize;
        loop {
            chain += 1;
            if chain > 128 {
                return Err(self.err("expression chain too long"));
            }
            if self.eat_sym(".") {
                let name = self.ident()?;
                if self.is_open_bracket() {
                    let args = self.args()?;
                    const METHODS: &[&str] = &[
                        "upper",
                        "lower",
                        "trim",
                        "split",
                        "join",
                        "replace",
                        "contains",
                        "starts_with",
                        "ends_with",
                        "append",
                        "push",
                        "pop",
                        "len",
                        "keys",
                        "values",
                        "sort",
                        "reverse",
                        "map",
                        "filter",
                        "sum",
                        "min",
                        "max",
                        "first",
                        "last",
                        "index_of",
                        "insert",
                        "remove_at",
                        "slice",
                        "capitalize",
                        "title",
                        "is_empty",
                        "get",
                        "has_key",
                        "repeat",
                        "any",
                        "all",
                        "abs",
                    ];
                    let m = if name == "push" { "append" } else { &name };
                    e = if METHODS.contains(&name.as_str()) {
                        Expr::Method(Box::new(e), m.to_string(), args)
                    } else {
                        Expr::MethodCall(Box::new(e), name, args)
                    };
                } else {
                    e = Expr::Field(Box::new(e), name);
                }
            } else if self.is_sym("[")
                && matches!(&e, Expr::Var(name) if self.callables.contains(name))
            {
                // Wywołanie kwadratowe: print[x], Punkt[20, 22], f[21].
                let args = self.args()?;
                e = match e {
                    Expr::Var(name) if self.classes.contains(&name) => Expr::New(name, args),
                    Expr::Var(name) => Expr::Call(name, args),
                    other => Expr::CallExpr(Box::new(other), args),
                };
            } else if self.is_sym("[") {
                self.bump();
                let idx = self.expr()?;
                self.expect_sym("]")?;
                e = Expr::Index(Box::new(e), Box::new(idx));
            } else if self.is_sym("(") {
                // Legacy: wywołanie okrągłe, formatter zamienia na [].
                let args = self.args()?;
                e = match e {
                    Expr::Var(name) if self.classes.contains(&name) => Expr::New(name, args),
                    Expr::Var(name) => Expr::Call(name, args),
                    other => Expr::CallExpr(Box::new(other), args),
                };
            } else {
                break;
            }
        }
        Ok(e)
    }
    fn expr_primary(&mut self) -> Result<Expr, String> {
        let t = self.bump();
        match t.tok {
            Tok::Int(s) => Ok(Expr::Int(s)),
            Tok::Float(s) => Ok(Expr::Float(s)),
            Tok::Str(s) => Ok(Expr::Str(s)),
            Tok::Sym(ref s) if s == "(" => {
                let e = self.expr()?;
                self.expect_sym(")")?;
                Ok(e)
            }
            Tok::Sym(ref s) if s == "[" => {
                // [a, b] lista, [a] grupowanie, [a,] lista jednoelementowa,
                // [] pusta lista.
                if self.eat_sym("]") {
                    return Ok(Expr::List(Vec::new()));
                }
                let first = self.expr()?;
                if self.eat_sym("]") {
                    return Ok(first);
                }
                self.expect_sym(",")?;
                if self.eat_sym("]") {
                    return Ok(Expr::List(vec![first]));
                }
                let mut items = vec![first];
                loop {
                    items.push(self.expr()?);
                    if !self.eat_sym(",") {
                        break;
                    }
                    if self.is_sym("]") {
                        break;
                    }
                }
                self.expect_sym("]")?;
                Ok(Expr::List(items))
            }
            Tok::Sym(ref s) if s == "{" => {
                let mut pairs = Vec::new();
                if !self.is_sym("}") {
                    loop {
                        let k = self.expr()?;
                        self.expect_sym(":")?;
                        let v = self.expr()?;
                        pairs.push((k, v));
                        if !self.eat_sym(",") {
                            break;
                        }
                    }
                }
                self.expect_sym("}")?;
                Ok(Expr::Dict(pairs))
            }
            Tok::Sym(ref s) if s == "|" => {
                let mut params = Vec::new();
                if !self.is_sym("|") {
                    loop {
                        let n = self.ident()?;
                        let ty = self.opt_type()?;
                        params.push((n, ty));
                        if !self.eat_sym(",") {
                            break;
                        }
                    }
                }
                self.expect_sym("|")?;
                if self.eat_sym("->") {
                    let _ = self.parse_type()?;
                }
                let body = if self.is_sym("{") {
                    self.block()?
                } else {
                    vec![Stmt::Return(Some(self.expr()?))]
                };
                Ok(Expr::Lambda { params, body })
            }
            Tok::Ident(ref name) if name == "true" => Ok(Expr::Bool(true)),
            Tok::Ident(ref name) if name == "false" => Ok(Expr::Bool(false)),
            Tok::Ident(ref name) if name == "if" => {
                let cond = self.expr()?;
                self.expect_sym("{")?;
                let then = self.expr()?;
                self.expect_sym("}")?;
                if !self.eat_ident("else") {
                    return Err(self.err("if expression needs else"));
                }
                self.expect_sym("{")?;
                let els = self.expr()?;
                self.expect_sym("}")?;
                Ok(Expr::IfExpr {
                    cond: Box::new(cond),
                    then: Box::new(then),
                    els: Box::new(els),
                })
            }
            Tok::Ident(name) => Ok(Expr::Var(name)),
            _ => Err(format!("line {}:{}: expected expression", t.line, t.col)),
        }
    }
}

/// Parsuje źródło MOULD do IR Translations.
#[allow(dead_code)]
pub fn parse(source: &str) -> Result<Program, String> {
    Ok(parse_with_info(source)?.0)
}

/// Parsuje źródło i zwraca też manifest/capability/kształty mould.
/// Pola kształtu mould: nazwa i opcjonalny typ, w kolejności deklaracji.
pub type ShapeFields = HashMap<String, Vec<(String, Option<Type>)>>;

pub fn parse_with_info(source: &str) -> Result<(Program, SourceInfo, ShapeFields), String> {
    if source.len() > 2 * 1024 * 1024 {
        return Err("source too large (limit 2 MiB)".into());
    }
    let src = source
        .strip_prefix("#!")
        .map(|rest| rest.split_once('\n').map(|(_, tail)| tail).unwrap_or(""))
        .unwrap_or(source);
    let toks: Vec<Token> = lex(src)?
        .into_iter()
        .filter(|token| !matches!(token.tok, Tok::Comment(_)))
        .collect();
    let mut parser = Parser {
        toks,
        pos: 0,
        classes: HashSet::new(),
        callables: HashSet::new(),
        depth: 0,
        expr_depth: 0,
        info: SourceInfo::default(),
        shape_fields: HashMap::new(),
    };
    let program = parser.parse_program()?;
    Ok((program, parser.info, parser.shape_fields))
}

fn literal_type(e: &Expr) -> Option<Type> {
    match e {
        Expr::Int(_) => Some(Type::Int),
        Expr::Float(_) => Some(Type::Float),
        Expr::Str(_) | Expr::Interp(_) => Some(Type::Str),
        Expr::Bool(_) => Some(Type::Bool),
        Expr::List(items) => Some(Type::list_of(
            items
                .first()
                .and_then(literal_type)
                .unwrap_or(Type::Unknown),
        )),
        _ => None,
    }
}
fn check_stmts(
    stmts: &[Stmt],
    fns: &HashMap<String, usize>,
    ret: &Option<Type>,
) -> Result<(), String> {
    for s in stmts {
        match s {
            Stmt::Let {
                name,
                ty: Some(ty),
                value,
            } => {
                if let Some(lt) = literal_type(value) {
                    if &lt != ty && !(ty == &Type::Float && lt == Type::Int) {
                        return Err(format!(
                            "type error: '{name}' declared {ty:?}, value is {lt:?}"
                        ));
                    }
                }
                check_expr(value, fns)?;
            }
            Stmt::Let { value, .. }
            | Stmt::Assign { value, .. }
            | Stmt::ExprStmt(value)
            | Stmt::Throw(value) => check_expr(value, fns)?,
            Stmt::Return(Some(v)) => {
                if let (Some(rt), Some(lt)) = (ret, literal_type(v)) {
                    if &lt != rt && !(rt == &Type::Float && lt == Type::Int) {
                        return Err(format!("type error: return {lt:?}, declared {rt:?}"));
                    }
                }
                check_expr(v, fns)?;
            }
            Stmt::Print { args, .. } => {
                for a in args {
                    check_expr(a, fns)?;
                }
            }
            Stmt::If { cond, then, els } => {
                check_expr(cond, fns)?;
                check_stmts(then, fns, ret)?;
                check_stmts(els, fns, ret)?;
            }
            Stmt::While { cond, body } => {
                check_expr(cond, fns)?;
                check_stmts(body, fns, ret)?;
            }
            Stmt::ForEach { iter, body, .. } => {
                check_expr(iter, fns)?;
                check_stmts(body, fns, ret)?;
            }
            Stmt::ForRange {
                start, end, body, ..
            } => {
                check_expr(start, fns)?;
                check_expr(end, fns)?;
                check_stmts(body, fns, ret)?;
            }
            Stmt::Try {
                body,
                handler,
                finally,
                ..
            } => {
                check_stmts(body, fns, ret)?;
                check_stmts(handler, fns, ret)?;
                check_stmts(finally, fns, ret)?;
            }
            Stmt::SetIndex {
                target,
                index,
                value,
                ..
            } => {
                check_expr(target, fns)?;
                check_expr(index, fns)?;
                check_expr(value, fns)?;
            }
            Stmt::SetField { target, value, .. } => {
                check_expr(target, fns)?;
                check_expr(value, fns)?;
            }
            _ => {}
        }
    }
    Ok(())
}
fn check_expr(e: &Expr, fns: &HashMap<String, usize>) -> Result<(), String> {
    match e {
        Expr::Int(text) => {
            if text.parse::<i64>().is_err() {
                return Err(format!("integer literal out of range: {text}"));
            }
        }
        Expr::Float(text) => {
            if !text.parse::<f64>().map(|v| v.is_finite()).unwrap_or(false) {
                return Err(format!("invalid float literal: {text}"));
            }
        }
        Expr::Call(name, args) => {
            const BUILTIN: &[&str] = &[
                "print",
                "len",
                "abs",
                "sqrt",
                "floor",
                "ceil",
                "round",
                "pow",
                "min",
                "max",
                "int",
                "float",
                "str",
                "range",
                "sin",
                "cos",
                "tan",
                "log",
                "exp",
                "read_file",
                "write_file",
                "exec_cmd",
                "net_fetch",
                "env_get",
            ];
            if !BUILTIN.contains(&name.as_str()) {
                match fns.get(name) {
                    Some(&n) if n != usize::MAX && n != args.len() => {
                        return Err(format!(
                            "arity error: '{name}' takes {n} arguments, got {}",
                            args.len()
                        ))
                    }
                    None => return Err(format!("unknown function '{name}'")),
                    _ => {}
                }
            }
            for a in args {
                check_expr(a, fns)?;
            }
        }
        Expr::Bin(a, _, b) => {
            check_expr(a, fns)?;
            check_expr(b, fns)?;
        }
        Expr::Unary(_, a) | Expr::Field(a, _) => check_expr(a, fns)?,
        Expr::List(items) => {
            for i in items {
                check_expr(i, fns)?;
            }
        }
        Expr::Dict(pairs) => {
            for (k, v) in pairs {
                check_expr(k, fns)?;
                check_expr(v, fns)?;
            }
        }
        Expr::Index(a, b) => {
            check_expr(a, fns)?;
            check_expr(b, fns)?;
        }
        Expr::Method(a, _, args) | Expr::MethodCall(a, _, args) => {
            check_expr(a, fns)?;
            for x in args {
                check_expr(x, fns)?;
            }
        }
        Expr::New(_, args) => {
            for a in args {
                check_expr(a, fns)?;
            }
        }
        Expr::CallExpr(callee, args) => {
            // (read_file)("x") i wywołanie parametru/domknięcia:
            // callee też przechodzi kontrolę, nie tylko argumenty.
            if let Expr::Var(name) = callee.as_ref() {
                const BUILTIN: &[&str] = &[
                    "print",
                    "len",
                    "abs",
                    "sqrt",
                    "floor",
                    "ceil",
                    "round",
                    "pow",
                    "min",
                    "max",
                    "int",
                    "float",
                    "str",
                    "range",
                    "sin",
                    "cos",
                    "tan",
                    "log",
                    "exp",
                    "read_file",
                    "write_file",
                    "exec_cmd",
                    "net_fetch",
                    "env_get",
                ];
                if !BUILTIN.contains(&name.as_str()) && !fns.contains_key(name) {
                    return Err(format!("unknown function '{name}'"));
                }
            } else {
                check_expr(callee, fns)?;
            }
            for a in args {
                check_expr(a, fns)?;
            }
        }
        Expr::Lambda { body, .. } => check_stmts(body, fns, &None)?,
        Expr::Range { start, end, .. } => {
            check_expr(start, fns)?;
            check_expr(end, fns)?;
        }
        Expr::IfExpr { cond, then, els } => {
            check_expr(cond, fns)?;
            check_expr(then, fns)?;
            check_expr(els, fns)?;
        }
        _ => {}
    }
    Ok(())
}

/// Podstawowa analiza statyczna: duplikaty, arność, typy literałów.
pub fn check(program: &Program) -> Result<(), String> {
    let mut fns: HashMap<String, usize> = HashMap::new();
    let mut classes: HashSet<String> = HashSet::new();
    for item in &program.items {
        match item {
            Item::Function(f) => {
                if fns.insert(f.name.clone(), f.params.len()).is_some() {
                    return Err(format!("duplicate function '{}'", f.name));
                }
                let mut seen: HashSet<&str> = HashSet::new();
                for (name, _) in &f.params {
                    if !seen.insert(name.as_str()) {
                        return Err(format!("duplicate parameter '{name}' in '{}'", f.name));
                    }
                }
            }
            Item::Class(c) => {
                if !classes.insert(c.name.clone()) {
                    return Err(format!("duplicate class/mould '{}'", c.name));
                }
                let mut seen: HashSet<&str> = HashSet::new();
                for field in &c.fields {
                    if !seen.insert(field.name.as_str()) {
                        return Err(format!("duplicate field '{}' in '{}'", field.name, c.name));
                    }
                }
                let mut methods: HashSet<&str> = HashSet::new();
                for method in &c.methods {
                    if !methods.insert(method.name.as_str()) {
                        return Err(format!(
                            "duplicate method '{}' in '{}'",
                            method.name, c.name
                        ));
                    }
                }
            }
            Item::Stmt(_) => {}
        }
    }
    fn collect_locals(stmts: &[Stmt], fns: &mut HashMap<String, usize>) {
        for s in stmts {
            match s {
                Stmt::Let { name, .. } => {
                    fns.entry(name.clone()).or_insert(usize::MAX);
                }
                Stmt::If { then, els, .. } => {
                    collect_locals(then, fns);
                    collect_locals(els, fns);
                }
                Stmt::While { body, .. }
                | Stmt::ForEach { body, .. }
                | Stmt::ForRange { body, .. } => collect_locals(body, fns),
                Stmt::Try {
                    body,
                    handler,
                    finally,
                    ..
                } => {
                    collect_locals(body, fns);
                    collect_locals(handler, fns);
                    collect_locals(finally, fns);
                }
                _ => {}
            }
        }
    }
    fn collect_expr_locals(e: &Expr, fns: &mut HashMap<String, usize>) {
        match e {
            Expr::Lambda { params, body } => {
                for (name, _) in params {
                    fns.entry(name.clone()).or_insert(usize::MAX);
                }
                collect_locals(body, fns);
            }
            Expr::Bin(a, _, b) | Expr::Index(a, b) => {
                collect_expr_locals(a, fns);
                collect_expr_locals(b, fns);
            }
            Expr::Unary(_, a) | Expr::Field(a, _) => collect_expr_locals(a, fns),
            Expr::Call(_, args) | Expr::New(_, args) => {
                for a in args {
                    collect_expr_locals(a, fns);
                }
            }
            Expr::CallExpr(callee, args) => {
                collect_expr_locals(callee, fns);
                for a in args {
                    collect_expr_locals(a, fns);
                }
            }
            Expr::List(items) => {
                for i in items {
                    collect_expr_locals(i, fns);
                }
            }
            Expr::Dict(pairs) => {
                for (k, v) in pairs {
                    collect_expr_locals(k, fns);
                    collect_expr_locals(v, fns);
                }
            }
            Expr::Method(a, _, args) | Expr::MethodCall(a, _, args) => {
                collect_expr_locals(a, fns);
                for a in args {
                    collect_expr_locals(a, fns);
                }
            }
            Expr::Range { start, end, step } => {
                collect_expr_locals(start, fns);
                collect_expr_locals(end, fns);
                if let Some(step) = step {
                    collect_expr_locals(step, fns);
                }
            }
            Expr::IfExpr { cond, then, els } => {
                collect_expr_locals(cond, fns);
                collect_expr_locals(then, fns);
                collect_expr_locals(els, fns);
            }
            _ => {}
        }
    }
    fn collect_stmt_exprs(stmts: &[Stmt], fns: &mut HashMap<String, usize>) {
        for stmt in stmts {
            match stmt {
                Stmt::Let { value, .. }
                | Stmt::Assign { value, .. }
                | Stmt::ExprStmt(value)
                | Stmt::Throw(value)
                | Stmt::Return(Some(value)) => collect_expr_locals(value, fns),
                Stmt::Print { args, .. } => {
                    for a in args {
                        collect_expr_locals(a, fns);
                    }
                }
                Stmt::If { cond, then, els } => {
                    collect_expr_locals(cond, fns);
                    collect_stmt_exprs(then, fns);
                    collect_stmt_exprs(els, fns);
                }
                Stmt::While { cond, body } => {
                    collect_expr_locals(cond, fns);
                    collect_stmt_exprs(body, fns);
                }
                Stmt::ForEach { iter, body, .. } => {
                    collect_expr_locals(iter, fns);
                    collect_stmt_exprs(body, fns);
                }
                Stmt::ForRange {
                    start, end, body, ..
                } => {
                    collect_expr_locals(start, fns);
                    collect_expr_locals(end, fns);
                    collect_stmt_exprs(body, fns);
                }
                Stmt::Try {
                    body,
                    handler,
                    finally,
                    ..
                } => {
                    collect_stmt_exprs(body, fns);
                    collect_stmt_exprs(handler, fns);
                    collect_stmt_exprs(finally, fns);
                }
                Stmt::SetIndex {
                    target,
                    index,
                    value,
                    ..
                } => {
                    collect_expr_locals(target, fns);
                    collect_expr_locals(index, fns);
                    collect_expr_locals(value, fns);
                }
                Stmt::SetField { target, value, .. } => {
                    collect_expr_locals(target, fns);
                    collect_expr_locals(value, fns);
                }
                _ => {}
            }
        }
    }
    for item in &program.items {
        match item {
            Item::Function(f) => {
                for (name, _) in &f.params {
                    fns.entry(name.clone()).or_insert(usize::MAX);
                }
                collect_locals(&f.body, &mut fns);
                collect_stmt_exprs(&f.body, &mut fns);
            }
            Item::Class(c) => {
                if let Some(ctor) = &c.ctor {
                    for (name, _) in &ctor.params {
                        fns.entry(name.clone()).or_insert(usize::MAX);
                    }
                    collect_locals(&ctor.body, &mut fns);
                    collect_stmt_exprs(&ctor.body, &mut fns);
                }
                for method in &c.methods {
                    for (name, _) in &method.params {
                        fns.entry(name.clone()).or_insert(usize::MAX);
                    }
                    collect_locals(&method.body, &mut fns);
                    collect_stmt_exprs(&method.body, &mut fns);
                }
            }
            Item::Stmt(s) => {
                collect_locals(std::slice::from_ref(s), &mut fns);
                collect_stmt_exprs(std::slice::from_ref(s), &mut fns);
            }
        }
    }
    for item in &program.items {
        match item {
            Item::Function(f) => check_stmts(&f.body, &fns, &f.ret)?,
            Item::Class(c) => {
                if let Some(ctor) = &c.ctor {
                    check_stmts(&ctor.body, &fns, &None)?;
                }
                for m in &c.methods {
                    check_stmts(&m.body, &fns, &m.ret)?;
                }
            }
            Item::Stmt(s) => check_stmts(std::slice::from_ref(s), &fns, &None)?,
        }
    }
    Ok(())
}

const CAPABILITY_CALLS: &[(&str, &str)] = &[
    ("read_file", "fs_read"),
    ("write_file", "fs_write"),
    ("exec_cmd", "exec"),
    ("net_fetch", "network"),
    ("env_get", "env"),
];

fn check_capabilities_expr(e: &Expr, caps: &[String], shapes: &ShapeFields) -> Result<(), String> {
    match e {
        Expr::Call(name, args) => {
            if let Some((_, cap)) = CAPABILITY_CALLS.iter().find(|(n, _)| n == name) {
                if !caps.iter().any(|c| c == cap) {
                    return Err(format!(
                        "capability error: '{name}' requires declared capability '{cap}'                          (add: capabilities {cap}; or manifest permissions)"));
                }
            }
            for a in args {
                check_capabilities_expr(a, caps, shapes)?;
            }
        }
        Expr::New(name, args) => {
            if let Some(fields) = shapes.get(name) {
                if args.len() != fields.len() {
                    return Err(format!(
                        "shape error: mould {name} has {} fields, construction got {} values",
                        fields.len(),
                        args.len()
                    ));
                }
                for ((fname, fty), arg) in fields.iter().zip(args) {
                    if let (Some(ft), Some(lt)) = (fty, literal_type(arg)) {
                        if ft != &lt && !(ft == &Type::Float && lt == Type::Int) {
                            return Err(format!(
                                "shape error: mould {name}.{fname} is {ft:?}, value is {lt:?}"
                            ));
                        }
                    }
                }
            }
            for a in args {
                check_capabilities_expr(a, caps, shapes)?;
            }
        }
        Expr::Bin(a, _, b) => {
            check_capabilities_expr(a, caps, shapes)?;
            check_capabilities_expr(b, caps, shapes)?;
        }
        Expr::Unary(_, a) | Expr::Field(a, _) => check_capabilities_expr(a, caps, shapes)?,
        Expr::List(items) => {
            for i in items {
                check_capabilities_expr(i, caps, shapes)?;
            }
        }
        Expr::Dict(pairs) => {
            for (k, v) in pairs {
                check_capabilities_expr(k, caps, shapes)?;
                check_capabilities_expr(v, caps, shapes)?;
            }
        }
        Expr::Index(a, b) => {
            check_capabilities_expr(a, caps, shapes)?;
            check_capabilities_expr(b, caps, shapes)?;
        }
        Expr::Method(a, _, args) | Expr::MethodCall(a, _, args) => {
            check_capabilities_expr(a, caps, shapes)?;
            for x in args {
                check_capabilities_expr(x, caps, shapes)?;
            }
        }
        Expr::CallExpr(callee, args) => {
            if let Expr::Var(name) = callee.as_ref() {
                if let Some((_, cap)) = CAPABILITY_CALLS.iter().find(|(n, _)| n == name) {
                    if !caps.iter().any(|c| c == cap) {
                        return Err(format!(
                            "capability error: '{name}' requires declared capability '{cap}'"
                        ));
                    }
                }
            } else {
                check_capabilities_expr(callee, caps, shapes)?;
            }
            for a in args {
                check_capabilities_expr(a, caps, shapes)?;
            }
        }
        Expr::Lambda { body, .. } => check_capabilities_stmts(body, caps, shapes)?,
        Expr::Range { start, end, .. } => {
            check_capabilities_expr(start, caps, shapes)?;
            check_capabilities_expr(end, caps, shapes)?;
        }
        Expr::IfExpr { cond, then, els } => {
            check_capabilities_expr(cond, caps, shapes)?;
            check_capabilities_expr(then, caps, shapes)?;
            check_capabilities_expr(els, caps, shapes)?;
        }
        _ => {}
    }
    Ok(())
}
fn check_capabilities_stmts(
    stmts: &[Stmt],
    caps: &[String],
    shapes: &ShapeFields,
) -> Result<(), String> {
    for s in stmts {
        match s {
            Stmt::Let { value, .. }
            | Stmt::Assign { value, .. }
            | Stmt::ExprStmt(value)
            | Stmt::Throw(value)
            | Stmt::Return(Some(value)) => check_capabilities_expr(value, caps, shapes)?,
            Stmt::Print { args, .. } => {
                for a in args {
                    check_capabilities_expr(a, caps, shapes)?;
                }
            }
            Stmt::If { cond, then, els } => {
                check_capabilities_expr(cond, caps, shapes)?;
                check_capabilities_stmts(then, caps, shapes)?;
                check_capabilities_stmts(els, caps, shapes)?;
            }
            Stmt::While { cond, body } => {
                check_capabilities_expr(cond, caps, shapes)?;
                check_capabilities_stmts(body, caps, shapes)?;
            }
            Stmt::ForEach { iter, body, .. } => {
                check_capabilities_expr(iter, caps, shapes)?;
                check_capabilities_stmts(body, caps, shapes)?;
            }
            Stmt::ForRange {
                start, end, body, ..
            } => {
                check_capabilities_expr(start, caps, shapes)?;
                check_capabilities_expr(end, caps, shapes)?;
                check_capabilities_stmts(body, caps, shapes)?;
            }
            Stmt::Try {
                body,
                handler,
                finally,
                ..
            } => {
                check_capabilities_stmts(body, caps, shapes)?;
                check_capabilities_stmts(handler, caps, shapes)?;
                check_capabilities_stmts(finally, caps, shapes)?;
            }
            Stmt::SetIndex {
                target,
                index,
                value,
                ..
            } => {
                check_capabilities_expr(target, caps, shapes)?;
                check_capabilities_expr(index, caps, shapes)?;
                check_capabilities_expr(value, caps, shapes)?;
            }
            Stmt::SetField { target, value, .. } => {
                check_capabilities_expr(target, caps, shapes)?;
                check_capabilities_expr(value, caps, shapes)?;
            }
            _ => {}
        }
    }
    Ok(())
}

#[allow(dead_code)]
fn capability_helper(name: &str) -> Option<&'static str> {
    Some(match name {
        "read_file" => "fn read_file(path: &str) -> String { std::fs::read_to_string(path).unwrap_or_default() }",
        "write_file" => "fn write_file(path: &str, content: &str) -> bool { std::fs::write(path, content).is_ok() }",
        "exec_cmd" => "fn exec_cmd(cmd: &str) -> String { std::process::Command::new(\"sh\").arg(\"-c\").arg(cmd).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default() }",
        "env_get" => "fn env_get(name: &str) -> String { std::env::var(name).unwrap_or_default() }",
        // Tylko http:// przez std TcpStream; https wymaga transportu
        // RDZA/ZLOM (Tor/HTTPS), tu zwracamy pusty string.
        "net_fetch" => "fn net_fetch(url: &str) -> String { use std::io::{Read, Write}; let Some(rest) = url.strip_prefix(\"http://\") else { return String::new() }; let (host, path) = match rest.split_once('/') { Some((h, p)) => (h, format!(\"/{p}\")), None => (rest, \"/\".to_string()) }; let addr = if host.contains(':') { host.to_string() } else { format!(\"{host}:80\") }; let Ok(mut stream) = std::net::TcpStream::connect(&addr) else { return String::new() }; let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(10))); let request = format!(\"GET {path} HTTP/1.0\\r\\nHost: {host}\\r\\n\\r\\n\"); if stream.write_all(request.as_bytes()).is_err() { return String::new() } let mut response = String::new(); let _ = stream.read_to_string(&mut response); response.split_once(\"\\r\\n\\r\\n\").map(|(_, body)| body.to_string()).unwrap_or(response) }",
        _ => return None,
    })
}

fn called_names(program: &Program) -> HashSet<String> {
    fn from_expr(e: &Expr, out: &mut HashSet<String>) {
        match e {
            Expr::Call(name, args) => {
                out.insert(name.clone());
                for a in args {
                    from_expr(a, out);
                }
            }
            Expr::CallExpr(callee, args) => {
                if let Expr::Var(name) = callee.as_ref() {
                    out.insert(name.clone());
                }
                from_expr(callee, out);
                for a in args {
                    from_expr(a, out);
                }
            }
            Expr::Bin(a, _, b) | Expr::Index(a, b) => {
                from_expr(a, out);
                from_expr(b, out);
            }
            Expr::Unary(_, a) | Expr::Field(a, _) => from_expr(a, out),
            Expr::List(items) => {
                for i in items {
                    from_expr(i, out);
                }
            }
            Expr::Dict(pairs) => {
                for (k, v) in pairs {
                    from_expr(k, out);
                    from_expr(v, out);
                }
            }
            Expr::Method(a, _, args) | Expr::MethodCall(a, _, args) => {
                from_expr(a, out);
                for a in args {
                    from_expr(a, out);
                }
            }
            Expr::New(_, args) => {
                for a in args {
                    from_expr(a, out);
                }
            }
            Expr::Lambda { body, .. } => from_stmts(body, out),
            Expr::Range { start, end, step } => {
                from_expr(start, out);
                from_expr(end, out);
                if let Some(step) = step {
                    from_expr(step, out);
                }
            }
            Expr::IfExpr { cond, then, els } => {
                from_expr(cond, out);
                from_expr(then, out);
                from_expr(els, out);
            }
            _ => {}
        }
    }
    fn from_stmts(stmts: &[Stmt], out: &mut HashSet<String>) {
        for stmt in stmts {
            match stmt {
                Stmt::Let { value, .. }
                | Stmt::Assign { value, .. }
                | Stmt::ExprStmt(value)
                | Stmt::Throw(value)
                | Stmt::Return(Some(value)) => from_expr(value, out),
                Stmt::Print { args, .. } => {
                    for a in args {
                        from_expr(a, out);
                    }
                }
                Stmt::If { cond, then, els } => {
                    from_expr(cond, out);
                    from_stmts(then, out);
                    from_stmts(els, out);
                }
                Stmt::While { cond, body } => {
                    from_expr(cond, out);
                    from_stmts(body, out);
                }
                Stmt::ForEach { iter, body, .. } => {
                    from_expr(iter, out);
                    from_stmts(body, out);
                }
                Stmt::ForRange {
                    start, end, body, ..
                } => {
                    from_expr(start, out);
                    from_expr(end, out);
                    from_stmts(body, out);
                }
                Stmt::Try {
                    body,
                    handler,
                    finally,
                    ..
                } => {
                    from_stmts(body, out);
                    from_stmts(handler, out);
                    from_stmts(finally, out);
                }
                Stmt::SetIndex {
                    target,
                    index,
                    value,
                    ..
                } => {
                    from_expr(target, out);
                    from_expr(index, out);
                    from_expr(value, out);
                }
                Stmt::SetField { target, value, .. } => {
                    from_expr(target, out);
                    from_expr(value, out);
                }
                _ => {}
            }
        }
    }
    let mut out = HashSet::new();
    for item in &program.items {
        match item {
            Item::Function(f) => from_stmts(&f.body, &mut out),
            Item::Class(c) => {
                if let Some(ctor) = &c.ctor {
                    from_stmts(&ctor.body, &mut out);
                }
                for method in &c.methods {
                    from_stmts(&method.body, &mut out);
                }
            }
            Item::Stmt(s) => from_stmts(std::slice::from_ref(s), &mut out),
        }
    }
    out
}

/// Kompiluje MOULD do źródła Rusta (przez IR Translations).
#[allow(dead_code)]
pub fn compile_to_rust(source: &str) -> Result<String, String> {
    let (mut program, info, shapes) = parse_with_info(source)?;
    check(&program)?;
    for item in &program.items {
        match item {
            Item::Function(f) => check_capabilities_stmts(&f.body, &info.capabilities, &shapes)?,
            Item::Class(c) => {
                if let Some(ctor) = &c.ctor {
                    check_capabilities_stmts(&ctor.body, &info.capabilities, &shapes)?;
                }
                for m in &c.methods {
                    check_capabilities_stmts(&m.body, &info.capabilities, &shapes)?;
                }
            }
            Item::Stmt(s) => {
                check_capabilities_stmts(std::slice::from_ref(s), &info.capabilities, &shapes)?
            }
        }
    }
    // IR emituje fn main jako main_ (konwencja języków źródłowych);
    // program MOULD z fn main dostaje wywołanie z poziomu głównego.
    if let Some(main) = program.items.iter().find_map(|i| match i {
        Item::Function(f) if f.name == "main" => Some(f),
        _ => None,
    }) {
        if !main.params.is_empty() {
            return Err("fn main must take no parameters".into());
        }
        if matches!(main.ret, Some(ref t) if *t != Type::Void) {
            return Err("fn main must return void".into());
        }
    }
    let has_main = program
        .items
        .iter()
        .any(|i| matches!(i, Item::Function(f) if f.name == "main"));
    let has_top = program.has_top_level();
    if has_main && !has_top {
        program.items.push(Item::Stmt(Stmt::ExprStmt(Expr::Call(
            "main".into(),
            Vec::new(),
        ))));
    }
    let rust = crate::generate(&program, Language::Rust).map_err(|e| e.to_string())?;
    let called = called_names(&program);
    let user_defined: HashSet<&str> = program
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Function(f) => Some(f.name.as_str()),
            _ => None,
        })
        .collect();
    let helpers: Vec<&str> = CAPABILITY_CALLS
        .iter()
        .filter(|(name, _)| called.contains(*name) && !user_defined.contains(name))
        .filter_map(|(name, _)| capability_helper(name))
        .collect();
    Ok(if helpers.is_empty() {
        rust
    } else {
        format!(
            "// MOULD capability helpers (declared permissions only)\n{}\n{rust}",
            helpers.join("\n")
        )
    })
}

/// Frontend Translations: źródło MOULD -> IR z walidacją kształtów,
/// typów i capability. `fn main` dostaje wywołanie najwyższego poziomu,
/// jak w kompilatorze mouldc, żeby każdy język docelowy uruchamiał program.
pub fn parse_program(source: &str) -> Result<Program, Error> {
    let (mut program, info, shapes) = parse_with_info(source).map_err(|e| Error::msg(&e))?;
    check(&program).map_err(|e| Error::msg(&e))?;
    for item in &program.items {
        match item {
            Item::Function(f) => {
                check_capabilities_stmts(&f.body, &info.capabilities, &shapes)
                    .map_err(|e| Error::msg(&e))?;
            }
            Item::Class(c) => {
                if let Some(ctor) = &c.ctor {
                    check_capabilities_stmts(&ctor.body, &info.capabilities, &shapes)
                        .map_err(|e| Error::msg(&e))?;
                }
                for m in &c.methods {
                    check_capabilities_stmts(&m.body, &info.capabilities, &shapes)
                        .map_err(|e| Error::msg(&e))?;
                }
            }
            Item::Stmt(s) => {
                check_capabilities_stmts(std::slice::from_ref(s), &info.capabilities, &shapes)
                    .map_err(|e| Error::msg(&e))?;
            }
        }
    }
    let has_main = program
        .items
        .iter()
        .any(|i| matches!(i, Item::Function(f) if f.name == "main"));
    if has_main && !program.has_top_level() {
        program.items.push(Item::Stmt(Stmt::ExprStmt(Expr::Call(
            "main".into(),
            Vec::new(),
        ))));
    }
    Ok(program)
}

fn ty_name(ty: &Type) -> String {
    match ty {
        Type::Int => "int".into(),
        Type::Float => "float".into(),
        Type::Str => "string".into(),
        Type::Bool => "bool".into(),
        Type::Void => "void".into(),
        Type::List(e) => format!("list[{}]", ty_name(e)),
        Type::Dict(k, v) => format!("dict[{}, {}]", ty_name(k), ty_name(v)),
        Type::Named(n) => n.clone(),
        Type::Func(_, _) | Type::Unknown => "int".into(),
    }
}

fn esc(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn expr(e: &Expr) -> Result<String, Error> {
    Ok(match e {
        Expr::Int(v) | Expr::Float(v) => v.clone(),
        Expr::Str(s) => esc(s),
        Expr::Bool(b) => b.to_string(),
        Expr::Var(n) => n.clone(),
        Expr::Interp(parts) => {
            // MOULD nie ma interpolacji: składamy konkatenację stringów.
            let mut pieces: Vec<String> = Vec::new();
            for p in parts {
                match p {
                    Part::Text(t) if !t.is_empty() => pieces.push(esc(t)),
                    Part::Text(_) => {}
                    Part::Expr(x) => pieces.push(format!("str[{}]", expr(x)?)),
                }
            }
            if pieces.is_empty() {
                "\"\"".into()
            } else {
                format!("[{}]", pieces.join(" + "))
            }
        }
        Expr::Bin(a, op, b) => {
            let op = match op.as_str() {
                "&&" => "&&",
                "||" => "||",
                other => other,
            };
            format!("[{} {} {}]", expr(a)?, op, expr(b)?)
        }
        Expr::Unary(op, a) => format!("[{}{}]", op, expr(a)?),
        Expr::Call(name, args) => {
            let args: Result<Vec<_>, _> = args.iter().map(expr).collect();
            format!("{}[{}]", name, args?.join(", "))
        }
        Expr::List(items) => {
            let items: Result<Vec<_>, _> = items.iter().map(expr).collect();
            let items = items?;
            if items.len() == 1 {
                format!("[{},]", items[0])
            } else {
                format!("[{}]", items.join(", "))
            }
        }
        Expr::Dict(pairs) => {
            let mut out = Vec::new();
            for (k, v) in pairs {
                out.push(format!("{}: {}", expr(k)?, expr(v)?));
            }
            format!("{{{}}}", out.join(", "))
        }
        Expr::Index(t, i) => format!("{}[{}]", expr(t)?, expr(i)?),
        Expr::Method(t, name, args) => {
            let args: Result<Vec<_>, _> = args.iter().map(expr).collect();
            format!("{}.{}[{}]", expr(t)?, name, args?.join(", "))
        }
        Expr::Field(t, f) => format!("{}.{}", expr(t)?, f),
        Expr::MethodCall(t, name, args) => {
            let args: Result<Vec<_>, _> = args.iter().map(expr).collect();
            format!("{}.{}[{}]", expr(t)?, name, args?.join(", "))
        }
        Expr::New(name, args) => {
            let args: Result<Vec<_>, _> = args.iter().map(expr).collect();
            format!("{}[{}]", name, args?.join(", "))
        }
        Expr::Lambda { params, body } => {
            let ps: Vec<String> = params
                .iter()
                .map(|(n, t)| match t {
                    Some(t) => format!("{n}: {}", ty_name(t)),
                    None => n.clone(),
                })
                .collect();
            // Ciało jednowierszowe [Return(e)] -> |p| e; dłuższe przez blok.
            if body.len() == 1 {
                if let Stmt::Return(Some(v)) = &body[0] {
                    return Ok(format!("|{}| {}", ps.join(", "), expr(v)?));
                }
            }
            let mut inner = String::new();
            for s in body {
                inner.push_str(&stmt(s, 1)?);
            }
            format!("|{}| {{\n{}}}", ps.join(", "), inner)
        }
        Expr::CallExpr(f, args) => {
            let args: Result<Vec<_>, _> = args.iter().map(expr).collect();
            format!("{}[{}]", expr(f)?, args?.join(", "))
        }
        Expr::Range { start, end, step } => match step {
            Some(s) => format!("range[{}, {}, {}]", expr(start)?, expr(end)?, expr(s)?),
            None => format!("[{}..{}]", expr(start)?, expr(end)?),
        },
        Expr::IfExpr { cond, then, els } => {
            format!("[{} if {} else {}]", expr(then)?, expr(cond)?, expr(els)?)
        }
    })
}

fn block(stmts: &[Stmt], indent: usize) -> Result<String, Error> {
    let mut out = String::from("{\n");
    for s in stmts {
        out.push_str(&stmt(s, indent + 1)?);
    }
    out.push_str(&"    ".repeat(indent));
    out.push_str("}\n");
    Ok(out)
}

fn stmt(s: &Stmt, indent: usize) -> Result<String, Error> {
    let pad = "    ".repeat(indent);
    Ok(match s {
        Stmt::Let { name, ty, value } => match ty {
            Some(t) if *t != Type::Unknown => {
                format!("{pad}let {name}: {} = {};\n", ty_name(t), expr(value)?)
            }
            _ => format!("{pad}let {name} = {};\n", expr(value)?),
        },
        Stmt::Assign { name, op, value } => match op {
            Some(o) => format!("{pad}{name} {o}= {};\n", expr(value)?),
            None => format!("{pad}{name} = {};\n", expr(value)?),
        },
        Stmt::Print { args, .. } => {
            let args: Result<Vec<_>, _> = args.iter().map(expr).collect();
            format!("{pad}print[{}];\n", args?.join(", "))
        }
        Stmt::If { cond, then, els } => {
            let mut out = format!("{pad}if {} {}", expr(cond)?, block(then, indent)?);
            if !els.is_empty() {
                out = out.trim_end().to_string();
                if els.len() == 1 {
                    if let Stmt::If { .. } = &els[0] {
                        out.push_str(&format!(" else {}", stmt(&els[0], 0)?.trim_start()));
                        return Ok(out);
                    }
                }
                out.push_str(&format!(" else {}", block(els, indent)?));
            }
            out
        }
        Stmt::While { cond, body } => {
            format!("{pad}while {} {}", expr(cond)?, block(body, indent)?)
        }
        Stmt::ForRange {
            var,
            start,
            end,
            step,
            body,
        } => {
            let iter = match step {
                Some(s) => format!("range[{}, {}, {}]", expr(start)?, expr(end)?, expr(s)?),
                None => format!("[{}..{}]", expr(start)?, expr(end)?),
            };
            format!("{pad}for {var} in {iter} {}", block(body, indent)?)
        }
        Stmt::ForEach { var, iter, body } => {
            format!("{pad}for {var} in {} {}", expr(iter)?, block(body, indent)?)
        }
        Stmt::Return(Some(v)) => format!("{pad}return {};\n", expr(v)?),
        Stmt::Return(None) => format!("{pad}return;\n"),
        Stmt::ExprStmt(e) => format!("{pad}{};\n", expr(e)?),
        Stmt::Break => format!("{pad}break;\n"),
        Stmt::Continue => format!("{pad}continue;\n"),
        Stmt::Try {
            body,
            err_var,
            handler,
            finally,
        } => {
            let mut out = format!("{pad}try {}", block(body, indent)?);
            if !handler.is_empty() {
                out = out.trim_end().to_string();
                match err_var {
                    Some(v) => out.push_str(&format!(" catch[{v}] {}", block(handler, indent)?)),
                    None => out.push_str(&format!(" catch {}", block(handler, indent)?)),
                }
            }
            if !finally.is_empty() {
                out = out.trim_end().to_string();
                out.push_str(&format!(" finally {}", block(finally, indent)?));
            }
            out
        }
        Stmt::Throw(v) => format!("{pad}throw {};\n", expr(v)?),
        Stmt::SetIndex {
            target,
            index,
            op,
            value,
        } => match op {
            Some(o) => format!(
                "{pad}{}[{}] {o}= {};\n",
                expr(target)?,
                expr(index)?,
                expr(value)?
            ),
            None => format!(
                "{pad}{}[{}] = {};\n",
                expr(target)?,
                expr(index)?,
                expr(value)?
            ),
        },
        Stmt::SetField {
            target,
            field,
            op,
            value,
        } => match op {
            Some(o) => format!("{pad}{}.{} {o}= {};\n", expr(target)?, field, expr(value)?),
            None => format!("{pad}{}.{} = {};\n", expr(target)?, field, expr(value)?),
        },
        Stmt::Comment(text) => format!("{pad}// {}\n", text.trim_start_matches(['/', '#', ' '])),
    })
}

fn function(f: &Function, indent: usize) -> Result<String, Error> {
    let pad = "    ".repeat(indent);
    let params: Vec<String> = f
        .params
        .iter()
        .map(|(n, t)| match t {
            Some(t) if *t != Type::Unknown => format!("{n}: {}", ty_name(t)),
            _ => n.clone(),
        })
        .collect();
    let ret = match &f.ret {
        Some(t) if *t != Type::Unknown && *t != Type::Void => format!(" -> {}", ty_name(t)),
        _ => String::new(),
    };
    let stat = if f.is_static { "static " } else { "" };
    Ok(format!(
        "{pad}{stat}fn {}[{}]{ret} {}",
        f.name,
        params.join(", "),
        block(&f.body, indent)?
    ))
}

/// Backend Translations: IR -> źródło MOULD (nawiasy kwadratowe,
/// klasy bez metod jako kształty `mould`, manifest z capability
/// wykrytymi z wywołań read_file/write_file/exec_cmd/net_fetch).
pub fn emit_mould(program: &Program) -> Result<String, Error> {
    let mut out = String::new();
    // Capability z wywołań w programie -> manifest w źródle.
    let called = called_names(program);
    let mut caps: Vec<&str> = Vec::new();
    for (name, cap) in CAPABILITY_CALLS {
        if called.contains(*name) && !caps.contains(cap) {
            caps.push(cap);
        }
    }
    if !caps.is_empty() {
        out.push_str("manifest {\n    name = \"program\"\n    version = \"0.1.0\"\n");
        out.push_str(&format!("    permissions = {}\n}}\n\n", caps.join(", ")));
    }
    let has_main_fn = program
        .items
        .iter()
        .any(|i| matches!(i, Item::Function(f) if f.name == "main"));
    for item in &program.items {
        match item {
            Item::Class(c) => {
                // Kształt mould: pola + konstruktor przypisujący pola
                // w kolejności, bez metod i wartości domyślnych.
                let is_shape = c.methods.is_empty()
                    && c.fields.iter().all(|f| f.default.is_none())
                    && c.ctor.as_ref().is_some_and(|ctor| {
                        ctor.params.len() == c.fields.len()
                            && ctor.body.len() == c.fields.len()
                            && ctor.body.iter().zip(&c.fields).all(|(s, field)| {
                                matches!(s, Stmt::SetField { target, field: fname, op: None, value }
                                    if matches!(target, Expr::Var(v) if v == "self")
                                        && fname == &field.name
                                        && matches!(value, Expr::Var(v) if ctor.params.iter().any(|(p, _)| p == v)))
                            })
                    });
                if is_shape {
                    out.push_str(&format!("mould {} {{\n", c.name));
                    for f in &c.fields {
                        let ty = f.ty.as_ref().map(ty_name).unwrap_or_else(|| "int".into());
                        out.push_str(&format!("    {}: {};\n", f.name, ty));
                    }
                    out.push_str("}\n\n");
                } else {
                    out.push_str(&format!("class {} {{\n", c.name));
                    for f in &c.fields {
                        let ty = f.ty.as_ref().map(ty_name).unwrap_or_else(|| "int".into());
                        out.push_str(&format!("    {}: {};\n", f.name, ty));
                    }
                    if let Some(ctor) = &c.ctor {
                        let mut ctor = ctor.clone();
                        ctor.name = "new".into();
                        out.push_str(&function(&ctor, 1)?);
                    }
                    for m in &c.methods {
                        out.push_str(&function(m, 1)?);
                    }
                    out.push_str("}\n\n");
                }
            }
            Item::Function(f) => {
                out.push_str(&function(f, 0)?);
                out.push('\n');
            }
            Item::Stmt(s) => {
                // Wywołanie main[] dodane przez frontend pomijamy:
                // fn main w MOULD uruchamia się sama.
                if has_main_fn
                    && matches!(s, Stmt::ExprStmt(Expr::Call(name, args)) if name == "main" && args.is_empty())
                {
                    continue;
                }
                out.push_str(&stmt(s, 0)?);
            }
        }
    }
    if out.trim().is_empty() {
        out.push('\n');
    }
    Ok(out)
}

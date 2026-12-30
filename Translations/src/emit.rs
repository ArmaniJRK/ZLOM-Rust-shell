//! Backendy: IR -> kod źródłowy każdego języka docelowego.

use crate::ir::{Expr, Function, Item, Part, Program, Stmt, Type};
use crate::{Error, Language, MAX_OUTPUT_BYTES};
use std::collections::{HashMap, HashSet};

pub fn emit(program: &Program, lang: Language) -> Result<String, Error> {
    // IR może pochodzić też spoza parsera (publiczne generate()):
    // walidujemy głębokość, operatory, nazwy i literały liczbowe,
    // żeby ręcznie zbudowane IR nie wstrzyknęło kodu do wyniku
    // ani nie przepełniło stosu rekurencyjnego emittera.
    validate_program(program)?;
    let mut ctx = Ctx::new(program, lang);
    let mut out = String::new();
    match lang {
        Language::C => {
            out.push_str("#include <stdio.h>\n#include <stdbool.h>\n#include <math.h>\n#include <string.h>\n\n");
        }
        Language::Cpp => {
            out.push_str("#include <iostream>\n#include <string>\n#include <cmath>\n#include <vector>\n#include <map>\n#include <algorithm>\n#include <stdexcept>\n#include <cctype>\n\n");
        }
        _ => {}
    }
    let brace = matches!(
        lang,
        Language::Rust | Language::Kotlin | Language::C | Language::Cpp
    );
    if brace {
        for item in &program.items {
            if let Item::Function(f) = item {
                out.push_str(&ctx.function(f)?);
                out.push('\n');
            }
        }
        if program.has_top_level() {
            let header = match lang {
                Language::Rust => "fn main() {",
                Language::Kotlin => "fun main() {",
                Language::C | Language::Cpp => "int main() {",
                _ => unreachable!(),
            };
            out.push_str(header);
            out.push('\n');
            ctx.reset_vars();
            ctx.reassigned.clear();
            for item in &program.items {
                if let Item::Stmt(s) = item {
                    Ctx::collect_reassigned(std::slice::from_ref(s), &mut ctx.reassigned);
                }
            }
            for item in &program.items {
                if let Item::Stmt(s) = item {
                    out.push_str(&ctx.stmt(s, 1)?);
                }
            }
            if matches!(lang, Language::C | Language::Cpp) {
                out.push_str("    return 0;\n");
            }
            out.push_str("}\n");
        }
    } else {
        ctx.reset_vars();
        ctx.reassigned.clear();
        for item in &program.items {
            if let Item::Stmt(s) = item {
                Ctx::collect_reassigned(std::slice::from_ref(s), &mut ctx.reassigned);
            }
        }
        for item in &program.items {
            match item {
                Item::Function(f) => {
                    out.push_str(&ctx.function(f)?);
                    out.push('\n');
                }
                Item::Stmt(s) => out.push_str(&ctx.stmt(s, 0)?),
            }
        }
    }
    if out.is_empty() {
        out.push('\n');
    }
    if out.len() > MAX_OUTPUT_BYTES {
        return Err(Error::msg(&format!(
            "generated code too large: {} bytes (limit {MAX_OUTPUT_BYTES})",
            out.len()
        )));
    }
    Ok(out)
}

/// Walidacja IR przed emisją (iteracyjnie, bez rekurencji):
/// głębokość drzewa, allowlista operatorów i metod, kształt
/// identyfikatorów i literałów liczbowych.
fn validate_program(program: &Program) -> Result<(), Error> {
    const MAX_TREE_DEPTH: usize = 160; // zagnieżdżenie instrukcji + łańcuch operatorów
    const MAX_NODES: usize = 1_000_000;
    enum Node<'a> {
        Expr(&'a Expr, usize),
        Stmt(&'a Stmt, usize),
        Type(&'a Type, usize),
    }
    fn valid_ident(name: &str) -> bool {
        !name.is_empty()
            && name.len() <= 256
            && name.split("::").all(|part| {
                !part.is_empty()
                    && part
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
                    && part
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
            })
    }
    fn valid_number(n: &str, float: bool) -> bool {
        let body = n.strip_prefix('-').unwrap_or(n);
        if body.is_empty() || body.len() > 129 {
            return false;
        }
        let mut parts = body.split('.');
        let int_part = parts.next().unwrap_or("");
        if int_part.is_empty() || !int_part.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        match parts.next() {
            None => true,
            Some(frac) => {
                float
                    && parts.next().is_none()
                    && !frac.is_empty()
                    && frac.bytes().all(|b| b.is_ascii_digit())
            }
        }
    }
    fn check_ident(name: &str) -> Result<(), Error> {
        if valid_ident(name) {
            Ok(())
        } else {
            Err(Error::msg(&format!("invalid identifier in IR: {name:?}")))
        }
    }
    fn check_op(op: &Option<String>) -> Result<(), Error> {
        match op.as_deref() {
            None | Some("+" | "-" | "*" | "/" | "%") => Ok(()),
            Some(other) => Err(Error::msg(&format!("invalid assignment operator in IR: {other:?}"))),
        }
    }
    let mut stack: Vec<Node> = Vec::new();
    for item in &program.items {
        match item {
            Item::Function(f) => {
                check_ident(&f.name)?;
                for (name, ty) in &f.params {
                    check_ident(name)?;
                    if let Some(t) = ty {
                        stack.push(Node::Type(t, 1));
                    }
                }
                if let Some(t) = &f.ret {
                    stack.push(Node::Type(t, 1));
                }
                for stmt in &f.body {
                    stack.push(Node::Stmt(stmt, 1));
                }
            }
            Item::Stmt(stmt) => stack.push(Node::Stmt(stmt, 1)),
        }
    }
    let mut nodes = 0usize;
    while let Some(node) = stack.pop() {
        nodes += 1;
        if nodes > MAX_NODES {
            return Err(Error::msg("program too large (node limit)"));
        }
        match node {
            Node::Type(ty, depth) => {
                if depth > MAX_TREE_DEPTH {
                    return Err(Error::msg("type nesting too deep"));
                }
                match ty {
                    Type::List(e) => stack.push(Node::Type(e, depth + 1)),
                    Type::Dict(k, v) => {
                        stack.push(Node::Type(k, depth + 1));
                        stack.push(Node::Type(v, depth + 1));
                    }
                    _ => {}
                }
            }
            Node::Expr(expr, depth) => {
                if depth > MAX_TREE_DEPTH {
                    return Err(Error::msg(&format!(
                        "expression nesting too deep (limit {MAX_TREE_DEPTH})"
                    )));
                }
                let d = depth + 1;
                match expr {
                    Expr::Int(n) => {
                        if !valid_number(n, false) {
                            return Err(Error::msg(&format!("invalid int literal in IR: {n:?}")));
                        }
                    }
                    Expr::Float(n) => {
                        if !valid_number(n, true) {
                            return Err(Error::msg(&format!("invalid float literal in IR: {n:?}")));
                        }
                    }
                    Expr::Var(name) => check_ident(name)?,
                    Expr::Call(name, args) => {
                        check_ident(name)?;
                        for a in args {
                            stack.push(Node::Expr(a, d));
                        }
                    }
                    Expr::Interp(parts) => {
                        for part in parts {
                            if let Part::Expr(e) = part {
                                stack.push(Node::Expr(e, d));
                            }
                        }
                    }
                    Expr::Bin(l, op, r) => {
                        if !["+", "-", "*", "/", "%", "//", "**", "==", "!=", "<", ">",
                              "<=", ">=", "&&", "||"]
                            .contains(&op.as_str())
                        {
                            return Err(Error::msg(&format!("invalid operator in IR: {op:?}")));
                        }
                        stack.push(Node::Expr(l, d));
                        stack.push(Node::Expr(r, d));
                    }
                    Expr::Unary(op, inner) => {
                        if !["-", "!"].contains(&op.as_str()) {
                            return Err(Error::msg(&format!("invalid unary operator in IR: {op:?}")));
                        }
                        stack.push(Node::Expr(inner, d));
                    }
                    Expr::List(items) => {
                        for i in items {
                            stack.push(Node::Expr(i, d));
                        }
                    }
                    Expr::Dict(pairs) => {
                        for (k, v) in pairs {
                            stack.push(Node::Expr(k, d));
                            stack.push(Node::Expr(v, d));
                        }
                    }
                    Expr::Index(obj, idx) => {
                        stack.push(Node::Expr(obj, d));
                        stack.push(Node::Expr(idx, d));
                    }
                    Expr::Method(obj, m, args) => {
                        if !["upper", "lower", "trim", "split", "join", "replace",
                              "contains", "starts_with", "ends_with", "append", "pop",
                              "len", "keys", "values", "sort", "reverse"]
                            .contains(&m.as_str())
                        {
                            return Err(Error::msg(&format!("invalid method in IR: {m:?}")));
                        }
                        stack.push(Node::Expr(obj, d));
                        for a in args {
                            stack.push(Node::Expr(a, d));
                        }
                    }
                    Expr::Str(_) | Expr::Bool(_) => {}
                }
            }
            Node::Stmt(stmt, depth) => {
                if depth > MAX_TREE_DEPTH {
                    return Err(Error::msg(&format!(
                        "statement nesting too deep (limit {MAX_TREE_DEPTH})"
                    )));
                }
                let d = depth + 1;
                match stmt {
                    Stmt::Let { name, ty, value } => {
                        check_ident(name)?;
                        if let Some(t) = ty {
                            stack.push(Node::Type(t, d));
                        }
                        stack.push(Node::Expr(value, d));
                    }
                    Stmt::Assign { name, op, value } => {
                        check_ident(name)?;
                        check_op(op)?;
                        stack.push(Node::Expr(value, d));
                    }
                    Stmt::Print { args, .. } => {
                        for a in args {
                            stack.push(Node::Expr(a, d));
                        }
                    }
                    Stmt::If { cond, then, els } => {
                        stack.push(Node::Expr(cond, d));
                        for st in then.iter().chain(els) {
                            stack.push(Node::Stmt(st, d));
                        }
                    }
                    Stmt::While { cond, body } => {
                        stack.push(Node::Expr(cond, d));
                        for st in body {
                            stack.push(Node::Stmt(st, d));
                        }
                    }
                    Stmt::ForRange { var, start, end, step, body } => {
                        check_ident(var)?;
                        stack.push(Node::Expr(start, d));
                        stack.push(Node::Expr(end, d));
                        if let Some(step) = step {
                            stack.push(Node::Expr(step, d));
                        }
                        for st in body {
                            stack.push(Node::Stmt(st, d));
                        }
                    }
                    Stmt::ForEach { var, iter, body } => {
                        check_ident(var)?;
                        stack.push(Node::Expr(iter, d));
                        for st in body {
                            stack.push(Node::Stmt(st, d));
                        }
                    }
                    Stmt::Return(value) => {
                        if let Some(e) = value {
                            stack.push(Node::Expr(e, d));
                        }
                    }
                    Stmt::ExprStmt(e) | Stmt::Throw(e) => stack.push(Node::Expr(e, d)),
                    Stmt::Try { body, err_var, handler, finally } => {
                        if let Some(name) = err_var {
                            check_ident(name)?;
                        }
                        for st in body.iter().chain(handler).chain(finally) {
                            stack.push(Node::Stmt(st, d));
                        }
                    }
                    Stmt::SetIndex { target, index, op, value } => {
                        check_op(op)?;
                        stack.push(Node::Expr(target, d));
                        stack.push(Node::Expr(index, d));
                        stack.push(Node::Expr(value, d));
                    }
                    Stmt::Break | Stmt::Continue | Stmt::Comment(_) => {}
                }
            }
        }
    }
    Ok(())
}


/// Kontekst literalu stringa przy emisji (patrz Ctx::escape_ctx).
#[derive(Clone, Copy, PartialEq)]
enum Esc {
    /// Zwykły string "..." (dla Ruby/Kotlin escapowanie #/$ robi język).
    Plain,
    /// Python f"..." — klamry literalne podwajane.
    FString,
    /// Rust format!/println! — klamry literalne podwajane.
    RustFormat,
    /// C printf("...") — % podwajane.
    Printf,
    /// JS `...` — ` i ${ escapowane.
    Template,
}

/// Słowa kluczowe języka docelowego + nazwy wbudowane, których
/// emitter sam używa (przykrycie ich zmieniłoby znaczenie kodu).
fn is_reserved(lang: Language, name: &str) -> bool {
    let words: &[&str] = match lang {
        Language::Rust => &[
            "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else",
            "enum", "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop",
            "match", "mod", "move", "mut", "pub", "ref", "return", "self", "Self", "static",
            "struct", "super", "trait", "true", "type", "unsafe", "use", "where", "while",
            "abstract", "become", "box", "do", "final", "macro", "override", "priv",
            "typeof", "unsized", "virtual", "yield", "try", "union", "gen",
            "format", "println", "print", "vec", "panic",
        ],
        Language::Python => &[
            "False", "None", "True", "and", "as", "assert", "async", "await", "break",
            "class", "continue", "def", "del", "elif", "else", "except", "finally", "for",
            "from", "global", "if", "import", "in", "is", "lambda", "nonlocal", "not", "or",
            "pass", "raise", "return", "try", "while", "with", "yield", "match", "case",
            "print", "range", "len", "list", "dict", "str", "int", "float", "abs", "min",
            "max", "round", "sorted", "reversed", "Exception",
        ],
        Language::Ruby => &[
            "alias", "and", "begin", "BEGIN", "break", "case", "class", "def", "do", "else",
            "elsif", "end", "END", "ensure", "false", "for", "if", "in", "module", "next",
            "nil", "not", "or", "redo", "rescue", "retry", "return", "self", "super", "then",
            "true", "undef", "unless", "until", "when", "while", "yield",
            "puts", "print", "raise",
        ],
        Language::JavaScript => &[
            "break", "case", "catch", "class", "const", "continue", "debugger", "default",
            "delete", "do", "else", "export", "extends", "false", "finally", "for",
            "function", "if", "import", "in", "instanceof", "new", "null", "return",
            "super", "switch", "this", "throw", "true", "try", "typeof", "var", "void",
            "while", "with", "yield", "let", "static", "enum", "await", "implements",
            "package", "protected", "interface", "private", "public", "abstract", "boolean",
            "byte", "char", "double", "final", "float", "goto", "int", "long", "native",
            "short", "synchronized", "transient", "volatile", "arguments", "eval",
            "console", "process", "Math", "Object", "Number", "String", "Boolean", "Array",
            "JSON", "undefined", "NaN", "Infinity",
        ],
        Language::Kotlin => &[
            "as", "break", "class", "continue", "do", "else", "false", "for", "fun", "if",
            "in", "interface", "is", "null", "object", "package", "return", "super", "this",
            "throw", "true", "try", "typealias", "typeof", "val", "var", "when", "while",
            "by", "catch", "constructor", "delegate", "dynamic", "field", "finally", "get",
            "import", "init", "param", "property", "receiver", "set", "setparam", "where",
            "actual", "abstract", "annotation", "companion", "const", "crossinline", "data",
            "enum", "expect", "external", "final", "infix", "inline", "inner", "internal",
            "lateinit", "noinline", "open", "operator", "out", "override", "private",
            "protected", "public", "reified", "sealed", "suspend", "tailrec", "vararg", "it",
            "println", "print", "Math", "Exception", "Regex",
        ],
        Language::C => &[
            "auto", "break", "case", "char", "const", "continue", "default", "do", "double",
            "else", "enum", "extern", "float", "for", "goto", "if", "inline", "int", "long",
            "register", "restrict", "return", "short", "signed", "sizeof", "static",
            "struct", "switch", "typedef", "union", "unsigned", "void", "volatile", "while",
            "bool", "true", "false", "NULL",
            "printf", "puts", "strlen", "pow", "fabs", "fmin", "fmax", "round", "sqrt",
            "floor", "ceil", "sin", "cos", "tan", "log", "exp",
        ],
        Language::Cpp => &[
            "alignas", "alignof", "and", "asm", "auto", "bool", "break", "case", "catch",
            "char", "class", "concept", "const", "constexpr", "consteval", "constinit",
            "continue", "co_await", "co_return", "co_yield", "decltype", "default", "delete",
            "do", "double", "else", "enum", "explicit", "export", "extern", "false", "float",
            "for", "friend", "goto", "if", "inline", "int", "long", "mutable", "namespace",
            "new", "noexcept", "nullptr", "operator", "private", "protected", "public",
            "register", "requires", "return", "short", "signed", "sizeof", "static",
            "static_assert", "struct", "switch", "template", "this", "throw", "true", "try",
            "typedef", "typeid", "typename", "union", "unsigned", "using", "virtual", "void",
            "volatile", "wchar_t", "while", "override", "final", "import", "module",
            "std", "cout", "endl", "string", "vector", "map", "runtime_error", "exception",
            "to_string", "printf", "puts", "pow", "fabs", "fmin", "fmax", "round", "sqrt",
            "floor", "ceil", "sin", "cos", "tan", "log", "exp",
        ],
    };
    words.contains(&name)
}

struct Ctx {
    lang: Language,
    /// typy zmiennych bieżącego zakresu
    vars: HashMap<String, Type>,
    /// zmienne przypisywane po deklaracji (let mut / var)
    reassigned: HashSet<String>,
    /// typy zwracane funkcji
    func_ret: HashMap<String, Type>,
}

impl Ctx {
    fn new(program: &Program, lang: Language) -> Self {
        let mut func_ret = HashMap::new();
        for item in &program.items {
            if let Item::Function(f) = item {
                let ty = f.ret.clone().unwrap_or_else(|| infer_ret(f));
                func_ret.insert(f.name.clone(), ty);
            }
        }
        Ctx { lang, vars: HashMap::new(), reassigned: HashSet::new(), func_ret }
    }

    fn reset_vars(&mut self) {
        self.vars.clear();
    }

    fn collect_reassigned(stmts: &[Stmt], set: &mut HashSet<String>) {
        for s in stmts {
            match s {
                Stmt::Assign { name, .. } => {
                    set.insert(name.clone());
                }
                Stmt::If { then, els, .. } => {
                    Self::collect_reassigned(then, set);
                    Self::collect_reassigned(els, set);
                }
                Stmt::While { body, .. } | Stmt::ForRange { body, .. } | Stmt::ForEach { body, .. } => {
                    Self::collect_reassigned(body, set);
                }
                Stmt::Try { body, handler, finally, .. } => {
                    Self::collect_reassigned(body, set);
                    Self::collect_reassigned(handler, set);
                    Self::collect_reassigned(finally, set);
                }
                Stmt::SetIndex { target, .. } => {
                    if let Expr::Var(n) = target { set.insert(n.clone()); }
                }
                Stmt::ExprStmt(Expr::Method(obj, m, _)) if m == "append" || m == "pop" || m == "sort" || m == "reverse" => {
                    if let Expr::Var(n) = &**obj { set.insert(n.clone()); }
                }
                _ => {}
            }
        }
    }

    fn expr_type(&self, e: &Expr) -> Option<Type> {
        match e {
            Expr::Int(_) => Some(Type::Int),
            Expr::Float(_) => Some(Type::Float),
            Expr::Str(_) | Expr::Interp(_) => Some(Type::Str),
            Expr::Bool(_) => Some(Type::Bool),
            Expr::Var(name) => self.vars.get(name).cloned(),
            Expr::Unary(op, inner) => {
                if op == "!" {
                    Some(Type::Bool)
                } else {
                    self.expr_type(inner)
                }
            }
            Expr::Bin(l, op, r) => {
                // Typy poddrzew liczymy raz: ponowne wołanie expr_type
                // na tym samym poddrzewie dawało czas wykładniczy
                // względem głębokości (łańcuch 50 operatorów wisiał).
                match op.as_str() {
                    "==" | "!=" | "<" | ">" | "<=" | ">=" | "&&" | "||" => Some(Type::Bool),
                    _ => {
                        let lt = self.expr_type(l);
                        let rt = self.expr_type(r);
                        if op == "+" && (lt == Some(Type::Str) || rt == Some(Type::Str)) {
                            Some(Type::Str)
                        } else if lt == Some(Type::Float) || rt == Some(Type::Float) {
                            Some(Type::Float)
                        } else {
                            Some(Type::Int)
                        }
                    }
                }
            }
            Expr::Call(name, args) => match name.as_str() {
                "len" | "count" => Some(Type::Int),
                "abs" => args.first().and_then(|a| self.expr_type(a)),
                "sqrt" | "floor" | "ceil" | "round" | "pow" | "sin" | "cos" | "tan" | "log" | "exp" => Some(Type::Float),
                "min" | "max" => args.first().and_then(|a| self.expr_type(a)),
                "int" | "parseInt" => Some(Type::Int),
                "float" | "parseFloat" => Some(Type::Float),
                "str" | "String" => Some(Type::Str),
                _ => self.func_ret.get(name).cloned(),
            },
            Expr::List(items) => Some(Type::list_of(
                items.iter().filter_map(|i| self.expr_type(i))
                    .reduce(|a, b| Type::promote(&a, &b)).unwrap_or(Type::Int))),
            Expr::Dict(pairs) => Some(Type::Dict(
                Box::new(pairs.first().and_then(|(k, _)| self.expr_type(k)).unwrap_or(Type::Str)),
                Box::new(pairs.iter().filter_map(|(_, v)| self.expr_type(v))
                    .reduce(|a, b| Type::promote(&a, &b)).unwrap_or(Type::Int)))),
            Expr::Index(obj, _) => match self.expr_type(obj) {
                Some(Type::List(e)) => Some(*e),
                Some(Type::Dict(_, v)) => Some(*v),
                Some(Type::Str) => Some(Type::Str),
                _ => None,
            },
            Expr::Method(obj, m, _) => match m.as_str() {
                "len" => Some(Type::Int),
                "upper" | "lower" | "trim" | "replace" | "join" => Some(Type::Str),
                "contains" | "starts_with" | "ends_with" => Some(Type::Bool),
                "split" => Some(Type::list_of(Type::Str)),
                "pop" => match self.expr_type(obj) { Some(Type::List(e)) => Some(*e), _ => None },
                "keys" => match self.expr_type(obj) { Some(Type::Dict(k, _)) => Some(Type::list_of(*k)), _ => None },
                "values" => match self.expr_type(obj) { Some(Type::Dict(_, v)) => Some(Type::list_of(*v)), _ => None },
                _ => None,
            },
        }
    }

    fn type_name(&self, ty: &Type) -> String {
        match ty {
            Type::List(e) => return match self.lang {
                Language::Rust => format!("Vec<{}>", self.type_name(e)),
                Language::Kotlin => format!("MutableList<{}>", self.type_name(e)),
                Language::Cpp => format!("std::vector<{}>", self.type_name(e)),
                _ => String::new(),
            },
            Type::Dict(k, v) => return match self.lang {
                Language::Rust => format!("std::collections::HashMap<{}, {}>", self.type_name(k), self.type_name(v)),
                Language::Kotlin => format!("MutableMap<{}, {}>", self.type_name(k), self.type_name(v)),
                Language::Cpp => format!("std::map<{}, {}>", self.type_name(k), self.type_name(v)),
                _ => String::new(),
            },
            Type::Unknown => return match self.lang {
                Language::Rust => "i64".into(),
                Language::Kotlin => "Int".into(),
                Language::C | Language::Cpp => "long long".into(),
                _ => String::new(),
            },
            _ => {}
        }
        match (self.lang, ty) {
            (Language::Rust, Type::Int) => "i64",
            (Language::Rust, Type::Float) => "f64",
            (Language::Rust, Type::Str) => "&str",
            (Language::Rust, Type::Bool) => "bool",
            (Language::Rust, Type::Void) => "()",
            (Language::Kotlin, Type::Int) => "Int",
            (Language::Kotlin, Type::Float) => "Double",
            (Language::Kotlin, Type::Str) => "String",
            (Language::Kotlin, Type::Bool) => "Boolean",
            (Language::Kotlin, Type::Void) => "Unit",
            (Language::C, Type::Int) | (Language::Cpp, Type::Int) => "long long",
            (Language::C, Type::Float) | (Language::Cpp, Type::Float) => "double",
            (Language::C, Type::Str) => "const char*",
            (Language::Cpp, Type::Str) => "std::string",
            (Language::C, Type::Bool) | (Language::Cpp, Type::Bool) => "bool",
            (Language::C, Type::Void) | (Language::Cpp, Type::Void) => "void",
            _ => "",
        }.to_string()
    }

    /// Kontekst escapowania tekstu w literale stringa. Samo `"` i `\`
    /// nie wystarcza: tekst interpolacji musi nie móc wyjść z literalu
    /// ani wstrzyknąć wyrażenia w języku docelowym.
    fn escape(&self, s: &str) -> String {
        self.escape_ctx(s, Esc::Plain)
    }

    fn escape_ctx(&self, s: &str, ctx: Esc) -> String {
        let chars: Vec<char> = s.chars().collect();
        let mut out = String::new();
        for (i, &c) in chars.iter().enumerate() {
            let next = chars.get(i + 1).copied();
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\t' => out.push_str("\\t"),
                '\r' => out.push_str("\\r"),
                // f-string Pythona i format! Rusta: klamry literalne podwajamy,
                // inaczej tekst "{evil()}" wykonałby się jako interpolacja.
                '{' if matches!(ctx, Esc::FString | Esc::RustFormat) => out.push_str("{{"),
                '}' if matches!(ctx, Esc::FString | Esc::RustFormat) => out.push_str("}}"),
                // printf: % w tekście nie może stać się specyfikatorem
                // formatu (%s/%n bez argumentów = format-string vuln).
                '%' if ctx == Esc::Printf => out.push_str("%%"),
                '`' if ctx == Esc::Template => out.push_str("\\`"),
                // Template literal JS: ${ w tekście to interpolacja.
                '$' if ctx == Esc::Template && next == Some('{') => out.push_str("\\$"),
                // Kotlin: każdy $ w stringu zaczyna szablon.
                '$' if self.lang == Language::Kotlin => out.push_str("\\$"),
                // Ruby: #{, #$ i #@ interpolują w stringu "...".
                '#' if self.lang == Language::Ruby
                    && matches!(next, Some('{') | Some('$') | Some('@')) =>
                {
                    out.push_str("\\#")
                }
                // Znaki sterujące, separatory linii i bidi-override
                // (Trojan Source) kodujemy escape'em, nigdy surowe:
                // surowy U+2028/\r kończy linię/komentarz w części
                // języków i pozwala wyjść z literalu/komentarza.
                c if c.is_control()
                    || matches!(
                        c,
                        '\u{2028}' | '\u{2029}' | '\u{0085}' | '\u{202a}'..='\u{202e}'
                            | '\u{2066}'..='\u{2069}'
                    ) =>
                {
                    out.push_str(&self.escape_char(c));
                }
                _ => out.push(c),
            }
        }
        out
    }

    /// Escape jednego znaku sterującego/niebezpiecznego, składnia
    /// zależna od języka. C/C++: 3-cyfrowy oktal (jednoznaczny,
    /// w odróżnieniu od \x, które zjada kolejne cyfry hex, i \0
    /// przed cyfrą). Pozostałe: \xHH / \uHHHH / \u{...} o stałej
    /// długości, więc następny znak nie jest wchłaniany.
    fn escape_char(&self, c: char) -> String {
        let n = c as u32;
        match self.lang {
            Language::Rust => format!("\\u{{{n:x}}}"),
            Language::C | Language::Cpp => {
                if n < 0x100 {
                    format!("\\{n:03o}")
                } else {
                    // U+2028 itd. w stringu C to zwykłe bajty UTF-8,
                    // nie terminator linii — zostają surowe.
                    c.to_string()
                }
            }
            Language::Kotlin => format!("\\u{n:04x}"),
            Language::Python | Language::JavaScript | Language::Ruby => {
                if n < 0x100 {
                    format!("\\x{n:02x}")
                } else {
                    format!("\\u{n:04x}")
                }
            }
        }
    }

    /// Komentarz emitowany jako jedna linia: znaki sterujące,
    /// separatory linii i bidi zamieniamy na spacje, żeby treść
    /// komentarza (np. z \r albo U+2028) nie wyszła poza komentarz
    /// i nie stała się kodem w języku docelowym.
    fn sanitize_comment(&self, text: &str) -> String {
        text.chars()
            .map(|c| {
                if c.is_control()
                    || matches!(
                        c,
                        '\u{2028}' | '\u{2029}' | '\u{0085}' | '\u{202a}'..='\u{202e}'
                            | '\u{2066}'..='\u{2069}'
                    )
                {
                    ' '
                } else {
                    c
                }
            })
            .collect::<String>()
            .trim_end()
            .to_string()
    }

    /// Nazwa emitowana w języku docelowym: słowa kluczowe i nazwy
    /// wbudowane używane przez emitter dostają sufiks `_` (zmienna
    /// `fn` z Pythona nie może dać `let fn` w Rust, funkcja `print`
    /// nie może przykryć generowanych wywołań print), `$` zamieniamy
    /// na `_dollar_` (Ruby $global / a$b), a `::` zostaje tylko tam,
    /// gdzie jest składnią (Rust/C++), indziej łączy `__`.
    /// Przemianowanie jest deterministyczne, więc definicja i użycia
    /// zgadzają się ze sobą.
    fn ident(&self, name: &str) -> String {
        let joiner = if matches!(self.lang, Language::Rust | Language::Cpp) {
            "::"
        } else {
            "__"
        };
        name.split("::")
            .map(|part| {
                let mut part = part.replace('$', "_dollar_");
                if part.is_empty() {
                    part = "_".to_string();
                }
                if is_reserved(self.lang, &part)
                    || (part == "main"
                        && matches!(
                            self.lang,
                            Language::Rust | Language::Kotlin | Language::C | Language::Cpp
                        ))
                {
                    part.push('_');
                }
                part
            })
            .collect::<Vec<_>>()
            .join(joiner)
    }


    fn expr(&mut self, e: &Expr) -> Result<String, Error> {
        Ok(match e {
            Expr::Int(n) => n.clone(),
            Expr::Float(n) => {
                if n.contains('.') {
                    n.clone()
                } else {
                    format!("{n}.0")
                }
            }
            Expr::Str(s) => format!("\"{}\"", self.escape(s)),
            Expr::Bool(b) => match self.lang {
                Language::Python => if *b { "True" } else { "False" }.into(),
                _ => b.to_string(),
            },
            Expr::Var(name) => self.ident(name),
            Expr::Interp(parts) => self.interp(parts)?,
            Expr::Unary(op, inner) => {
                let inner = self.expr(inner)?;
                match (self.lang, op.as_str()) {
                    (Language::Python, "!") => format!("(not {inner})"),
                    _ => format!("({op}{inner})"),
                }
            }
            Expr::Call(name, args) => self.call(name, args)?,
            Expr::List(items) => {
                if self.lang == Language::C {
                    return Err(Error::msg("unsupported for C: list literal (no dynamic arrays)"));
                }
                let mut parts = Vec::new();
                for i in items { parts.push(self.expr(i)?); }
                match self.lang {
                    Language::Rust => format!("vec![{}]", parts.join(", ")),
                    Language::Kotlin => format!("mutableListOf({})", parts.join(", ")),
                    Language::Cpp => {
                        let elem = self.expr_type(e);
                        let et = match elem { Some(Type::List(el)) => self.type_name(&el), _ => "long long".into() };
                        format!("std::vector<{et}>{{{}}}", parts.join(", "))
                    }
                    _ => format!("[{}]", parts.join(", ")),
                }
            }
            Expr::Dict(pairs) => {
                if self.lang == Language::C {
                    return Err(Error::msg("unsupported for C: dict literal (no maps)"));
                }
                let mut parts = Vec::new();
                for (k, v) in pairs {
                    let kc = self.expr(k)?;
                    let vc = self.expr(v)?;
                    parts.push(match self.lang {
                        Language::Rust => format!("({kc}, {vc})"),
                        Language::Kotlin => format!("{kc} to {vc}"),
                        Language::JavaScript => format!("{kc}: {vc}"),
                        Language::Cpp => format!("{{{kc}, {vc}}}"),
                        _ => format!("{kc}: {vc}"),
                    });
                }
                match self.lang {
                    Language::Rust => format!("std::collections::HashMap::from([{}])", parts.join(", ")),
                    Language::Kotlin => format!("mutableMapOf({})", parts.join(", ")),
                    Language::Cpp => {
                        let (kt, vt) = match self.expr_type(e) {
                            Some(Type::Dict(k, v)) => (self.type_name(&k), self.type_name(&v)),
                            _ => ("std::string".into(), "long long".into()),
                        };
                        format!("std::map<{kt}, {vt}>{{{}}}", parts.join(", "))
                    }
                    Language::Ruby => format!("{{{}}}", parts.join(", ")),
                    _ => format!("{{{}}}", parts.join(", ")),
                }
            }
            Expr::Index(obj, idx) => {
                let oc = self.expr(obj)?;
                let ic = self.expr(idx)?;
                let obj_ty = self.expr_type(obj);
                match self.lang {
                    Language::Rust => match obj_ty {
                        Some(Type::Dict(_, _)) => format!("{oc}[&{ic}]"),
                        Some(Type::Str) => format!("{oc}.chars().nth({ic} as usize).unwrap().to_string()"),
                        _ => format!("{oc}[{ic} as usize]"),
                    },
                    Language::Kotlin => match obj_ty {
                        Some(Type::Dict(_, _)) => format!("{oc}[{ic}]!!"),
                        _ => format!("{oc}[{ic}.toInt()]"),
                    },
                    Language::Ruby => format!("{oc}[{ic}]"),
                    _ => format!("{oc}[{ic}]"),
                }
            }
            Expr::Method(obj, m, args) => self.method(obj, m, args)?,
            Expr::Bin(l, op, r) => {
                let lt = self.expr_type(l);
                let rt = self.expr_type(r);
                let mut ls = self.expr(l)?;
                let mut rs = self.expr(r)?;
                if ["+", "-", "*", "/", "%", "<", ">", "<=", ">=", "==", "!="].contains(&op.as_str()) {
                    match (&lt, &rt) {
                        (Some(Type::Float), Some(Type::Int)) => {
                            rs = match self.lang {
                                Language::Rust => format!("({rs} as f64)"),
                                Language::Kotlin => format!("({rs}).toDouble()"),
                                Language::C | Language::Cpp => format!("(double)({rs})"),
                                _ => rs,
                            };
                        }
                        (Some(Type::Int), Some(Type::Float)) => {
                            ls = match self.lang {
                                Language::Rust => format!("({ls} as f64)"),
                                Language::Kotlin => format!("({ls}).toDouble()"),
                                Language::C | Language::Cpp => format!("(double)({ls})"),
                                _ => ls,
                            };
                        }
                        _ => {}
                    }
                }
                if op == "**" {
                    return Ok(match self.lang {
                        Language::Python | Language::JavaScript | Language::Ruby => {
                            format!("({ls} ** {rs})")
                        }
                        Language::Rust => {
                            if lt == Some(Type::Float) {
                                format!("({ls}).powf({rs} as f64)")
                            } else {
                                format!("({ls}).pow({rs} as u32)")
                            }
                        }
                        Language::Kotlin => {
                            format!("Math.pow(({ls}).toDouble(), ({rs}).toDouble())")
                        }
                        Language::C | Language::Cpp => format!("pow({ls}, {rs})"),
                    });
                }
                if op == "+" && (lt == Some(Type::Str) || rt == Some(Type::Str)) {
                    return Ok(match self.lang {
                        Language::Rust => format!("format!(\"{{}}{{}}\", {ls}, {rs})"),
                        Language::C => {
                            return Err(Error::msg(
                                "unsupported for C: string concatenation with '+'",
                            ))
                        }
                        Language::Kotlin => format!("({ls}.toString() + {rs}.toString())"),
                        _ => format!("({ls} + {rs})"),
                    });
                }
                let op_out = match (self.lang, op.as_str()) {
                    (Language::Python, "&&") => "and",
                    (Language::Python, "||") => "or",
                    (_, "//") if self.lang != Language::Python => "/",
                    _ => op.as_str(),
                };
                // Dzielenie całkowite w JS: Math.trunc, żeby nie zgubić semantyki
                if op == "//" && self.lang == Language::JavaScript {
                    return Ok(format!("Math.trunc({ls} / {rs})"));
                }
                format!("({ls} {op_out} {rs})")
            }
        })
    }


    fn call(&mut self, name: &str, args: &[Expr]) -> Result<String, Error> {
        let mut parts = Vec::new();
        for a in args { parts.push(self.expr(a)?); }
        let a0 = parts.first().cloned().unwrap_or_default();
        let joined = parts.join(", ");
        Ok(match name {
            "len" | "count" => match self.lang {
                Language::Python => format!("len({a0})"),
                Language::Ruby => format!("{a0}.length"),
                Language::JavaScript => format!("{a0}.length"),
                Language::Kotlin => {
                    let t = args.first().and_then(|a| self.expr_type(a));
                    if t == Some(Type::Str) { format!("{a0}.length") } else { format!("{a0}.size") }
                }
                Language::Rust => format!("({a0}.len() as i64)"),
                Language::C => format!("(long long)strlen({a0})"),
                Language::Cpp => format!("(long long){a0}.size()"),
            },
            "abs" => match self.lang {
                Language::Python => format!("abs({a0})"),
                Language::Ruby => format!("({a0}).abs"),
                Language::JavaScript => format!("Math.abs({a0})"),
                Language::Kotlin => format!("Math.abs({a0})"),
                Language::Rust => {
                    let t = args.first().and_then(|a| self.expr_type(a));
                    if t == Some(Type::Float) { format!("(({a0}) as f64).abs()") } else { format!("(({a0}) as i64).abs()") }
                }
                Language::C | Language::Cpp => format!("fabs({a0})"),
            },
            "sqrt" | "floor" | "ceil" | "sin" | "cos" | "tan" | "log" | "exp" => match self.lang {
                Language::Python => format!("__import__(\"math\").{name}({a0})"),
                Language::Ruby => format!("Math.{name}({a0})"),
                Language::JavaScript => format!("Math.{name}({a0})"),
                Language::Kotlin => format!("Math.{name}(({a0}).toDouble())"),
                Language::Rust => format!("(({a0}) as f64).{name}()"),
                Language::C | Language::Cpp => format!("{name}({a0})"),
            },
            "round" => match self.lang {
                Language::Python => format!("round({a0})"),
                Language::Ruby => format!("({a0}).round"),
                Language::JavaScript => format!("Math.round({a0})"),
                Language::Kotlin => format!("Math.round(({a0}).toDouble())"),
                Language::Rust => format!("(({a0}) as f64).round()"),
                Language::C | Language::Cpp => format!("round({a0})"),
            },
            "pow" => {
                let a1 = parts.get(1).cloned().unwrap_or_else(|| "2".into());
                match self.lang {
                    Language::Python | Language::Ruby | Language::JavaScript => format!("({a0} ** {a1})"),
                    Language::Kotlin => format!("Math.pow(({a0}).toDouble(), ({a1}).toDouble())"),
                    Language::Rust => format!("(({a0}) as f64).powf(({a1}) as f64)"),
                    Language::C | Language::Cpp => format!("pow({a0}, {a1})"),
                }
            }
            "min" | "max" => match self.lang {
                Language::Python => format!("{name}({joined})"),
                Language::Ruby => format!("[{joined}].{name}"),
                Language::JavaScript => format!("Math.{name}({joined})"),
                Language::Kotlin => format!("{name}Of({joined})"),
                Language::Rust => {
                    // fold: a.min(b).min(c)
                    let mut it = parts.iter();
                    let first = it.next().cloned().unwrap_or_default();
                    it.fold(first, |acc, x| format!("({acc}).{name}({x})"))
                }
                Language::C | Language::Cpp => {
                    let f = if name == "min" { "fmin" } else { "fmax" };
                    let mut it = parts.iter();
                    let first = it.next().cloned().unwrap_or_default();
                    it.fold(first, |acc, x| format!("{f}({acc}, {x})"))
                }
            },
            "int" | "parseInt" => match self.lang {
                Language::Python => format!("int({a0})"),
                Language::Ruby => format!("({a0}).to_i"),
                Language::JavaScript => format!("Math.trunc({a0})"),
                Language::Kotlin => format!("({a0}).toInt()"),
                Language::Rust => format!("({a0} as i64)"),
                Language::C | Language::Cpp => format!("(long long)({a0})"),
            },
            "float" | "parseFloat" => match self.lang {
                Language::Python => format!("float({a0})"),
                Language::Ruby => format!("({a0}).to_f"),
                Language::JavaScript => format!("Number({a0})"),
                Language::Kotlin => format!("({a0}).toDouble()"),
                Language::Rust => format!("({a0} as f64)"),
                Language::C | Language::Cpp => format!("(double)({a0})"),
            },
            _ => format!("{}({joined})", self.ident(name)),
        })
    }

    fn method(&mut self, obj: &Expr, m: &str, args: &[Expr]) -> Result<String, Error> {
        let oc = self.expr(obj)?;
        let mut parts = Vec::new();
        for a in args { parts.push(self.expr(a)?); }
        let a0 = parts.first().cloned().unwrap_or_default();
        let a1 = parts.get(1).cloned().unwrap_or_default();
        if self.lang == Language::C {
            return Err(Error::msg(&format!("unsupported for C: method '.{m}()'")));
        }
        Ok(match (self.lang, m) {
            (_, "len") => self.call("len", std::slice::from_ref(obj))?,
            (Language::Python, "upper") => format!("{oc}.upper()"),
            (Language::Python, "lower") => format!("{oc}.lower()"),
            (Language::Python, "trim") => format!("{oc}.strip()"),
            (Language::Python, "split") => if parts.is_empty() { format!("{oc}.split()") } else { format!("{oc}.split({a0})") },
            (Language::Python, "join") => format!("{oc}.join({a0})"),
            (Language::Python, "replace") => format!("{oc}.replace({a0}, {a1})"),
            (Language::Python, "contains") => format!("({a0} in {oc})"),
            (Language::Python, "starts_with") => format!("{oc}.startswith({a0})"),
            (Language::Python, "ends_with") => format!("{oc}.endswith({a0})"),
            (Language::Python, "append") => format!("{oc}.append({a0})"),
            (Language::Python, "pop") => format!("{oc}.pop()"),
            (Language::Python, "keys") => format!("list({oc}.keys())"),
            (Language::Python, "values") => format!("list({oc}.values())"),
            (Language::Python, "sort") => format!("sorted({oc})"),
            (Language::Python, "reverse") => format!("list(reversed({oc}))"),
            (Language::Ruby, "upper") => format!("{oc}.upcase"),
            (Language::Ruby, "lower") => format!("{oc}.downcase"),
            (Language::Ruby, "trim") => format!("{oc}.strip"),
            (Language::Ruby, "split") => if parts.is_empty() { format!("{oc}.split") } else { format!("{oc}.split({a0})") },
            (Language::Ruby, "join") => format!("{oc}.join({a0})"),
            (Language::Ruby, "replace") => format!("{oc}.gsub({a0}, {a1})"),
            (Language::Ruby, "contains") => format!("{oc}.include?({a0})"),
            (Language::Ruby, "starts_with") => format!("{oc}.start_with?({a0})"),
            (Language::Ruby, "ends_with") => format!("{oc}.end_with?({a0})"),
            (Language::Ruby, "append") => format!("{oc}.push({a0})"),
            (Language::Ruby, "pop") => format!("{oc}.pop"),
            (Language::Ruby, "keys") => format!("{oc}.keys"),
            (Language::Ruby, "values") => format!("{oc}.values"),
            (Language::Ruby, "sort") => format!("{oc}.sort"),
            (Language::Ruby, "reverse") => format!("{oc}.reverse"),
            (Language::JavaScript, "upper") => format!("{oc}.toUpperCase()"),
            (Language::JavaScript, "lower") => format!("{oc}.toLowerCase()"),
            (Language::JavaScript, "trim") => format!("{oc}.trim()"),
            (Language::JavaScript, "split") => if parts.is_empty() { format!("{oc}.split(/\\s+/)") } else { format!("{oc}.split({a0})") },
            (Language::JavaScript, "join") => format!("{a0}.join({oc})"),
            (Language::JavaScript, "replace") => format!("{oc}.split({a0}).join({a1})"),
            (Language::JavaScript, "contains") => format!("{oc}.includes({a0})"),
            (Language::JavaScript, "starts_with") => format!("{oc}.startsWith({a0})"),
            (Language::JavaScript, "ends_with") => format!("{oc}.endsWith({a0})"),
            (Language::JavaScript, "append") => format!("{oc}.push({a0})"),
            (Language::JavaScript, "pop") => format!("{oc}.pop()"),
            (Language::JavaScript, "keys") => format!("Object.keys({oc})"),
            (Language::JavaScript, "values") => format!("Object.values({oc})"),
            (Language::JavaScript, "sort") => format!("[...{oc}].sort((a, b) => a - b)"),
            (Language::JavaScript, "reverse") => format!("[...{oc}].reverse()"),
            (Language::Kotlin, "upper") => format!("{oc}.uppercase()"),
            (Language::Kotlin, "lower") => format!("{oc}.lowercase()"),
            (Language::Kotlin, "trim") => format!("{oc}.trim()"),
            (Language::Kotlin, "split") => if parts.is_empty() { format!("{oc}.split(Regex(\"\\\\s+\")).toMutableList()") } else { format!("{oc}.split({a0}).toMutableList()") },
            (Language::Kotlin, "join") => format!("{a0}.joinToString({oc})"),
            (Language::Kotlin, "replace") => format!("{oc}.replace({a0}, {a1})"),
            (Language::Kotlin, "contains") => format!("{oc}.contains({a0})"),
            (Language::Kotlin, "starts_with") => format!("{oc}.startsWith({a0})"),
            (Language::Kotlin, "ends_with") => format!("{oc}.endsWith({a0})"),
            (Language::Kotlin, "append") => format!("{oc}.add({a0})"),
            (Language::Kotlin, "pop") => format!("{oc}.removeAt({oc}.size - 1)"),
            (Language::Kotlin, "keys") => format!("{oc}.keys.toMutableList()"),
            (Language::Kotlin, "values") => format!("{oc}.values.toMutableList()"),
            (Language::Kotlin, "sort") => format!("{oc}.sorted().toMutableList()"),
            (Language::Kotlin, "reverse") => format!("{oc}.reversed().toMutableList()"),
            (Language::Rust, "upper") => format!("{oc}.to_uppercase()"),
            (Language::Rust, "lower") => format!("{oc}.to_lowercase()"),
            (Language::Rust, "trim") => format!("{oc}.trim().to_string()"),
            (Language::Rust, "split") => if parts.is_empty() {
                format!("{oc}.split_whitespace().map(|s| s.to_string()).collect::<Vec<_>>()")
            } else {
                format!("{oc}.split({a0}).map(|s| s.to_string()).collect::<Vec<_>>()")
            },
            (Language::Rust, "join") => format!("{a0}.join({oc})"),
            (Language::Rust, "replace") => format!("{oc}.replace({a0}, {a1})"),
            (Language::Rust, "contains") => format!("{oc}.contains({a0})"),
            (Language::Rust, "starts_with") => format!("{oc}.starts_with({a0})"),
            (Language::Rust, "ends_with") => format!("{oc}.ends_with({a0})"),
            (Language::Rust, "append") => format!("{oc}.push({a0})"),
            (Language::Rust, "pop") => format!("{oc}.pop().unwrap()"),
            (Language::Rust, "keys") => format!("{oc}.keys().cloned().collect::<Vec<_>>()"),
            (Language::Rust, "values") => format!("{oc}.values().cloned().collect::<Vec<_>>()"),
            (Language::Rust, "sort") => format!("{{ let mut v = {oc}.clone(); v.sort(); v }}"),
            (Language::Rust, "reverse") => format!("{{ let mut v = {oc}.clone(); v.reverse(); v }}"),
            (Language::Cpp, "upper") => format!("[] (std::string v) {{ for (auto& c : v) c = std::toupper(c); return v; }}({oc})"),
            (Language::Cpp, "lower") => format!("[] (std::string v) {{ for (auto& c : v) c = std::tolower(c); return v; }}({oc})"),
            (Language::Cpp, "trim") => format!("[] (std::string v) {{ auto b = v.find_first_not_of(\" \\t\\n\\r\"); auto e = v.find_last_not_of(\" \\t\\n\\r\"); return b == std::string::npos ? std::string() : v.substr(b, e - b + 1); }}({oc})"),
            (Language::Cpp, "replace") => format!("[] (std::string v, const std::string& from, const std::string& to) {{ size_t p = 0; while ((p = v.find(from, p)) != std::string::npos) {{ v.replace(p, from.size(), to); p += to.size(); }} return v; }}({oc}, {a0}, {a1})"),
            (Language::Cpp, "starts_with") => format!("({oc}.rfind({a0}, 0) == 0)"),
            (Language::Cpp, "ends_with") => format!("({oc}.size() >= std::string({a0}).size() && {oc}.compare({oc}.size() - std::string({a0}).size(), std::string::npos, {a0}) == 0)"),
            (Language::Cpp, "append") => format!("{oc}.push_back({a0})"),
            (Language::Cpp, "pop") => format!("{oc}.back()"),
            (Language::Cpp, "contains") => format!("({oc}.find({a0}) != std::string::npos)"),
            (Language::Cpp, "sort") => format!("{{ auto v = {oc}; std::sort(v.begin(), v.end()); v; }}"),
            _ => return Err(Error::msg(&format!("unsupported for {}: method '.{m}()'", self.lang.name()))),
        })
    }

    fn interp(&mut self, parts: &[Part]) -> Result<String, Error> {
        match self.lang {
            Language::Python => {
                let mut s = String::from("f\"");
                for part in parts {
                    match part {
                        Part::Text(t) => s.push_str(&self.escape_ctx(t, Esc::FString)),
                        Part::Expr(e) => {
                            s.push('{');
                            s.push_str(&self.expr(e)?);
                            s.push('}');
                        }
                    }
                }
                s.push('"');
                Ok(s)
            }
            Language::JavaScript => {
                let mut s = String::from("`");
                for part in parts {
                    match part {
                        Part::Text(t) => s.push_str(&self.escape_ctx(t, Esc::Template)),
                        Part::Expr(e) => {
                            s.push_str("${");
                            s.push_str(&self.expr(e)?);
                            s.push('}');
                        }
                    }
                }
                s.push('`');
                Ok(s)
            }
            Language::Ruby => {
                let mut s = String::from("\"");
                for part in parts {
                    match part {
                        Part::Text(t) => s.push_str(&self.escape(t)),
                        Part::Expr(e) => {
                            s.push_str("#{");
                            s.push_str(&self.expr(e)?);
                            s.push('}');
                        }
                    }
                }
                s.push('"');
                Ok(s)
            }
            Language::Kotlin => {
                let mut s = String::from("\"");
                for part in parts {
                    match part {
                        Part::Text(t) => s.push_str(&self.escape(t)),
                        Part::Expr(e) => {
                            s.push_str("${");
                            s.push_str(&self.expr(e)?);
                            s.push('}');
                        }
                    }
                }
                s.push('"');
                Ok(s)
            }
            Language::Rust => {
                let (fmt, args) = self.format_parts(parts)?;
                if args.is_empty() {
                    Ok(format!("\"{fmt}\""))
                } else {
                    Ok(format!("format!(\"{fmt}\", {})", args.join(", ")))
                }
            }
            Language::Cpp => {
                // konkatenacja std::string
                let mut pieces = Vec::new();
                for part in parts {
                    match part {
                        Part::Text(t) => {
                            if !t.is_empty() {
                                pieces.push(format!("std::string(\"{}\")", self.escape(t)));
                            }
                        }
                        Part::Expr(e) => {
                            let ty = self.expr_type(e);
                            let code = self.expr(e)?;
                            pieces.push(match ty {
                                Some(Type::Str) => code,
                                _ => format!("std::to_string({code})"),
                            });
                        }
                    }
                }
                if pieces.is_empty() {
                    Ok("std::string(\"\")".into())
                } else {
                    Ok(format!("({})", pieces.join(" + ")))
                }
            }
            Language::C => Err(Error::msg(
                "unsupported for C: string interpolation outside printf",
            )),
        }
    }

    /// Części interpolacji -> (format Rust/printf-ish z {}, argumenty)
    fn format_parts(&mut self, parts: &[Part]) -> Result<(String, Vec<String>), Error> {
        let mut fmt = String::new();
        let mut args = Vec::new();
        for part in parts {
            match part {
                Part::Text(t) => fmt.push_str(&self.escape_ctx(t, Esc::RustFormat)),
                Part::Expr(e) => {
                    fmt.push_str("{}");
                    args.push(self.expr(e)?);
                }
            }
        }
        Ok((fmt, args))
    }

    fn print_stmt(&mut self, args: &[Expr], newline: bool, pad: &str) -> Result<String, Error> {
        let lang = self.lang;
        Ok(match lang {
            Language::Python => {
                let mut parts = Vec::new();
                for a in args {
                    parts.push(self.expr(a)?);
                }
                if newline {
                    format!("{pad}print({})\n", parts.join(", "))
                } else {
                    format!("{pad}print({}, end=\"\")\n", parts.join(", "))
                }
            }
            Language::Ruby => {
                if args.is_empty() {
                    format!("{pad}{}\n", if newline { "puts" } else { "print \"\"" })
                } else {
                    let mut out = String::new();
                    for a in args {
                        let code = self.expr(a)?;
                        out.push_str(&format!(
                            "{pad}{} {}\n",
                            if newline { "puts" } else { "print" },
                            code
                        ));
                    }
                    out
                }
            }
            Language::JavaScript => {
                let mut parts = Vec::new();
                for a in args {
                    parts.push(self.expr(a)?);
                }
                if newline {
                    format!("{pad}console.log({});\n", parts.join(", "))
                } else {
                    format!("{pad}process.stdout.write(String({}));\n", parts.join(" + \" \" + "))
                }
            }
            Language::Kotlin => {
                let name = if newline { "println" } else { "print" };
                if args.len() <= 1 {
                    let arg = match args.first() {
                        Some(a) => self.expr(a)?,
                        None => String::new(),
                    };
                    format!("{pad}{name}({arg})\n")
                } else {
                    let mut parts: Vec<Part> = Vec::new();
                    for (i, a) in args.iter().enumerate() {
                        if i > 0 {
                            parts.push(Part::Text(" ".into()));
                        }
                        parts.push(Part::Expr(Box::new(a.clone())));
                    }
                    let code = self.interp(&parts)?;
                    format!("{pad}{name}({code})\n")
                }
            }
            Language::Rust => {
                let name = if newline { "println!" } else { "print!" };
                if args.is_empty() {
                    format!("{pad}{name}(\"\");\n")
                } else if args.len() == 1 {
                    if let Expr::Interp(parts) = &args[0] {
                        let (fmt, fargs) = self.format_parts(parts)?;
                        if fargs.is_empty() {
                            format!("{pad}{name}(\"{fmt}\");\n")
                        } else {
                            format!("{pad}{name}(\"{fmt}\", {});\n", fargs.join(", "))
                        }
                    } else {
                        let code = self.expr(&args[0])?;
                        format!("{pad}{name}(\"{{}}\", {code});\n")
                    }
                } else {
                    let mut parts = Vec::new();
                    for a in args {
                        parts.push(self.expr(a)?);
                    }
                    let fmt = vec!["{}"; args.len()].join(" ");
                    format!("{pad}{name}(\"{fmt}\", {});\n", parts.join(", "))
                }
            }
            Language::C => {
                // printf z formatem dobranym do typów argumentów
                let mut fmt = String::new();
                let mut cargs = Vec::new();
                let flat: Vec<Expr> = if args.len() == 1 {
                    if let Expr::Interp(parts) = &args[0] {
                        let mut v = Vec::new();
                        for part in parts {
                            match part {
                                Part::Text(t) => v.push(Expr::Str(t.clone())),
                                Part::Expr(e) => v.push((**e).clone()),
                            }
                        }
                        v
                    } else {
                        args.to_vec()
                    }
                } else {
                    args.to_vec()
                };
                for (i, a) in flat.iter().enumerate() {
                    if i > 0 && args.len() > 1 {
                        fmt.push(' ');
                    }
                    match a {
                        Expr::Str(t) => fmt.push_str(&self.escape_ctx(t, Esc::Printf)),
                        _ => {
                            let ty = self.expr_type(a);
                            let code = self.expr(a)?;
                            match ty {
                                Some(Type::Float) => {
                                    fmt.push_str("%f");
                                    cargs.push(code);
                                }
                                Some(Type::Str) => {
                                    fmt.push_str("%s");
                                    cargs.push(code);
                                }
                                Some(Type::Bool) => {
                                    fmt.push_str("%s");
                                    cargs.push(format!("({code} ? \"true\" : \"false\")"));
                                }
                                _ => {
                                    fmt.push_str("%lld");
                                    cargs.push(format!("(long long)({code})"));
                                }
                            }
                        }
                    }
                }
                if newline {
                    fmt.push_str("\\n");
                }
                if cargs.is_empty() {
                    format!("{pad}printf(\"{fmt}\");\n")
                } else {
                    format!("{pad}printf(\"{fmt}\", {});\n", cargs.join(", "))
                }
            }
            Language::Cpp => {
                let mut out = format!("{pad}std::cout");
                if args.is_empty() && !newline {
                    out.push_str(" << \"\"");
                }
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        out.push_str(" << \" \"");
                    }
                    if let Expr::Interp(parts) = a {
                        for part in parts {
                            match part {
                                Part::Text(t) => {
                                    if !t.is_empty() {
                                        out.push_str(&format!(" << \"{}\"", self.escape(t)));
                                    }
                                }
                                Part::Expr(e) => {
                                    let code = self.expr(e)?;
                                    out.push_str(&format!(" << {code}"));
                                }
                            }
                        }
                    } else {
                        let ty = self.expr_type(a);
                        let code = self.expr(a)?;
                        if ty == Some(Type::Bool) {
                            out.push_str(&format!(" << ({code} ? \"true\" : \"false\")"));
                        } else {
                            out.push_str(&format!(" << {code}"));
                        }
                    }
                }
                if newline {
                    out.push_str(" << std::endl");
                }
                out.push_str(";\n");
                out
            }
        })
    }

    fn block(&mut self, stmts: &[Stmt], indent: usize) -> Result<String, Error> {
        let mut out = String::new();
        for s in stmts {
            out.push_str(&self.stmt(s, indent)?);
        }
        if out.is_empty() {
            let pad = "    ".repeat(indent);
            out.push_str(&match self.lang {
                Language::Python => format!("{pad}pass\n"),
                Language::Ruby => String::new(),
                _ => format!("{pad}// (pusto)\n"),
            });
        }
        Ok(out)
    }

    fn stmt(&mut self, stmt: &Stmt, indent: usize) -> Result<String, Error> {
        let pad = "    ".repeat(indent);
        let lang = self.lang;
        Ok(match stmt {
            Stmt::Comment(text) => {
                let prefix = match lang {
                    Language::Python | Language::Ruby => "#",
                    _ => "//",
                };
                let text = self.sanitize_comment(text);
                if text.is_empty() {
                    format!("{pad}{prefix}\n")
                } else {
                    format!("{pad}{prefix} {text}\n")
                }
            }
            Stmt::Let { name, ty, value } => {
                let inferred = ty.clone().or_else(|| self.expr_type(value));
                if let Some(t) = &inferred {
                    self.vars.insert(name.clone(), t.clone());
                }
                let code = self.expr(value)?;
                let name_out = self.ident(name);
                match lang {
                    Language::Python | Language::Ruby => format!("{pad}{name_out} = {code}\n"),
                    Language::JavaScript => format!("{pad}let {name_out} = {code};\n"),
                    Language::Kotlin => {
                        let kw = if self.reassigned.contains(name) { "var" } else { "val" };
                        match &inferred {
                            Some(t) => format!("{pad}{kw} {name_out}: {} = {code}\n", self.type_name(t)),
                            None => format!("{pad}{kw} {name_out} = {code}\n"),
                        }
                    }
                    Language::Rust => {
                        let kw = if self.reassigned.contains(name) { "let mut" } else { "let" };
                        match inferred {
                            Some(ref t) if !matches!(value, Expr::Int(_) | Expr::Float(_) | Expr::Bool(_)) => {
                                format!("{pad}{kw} {name_out}: {} = {code};\n", self.type_name(&t))
                            }
                            _ => format!("{pad}{kw} {name_out} = {code};\n"),
                        }
                    }
                    Language::C | Language::Cpp => {
                        let t = inferred.clone().unwrap_or(Type::Int);
                        format!("{pad}{} {name_out} = {code};\n", self.type_name(&t))
                    }
                }
            }
            Stmt::Assign { name, op, value } => {
                let code = self.expr(value)?;
                let name_out = self.ident(name);
                match op {
                    None => match lang {
                        Language::Python | Language::Ruby | Language::Kotlin => {
                            format!("{pad}{name_out} = {code}\n")
                        }
                        _ => format!("{pad}{name_out} = {code};\n"),
                    },
                    Some(op) => {
                        if op == "+"
                            && self.vars.get(name) == Some(&Type::Str)
                            && lang == Language::Rust
                        {
                            format!("{pad}{name_out} = format!(\"{{}}{{}}\", {name_out}, {code});\n")
                        } else {
                            match lang {
                                Language::Python | Language::Ruby | Language::Kotlin => {
                                    format!("{pad}{name_out} {op}= {code}\n")
                                }
                                _ => format!("{pad}{name_out} {op}= {code};\n"),
                            }
                        }
                    }
                }
            }
            Stmt::Print { args, newline } => self.print_stmt(args, *newline, &pad)?,
            Stmt::ExprStmt(e) => {
                let code = self.expr(e)?;
                match lang {
                    Language::Python | Language::Ruby | Language::Kotlin => {
                        format!("{pad}{code}\n")
                    }
                    _ => format!("{pad}{code};\n"),
                }
            }
            Stmt::Return(value) => match value {
                None => match lang {
                    Language::Python | Language::Ruby | Language::Kotlin => {
                        format!("{pad}return\n")
                    }
                    _ => format!("{pad}return;\n"),
                },
                Some(e) => {
                    let code = self.expr(e)?;
                    match lang {
                        Language::Python | Language::Ruby | Language::Kotlin => {
                            format!("{pad}return {code}\n")
                        }
                        _ => format!("{pad}return {code};\n"),
                    }
                }
            },
            Stmt::Break => match lang {
                Language::Python | Language::Ruby | Language::Kotlin => format!("{pad}break\n"),
                _ => format!("{pad}break;\n"),
            },
            Stmt::Continue => match lang {
                Language::Python | Language::Kotlin => format!("{pad}continue\n"),
                Language::Ruby => format!("{pad}next\n"),
                _ => format!("{pad}continue;\n"),
            },
            Stmt::If { cond, then, els } => {
                let cond_code = self.expr(cond)?;
                let then_code = self.block(then, indent + 1)?;
                match lang {
                    Language::Python => {
                        let mut out = format!("{pad}if {cond_code}:\n{then_code}");
                        if !els.is_empty() {
                            if els.len() == 1 {
                                if let Stmt::If { .. } = &els[0] {
                                    let inner = self.stmt(&els[0], indent)?;
                                    out.push_str(&inner.replacen("if ", "elif ", 1));
                                    return Ok(out);
                                }
                            }
                            out.push_str(&format!("{pad}else:\n{}", self.block(els, indent + 1)?));
                        }
                        out
                    }
                    Language::Ruby => {
                        let mut out = format!("{pad}if {cond_code}\n{then_code}");
                        if !els.is_empty() {
                            if els.len() == 1 {
                                if let Stmt::If { .. } = &els[0] {
                                    let inner = self.stmt(&els[0], indent)?;
                                    // usuń końcowe end z wewnętrznego ifa
                                    let inner = inner
                                        .trim_end()
                                        .strip_suffix("end")
                                        .unwrap_or(inner.trim_end())
                                        .to_string();
                                    out.push_str(&inner.replacen("if ", "elsif ", 1));
                                    out.push_str(&format!("\n{pad}end\n"));
                                    return Ok(out);
                                }
                            }
                            out.push_str(&format!("{pad}else\n{}", self.block(els, indent + 1)?));
                        }
                        out.push_str(&format!("{pad}end\n"));
                        out
                    }
                    _ => {
                        let head = if lang == Language::Rust {
                            format!("{pad}if {cond_code} {{\n")
                        } else {
                            format!("{pad}if ({cond_code}) {{\n")
                        };
                        let mut out = format!("{head}{then_code}{pad}}}");
                        if !els.is_empty() {
                            if els.len() == 1 {
                                if let Stmt::If { .. } = &els[0] {
                                    let inner = self.stmt(&els[0], indent)?;
                                    out.push_str(&format!(" else {}", inner.trim_start()));
                                    return Ok(out);
                                }
                            }
                            out.push_str(&format!(
                                " else {{\n{}{pad}}}\n",
                                self.block(els, indent + 1)?
                            ));
                        } else {
                            out.push('\n');
                        }
                        out
                    }
                }
            }
            Stmt::While { cond, body } => {
                let cond_code = self.expr(cond)?;
                let body_code = self.block(body, indent + 1)?;
                match lang {
                    Language::Python => format!("{pad}while {cond_code}:\n{body_code}"),
                    Language::Ruby => format!("{pad}while {cond_code}\n{body_code}{pad}end\n"),
                    Language::Rust => {
                        format!("{pad}while {cond_code} {{\n{body_code}{pad}}}\n")
                    }
                    _ => format!("{pad}while ({cond_code}) {{\n{body_code}{pad}}}\n"),
                }
            }
            Stmt::ForRange { var, start, end, step, body } => {
                self.vars.insert(var.clone(), Type::Int);
                let start_code = self.expr(start)?;
                let end_code = self.expr(end)?;
                let step_code = match step {
                    Some(s) => Some(self.expr(s)?),
                    None => None,
                };
                let body_code = self.block(body, indent + 1)?;
                let var_out = self.ident(var);
                match lang {
                    Language::Python => {
                        let range = match &step_code {
                            Some(s) => format!("range({start_code}, {end_code}, {s})"),
                            None => {
                                if start_code == "0" {
                                    format!("range({end_code})")
                                } else {
                                    format!("range({start_code}, {end_code})")
                                }
                            }
                        };
                        format!("{pad}for {var_out} in {range}:\n{body_code}")
                    }
                    Language::Ruby => match &step_code {
                        None => format!(
                            "{pad}({start_code}...{end_code}).each do |{var_out}|\n{body_code}{pad}end\n"
                        ),
                        Some(s) => format!(
                            "{pad}{var_out} = {start_code}\n{pad}while {var_out} < {end_code}\n{body_code}{pad}    {var_out} += {s}\n{pad}end\n"
                        ),
                    },
                    Language::Rust => match &step_code {
                        None => format!(
                            "{pad}for {var_out} in {start_code}..{end_code} {{\n{body_code}{pad}}}\n"
                        ),
                        Some(s) => format!(
                            "{pad}for {var_out} in ({start_code}..{end_code}).step_by({s} as usize) {{\n{body_code}{pad}}}\n"
                        ),
                    },
                    Language::Kotlin => {
                        let step_part = match &step_code {
                            Some(s) => format!(" step {s}"),
                            None => String::new(),
                        };
                        format!(
                            "{pad}for ({var_out} in {start_code} until {end_code}{step_part}) {{\n{body_code}{pad}}}\n"
                        )
                    }
                    Language::JavaScript => {
                        let inc = match &step_code {
                            Some(s) => format!("{var_out} += {s}"),
                            None => format!("{var_out}++"),
                        };
                        format!(
                            "{pad}for (let {var_out} = {start_code}; {var_out} < {end_code}; {inc}) {{\n{body_code}{pad}}}\n"
                        )
                    }
                    Language::C | Language::Cpp => {
                        let inc = match &step_code {
                            Some(s) => format!("{var_out} += {s}"),
                            None => format!("{var_out}++"),
                        };
                        format!(
                            "{pad}for (long long {var_out} = {start_code}; {var_out} < {end_code}; {inc}) {{\n{body_code}{pad}}}\n"
                        )
                    }
                }
            }
            Stmt::ForEach { var, iter, body } => {
                let elem_ty = match self.expr_type(iter) {
                    Some(Type::List(e)) => *e,
                    Some(Type::Str) => Type::Str,
                    _ => Type::Int,
                };
                self.vars.insert(var.clone(), elem_ty);
                let iter_code = self.expr(iter)?;
                let body_code = self.block(body, indent + 1)?;
                let var_out = self.ident(var);
                match lang {
                    Language::Python => format!("{pad}for {var_out} in {iter_code}:\n{body_code}"),
                    Language::Ruby => format!("{pad}{iter_code}.each do |{var_out}|\n{body_code}{pad}end\n"),
                    Language::Rust => format!("{pad}for {var_out} in {iter_code}.clone() {{\n{body_code}{pad}}}\n"),
                    Language::Kotlin => format!("{pad}for ({var_out} in {iter_code}) {{\n{body_code}{pad}}}\n"),
                    Language::JavaScript => format!("{pad}for (const {var_out} of {iter_code}) {{\n{body_code}{pad}}}\n"),
                    Language::Cpp => format!("{pad}for (auto {var_out} : {iter_code}) {{\n{body_code}{pad}}}\n"),
                    Language::C => return Err(Error::msg("unsupported for C: for-each over list")),
                }
            }
            Stmt::SetIndex { target, index, op, value } => {
                let tc = self.expr(target)?;
                let ic = self.expr(index)?;
                let vc = self.expr(value)?;
                let lhs = match lang {
                    Language::Rust => {
                        let t = self.expr_type(target);
                        match t { Some(Type::Dict(_, _)) => format!("{tc}[{ic}]"), _ => format!("{tc}[{ic} as usize]") }
                    }
                    Language::Kotlin => format!("{tc}[{ic}.toInt()]"),
                    _ => format!("{tc}[{ic}]"),
                };
                // Rust dict insert przez IndexMut wymaga entry; dla słownika emituj insert
                if lang == Language::Rust && matches!(self.expr_type(target), Some(Type::Dict(_, _))) && op.is_none() {
                    format!("{pad}{tc}.insert({ic}, {vc});\n")
                } else {
                    match op {
                        None => match lang {
                            Language::Python | Language::Ruby | Language::Kotlin => format!("{pad}{lhs} = {vc}\n"),
                            _ => format!("{pad}{lhs} = {vc};\n"),
                        },
                        Some(op) => match lang {
                            Language::Python | Language::Ruby | Language::Kotlin => format!("{pad}{lhs} {op}= {vc}\n"),
                            _ => format!("{pad}{lhs} {op}= {vc};\n"),
                        },
                    }
                }
            }
            Stmt::Throw(e) => {
                let code = self.expr(e)?;
                match lang {
                    Language::Python => format!("{pad}raise Exception({code})\n"),
                    Language::Ruby => format!("{pad}raise {code}\n"),
                    Language::JavaScript => format!("{pad}throw new Error({code});\n"),
                    Language::Kotlin => format!("{pad}throw Exception({code}.toString())\n"),
                    Language::Cpp => format!("{pad}throw std::runtime_error({code});\n"),
                    Language::Rust => format!("{pad}panic!(\"{{}}\", {code});\n"),
                    Language::C => return Err(Error::msg("unsupported for C: throw/exceptions")),
                }
            }
            Stmt::Try { body, err_var, handler, finally } => {
                let body_code = self.block(body, indent + 1)?;
                let handler_code = if handler.is_empty() { String::new() } else { self.block(handler, indent + 1)? };
                let finally_code = if finally.is_empty() { String::new() } else { self.block(finally, indent + 1)? };
                let ev = self.ident(&err_var.clone().unwrap_or_else(|| "e".into()));
                match lang {
                    Language::Python => {
                        let mut out = format!("{pad}try:\n{body_code}");
                        if !handler.is_empty() {
                            out.push_str(&format!("{pad}except Exception as {ev}:\n{handler_code}"));
                        }
                        if !finally.is_empty() {
                            out.push_str(&format!("{pad}finally:\n{finally_code}"));
                        }
                        out
                    }
                    Language::Ruby => {
                        let mut out = format!("{pad}begin\n{body_code}");
                        if !handler.is_empty() {
                            out.push_str(&format!("{pad}rescue => {ev}\n{handler_code}"));
                        }
                        if !finally.is_empty() {
                            out.push_str(&format!("{pad}ensure\n{finally_code}"));
                        }
                        out.push_str(&format!("{pad}end\n"));
                        out
                    }
                    Language::JavaScript => {
                        let mut out = format!("{pad}try {{\n{body_code}{pad}}}");
                        if !handler.is_empty() {
                            out.push_str(&format!(" catch ({ev}) {{\n{handler_code}{pad}}}"));
                        }
                        if !finally.is_empty() {
                            out.push_str(&format!(" finally {{\n{finally_code}{pad}}}"));
                        }
                        out.push('\n');
                        out
                    }
                    Language::Kotlin => {
                        let mut out = format!("{pad}try {{\n{body_code}{pad}}}");
                        if !handler.is_empty() {
                            out.push_str(&format!(" catch ({ev}: Exception) {{\n{handler_code}{pad}}}"));
                        }
                        if !finally.is_empty() {
                            out.push_str(&format!(" finally {{\n{finally_code}{pad}}}"));
                        }
                        out.push('\n');
                        out
                    }
                    Language::Cpp => {
                        let mut out = format!("{pad}try {{\n{body_code}{pad}}}");
                        if !handler.is_empty() {
                            out.push_str(&format!(" catch (const std::exception& {ev}) {{\n{handler_code}{pad}}}"));
                        }
                        if !finally.is_empty() {
                            out.push_str(&format!("\n{finally_code}"));
                        }
                        out.push('\n');
                        out
                    }
                    Language::Rust => {
                        // Rust nie ma wyjątków: handler przez catch_unwind tylko
                        // gdy handler pusty/finally; inaczej uczciwy błąd.
                        if !handler.is_empty() {
                            return Err(Error::msg("unsupported for Rust: try/except handler (no exceptions; use Result)"));
                        }
                        let mut out = format!("{pad}{{\n{body_code}{pad}}}\n");
                        if !finally.is_empty() { out.push_str(&finally_code); }
                        out
                    }
                    Language::C => return Err(Error::msg("unsupported for C: try/except")),
                }
            }

        })
    }

    fn function(&mut self, f: &Function) -> Result<String, Error> {
        let saved_vars = self.vars.clone();
        self.vars.clear();
        for (name, ty) in &f.params {
            self.vars.insert(name.clone(), ty.clone().unwrap_or(Type::Int));
        }
        let mut reassigned = HashSet::new();
        Self::collect_reassigned(&f.body, &mut reassigned);
        let saved_reassigned = std::mem::replace(&mut self.reassigned, reassigned);
        let ret = f.ret.clone().unwrap_or_else(|| infer_ret(f));
        let body = self.block(&f.body, 1)?;
        self.vars = saved_vars;
        self.reassigned = saved_reassigned;
        let lang = self.lang;
        Ok(match lang {
            Language::Python => {
                let params: Vec<String> = f.params.iter().map(|(n, _)| self.ident(n)).collect();
                format!("def {}({}):\n{}", self.ident(&f.name), params.join(", "), body)
            }
            Language::Ruby => {
                let params: Vec<String> = f.params.iter().map(|(n, _)| self.ident(n)).collect();
                if params.is_empty() {
                    format!("def {}\n{}end\n", self.ident(&f.name), body)
                } else {
                    format!("def {}({})\n{}end\n", self.ident(&f.name), params.join(", "), body)
                }
            }
            Language::JavaScript => {
                let params: Vec<String> = f.params.iter().map(|(n, _)| self.ident(n)).collect();
                format!("function {}({}) {{\n{}}}\n", self.ident(&f.name), params.join(", "), body)
            }
            Language::Rust => {
                let params: Vec<String> = f
                    .params
                    .iter()
                    .map(|(n, t)| format!("{}: {}", self.ident(n), self.type_name(&t.clone().unwrap_or(Type::Int))))
                    .collect();
                let ret_part = if ret == Type::Void {
                    String::new()
                } else {
                    format!(" -> {}", self.type_name(&ret))
                };
                format!("fn {}({}){ret_part} {{\n{}}}\n", self.ident(&f.name), params.join(", "), body)
            }
            Language::Kotlin => {
                let params: Vec<String> = f
                    .params
                    .iter()
                    .map(|(n, t)| format!("{}: {}", self.ident(n), self.type_name(&t.clone().unwrap_or(Type::Int))))
                    .collect();
                let ret_part = if ret == Type::Void {
                    String::new()
                } else {
                    format!(": {}", self.type_name(&ret))
                };
                format!("fun {}({}){ret_part} {{\n{}}}\n", self.ident(&f.name), params.join(", "), body)
            }
            Language::C | Language::Cpp => {
                let params: Vec<String> = if f.params.is_empty() {
                    vec!["void".into()]
                } else {
                    f.params
                        .iter()
                        .map(|(n, t)| {
                            format!("{} {}", self.type_name(&t.clone().unwrap_or(Type::Int)), self.ident(n))
                        })
                        .collect()
                };
                format!(
                    "{} {}({}) {{\n{}}}\n",
                    self.type_name(&ret),
                    self.ident(&f.name),
                    params.join(", "),
                    body
                )
            }
        })
    }
}

fn infer_ret(f: &Function) -> Type {
    fn find(stmts: &[Stmt]) -> Option<Type> {
        for s in stmts {
            match s {
                Stmt::Return(Some(e)) => {
                    return Some(match e {
                        Expr::Float(_) => Type::Float,
                        Expr::Str(_) | Expr::Interp(_) => Type::Str,
                        Expr::Bool(_) => Type::Bool,
                        Expr::List(items) => Type::list_of(items.first().map(|_| Type::Int).unwrap_or(Type::Int)),
                        Expr::Dict(_) => Type::Dict(Box::new(Type::Str), Box::new(Type::Int)),
                        Expr::Method(_, m, _) if m == "len" => Type::Int,
                        Expr::Method(_, m, _) if ["upper","lower","trim","replace","join"].contains(&m.as_str()) => Type::Str,
                        Expr::Call(n, _) if ["sqrt","floor","ceil","round","pow"].contains(&n.as_str()) => Type::Float,
                        Expr::Bin(_, op, _)
                            if ["==", "!=", "<", ">", "<=", ">=", "&&", "||"]
                                .contains(&op.as_str()) =>
                        {
                            Type::Bool
                        }
                        _ => Type::Int,
                    })
                }
                Stmt::If { then, els, .. } => {
                    if let Some(t) = find(then).or_else(|| find(els)) {
                        return Some(t);
                    }
                }
                Stmt::While { body, .. } | Stmt::ForRange { body, .. } | Stmt::ForEach { body, .. } => {
                    if let Some(t) = find(body) {
                        return Some(t);
                    }
                }
                Stmt::Try { body, handler, finally, .. } => {
                    if let Some(t) = find(body).or_else(|| find(handler)).or_else(|| find(finally)) {
                        return Some(t);
                    }
                }
                _ => {}
            }
        }
        None
    }
    find(&f.body).unwrap_or(Type::Void)
}

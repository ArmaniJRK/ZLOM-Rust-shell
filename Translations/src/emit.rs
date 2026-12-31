//! Backendy: IR -> kod źródłowy każdego języka docelowego.

use crate::ir::{Class, Expr, Function, Item, Part, Program, Stmt, Type};
use crate::{Error, Language, MAX_OUTPUT_BYTES};
use std::collections::{HashMap, HashSet};

pub fn emit(program: &Program, lang: Language) -> Result<String, Error> {
    if lang == Language::Mould {
        return crate::mould::emit_mould(program);
    }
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
            out.push_str("#include <iostream>\n#include <string>\n#include <cmath>\n#include <vector>\n#include <map>\n#include <algorithm>\n#include <stdexcept>\n#include <cctype>\n#include <numeric>\n#include <iterator>\n#include <functional>\n\n");
        }
        _ => {}
    }
    let brace = matches!(
        lang,
        Language::Rust | Language::Kotlin | Language::C | Language::Cpp | Language::Mould
    );
    if brace {
        if lang == Language::C {
            // C: struktury, prototypy, funkcje klas i hoistowane
            // domknięcia bez przechwycenia, funkcje, main.
            for item in &program.items {
                if let Item::Class(c) = item {
                    out.push_str(&ctx.class_struct_c(c)?);
                }
            }
            out.push_str(&ctx.c_prototypes(program)?);
            for item in &program.items {
                if let Item::Class(c) = item {
                    out.push_str(&ctx.class_functions_c(c)?);
                }
            }
            out.push_str(&ctx.c_hoisted_lambdas(program)?);
        } else {
            for item in &program.items {
                if let Item::Class(c) = item {
                    out.push_str(&ctx.class(c)?);
                    out.push('\n');
                }
            }
        }
        for item in &program.items {
            if let Item::Function(f) = item {
                out.push_str(&ctx.function(f)?);
                out.push('\n');
            }
        }
        if program.has_top_level() {
            let header = match lang {
                Language::Rust | Language::Mould => "fn main() {",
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
                Item::Class(c) => {
                    out.push_str(&ctx.class(c)?);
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
pub(crate) fn validate_program(program: &Program) -> Result<(), Error> {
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
            Some(other) => Err(Error::msg(&format!(
                "invalid assignment operator in IR: {other:?}"
            ))),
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
            Item::Class(c) => {
                check_ident(&c.name)?;
                for field in &c.fields {
                    check_ident(&field.name)?;
                    if let Some(t) = &field.ty {
                        stack.push(Node::Type(t, 1));
                    }
                    if let Some(d) = &field.default {
                        stack.push(Node::Expr(d, 1));
                    }
                }
                let mut funcs: Vec<&Function> = Vec::new();
                if let Some(ctor) = &c.ctor {
                    funcs.push(ctor);
                }
                funcs.extend(c.methods.iter());
                for f in funcs {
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
                    Type::Named(name) => check_ident(name)?,
                    Type::Func(params, ret) => {
                        for t in params {
                            stack.push(Node::Type(t, depth + 1));
                        }
                        stack.push(Node::Type(ret, depth + 1));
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
                        if ![
                            "+", "-", "*", "/", "%", "//", "**", "==", "!=", "<", ">", "<=", ">=",
                            "&&", "||", "in", "not_in", "to",
                        ]
                        .contains(&op.as_str())
                        {
                            return Err(Error::msg(&format!("invalid operator in IR: {op:?}")));
                        }
                        stack.push(Node::Expr(l, d));
                        stack.push(Node::Expr(r, d));
                    }
                    Expr::Unary(op, inner) => {
                        if !["-", "!"].contains(&op.as_str()) {
                            return Err(Error::msg(&format!(
                                "invalid unary operator in IR: {op:?}"
                            )));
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
                        if ![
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
                            "each",
                            "find",
                            "count_of",
                            "abs",
                            "reduce",
                        ]
                        .contains(&m.as_str())
                        {
                            return Err(Error::msg(&format!("invalid method in IR: {m:?}")));
                        }
                        stack.push(Node::Expr(obj, d));
                        for a in args {
                            stack.push(Node::Expr(a, d));
                        }
                    }
                    Expr::Field(obj, field) => {
                        check_ident(field)?;
                        stack.push(Node::Expr(obj, d));
                    }
                    Expr::MethodCall(obj, m, args) => {
                        check_ident(m)?;
                        stack.push(Node::Expr(obj, d));
                        for a in args {
                            stack.push(Node::Expr(a, d));
                        }
                    }
                    Expr::New(class, args) => {
                        check_ident(class)?;
                        for a in args {
                            stack.push(Node::Expr(a, d));
                        }
                    }
                    Expr::Lambda { params, body } => {
                        for (name, ty) in params {
                            check_ident(name)?;
                            if let Some(t) = ty {
                                stack.push(Node::Type(t, d));
                            }
                        }
                        for stmt in body {
                            stack.push(Node::Stmt(stmt, d));
                        }
                    }
                    Expr::CallExpr(f, args) => {
                        stack.push(Node::Expr(f, d));
                        for a in args {
                            stack.push(Node::Expr(a, d));
                        }
                    }
                    Expr::Range { start, end, step } => {
                        stack.push(Node::Expr(start, d));
                        stack.push(Node::Expr(end, d));
                        if let Some(step) = step {
                            stack.push(Node::Expr(step, d));
                        }
                    }
                    Expr::IfExpr { cond, then, els } => {
                        stack.push(Node::Expr(cond, d));
                        stack.push(Node::Expr(then, d));
                        stack.push(Node::Expr(els, d));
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
                    Stmt::ForRange {
                        var,
                        start,
                        end,
                        step,
                        body,
                    } => {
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
                    Stmt::Try {
                        body,
                        err_var,
                        handler,
                        finally,
                    } => {
                        if let Some(name) = err_var {
                            check_ident(name)?;
                        }
                        for st in body.iter().chain(handler).chain(finally) {
                            stack.push(Node::Stmt(st, d));
                        }
                    }
                    Stmt::SetIndex {
                        target,
                        index,
                        op,
                        value,
                    } => {
                        check_op(op)?;
                        stack.push(Node::Expr(target, d));
                        stack.push(Node::Expr(index, d));
                        stack.push(Node::Expr(value, d));
                    }
                    Stmt::SetField {
                        target,
                        field,
                        op,
                        value,
                    } => {
                        check_ident(field)?;
                        check_op(op)?;
                        stack.push(Node::Expr(target, d));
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
        Language::Rust | Language::Mould => &[
            "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
            "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod",
            "move", "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super",
            "trait", "true", "type", "unsafe", "use", "where", "while", "abstract", "become",
            "box", "do", "final", "macro", "override", "priv", "typeof", "unsized", "virtual",
            "yield", "try", "union", "gen", "format", "println", "print", "vec", "panic",
            // Prelude/helpery emittera: zmienna użytkownika nie może ich przykryć.
            "std", "core", "alloc", "String", "Vec", "Box", "Option", "Result", "Some", "None",
            "Ok", "Err",
        ],
        Language::Python => &[
            "False",
            "None",
            "True",
            "and",
            "as",
            "assert",
            "async",
            "await",
            "break",
            "class",
            "continue",
            "def",
            "del",
            "elif",
            "else",
            "except",
            "finally",
            "for",
            "from",
            "global",
            "if",
            "import",
            "in",
            "is",
            "lambda",
            "nonlocal",
            "not",
            "or",
            "pass",
            "raise",
            "return",
            "try",
            "while",
            "with",
            "yield",
            "match",
            "case",
            "print",
            "range",
            "len",
            "list",
            "dict",
            "str",
            "int",
            "float",
            "abs",
            "min",
            "max",
            "round",
            "sorted",
            "reversed",
            "Exception",
            // Builtiny używane przez emitter (m.in. __import__ do
            // math/functools): definicja użytkownika je przykrywała.
            "open",
            "eval",
            "exec",
            "__import__",
            "compile",
            "input",
            "type",
            "object",
            "super",
            "isinstance",
            "getattr",
            "setattr",
            "hasattr",
            "callable",
            "id",
            "hash",
            "iter",
            "next",
            "sum",
            "all",
            "any",
            "zip",
            "enumerate",
            "map",
            "filter",
            "vars",
            "globals",
            "locals",
            "dir",
            "help",
            "breakpoint",
            "memoryview",
            "bytearray",
            "bytes",
            "set",
            "frozenset",
            "tuple",
            "complex",
            "property",
            "staticmethod",
            "classmethod",
        ],
        Language::Ruby => &[
            "alias", "and", "begin", "BEGIN", "break", "case", "class", "def", "do", "else",
            "elsif", "end", "END", "ensure", "false", "for", "if", "in", "module", "next", "nil",
            "not", "or", "redo", "rescue", "retry", "return", "self", "super", "then", "true",
            "undef", "unless", "until", "when", "while", "yield", "puts", "print", "raise", "Math",
            "Kernel", "Object", "String", "Array", "Hash", "Integer", "Float", "ENV", "ARGV",
            "STDIN", "STDOUT", "STDERR", "require", "loop", "lambda", "proc", "freeze",
        ],
        Language::JavaScript => &[
            "break",
            "case",
            "catch",
            "class",
            "const",
            "continue",
            "debugger",
            "default",
            "delete",
            "do",
            "else",
            "export",
            "extends",
            "false",
            "finally",
            "for",
            "function",
            "if",
            "import",
            "in",
            "instanceof",
            "new",
            "null",
            "return",
            "super",
            "switch",
            "this",
            "throw",
            "true",
            "try",
            "typeof",
            "var",
            "void",
            "while",
            "with",
            "yield",
            "let",
            "static",
            "enum",
            "await",
            "implements",
            "package",
            "protected",
            "interface",
            "private",
            "public",
            "abstract",
            "boolean",
            "byte",
            "char",
            "double",
            "final",
            "float",
            "goto",
            "int",
            "long",
            "native",
            "short",
            "synchronized",
            "transient",
            "volatile",
            "arguments",
            "eval",
            "console",
            "process",
            "Math",
            "Object",
            "Number",
            "String",
            "Boolean",
            "Array",
            "JSON",
            "undefined",
            "NaN",
            "Infinity",
            "require",
            "module",
            "exports",
            "global",
            "globalThis",
            "Buffer",
            "setTimeout",
            "setInterval",
            "clearTimeout",
            "fetch",
            "Reflect",
            "Proxy",
            "Promise",
            "Symbol",
            "BigInt",
            "parseInt",
            "parseFloat",
            "isNaN",
            "encodeURIComponent",
            "decodeURIComponent",
        ],
        Language::Kotlin => &[
            "as",
            "break",
            "class",
            "continue",
            "do",
            "else",
            "false",
            "for",
            "fun",
            "if",
            "in",
            "interface",
            "is",
            "null",
            "object",
            "package",
            "return",
            "super",
            "this",
            "throw",
            "true",
            "try",
            "typealias",
            "typeof",
            "val",
            "var",
            "when",
            "while",
            "by",
            "catch",
            "constructor",
            "delegate",
            "dynamic",
            "field",
            "finally",
            "get",
            "import",
            "init",
            "param",
            "property",
            "receiver",
            "set",
            "setparam",
            "where",
            "actual",
            "abstract",
            "annotation",
            "companion",
            "const",
            "crossinline",
            "data",
            "enum",
            "expect",
            "external",
            "final",
            "infix",
            "inline",
            "inner",
            "internal",
            "lateinit",
            "noinline",
            "open",
            "operator",
            "out",
            "override",
            "private",
            "protected",
            "public",
            "reified",
            "sealed",
            "suspend",
            "tailrec",
            "vararg",
            "it",
            "println",
            "print",
            "Math",
            "Exception",
            "Regex",
            // Helpery kolekcji emittera: `mutableListOf = 1` przykrywało
            // wywołania list literalnych w wygenerowanym Kotlinie.
            "mutableListOf",
            "mutableMapOf",
            "listOf",
            "mapOf",
            "setOf",
            "mutableSetOf",
            "arrayOf",
            "emptyList",
            "emptyMap",
            "minOf",
            "maxOf",
            "StringBuilder",
            "System",
            "Runtime",
            "ProcessBuilder",
            "Thread",
        ],
        Language::C => &[
            "auto", "break", "case", "char", "const", "continue", "default", "do", "double",
            "else", "enum", "extern", "float", "for", "goto", "if", "inline", "int", "long",
            "register", "restrict", "return", "short", "signed", "sizeof", "static", "struct",
            "switch", "typedef", "union", "unsigned", "void", "volatile", "while", "bool", "true",
            "false", "NULL", "printf", "puts", "strlen", "pow", "fabs", "fmin", "fmax", "round",
            "sqrt", "floor", "ceil", "sin", "cos", "tan", "log", "exp",
            // libc: `long long malloc = 1;` przykrywało malloc dla
            // całego wygenerowanego programu.
            "malloc", "free", "calloc", "realloc", "strcpy", "strncpy", "strcat", "strcmp",
            "sprintf", "snprintf", "exit", "abort", "atoi", "atof", "memcpy", "memset", "memcmp",
            "fopen", "fclose", "fprintf",
        ],
        Language::Cpp => &[
            "alignas",
            "alignof",
            "and",
            "asm",
            "auto",
            "bool",
            "break",
            "case",
            "catch",
            "char",
            "class",
            "concept",
            "const",
            "constexpr",
            "consteval",
            "constinit",
            "continue",
            "co_await",
            "co_return",
            "co_yield",
            "decltype",
            "default",
            "delete",
            "do",
            "double",
            "else",
            "enum",
            "explicit",
            "export",
            "extern",
            "false",
            "float",
            "for",
            "friend",
            "goto",
            "if",
            "inline",
            "int",
            "long",
            "mutable",
            "namespace",
            "new",
            "noexcept",
            "nullptr",
            "operator",
            "private",
            "protected",
            "public",
            "register",
            "requires",
            "return",
            "short",
            "signed",
            "sizeof",
            "static",
            "static_assert",
            "struct",
            "switch",
            "template",
            "this",
            "throw",
            "true",
            "try",
            "typedef",
            "typeid",
            "typename",
            "union",
            "unsigned",
            "using",
            "virtual",
            "void",
            "volatile",
            "wchar_t",
            "while",
            "override",
            "final",
            "import",
            "module",
            "std",
            "cout",
            "endl",
            "string",
            "vector",
            "map",
            "runtime_error",
            "exception",
            "to_string",
            "printf",
            "puts",
            "pow",
            "fabs",
            "fmin",
            "fmax",
            "round",
            "sqrt",
            "floor",
            "ceil",
            "sin",
            "cos",
            "tan",
            "log",
            "exp",
            "malloc",
            "free",
            "calloc",
            "realloc",
            "strcpy",
            "strncpy",
            "strcat",
            "strcmp",
            "sprintf",
            "snprintf",
            "exit",
            "abort",
            "atoi",
            "atof",
            "memcpy",
            "memset",
            "memcmp",
            "fopen",
            "fclose",
            "fprintf",
        ],
    };
    words.contains(&name)
}

/// Rozwiązane informacje o klasie do emisji typowanej.
#[derive(Clone)]
struct ClassInfo {
    /// (nazwa, typ, default)
    fields: Vec<(String, Type, Option<Expr>)>,
    ctor_params: Vec<(String, Type)>,
    /// nazwa -> (typy parametrów, typ zwracany, statyczna)
    methods: HashMap<String, (Vec<Type>, Type, bool)>,
}

struct Ctx {
    lang: Language,
    /// typy zmiennych bieżącego zakresu
    vars: HashMap<String, Type>,
    /// zmienne przypisywane po deklaracji (let mut / var)
    reassigned: HashSet<String>,
    /// typy zwracane funkcji
    func_ret: HashMap<String, Type>,
    /// typy parametrów funkcji i domknięć przypisanych do nazw
    /// (adnotacja > wywołania z literałami > i64)
    func_params: HashMap<String, Vec<Type>>,
    classes: HashMap<String, ClassInfo>,
    /// klasa, której metodę/konstruktor właśnie emitujemy
    current_class: Option<String>,
    /// podmiana self na inną nazwę (Rust new / C konstruktor: this_)
    self_rename: Option<String>,
    /// nazwy zmiennych będących domknięciami (Ruby: f.call)
    closure_vars: HashSet<String>,
    /// zmienne poziomu głównego (Python: global vs nonlocal)
    global_vars: HashSet<String>,
    /// C++: bieżąca funkcja zwraca domknięcie (capture przez kopię)
    cpp_capture_copy: bool,
    /// nazwy domknięć zwracanych z bieżącej funkcji (escape)
    escape_vars: HashSet<String>,
}

/// Typ literału/prostego wyrażenia bez kontekstu zmiennych.
fn literal_type(e: &Expr) -> Option<Type> {
    Some(match e {
        Expr::Int(_) => Type::Int,
        Expr::Float(_) => Type::Float,
        Expr::Str(_) | Expr::Interp(_) => Type::Str,
        Expr::Bool(_) => Type::Bool,
        Expr::List(items) => Type::list_of(
            items
                .iter()
                .filter_map(literal_type)
                .reduce(|a, b| Type::promote(&a, &b))
                .unwrap_or(Type::Int),
        ),
        Expr::Dict(pairs) => Type::Dict(
            Box::new(
                pairs
                    .first()
                    .and_then(|(k, _)| literal_type(k))
                    .unwrap_or(Type::Str),
            ),
            Box::new(
                pairs
                    .iter()
                    .filter_map(|(_, v)| literal_type(v))
                    .reduce(|a, b| Type::promote(&a, &b))
                    .unwrap_or(Type::Int),
            ),
        ),
        Expr::New(class, _) => Type::Named(class.clone()),
        Expr::Range { .. } => Type::list_of(Type::Int),
        Expr::Lambda { params, .. } => Type::Func(
            params
                .iter()
                .map(|(_, t)| t.clone().unwrap_or(Type::Int))
                .collect(),
            Box::new(Type::Int),
        ),
        Expr::Unary(op, inner) => {
            if op == "!" {
                Type::Bool
            } else {
                literal_type(inner)?
            }
        }
        Expr::Bin(l, op, r) => match op.as_str() {
            "==" | "!=" | "<" | ">" | "<=" | ">=" | "&&" | "||" | "in" | "not_in" => Type::Bool,
            "+" if literal_type(l) == Some(Type::Str) || literal_type(r) == Some(Type::Str) => {
                Type::Str
            }
            _ => {
                let lt = literal_type(l);
                let rt = literal_type(r);
                if lt == Some(Type::Float) || rt == Some(Type::Float) {
                    Type::Float
                } else {
                    Type::Int
                }
            }
        },
        Expr::IfExpr { then, els, .. } => {
            let lt = literal_type(then);
            let rt = literal_type(els);
            match (lt, rt) {
                (Some(a), Some(b)) => Type::promote(&a, &b),
                (Some(a), None) => a,
                (None, Some(b)) => b,
                _ => return None,
            }
        }
        _ => return None,
    })
}

fn walk_expr(e: &Expr, f: &mut dyn FnMut(&Expr)) {
    f(e);
    match e {
        Expr::Bin(l, _, r) => {
            walk_expr(l, f);
            walk_expr(r, f);
        }
        Expr::Unary(_, inner) | Expr::Field(inner, _) => walk_expr(inner, f),
        Expr::Call(_, args) | Expr::New(_, args) => {
            for a in args {
                walk_expr(a, f);
            }
        }
        Expr::CallExpr(g, args) => {
            walk_expr(g, f);
            for a in args {
                walk_expr(a, f);
            }
        }
        Expr::Method(obj, _, args) | Expr::MethodCall(obj, _, args) => {
            walk_expr(obj, f);
            for a in args {
                walk_expr(a, f);
            }
        }
        Expr::Index(obj, idx) => {
            walk_expr(obj, f);
            walk_expr(idx, f);
        }
        Expr::List(items) => {
            for i in items {
                walk_expr(i, f);
            }
        }
        Expr::Dict(pairs) => {
            for (k, v) in pairs {
                walk_expr(k, f);
                walk_expr(v, f);
            }
        }
        Expr::Interp(parts) => {
            for part in parts {
                if let Part::Expr(inner) = part {
                    walk_expr(inner, f);
                }
            }
        }
        Expr::Lambda { body, .. } => walk_stmts(body, f),
        Expr::Range { start, end, step } => {
            walk_expr(start, f);
            walk_expr(end, f);
            if let Some(step) = step {
                walk_expr(step, f);
            }
        }
        Expr::IfExpr { cond, then, els } => {
            walk_expr(cond, f);
            walk_expr(then, f);
            walk_expr(els, f);
        }
        _ => {}
    }
}

fn walk_stmts(stmts: &[Stmt], f: &mut dyn FnMut(&Expr)) {
    for stmt in stmts {
        match stmt {
            Stmt::Let { value, .. } | Stmt::Assign { value, .. } => walk_expr(value, f),
            Stmt::Print { args, .. } => {
                for a in args {
                    walk_expr(a, f);
                }
            }
            Stmt::If { cond, then, els } => {
                walk_expr(cond, f);
                walk_stmts(then, f);
                walk_stmts(els, f);
            }
            Stmt::While { cond, body } => {
                walk_expr(cond, f);
                walk_stmts(body, f);
            }
            Stmt::ForRange {
                start,
                end,
                step,
                body,
                ..
            } => {
                walk_expr(start, f);
                walk_expr(end, f);
                if let Some(step) = step {
                    walk_expr(step, f);
                }
                walk_stmts(body, f);
            }
            Stmt::ForEach { iter, body, .. } => {
                walk_expr(iter, f);
                walk_stmts(body, f);
            }
            Stmt::Return(Some(e)) | Stmt::ExprStmt(e) | Stmt::Throw(e) => walk_expr(e, f),
            Stmt::Try {
                body,
                handler,
                finally,
                ..
            } => {
                walk_stmts(body, f);
                walk_stmts(handler, f);
                walk_stmts(finally, f);
            }
            Stmt::SetIndex {
                target,
                index,
                value,
                ..
            } => {
                walk_expr(target, f);
                walk_expr(index, f);
                walk_expr(value, f);
            }
            Stmt::SetField { target, value, .. } => {
                walk_expr(target, f);
                walk_expr(value, f);
            }
            _ => {}
        }
    }
}

fn walk_program(program: &Program, f: &mut dyn FnMut(&Expr)) {
    for item in &program.items {
        match item {
            Item::Function(func) => walk_stmts(&func.body, f),
            Item::Class(c) => {
                for field in &c.fields {
                    if let Some(d) = &field.default {
                        walk_expr(d, f);
                    }
                }
                if let Some(ctor) = &c.ctor {
                    walk_stmts(&ctor.body, f);
                }
                for m in &c.methods {
                    walk_stmts(&m.body, f);
                }
            }
            Item::Stmt(stmt) => walk_stmts(std::slice::from_ref(stmt), f),
        }
    }
}

/// Zmienne wolne ciała domknięcia: (czytane, przypisywane).
fn free_vars(
    body: &[Stmt],
    params: &[(String, Option<Type>)],
) -> (HashSet<String>, HashSet<String>) {
    let mut locals: HashSet<String> = params.iter().map(|(n, _)| n.clone()).collect();
    // deklaracje lokalne w całym ciele (przybliżenie zakresu)
    fn collect_locals(stmts: &[Stmt], locals: &mut HashSet<String>) {
        for stmt in stmts {
            match stmt {
                Stmt::Let { name, value, .. } => {
                    locals.insert(name.clone());
                    if let Expr::Lambda { body, .. } = value {
                        collect_locals(body, locals);
                    }
                }
                Stmt::If { then, els, .. } => {
                    collect_locals(then, locals);
                    collect_locals(els, locals);
                }
                Stmt::While { body, .. } => collect_locals(body, locals),
                Stmt::ForRange { var, body, .. } | Stmt::ForEach { var, body, .. } => {
                    locals.insert(var.clone());
                    collect_locals(body, locals);
                }
                Stmt::Try {
                    body,
                    handler,
                    finally,
                    ..
                } => {
                    collect_locals(body, locals);
                    collect_locals(handler, locals);
                    collect_locals(finally, locals);
                }
                _ => {}
            }
        }
    }
    collect_locals(body, &mut locals);
    let mut read = HashSet::new();
    let mut assigned = HashSet::new();
    walk_stmts(body, &mut |e| {
        if let Expr::Var(name) = e {
            if !locals.contains(name) {
                read.insert(name.clone());
            }
        }
    });
    fn collect_assigned(stmts: &[Stmt], locals: &HashSet<String>, out: &mut HashSet<String>) {
        for stmt in stmts {
            match stmt {
                Stmt::Assign { name, .. } if !locals.contains(name) => {
                    out.insert(name.clone());
                }
                Stmt::If { then, els, .. } => {
                    collect_assigned(then, locals, out);
                    collect_assigned(els, locals, out);
                }
                Stmt::While { body, .. }
                | Stmt::ForRange { body, .. }
                | Stmt::ForEach { body, .. } => collect_assigned(body, locals, out),
                Stmt::Try {
                    body,
                    handler,
                    finally,
                    ..
                } => {
                    collect_assigned(body, locals, out);
                    collect_assigned(handler, locals, out);
                    collect_assigned(finally, locals, out);
                }
                _ => {}
            }
        }
    }
    collect_assigned(body, &locals, &mut assigned);
    (read, assigned)
}

impl Ctx {
    fn new(program: &Program, lang: Language) -> Self {
        // Typy argumentów z miejsc wywołań (literały): funkcje,
        // konstruktory, domknięcia przypisane do nazw.
        let mut call_args: HashMap<String, Vec<Option<Type>>> = HashMap::new();
        let mut new_args: HashMap<String, Vec<Option<Type>>> = HashMap::new();
        walk_program(program, &mut |e| match e {
            Expr::Call(name, args) => {
                let entry = call_args.entry(name.clone()).or_default();
                for (i, a) in args.iter().enumerate() {
                    if entry.len() <= i {
                        entry.resize(i + 1, None);
                    }
                    if entry[i].is_none() {
                        entry[i] = literal_type(a);
                    }
                }
            }
            Expr::New(class, args) => {
                let entry = new_args.entry(class.clone()).or_default();
                for (i, a) in args.iter().enumerate() {
                    if entry.len() <= i {
                        entry.resize(i + 1, None);
                    }
                    if entry[i].is_none() {
                        entry[i] = literal_type(a);
                    }
                }
            }
            _ => {}
        });
        let resolve_params =
            |params: &[(String, Option<Type>)], sites: Option<&Vec<Option<Type>>>| -> Vec<Type> {
                params
                    .iter()
                    .enumerate()
                    .map(|(i, (_, ty))| {
                        ty.clone()
                            .filter(|t| *t != Type::Unknown)
                            .or_else(|| sites.and_then(|s| s.get(i).cloned().flatten()))
                            .unwrap_or(Type::Int)
                    })
                    .collect()
            };
        let mut func_ret = HashMap::new();
        let mut func_params = HashMap::new();
        let mut closure_vars = HashSet::new();
        for item in &program.items {
            if let Item::Function(f) = item {
                let ty = f.ret.clone().unwrap_or_else(|| {
                    // zwracane domknięcie: return lambda / return nazwa
                    fn find_return(stmts: &[Stmt]) -> Option<&Expr> {
                        for stmt in stmts {
                            match stmt {
                                Stmt::Return(Some(e)) => return Some(e),
                                Stmt::If { then, els, .. } => {
                                    if let Some(e) = find_return(then).or_else(|| find_return(els))
                                    {
                                        return Some(e);
                                    }
                                }
                                _ => {}
                            }
                        }
                        None
                    }
                    match find_return(&f.body) {
                        Some(Expr::Lambda { params, body }) => Type::Func(
                            params
                                .iter()
                                .map(|(_, t)| t.clone().unwrap_or(Type::Int))
                                .collect(),
                            Box::new(infer_ret(&Function::new(
                                String::new(),
                                params.clone(),
                                None,
                                body.clone(),
                            ))),
                        ),
                        Some(Expr::Var(name)) => {
                            // lokalne domknięcie o tej nazwie?
                            let mut found = None;
                            fn scan(stmts: &[Stmt], name: &str, found: &mut Option<Type>) {
                                for stmt in stmts {
                                    match stmt {
                                        Stmt::Let {
                                            name: n,
                                            value: Expr::Lambda { params, body },
                                            ..
                                        } if n == name => {
                                            *found = Some(Type::Func(
                                                params
                                                    .iter()
                                                    .map(|(_, t)| t.clone().unwrap_or(Type::Int))
                                                    .collect(),
                                                Box::new(infer_ret(&Function::new(
                                                    String::new(),
                                                    params.clone(),
                                                    None,
                                                    body.clone(),
                                                ))),
                                            ));
                                        }
                                        Stmt::If { then, els, .. } => {
                                            scan(then, name, found);
                                            scan(els, name, found);
                                        }
                                        Stmt::While { body, .. }
                                        | Stmt::ForRange { body, .. }
                                        | Stmt::ForEach { body, .. } => scan(body, name, found),
                                        Stmt::Try {
                                            body,
                                            handler,
                                            finally,
                                            ..
                                        } => {
                                            scan(body, name, found);
                                            scan(handler, name, found);
                                            scan(finally, name, found);
                                        }
                                        _ => {}
                                    }
                                }
                            }
                            scan(&f.body, name, &mut found);
                            found.unwrap_or_else(|| infer_ret(f))
                        }
                        _ => infer_ret(f),
                    }
                });
                func_ret.insert(f.name.clone(), ty);
                func_params.insert(
                    f.name.clone(),
                    resolve_params(&f.params, call_args.get(&f.name)),
                );
            }
        }
        // domknięcia przypisane do nazw (na dowolnym poziomie)
        #[allow(clippy::type_complexity)]
        fn collect_closures(stmts: &[Stmt], out: &mut Vec<(String, Vec<(String, Option<Type>)>)>) {
            for stmt in stmts {
                match stmt {
                    Stmt::Let {
                        name,
                        value: Expr::Lambda { params, body },
                        ..
                    } => {
                        out.push((name.clone(), params.clone()));
                        collect_closures(body, out);
                    }
                    Stmt::If { then, els, .. } => {
                        collect_closures(then, out);
                        collect_closures(els, out);
                    }
                    Stmt::While { body, .. }
                    | Stmt::ForRange { body, .. }
                    | Stmt::ForEach { body, .. } => collect_closures(body, out),
                    Stmt::Try {
                        body,
                        handler,
                        finally,
                        ..
                    } => {
                        collect_closures(body, out);
                        collect_closures(handler, out);
                        collect_closures(finally, out);
                    }
                    _ => {}
                }
            }
        }
        let mut closures = Vec::new();
        for item in &program.items {
            match item {
                Item::Function(f) => collect_closures(&f.body, &mut closures),
                Item::Class(c) => {
                    if let Some(ctor) = &c.ctor {
                        collect_closures(&ctor.body, &mut closures);
                    }
                    for m in &c.methods {
                        collect_closures(&m.body, &mut closures);
                    }
                }
                Item::Stmt(stmt) => collect_closures(std::slice::from_ref(stmt), &mut closures),
            }
        }
        for (name, params) in closures {
            closure_vars.insert(name.clone());
            func_params
                .entry(name.clone())
                .or_insert_with(|| resolve_params(&params, call_args.get(&name)));
        }
        // Klasy: typy pól i parametrów konstruktora/metod.
        let mut classes: HashMap<String, ClassInfo> = HashMap::new();
        for item in &program.items {
            if let Item::Class(c) = item {
                let ctor_params = match &c.ctor {
                    Some(ctor) => resolve_params(&ctor.params, new_args.get(&c.name)),
                    None => Vec::new(),
                };
                let ctor_param_names: Vec<String> = match &c.ctor {
                    Some(ctor) => ctor.params.iter().map(|(n, _)| n.clone()).collect(),
                    None => Vec::new(),
                };
                let mut fields: Vec<(String, Type, Option<Expr>)> = Vec::new();
                for field in &c.fields {
                    let mut ty = field
                        .ty
                        .clone()
                        .filter(|t| *t != Type::Unknown)
                        .or_else(|| field.default.as_ref().and_then(literal_type));
                    if ty.is_none() {
                        // z przypisania w konstruktorze/metodach
                        let mut bodies: Vec<&Vec<Stmt>> = Vec::new();
                        if let Some(ctor) = &c.ctor {
                            bodies.push(&ctor.body);
                        }
                        for m in &c.methods {
                            bodies.push(&m.body);
                        }
                        'outer: for body in bodies {
                            let mut found = None;
                            fn scan(
                                stmts: &[Stmt],
                                field: &str,
                                param_names: &[String],
                                param_tys: &[Type],
                                found: &mut Option<Type>,
                            ) {
                                for stmt in stmts {
                                    match stmt {
                                        Stmt::SetField {
                                            target,
                                            field: f,
                                            op,
                                            value,
                                        } if f == field
                                            && matches!(target, Expr::Var(n) if n == "self") =>
                                        {
                                            if op.is_some() {
                                                *found = Some(Type::Int);
                                                return;
                                            }
                                            if let Expr::Var(v) = value {
                                                if let Some(i) =
                                                    param_names.iter().position(|n| n == v)
                                                {
                                                    *found = param_tys.get(i).cloned();
                                                    return;
                                                }
                                            }
                                            if let Some(t) = literal_type(value) {
                                                *found = Some(t);
                                                return;
                                            }
                                        }
                                        Stmt::If { then, els, .. } => {
                                            scan(then, field, param_names, param_tys, found);
                                            scan(els, field, param_names, param_tys, found);
                                        }
                                        Stmt::While { body, .. }
                                        | Stmt::ForRange { body, .. }
                                        | Stmt::ForEach { body, .. } => {
                                            scan(body, field, param_names, param_tys, found)
                                        }
                                        Stmt::Try {
                                            body,
                                            handler,
                                            finally,
                                            ..
                                        } => {
                                            scan(body, field, param_names, param_tys, found);
                                            scan(handler, field, param_names, param_tys, found);
                                            scan(finally, field, param_names, param_tys, found);
                                        }
                                        _ => {}
                                    }
                                }
                            }
                            scan(
                                body,
                                &field.name,
                                &ctor_param_names,
                                &ctor_params,
                                &mut found,
                            );
                            if found.is_some() {
                                ty = found;
                                break 'outer;
                            }
                        }
                    }
                    fields.push((
                        field.name.clone(),
                        ty.unwrap_or(Type::Int),
                        field.default.clone(),
                    ));
                }
                let ctor_params_named: Vec<(String, Type)> =
                    ctor_param_names.into_iter().zip(ctor_params).collect();
                let mut methods = HashMap::new();
                for m in &c.methods {
                    let ptys = resolve_params(&m.params, None);
                    let ret = m.ret.clone().unwrap_or_else(|| infer_ret(m));
                    methods.insert(m.name.clone(), (ptys, ret, m.is_static));
                }
                classes.insert(
                    c.name.clone(),
                    ClassInfo {
                        fields,
                        ctor_params: ctor_params_named,
                        methods,
                    },
                );
            }
        }
        let global_vars: HashSet<String> = program
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Stmt(Stmt::Let { name, .. }) | Item::Stmt(Stmt::Assign { name, .. }) => {
                    Some(name.clone())
                }
                _ => None,
            })
            .collect();
        let mut ctx = Ctx {
            lang,
            vars: HashMap::new(),
            reassigned: HashSet::new(),
            func_ret,
            func_params,
            classes,
            current_class: None,
            self_rename: None,
            closure_vars,
            global_vars,
            cpp_capture_copy: false,
            escape_vars: HashSet::new(),
        };
        // Typy zwracane metod z kontekstem pól (return self.count).
        let mut method_rets: Vec<(String, String, Type)> = Vec::new();
        for item in &program.items {
            if let Item::Class(c) = item {
                for m in &c.methods {
                    if m.ret.is_none() {
                        ctx.vars.clear();
                        ctx.current_class = Some(c.name.clone());
                        ctx.vars.insert("self".into(), Type::Named(c.name.clone()));
                        if let Some(info) = ctx.classes.get(&c.name) {
                            if let Some((ptys, _, _)) = info.methods.get(&m.name) {
                                for ((pname, _), pty) in m.params.iter().zip(ptys) {
                                    ctx.vars.insert(pname.clone(), pty.clone());
                                }
                            }
                        }
                        if let Some(ty) = ctx.infer_body_ret(&m.body) {
                            method_rets.push((c.name.clone(), m.name.clone(), ty));
                        }
                    }
                }
            }
        }
        ctx.vars.clear();
        ctx.current_class = None;
        for (class, method, ty) in method_rets {
            if let Some(info) = ctx.classes.get_mut(&class) {
                if let Some(entry) = info.methods.get_mut(&method) {
                    entry.1 = ty;
                }
            }
        }
        ctx
    }

    fn reset_vars(&mut self) {
        self.vars.clear();
    }

    /// Typ zwracany z instrukcji return w ciele (z bieżącym kontekstem).
    fn infer_body_ret(&self, stmts: &[Stmt]) -> Option<Type> {
        for stmt in stmts {
            match stmt {
                Stmt::Return(Some(e)) => {
                    if let Some(t) = self.expr_type(e) {
                        return Some(t);
                    }
                }
                Stmt::If { then, els, .. } => {
                    if let Some(t) = self
                        .infer_body_ret(then)
                        .or_else(|| self.infer_body_ret(els))
                    {
                        return Some(t);
                    }
                }
                Stmt::While { body, .. }
                | Stmt::ForRange { body, .. }
                | Stmt::ForEach { body, .. } => {
                    if let Some(t) = self.infer_body_ret(body) {
                        return Some(t);
                    }
                }
                Stmt::Try {
                    body,
                    handler,
                    finally,
                    ..
                } => {
                    if let Some(t) = self
                        .infer_body_ret(body)
                        .or_else(|| self.infer_body_ret(handler))
                        .or_else(|| self.infer_body_ret(finally))
                    {
                        return Some(t);
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn field_type(&self, class: &str, field: &str) -> Option<Type> {
        self.classes
            .get(class)
            .and_then(|info| info.fields.iter().find(|(n, _, _)| n == field))
            .map(|(_, t, _)| t.clone())
    }

    fn collect_reassigned(stmts: &[Stmt], set: &mut HashSet<String>) {
        for s in stmts {
            match s {
                Stmt::Assign { name, value, .. } => {
                    set.insert(name.clone());
                    Self::collect_reassigned_expr(value, set);
                }
                Stmt::Let { value, .. } => Self::collect_reassigned_expr(value, set),
                Stmt::If { cond, then, els } => {
                    Self::collect_reassigned_expr(cond, set);
                    Self::collect_reassigned(then, set);
                    Self::collect_reassigned(els, set);
                }
                Stmt::While { cond, body } => {
                    Self::collect_reassigned_expr(cond, set);
                    Self::collect_reassigned(body, set);
                }
                Stmt::ForRange {
                    start,
                    end,
                    step,
                    body,
                    ..
                } => {
                    Self::collect_reassigned_expr(start, set);
                    Self::collect_reassigned_expr(end, set);
                    if let Some(step) = step {
                        Self::collect_reassigned_expr(step, set);
                    }
                    Self::collect_reassigned(body, set);
                }
                Stmt::ForEach { iter, body, .. } => {
                    Self::collect_reassigned_expr(iter, set);
                    Self::collect_reassigned(body, set);
                }
                Stmt::Try {
                    body,
                    handler,
                    finally,
                    ..
                } => {
                    Self::collect_reassigned(body, set);
                    Self::collect_reassigned(handler, set);
                    Self::collect_reassigned(finally, set);
                }
                Stmt::SetIndex {
                    target,
                    index,
                    value,
                    ..
                } => {
                    if let Expr::Var(n) = target {
                        set.insert(n.clone());
                    }
                    Self::collect_reassigned_expr(index, set);
                    Self::collect_reassigned_expr(value, set);
                }
                Stmt::SetField { target, value, .. } => {
                    if let Expr::Var(n) = target {
                        set.insert(n.clone());
                    }
                    Self::collect_reassigned_expr(value, set);
                }
                Stmt::Print { args, .. } => {
                    for a in args {
                        Self::collect_reassigned_expr(a, set);
                    }
                }
                Stmt::Return(Some(e)) | Stmt::ExprStmt(e) | Stmt::Throw(e) => {
                    Self::collect_reassigned_expr(e, set)
                }
                _ => {}
            }
        }
    }

    fn collect_reassigned_expr(e: &Expr, set: &mut HashSet<String>) {
        walk_expr(e, &mut |expr| match expr {
            Expr::Lambda { params, body } => {
                // przypisania do przechwyconych zmiennych
                let (_, assigned) = free_vars(body, params);
                for name in assigned {
                    set.insert(name);
                }
                Self::collect_reassigned(body, set);
            }
            Expr::Method(obj, m, _)
                if ["append", "pop", "insert", "remove_at"].contains(&m.as_str()) =>
            {
                if let Expr::Var(n) = &**obj {
                    set.insert(n.clone());
                }
            }
            Expr::MethodCall(obj, _, _) => {
                // metoda może mutować obiekt (Rust &mut self)
                if let Expr::Var(n) = &**obj {
                    set.insert(n.clone());
                }
            }
            _ => {}
        });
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
                    "==" | "!=" | "<" | ">" | "<=" | ">=" | "&&" | "||" | "in" | "not_in" => {
                        Some(Type::Bool)
                    }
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
                "sqrt" | "floor" | "ceil" | "round" | "pow" | "sin" | "cos" | "tan" | "log"
                | "exp" => Some(Type::Float),
                "min" | "max" => args.first().and_then(|a| self.expr_type(a)),
                "int" | "parseInt" => Some(Type::Int),
                "float" | "parseFloat" => Some(Type::Float),
                "str" | "String" => Some(Type::Str),
                "bool" => Some(Type::Bool),
                "list" => match args.first().and_then(|a| self.expr_type(a)) {
                    Some(Type::List(e)) => Some(Type::List(e)),
                    Some(Type::Str) => Some(Type::list_of(Type::Str)),
                    _ => Some(Type::list_of(Type::Int)),
                },
                _ => self.func_ret.get(name).cloned().or_else(|| {
                    // wywołanie domknięcia przypisanego do nazwy
                    match self.vars.get(name) {
                        Some(Type::Func(_, ret)) => Some((**ret).clone()),
                        _ => None,
                    }
                }),
            },
            Expr::List(items) => Some(Type::list_of(
                items
                    .iter()
                    .filter_map(|i| self.expr_type(i))
                    .reduce(|a, b| Type::promote(&a, &b))
                    .unwrap_or(Type::Int),
            )),
            Expr::Dict(pairs) => Some(Type::Dict(
                Box::new(
                    pairs
                        .first()
                        .and_then(|(k, _)| self.expr_type(k))
                        .unwrap_or(Type::Str),
                ),
                Box::new(
                    pairs
                        .iter()
                        .filter_map(|(_, v)| self.expr_type(v))
                        .reduce(|a, b| Type::promote(&a, &b))
                        .unwrap_or(Type::Int),
                ),
            )),
            Expr::Index(obj, _) => match self.expr_type(obj) {
                Some(Type::List(e)) => Some(*e),
                Some(Type::Dict(_, v)) => Some(*v),
                Some(Type::Str) => Some(Type::Str),
                _ => None,
            },
            Expr::Method(obj, m, args) => match m.as_str() {
                "len" | "index_of" | "count_of" => Some(Type::Int),
                "upper" | "lower" | "trim" | "replace" | "join" | "capitalize" | "title" => {
                    Some(Type::Str)
                }
                "contains" | "starts_with" | "ends_with" | "is_empty" | "has_key" | "any"
                | "all" => Some(Type::Bool),
                "split" => Some(Type::list_of(Type::Str)),
                "pop" | "remove_at" | "first" | "last" | "find" => match self.expr_type(obj) {
                    Some(Type::List(e)) => Some(*e),
                    _ => None,
                },
                "keys" => match self.expr_type(obj) {
                    Some(Type::Dict(k, _)) => Some(Type::list_of(*k)),
                    _ => None,
                },
                "values" => match self.expr_type(obj) {
                    Some(Type::Dict(_, v)) => Some(Type::list_of(*v)),
                    _ => None,
                },
                "sort" | "reverse" | "filter" | "slice" => self.expr_type(obj),
                "sum" | "min" | "max" => match self.expr_type(obj) {
                    Some(Type::List(e)) => Some(*e),
                    _ => Some(Type::Int),
                },
                "map" => {
                    let ret = args.first().and_then(|f| match f {
                        Expr::Lambda { body, .. } => self.infer_body_ret(body),
                        Expr::Var(name) => self.func_ret.get(name).cloned(),
                        _ => None,
                    });
                    Some(Type::list_of(ret.unwrap_or(Type::Int)))
                }
                "get" => match self.expr_type(obj) {
                    Some(Type::Dict(_, v)) => Some(*v),
                    Some(Type::List(e)) => Some(*e),
                    _ => args.get(1).and_then(|a| self.expr_type(a)),
                },
                "repeat" => self.expr_type(obj),
                "abs" => self.expr_type(obj),
                "append" | "insert" | "each" => Some(Type::Void),
                "reduce" => args.get(1).and_then(|a| self.expr_type(a)).or_else(|| {
                    match self.expr_type(obj) {
                        Some(Type::List(e)) => Some(*e),
                        _ => None,
                    }
                }),
                _ => None,
            },
            Expr::Field(obj, field) => match self.expr_type(obj) {
                Some(Type::Named(class)) => self.field_type(&class, field),
                _ => {
                    if matches!(&**obj, Expr::Var(n) if n == "self") {
                        self.current_class
                            .clone()
                            .and_then(|class| self.field_type(&class, field))
                    } else {
                        None
                    }
                }
            },
            Expr::MethodCall(obj, m, _) => {
                let class = match self.expr_type(obj) {
                    Some(Type::Named(class)) => Some(class),
                    _ => match &**obj {
                        Expr::Var(name) if self.classes.contains_key(name) => Some(name.clone()),
                        Expr::Var(name) if name == "self" => self.current_class.clone(),
                        _ => None,
                    },
                };
                class.and_then(|class| {
                    self.classes
                        .get(&class)
                        .and_then(|info| info.methods.get(m))
                        .map(|(_, ret, _)| ret.clone())
                })
            }
            Expr::New(class, _) => Some(Type::Named(class.clone())),
            Expr::Lambda { params, body } => Some(Type::Func(
                params
                    .iter()
                    .map(|(_, t)| t.clone().unwrap_or(Type::Int))
                    .collect(),
                Box::new(self.infer_body_ret(body).unwrap_or(Type::Void)),
            )),
            Expr::CallExpr(f, _) => match self.expr_type(f) {
                Some(Type::Func(_, ret)) => Some(*ret),
                _ => None,
            },
            Expr::Range { .. } => Some(Type::list_of(Type::Int)),
            Expr::IfExpr { then, els, .. } => {
                let lt = self.expr_type(then);
                let rt = self.expr_type(els);
                match (lt, rt) {
                    (Some(a), Some(b)) => Some(Type::promote(&a, &b)),
                    (Some(a), None) => Some(a),
                    (None, Some(b)) => Some(b),
                    _ => None,
                }
            }
        }
    }

    /// Nazwa typu; `owned` dla pól i typów zwracanych (Rust String
    /// zamiast &str).
    fn type_name_owned(&self, ty: &Type, owned: bool) -> String {
        if owned && self.lang == Language::Rust && *ty == Type::Str {
            return "String".into();
        }
        match ty {
            Type::Named(name) => {
                return match self.lang {
                    Language::C => format!("struct {}", self.ident(name)),
                    Language::Python | Language::Ruby | Language::JavaScript => String::new(),
                    _ => self.ident(name),
                }
            }
            Type::Func(params, ret) => {
                let ptys: Vec<String> = params
                    .iter()
                    .map(|t| self.type_name_owned(t, true))
                    .collect();
                return match self.lang {
                    Language::Rust | Language::Mould => {
                        if **ret == Type::Void {
                            format!("impl FnMut({})", ptys.join(", "))
                        } else {
                            format!(
                                "impl FnMut({}) -> {}",
                                ptys.join(", "),
                                self.type_name_owned(ret, true)
                            )
                        }
                    }
                    Language::Kotlin => format!(
                        "({}) -> {}",
                        ptys.join(", "),
                        self.type_name_owned(ret, true)
                    ),
                    Language::Cpp => format!(
                        "std::function<{}({})>",
                        self.type_name_owned(ret, true),
                        ptys.join(", ")
                    ),
                    Language::C => format!(
                        "{} (*)({})",
                        self.type_name_owned(ret, true),
                        if ptys.is_empty() {
                            "void".into()
                        } else {
                            ptys.join(", ")
                        }
                    ),
                    _ => String::new(),
                };
            }
            Type::List(e) => {
                return match self.lang {
                    Language::Rust | Language::Mould => {
                        format!("Vec<{}>", self.type_name_owned(e, true))
                    }
                    Language::Kotlin => {
                        format!("MutableList<{}>", self.type_name_owned(e, true))
                    }
                    Language::Cpp => {
                        format!("std::vector<{}>", self.type_name_owned(e, true))
                    }
                    _ => String::new(),
                }
            }
            Type::Dict(k, v) => {
                return match self.lang {
                    Language::Rust | Language::Mould => format!(
                        "std::collections::HashMap<{}, {}>",
                        self.type_name_owned(k, true),
                        self.type_name_owned(v, true)
                    ),
                    Language::Kotlin => format!(
                        "MutableMap<{}, {}>",
                        self.type_name_owned(k, true),
                        self.type_name_owned(v, true)
                    ),
                    Language::Cpp => format!(
                        "std::map<{}, {}>",
                        self.type_name_owned(k, true),
                        self.type_name_owned(v, true)
                    ),
                    _ => String::new(),
                }
            }
            _ => {}
        }
        self.type_name(ty)
    }

    fn type_name(&self, ty: &Type) -> String {
        match ty {
            Type::List(e) => {
                return match self.lang {
                    Language::Rust | Language::Mould => format!("Vec<{}>", self.type_name(e)),
                    Language::Kotlin => format!("MutableList<{}>", self.type_name(e)),
                    Language::Cpp => format!("std::vector<{}>", self.type_name(e)),
                    _ => String::new(),
                }
            }
            Type::Dict(k, v) => {
                return match self.lang {
                    Language::Rust | Language::Mould => format!(
                        "std::collections::HashMap<{}, {}>",
                        self.type_name(k),
                        self.type_name(v)
                    ),
                    Language::Kotlin => {
                        format!("MutableMap<{}, {}>", self.type_name(k), self.type_name(v))
                    }
                    Language::Cpp => {
                        format!("std::map<{}, {}>", self.type_name(k), self.type_name(v))
                    }
                    _ => String::new(),
                }
            }
            Type::Unknown => {
                return match self.lang {
                    Language::Rust | Language::Mould => "i64".into(),
                    Language::Kotlin => "Int".into(),
                    Language::C | Language::Cpp => "long long".into(),
                    _ => String::new(),
                }
            }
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
        }
        .to_string()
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
            Language::Rust | Language::Mould => format!("\\u{{{n:x}}}"),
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
            Expr::Var(name) => {
                if name == "self" {
                    match self.lang {
                        Language::Python | Language::Ruby | Language::Mould => "self".into(),
                        Language::JavaScript | Language::Kotlin => "this".into(),
                        Language::Cpp => "this".into(),
                        Language::Rust | Language::C => {
                            self.self_rename.clone().unwrap_or_else(|| "self".into())
                        }
                    }
                } else {
                    self.ident(name)
                }
            }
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
                    return Err(Error::msg(
                        "unsupported for C: list literal (no dynamic arrays)",
                    ));
                }
                let mut parts = Vec::new();
                for i in items {
                    let code = self.expr(i)?;
                    if self.lang == Language::Rust && matches!(i, Expr::Str(_) | Expr::Interp(_)) {
                        parts.push(format!("{code}.to_string()"));
                    } else {
                        parts.push(code);
                    }
                }
                match self.lang {
                    Language::Rust | Language::Mould => format!("vec![{}]", parts.join(", ")),
                    Language::Kotlin => format!("mutableListOf({})", parts.join(", ")),
                    Language::Cpp => {
                        let elem = self.expr_type(e);
                        let et = match elem {
                            Some(Type::List(el)) => self.type_name(&el),
                            _ => "long long".into(),
                        };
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
                    let mut kc = self.expr(k)?;
                    let mut vc = self.expr(v)?;
                    if self.lang == Language::Rust {
                        if matches!(k, Expr::Str(_) | Expr::Interp(_)) {
                            kc = format!("{kc}.to_string()");
                        }
                        if matches!(v, Expr::Str(_) | Expr::Interp(_)) {
                            vc = format!("{vc}.to_string()");
                        }
                    }
                    parts.push(match self.lang {
                        Language::Rust | Language::Mould => format!("({kc}, {vc})"),
                        Language::Kotlin => format!("{kc} to {vc}"),
                        Language::JavaScript => format!("{kc}: {vc}"),
                        Language::Cpp => format!("{{{kc}, {vc}}}"),
                        _ => format!("{kc}: {vc}"),
                    });
                }
                match self.lang {
                    Language::Rust | Language::Mould => {
                        format!("std::collections::HashMap::from([{}])", parts.join(", "))
                    }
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
                    Language::Rust | Language::Mould => match obj_ty {
                        Some(Type::Dict(_, _)) => {
                            if matches!(&**idx, Expr::Str(_)) {
                                format!("{oc}[{ic}]")
                            } else {
                                format!("{oc}[&{ic}]")
                            }
                        }
                        Some(Type::Str) => {
                            format!("{oc}.chars().nth({ic} as usize).unwrap().to_string()")
                        }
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
            Expr::Field(obj, field) => {
                let field_out = self.ident(field);
                if matches!(&**obj, Expr::Var(n) if n == "self") {
                    match self.lang {
                        Language::Python => format!("self.{field_out}"),
                        Language::Ruby => format!("@{field_out}"),
                        Language::JavaScript | Language::Kotlin => {
                            format!("this.{field_out}")
                        }
                        Language::Cpp => format!("this->{field_out}"),
                        Language::Rust | Language::Mould => format!(
                            "{}.{field_out}",
                            self.self_rename.clone().unwrap_or_else(|| "self".into())
                        ),
                        Language::C => match &self.self_rename {
                            Some(name) => format!("{name}.{field_out}"),
                            None => format!("self->{field_out}"),
                        },
                    }
                } else {
                    let oc = self.expr(obj)?;
                    format!("{oc}.{field_out}")
                }
            }
            Expr::MethodCall(obj, m, args) => self.method_call(obj, m, args)?,
            Expr::New(class, args) => {
                let mut parts = Vec::new();
                for a in args {
                    parts.push(self.expr(a)?);
                }
                // Deklaracja bez inicjalizacji (C: struct Counter c;)
                // dostaje zera za parametry konstruktora.
                if parts.is_empty() {
                    if let Some(info) = self.classes.get(class).cloned() {
                        for (_, ty) in &info.ctor_params {
                            parts.push(self.zero_value(ty)?);
                        }
                    }
                }
                let joined = parts.join(", ");
                let class_out = self.ident(class);
                match self.lang {
                    Language::Python | Language::Kotlin => format!("{class_out}({joined})"),
                    Language::JavaScript => format!("new {class_out}({joined})"),
                    Language::Ruby => format!("{class_out}.new({joined})"),
                    Language::Rust | Language::Mould => format!("{class_out}::new({joined})"),
                    Language::Cpp => format!("{class_out}({joined})"),
                    Language::C => format!("{class_out}_new({joined})"),
                }
            }
            Expr::Lambda { params, body } => self.lambda(params, body, None)?,
            Expr::CallExpr(f, args) => {
                let fc = self.expr(f)?;
                let mut parts = Vec::new();
                for a in args {
                    parts.push(self.expr(a)?);
                }
                match self.lang {
                    Language::Ruby => format!("{fc}.call({})", parts.join(", ")),
                    _ => format!("({fc})({})", parts.join(", ")),
                }
            }
            Expr::Range { start, end, step } => {
                let sc = self.expr(start)?;
                let ec = self.expr(end)?;
                let step_code = match step {
                    Some(step) => Some(self.expr(step)?),
                    None => None,
                };
                match self.lang {
                    Language::Python => match &step_code {
                        Some(st) => format!("list(range({sc}, {ec}, {st}))"),
                        None => format!("list(range({sc}, {ec}))"),
                    },
                    Language::Ruby => match &step_code {
                        Some(st) => format!("({sc}...{ec}).step({st}).to_a"),
                        None => format!("({sc}...{ec}).to_a"),
                    },
                    Language::JavaScript => match &step_code {
                        Some(st) => format!(
                            "Array.from({{length: Math.ceil(({ec} - {sc}) / {st})}}, (_, i) => {sc} + i * {st})"
                        ),
                        None => format!(
                            "Array.from({{length: {ec} - {sc}}}, (_, i) => {sc} + i)"
                        ),
                    },
                    Language::Kotlin => match &step_code {
                        Some(st) => {
                            format!("({sc} until {ec} step {st}).toMutableList()")
                        }
                        None => format!("({sc} until {ec}).toMutableList()"),
                    },
                    Language::Rust | Language::Mould => match &step_code {
                        Some(st) => format!(
                            "({sc}..{ec}).step_by({st} as usize).collect::<Vec<_>>()"
                        ),
                        None => format!("({sc}..{ec}).collect::<Vec<_>>()"),
                    },
                    Language::Cpp => {
                        let st = step_code.unwrap_or_else(|| "1".into());
                        format!(
                            "[&] {{ std::vector<long long> r; for (long long i = {sc}; i < {ec}; i += {st}) r.push_back(i); return r; }}()"
                        )
                    }
                    Language::C => {
                        return Err(Error::msg(
                            "unsupported for C: range as a value (no dynamic arrays)",
                        ))
                    }
                }
            }
            Expr::IfExpr { cond, then, els } => {
                let cc = self.expr(cond)?;
                let tc = self.expr(then)?;
                let ec = self.expr(els)?;
                match self.lang {
                    Language::Python => format!("({tc} if {cc} else {ec})"),
                    Language::Kotlin => format!("(if ({cc}) {tc} else {ec})"),
                    Language::Rust | Language::Mould => {
                        format!("(if {cc} {{ {tc} }} else {{ {ec} }})")
                    }
                    _ => format!("({cc} ? {tc} : {ec})"),
                }
            }
            Expr::Bin(l, op, r) => {
                let lt = self.expr_type(l);
                let rt = self.expr_type(r);
                let mut ls = self.expr(l)?;
                let mut rs = self.expr(r)?;
                if ["+", "-", "*", "/", "%", "<", ">", "<=", ">=", "==", "!="]
                    .contains(&op.as_str())
                {
                    match (&lt, &rt) {
                        (Some(Type::Float), Some(Type::Int)) => {
                            rs = match self.lang {
                                Language::Rust | Language::Mould => format!("({rs} as f64)"),
                                Language::Kotlin => format!("({rs}).toDouble()"),
                                Language::C | Language::Cpp => format!("(double)({rs})"),
                                _ => rs,
                            };
                        }
                        (Some(Type::Int), Some(Type::Float)) => {
                            ls = match self.lang {
                                Language::Rust | Language::Mould => format!("({ls} as f64)"),
                                Language::Kotlin => format!("({ls}).toDouble()"),
                                Language::C | Language::Cpp => format!("(double)({ls})"),
                                _ => ls,
                            };
                        }
                        _ => {}
                    }
                }
                if op == "to" {
                    return Err(Error::msg(
                        "unsupported: pair value 'a to b' outside a map literal",
                    ));
                }
                if op == "in" || op == "not_in" {
                    let neg = op == "not_in";
                    let rhs_ty = self.expr_type(r);
                    let base = match self.lang {
                        Language::Python => {
                            if neg {
                                format!("({ls} not in {rs})")
                            } else {
                                format!("({ls} in {rs})")
                            }
                        }
                        Language::JavaScript => match rhs_ty {
                            Some(Type::Dict(_, _)) => format!("({ls} in {rs})"),
                            _ => format!("{rs}.includes({ls})"),
                        },
                        Language::Kotlin => format!("({ls} in {rs})"),
                        Language::Ruby => format!("{rs}.include?({ls})"),
                        Language::Rust | Language::Mould => match rhs_ty {
                            Some(Type::Dict(_, _)) => {
                                if matches!(&**l, Expr::Str(_)) {
                                    format!("{rs}.contains_key({ls})")
                                } else {
                                    format!("{rs}.contains_key(&{ls})")
                                }
                            }
                            Some(Type::Str) => format!("{rs}.contains({ls})"),
                            _ => {
                                if matches!(&**l, Expr::Str(_)) {
                                    format!("{rs}.contains(&{ls}.to_string())")
                                } else {
                                    format!("{rs}.contains(&{ls})")
                                }
                            }
                        },
                        Language::Cpp => match rhs_ty {
                            Some(Type::Dict(_, _)) => format!("({rs}.count({ls}) > 0)"),
                            Some(Type::Str) => {
                                format!("({rs}.find({ls}) != std::string::npos)")
                            }
                            _ => {
                                format!("(std::find({rs}.begin(), {rs}.end(), {ls}) != {rs}.end())")
                            }
                        },
                        Language::C => return Err(Error::msg("unsupported for C: 'in' operator")),
                    };
                    return Ok(if neg && self.lang != Language::Python {
                        format!("(!{base})")
                    } else {
                        base
                    });
                }
                if op == "**" {
                    return Ok(match self.lang {
                        Language::Python | Language::JavaScript | Language::Ruby => {
                            format!("({ls} ** {rs})")
                        }
                        Language::Rust | Language::Mould => {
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
                        Language::Rust | Language::Mould => {
                            format!("format!(\"{{}}{{}}\", {ls}, {rs})")
                        }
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
        if self.classes.contains_key(name) {
            return self.expr(&Expr::New(name.to_string(), args.to_vec()));
        }
        let mut parts = Vec::new();
        for a in args {
            parts.push(self.expr(a)?);
        }
        let a0 = parts.first().cloned().unwrap_or_default();
        let joined = parts.join(", ");
        Ok(match name {
            "len" | "count" => match self.lang {
                Language::Python => format!("len({a0})"),
                Language::Ruby => format!("{a0}.length"),
                Language::JavaScript => format!("{a0}.length"),
                Language::Kotlin => {
                    let t = args.first().and_then(|a| self.expr_type(a));
                    if t == Some(Type::Str) {
                        format!("{a0}.length")
                    } else {
                        format!("{a0}.size")
                    }
                }
                Language::Rust | Language::Mould => format!("({a0}.len() as i64)"),
                Language::C => format!("(long long)strlen({a0})"),
                Language::Cpp => format!("(long long){a0}.size()"),
            },
            "abs" => match self.lang {
                Language::Python => format!("abs({a0})"),
                Language::Ruby => format!("({a0}).abs"),
                Language::JavaScript => format!("Math.abs({a0})"),
                Language::Kotlin => format!("Math.abs({a0})"),
                Language::Rust | Language::Mould => {
                    let t = args.first().and_then(|a| self.expr_type(a));
                    if t == Some(Type::Float) {
                        format!("(({a0}) as f64).abs()")
                    } else {
                        format!("(({a0}) as i64).abs()")
                    }
                }
                Language::C | Language::Cpp => format!("fabs({a0})"),
            },
            "sqrt" | "floor" | "ceil" | "sin" | "cos" | "tan" | "log" | "exp" => match self.lang {
                Language::Python => format!("__import__(\"math\").{name}({a0})"),
                Language::Ruby => format!("Math.{name}({a0})"),
                Language::JavaScript => format!("Math.{name}({a0})"),
                Language::Kotlin => format!("Math.{name}(({a0}).toDouble())"),
                Language::Rust | Language::Mould => format!("(({a0}) as f64).{name}()"),
                Language::C | Language::Cpp => format!("{name}({a0})"),
            },
            "round" => match self.lang {
                Language::Python => format!("round({a0})"),
                Language::Ruby => format!("({a0}).round"),
                Language::JavaScript => format!("Math.round({a0})"),
                Language::Kotlin => format!("Math.round(({a0}).toDouble())"),
                Language::Rust | Language::Mould => format!("(({a0}) as f64).round()"),
                Language::C | Language::Cpp => format!("round({a0})"),
            },
            "pow" => {
                let a1 = parts.get(1).cloned().unwrap_or_else(|| "2".into());
                match self.lang {
                    Language::Python | Language::Ruby | Language::JavaScript => {
                        format!("({a0} ** {a1})")
                    }
                    Language::Kotlin => format!("Math.pow(({a0}).toDouble(), ({a1}).toDouble())"),
                    Language::Rust | Language::Mould => {
                        format!("(({a0}) as f64).powf(({a1}) as f64)")
                    }
                    Language::C | Language::Cpp => format!("pow({a0}, {a1})"),
                }
            }
            "min" | "max"
                if args.len() == 1
                    && matches!(
                        args.first().and_then(|a| self.expr_type(a)),
                        Some(Type::List(_))
                    ) =>
            {
                self.method(&args[0], name, &[])?
            }
            "min" | "max" => match self.lang {
                Language::Python => format!("{name}({joined})"),
                Language::Ruby => format!("[{joined}].{name}"),
                Language::JavaScript => format!("Math.{name}({joined})"),
                Language::Kotlin => format!("{name}Of({joined})"),
                Language::Rust | Language::Mould => {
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
                Language::Rust | Language::Mould => format!("({a0} as i64)"),
                Language::C | Language::Cpp => format!("(long long)({a0})"),
            },
            "float" | "parseFloat" => match self.lang {
                Language::Python => format!("float({a0})"),
                Language::Ruby => format!("({a0}).to_f"),
                Language::JavaScript => format!("Number({a0})"),
                Language::Kotlin => format!("({a0}).toDouble()"),
                Language::Rust | Language::Mould => format!("({a0} as f64)"),
                Language::C | Language::Cpp => format!("(double)({a0})"),
            },
            "str" => {
                let ty = args.first().and_then(|a| self.expr_type(a));
                match self.lang {
                    Language::Python => format!("str({a0})"),
                    Language::Ruby => format!("({a0}).to_s"),
                    Language::JavaScript => format!("String({a0})"),
                    Language::Kotlin => format!("({a0}).toString()"),
                    Language::Rust | Language::Mould => {
                        if ty == Some(Type::Str) {
                            format!("({a0}).to_string()")
                        } else {
                            format!("format!(\"{{}}\", {a0})")
                        }
                    }
                    Language::Cpp => {
                        if ty == Some(Type::Str) {
                            a0.clone()
                        } else {
                            format!("std::to_string({a0})")
                        }
                    }
                    Language::C => {
                        if ty == Some(Type::Str) {
                            a0.clone()
                        } else {
                            return Err(Error::msg(
                                "unsupported for C: str() conversion of a number",
                            ));
                        }
                    }
                }
            }
            "bool" => match self.lang {
                Language::Python => format!("bool({a0})"),
                Language::Ruby => format!("!!({a0})"),
                Language::JavaScript => format!("Boolean({a0})"),
                Language::Kotlin => format!("({a0} != 0)"),
                Language::Rust | Language::Mould => format!("({a0} != 0)"),
                Language::C | Language::Cpp => format!("(bool)({a0})"),
            },
            "list" => match self.lang {
                Language::Python => format!("list({a0})"),
                Language::Ruby => format!("{a0}.dup"),
                Language::JavaScript => format!("[...{a0}]"),
                Language::Kotlin => format!("{a0}.toMutableList()"),
                Language::Rust | Language::Mould => format!("{a0}.clone()"),
                Language::Cpp => a0.clone(),
                Language::C => {
                    return Err(Error::msg("unsupported for C: list() (no dynamic arrays)"))
                }
            },
            _ => {
                if self.lang == Language::Ruby && self.closure_vars.contains(name) {
                    format!("{}.call({joined})", self.ident(name))
                } else {
                    format!("{}({joined})", self.ident(name))
                }
            }
        })
    }

    /// Emisja domknięcia jako wyrażenia. `hint` to typ pierwszego
    /// parametru z kontekstu (element listy w map/filter).
    fn lambda(
        &mut self,
        params: &[(String, Option<Type>)],
        body: &[Stmt],
        hint: Option<Type>,
    ) -> Result<String, Error> {
        let saved_vars = self.vars.clone();
        for (i, (name, ty)) in params.iter().enumerate() {
            let ty = ty
                .clone()
                .or_else(|| if i == 0 { hint.clone() } else { None });
            self.vars.insert(name.clone(), ty.unwrap_or(Type::Int));
        }
        let saved_reassigned = std::mem::replace(&mut self.reassigned, {
            let mut set = HashSet::new();
            Self::collect_reassigned(body, &mut set);
            set
        });
        let result = self.lambda_inner(params, body, hint);
        self.vars = saved_vars;
        self.reassigned = saved_reassigned;
        result
    }

    fn lambda_inner(
        &mut self,
        params: &[(String, Option<Type>)],
        body: &[Stmt],
        hint: Option<Type>,
    ) -> Result<String, Error> {
        let param_ty = |i: usize, ty: &Option<Type>| -> Option<Type> {
            ty.clone()
                .or_else(|| if i == 0 { hint.clone() } else { None })
        };
        Ok(match self.lang {
            Language::Python => {
                // tylko jedno wyrażenie; wieloinstrukcyjne domknięcie
                // przypisane do nazwy emituje stmt() jako def
                match body {
                    [Stmt::Return(Some(e))] => {
                        let code = self.expr(e)?;
                        let names: Vec<String> =
                            params.iter().map(|(n, _)| self.ident(n)).collect();
                        if names.is_empty() {
                            format!("(lambda: {code})")
                        } else {
                            format!("(lambda {}: {code})", names.join(", "))
                        }
                    }
                    _ => {
                        return Err(Error::msg(
                            "unsupported for Python: multi-statement closure as a value (assign it to a variable first)",
                        ))
                    }
                }
            }
            Language::Ruby => {
                let names: Vec<String> = params.iter().map(|(n, _)| self.ident(n)).collect();
                let body_code = self.block(body, 1)?;
                format!("->({}) {{\n{body_code}}}", names.join(", "))
            }
            Language::JavaScript => {
                let names: Vec<String> = params.iter().map(|(n, _)| self.ident(n)).collect();
                let body_code = self.block(body, 1)?;
                format!("({}) => {{\n{body_code}}}", names.join(", "))
            }
            Language::Kotlin => {
                // return w lambdzie Kotlina wraca z funkcji otaczającej:
                // ostatnie return zamieniamy na wyrażenie, inne to błąd.
                let mut stmts: Vec<Stmt> = body.to_vec();
                if let Some(Stmt::Return(value)) = stmts.last().cloned() {
                    stmts.pop();
                    if let Some(e) = value {
                        stmts.push(Stmt::ExprStmt(e));
                    }
                }
                fn has_return(stmts: &[Stmt]) -> bool {
                    stmts.iter().any(|stmt| match stmt {
                        Stmt::Return(_) => true,
                        Stmt::If { then, els, .. } => has_return(then) || has_return(els),
                        Stmt::While { body, .. }
                        | Stmt::ForRange { body, .. }
                        | Stmt::ForEach { body, .. } => has_return(body),
                        Stmt::Try { body, handler, finally, .. } => {
                            has_return(body) || has_return(handler) || has_return(finally)
                        }
                        _ => false,
                    })
                }
                if has_return(&stmts) {
                    return Err(Error::msg(
                        "unsupported for Kotlin: early return inside a closure",
                    ));
                }
                let body_code = self.block(&stmts, 1)?;
                if params.is_empty() {
                    format!("{{\n{body_code}}}")
                } else {
                    let names: Vec<String> = params
                        .iter()
                        .enumerate()
                        .map(|(i, (n, ty))| match param_ty(i, ty) {
                            Some(t) => {
                                format!("{}: {}", self.ident(n), self.type_name_owned(&t, true))
                            }
                            None => self.ident(n),
                        })
                        .collect();
                    format!("{{ {} ->\n{body_code}}}", names.join(", "))
                }
            }
            Language::Rust | Language::Mould => {
                let names: Vec<String> = params
                    .iter()
                    .enumerate()
                    .map(|(i, (n, ty))| match param_ty(i, ty) {
                        Some(t) => {
                            format!("{}: {}", self.ident(n), self.type_name_owned(&t, true))
                        }
                        None => self.ident(n),
                    })
                    .collect();
                // Ostatnie return jako wyrażenie końcowe: inaczej
                // wnioskowanie typu zwracanego domknięcia daje ().
                let body_code = match body.last() {
                    Some(Stmt::Return(Some(e))) => {
                        let mut code = self.block(&body[..body.len() - 1], 1)?;
                        if body.len() == 1 {
                            code.clear();
                        }
                        let tail = self.expr(e)?;
                        code.push_str(&format!("    {tail}\n"));
                        code
                    }
                    _ => self.block(body, 1)?,
                };
                let mv = if self.cpp_capture_copy { "move " } else { "" };
                format!("{mv}|{}| {{\n{body_code}}}", names.join(", "))
            }
            Language::Cpp => {
                let names: Vec<String> = params
                    .iter()
                    .enumerate()
                    .map(|(i, (n, ty))| {
                        let t = param_ty(i, ty).unwrap_or(Type::Int);
                        format!("{} {}", self.type_name_owned(&t, true), self.ident(n))
                    })
                    .collect();
                let ret = self.infer_body_ret(body).unwrap_or(Type::Void);
                let body_code = self.block(body, 1)?;
                let (capture, mutable) = if self.cpp_capture_copy {
                    ("[=]", " mutable")
                } else {
                    ("[&]", "")
                };
                if ret == Type::Void {
                    format!("{capture}({}){mutable} {{\n{body_code}}}", names.join(", "))
                } else {
                    format!(
                        "{capture}({}){mutable} -> {} {{\n{body_code}}}",
                        names.join(", "),
                        self.type_name_owned(&ret, true)
                    )
                }
            }
            Language::C => {
                return Err(Error::msg(
                    "unsupported for C: closure as a value (only a non-capturing closure assigned to a variable)",
                ))
            }
        })
    }

    /// Wartość funkcyjna jako argument map/filter/...: domknięcie,
    /// nazwa funkcji albo zmienna z domknięciem.
    fn fn_value(&mut self, arg: &Expr, elem_ty: Option<Type>) -> Result<String, Error> {
        match arg {
            Expr::Lambda { params, body } => self.lambda(params, body, elem_ty),
            Expr::Var(name) => Ok(match self.lang {
                Language::Kotlin
                    if self.func_ret.contains_key(name) && !self.closure_vars.contains(name) =>
                {
                    format!("::{}", self.ident(name))
                }
                _ => self.ident(name),
            }),
            other => self.expr(other),
        }
    }

    /// Zastosowanie funkcji do zmiennej elementu: f(x) / lambda(x).
    fn apply_fn(&mut self, arg: &Expr, var: &str, elem_ty: Option<Type>) -> Result<String, Error> {
        let code = self.fn_value(arg, elem_ty)?;
        Ok(match self.lang {
            Language::Ruby if matches!(arg, Expr::Var(n) if self.closure_vars.contains(n)) => {
                format!("{code}.call({var})")
            }
            _ => format!("{code}({var})"),
        })
    }

    /// Wywołanie metody użytkownika obj.m(args) / Class.m(args).
    fn method_call(&mut self, obj: &Expr, m: &str, args: &[Expr]) -> Result<String, Error> {
        let mut parts = Vec::new();
        for a in args {
            parts.push(self.expr(a)?);
        }
        let joined = parts.join(", ");
        let m_out = self.ident(m);
        // wywołanie statyczne: Class.m(args)
        if let Expr::Var(class) = obj {
            if self.classes.contains_key(class) {
                let class_out = self.ident(class);
                return Ok(match self.lang {
                    Language::Rust | Language::Cpp => {
                        format!("{class_out}::{m_out}({joined})")
                    }
                    Language::C => {
                        if joined.is_empty() {
                            format!("{class_out}_{m_out}()")
                        } else {
                            format!("{class_out}_{m_out}({joined})")
                        }
                    }
                    _ => format!("{class_out}.{m_out}({joined})"),
                });
            }
        }
        if matches!(obj, Expr::Var(n) if n == "self") {
            return Ok(match self.lang {
                Language::Python => format!("self.{m_out}({joined})"),
                Language::Ruby => format!("self.{m_out}({joined})"),
                Language::JavaScript | Language::Kotlin => {
                    format!("this.{m_out}({joined})")
                }
                Language::Cpp => format!("this->{m_out}({joined})"),
                Language::Rust | Language::Mould => format!(
                    "{}.{m_out}({joined})",
                    self.self_rename.clone().unwrap_or_else(|| "self".into())
                ),
                Language::C => {
                    let class = self.current_class.clone().ok_or_else(|| {
                        Error::msg("unsupported for C: method call without a known class")
                    })?;
                    let class_out = self.ident(&class);
                    match &self.self_rename {
                        Some(name) => {
                            if joined.is_empty() {
                                format!("{class_out}_{m_out}(&{name})")
                            } else {
                                format!("{class_out}_{m_out}(&{name}, {joined})")
                            }
                        }
                        None => {
                            if joined.is_empty() {
                                format!("{class_out}_{m_out}(self)")
                            } else {
                                format!("{class_out}_{m_out}(self, {joined})")
                            }
                        }
                    }
                }
            });
        }
        let oc = self.expr(obj)?;
        Ok(match self.lang {
            Language::C => {
                let class = match self.expr_type(obj) {
                    Some(Type::Named(class)) => class,
                    _ => {
                        return Err(Error::msg(&format!(
                            "unsupported for C: method '.{m}()' on a value of unknown class"
                        )))
                    }
                };
                let class_out = self.ident(&class);
                if joined.is_empty() {
                    format!("{class_out}_{m_out}(&{oc})")
                } else {
                    format!("{class_out}_{m_out}(&{oc}, {joined})")
                }
            }
            _ => format!("{oc}.{m_out}({joined})"),
        })
    }

    /// map/filter/any/all/find/each z domknięciem lub nazwą funkcji.
    fn method_higher(&mut self, obj: &Expr, m: &str, args: &[Expr]) -> Result<String, Error> {
        let oc = self.expr(obj)?;
        let elem_ty = match self.expr_type(obj) {
            Some(Type::List(e)) => Some(*e),
            Some(Type::Str) => Some(Type::Str),
            _ => None,
        };
        let f = args.first();
        // any/all bez funkcji: lista booli
        if (m == "any" || m == "all") && f.is_none() {
            return Ok(match (self.lang, m) {
                (Language::Python, _) => format!("{m}({oc})"),
                (Language::Ruby, "any") => format!("{oc}.any?"),
                (Language::Ruby, _) => format!("{oc}.all?"),
                (Language::JavaScript, "any") => format!("{oc}.some((x) => x)"),
                (Language::JavaScript, _) => format!("{oc}.every((x) => x)"),
                (Language::Kotlin, _) => format!("{oc}.{m}()"),
                (Language::Rust, "any") => format!("{oc}.iter().any(|x| *x)"),
                (Language::Rust, _) => format!("{oc}.iter().all(|x| *x)"),
                (Language::Cpp, "any") => {
                    format!("[&] {{ for (auto x : {oc}) if (x) return true; return false; }}()")
                }
                (Language::Cpp, _) => {
                    format!("[&] {{ for (auto x : {oc}) if (!x) return false; return true; }}()")
                }
                _ => unreachable!(),
            });
        }
        let f =
            f.ok_or_else(|| Error::msg(&format!("method '.{m}()' needs a function argument")))?;
        if m == "each" {
            return Err(Error::msg(
                "unsupported: '.each(...)' as a value (use it as a statement)",
            ));
        }
        if m == "reduce" {
            // kanonicznie [f, init?]
            let init = args.get(1);
            let init_code = match init {
                Some(init) => Some(self.expr(init)?),
                None => None,
            };
            return Ok(match self.lang {
                Language::Python => {
                    let fc = self.fn_value(f, elem_ty)?;
                    match &init_code {
                        Some(init) => {
                            format!("__import__(\"functools\").reduce({fc}, {oc}, {init})")
                        }
                        None => format!("__import__(\"functools\").reduce({fc}, {oc})"),
                    }
                }
                Language::JavaScript => {
                    let fc = self.fn_value(f, elem_ty)?;
                    match &init_code {
                        Some(init) => format!("{oc}.reduce({fc}, {init})"),
                        None => format!("{oc}.reduce({fc})"),
                    }
                }
                Language::Ruby => {
                    let block = match f {
                        Expr::Lambda { params, body } => {
                            let saved = self.vars.clone();
                            for (n, _) in params {
                                self.vars
                                    .insert(n.clone(), elem_ty.clone().unwrap_or(Type::Int));
                            }
                            let mut stmts: Vec<Stmt> = body.clone();
                            if let Some(Stmt::Return(Some(e))) = stmts.last().cloned() {
                                let n = stmts.len();
                                stmts[n - 1] = Stmt::ExprStmt(e);
                            }
                            let body_code = self.block(&stmts, 1)?;
                            self.vars = saved;
                            let names: Vec<String> =
                                params.iter().map(|(n, _)| self.ident(n)).collect();
                            format!("{{ |{}| {body_code} }}", names.join(", "))
                        }
                        Expr::Var(name) => {
                            if self.closure_vars.contains(name) {
                                format!("(&{})", self.ident(name))
                            } else {
                                format!("(&method(:{}))", self.ident(name))
                            }
                        }
                        other => format!("(&{})", self.expr(other)?),
                    };
                    let sep = if block.starts_with('(') { "" } else { " " };
                    match &init_code {
                        Some(init) => format!("{oc}.reduce({init}){sep}{block}"),
                        None => format!("{oc}.reduce{sep}{block}"),
                    }
                }
                Language::Kotlin => {
                    let fc = self.fn_value(f, elem_ty)?;
                    match &init_code {
                        Some(init) => format!("{oc}.fold({init}, {fc})"),
                        None => format!("{oc}.reduce({fc})"),
                    }
                }
                Language::Rust | Language::Mould => {
                    let fc = self.fn_value(f, elem_ty)?;
                    match &init_code {
                        Some(init) => format!("{oc}.iter().cloned().fold({init}, {fc})"),
                        None => format!("{oc}.iter().cloned().reduce({fc}).unwrap()"),
                    }
                }
                Language::Cpp => {
                    let elem = elem_ty
                        .clone()
                        .map(|t| self.type_name_owned(&t, true))
                        .unwrap_or_else(|| "long long".into());
                    let applied = {
                        let fc = self.fn_value(f, elem_ty.clone())?;
                        match self.lang {
                            Language::Ruby => unreachable!(),
                            _ => format!("{fc}(acc, x)"),
                        }
                    };
                    match &init_code {
                        Some(init) => format!(
                            "[&] {{ auto acc = {init}; for (auto x : {oc}) acc = {applied}; return acc; }}()"
                        ),
                        None => format!(
                            "[&] {{ auto v = {oc}; {elem} acc = v.front(); for (size_t i = 1; i < v.size(); i++) {{ {elem} x = v[i]; acc = {applied}; }} return acc; }}()"
                        ),
                    }
                }
                Language::C => unreachable!(),
            });
        }
        Ok(match self.lang {
            Language::Python => {
                let fc = self.fn_value(f, elem_ty.clone())?;
                match m {
                    "map" => format!("list(map({fc}, {oc}))"),
                    "filter" => format!("list(filter({fc}, {oc}))"),
                    "any" => format!("any({} for x in {oc})", self.apply_fn(f, "x", elem_ty)?),
                    "all" => format!("all({} for x in {oc})", self.apply_fn(f, "x", elem_ty)?),
                    "find" => format!(
                        "next((x for x in {oc} if {}), None)",
                        self.apply_fn(f, "x", elem_ty)?
                    ),
                    _ => unreachable!(),
                }
            }
            Language::JavaScript => {
                let fc = self.fn_value(f, elem_ty)?;
                match m {
                    "map" => format!("{oc}.map({fc})"),
                    "filter" => format!("{oc}.filter({fc})"),
                    "any" => format!("{oc}.some({fc})"),
                    "all" => format!("{oc}.every({fc})"),
                    "find" => format!("{oc}.find({fc})"),
                    _ => unreachable!(),
                }
            }
            Language::Ruby => {
                // lambda -> blok { |x| ... }; nazwa -> &nazwa / &method(:nazwa)
                let block = match f {
                    Expr::Lambda { params, body } => {
                        let saved = self.vars.clone();
                        for (n, _) in params {
                            self.vars
                                .insert(n.clone(), elem_ty.clone().unwrap_or(Type::Int));
                        }
                        // ostatnie return w bloku to wartość bloku
                        let mut stmts: Vec<Stmt> = body.clone();
                        if let Some(Stmt::Return(Some(e))) = stmts.last().cloned() {
                            let n = stmts.len();
                            stmts[n - 1] = Stmt::ExprStmt(e);
                        }
                        let body_code = self.block(&stmts, 1)?;
                        self.vars = saved;
                        let names: Vec<String> =
                            params.iter().map(|(n, _)| self.ident(n)).collect();
                        if names.is_empty() {
                            format!("{{ {body_code} }}")
                        } else {
                            format!("{{ |{}| {body_code} }}", names.join(", "))
                        }
                    }
                    Expr::Var(name) => {
                        if self.closure_vars.contains(name) {
                            format!("(&{})", self.ident(name))
                        } else {
                            format!("(&method(:{}))", self.ident(name))
                        }
                    }
                    other => format!("(&{})", self.expr(other)?),
                };
                let sep = if block.starts_with('(') { "" } else { " " };
                match m {
                    "map" => format!("{oc}.map{sep}{block}"),
                    "filter" => format!("{oc}.select{sep}{block}"),
                    "any" => format!("{oc}.any?{sep}{block}"),
                    "all" => format!("{oc}.all?{sep}{block}"),
                    "find" => format!("{oc}.find{sep}{block}"),
                    _ => unreachable!(),
                }
            }
            Language::Kotlin => {
                let fc = self.fn_value(f, elem_ty)?;
                match m {
                    "map" => format!("{oc}.map({fc}).toMutableList()"),
                    "filter" => format!("{oc}.filter({fc}).toMutableList()"),
                    "any" => format!("{oc}.any({fc})"),
                    "all" => format!("{oc}.all({fc})"),
                    "find" => format!("{oc}.find({fc})"),
                    _ => unreachable!(),
                }
            }
            Language::Rust | Language::Mould => match m {
                "map" => {
                    let fc = self.fn_value(f, elem_ty)?;
                    format!("{oc}.iter().cloned().map({fc}).collect::<Vec<_>>()")
                }
                "filter" | "find" | "any" | "all" => {
                    // filter/find/any/all dają domknięciu &element
                    let pred = match f {
                        Expr::Lambda { params, body } => {
                            let param = params
                                .first()
                                .map(|(n, _)| n.clone())
                                .unwrap_or_else(|| "x".into());
                            let saved = self.vars.clone();
                            self.vars
                                .insert(param.clone(), elem_ty.clone().unwrap_or(Type::Int));
                            let body_code = self.block(body, 1)?;
                            self.vars = saved;
                            format!("|{param}| {{ let {param} = {param}.clone();\n{body_code} }}")
                        }
                        Expr::Var(name) => {
                            let name_out = self.ident(name);
                            format!("|x| {name_out}(x.clone())")
                        }
                        other => {
                            let code = self.expr(other)?;
                            format!("|x| ({code})(x.clone())")
                        }
                    };
                    match m {
                        "filter" => {
                            format!("{oc}.iter().cloned().filter({pred}).collect::<Vec<_>>()")
                        }
                        "find" => format!("{oc}.iter().cloned().find({pred}).unwrap()"),
                        "any" => format!("{oc}.iter().any({pred})"),
                        _ => format!("{oc}.iter().all({pred})"),
                    }
                }
                _ => unreachable!(),
            },
            Language::Cpp => {
                let elem = elem_ty
                    .clone()
                    .map(|t| self.type_name_owned(&t, true))
                    .unwrap_or_else(|| "long long".into());
                match m {
                    "map" => {
                        let ret = match f {
                            Expr::Lambda { body, .. } => {
                                self.infer_body_ret(body).unwrap_or(Type::Int)
                            }
                            Expr::Var(name) => {
                                self.func_ret.get(name).cloned().unwrap_or(Type::Int)
                            }
                            _ => Type::Int,
                        };
                        let ret_name = self.type_name_owned(&ret, true);
                        let applied = self.apply_fn(f, "x", elem_ty)?;
                        format!(
                            "[&] {{ std::vector<{ret_name}> __t_r; for (auto x : {oc}) __t_r.push_back({applied}); return __t_r; }}()"
                        )
                    }
                    "filter" => {
                        let applied = self.apply_fn(f, "x", elem_ty)?;
                        format!(
                            "[&] {{ std::vector<{elem}> __t_r; for (auto x : {oc}) if ({applied}) __t_r.push_back(x); return __t_r; }}()"
                        )
                    }
                    "any" => {
                        let applied = self.apply_fn(f, "x", elem_ty)?;
                        format!(
                            "[&] {{ for (auto x : {oc}) if ({applied}) return true; return false; }}()"
                        )
                    }
                    "all" => {
                        let applied = self.apply_fn(f, "x", elem_ty)?;
                        format!(
                            "[&] {{ for (auto x : {oc}) if (!({applied})) return false; return true; }}()"
                        )
                    }
                    "find" => {
                        let applied = self.apply_fn(f, "x", elem_ty)?;
                        format!(
                            "[&] {{ for (auto x : {oc}) if ({applied}) return x; return {elem}(); }}()"
                        )
                    }
                    _ => unreachable!(),
                }
            }
            Language::C => unreachable!(),
        })
    }

    fn method(&mut self, obj: &Expr, m: &str, args: &[Expr]) -> Result<String, Error> {
        if self.lang == Language::C {
            return Err(Error::msg(&format!("unsupported for C: method '.{m}()'")));
        }
        // Metody wyższego rzędu z argumentem funkcyjnym.
        if ["map", "filter", "any", "all", "find", "each", "reduce"].contains(&m) {
            return self.method_higher(obj, m, args);
        }
        let oc = self.expr(obj)?;
        let mut parts = Vec::new();
        for a in args {
            parts.push(self.expr(a)?);
        }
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
            (Language::Python, "sum") => format!("sum({oc})"),
            (Language::Python, "min") => format!("min({oc})"),
            (Language::Python, "max") => format!("max({oc})"),
            (Language::Python, "first") => format!("{oc}[0]"),
            (Language::Python, "last") => format!("{oc}[-1]"),
            (Language::Python, "index_of") => format!("{oc}.index({a0})"),
            (Language::Python, "insert") => format!("{oc}.insert({a0}, {a1})"),
            (Language::Python, "remove_at") => format!("{oc}.pop({a0})"),
            (Language::Python, "slice") => format!("{oc}[{a0}:{a1}]"),
            (Language::Python, "capitalize") => format!("{oc}.capitalize()"),
            (Language::Python, "title") => format!("{oc}.title()"),
            (Language::Python, "is_empty") => format!("(len({oc}) == 0)"),
            (Language::Python, "get") => {
                if parts.len() >= 2 { format!("{oc}.get({a0}, {a1})") } else { format!("{oc}.get({a0})") }
            }
            (Language::Python, "has_key") => format!("({a0} in {oc})"),
            (Language::Python, "repeat") => format!("({oc} * {a0})"),
            (Language::Python, "count_of") => format!("{oc}.count({a0})"),
            (Language::Python, "abs") => format!("abs({oc})"),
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
            (Language::Ruby, "sum") => format!("{oc}.sum"),
            (Language::Ruby, "min") => format!("{oc}.min"),
            (Language::Ruby, "max") => format!("{oc}.max"),
            (Language::Ruby, "first") => format!("{oc}.first"),
            (Language::Ruby, "last") => format!("{oc}.last"),
            (Language::Ruby, "index_of") => format!("{oc}.index({a0})"),
            (Language::Ruby, "insert") => format!("{oc}.insert({a0}, {a1})"),
            (Language::Ruby, "remove_at") => format!("{oc}.delete_at({a0})"),
            (Language::Ruby, "slice") => format!("{oc}[{a0}...{a1}]"),
            (Language::Ruby, "capitalize") => format!("{oc}.capitalize"),
            (Language::Ruby, "title") => format!("{oc}.split.map {{ |w| w.capitalize }}.join(\" \")"),
            (Language::Ruby, "is_empty") => format!("{oc}.empty?"),
            (Language::Ruby, "get") => {
                if parts.len() >= 2 { format!("{oc}.fetch({a0}, {a1})") } else { format!("{oc}[{a0}]") }
            }
            (Language::Ruby, "has_key") => format!("{oc}.key?({a0})"),
            (Language::Ruby, "repeat") => format!("({oc} * {a0})"),
            (Language::Ruby, "count_of") => format!("{oc}.count({a0})"),
            (Language::Ruby, "abs") => format!("({oc}).abs"),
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
            (Language::JavaScript, "sort") => format!("[...{oc}].sort((a, b) => (a < b ? -1 : a > b ? 1 : 0))"),
            (Language::JavaScript, "reverse") => format!("[...{oc}].reverse()"),
            (Language::JavaScript, "sum") => format!("{oc}.reduce((a, b) => a + b, 0)"),
            (Language::JavaScript, "min") => format!("Math.min(...{oc})"),
            (Language::JavaScript, "max") => format!("Math.max(...{oc})"),
            (Language::JavaScript, "first") => format!("{oc}[0]"),
            (Language::JavaScript, "last") => format!("{oc}[{oc}.length - 1]"),
            (Language::JavaScript, "index_of") => format!("{oc}.indexOf({a0})"),
            (Language::JavaScript, "insert") => format!("{oc}.splice({a0}, 0, {a1})"),
            (Language::JavaScript, "remove_at") => format!("{oc}.splice({a0}, 1)[0]"),
            (Language::JavaScript, "slice") => format!("{oc}.slice({a0}, {a1})"),
            (Language::JavaScript, "capitalize") => {
                format!("({oc}.charAt(0).toUpperCase() + {oc}.slice(1).toLowerCase())")
            }
            (Language::JavaScript, "title") => {
                format!("{oc}.split(\" \").map((w) => w.charAt(0).toUpperCase() + w.slice(1).toLowerCase()).join(\" \")")
            }
            (Language::JavaScript, "is_empty") => format!("({oc}.length === 0)"),
            (Language::JavaScript, "get") => {
                if parts.len() >= 2 {
                    format!("({a0} in {oc} ? {oc}[{a0}] : {a1})")
                } else {
                    format!("{oc}[{a0}]")
                }
            }
            (Language::JavaScript, "has_key") => format!("({a0} in {oc})"),
            (Language::JavaScript, "repeat") => format!("{oc}.repeat({a0})"),
            (Language::JavaScript, "count_of") => {
                format!("{oc}.filter((x) => x === {a0}).length")
            }
            (Language::JavaScript, "abs") => format!("Math.abs({oc})"),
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
            (Language::Kotlin, "sum") => format!("{oc}.sum()"),
            (Language::Kotlin, "min") => format!("{oc}.min()"),
            (Language::Kotlin, "max") => format!("{oc}.max()"),
            (Language::Kotlin, "first") => format!("{oc}.first()"),
            (Language::Kotlin, "last") => format!("{oc}.last()"),
            (Language::Kotlin, "index_of") => format!("{oc}.indexOf({a0})"),
            (Language::Kotlin, "insert") => format!("{oc}.add({a0}.toInt(), {a1})"),
            (Language::Kotlin, "remove_at") => format!("{oc}.removeAt({a0}.toInt())"),
            (Language::Kotlin, "slice") => {
                let ty = self.expr_type(obj);
                if ty == Some(Type::Str) {
                    format!("{oc}.substring({a0}.toInt(), {a1}.toInt())")
                } else {
                    format!("{oc}.subList({a0}.toInt(), {a1}.toInt()).toMutableList()")
                }
            }
            (Language::Kotlin, "capitalize") => {
                format!("{oc}.replaceFirstChar {{ it.uppercase() }}")
            }
            (Language::Kotlin, "title") => {
                format!("{oc}.split(\" \").joinToString(\" \") {{ it.replaceFirstChar {{ c -> c.uppercase() }} }}")
            }
            (Language::Kotlin, "is_empty") => format!("{oc}.isEmpty()"),
            (Language::Kotlin, "get") => {
                if parts.len() >= 2 {
                    format!("{oc}.getOrDefault({a0}, {a1})")
                } else {
                    format!("{oc}[{a0}]!!")
                }
            }
            (Language::Kotlin, "has_key") => format!("{oc}.containsKey({a0})"),
            (Language::Kotlin, "repeat") => format!("{oc}.repeat({a0}.toInt())"),
            (Language::Kotlin, "count_of") => format!("{oc}.count {{ it == {a0} }}"),
            (Language::Kotlin, "abs") => format!("Math.abs({oc})"),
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
            (Language::Rust, "contains") => {
                let ty = self.expr_type(obj);
                match ty {
                    Some(Type::Str) => format!("{oc}.contains({a0})"),
                    Some(Type::Dict(_, _)) => {
                        if matches!(args.first(), Some(Expr::Str(_))) {
                            format!("{oc}.contains_key({a0})")
                        } else {
                            format!("{oc}.contains_key(&{a0})")
                        }
                    }
                    _ => {
                        if matches!(args.first(), Some(Expr::Str(_))) {
                            format!("{oc}.contains(&{a0}.to_string())")
                        } else {
                            format!("{oc}.contains(&{a0})")
                        }
                    }
                }
            }
            (Language::Rust, "starts_with") => format!("{oc}.starts_with({a0})"),
            (Language::Rust, "ends_with") => format!("{oc}.ends_with({a0})"),
            (Language::Rust, "append") => {
                if matches!(args.first(), Some(Expr::Str(_))) {
                    format!("{oc}.push({a0}.to_string())")
                } else {
                    format!("{oc}.push({a0})")
                }
            }
            (Language::Rust, "pop") => format!("{oc}.pop().unwrap()"),
            (Language::Rust, "keys") => format!("{oc}.keys().cloned().collect::<Vec<_>>()"),
            (Language::Rust, "values") => format!("{oc}.values().cloned().collect::<Vec<_>>()"),
            (Language::Rust, "sort") => format!("{{ let mut v = {oc}.clone(); v.sort(); v }}"),
            (Language::Rust, "reverse") => format!("{{ let mut v = {oc}.clone(); v.reverse(); v }}"),
            (Language::Rust, "sum") => {
                let elem = match self.expr_type(obj) {
                    Some(Type::List(e)) => self.type_name_owned(&e, true),
                    _ => "i64".into(),
                };
                format!("{oc}.iter().sum::<{elem}>()")
            }
            (Language::Rust, "min") => format!("*{oc}.iter().min().unwrap()"),
            (Language::Rust, "max") => format!("*{oc}.iter().max().unwrap()"),
            (Language::Rust, "first") => format!("{oc}.first().unwrap().clone()"),
            (Language::Rust, "last") => format!("{oc}.last().unwrap().clone()"),
            (Language::Rust, "index_of") => {
                format!("{oc}.iter().position(|v| *v == {a0}).map(|i| i as i64).unwrap_or(-1)")
            }
            (Language::Rust, "insert") => {
                if matches!(args.get(1), Some(Expr::Str(_))) {
                    format!("{oc}.insert({a0} as usize, {a1}.to_string())")
                } else {
                    format!("{oc}.insert({a0} as usize, {a1})")
                }
            }
            (Language::Rust, "remove_at") => format!("{oc}.remove({a0} as usize)"),
            (Language::Rust, "slice") => {
                let ty = self.expr_type(obj);
                if ty == Some(Type::Str) {
                    format!("{oc}[{a0} as usize..{a1} as usize].to_string()")
                } else {
                    format!("{oc}[{a0} as usize..{a1} as usize].to_vec()")
                }
            }
            (Language::Rust, "capitalize") => {
                format!("{{ let s = {oc}.to_lowercase(); let mut c = s.chars(); match c.next() {{ Some(f) => f.to_uppercase().collect::<String>() + c.as_str(), None => String::new() }} }}")
            }
            (Language::Rust, "title") => {
                format!("{oc}.split(' ').map(|w| {{ let s = w.to_lowercase(); let mut c = s.chars(); match c.next() {{ Some(f) => f.to_uppercase().collect::<String>() + c.as_str(), None => String::new() }} }}).collect::<Vec<_>>().join(\" \")")
            }
            (Language::Rust, "is_empty") => format!("{oc}.is_empty()"),
            (Language::Rust, "get") => {
                let key = if matches!(args.first(), Some(Expr::Str(_))) {
                    a0.clone()
                } else {
                    format!("&{a0}")
                };
                if parts.len() >= 2 {
                    format!("{oc}.get({key}).cloned().unwrap_or({a1})")
                } else {
                    format!("{oc}[{key}].clone()")
                }
            }
            (Language::Rust, "has_key") => {
                if matches!(args.first(), Some(Expr::Str(_))) {
                    format!("{oc}.contains_key({a0})")
                } else {
                    format!("{oc}.contains_key(&{a0})")
                }
            }
            (Language::Rust, "repeat") => format!("{oc}.repeat({a0} as usize)"),
            (Language::Rust, "count_of") => {
                format!("{oc}.iter().filter(|v| **v == {a0}).count() as i64")
            }
            (Language::Rust, "abs") => format!("({oc}).abs()"),
            (Language::Cpp, "upper") => format!("[] (std::string v) {{ for (auto& c : v) c = std::toupper(c); return v; }}({oc})"),
            (Language::Cpp, "lower") => format!("[] (std::string v) {{ for (auto& c : v) c = std::tolower(c); return v; }}({oc})"),
            (Language::Cpp, "trim") => format!("[] (std::string v) {{ auto b = v.find_first_not_of(\" \\t\\n\\r\"); auto e = v.find_last_not_of(\" \\t\\n\\r\"); return b == std::string::npos ? std::string() : v.substr(b, e - b + 1); }}({oc})"),
            (Language::Cpp, "replace") => format!("[] (std::string v, const std::string& from, const std::string& to) {{ size_t p = 0; while ((p = v.find(from, p)) != std::string::npos) {{ v.replace(p, from.size(), to); p += to.size(); }} return v; }}({oc}, {a0}, {a1})"),
            (Language::Cpp, "starts_with") => format!("({oc}.rfind({a0}, 0) == 0)"),
            (Language::Cpp, "ends_with") => format!("({oc}.size() >= std::string({a0}).size() && {oc}.compare({oc}.size() - std::string({a0}).size(), std::string::npos, {a0}) == 0)"),
            (Language::Cpp, "append") => format!("{oc}.push_back({a0})"),
            (Language::Cpp, "pop") => {
                format!("[&] {{ auto v = {oc}.back(); {oc}.pop_back(); return v; }}()")
            }
            (Language::Cpp, "contains") => format!("({oc}.find({a0}) != std::string::npos)"),
            (Language::Cpp, "sort") => format!("{{ auto v = {oc}; std::sort(v.begin(), v.end()); v; }}"),
            (Language::Cpp, "split") => {
                if parts.is_empty() {
                    format!("[&] {{ std::vector<std::string> r; std::string cur; for (char c : {oc}) {{ if (c == ' ' || c == '\\t' || c == '\\n') {{ if (!cur.empty()) {{ r.push_back(cur); cur.clear(); }} }} else cur += c; }} if (!cur.empty()) r.push_back(cur); return r; }}()")
                } else {
                    format!("[&] {{ std::vector<std::string> r; std::string s = {oc}; std::string sep = {a0}; size_t p = 0; while (true) {{ size_t q = s.find(sep, p); if (q == std::string::npos) {{ r.push_back(s.substr(p)); break; }} r.push_back(s.substr(p, q - p)); p = q + sep.size(); }} return r; }}()")
                }
            }
            (Language::Cpp, "join") => {
                format!("[&] {{ std::string r; bool first = true; for (auto& x : {a0}) {{ if (!first) r += {oc}; first = false; r += x; }} return r; }}()")
            }
            (Language::Cpp, "keys") => {
                let kt = match self.expr_type(obj) {
                    Some(Type::Dict(k, _)) => self.type_name_owned(&k, true),
                    _ => "std::string".into(),
                };
                format!("[&] {{ std::vector<{kt}> r; for (auto& kv : {oc}) r.push_back(kv.first); return r; }}()")
            }
            (Language::Cpp, "values") => {
                let vt = match self.expr_type(obj) {
                    Some(Type::Dict(_, v)) => self.type_name_owned(&v, true),
                    _ => "long long".into(),
                };
                format!("[&] {{ std::vector<{vt}> r; for (auto& kv : {oc}) r.push_back(kv.second); return r; }}()")
            }
            (Language::Cpp, "reverse") => {
                format!("[&] {{ auto v = {oc}; std::reverse(v.begin(), v.end()); return v; }}()")
            }
            (Language::Cpp, "sum") => {
                let elem_ty = match self.expr_type(obj) {
                    Some(Type::List(e)) => *e,
                    _ => Type::Int,
                };
                let zero = self.zero_value(&elem_ty)?;
                format!(
                    "[&] {{ auto __t_r = {zero}; for (auto x : {oc}) __t_r += x; return __t_r; }}()"
                )
            }
            (Language::Cpp, "min") => {
                format!("[&] {{ auto __t_v = {oc}; auto __t_r = __t_v.front(); for (auto x : __t_v) if (x < __t_r) __t_r = x; return __t_r; }}()")
            }
            (Language::Cpp, "max") => {
                format!("[&] {{ auto __t_v = {oc}; auto __t_r = __t_v.front(); for (auto x : __t_v) if (x > __t_r) __t_r = x; return __t_r; }}()")
            }
            (Language::Cpp, "first") => format!("{oc}.front()"),
            (Language::Cpp, "last") => format!("{oc}.back()"),
            (Language::Cpp, "index_of") => {
                format!("[&] {{ long long i = 0; for (auto x : {oc}) {{ if (x == {a0}) return i; i++; }} return -1LL; }}()")
            }
            (Language::Cpp, "insert") => format!("{oc}.insert({oc}.begin() + {a0}, {a1})"),
            (Language::Cpp, "remove_at") => {
                format!("[&] {{ auto v = {oc}[{a0}]; {oc}.erase({oc}.begin() + {a0}); return v; }}()")
            }
            (Language::Cpp, "slice") => {
                let ty = self.expr_type(obj);
                if ty == Some(Type::Str) {
                    format!("{oc}.substr({a0}, {a1} - {a0})")
                } else {
                    let elem = match ty {
                        Some(Type::List(e)) => self.type_name_owned(&e, true),
                        _ => "long long".into(),
                    };
                    format!("std::vector<{elem}>({oc}.begin() + {a0}, {oc}.begin() + {a1})")
                }
            }
            (Language::Cpp, "capitalize") => {
                format!("[&] {{ std::string v = {oc}; for (auto& c : v) c = std::tolower(c); if (!v.empty()) v[0] = std::toupper(v[0]); return v; }}()")
            }
            (Language::Cpp, "title") => {
                format!("[&] {{ std::string v = {oc}; bool start = true; for (auto& c : v) {{ if (c == ' ') start = true; else if (start) {{ c = std::toupper(c); start = false; }} else c = std::tolower(c); }} return v; }}()")
            }
            (Language::Cpp, "is_empty") => format!("{oc}.empty()"),
            (Language::Cpp, "get") => {
                if parts.len() >= 2 {
                    format!("({oc}.count({a0}) ? {oc}.at({a0}) : {a1})")
                } else {
                    format!("{oc}.at({a0})")
                }
            }
            (Language::Cpp, "has_key") => format!("({oc}.count({a0}) > 0)"),
            (Language::Cpp, "repeat") => {
                format!("[&] {{ std::string r; for (long long i = 0; i < {a0}; i++) r += {oc}; return r; }}()")
            }
            (Language::Cpp, "count_of") => {
                format!("[&] {{ long long n = 0; for (auto x : {oc}) if (x == {a0}) n++; return n; }}()")
            }
            (Language::Cpp, "abs") => format!("std::abs({oc})"),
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
            Language::Rust | Language::Mould => {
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
                    format!(
                        "{pad}process.stdout.write(String({}));\n",
                        parts.join(" + \" \" + ")
                    )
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
            Language::Rust | Language::Mould => {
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
                // Domknięcie przypisane do nazwy: Python wieloinstrukcyjne
                // jako def, C jako wskaźnik na hoistowaną funkcję,
                // Rust mut, gdy przypisuje przechwycone zmienne.
                if let Expr::Lambda { params, body } = value {
                    let ret = self.infer_body_ret(body).unwrap_or(Type::Void);
                    let ptys: Vec<Type> =
                        self.func_params.get(name).cloned().unwrap_or_else(|| {
                            params
                                .iter()
                                .map(|(_, t)| t.clone().unwrap_or(Type::Int))
                                .collect()
                        });
                    self.vars.insert(
                        name.clone(),
                        Type::Func(ptys.clone(), Box::new(ret.clone())),
                    );
                    self.closure_vars.insert(name.clone());
                    let name_out = self.ident(name);
                    let saved_capture = self.cpp_capture_copy;
                    if self.escape_vars.contains(name) {
                        self.cpp_capture_copy = true;
                    }
                    let result = (|| -> Result<String, Error> {
                        match lang {
                            Language::Python => {
                                if matches!(body.as_slice(), [Stmt::Return(Some(_))]) {
                                    let code = self.lambda(params, body, None)?;
                                    return Ok(format!("{pad}{name_out} = {code}\n"));
                                }
                                let func =
                                    Function::new(name.clone(), params.clone(), None, body.clone());
                                let code = self.function(&func)?;
                                // function() emituje od kolumny 0; przesuń wcięcie
                                let indented = code
                                    .lines()
                                    .map(|line| {
                                        if line.is_empty() {
                                            String::new()
                                        } else {
                                            format!("{pad}{line}")
                                        }
                                    })
                                    .collect::<Vec<_>>()
                                    .join("\n");
                                Ok(format!("{indented}\n"))
                            }
                            Language::C => {
                                let (_, assigned) = free_vars(body, params);
                                let (read, _) = free_vars(body, params);
                                let captures: Vec<&String> = read
                                    .iter()
                                    .filter(|n| {
                                        !self.func_ret.contains_key(*n)
                                            && !self.classes.contains_key(*n)
                                    })
                                    .collect();
                                if !captures.is_empty() || !assigned.is_empty() {
                                    return Err(Error::msg(&format!(
                                    "unsupported for C: capturing closure '{name}' (C has no closures)"
                                )));
                                }
                                let param_tys: Vec<String> =
                                    ptys.iter().map(|t| self.type_name_owned(t, true)).collect();
                                let ret_name = self.type_name_owned(&ret, true);
                                Ok(format!(
                                    "{pad}{ret_name} (*{name_out})({}) = __lambda_{name_out};\n",
                                    if param_tys.is_empty() {
                                        "void".into()
                                    } else {
                                        param_tys.join(", ")
                                    }
                                ))
                            }
                            Language::Rust | Language::Mould => {
                                let (_, assigned) = free_vars(body, params);
                                let kw = if assigned.is_empty() && !self.reassigned.contains(name) {
                                    "let"
                                } else {
                                    "let mut"
                                };
                                let code = self.lambda(params, body, None)?;
                                Ok(format!("{pad}{kw} {name_out} = {code};\n"))
                            }
                            Language::Kotlin => {
                                let kw = if self.reassigned.contains(name) {
                                    "var"
                                } else {
                                    "val"
                                };
                                let code = self.lambda(params, body, None)?;
                                Ok(format!("{pad}{kw} {name_out} = {code}\n"))
                            }
                            Language::JavaScript => {
                                let code = self.lambda(params, body, None)?;
                                Ok(format!("{pad}let {name_out} = {code};\n"))
                            }
                            Language::Ruby => {
                                let code = self.lambda(params, body, None)?;
                                Ok(format!("{pad}{name_out} = {code}\n"))
                            }
                            Language::Cpp => {
                                let code = self.lambda(params, body, None)?;
                                Ok(format!("{pad}auto {name_out} = {code};\n"))
                            }
                        }
                    })();
                    self.cpp_capture_copy = saved_capture;
                    return result;
                }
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
                        let kw = if self.reassigned.contains(name) {
                            "var"
                        } else {
                            "val"
                        };
                        match &inferred {
                            Some(t) => format!(
                                "{pad}{kw} {name_out}: {} = {code}\n",
                                self.type_name_owned(t, true)
                            ),
                            None => format!("{pad}{kw} {name_out} = {code}\n"),
                        }
                    }
                    Language::Rust | Language::Mould => {
                        let kw = if self.reassigned.contains(name)
                            || matches!(inferred, Some(Type::Func(_, _)))
                        {
                            "let mut"
                        } else {
                            "let"
                        };
                        match inferred {
                            Some(ref t)
                                if !matches!(
                                    value,
                                    Expr::Int(_) | Expr::Float(_) | Expr::Bool(_)
                                ) && !matches!(t, Type::Str | Type::Func(_, _)) =>
                            {
                                format!(
                                    "{pad}{kw} {name_out}: {} = {code};\n",
                                    self.type_name_owned(t, true)
                                )
                            }
                            _ => format!("{pad}{kw} {name_out} = {code};\n"),
                        }
                    }
                    Language::C | Language::Cpp => {
                        let t = inferred.clone().unwrap_or(Type::Int);
                        if let Type::Func(ptys, ret) = &t {
                            if lang == Language::C {
                                let param_tys: Vec<String> = ptys
                                    .iter()
                                    .map(|pt| self.type_name_owned(pt, true))
                                    .collect();
                                format!(
                                    "{pad}{} (*{name_out})({}) = {code};\n",
                                    self.type_name_owned(ret, true),
                                    if param_tys.is_empty() {
                                        "void".into()
                                    } else {
                                        param_tys.join(", ")
                                    }
                                )
                            } else {
                                format!(
                                    "{pad}{} {name_out} = {code};\n",
                                    self.type_name_owned(&t, true)
                                )
                            }
                        } else {
                            format!(
                                "{pad}{} {name_out} = {code};\n",
                                self.type_name_owned(&t, true)
                            )
                        }
                    }
                }
            }
            Stmt::Assign { name, op, value } => {
                if lang == Language::C && op.is_none() {
                    if let Expr::Lambda { .. } = value {
                        let name_out = self.ident(name);
                        return Ok(format!("{pad}{name_out} = __lambda_{name_out};\n"));
                    }
                }
                let mut code = self.expr(value)?;
                if lang == Language::Rust
                    && op.is_none()
                    && self.vars.get(name) == Some(&Type::Str)
                    && matches!(value, Expr::Str(_) | Expr::Var(_))
                {
                    code = format!("{code}.to_string()");
                }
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
                            format!(
                                "{pad}{name_out} = format!(\"{{}}{{}}\", {name_out}, {code});\n"
                            )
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
                if let Expr::Method(obj, m, args) = e {
                    if m == "each" {
                        if let Some(Expr::Lambda { params, body }) = args.first() {
                            let var = params
                                .first()
                                .map(|(n, _)| n.clone())
                                .unwrap_or_else(|| "x".into());
                            let foreach = Stmt::ForEach {
                                var,
                                iter: (**obj).clone(),
                                body: body.clone(),
                            };
                            return self.stmt(&foreach, indent);
                        }
                        return Err(Error::msg(
                            "unsupported: '.each(...)' without a closure argument",
                        ));
                    }
                }
                let code = self.expr(e)?;
                match lang {
                    Language::Python | Language::Ruby | Language::Kotlin => {
                        format!("{pad}{code}\n")
                    }
                    _ => format!("{pad}{code};\n"),
                }
            }
            Stmt::Return(value) => match value {
                Some(Expr::Lambda { params, body }) => {
                    let saved_capture = self.cpp_capture_copy;
                    self.cpp_capture_copy = true;
                    let code = self.lambda(params, body, None);
                    self.cpp_capture_copy = saved_capture;
                    let code = code?;
                    match lang {
                        Language::Python | Language::Ruby | Language::Kotlin => {
                            format!("{pad}return {code}\n")
                        }
                        _ => format!("{pad}return {code};\n"),
                    }
                }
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
                    Language::Rust | Language::Mould => {
                        format!("{pad}while {cond_code} {{\n{body_code}{pad}}}\n")
                    }
                    _ => format!("{pad}while ({cond_code}) {{\n{body_code}{pad}}}\n"),
                }
            }
            Stmt::ForRange {
                var,
                start,
                end,
                step,
                body,
            } => {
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
                    Language::Rust | Language::Mould => match &step_code {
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
                    Language::Ruby => {
                        format!("{pad}{iter_code}.each do |{var_out}|\n{body_code}{pad}end\n")
                    }
                    Language::Rust | Language::Mould => format!(
                        "{pad}for {var_out} in {iter_code}.clone() {{\n{body_code}{pad}}}\n"
                    ),
                    Language::Kotlin => {
                        format!("{pad}for ({var_out} in {iter_code}) {{\n{body_code}{pad}}}\n")
                    }
                    Language::JavaScript => format!(
                        "{pad}for (const {var_out} of {iter_code}) {{\n{body_code}{pad}}}\n"
                    ),
                    Language::Cpp => {
                        format!("{pad}for (auto {var_out} : {iter_code}) {{\n{body_code}{pad}}}\n")
                    }
                    Language::C => return Err(Error::msg("unsupported for C: for-each over list")),
                }
            }
            Stmt::SetIndex {
                target,
                index,
                op,
                value,
            } => {
                let tc = self.expr(target)?;
                let ic = self.expr(index)?;
                let vc = self.expr(value)?;
                let lhs = match lang {
                    Language::Rust | Language::Mould => {
                        let t = self.expr_type(target);
                        match t {
                            Some(Type::Dict(_, _)) => format!("{tc}[{ic}]"),
                            _ => format!("{tc}[{ic} as usize]"),
                        }
                    }
                    Language::Kotlin => format!("{tc}[{ic}.toInt()]"),
                    _ => format!("{tc}[{ic}]"),
                };
                // Rust dict insert przez IndexMut wymaga entry; dla słownika emituj insert
                if lang == Language::Rust
                    && matches!(self.expr_type(target), Some(Type::Dict(_, _)))
                    && op.is_none()
                {
                    let key = if matches!(index, Expr::Str(_)) {
                        format!("{ic}.to_string()")
                    } else if matches!(index, Expr::Var(_))
                        && matches!(self.expr_type(index), Some(Type::Str))
                    {
                        format!("{ic}.clone()")
                    } else {
                        ic.clone()
                    };
                    let val = if matches!(value, Expr::Str(_)) {
                        format!("{vc}.to_string()")
                    } else {
                        vc.clone()
                    };
                    format!("{pad}{tc}.insert({key}, {val});\n")
                } else {
                    match op {
                        None => match lang {
                            Language::Python | Language::Ruby | Language::Kotlin => {
                                format!("{pad}{lhs} = {vc}\n")
                            }
                            _ => format!("{pad}{lhs} = {vc};\n"),
                        },
                        Some(op) => match lang {
                            Language::Python | Language::Ruby | Language::Kotlin => {
                                format!("{pad}{lhs} {op}= {vc}\n")
                            }
                            _ => format!("{pad}{lhs} {op}= {vc};\n"),
                        },
                    }
                }
            }
            Stmt::SetField {
                target,
                field,
                op,
                value,
            } => {
                let lhs = self.expr(&Expr::Field(Box::new(target.clone()), field.clone()))?;
                let mut vc = self.expr(value)?;
                if lang == Language::Rust && op.is_none() {
                    let field_ty =
                        self.expr_type(&Expr::Field(Box::new(target.clone()), field.clone()));
                    if field_ty == Some(Type::Str) && matches!(value, Expr::Str(_) | Expr::Var(_)) {
                        vc = format!("{vc}.to_string()");
                    }
                }
                match op {
                    None => match lang {
                        Language::Python | Language::Ruby | Language::Kotlin => {
                            format!("{pad}{lhs} = {vc}\n")
                        }
                        _ => format!("{pad}{lhs} = {vc};\n"),
                    },
                    Some(op) => {
                        // Rust: self.name += "x" dla String przez format!
                        let field_ty =
                            self.expr_type(&Expr::Field(Box::new(target.clone()), field.clone()));
                        if op == "+" && field_ty == Some(Type::Str) && lang == Language::Rust {
                            format!("{pad}{lhs} = format!(\"{{}}{{}}\", {lhs}, {vc});\n")
                        } else {
                            match lang {
                                Language::Python | Language::Ruby | Language::Kotlin => {
                                    format!("{pad}{lhs} {op}= {vc}\n")
                                }
                                _ => format!("{pad}{lhs} {op}= {vc};\n"),
                            }
                        }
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
                    Language::Rust | Language::Mould => format!("{pad}panic!(\"{{}}\", {code});\n"),
                    Language::C => return Err(Error::msg("unsupported for C: throw/exceptions")),
                }
            }
            Stmt::Try {
                body,
                err_var,
                handler,
                finally,
            } => {
                let body_code = self.block(body, indent + 1)?;
                let handler_code = if handler.is_empty() {
                    String::new()
                } else {
                    self.block(handler, indent + 1)?
                };
                let finally_code = if finally.is_empty() {
                    String::new()
                } else {
                    self.block(finally, indent + 1)?
                };
                let ev = self.ident(&err_var.clone().unwrap_or_else(|| "e".into()));
                match lang {
                    Language::Python => {
                        let mut out = format!("{pad}try:\n{body_code}");
                        if !handler.is_empty() {
                            out.push_str(&format!(
                                "{pad}except Exception as {ev}:\n{handler_code}"
                            ));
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
                            out.push_str(&format!(
                                " catch ({ev}: Exception) {{\n{handler_code}{pad}}}"
                            ));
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
                            out.push_str(&format!(
                                " catch (const std::exception& {ev}) {{\n{handler_code}{pad}}}"
                            ));
                        }
                        if !finally.is_empty() {
                            out.push_str(&format!("\n{finally_code}"));
                        }
                        out.push('\n');
                        out
                    }
                    Language::Rust | Language::Mould => {
                        // Rust nie ma wyjątków: handler przez catch_unwind tylko
                        // gdy handler pusty/finally; inaczej uczciwy błąd.
                        if !handler.is_empty() {
                            return Err(Error::msg("unsupported for Rust: try/except handler (no exceptions; use Result)"));
                        }
                        let mut out = format!("{pad}{{\n{body_code}{pad}}}\n");
                        if !finally.is_empty() {
                            out.push_str(&finally_code);
                        }
                        out
                    }
                    Language::C => return Err(Error::msg("unsupported for C: try/except")),
                }
            }
        })
    }

    /// Typy parametrów funkcji/metody/domknięcia z rejestru
    /// (adnotacja > miejsca wywołań > i64).
    fn param_types(&self, f: &Function) -> Vec<Type> {
        if let Some(tys) = self.func_params.get(&f.name) {
            if tys.len() == f.params.len() {
                return tys.clone();
            }
        }
        f.params
            .iter()
            .map(|(_, t)| t.clone().unwrap_or(Type::Int))
            .collect()
    }

    /// Parametr C/C++: typ nazwa, wskaźnik na funkcję osobno.
    fn c_param(&self, name: &str, ty: &Type) -> String {
        if let Type::Func(ptys, ret) = ty {
            if self.lang == Language::C {
                let param_tys: Vec<String> =
                    ptys.iter().map(|t| self.type_name_owned(t, true)).collect();
                return format!(
                    "{} (*{})({})",
                    self.type_name_owned(ret, true),
                    self.ident(name),
                    if param_tys.is_empty() {
                        "void".into()
                    } else {
                        param_tys.join(", ")
                    }
                );
            }
        }
        format!("{} {}", self.type_name_owned(ty, true), self.ident(name))
    }

    /// Deklaracje global/nonlocal dla ciała w Pythonie: przypisania
    /// do zmiennych spoza parametrów i deklaracji lokalnych.
    fn python_scope_decl(
        &self,
        params: &[(String, Option<Type>)],
        body: &[Stmt],
        indent: usize,
    ) -> String {
        if self.lang != Language::Python {
            return String::new();
        }
        let (_, assigned) = free_vars(body, params);
        let pad = "    ".repeat(indent);
        let mut globals: Vec<String> = Vec::new();
        let mut nonlocals: Vec<String> = Vec::new();
        for name in assigned {
            if self.global_vars.contains(&name) {
                globals.push(self.ident(&name));
            } else {
                nonlocals.push(self.ident(&name));
            }
        }
        globals.sort();
        nonlocals.sort();
        let mut out = String::new();
        if !globals.is_empty() {
            out.push_str(&format!("{pad}global {}\n", globals.join(", ")));
        }
        if !nonlocals.is_empty() {
            out.push_str(&format!("{pad}nonlocal {}\n", nonlocals.join(", ")));
        }
        out
    }

    fn function(&mut self, f: &Function) -> Result<String, Error> {
        let saved_vars = self.vars.clone();
        self.vars.clear();
        let param_tys = self.param_types(f);
        for ((name, _), ty) in f.params.iter().zip(&param_tys) {
            self.vars.insert(name.clone(), ty.clone());
        }
        let mut reassigned = HashSet::new();
        Self::collect_reassigned(&f.body, &mut reassigned);
        let saved_reassigned = std::mem::replace(&mut self.reassigned, reassigned);
        let ret = f
            .ret
            .clone()
            .or_else(|| self.func_ret.get(&f.name).cloned())
            .unwrap_or_else(|| infer_ret(f));
        // Domknięcie zwracane z funkcji: C++ capture przez kopię,
        // Rust move. Dotyczy tylko zwracanych nazw / lambda w return.
        let saved_escape = std::mem::replace(&mut self.escape_vars, {
            let mut set = HashSet::new();
            fn scan(stmts: &[Stmt], set: &mut HashSet<String>) {
                for stmt in stmts {
                    match stmt {
                        Stmt::Return(Some(Expr::Var(name))) => {
                            set.insert(name.clone());
                        }
                        Stmt::If { then, els, .. } => {
                            scan(then, set);
                            scan(els, set);
                        }
                        Stmt::While { body, .. }
                        | Stmt::ForRange { body, .. }
                        | Stmt::ForEach { body, .. } => scan(body, set),
                        Stmt::Try {
                            body,
                            handler,
                            finally,
                            ..
                        } => {
                            scan(body, set);
                            scan(handler, set);
                            scan(finally, set);
                        }
                        _ => {}
                    }
                }
            }
            scan(&f.body, &mut set);
            set
        });
        let body = self.block(&f.body, 1);
        self.escape_vars = saved_escape;
        let body = body?;
        self.vars = saved_vars;
        self.reassigned = saved_reassigned;
        let lang = self.lang;
        Ok(match lang {
            Language::Python => {
                let params: Vec<String> = f.params.iter().map(|(n, _)| self.ident(n)).collect();
                let decl = self.python_scope_decl(&f.params, &f.body, 1);
                format!(
                    "def {}({}):\n{decl}{body}",
                    self.ident(&f.name),
                    params.join(", ")
                )
            }
            Language::Ruby => {
                let params: Vec<String> = f.params.iter().map(|(n, _)| self.ident(n)).collect();
                if params.is_empty() {
                    format!("def {}\n{}end\n", self.ident(&f.name), body)
                } else {
                    format!(
                        "def {}({})\n{}end\n",
                        self.ident(&f.name),
                        params.join(", "),
                        body
                    )
                }
            }
            Language::JavaScript => {
                let params: Vec<String> = f.params.iter().map(|(n, _)| self.ident(n)).collect();
                format!(
                    "function {}({}) {{\n{}}}\n",
                    self.ident(&f.name),
                    params.join(", "),
                    body
                )
            }
            Language::Rust | Language::Mould => {
                let params: Vec<String> = f
                    .params
                    .iter()
                    .zip(&param_tys)
                    .map(|((n, _), t)| {
                        format!("{}: {}", self.ident(n), self.type_name_owned(t, false))
                    })
                    .collect();
                let ret_part = if ret == Type::Void {
                    String::new()
                } else {
                    format!(" -> {}", self.type_name_owned(&ret, true))
                };
                format!(
                    "fn {}({}){ret_part} {{\n{}}}\n",
                    self.ident(&f.name),
                    params.join(", "),
                    body
                )
            }
            Language::Kotlin => {
                let params: Vec<String> = f
                    .params
                    .iter()
                    .zip(&param_tys)
                    .map(|((n, _), t)| {
                        format!("{}: {}", self.ident(n), self.type_name_owned(t, true))
                    })
                    .collect();
                let ret_part = if ret == Type::Void {
                    String::new()
                } else {
                    format!(": {}", self.type_name_owned(&ret, true))
                };
                format!(
                    "fun {}({}){ret_part} {{\n{}}}\n",
                    self.ident(&f.name),
                    params.join(", "),
                    body
                )
            }
            Language::C | Language::Cpp => {
                let params: Vec<String> = if f.params.is_empty() {
                    vec!["void".into()]
                } else {
                    f.params
                        .iter()
                        .zip(&param_tys)
                        .map(|((n, _), t)| self.c_param(n, t))
                        .collect()
                };
                format!(
                    "{} {}({}) {{\n{}}}\n",
                    self.type_name_owned(&ret, true),
                    self.ident(&f.name),
                    params.join(", "),
                    body
                )
            }
        })
    }

    /// Wartość zerowa typu dla inicjalizacji pól.
    fn zero_value(&mut self, ty: &Type) -> Result<String, Error> {
        Ok(match ty {
            Type::Int | Type::Unknown => match self.lang {
                Language::C | Language::Cpp => "0LL".into(),
                _ => "0".into(),
            },
            Type::Float => "0.0".into(),
            Type::Bool => match self.lang {
                Language::Python => "False".into(),
                _ => "false".into(),
            },
            Type::Str => match self.lang {
                Language::Rust | Language::Mould => "String::new()".into(),
                Language::Cpp => "std::string()".into(),
                _ => "\"\"".into(),
            },
            Type::List(e) => match self.lang {
                Language::Rust | Language::Mould => "Vec::new()".into(),
                Language::Kotlin => "mutableListOf()".into(),
                Language::Cpp => {
                    format!("std::vector<{}>()", self.type_name_owned(e, true))
                }
                Language::C => return Err(Error::msg("unsupported for C: list field")),
                _ => "[]".into(),
            },
            Type::Dict(k, v) => match self.lang {
                Language::Rust | Language::Mould => "std::collections::HashMap::new()".into(),
                Language::Kotlin => "mutableMapOf()".into(),
                Language::Cpp => format!(
                    "std::map<{}, {}>()",
                    self.type_name_owned(k, true),
                    self.type_name_owned(v, true)
                ),
                Language::C => return Err(Error::msg("unsupported for C: dict field")),
                _ => "{}".into(),
            },
            Type::Named(class) => {
                let empty_ctor = self
                    .classes
                    .get(class)
                    .is_some_and(|info| info.ctor_params.is_empty());
                if empty_ctor || !self.classes.contains_key(class) {
                    self.expr(&Expr::New(class.clone(), Vec::new()))?
                } else {
                    return Err(Error::msg(&format!(
                        "unsupported for {}: field of class '{class}' without a default (its constructor needs arguments)",
                        self.lang.name()
                    )));
                }
            }
            Type::Func(_, _) => match self.lang {
                Language::Cpp => format!("{}()", self.type_name_owned(ty, true)),
                Language::C => "NULL".into(),
                _ => {
                    return Err(Error::msg(&format!(
                        "unsupported for {}: closure field without a default",
                        self.lang.name()
                    )))
                }
            },
            Type::Void => "0".into(),
        })
    }

    /// Ciało konstruktora po normalizacji: return New(...) na
    /// przypisania pól, błąd przy zwracaniu innej wartości.
    fn ctor_stmts(&self, class: &Class) -> Result<Vec<Stmt>, Error> {
        let mut out = Vec::new();
        if let Some(ctor) = &class.ctor {
            for stmt in &ctor.body {
                match stmt {
                    Stmt::Return(Some(Expr::New(name, args)))
                    | Stmt::ExprStmt(Expr::New(name, args))
                        if name == &class.name =>
                    {
                        let fields = self
                            .classes
                            .get(&class.name)
                            .map(|info| {
                                info.fields
                                    .iter()
                                    .map(|(n, _, _)| n.clone())
                                    .collect::<Vec<_>>()
                            })
                            .unwrap_or_default();
                        for (field, value) in fields.into_iter().zip(args.iter()) {
                            out.push(Stmt::SetField {
                                target: Expr::Var("self".into()),
                                field,
                                op: None,
                                value: value.clone(),
                            });
                        }
                    }
                    Stmt::Return(Some(_)) => {
                        return Err(Error::msg("unsupported: constructor returning a value"))
                    }
                    other => out.push(other.clone()),
                }
            }
        }
        Ok(out)
    }

    /// Kod ciała metody/konstruktora z ustawionym kontekstem.
    fn method_body(
        &mut self,
        class: &Class,
        params: &[(String, Option<Type>)],
        param_tys: &[Type],
        body: &[Stmt],
        indent: usize,
        self_rename: Option<String>,
    ) -> Result<String, Error> {
        let saved_vars = self.vars.clone();
        let saved_class = self.current_class.clone();
        let saved_rename = self.self_rename.clone();
        self.vars.clear();
        self.vars
            .insert("self".into(), Type::Named(class.name.clone()));
        for ((name, _), ty) in params.iter().zip(param_tys) {
            self.vars.insert(name.clone(), ty.clone());
        }
        self.current_class = Some(class.name.clone());
        self.self_rename = self_rename;
        let saved_reassigned = std::mem::replace(&mut self.reassigned, {
            let mut set = HashSet::new();
            Self::collect_reassigned(body, &mut set);
            set
        });
        let decl = self.python_scope_decl(params, body, indent);
        let result = self.block(body, indent).map(|code| format!("{decl}{code}"));
        self.vars = saved_vars;
        self.current_class = saved_class;
        self.self_rename = saved_rename;
        self.reassigned = saved_reassigned;
        result
    }

    fn method_mutates_self(&self, body: &[Stmt]) -> bool {
        let mut found = false;
        fn scan(stmts: &[Stmt], found: &mut bool) {
            for stmt in stmts {
                match stmt {
                    Stmt::SetField {
                        target: Expr::Var(n),
                        ..
                    } if n == "self" => {
                        *found = true;
                    }
                    Stmt::SetIndex {
                        target: Expr::Field(obj, _),
                        ..
                    } if matches!(&**obj, Expr::Var(n) if n == "self") => {
                        *found = true;
                    }
                    Stmt::If { then, els, .. } => {
                        scan(then, found);
                        scan(els, found);
                    }
                    Stmt::While { body, .. }
                    | Stmt::ForRange { body, .. }
                    | Stmt::ForEach { body, .. } => scan(body, found),
                    Stmt::Try {
                        body,
                        handler,
                        finally,
                        ..
                    } => {
                        scan(body, found);
                        scan(handler, found);
                        scan(finally, found);
                    }
                    _ => {}
                }
            }
        }
        scan(body, &mut found);
        if found {
            return true;
        }
        walk_stmts(body, &mut |e| match e {
            Expr::Method(obj, m, _)
                if ["append", "pop", "insert", "remove_at"].contains(&m.as_str())
                    && matches!(&**obj, Expr::Field(inner, _) if matches!(&**inner, Expr::Var(n) if n == "self")) =>
            {
                found = true;
            }
            Expr::MethodCall(obj, _, _) if matches!(&**obj, Expr::Var(n) if n == "self") => {
                found = true;
            }
            _ => {}
        });
        found
    }

    /// Emisja klasy (poza C, które ma struct + funkcje).
    fn class(&mut self, class: &Class) -> Result<String, Error> {
        let info = self
            .classes
            .get(&class.name)
            .cloned()
            .ok_or_else(|| Error::msg(&format!("unknown class in IR: {}", class.name)))?;
        let name_out = self.ident(&class.name);
        let ctor_body = self.ctor_stmts(class)?;
        let ctor_params: Vec<(String, Option<Type>)> = class
            .ctor
            .as_ref()
            .map(|c| c.params.clone())
            .unwrap_or_default();
        let ctor_ptys: Vec<Type> = info.ctor_params.iter().map(|(_, t)| t.clone()).collect();
        Ok(match self.lang {
            Language::Python => {
                let mut out = format!("class {name_out}:\n");
                // __init__ z defaultami pól przed ciałem konstruktora
                let mut init_body: Vec<Stmt> = Vec::new();
                for (field, _, default) in &info.fields {
                    if let Some(default) = default {
                        init_body.push(Stmt::SetField {
                            target: Expr::Var("self".into()),
                            field: field.clone(),
                            op: None,
                            value: default.clone(),
                        });
                    }
                }
                init_body.extend(ctor_body.iter().cloned());
                if class.ctor.is_some() || !init_body.is_empty() {
                    let params: Vec<String> = std::iter::once("self".to_string())
                        .chain(ctor_params.iter().map(|(n, _)| self.ident(n)))
                        .collect();
                    out.push_str(&format!("    def __init__({}):\n", params.join(", ")));
                    out.push_str(&self.method_body(
                        class,
                        &ctor_params,
                        &ctor_ptys,
                        &init_body,
                        2,
                        None,
                    )?);
                }
                for m in &class.methods {
                    let (ptys, _, _) = info.methods.get(&m.name).cloned().unwrap_or_default();
                    if m.is_static {
                        out.push_str("    @staticmethod\n");
                        let params: Vec<String> =
                            m.params.iter().map(|(n, _)| self.ident(n)).collect();
                        out.push_str(&format!(
                            "    def {}({}):\n",
                            self.ident(&m.name),
                            params.join(", ")
                        ));
                    } else {
                        let params: Vec<String> = std::iter::once("self".to_string())
                            .chain(m.params.iter().map(|(n, _)| self.ident(n)))
                            .collect();
                        out.push_str(&format!(
                            "    def {}({}):\n",
                            self.ident(&m.name),
                            params.join(", ")
                        ));
                    }
                    out.push_str(&self.method_body(class, &m.params, &ptys, &m.body, 2, None)?);
                }
                if class.ctor.is_none() && init_body.is_empty() && class.methods.is_empty() {
                    out.push_str("    pass\n");
                }
                out
            }
            Language::Ruby => {
                let mut out = format!("class {name_out}\n");
                if !info.fields.is_empty() {
                    let attrs: Vec<String> = info
                        .fields
                        .iter()
                        .map(|(f, _, _)| format!(":{}", self.ident(f)))
                        .collect();
                    out.push_str(&format!("    attr_accessor {}\n", attrs.join(", ")));
                }
                let mut init_body: Vec<Stmt> = Vec::new();
                for (field, _, default) in &info.fields {
                    if let Some(default) = default {
                        init_body.push(Stmt::SetField {
                            target: Expr::Var("self".into()),
                            field: field.clone(),
                            op: None,
                            value: default.clone(),
                        });
                    }
                }
                init_body.extend(ctor_body.iter().cloned());
                if class.ctor.is_some() || !init_body.is_empty() {
                    let params: Vec<String> =
                        ctor_params.iter().map(|(n, _)| self.ident(n)).collect();
                    if params.is_empty() {
                        out.push_str("    def initialize\n");
                    } else {
                        out.push_str(&format!("    def initialize({})\n", params.join(", ")));
                    }
                    out.push_str(&self.method_body(
                        class,
                        &ctor_params,
                        &ctor_ptys,
                        &init_body,
                        2,
                        None,
                    )?);
                    out.push_str("    end\n");
                }
                for m in &class.methods {
                    let (ptys, _, _) = info.methods.get(&m.name).cloned().unwrap_or_default();
                    let params: Vec<String> = m.params.iter().map(|(n, _)| self.ident(n)).collect();
                    let prefix = if m.is_static { "self." } else { "" };
                    if params.is_empty() {
                        out.push_str(&format!("    def {prefix}{}\n", self.ident(&m.name)));
                    } else {
                        out.push_str(&format!(
                            "    def {prefix}{}({})\n",
                            self.ident(&m.name),
                            params.join(", ")
                        ));
                    }
                    out.push_str(&self.method_body(class, &m.params, &ptys, &m.body, 2, None)?);
                    out.push_str("    end\n");
                }
                out.push_str("end\n");
                out
            }
            Language::JavaScript => {
                let mut out = format!("class {name_out} {{\n");
                for (field, _, default) in &info.fields {
                    match default {
                        Some(default) => {
                            let code = self.expr(default)?;
                            out.push_str(&format!("    {} = {code};\n", self.ident(field)));
                        }
                        None => out.push_str(&format!("    {};\n", self.ident(field))),
                    }
                }
                if class.ctor.is_some() {
                    let params: Vec<String> =
                        ctor_params.iter().map(|(n, _)| self.ident(n)).collect();
                    out.push_str(&format!("    constructor({}) {{\n", params.join(", ")));
                    out.push_str(&self.method_body(
                        class,
                        &ctor_params,
                        &ctor_ptys,
                        &ctor_body,
                        2,
                        None,
                    )?);
                    out.push_str("    }\n");
                }
                for m in &class.methods {
                    let (ptys, _, _) = info.methods.get(&m.name).cloned().unwrap_or_default();
                    let params: Vec<String> = m.params.iter().map(|(n, _)| self.ident(n)).collect();
                    let prefix = if m.is_static { "static " } else { "" };
                    out.push_str(&format!(
                        "    {prefix}{}({}) {{\n",
                        self.ident(&m.name),
                        params.join(", ")
                    ));
                    out.push_str(&self.method_body(class, &m.params, &ptys, &m.body, 2, None)?);
                    out.push_str("    }\n");
                }
                out.push_str("}\n");
                out
            }
            Language::Kotlin => {
                let mut out = format!("class {name_out} {{\n");
                for (field, ty, default) in &info.fields {
                    let ty_name = self.type_name_owned(ty, true);
                    match default {
                        Some(default) => {
                            let code = self.expr(default)?;
                            out.push_str(&format!(
                                "    var {}: {ty_name} = {code}\n",
                                self.ident(field)
                            ));
                        }
                        None => match ty {
                            Type::Named(_) | Type::Func(_, _) => {
                                out.push_str(&format!(
                                    "    lateinit var {}: {ty_name}\n",
                                    self.ident(field)
                                ));
                            }
                            _ => {
                                let zero = self.zero_value(ty)?;
                                out.push_str(&format!(
                                    "    var {}: {ty_name} = {zero}\n",
                                    self.ident(field)
                                ));
                            }
                        },
                    }
                }
                if class.ctor.is_some() {
                    let params: Vec<String> = ctor_params
                        .iter()
                        .zip(&ctor_ptys)
                        .map(|((n, _), t)| {
                            format!("{}: {}", self.ident(n), self.type_name_owned(t, true))
                        })
                        .collect();
                    out.push_str(&format!("    constructor({}) {{\n", params.join(", ")));
                    out.push_str(&self.method_body(
                        class,
                        &ctor_params,
                        &ctor_ptys,
                        &ctor_body,
                        2,
                        None,
                    )?);
                    out.push_str("    }\n");
                }
                let mut statics = Vec::new();
                for m in &class.methods {
                    let (ptys, ret, _) = info.methods.get(&m.name).cloned().unwrap_or_default();
                    let params: Vec<String> = m
                        .params
                        .iter()
                        .zip(&ptys)
                        .map(|((n, _), t)| {
                            format!("{}: {}", self.ident(n), self.type_name_owned(t, true))
                        })
                        .collect();
                    let ret_part = if ret == Type::Void {
                        String::new()
                    } else {
                        format!(": {}", self.type_name_owned(&ret, true))
                    };
                    let body = self.method_body(class, &m.params, &ptys, &m.body, 2, None)?;
                    let code = format!(
                        "    fun {}({}){ret_part} {{\n{body}    }}\n",
                        self.ident(&m.name),
                        params.join(", ")
                    );
                    if m.is_static {
                        statics.push(code);
                    } else {
                        out.push_str(&code);
                    }
                }
                if !statics.is_empty() {
                    out.push_str("    companion object {\n");
                    for code in statics {
                        for line in code.lines() {
                            out.push_str(&format!("    {line}\n"));
                        }
                    }
                    out.push_str("    }\n");
                }
                out.push_str("}\n");
                out
            }
            Language::Rust | Language::Mould => {
                let has_func_field = info
                    .fields
                    .iter()
                    .any(|(_, t, _)| matches!(t, Type::Func(_, _)));
                let mut out = String::new();
                if !has_func_field {
                    out.push_str("#[derive(Debug, Clone)]\n");
                }
                out.push_str(&format!("struct {name_out} {{\n"));
                for (field, ty, _) in &info.fields {
                    if matches!(ty, Type::Func(_, _)) {
                        return Err(Error::msg(
                            "unsupported for Rust: closure field (impl Fn in a struct)",
                        ));
                    }
                    out.push_str(&format!(
                        "    {}: {},\n",
                        self.ident(field),
                        self.type_name_owned(ty, true)
                    ));
                }
                out.push_str("}\n");
                out.push_str(&format!("impl {name_out} {{\n"));
                // konstruktor new(...)
                let params: Vec<String> = ctor_params
                    .iter()
                    .zip(&ctor_ptys)
                    .map(|((n, _), t)| {
                        format!("{}: {}", self.ident(n), self.type_name_owned(t, false))
                    })
                    .collect();
                out.push_str(&format!("    fn new({}) -> Self {{\n", params.join(", ")));
                let mut inits = Vec::new();
                for (field, ty, default) in &info.fields {
                    let value = match default {
                        Some(default) => self.expr(default)?,
                        None => self.zero_value(ty)?,
                    };
                    inits.push(format!("{}: {value}", self.ident(field)));
                }
                let kw = if ctor_body.is_empty() {
                    "let"
                } else {
                    "let mut"
                };
                out.push_str(&format!(
                    "        {kw} this_ = Self {{ {} }};\n",
                    inits.join(", ")
                ));
                // return; w konstruktorze na końcu odrzucamy
                let mut body_stmts = ctor_body.clone();
                if matches!(body_stmts.last(), Some(Stmt::Return(None))) {
                    body_stmts.pop();
                }
                if !body_stmts.is_empty() {
                    out.push_str(&self.method_body(
                        class,
                        &ctor_params,
                        &ctor_ptys,
                        &body_stmts,
                        2,
                        Some("this_".into()),
                    )?);
                }
                out.push_str("        this_\n    }\n");
                for m in &class.methods {
                    let (ptys, ret, _) = info.methods.get(&m.name).cloned().unwrap_or_default();
                    let mut params: Vec<String> = Vec::new();
                    if !m.is_static {
                        params.push(if self.method_mutates_self(&m.body) {
                            "&mut self".into()
                        } else {
                            "&self".into()
                        });
                    }
                    for ((n, _), t) in m.params.iter().zip(&ptys) {
                        params.push(format!(
                            "{}: {}",
                            self.ident(n),
                            self.type_name_owned(t, false)
                        ));
                    }
                    let ret_part = if ret == Type::Void {
                        String::new()
                    } else {
                        format!(" -> {}", self.type_name_owned(&ret, true))
                    };
                    out.push_str(&format!(
                        "    fn {}({}){ret_part} {{\n",
                        self.ident(&m.name),
                        params.join(", ")
                    ));
                    out.push_str(&self.method_body(class, &m.params, &ptys, &m.body, 2, None)?);
                    out.push_str("    }\n");
                }
                out.push_str("}\n");
                out
            }
            Language::Cpp => {
                let mut out = format!("class {name_out} {{\npublic:\n");
                for (field, ty, default) in &info.fields {
                    let ty_name = self.type_name_owned(ty, true);
                    match default {
                        Some(default) => {
                            let code = self.expr(default)?;
                            out.push_str(&format!(
                                "    {ty_name} {} = {code};\n",
                                self.ident(field)
                            ));
                        }
                        None => {
                            out.push_str(&format!("    {ty_name} {};\n", self.ident(field)));
                        }
                    }
                }
                if class.ctor.is_some() {
                    let params: Vec<String> = ctor_params
                        .iter()
                        .zip(&ctor_ptys)
                        .map(|((n, _), t)| self.c_param(n, t))
                        .collect();
                    out.push_str(&format!("    {name_out}({}) {{\n", params.join(", ")));
                    out.push_str(&self.method_body(
                        class,
                        &ctor_params,
                        &ctor_ptys,
                        &ctor_body,
                        2,
                        None,
                    )?);
                    out.push_str("    }\n");
                }
                for m in &class.methods {
                    let (ptys, ret, _) = info.methods.get(&m.name).cloned().unwrap_or_default();
                    let params: Vec<String> = m
                        .params
                        .iter()
                        .zip(&ptys)
                        .map(|((n, _), t)| self.c_param(n, t))
                        .collect();
                    let prefix = if m.is_static { "static " } else { "" };
                    out.push_str(&format!(
                        "    {prefix}{} {}({}) {{\n",
                        self.type_name_owned(&ret, true),
                        self.ident(&m.name),
                        params.join(", ")
                    ));
                    out.push_str(&self.method_body(class, &m.params, &ptys, &m.body, 2, None)?);
                    out.push_str("    }\n");
                }
                out.push_str("};\n");
                out
            }
            Language::C => {
                let mut out = self.class_struct_c(class)?;
                out.push_str(&self.class_functions_c(class)?);
                out
            }
        })
    }

    fn class_struct_c(&mut self, class: &Class) -> Result<String, Error> {
        let info = self
            .classes
            .get(&class.name)
            .cloned()
            .ok_or_else(|| Error::msg(&format!("unknown class in IR: {}", class.name)))?;
        let mut out = format!("struct {} {{\n", self.ident(&class.name));
        for (field, ty, _) in &info.fields {
            match ty {
                Type::List(_) => {
                    return Err(Error::msg(&format!(
                        "unsupported for C: list field '{field}'"
                    )))
                }
                Type::Dict(_, _) => {
                    return Err(Error::msg(&format!(
                        "unsupported for C: dict field '{field}'"
                    )))
                }
                Type::Func(ptys, ret) => {
                    let param_tys: Vec<String> =
                        ptys.iter().map(|t| self.type_name_owned(t, true)).collect();
                    out.push_str(&format!(
                        "    {} (*{})({});\n",
                        self.type_name_owned(ret, true),
                        self.ident(field),
                        if param_tys.is_empty() {
                            "void".into()
                        } else {
                            param_tys.join(", ")
                        }
                    ));
                }
                _ => {
                    out.push_str(&format!(
                        "    {} {};\n",
                        self.type_name_owned(ty, true),
                        self.ident(field)
                    ));
                }
            }
        }
        out.push_str("};\n\n");
        Ok(out)
    }

    fn class_functions_c(&mut self, class: &Class) -> Result<String, Error> {
        let info = self
            .classes
            .get(&class.name)
            .cloned()
            .ok_or_else(|| Error::msg(&format!("unknown class in IR: {}", class.name)))?;
        let name_out = self.ident(&class.name);
        let ctor_params: Vec<(String, Option<Type>)> = class
            .ctor
            .as_ref()
            .map(|c| c.params.clone())
            .unwrap_or_default();
        let ctor_ptys: Vec<Type> = info.ctor_params.iter().map(|(_, t)| t.clone()).collect();
        let mut out = String::new();
        // konstruktor: struct Name Name_new(params)
        let params: Vec<String> = if ctor_params.is_empty() {
            vec!["void".into()]
        } else {
            ctor_params
                .iter()
                .zip(&ctor_ptys)
                .map(|((n, _), t)| self.c_param(n, t))
                .collect()
        };
        out.push_str(&format!(
            "struct {name_out} {name_out}_new({}) {{\n",
            params.join(", ")
        ));
        out.push_str(&format!("    struct {name_out} this_;\n"));
        for (field, ty, default) in &info.fields {
            let value = match default {
                Some(default) => self.expr(default)?,
                None => self.zero_value(ty)?,
            };
            out.push_str(&format!("    this_.{} = {value};\n", self.ident(field)));
        }
        let mut body_stmts = self.ctor_stmts(class)?;
        if matches!(body_stmts.last(), Some(Stmt::Return(None))) {
            body_stmts.pop();
        }
        if !body_stmts.is_empty() {
            out.push_str(&self.method_body(
                class,
                &ctor_params,
                &ctor_ptys,
                &body_stmts,
                1,
                Some("this_".into()),
            )?);
        }
        out.push_str("    return this_;\n}\n\n");
        for m in &class.methods {
            let (ptys, ret, _) = info.methods.get(&m.name).cloned().unwrap_or_default();
            let mut params: Vec<String> = Vec::new();
            if !m.is_static {
                params.push(format!("struct {name_out}* self"));
            }
            for ((n, _), t) in m.params.iter().zip(&ptys) {
                params.push(self.c_param(n, t));
            }
            if params.is_empty() {
                params.push("void".into());
            }
            out.push_str(&format!(
                "{} {name_out}_{}({}) {{\n",
                self.type_name_owned(&ret, true),
                self.ident(&m.name),
                params.join(", ")
            ));
            out.push_str(&self.method_body(class, &m.params, &ptys, &m.body, 1, None)?);
            out.push_str("}\n\n");
        }
        Ok(out)
    }

    /// Domknięcia przypisane do nazw w programie (do hoistowania w C).
    #[allow(clippy::type_complexity)]
    fn assigned_lambdas(
        &self,
        program: &Program,
    ) -> Vec<(String, Vec<(String, Option<Type>)>, Vec<Stmt>)> {
        #[allow(clippy::type_complexity)]
        fn scan(stmts: &[Stmt], out: &mut Vec<(String, Vec<(String, Option<Type>)>, Vec<Stmt>)>) {
            for stmt in stmts {
                match stmt {
                    Stmt::Let {
                        name,
                        value: Expr::Lambda { params, body },
                        ..
                    }
                    | Stmt::Assign {
                        name,
                        value: Expr::Lambda { params, body },
                        ..
                    } => {
                        if !out.iter().any(|(n, _, _)| n == name) {
                            out.push((name.clone(), params.clone(), body.clone()));
                        }
                        scan(body, out);
                    }
                    Stmt::If { then, els, .. } => {
                        scan(then, out);
                        scan(els, out);
                    }
                    Stmt::While { body, .. }
                    | Stmt::ForRange { body, .. }
                    | Stmt::ForEach { body, .. } => scan(body, out),
                    Stmt::Try {
                        body,
                        handler,
                        finally,
                        ..
                    } => {
                        scan(body, out);
                        scan(handler, out);
                        scan(finally, out);
                    }
                    _ => {}
                }
            }
        }
        let mut out = Vec::new();
        for item in &program.items {
            match item {
                Item::Function(f) => scan(&f.body, &mut out),
                Item::Class(c) => {
                    if let Some(ctor) = &c.ctor {
                        scan(&ctor.body, &mut out);
                    }
                    for m in &c.methods {
                        scan(&m.body, &mut out);
                    }
                }
                Item::Stmt(stmt) => scan(std::slice::from_ref(stmt), &mut out),
            }
        }
        out
    }

    fn c_lambda_signature(
        &self,
        name: &str,
        params: &[(String, Option<Type>)],
        body: &[Stmt],
    ) -> (String, Vec<Type>, Type) {
        let ptys: Vec<Type> = self
            .func_params
            .get(name)
            .cloned()
            .filter(|tys| tys.len() == params.len())
            .unwrap_or_else(|| {
                params
                    .iter()
                    .map(|(_, t)| t.clone().unwrap_or(Type::Int))
                    .collect()
            });
        let ret = self.infer_body_ret(body).unwrap_or(Type::Void);
        (format!("__lambda_{}", self.ident(name)), ptys, ret)
    }

    fn c_prototypes(&mut self, program: &Program) -> Result<String, Error> {
        let mut out = String::new();
        for item in &program.items {
            if let Item::Class(c) = item {
                let info = self.classes.get(&c.name).cloned().unwrap_or(ClassInfo {
                    fields: Vec::new(),
                    ctor_params: Vec::new(),
                    methods: HashMap::new(),
                });
                let name_out = self.ident(&c.name);
                let ctor_params: Vec<String> = if info.ctor_params.is_empty() {
                    vec!["void".into()]
                } else {
                    info.ctor_params
                        .iter()
                        .map(|(n, t)| self.c_param(n, t))
                        .collect()
                };
                out.push_str(&format!(
                    "struct {name_out} {name_out}_new({});\n",
                    ctor_params.join(", ")
                ));
                for m in &c.methods {
                    let (ptys, ret, _) = info.methods.get(&m.name).cloned().unwrap_or_default();
                    let mut params: Vec<String> = Vec::new();
                    if !m.is_static {
                        params.push(format!("struct {name_out}* self"));
                    }
                    for ((n, _), t) in m.params.iter().zip(&ptys) {
                        params.push(self.c_param(n, t));
                    }
                    if params.is_empty() {
                        params.push("void".into());
                    }
                    out.push_str(&format!(
                        "{} {name_out}_{}({});\n",
                        self.type_name_owned(&ret, true),
                        self.ident(&m.name),
                        params.join(", ")
                    ));
                }
            }
        }
        for (name, params, body) in self.assigned_lambdas(program) {
            let (fname, ptys, ret) = self.c_lambda_signature(&name, &params, &body);
            let param_strs: Vec<String> = if params.is_empty() {
                vec!["void".into()]
            } else {
                params
                    .iter()
                    .zip(&ptys)
                    .map(|((n, _), t)| self.c_param(n, t))
                    .collect()
            };
            out.push_str(&format!(
                "static {} {fname}({});\n",
                self.type_name_owned(&ret, true),
                param_strs.join(", ")
            ));
        }
        for item in &program.items {
            if let Item::Function(f) = item {
                let ptys = self.param_types(f);
                let ret = f.ret.clone().unwrap_or_else(|| infer_ret(f));
                let params: Vec<String> = if f.params.is_empty() {
                    vec!["void".into()]
                } else {
                    f.params
                        .iter()
                        .zip(&ptys)
                        .map(|((n, _), t)| self.c_param(n, t))
                        .collect()
                };
                out.push_str(&format!(
                    "{} {}({});\n",
                    self.type_name_owned(&ret, true),
                    self.ident(&f.name),
                    params.join(", ")
                ));
            }
        }
        if !out.is_empty() {
            out.push('\n');
        }
        Ok(out)
    }

    fn c_hoisted_lambdas(&mut self, program: &Program) -> Result<String, Error> {
        let mut out = String::new();
        for (name, params, body) in self.assigned_lambdas(program) {
            let (read, assigned) = free_vars(&body, &params);
            let captures: Vec<&String> = read
                .iter()
                .filter(|n| !self.func_ret.contains_key(*n) && !self.classes.contains_key(*n))
                .collect();
            if !captures.is_empty() || !assigned.is_empty() {
                return Err(Error::msg(&format!(
                    "unsupported for C: capturing closure '{name}' (C has no closures)"
                )));
            }
            let (fname, ptys, ret) = self.c_lambda_signature(&name, &params, &body);
            let param_strs: Vec<String> = if params.is_empty() {
                vec!["void".into()]
            } else {
                params
                    .iter()
                    .zip(&ptys)
                    .map(|((n, _), t)| self.c_param(n, t))
                    .collect()
            };
            let saved_vars = self.vars.clone();
            self.vars.clear();
            for ((n, _), t) in params.iter().zip(&ptys) {
                self.vars.insert(n.clone(), t.clone());
            }
            let saved_reassigned = std::mem::replace(&mut self.reassigned, {
                let mut set = HashSet::new();
                Self::collect_reassigned(&body, &mut set);
                set
            });
            let body_code = self.block(&body, 1);
            self.vars = saved_vars;
            self.reassigned = saved_reassigned;
            out.push_str(&format!(
                "static {} {fname}({}) {{\n{}}}\n\n",
                self.type_name_owned(&ret, true),
                param_strs.join(", "),
                body_code?
            ));
        }
        Ok(out)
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
                        Expr::List(items) => {
                            Type::list_of(items.first().map(|_| Type::Int).unwrap_or(Type::Int))
                        }
                        Expr::Dict(_) => Type::Dict(Box::new(Type::Str), Box::new(Type::Int)),
                        Expr::Method(_, m, _)
                            if ["len", "index_of", "count_of"].contains(&m.as_str()) =>
                        {
                            Type::Int
                        }
                        Expr::Method(_, m, _)
                            if [
                                "upper",
                                "lower",
                                "trim",
                                "replace",
                                "join",
                                "capitalize",
                                "title",
                            ]
                            .contains(&m.as_str()) =>
                        {
                            Type::Str
                        }
                        Expr::Method(_, m, _)
                            if [
                                "contains",
                                "starts_with",
                                "ends_with",
                                "is_empty",
                                "has_key",
                                "any",
                                "all",
                            ]
                            .contains(&m.as_str()) =>
                        {
                            Type::Bool
                        }
                        Expr::Method(_, m, _) if m == "split" => Type::list_of(Type::Str),
                        Expr::Call(n, _)
                            if ["sqrt", "floor", "ceil", "round", "pow"].contains(&n.as_str()) =>
                        {
                            Type::Float
                        }
                        Expr::Call(n, _) if n == "str" => Type::Str,
                        Expr::Call(n, _) if n == "bool" => Type::Bool,
                        Expr::New(class, _) => Type::Named(class.clone()),
                        Expr::Range { .. } => Type::list_of(Type::Int),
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
                Stmt::While { body, .. }
                | Stmt::ForRange { body, .. }
                | Stmt::ForEach { body, .. } => {
                    if let Some(t) = find(body) {
                        return Some(t);
                    }
                }
                Stmt::Try {
                    body,
                    handler,
                    finally,
                    ..
                } => {
                    if let Some(t) = find(body)
                        .or_else(|| find(handler))
                        .or_else(|| find(finally))
                    {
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

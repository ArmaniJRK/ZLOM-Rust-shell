//! Backendy: IR -> kod źródłowy każdego języka docelowego.

use crate::ir::{Expr, Function, Item, Part, Program, Stmt, Type};
use crate::{Error, Language};
use std::collections::{HashMap, HashSet};

pub fn emit(program: &Program, lang: Language) -> Result<String, Error> {
    let mut ctx = Ctx::new(program, lang);
    let mut out = String::new();
    match lang {
        Language::C => {
            out.push_str("#include <stdio.h>\n#include <stdbool.h>\n#include <math.h>\n\n");
        }
        Language::Cpp => {
            out.push_str("#include <iostream>\n#include <string>\n#include <cmath>\n\n");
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
    Ok(out)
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
                let ty = f.ret.unwrap_or_else(|| infer_ret(f));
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
                Stmt::While { body, .. } | Stmt::ForRange { body, .. } => {
                    Self::collect_reassigned(body, set);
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
            Expr::Var(name) => self.vars.get(name).copied(),
            Expr::Unary(op, inner) => {
                if op == "!" {
                    Some(Type::Bool)
                } else {
                    self.expr_type(inner)
                }
            }
            Expr::Bin(l, op, r) => match op.as_str() {
                "==" | "!=" | "<" | ">" | "<=" | ">=" | "&&" | "||" => Some(Type::Bool),
                "+" if self.expr_type(l) == Some(Type::Str)
                    || self.expr_type(r) == Some(Type::Str) =>
                {
                    Some(Type::Str)
                }
                _ => {
                    if self.expr_type(l) == Some(Type::Float)
                        || self.expr_type(r) == Some(Type::Float)
                    {
                        Some(Type::Float)
                    } else {
                        Some(Type::Int)
                    }
                }
            },
            Expr::Call(name, _) => self.func_ret.get(name).copied(),
        }
    }

    fn type_name(&self, ty: Type) -> &'static str {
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
    }

    fn escape(&self, s: &str) -> String {
        let mut out = String::new();
        for c in s.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\t' => out.push_str("\\t"),
                '\r' => out.push_str("\\r"),
                '\0' => out.push_str("\\0"),
                '{' if self.lang == Language::Rust => out.push_str("{{"),
                '}' if self.lang == Language::Rust => out.push_str("}}"),
                '$' if self.lang == Language::Kotlin => out.push_str("\\$"),
                '#' if self.lang == Language::Ruby => out.push_str("\\#"),
                _ => out.push(c),
            }
        }
        out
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
            Expr::Var(name) => name.clone(),
            Expr::Interp(parts) => self.interp(parts)?,
            Expr::Unary(op, inner) => {
                let inner = self.expr(inner)?;
                match (self.lang, op.as_str()) {
                    (Language::Python, "!") => format!("(not {inner})"),
                    _ => format!("({op}{inner})"),
                }
            }
            Expr::Call(name, args) => {
                let mut parts = Vec::new();
                for a in args {
                    parts.push(self.expr(a)?);
                }
                format!("{name}({})", parts.join(", "))
            }
            Expr::Bin(l, op, r) => {
                let lt = self.expr_type(l);
                let rt = self.expr_type(r);
                let ls = self.expr(l)?;
                let rs = self.expr(r)?;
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

    fn interp(&mut self, parts: &[Part]) -> Result<String, Error> {
        match self.lang {
            Language::Python => {
                let mut s = String::from("f\"");
                for part in parts {
                    match part {
                        Part::Text(t) => s.push_str(&self.escape(t)),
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
                        Part::Text(t) => s.push_str(&t.replace('\\', "\\\\").replace('`', "\\`")),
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
                Part::Text(t) => fmt.push_str(&self.escape(t)),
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
                        Expr::Str(t) => fmt.push_str(&self.escape(t)),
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
                if text.is_empty() {
                    format!("{pad}{prefix}\n")
                } else {
                    format!("{pad}{prefix} {text}\n")
                }
            }
            Stmt::Let { name, ty, value } => {
                let inferred = ty.or_else(|| self.expr_type(value));
                if let Some(t) = inferred {
                    self.vars.insert(name.clone(), t);
                }
                let code = self.expr(value)?;
                match lang {
                    Language::Python | Language::Ruby => format!("{pad}{name} = {code}\n"),
                    Language::JavaScript => format!("{pad}let {name} = {code};\n"),
                    Language::Kotlin => {
                        let kw = if self.reassigned.contains(name) { "var" } else { "val" };
                        match inferred {
                            Some(t) => format!("{pad}{kw} {name}: {} = {code}\n", self.type_name(t)),
                            None => format!("{pad}{kw} {name} = {code}\n"),
                        }
                    }
                    Language::Rust => {
                        let kw = if self.reassigned.contains(name) { "let mut" } else { "let" };
                        match inferred {
                            Some(t) if !matches!(value, Expr::Int(_) | Expr::Float(_) | Expr::Bool(_)) => {
                                format!("{pad}{kw} {name}: {} = {code};\n", self.type_name(t))
                            }
                            _ => format!("{pad}{kw} {name} = {code};\n"),
                        }
                    }
                    Language::C | Language::Cpp => {
                        let t = inferred.unwrap_or(Type::Int);
                        format!("{pad}{} {name} = {code};\n", self.type_name(t))
                    }
                }
            }
            Stmt::Assign { name, op, value } => {
                let code = self.expr(value)?;
                match op {
                    None => match lang {
                        Language::Python | Language::Ruby | Language::Kotlin => {
                            format!("{pad}{name} = {code}\n")
                        }
                        _ => format!("{pad}{name} = {code};\n"),
                    },
                    Some(op) => {
                        if op == "+"
                            && self.vars.get(name) == Some(&Type::Str)
                            && lang == Language::Rust
                        {
                            format!("{pad}{name} = format!(\"{{}}{{}}\", {name}, {code});\n")
                        } else {
                            match lang {
                                Language::Python | Language::Ruby | Language::Kotlin => {
                                    format!("{pad}{name} {op}= {code}\n")
                                }
                                _ => format!("{pad}{name} {op}= {code};\n"),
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
                        format!("{pad}for {var} in {range}:\n{body_code}")
                    }
                    Language::Ruby => match &step_code {
                        None => format!(
                            "{pad}({start_code}...{end_code}).each do |{var}|\n{body_code}{pad}end\n"
                        ),
                        Some(s) => format!(
                            "{pad}{var} = {start_code}\n{pad}while {var} < {end_code}\n{body_code}{pad}    {var} += {s}\n{pad}end\n"
                        ),
                    },
                    Language::Rust => match &step_code {
                        None => format!(
                            "{pad}for {var} in {start_code}..{end_code} {{\n{body_code}{pad}}}\n"
                        ),
                        Some(s) => format!(
                            "{pad}for {var} in ({start_code}..{end_code}).step_by({s} as usize) {{\n{body_code}{pad}}}\n"
                        ),
                    },
                    Language::Kotlin => {
                        let step_part = match &step_code {
                            Some(s) => format!(" step {s}"),
                            None => String::new(),
                        };
                        format!(
                            "{pad}for ({var} in {start_code} until {end_code}{step_part}) {{\n{body_code}{pad}}}\n"
                        )
                    }
                    Language::JavaScript => {
                        let inc = match &step_code {
                            Some(s) => format!("{var} += {s}"),
                            None => format!("{var}++"),
                        };
                        format!(
                            "{pad}for (let {var} = {start_code}; {var} < {end_code}; {inc}) {{\n{body_code}{pad}}}\n"
                        )
                    }
                    Language::C | Language::Cpp => {
                        let inc = match &step_code {
                            Some(s) => format!("{var} += {s}"),
                            None => format!("{var}++"),
                        };
                        format!(
                            "{pad}for (long long {var} = {start_code}; {var} < {end_code}; {inc}) {{\n{body_code}{pad}}}\n"
                        )
                    }
                }
            }
        })
    }

    fn function(&mut self, f: &Function) -> Result<String, Error> {
        let saved_vars = self.vars.clone();
        self.vars.clear();
        for (name, ty) in &f.params {
            self.vars.insert(name.clone(), ty.unwrap_or(Type::Int));
        }
        let mut reassigned = HashSet::new();
        Self::collect_reassigned(&f.body, &mut reassigned);
        let saved_reassigned = std::mem::replace(&mut self.reassigned, reassigned);
        let ret = f.ret.unwrap_or_else(|| infer_ret(f));
        let body = self.block(&f.body, 1)?;
        self.vars = saved_vars;
        self.reassigned = saved_reassigned;
        let lang = self.lang;
        Ok(match lang {
            Language::Python => {
                let params: Vec<&str> = f.params.iter().map(|(n, _)| n.as_str()).collect();
                format!("def {}({}):\n{}", f.name, params.join(", "), body)
            }
            Language::Ruby => {
                let params: Vec<&str> = f.params.iter().map(|(n, _)| n.as_str()).collect();
                if params.is_empty() {
                    format!("def {}\n{}end\n", f.name, body)
                } else {
                    format!("def {}({})\n{}end\n", f.name, params.join(", "), body)
                }
            }
            Language::JavaScript => {
                let params: Vec<&str> = f.params.iter().map(|(n, _)| n.as_str()).collect();
                format!("function {}({}) {{\n{}}}\n", f.name, params.join(", "), body)
            }
            Language::Rust => {
                let params: Vec<String> = f
                    .params
                    .iter()
                    .map(|(n, t)| format!("{n}: {}", self.type_name(t.unwrap_or(Type::Int))))
                    .collect();
                let ret_part = if ret == Type::Void {
                    String::new()
                } else {
                    format!(" -> {}", self.type_name(ret))
                };
                format!("fn {}({}){ret_part} {{\n{}}}\n", f.name, params.join(", "), body)
            }
            Language::Kotlin => {
                let params: Vec<String> = f
                    .params
                    .iter()
                    .map(|(n, t)| format!("{n}: {}", self.type_name(t.unwrap_or(Type::Int))))
                    .collect();
                let ret_part = if ret == Type::Void {
                    String::new()
                } else {
                    format!(": {}", self.type_name(ret))
                };
                format!("fun {}({}){ret_part} {{\n{}}}\n", f.name, params.join(", "), body)
            }
            Language::C | Language::Cpp => {
                let params: Vec<String> = if f.params.is_empty() {
                    vec!["void".into()]
                } else {
                    f.params
                        .iter()
                        .map(|(n, t)| {
                            format!("{} {n}", self.type_name(t.unwrap_or(Type::Int)))
                        })
                        .collect()
                };
                format!(
                    "{} {}({}) {{\n{}}}\n",
                    self.type_name(ret),
                    f.name,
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
                Stmt::While { body, .. } | Stmt::ForRange { body, .. } => {
                    if let Some(t) = find(body) {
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

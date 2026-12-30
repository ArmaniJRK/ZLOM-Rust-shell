//! Frontend języków klamrowych: Rust, Kotlin, JavaScript, C, C++.

use crate::ir::{Expr, Function, Item, Program, Stmt, Type};
use crate::lexer::Tok;
use crate::parser::{check_unsupported, interp_from_printf, parse_format_call, type_from_name, Parser};
use crate::{Error, Language};
use std::collections::HashSet;

pub fn parse(source: &str, lang: Language) -> Result<Program, Error> {
    // Linie preprocesora C/C++ i atrybuty Rusta nie należą do podzbioru.
    let cleaned: String = source
        .lines()
        .map(|line| {
            let t = line.trim_start();
            if t.starts_with('#') || t.starts_with("using namespace") {
                ""
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut p = Parser::new(&cleaned, lang)?;
    let mut program = Program::default();
    let mut declared: HashSet<String> = HashSet::new();
    p.skip_seps();
    while !p.at_eof() {
        if let Some(func) = try_function(&mut p)? {
            if func.name == "main" && func.params.is_empty() {
                // main normalizujemy do instrukcji najwyższego poziomu;
                // backendy klamrowe owiną je z powrotem w main.
                for stmt in func.body {
                    program.items.push(Item::Stmt(stmt));
                }
            } else {
                program.items.push(Item::Function(func));
            }
        } else {
            let (stmt, _) = parse_stmt(&mut p, &mut declared)?;
            program.items.push(Item::Stmt(stmt));
        }
        p.skip_seps();
    }
    Ok(program)
}

fn is_type_word(s: &str) -> bool {
    type_from_name(s).is_some()
        || ["unsigned", "signed", "const", "auto", "size_t", "int64_t", "uint64_t"].contains(&s)
}

/// Próbuje sparsować definicję funkcji; None = to nie funkcja (pozycja cofnięta).
fn try_function(p: &mut Parser) -> Result<Option<Function>, Error> {
    let save = p.pos;
    let lang = p.lang;
    let mut ret: Option<Type> = None;
    let name: String;
    match lang {
        Language::Rust => {
            p.eat_ident("pub");
            if !p.eat_ident("fn") {
                p.pos = save;
                return Ok(None);
            }
            name = p.ident()?;
        }
        Language::Kotlin => {
            if !p.eat_ident("fun") {
                p.pos = save;
                return Ok(None);
            }
            name = p.ident()?;
        }
        Language::JavaScript => {
            if p.eat_ident("function") {
                name = p.ident()?;
            } else if (p.is_ident("const") || p.is_ident("let") || p.is_ident("var"))
                && matches!(p.peek(1).tok, Tok::Ident(_))
                && p.peek_is_sym(2, "=")
                && p.peek_is_sym(3, "(")
            {
                // const nazwa = (a, b) => { ... } / => wyrażenie
                p.bump();
                name = p.ident()?;
                p.expect_sym("=")?;
                let params = parse_params(p)?;
                if !p.eat_sym("=>") {
                    p.pos = save;
                    return Ok(None);
                }
                let mut declared: HashSet<String> =
                    params.iter().map(|(n, _)| n.clone()).collect();
                let body = if p.is_sym("{") {
                    parse_block(p, &mut declared, true)?
                } else {
                    vec![Stmt::Return(Some(p.expr()?))]
                };
                p.eat_sym(";");
                return Ok(Some(Function { name, params, ret: None, body }));
            } else {
                p.pos = save;
                return Ok(None);
            }
        }
        Language::C | Language::Cpp => {
            // typ nazwa ( ... ) { ... }
            let mut words = Vec::new();
            while let Tok::Ident(w) = &p.cur().tok {
                if is_type_word(w) {
                    words.push(w.clone());
                    p.bump();
                    p.eat_sym("*");
                } else {
                    break;
                }
            }
            if words.is_empty() || !matches!(p.cur().tok, Tok::Ident(_)) || !p.peek_is_sym(1, "(") {
                p.pos = save;
                return Ok(None);
            }
            ret = words.iter().find_map(|w| type_from_name(w));
            name = p.ident()?;
        }
        _ => unreachable!(),
    }
    let params = parse_params(p)?;
    // typ zwracany
    match lang {
        Language::Rust => {
            if p.eat_sym("->") {
                if p.eat_sym("(") {
                    p.expect_sym(")")?;
                    ret = Some(Type::Void);
                } else {
                    let t = p.ident()?;
                    ret = type_from_name(&t);
                }
            }
        }
        Language::Kotlin => {
            if p.eat_sym(":") {
                let t = p.ident()?;
                ret = type_from_name(&t);
            }
            if p.eat_sym("=") {
                // fun nazwa(a: Int) = wyrażenie
                let body = vec![Stmt::Return(Some(p.expr()?))];
                return Ok(Some(Function { name, params, ret, body }));
            }
        }
        _ => {}
    }
    if !p.is_sym("{") {
        // deklaracja/prototyp bez ciała — pomijamy do średnika
        if p.eat_sym(";") {
            return Ok(Some(Function { name, params, ret, body: Vec::new() }));
        }
        p.pos = save;
        return Ok(None);
    }
    let mut declared: HashSet<String> = params.iter().map(|(n, _)| n.clone()).collect();
    let in_fn = name != "main";
    let body = parse_block(p, &mut declared, in_fn)?;
    Ok(Some(Function { name, params, ret, body }))
}

fn parse_params(p: &mut Parser) -> Result<Vec<(String, Option<Type>)>, Error> {
    p.expect_sym("(")?;
    let mut params = Vec::new();
    if p.eat_sym(")") {
        return Ok(params);
    }
    // C: (void)
    if p.is_ident("void") && p.peek_is_sym(1, ")") {
        p.bump();
        p.bump();
        return Ok(params);
    }
    loop {
        let param = match p.lang {
            Language::Rust | Language::Kotlin => {
                p.eat_ident("mut");
                let name = p.ident()?;
                let mut ty = None;
                if p.eat_sym(":") {
                    p.eat_sym("&");
                    let t = p.ident()?;
                    ty = type_from_name(&t);
                    if p.eat_sym("<") {
                        return Err(p.err("unsupported: generic parameter type"));
                    }
                }
                (name, ty)
            }
            Language::JavaScript => (p.ident()?, None),
            Language::C | Language::Cpp => {
                let mut ty = None;
                while let Tok::Ident(w) = &p.cur().tok {
                    if is_type_word(w) {
                        if ty.is_none() {
                            ty = type_from_name(w);
                        }
                        p.bump();
                        if p.eat_sym("*") && ty == Some(Type::Str) {
                            // char* — string
                        }
                    } else {
                        break;
                    }
                }
                p.eat_sym("*");
                p.eat_sym("&");
                (p.ident()?, ty)
            }
            _ => unreachable!(),
        };
        params.push(param);
        if !p.eat_sym(",") {
            break;
        }
    }
    p.expect_sym(")")?;
    Ok(params)
}

/// Blok { ... }. Ostatnie wyrażenie bez średnika w funkcji = return (Rust).
fn parse_block(
    p: &mut Parser,
    declared: &mut HashSet<String>,
    in_fn: bool,
) -> Result<Vec<Stmt>, Error> {
    p.expect_sym("{")?;
    let mut stmts = Vec::new();
    let mut last_had_semi = true;
    loop {
        p.skip_seps();
        if p.eat_sym("}") {
            break;
        }
        if p.at_eof() {
            return Err(p.err("expected '}'"));
        }
        let (stmt, semi) = parse_stmt(p, declared)?;
        last_had_semi = semi;
        stmts.push(stmt);
    }
    if in_fn && !last_had_semi {
        if let Some(Stmt::ExprStmt(e)) = stmts.last().cloned() {
            let n = stmts.len();
            stmts[n - 1] = Stmt::Return(Some(e));
        }
    }
    Ok(stmts)
}

/// Instrukcja pojedyncza albo blok — dla if/while/for bez klamer.
fn parse_body(p: &mut Parser, declared: &mut HashSet<String>) -> Result<Vec<Stmt>, Error> {
    p.skip_newlines();
    if p.is_sym("{") {
        parse_block(p, declared, false)
    } else {
        let (stmt, _) = parse_stmt(p, declared)?;
        Ok(vec![stmt])
    }
}

/// Instrukcja z limitem głębokości zagnieżdżenia (MAX_DEPTH) —
/// głęboko zagnieżdżone if/while/for/try nie przepełnią stosu.
fn parse_stmt(p: &mut Parser, declared: &mut HashSet<String>) -> Result<(Stmt, bool), Error> {
    p.enter()?;
    let result = parse_stmt_inner(p, declared);
    p.leave();
    result
}

fn parse_stmt_inner(p: &mut Parser, declared: &mut HashSet<String>) -> Result<(Stmt, bool), Error> {
    if let Tok::Comment(text) = &p.cur().tok {
        let text = text.clone();
        p.bump();
        return Ok((Stmt::Comment(text), true));
    }
    check_unsupported(p)?;
    let lang = p.lang;

    if p.eat_ident("if") {
        let cond = if lang == Language::Rust {
            p.expr()?
        } else {
            p.expect_sym("(")?;
            let c = p.expr()?;
            p.expect_sym(")")?;
            c
        };
        let then = parse_body(p, declared)?;
        p.skip_newlines();
        let els = if p.eat_ident("else") {
            if p.is_ident("if") {
                vec![parse_stmt(p, declared)?.0]
            } else {
                parse_body(p, declared)?
            }
        } else {
            Vec::new()
        };
        return Ok((Stmt::If { cond, then, els }, true));
    }
    if p.eat_ident("while") {
        let cond = if lang == Language::Rust {
            p.expr()?
        } else {
            p.expect_sym("(")?;
            let c = p.expr()?;
            p.expect_sym(")")?;
            c
        };
        let body = parse_body(p, declared)?;
        return Ok((Stmt::While { cond, body }, true));
    }
    if p.is_ident("for") {
        return Ok((parse_for(p, declared)?, true));
    }
    if p.eat_ident("try") {
        let body = parse_body(p, declared)?;
        p.skip_newlines();
        let mut err_var = None;
        let mut handler = Vec::new();
        let mut finally = Vec::new();
        if p.eat_ident("catch") {
            if p.eat_sym("(") {
                // catch (e) / catch (Exception e) / catch (e: Exception)
                let first = p.ident()?;
                if p.is_ident("e") || matches!(p.cur().tok, Tok::Ident(_)) && !p.is_sym(")") && !p.is_sym(":") {
                    err_var = Some(p.ident()?);
                } else {
                    err_var = Some(first);
                }
                if p.eat_sym(":") { let _ = p.ident()?; }
                p.expect_sym(")")?;
            }
            handler = parse_body(p, declared)?;
            p.skip_newlines();
        }
        if p.eat_ident("finally") {
            finally = parse_body(p, declared)?;
        }
        return Ok((Stmt::Try { body, err_var, handler, finally }, true));
    }
    if p.eat_ident("throw") {
        let e = p.expr()?;
        let msg = match e { Expr::Call(_, mut a) if a.len() == 1 => a.remove(0), other => other };
        let semi = p.eat_sym(";");
        return Ok((Stmt::Throw(msg), semi));
    }
    if p.eat_ident("return") {
        if p.is_sym(";") || p.is_sym("}") || matches!(p.cur().tok, Tok::Newline) {
            let semi = p.eat_sym(";");
            return Ok((Stmt::Return(None), semi));
        }
        let e = p.expr()?;
        let semi = p.eat_sym(";");
        return Ok((Stmt::Return(Some(e)), semi));
    }
    if p.eat_ident("break") {
        let semi = p.eat_sym(";");
        return Ok((Stmt::Break, semi));
    }
    if p.eat_ident("continue") {
        let semi = p.eat_sym(";");
        return Ok((Stmt::Continue, semi));
    }

    // --- printy ---
    if lang == Language::Rust
        && (p.is_ident("println") || p.is_ident("print"))
        && p.peek_is_sym(1, "!")
    {
        let newline = p.is_ident("println");
        p.bump();
        p.bump();
        let args = p.arg_list()?;
        let semi = p.eat_sym(";");
        let expr = if args.is_empty() {
            Expr::Str(String::new())
        } else if args.len() == 1 {
            args.into_iter().next().unwrap()
        } else {
            parse_format_call(args, p.cur().line)?
        };
        return Ok((Stmt::Print { args: vec![expr], newline }, semi));
    }
    if lang == Language::JavaScript
        && p.is_ident("console")
        && p.peek_is_sym(1, ".")
        && p.peek_is_ident(2, "log")
    {
        p.bump();
        p.bump();
        p.bump();
        let args = p.arg_list()?;
        let semi = p.eat_sym(";");
        return Ok((Stmt::Print { args, newline: true }, semi));
    }
    if lang == Language::Kotlin && (p.is_ident("println") || p.is_ident("print")) && p.peek_is_sym(1, "(") {
        let newline = p.is_ident("println");
        p.bump();
        let args = p.arg_list()?;
        let semi = p.eat_sym(";");
        return Ok((Stmt::Print { args, newline }, semi));
    }
    if (lang == Language::C || lang == Language::Cpp) && p.is_ident("printf") && p.peek_is_sym(1, "(") {
        let line = p.cur().line;
        p.bump();
        let args = p.arg_list()?;
        let semi = p.eat_sym(";");
        let mut iter = args.into_iter();
        let fmt = match iter.next() {
            Some(Expr::Str(s)) => s,
            _ => return Err(Error::at(line, "unsupported: printf without format literal")),
        };
        let (expr, newline) = interp_from_printf(&fmt, iter.collect(), line)?;
        return Ok((Stmt::Print { args: vec![expr], newline }, semi));
    }
    if (lang == Language::C || lang == Language::Cpp) && p.is_ident("puts") && p.peek_is_sym(1, "(") {
        p.bump();
        let args = p.arg_list()?;
        let semi = p.eat_sym(";");
        return Ok((Stmt::Print { args, newline: true }, semi));
    }
    if lang == Language::Cpp
        && ((p.is_ident("std") && p.peek_is_sym(1, "::") && p.peek_is_ident(2, "cout"))
            || p.is_ident("cout"))
    {
        // std::cout << a << " " << b << std::endl;
        while !p.is_sym("<<") {
            p.bump();
        }
        let mut args = Vec::new();
        let mut newline = false;
        while p.eat_sym("<<") {
            if p.is_ident("std") || p.is_ident("endl") {
                while !p.is_sym("<<") && !p.is_sym(";") && !p.at_eof() {
                    if p.is_ident("endl") {
                        newline = true;
                    }
                    p.bump();
                }
            } else {
                args.push(p.expr()?);
            }
        }
        let semi = p.eat_sym(";");
        return Ok((Stmt::Print { args, newline }, semi));
    }

    // --- deklaracje ---
    let decl_kw = match lang {
        Language::Rust => p.is_ident("let"),
        Language::Kotlin => p.is_ident("val") || p.is_ident("var"),
        Language::JavaScript => p.is_ident("let") || p.is_ident("const") || p.is_ident("var"),
        _ => false,
    };
    if decl_kw {
        p.bump();
        p.eat_ident("mut");
        let name = p.ident()?;
        let mut ty = None;
        if p.eat_sym(":") {
            p.eat_sym("&");
            let t = p.ident()?;
            ty = type_from_name(&t);
        }
        p.expect_sym("=")?;
        let value = p.expr()?;
        let semi = p.eat_sym(";");
        declared.insert(name.clone());
        return Ok((Stmt::Let { name, ty, value }, semi));
    }
    if (lang == Language::C || lang == Language::Cpp)
        && matches!(&p.cur().tok, Tok::Ident(w) if is_type_word(w))
        && matches!(p.peek(1).tok, Tok::Ident(_))
        && !p.peek_is_sym(2, "(")
    {
        let mut ty = None;
        while let Tok::Ident(w) = &p.cur().tok {
            if is_type_word(w) {
                if ty.is_none() {
                    ty = type_from_name(w);
                }
                p.bump();
                p.eat_sym("*");
            } else {
                break;
            }
        }
        p.eat_sym("*");
        let name = p.ident()?;
        let value = if p.eat_sym("=") {
            p.expr()?
        } else {
            match ty {
                Some(Type::Float) => Expr::Float("0.0".into()),
                Some(Type::Bool) => Expr::Bool(false),
                Some(Type::Str) => Expr::Str(String::new()),
                _ => Expr::Int("0".into()),
            }
        };
        if p.is_sym(",") {
            return Err(p.err("unsupported: multiple declarations in one statement"));
        }
        let semi = p.eat_sym(";");
        declared.insert(name.clone());
        return Ok((Stmt::Let { name, ty, value }, semi));
    }

    // ++x / --x
    if p.is_sym("++") || p.is_sym("--") {
        let op = if p.is_sym("++") { "+" } else { "-" }.to_string();
        p.bump();
        let name = p.ident()?;
        let semi = p.eat_sym(";");
        return Ok((
            Stmt::Assign { name, op: Some(op), value: Expr::Int("1".into()) },
            semi,
        ));
    }

    if let Tok::Ident(name) = &p.cur().tok {
        if p.peek_is_sym(1, "[") {
            let save = p.pos;
            let name = name.clone();
            p.bump(); p.bump();
            if let Ok(index) = p.expr() {
                if p.eat_sym("]") && (p.is_sym("=") || matches!(&p.cur().tok, Tok::Sym(x) if x.len()==2 && x.ends_with('='))) {
                    let aug = match &p.cur().tok { Tok::Sym(x) if x.len()==2 => Some(x.trim_end_matches('=').to_string()), _ => None };
                    p.bump();
                    let value = p.expr()?;
                    let semi = p.eat_sym(";");
                    return Ok((Stmt::SetIndex { target: Expr::Var(name), index, op: aug, value }, semi));
                }
            }
            p.pos = save;
        }
    }
    // przypisanie / x++ / wywołanie / wyrażenie
    if let Tok::Ident(name) = &p.cur().tok {
        let name = name.clone();
        if p.peek_is_sym(1, "++") || p.peek_is_sym(1, "--") {
            let op = if p.peek_is_sym(1, "++") { "+" } else { "-" }.to_string();
            p.bump();
            p.bump();
            let semi = p.eat_sym(";");
            return Ok((
                Stmt::Assign { name, op: Some(op), value: Expr::Int("1".into()) },
                semi,
            ));
        }
        let aug = match &p.peek(1).tok {
            Tok::Sym(s) if ["+=", "-=", "*=", "/=", "%="].contains(&s.as_str()) => {
                Some(s.trim_end_matches('=').to_string())
            }
            _ => None,
        };
        if p.peek_is_sym(1, "=") || aug.is_some() {
            p.bump();
            p.bump();
            let value = p.expr()?;
            let semi = p.eat_sym(";");
            if aug.is_none() && !declared.contains(&name)
                && matches!(lang, Language::JavaScript | Language::Kotlin)
            {
                declared.insert(name.clone());
                return Ok((Stmt::Let { name, ty: None, value }, semi));
            }
            return Ok((Stmt::Assign { name, op: aug, value }, semi));
        }
    }
    let e = p.expr()?;
    let semi = p.eat_sym(";");
    Ok((Stmt::ExprStmt(e), semi))
}

fn parse_for(p: &mut Parser, declared: &mut HashSet<String>) -> Result<Stmt, Error> {
    let lang = p.lang;
    p.bump(); // for
    match lang {
        Language::Rust => {
            let var = p.ident()?;
            if !p.eat_ident("in") {
                return Err(p.err("expected 'in' in for loop"));
            }
            let start = p.expr()?;
            let (end, inclusive) = if p.eat_sym("..=") {
                (p.expr()?, true)
            } else if p.eat_sym("..") {
                (p.expr()?, false)
            } else {
                let mut inner = declared.clone();
                inner.insert(var.clone());
                let body = parse_body(p, &mut inner)?;
                return Ok(Stmt::ForEach { var, iter: start, body });
            };
            let end = if inclusive {
                Expr::Bin(Box::new(end), "+".into(), Box::new(Expr::Int("1".into())))
            } else {
                end
            };
            let mut inner = declared.clone();
            inner.insert(var.clone());
            let body = parse_body(p, &mut inner)?;
            Ok(Stmt::ForRange { var, start, end, step: None, body })
        }
        Language::Kotlin => {
            p.expect_sym("(")?;
            let var = p.ident()?;
            if !p.eat_ident("in") {
                return Err(p.err("expected 'in' in for loop"));
            }
            let start = p.expr()?;
            let end = if p.eat_ident("until") {
                p.expr()?
            } else if p.eat_sym("..") {
                let e = p.expr()?;
                Expr::Bin(Box::new(e), "+".into(), Box::new(Expr::Int("1".into())))
            } else {
                p.expect_sym(")")?;
                let mut inner = declared.clone();
                inner.insert(var.clone());
                let body = parse_body(p, &mut inner)?;
                return Ok(Stmt::ForEach { var, iter: start, body });
            };
            let step = if p.eat_ident("step") {
                Some(p.expr()?)
            } else {
                None
            };
            p.expect_sym(")")?;
            let mut inner = declared.clone();
            inner.insert(var.clone());
            let body = parse_body(p, &mut inner)?;
            Ok(Stmt::ForRange { var, start, end, step, body })
        }
        _ => {
            // JS/C/C++: for (let i = a; i < b; i++)
            p.expect_sym("(")?;
            // init
            if p.is_ident("let") || p.is_ident("var") || p.is_ident("const") {
                p.bump();
            }
            if matches!(&p.cur().tok, Tok::Ident(w) if is_type_word(w))
                && matches!(p.peek(1).tok, Tok::Ident(_))
            {
                while matches!(&p.cur().tok, Tok::Ident(w) if is_type_word(w)) {
                    p.bump();
                    p.eat_sym("*");
                }
            }
            let var = p.ident()?;
            if p.eat_ident("of") || p.eat_ident("in") {
                let iter = p.expr()?;
                p.expect_sym(")")?;
                let mut inner = declared.clone();
                inner.insert(var.clone());
                let body = parse_body(p, &mut inner)?;
                return Ok(Stmt::ForEach { var, iter, body });
            }
            p.expect_sym("=")?;
            let start = p.expr()?;
            p.expect_sym(";")?;
            // warunek: var < end | var <= end
            let cond_var = p.ident()?;
            if cond_var != var {
                return Err(p.err("unsupported: for loop condition on another variable"));
            }
            let inclusive = if p.eat_sym("<=") {
                true
            } else if p.eat_sym("<") {
                false
            } else {
                return Err(p.err("unsupported: for loop condition (only < and <=)"));
            };
            let end0 = p.expr()?;
            let end = if inclusive {
                Expr::Bin(Box::new(end0), "+".into(), Box::new(Expr::Int("1".into())))
            } else {
                end0
            };
            p.expect_sym(";")?;
            // krok: i++ | ++i | i += n | i = i + n
            let step = parse_for_step(p, &var)?;
            p.expect_sym(")")?;
            let mut inner = declared.clone();
            inner.insert(var.clone());
            let body = parse_body(p, &mut inner)?;
            Ok(Stmt::ForRange { var, start, end, step, body })
        }
    }
}

fn parse_for_step(p: &mut Parser, var: &str) -> Result<Option<Expr>, Error> {
    if p.eat_sym("++") {
        let _ = p.ident()?;
        return Ok(None);
    }
    let name = p.ident()?;
    if name != var {
        return Err(p.err("unsupported: for loop step on another variable"));
    }
    if p.eat_sym("++") {
        return Ok(None);
    }
    if p.eat_sym("+=") {
        return Ok(Some(p.expr()?));
    }
    if p.eat_sym("=") {
        let e = p.expr()?;
        // i = i + n
        if let Expr::Bin(lhs, op, rhs) = &e {
            if op == "+" && matches!(&**lhs, Expr::Var(v) if v == var) {
                return Ok(Some((**rhs).clone()));
            }
        }
        return Err(p.err("unsupported: for loop step form"));
    }
    Err(p.err("unsupported: for loop step"))
}

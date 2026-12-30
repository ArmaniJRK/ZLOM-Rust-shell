//! Frontend Pythona: wcięcia wyznaczają bloki.

use crate::ir::{Expr, Function, Item, Program, Stmt};
use crate::lexer::Tok;
use crate::parser::{check_unsupported, type_from_name, Parser};
use crate::{Error, Language};
use std::collections::HashSet;

pub fn parse(source: &str) -> Result<Program, Error> {
    let mut p = Parser::new(source, Language::Python)?;
    let mut program = Program::default();
    let mut declared: HashSet<String> = HashSet::new();
    p.skip_seps();
    while !p.at_eof() {
        if p.is_ident("def") {
            program.items.push(Item::Function(parse_function(&mut p)?));
        } else if is_main_guard(&p) {
            // if __name__ == "__main__": — ciało wchodzi na poziom główny
            while !p.is_sym(":") && !p.at_eof() {
                p.bump();
            }
            p.expect_sym(":")?;
            let body = parse_block(&mut p, &mut declared)?;
            for stmt in body {
                program.items.push(Item::Stmt(stmt));
            }
        } else {
            let stmt = parse_stmt(&mut p, &mut declared)?;
            program.items.push(Item::Stmt(stmt));
        }
        p.skip_seps();
    }
    Ok(program)
}

fn is_main_guard(p: &Parser) -> bool {
    p.is_ident("if") && p.peek_is_ident(1, "__name__")
}

/// Blok po ':' — albo instrukcje w tej samej linii, albo wcięty blok.
fn parse_block(p: &mut Parser, declared: &mut HashSet<String>) -> Result<Vec<Stmt>, Error> {
    if !matches!(p.cur().tok, Tok::Newline) {
        // jednolinijkowy blok: if x: print(x)
        let stmt = parse_stmt(p, declared)?;
        return Ok(vec![stmt]);
    }
    p.skip_seps();
    if p.at_eof() {
        return Ok(Vec::new());
    }
    let indent = p.cur().col;
    if indent == 0 {
        return Err(p.err("expected an indented block"));
    }
    let mut stmts = Vec::new();
    loop {
        p.skip_seps();
        if p.at_eof() || p.cur().col < indent {
            break;
        }
        if p.is_ident("elif") || p.is_ident("else") || p.is_ident("except") || p.is_ident("finally") {
            break;
        }
        stmts.push(parse_stmt(p, declared)?);
    }
    Ok(stmts)
}

fn parse_function(p: &mut Parser) -> Result<Function, Error> {
    p.bump(); // def
    let name = p.ident()?;
    p.expect_sym("(")?;
    let mut params = Vec::new();
    let mut declared: HashSet<String> = HashSet::new();
    if !p.is_sym(")") {
        loop {
            let param = p.ident()?;
            let mut ty = None;
            if p.eat_sym(":") {
                let tname = p.ident()?;
                ty = type_from_name(&tname);
            }
            if p.eat_sym("=") {
                return Err(p.err("unsupported: default parameter value"));
            }
            declared.insert(param.clone());
            params.push((param, ty));
            if !p.eat_sym(",") {
                break;
            }
        }
    }
    p.expect_sym(")")?;
    let mut ret = None;
    if p.eat_sym("->") {
        let tname = p.ident()?;
        ret = type_from_name(&tname);
    }
    p.expect_sym(":")?;
    let body = parse_block(p, &mut declared)?;
    Ok(Function { name, params, ret, body })
}

/// Instrukcja z limitem głębokości zagnieżdżenia (MAX_DEPTH) —
/// głęboko zagnieżdżone if/while/for/try nie przepełnią stosu.
fn parse_stmt(p: &mut Parser, declared: &mut HashSet<String>) -> Result<Stmt, Error> {
    p.enter()?;
    let result = parse_stmt_inner(p, declared);
    p.leave();
    result
}

fn parse_stmt_inner(p: &mut Parser, declared: &mut HashSet<String>) -> Result<Stmt, Error> {
    if let Tok::Comment(text) = &p.cur().tok {
        let text = text.clone();
        p.bump();
        return Ok(Stmt::Comment(text));
    }
    check_unsupported(p)?;
    if p.eat_ident("if") {
        return parse_if(p, declared);
    }
    if p.eat_ident("while") {
        let cond = p.expr()?;
        p.expect_sym(":")?;
        let body = parse_block(p, declared)?;
        return Ok(Stmt::While { cond, body });
    }
    if p.eat_ident("for") {
        let var = p.ident()?;
        if !p.eat_ident("in") {
            return Err(p.err("expected 'in' in for loop"));
        }
        if !p.is_ident("range") {
            let iter = p.expr()?;
            p.expect_sym(":")?;
            let mut inner = declared.clone();
            inner.insert(var.clone());
            let body = parse_block(p, &mut inner)?;
            return Ok(Stmt::ForEach { var, iter, body });
        }
        p.bump(); // range
        let args = p.arg_list()?;
        let (start, end, step) = match args.len() {
            1 => (Expr::Int("0".into()), args.into_iter().next().unwrap(), None),
            2 => {
                let mut it = args.into_iter();
                (it.next().unwrap(), it.next().unwrap(), None)
            }
            3 => {
                let mut it = args.into_iter();
                (it.next().unwrap(), it.next().unwrap(), Some(it.next().unwrap()))
            }
            _ => return Err(p.err("range() takes 1-3 arguments")),
        };
        p.expect_sym(":")?;
        let mut inner = declared.clone();
        inner.insert(var.clone());
        let body = parse_block(p, &mut inner)?;
        return Ok(Stmt::ForRange { var, start, end, step, body });
    }
    if p.eat_ident("try") {
        p.expect_sym(":")?;
        let body = parse_block(p, declared)?;
        p.skip_seps();
        let mut err_var = None;
        let mut handler = Vec::new();
        let mut finally = Vec::new();
        if p.eat_ident("except") {
            // except [Typ] [as nazwa]:
            if matches!(p.cur().tok, Tok::Ident(_)) && !p.is_sym(":") {
                let _ty = p.ident()?;
                if p.eat_ident("as") { err_var = Some(p.ident()?); }
            }
            p.expect_sym(":")?;
            handler = parse_block(p, declared)?;
            p.skip_seps();
        }
        if p.eat_ident("finally") {
            p.expect_sym(":")?;
            finally = parse_block(p, declared)?;
        }
        return Ok(Stmt::Try { body, err_var, handler, finally });
    }
    if p.eat_ident("raise") {
        // raise Exception("msg") / raise "msg"
        let e = p.expr()?;
        let msg = match e { Expr::Call(_, mut a) if a.len() == 1 => a.remove(0), other => other };
        return Ok(Stmt::Throw(msg));
    }
    if p.eat_ident("return") {
        if matches!(p.cur().tok, Tok::Newline | Tok::Eof) || p.is_sym(";") {
            return Ok(Stmt::Return(None));
        }
        return Ok(Stmt::Return(Some(p.expr()?)));
    }
    if p.eat_ident("break") {
        return Ok(Stmt::Break);
    }
    if p.eat_ident("continue") {
        return Ok(Stmt::Continue);
    }
    if p.eat_ident("pass") {
        return Ok(Stmt::Comment("pass".into()));
    }
    if p.is_ident("def") {
        return Err(p.err("unsupported: nested function definition"));
    }
    if p.is_ident("print") && p.peek_is_sym(1, "(") {
        p.bump();
        let args = p.arg_list()?;
        return Ok(Stmt::Print { args, newline: true });
    }
    if let Tok::Ident(name) = &p.cur().tok {
        if p.peek_is_sym(1, "[") {
            let name = name.clone();
            p.bump(); p.bump();
            let index = p.expr()?;
            p.expect_sym("]")?;
            let aug = match &p.cur().tok {
                Tok::Sym(x) if ["+=", "-=", "*=", "/=", "%="].contains(&x.as_str()) => Some(x.trim_end_matches('=').to_string()),
                _ => None,
            };
            if aug.is_some() { p.bump(); } else { p.expect_sym("=")?; }
            let value = p.expr()?;
            return Ok(Stmt::SetIndex { target: Expr::Var(name), index, op: aug, value });
        }
    }
    // przypisanie / deklaracja: nazwa (=|+=|...) wyrażenie, ew. adnotacja typu
    if let Tok::Ident(name) = &p.cur().tok {
        let name = name.clone();
        let mut ty = None;
        let mut lookahead = 1;
        if p.peek_is_sym(1, ":") && matches!(p.peek(2).tok, Tok::Ident(_)) {
            if let Tok::Ident(t) = &p.peek(2).tok {
                ty = type_from_name(t);
            }
            lookahead = 3;
        }
        let aug = match &p.peek(lookahead).tok {
            Tok::Sym(s) if ["+=", "-=", "*=", "/=", "%="].contains(&s.as_str()) => {
                Some(s.trim_end_matches('=').to_string())
            }
            _ => None,
        };
        if p.peek_is_sym(lookahead, "=") || aug.is_some() {
            for _ in 0..=lookahead {
                p.bump();
            }
            let value = p.expr()?;
            if aug.is_some() || declared.contains(&name) {
                return Ok(Stmt::Assign { name, op: aug, value });
            }
            declared.insert(name.clone());
            return Ok(Stmt::Let { name, ty, value });
        }
    }
    Ok(Stmt::ExprStmt(p.expr()?))
}

/// parse_if woła sam siebie dla elif/elsif — osobny guard głębokości,
/// inaczej długi łańcuch elif przepełniał stos mimo guarda parse_stmt.
fn parse_if(p: &mut Parser, declared: &mut HashSet<String>) -> Result<Stmt, Error> {
    p.enter()?;
    let result = parse_if_inner(p, declared);
    p.leave();
    result
}

fn parse_if_inner(p: &mut Parser, declared: &mut HashSet<String>) -> Result<Stmt, Error> {
    let cond = p.expr()?;
    p.expect_sym(":")?;
    let then = parse_block(p, declared)?;
    p.skip_seps();
    let els = if p.eat_ident("elif") {
        vec![parse_if(p, declared)?]
    } else if p.eat_ident("else") {
        p.expect_sym(":")?;
        parse_block(p, declared)?
    } else {
        Vec::new()
    };
    Ok(Stmt::If { cond, then, els })
}

//! Frontend Ruby: bloki kończy `end`.

use crate::ir::{Expr, Function, Item, Program, Stmt};
use crate::lexer::Tok;
use crate::parser::{check_unsupported, Parser};
use crate::{Error, Language};
use std::collections::HashSet;

pub fn parse(source: &str) -> Result<Program, Error> {
    let mut p = Parser::new(source, Language::Ruby)?;
    let mut program = Program::default();
    let mut declared: HashSet<String> = HashSet::new();
    p.skip_seps();
    while !p.at_eof() {
        if p.is_ident("def") {
            program.items.push(Item::Function(parse_function(&mut p)?));
        } else {
            program.items.push(Item::Stmt(parse_stmt(&mut p, &mut declared)?));
        }
        p.skip_seps();
    }
    Ok(program)
}

/// Instrukcje do `end`/`else`/`elsif` (nie zjada terminatora).
fn parse_block(p: &mut Parser, declared: &mut HashSet<String>) -> Result<Vec<Stmt>, Error> {
    let mut stmts = Vec::new();
    loop {
        p.skip_seps();
        if p.at_eof() || p.is_ident("end") || p.is_ident("else") || p.is_ident("elsif") || p.is_ident("rescue") || p.is_ident("ensure") {
            break;
        }
        stmts.push(parse_stmt(p, declared)?);
    }
    Ok(stmts)
}

fn expect_end(p: &mut Parser) -> Result<(), Error> {
    p.skip_seps();
    if p.eat_ident("end") {
        Ok(())
    } else {
        Err(p.err("expected 'end'"))
    }
}

fn parse_function(p: &mut Parser) -> Result<Function, Error> {
    p.bump(); // def
    let name = p.ident()?;
    let mut params = Vec::new();
    let mut declared: HashSet<String> = HashSet::new();
    if p.eat_sym("(") {
        if !p.is_sym(")") {
            loop {
                let param = p.ident()?;
                declared.insert(param.clone());
                params.push((param, None));
                if !p.eat_sym(",") {
                    break;
                }
            }
        }
        p.expect_sym(")")?;
    } else if matches!(p.cur().tok, Tok::Ident(_)) && !matches!(p.cur().tok, Tok::Newline) {
        // def nazwa a, b
        loop {
            let param = p.ident()?;
            declared.insert(param.clone());
            params.push((param, None));
            if !p.eat_sym(",") {
                break;
            }
        }
    }
    let body = parse_block(p, &mut declared)?;
    expect_end(p)?;
    Ok(Function { name, params, ret: None, body })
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
        p.eat_ident("do");
        let body = parse_block(p, declared)?;
        expect_end(p)?;
        return Ok(Stmt::While { cond, body });
    }
    if p.eat_ident("for") {
        let var = p.ident()?;
        if !p.eat_ident("in") {
            return Err(p.err("expected 'in' in for loop"));
        }
        let (start, end) = parse_range(p)?;
        p.eat_ident("do");
        let mut inner = declared.clone();
        inner.insert(var.clone());
        let body = parse_block(p, &mut inner)?;
        expect_end(p)?;
        return Ok(Stmt::ForRange { var, start, end, step: None, body });
    }
    // (a..b).each do |i| ... end
    if p.is_sym("(") {
        let save = p.pos;
        p.bump();
        if let Ok((start, end)) = parse_range(p) {
            if p.eat_sym(")") && p.eat_sym(".") && p.eat_ident("each") && p.eat_ident("do") {
                p.expect_sym("|")?;
                let var = p.ident()?;
                p.expect_sym("|")?;
                let mut inner = declared.clone();
                inner.insert(var.clone());
                let body = parse_block(p, &mut inner)?;
                expect_end(p)?;
                return Ok(Stmt::ForRange { var, start, end, step: None, body });
            }
        }
        p.pos = save;
    }
    if p.eat_ident("begin") {
        let body = parse_block(p, declared)?;
        p.skip_seps();
        let mut err_var = None;
        let mut handler = Vec::new();
        let mut finally = Vec::new();
        if p.eat_ident("rescue") {
            if p.eat_sym("=>") { err_var = Some(p.ident()?); }
            handler = parse_block(p, declared)?;
            p.skip_seps();
        }
        if p.eat_ident("ensure") {
            finally = parse_block(p, declared)?;
        }
        expect_end(p)?;
        return Ok(Stmt::Try { body, err_var, handler, finally });
    }
    if p.eat_ident("raise") {
        return Ok(Stmt::Throw(p.expr()?));
    }
    // xs.each do |x| ... end
    if let Tok::Ident(name) = &p.cur().tok {
        if p.peek_is_sym(1, ".") && p.peek_is_ident(2, "each") {
            let name = name.clone();
            p.bump(); p.bump(); p.bump();
            p.eat_ident("do");
            p.expect_sym("|")?;
            let var = p.ident()?;
            p.expect_sym("|")?;
            let mut inner = declared.clone();
            inner.insert(var.clone());
            let body = parse_block(p, &mut inner)?;
            expect_end(p)?;
            return Ok(Stmt::ForEach { var, iter: Expr::Var(name), body });
        }
        if p.peek_is_sym(1, "[") {
            // może być setindex; sprawdź po ] jest =
            let save = p.pos;
            let name = name.clone();
            p.bump(); p.bump();
            if let Ok(index) = p.expr() {
                if p.eat_sym("]") && (p.is_sym("=") || matches!(&p.cur().tok, Tok::Sym(x) if x.ends_with('=') && x.len()==2)) {
                    let aug = match &p.cur().tok { Tok::Sym(x) if x.len()==2 => Some(x.trim_end_matches('=').to_string()), _ => None };
                    p.bump();
                    let value = p.expr()?;
                    return Ok(Stmt::SetIndex { target: Expr::Var(name), index, op: aug, value });
                }
            }
            p.pos = save;
        }
    }
    if p.eat_ident("return") {
        if matches!(p.cur().tok, Tok::Newline | Tok::Eof) || p.is_sym(";") || p.is_ident("end") {
            return Ok(Stmt::Return(None));
        }
        return Ok(Stmt::Return(Some(p.expr()?)));
    }
    if p.eat_ident("break") {
        return Ok(Stmt::Break);
    }
    if p.eat_ident("next") {
        return Ok(Stmt::Continue);
    }
    if p.is_ident("def") {
        return Err(p.err("unsupported: nested function definition"));
    }
    if (p.is_ident("puts") || p.is_ident("print"))
        && !p.peek_is_sym(1, "=")
    {
        let newline = p.is_ident("puts");
        p.bump();
        let args = if p.is_sym("(") {
            p.arg_list()?
        } else if matches!(p.cur().tok, Tok::Newline | Tok::Eof) || p.is_ident("end") {
            Vec::new()
        } else {
            vec![p.expr()?]
        };
        return Ok(Stmt::Print { args, newline });
    }
    if let Tok::Ident(name) = &p.cur().tok {
        let name = name.clone();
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
            if aug.is_some() || declared.contains(&name) {
                return Ok(Stmt::Assign { name, op: aug, value });
            }
            declared.insert(name.clone());
            return Ok(Stmt::Let { name, ty: None, value });
        }
    }
    Ok(Stmt::ExprStmt(p.expr()?))
}

/// a..b (włącznie) / a...b (wyłącznie) -> (start, end wyłączny)
fn parse_range(p: &mut Parser) -> Result<(Expr, Expr), Error> {
    let start = p.expr()?;
    if p.eat_sym("...") {
        let end = p.expr()?;
        Ok((start, end))
    } else if p.eat_sym("..") {
        let end = p.expr()?;
        Ok((
            start,
            Expr::Bin(Box::new(end), "+".into(), Box::new(Expr::Int("1".into()))),
        ))
    } else {
        Err(p.err("expected a range 'a..b'"))
    }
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
    p.eat_ident("then");
    let then = parse_block(p, declared)?;
    p.skip_seps();
    let els = if p.eat_ident("elsif") {
        vec![parse_if(p, declared)?]
    } else if p.eat_ident("else") {
        let body = parse_block(p, declared)?;
        expect_end(p)?;
        body
    } else {
        expect_end(p)?;
        Vec::new()
    };
    Ok(Stmt::If { cond, then, els })
}

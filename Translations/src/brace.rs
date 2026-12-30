//! Frontend języków klamrowych: Rust, Kotlin, JavaScript, C, C++.

use crate::ir::{Class, Expr, Field, Function, Item, Part, Program, Stmt, Type};
use crate::lexer::Tok;
use crate::parser::{
    check_unsupported, infer_fields, interp_from_printf, normalize_class, parse_format_call,
    type_from_name, type_from_name_or_named, Parser,
};
use crate::{Error, Language};
use std::collections::{HashMap, HashSet};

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
    p.brace_block = Some(closure_block);
    let mut program = Program::default();
    let mut declared: HashSet<String> = HashSet::new();
    let mut class_idx: HashMap<String, usize> = HashMap::new();
    p.skip_seps();
    while !p.at_eof() {
        if let Some(class) = try_class(&mut p)? {
            merge_class(&mut program, &mut class_idx, class);
            p.skip_seps();
            continue;
        }
        if let Some(func) = try_function(&mut p)? {
            if func.name == "main" && func.params.is_empty() {
                // main normalizujemy do instrukcji najwyższego poziomu;
                // backendy klamrowe owiną je z powrotem w main.
                // Końcowe return (C: return 0;) odrzucamy.
                let mut body = func.body;
                if matches!(body.last(), Some(Stmt::Return(_))) {
                    body.pop();
                }
                for stmt in body {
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
    if lang == Language::C {
        fold_c_class_functions(&mut program);
    }
    Ok(program)
}

/// C: struct Counter + Counter_new/Counter_inc(struct Counter* self)
/// składamy w klasę Counter z konstruktorem i metodami, a wywołania
/// Counter_inc(&c) w c.inc().
fn fold_c_class_functions(program: &mut Program) {
    let class_names: Vec<String> = program
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Class(c) => Some(c.name.clone()),
            _ => None,
        })
        .collect();
    if class_names.is_empty() {
        return;
    }
    let mut folded: Vec<(String, Function, bool)> = Vec::new(); // (klasa, funkcja, ctor)
    program.items.retain(|item| {
        if let Item::Function(f) = item {
            for class in &class_names {
                if let Some(rest) = f.name.strip_prefix(&format!("{class}_")) {
                    if rest == "new" {
                        folded.push((class.clone(), f.clone(), true));
                        return false;
                    }
                    // metoda: pierwszy parametr typu klasy (self)
                    if f.params
                        .first()
                        .is_some_and(|(_, t)| *t == Some(Type::Named(class.clone())))
                    {
                        folded.push((class.clone(), f.clone(), false));
                        return false;
                    }
                }
            }
        }
        true
    });
    let mut method_names: Vec<(String, String)> = Vec::new();
    for (class_name, mut func, is_ctor) in folded {
        let short = func
            .name
            .strip_prefix(&format!("{class_name}_"))
            .unwrap_or(&func.name)
            .to_string();
        if is_ctor {
            func.name = class_name.clone();
            // return c; na końcu konstruktora odrzucamy (pola już
            // przypisane przez SetField na zmiennej lokalnej c:
            // przemianowujemy ją na self)
            if let Some(Stmt::Return(Some(Expr::Var(local)))) = func.body.last().cloned() {
                func.body.pop();
                // deklaracja lokalnej struktury bez inicjalizacji znika
                func.body.retain(|stmt| {
                    !matches!(stmt, Stmt::Let { name, value: Expr::New(c, args), .. }
                        if name == &local && c == &class_name && args.is_empty())
                });
                crate::parser::rename_var_stmts(&mut func.body, &local, "self");
            }
        } else {
            func.name = short.clone();
            method_names.push((class_name.clone(), short));
            if !func.params.is_empty() {
                let self_name = func.params.remove(0).0;
                if self_name != "self" {
                    crate::parser::rename_var_stmts(&mut func.body, &self_name, "self");
                }
            }
        }
        for item in &mut program.items {
            if let Item::Class(c) = item {
                if c.name == class_name {
                    if is_ctor {
                        c.ctor = Some(func.clone());
                    } else {
                        c.methods.push(func.clone());
                    }
                }
            }
        }
    }
    // wywołania Counter_new(...) / Counter_inc(&c, ...) w programie
    fn rewrite_expr(e: &mut Expr, classes: &[String], methods: &[(String, String)]) {
        // najpierw dzieci
        match e {
            Expr::Bin(l, _, r) => {
                rewrite_expr(l, classes, methods);
                rewrite_expr(r, classes, methods);
            }
            Expr::Unary(_, inner) | Expr::Field(inner, _) => rewrite_expr(inner, classes, methods),
            Expr::Call(_, args) | Expr::New(_, args) => {
                for a in args {
                    rewrite_expr(a, classes, methods);
                }
            }
            Expr::CallExpr(f, args) => {
                rewrite_expr(f, classes, methods);
                for a in args {
                    rewrite_expr(a, classes, methods);
                }
            }
            Expr::Method(obj, _, args) | Expr::MethodCall(obj, _, args) => {
                rewrite_expr(obj, classes, methods);
                for a in args {
                    rewrite_expr(a, classes, methods);
                }
            }
            Expr::Index(obj, idx) => {
                rewrite_expr(obj, classes, methods);
                rewrite_expr(idx, classes, methods);
            }
            Expr::List(items) => {
                for i in items {
                    rewrite_expr(i, classes, methods);
                }
            }
            Expr::Dict(pairs) => {
                for (k, v) in pairs {
                    rewrite_expr(k, classes, methods);
                    rewrite_expr(v, classes, methods);
                }
            }
            Expr::Interp(parts) => {
                for part in parts {
                    if let Part::Expr(inner) = part {
                        rewrite_expr(inner, classes, methods);
                    }
                }
            }
            Expr::Lambda { body, .. } => rewrite_stmts(body, classes, methods),
            Expr::Range { start, end, step } => {
                rewrite_expr(start, classes, methods);
                rewrite_expr(end, classes, methods);
                if let Some(step) = step {
                    rewrite_expr(step, classes, methods);
                }
            }
            _ => {}
        }
        if let Expr::Call(name, args) = e {
            for class in classes {
                if let Some(rest) = name.strip_prefix(&format!("{class}_")) {
                    if rest == "new" {
                        *e = Expr::New(class.clone(), std::mem::take(args));
                        return;
                    }
                    if methods.iter().any(|(c, m)| c == class && m == rest) && !args.is_empty() {
                        let obj = args.remove(0);
                        *e =
                            Expr::MethodCall(Box::new(obj), rest.to_string(), std::mem::take(args));
                        return;
                    }
                }
            }
        }
    }
    fn rewrite_stmts(stmts: &mut [Stmt], classes: &[String], methods: &[(String, String)]) {
        for stmt in stmts {
            match stmt {
                Stmt::Let { value, .. } | Stmt::Assign { value, .. } => {
                    rewrite_expr(value, classes, methods)
                }
                Stmt::Print { args, .. } => {
                    for a in args {
                        rewrite_expr(a, classes, methods);
                    }
                }
                Stmt::If { cond, then, els } => {
                    rewrite_expr(cond, classes, methods);
                    rewrite_stmts(then, classes, methods);
                    rewrite_stmts(els, classes, methods);
                }
                Stmt::While { cond, body } => {
                    rewrite_expr(cond, classes, methods);
                    rewrite_stmts(body, classes, methods);
                }
                Stmt::ForRange {
                    start,
                    end,
                    step,
                    body,
                    ..
                } => {
                    rewrite_expr(start, classes, methods);
                    rewrite_expr(end, classes, methods);
                    if let Some(step) = step {
                        rewrite_expr(step, classes, methods);
                    }
                    rewrite_stmts(body, classes, methods);
                }
                Stmt::ForEach { iter, body, .. } => {
                    rewrite_expr(iter, classes, methods);
                    rewrite_stmts(body, classes, methods);
                }
                Stmt::Return(Some(e)) | Stmt::ExprStmt(e) | Stmt::Throw(e) => {
                    rewrite_expr(e, classes, methods)
                }
                Stmt::Try {
                    body,
                    handler,
                    finally,
                    ..
                } => {
                    rewrite_stmts(body, classes, methods);
                    rewrite_stmts(handler, classes, methods);
                    rewrite_stmts(finally, classes, methods);
                }
                Stmt::SetIndex {
                    target,
                    index,
                    value,
                    ..
                } => {
                    rewrite_expr(target, classes, methods);
                    rewrite_expr(index, classes, methods);
                    rewrite_expr(value, classes, methods);
                }
                Stmt::SetField { target, value, .. } => {
                    rewrite_expr(target, classes, methods);
                    rewrite_expr(value, classes, methods);
                }
                _ => {}
            }
        }
    }
    for item in &mut program.items {
        match item {
            Item::Function(f) => rewrite_stmts(&mut f.body, &class_names, &method_names),
            Item::Class(c) => {
                if let Some(ctor) = &mut c.ctor {
                    rewrite_stmts(&mut ctor.body, &class_names, &method_names);
                }
                for m in &mut c.methods {
                    rewrite_stmts(&mut m.body, &class_names, &method_names);
                }
            }
            Item::Stmt(stmt) => {
                rewrite_stmts(std::slice::from_mut(stmt), &class_names, &method_names)
            }
        }
    }
}

fn is_type_word(s: &str) -> bool {
    type_from_name(s).is_some()
        || [
            "unsigned", "signed", "const", "auto", "size_t", "int64_t", "uint64_t",
        ]
        .contains(&s)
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
                let mut declared: HashSet<String> = params.iter().map(|(n, _)| n.clone()).collect();
                let body = if p.is_sym("{") {
                    parse_block(p, &mut declared, false)?
                } else {
                    vec![Stmt::Return(Some(p.expr()?))]
                };
                // Strzałka przypisująca przechwycone zmienne jest
                // domknięciem w main, nie funkcją globalną.
                if assigns_free_var(&body, &params) {
                    p.pos = save;
                    return Ok(None);
                }
                p.eat_sym(";");
                return Ok(Some(Function::new(name, params, None, body)));
            } else {
                p.pos = save;
                return Ok(None);
            }
        }
        Language::C | Language::Cpp => {
            // struct Name nazwa ( ... ) { ... } (C: konstruktor/funkcja)
            if p.is_ident("struct")
                && matches!(p.peek(1).tok, Tok::Ident(_))
                && matches!(p.peek(2).tok, Tok::Ident(_))
                && p.peek_is_sym(3, "(")
            {
                p.bump();
                let class = p.ident()?;
                ret = Some(Type::Named(class));
                name = p.ident()?;
                let params = parse_params(p)?;
                if !p.is_sym("{") {
                    p.pos = save;
                    return Ok(None);
                }
                let mut declared: HashSet<String> = params.iter().map(|(n, _)| n.clone()).collect();
                let body = parse_block(p, &mut declared, true)?;
                return Ok(Some(Function::new(name, params, ret, body)));
            }
            // ClassName nazwa ( ... ) { ... } / std::string nazwa (...)
            if (matches!(&p.cur().tok, Tok::Ident(w) if p.is_class(w)
                    || w.chars().next().is_some_and(|c| c.is_ascii_uppercase()))
                && matches!(p.peek(1).tok, Tok::Ident(_))
                && p.peek_is_sym(2, "("))
                || (p.is_ident("std") && p.peek_is_sym(1, "::"))
            {
                let ty = parse_type(p)?;
                if !matches!(p.cur().tok, Tok::Ident(_)) || !p.peek_is_sym(1, "(") {
                    p.pos = save;
                    return Ok(None);
                }
                ret = Some(ty);
                name = p.ident()?;
                let params = parse_params(p)?;
                if !p.is_sym("{") {
                    if p.eat_sym(";") {
                        return Ok(Some(Function::new(name, params, ret, Vec::new())));
                    }
                    p.pos = save;
                    return Ok(None);
                }
                let mut declared: HashSet<String> = params.iter().map(|(n, _)| n.clone()).collect();
                let body = parse_block(p, &mut declared, true)?;
                return Ok(Some(Function::new(name, params, ret, body)));
            }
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
                    ret = Some(parse_type(p)?);
                }
            }
        }
        Language::Kotlin => {
            if p.eat_sym(":") {
                ret = Some(parse_type(p)?);
            }
            if p.eat_sym("=") {
                // fun nazwa(a: Int) = wyrażenie
                let body = vec![Stmt::Return(Some(p.expr()?))];
                return Ok(Some(Function::new(name, params, ret, body)));
            }
        }
        _ => {}
    }
    if !p.is_sym("{") {
        // deklaracja/prototyp bez ciała — pomijamy do średnika
        if p.eat_sym(";") {
            return Ok(Some(Function::new(name, params, ret, Vec::new())));
        }
        p.pos = save;
        return Ok(None);
    }
    let mut declared: HashSet<String> = params.iter().map(|(n, _)| n.clone()).collect();
    let in_fn = name != "main";
    let body = parse_block(p, &mut declared, in_fn)?;
    Ok(Some(Function::new(name, params, ret, body)))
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
                    ty = Some(parse_type(p)?);
                }
                if p.eat_sym("=") {
                    return Err(p.err("unsupported: default parameter value"));
                }
                (name, ty)
            }
            Language::JavaScript => (p.ident()?, None),
            Language::C | Language::Cpp => {
                // struct Name* self / typ nazwa / ClassName nazwa
                if p.is_ident("struct") {
                    p.bump();
                    let class = p.ident()?;
                    p.eat_sym("*");
                    p.eat_sym("&");
                    (p.ident()?, Some(Type::Named(class)))
                } else {
                    let ty = parse_type(p)?;
                    p.eat_sym("*");
                    p.eat_sym("&");
                    // wskaźnik na funkcję: ret (*nazwa)(typy)
                    if p.is_sym("(") && p.peek_is_sym(1, "*") {
                        p.bump();
                        p.bump();
                        let fname = p.ident()?;
                        p.expect_sym(")")?;
                        p.expect_sym("(")?;
                        let mut ptys = Vec::new();
                        if !p.is_sym(")") {
                            loop {
                                ptys.push(parse_type(p)?);
                                if matches!(p.cur().tok, Tok::Ident(_)) {
                                    p.bump();
                                }
                                if !p.eat_sym(",") {
                                    break;
                                }
                            }
                        }
                        p.expect_sym(")")?;
                        (fname, Some(Type::Func(ptys, Box::new(ty))))
                    } else {
                        (p.ident()?, Some(ty))
                    }
                }
            }
            _ => unreachable!(),
        };
        params.push(param);
        if !p.eat_sym(",") {
            break;
        }
        if p.is_sym(")") {
            break;
        }
    }
    p.expect_sym(")")?;
    Ok(params)
}

/// Typ z zapisu źródłowego: prosty, Vec<T>/MutableList<T>,
/// HashMap<K, V>, std::string/vector/map, nazwa klasy, &/mut/const/*.
fn parse_type(p: &mut Parser) -> Result<Type, Error> {
    p.eat_ident("const");
    p.eat_sym("&");
    p.eat_ident("mut");
    p.eat_sym("*");
    // unsigned long long / long long / unsigned int ...
    if matches!(&p.cur().tok, Tok::Ident(w) if ["unsigned", "signed", "long", "short"].contains(&w.as_str()))
    {
        let mut ty = Type::Int;
        while matches!(&p.cur().tok, Tok::Ident(w) if is_type_word(w)) {
            if let Tok::Ident(w) = &p.cur().tok {
                if let Some(t) = type_from_name(w) {
                    ty = t;
                }
            }
            p.bump();
            p.eat_sym("*");
        }
        return Ok(ty);
    }
    let mut name = p.ident()?;
    while p.is_sym("::") && matches!(p.peek(1).tok, Tok::Ident(_)) {
        p.bump();
        let part = p.ident()?;
        name = format!("{name}::{part}");
    }
    let mut ty = match name.as_str() {
        "std::string" | "string" => Type::Str,
        "Vec" | "std::vector" | "MutableList" | "List" | "Array" | "vector" => {
            let elem = if p.eat_sym("<") {
                let t = parse_type(p)?;
                p.expect_sym(">")?;
                t
            } else {
                Type::Unknown
            };
            Type::list_of(elem)
        }
        "HashMap" | "std::map" | "MutableMap" | "Map" | "map" => {
            if p.eat_sym("<") {
                let k = parse_type(p)?;
                p.expect_sym(",")?;
                let v = parse_type(p)?;
                p.expect_sym(">")?;
                Type::Dict(Box::new(k), Box::new(v))
            } else {
                Type::Dict(Box::new(Type::Str), Box::new(Type::Unknown))
            }
        }
        _ => {
            if p.is_sym("<") {
                return Err(p.err("unsupported: generic type"));
            }
            type_from_name_or_named(&name)
        }
    };
    // Kotlin: Array<T> już wyżej; sufiks [] i nullable ?
    if p.eat_sym("[") {
        p.expect_sym("]")?;
        ty = Type::list_of(ty);
    }
    p.eat_sym("?");
    p.eat_sym("*");
    p.eat_sym("&");
    Ok(ty)
}

/// Czy ciało przypisuje zmienną spoza parametrów i deklaracji lokalnych?
fn assigns_free_var(body: &[Stmt], params: &[(String, Option<Type>)]) -> bool {
    fn scan(stmts: &[Stmt], locals: &mut HashSet<String>) -> bool {
        for stmt in stmts {
            match stmt {
                Stmt::Let { name, .. } => {
                    locals.insert(name.clone());
                }
                Stmt::Assign { name, .. } if !locals.contains(name) => return true,
                Stmt::If { then, els, .. } => {
                    if scan(then, locals) || scan(els, locals) {
                        return true;
                    }
                }
                Stmt::While { body, .. }
                | Stmt::ForRange { body, .. }
                | Stmt::ForEach { body, .. } => {
                    if scan(body, locals) {
                        return true;
                    }
                }
                Stmt::Try {
                    body,
                    handler,
                    finally,
                    ..
                } => {
                    if scan(body, locals) || scan(handler, locals) || scan(finally, locals) {
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }
    let mut locals: HashSet<String> = params.iter().map(|(n, _)| n.clone()).collect();
    scan(body, &mut locals)
}

/// Callback parsera wyrażeń: blok domknięcia. Z '{' na wejściu
/// parsuje cały blok; bez '{' (wnętrze lambdy Kotlina po parametrach)
/// parsuje instrukcje do '}'.
fn closure_block(p: &mut Parser, params: &[String]) -> Result<Vec<Stmt>, Error> {
    let mut declared: HashSet<String> = params.iter().cloned().collect();
    if p.is_sym("{") {
        parse_block(p, &mut declared, p.lang == Language::Rust)
    } else {
        let mut stmts = Vec::new();
        loop {
            p.skip_seps();
            if p.eat_sym("}") {
                break;
            }
            if p.at_eof() {
                return Err(p.err("expected '}'"));
            }
            let (stmt, _) = parse_stmt(p, &mut declared)?;
            stmts.push(stmt);
        }
        Ok(stmts)
    }
}

fn merge_class(program: &mut Program, idx: &mut HashMap<String, usize>, class: Class) {
    if let Some(&i) = idx.get(&class.name) {
        if let Item::Class(existing) = &mut program.items[i] {
            for field in class.fields {
                if !existing.fields.iter().any(|f| f.name == field.name) {
                    existing.fields.push(field);
                }
            }
            if class.ctor.is_some() {
                existing.ctor = class.ctor;
            }
            existing.methods.extend(class.methods);
        }
    } else {
        idx.insert(class.name.clone(), program.items.len());
        program.items.push(Item::Class(class));
    }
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
    // struct w C/C++ może być deklaracją zmiennej, nie definicją
    if !(matches!(p.lang, Language::C | Language::Cpp) && p.is_ident("struct")) {
        check_unsupported(p)?;
    }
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
                if p.is_ident("e")
                    || matches!(p.cur().tok, Tok::Ident(_)) && !p.is_sym(")") && !p.is_sym(":")
                {
                    err_var = Some(p.ident()?);
                } else {
                    err_var = Some(first);
                }
                if p.eat_sym(":") {
                    let _ = p.ident()?;
                }
                p.expect_sym(")")?;
            }
            handler = parse_body(p, declared)?;
            p.skip_newlines();
        }
        if p.eat_ident("finally") {
            finally = parse_body(p, declared)?;
        }
        return Ok((
            Stmt::Try {
                body,
                err_var,
                handler,
                finally,
            },
            true,
        ));
    }
    if p.eat_ident("throw") {
        let e = p.expr()?;
        let msg = match e {
            Expr::Call(_, mut a) if a.len() == 1 => a.remove(0),
            other => other,
        };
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
    // Funkcja zagnieżdżona = domknięcie przypisane do nazwy.
    let nested_fn = match lang {
        Language::JavaScript => p.is_ident("function") && matches!(p.peek(1).tok, Tok::Ident(_)),
        Language::Kotlin => p.is_ident("fun") && matches!(p.peek(1).tok, Tok::Ident(_)),
        Language::Rust => p.is_ident("fn") && matches!(p.peek(1).tok, Tok::Ident(_)),
        _ => false,
    };
    if nested_fn {
        if let Some(func) = try_function(p)? {
            declared.insert(func.name.clone());
            let semi = p.eat_sym(";");
            return Ok((
                Stmt::Let {
                    name: func.name,
                    ty: None,
                    value: Expr::Lambda {
                        params: func.params,
                        body: func.body,
                    },
                },
                semi,
            ));
        }
    }
    // obj.field (=|+=|...) wartość; this/self.field też
    if let Tok::Ident(obj) = &p.cur().tok {
        if (p.peek_is_sym(1, ".") || p.peek_is_sym(1, "->"))
            && matches!(p.peek(2).tok, Tok::Ident(_))
        {
            let aug = match &p.peek(3).tok {
                Tok::Sym(x) if ["+=", "-=", "*=", "/=", "%="].contains(&x.as_str()) => {
                    Some(x.trim_end_matches('=').to_string())
                }
                _ => None,
            };
            if p.peek_is_sym(3, "=") || aug.is_some() {
                let obj = obj.clone();
                let field = match &p.peek(2).tok {
                    Tok::Ident(f) => f.clone(),
                    _ => unreachable!(),
                };
                for _ in 0..4 {
                    p.bump();
                }
                let value = p.expr()?;
                let semi = p.eat_sym(";");
                let target = if obj == "self" || obj == "this" {
                    Expr::Var("self".into())
                } else {
                    Expr::Var(obj)
                };
                return Ok((
                    Stmt::SetField {
                        target,
                        field,
                        op: aug,
                        value,
                    },
                    semi,
                ));
            }
        }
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
        return Ok((
            Stmt::Print {
                args: vec![expr],
                newline,
            },
            semi,
        ));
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
        return Ok((
            Stmt::Print {
                args,
                newline: true,
            },
            semi,
        ));
    }
    if lang == Language::Kotlin
        && (p.is_ident("println") || p.is_ident("print"))
        && p.peek_is_sym(1, "(")
    {
        let newline = p.is_ident("println");
        p.bump();
        let args = p.arg_list()?;
        let semi = p.eat_sym(";");
        return Ok((Stmt::Print { args, newline }, semi));
    }
    if (lang == Language::C || lang == Language::Cpp)
        && p.is_ident("printf")
        && p.peek_is_sym(1, "(")
    {
        let line = p.cur().line;
        p.bump();
        let args = p.arg_list()?;
        let semi = p.eat_sym(";");
        let mut iter = args.into_iter();
        let fmt = match iter.next() {
            Some(Expr::Str(s)) => s,
            _ => {
                return Err(Error::at(
                    line,
                    "unsupported: printf without format literal",
                ))
            }
        };
        let (expr, newline) = interp_from_printf(&fmt, iter.collect(), line)?;
        return Ok((
            Stmt::Print {
                args: vec![expr],
                newline,
            },
            semi,
        ));
    }
    if (lang == Language::C || lang == Language::Cpp) && p.is_ident("puts") && p.peek_is_sym(1, "(")
    {
        p.bump();
        let args = p.arg_list()?;
        let semi = p.eat_sym(";");
        return Ok((
            Stmt::Print {
                args,
                newline: true,
            },
            semi,
        ));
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
            ty = Some(parse_type(p)?);
        }
        p.expect_sym("=")?;
        let value = p.expr()?;
        let semi = p.eat_sym(";");
        declared.insert(name.clone());
        return Ok((Stmt::Let { name, ty, value }, semi));
    }
    if (lang == Language::C || lang == Language::Cpp)
        && (p.is_ident("struct")
            || (matches!(&p.cur().tok, Tok::Ident(w) if p.is_class(w)
                    || w.chars().next().is_some_and(|c| c.is_ascii_uppercase()))
                && matches!(p.peek(1).tok, Tok::Ident(_)))
            || (p.is_ident("const")
                && matches!(&p.peek(1).tok, Tok::Ident(w) if p.is_class(w)
                    || w.chars().next().is_some_and(|c| c.is_ascii_uppercase()))
                && (matches!(p.peek(2).tok, Tok::Ident(_))
                    || p.peek_is_sym(2, "&")
                    || p.peek_is_sym(2, "*")))
            || (p.is_ident("std") && p.peek_is_sym(1, "::")))
    {
        // struct Counter c = {5}; / Counter c(5); / Counter c{5};
        // Counter c; / const Counter& c = x; / std::string s = "...";
        p.eat_ident("const");
        let ty = if p.eat_ident("struct") {
            Type::Named(p.ident()?)
        } else {
            parse_type(p)?
        };
        p.eat_sym("*");
        p.eat_sym("&");
        let name = p.ident()?;
        let value = if p.is_sym("(") {
            // Counter c(5) — konstrukcja; dla typów prostych std::string("x")
            let args = p.arg_list()?;
            match &ty {
                Type::Named(class) => Expr::New(class.clone(), args),
                _ => args.into_iter().next().unwrap_or(Expr::Str(String::new())),
            }
        } else if p.eat_sym("=") {
            if p.is_sym("{") {
                // = {a, b} lista inicjalizująca / agregat
                p.bump();
                let mut items = Vec::new();
                if !p.is_sym("}") {
                    loop {
                        items.push(p.expr()?);
                        if !p.eat_sym(",") {
                            break;
                        }
                        if p.is_sym("}") {
                            break;
                        }
                    }
                }
                p.expect_sym("}")?;
                match &ty {
                    Type::Named(class) => Expr::New(class.clone(), items),
                    Type::List(_) => Expr::List(items),
                    _ => items.into_iter().next().unwrap_or(Expr::Int("0".into())),
                }
            } else {
                p.expr()?
            }
        } else if p.is_sym("{") {
            p.bump();
            let mut items = Vec::new();
            if !p.is_sym("}") {
                loop {
                    items.push(p.expr()?);
                    if !p.eat_sym(",") {
                        break;
                    }
                    if p.is_sym("}") {
                        break;
                    }
                }
            }
            p.expect_sym("}")?;
            match &ty {
                Type::Named(class) => Expr::New(class.clone(), items),
                Type::List(_) => Expr::List(items),
                _ => items.into_iter().next().unwrap_or(Expr::Int("0".into())),
            }
        } else {
            match &ty {
                Type::Named(class) => Expr::New(class.clone(), Vec::new()),
                Type::Str => Expr::Str(String::new()),
                Type::Float => Expr::Float("0.0".into()),
                Type::Bool => Expr::Bool(false),
                Type::List(_) => Expr::List(Vec::new()),
                _ => Expr::Int("0".into()),
            }
        };
        let semi = p.eat_sym(";");
        declared.insert(name.clone());
        return Ok((
            Stmt::Let {
                name,
                ty: Some(ty),
                value,
            },
            semi,
        ));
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
            Stmt::Assign {
                name,
                op: Some(op),
                value: Expr::Int("1".into()),
            },
            semi,
        ));
    }

    if let Tok::Ident(name) = &p.cur().tok {
        if p.peek_is_sym(1, "[") {
            let save = p.pos;
            let name = name.clone();
            p.bump();
            p.bump();
            if let Ok(index) = p.expr() {
                if p.eat_sym("]")
                    && (p.is_sym("=")
                        || matches!(&p.cur().tok, Tok::Sym(x) if x.len()==2 && x.ends_with('=')))
                {
                    let aug = match &p.cur().tok {
                        Tok::Sym(x) if x.len() == 2 => Some(x.trim_end_matches('=').to_string()),
                        _ => None,
                    };
                    p.bump();
                    let value = p.expr()?;
                    let semi = p.eat_sym(";");
                    return Ok((
                        Stmt::SetIndex {
                            target: Expr::Var(name),
                            index,
                            op: aug,
                            value,
                        },
                        semi,
                    ));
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
                Stmt::Assign {
                    name,
                    op: Some(op),
                    value: Expr::Int("1".into()),
                },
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
            if aug.is_none()
                && !declared.contains(&name)
                && matches!(lang, Language::JavaScript | Language::Kotlin)
            {
                declared.insert(name.clone());
                return Ok((
                    Stmt::Let {
                        name,
                        ty: None,
                        value,
                    },
                    semi,
                ));
            }
            return Ok((
                Stmt::Assign {
                    name,
                    op: aug,
                    value,
                },
                semi,
            ));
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
            let iter = p.expr()?;
            let mut inner = declared.clone();
            inner.insert(var.clone());
            match iter {
                Expr::Range { start, end, step } => {
                    let body = parse_body(p, &mut inner)?;
                    Ok(Stmt::ForRange {
                        var,
                        start: *start,
                        end: *end,
                        step: step.map(|s| *s),
                        body,
                    })
                }
                iter => {
                    let body = parse_body(p, &mut inner)?;
                    Ok(Stmt::ForEach { var, iter, body })
                }
            }
        }
        Language::Kotlin => {
            p.expect_sym("(")?;
            let var = p.ident()?;
            if !p.eat_ident("in") {
                return Err(p.err("expected 'in' in for loop"));
            }
            let iter = p.expr()?;
            p.expect_sym(")")?;
            let mut inner = declared.clone();
            inner.insert(var.clone());
            let body = parse_body(p, &mut inner)?;
            match iter {
                Expr::Range { start, end, step } => Ok(Stmt::ForRange {
                    var,
                    start: *start,
                    end: *end,
                    step: step.map(|s| *s),
                    body,
                }),
                iter => Ok(Stmt::ForEach { var, iter, body }),
            }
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
                    p.eat_sym("&");
                }
            }
            let var = p.ident()?;
            if p.eat_ident("of") || p.eat_ident("in") || p.eat_sym(":") {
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
            Ok(Stmt::ForRange {
                var,
                start,
                end,
                step,
                body,
            })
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

/// Próbuje sparsować definicję klasy/struktury/impl na poziomie
/// głównym; None = to nie klasa (pozycja cofnięta).
fn try_class(p: &mut Parser) -> Result<Option<Class>, Error> {
    let save = p.pos;
    let class = match p.lang {
        Language::Rust => {
            let mut q = save;
            if p.peek_is_ident(0, "pub") {
                q += 1;
            }
            if p.peek_is_ident(q - save, "struct") {
                Some(parse_rust_struct(p)?)
            } else if p.peek_is_ident(q - save, "impl") {
                Some(parse_rust_impl(p)?)
            } else {
                None
            }
        }
        Language::Kotlin => {
            if p.is_ident("class") || (p.is_ident("data") && p.peek_is_ident(1, "class")) {
                Some(parse_kotlin_class(p)?)
            } else {
                None
            }
        }
        Language::JavaScript => {
            if p.is_ident("class") {
                Some(parse_js_class(p)?)
            } else {
                None
            }
        }
        Language::Cpp => {
            if p.is_ident("class") || p.is_ident("struct") {
                Some(parse_cpp_class(p)?)
            } else {
                None
            }
        }
        Language::C => {
            // tylko definicja: struct Name { ... } / struct Name; /
            // typedef struct ...; nie funkcja struct Name f(...)
            let is_def = p.is_ident("typedef")
                || (p.is_ident("struct")
                    && matches!(p.peek(1).tok, Tok::Ident(_))
                    && (p.peek_is_sym(2, "{") || p.peek_is_sym(2, ";")));
            if is_def {
                Some(parse_c_struct(p)?)
            } else {
                None
            }
        }
        _ => None,
    };
    if class.is_none() {
        p.pos = save;
    }
    Ok(class)
}

fn finish_class(p: &mut Parser, mut class: Class, bare_fields: bool, bare_methods: bool) -> Class {
    infer_fields(&mut class);
    normalize_class(&mut class, bare_fields, bare_methods);
    p.register_class(
        &class.name,
        class.fields.iter().map(|f| f.name.clone()).collect(),
    );
    p.register_class_methods(
        &class.name,
        class.methods.iter().map(|m| m.name.clone()).collect(),
    );
    class
}

fn parse_rust_struct(p: &mut Parser) -> Result<Class, Error> {
    p.eat_ident("pub");
    p.bump(); // struct
    let name = p.ident()?;
    let mut fields = Vec::new();
    if p.eat_sym(";") {
        // struct jednostkowa
    } else if p.is_sym("(") {
        return Err(p.err_construct("tuple struct", "unsupported construct: tuple struct"));
    } else {
        p.expect_sym("{")?;
        loop {
            p.skip_seps();
            if p.eat_sym("}") {
                break;
            }
            p.eat_ident("pub");
            let field = p.ident()?;
            p.expect_sym(":")?;
            let ty = parse_type(p)?;
            fields.push(Field {
                name: field,
                ty: Some(ty),
                default: None,
            });
            p.eat_sym(",");
        }
    }
    Ok(finish_class(
        p,
        Class {
            name,
            fields,
            ctor: None,
            methods: Vec::new(),
        },
        false,
        false,
    ))
}

fn parse_rust_impl(p: &mut Parser) -> Result<Class, Error> {
    p.eat_ident("pub");
    p.bump(); // impl
    if p.is_sym("<") {
        return Err(p.err_construct("generic impl", "unsupported construct: generic impl"));
    }
    let name = p.ident()?;
    if p.eat_ident("for") {
        return Err(p.err_construct("trait impl", "unsupported construct: trait impl"));
    }
    p.expect_sym("{")?;
    let mut class = Class {
        name: name.clone(),
        fields: Vec::new(),
        ctor: None,
        methods: Vec::new(),
    };
    loop {
        p.skip_seps();
        if p.eat_sym("}") {
            break;
        }
        if let Tok::Comment(_) = &p.cur().tok {
            p.bump();
            continue;
        }
        p.eat_ident("pub");
        if !p.eat_ident("fn") {
            return Err(p.err("unsupported construct in impl block (only fn)"));
        }
        let mname = p.ident()?;
        p.expect_sym("(")?;
        let mut is_instance = false;
        let mut params = Vec::new();
        if !p.is_sym(")") {
            loop {
                // &self / &mut self / self / mut self
                let save = p.pos;
                p.eat_sym("&");
                p.eat_ident("mut");
                if p.eat_ident("self") {
                    is_instance = true;
                } else {
                    p.pos = save;
                    p.eat_ident("mut");
                    let param = p.ident()?;
                    p.expect_sym(":")?;
                    let ty = parse_type(p)?;
                    params.push((param, Some(ty)));
                }
                if !p.eat_sym(",") {
                    break;
                }
                if p.is_sym(")") {
                    break;
                }
            }
        }
        p.expect_sym(")")?;
        let mut ret = None;
        if p.eat_sym("->") {
            if p.eat_sym("(") {
                p.expect_sym(")")?;
                ret = Some(Type::Void);
            } else {
                let ty = parse_type(p)?;
                // -> Self w konstruktorze nie jest typem zwracanym IR
                if ty != Type::Named("Self".into()) {
                    ret = Some(ty);
                }
            }
        }
        let mut declared: HashSet<String> = params.iter().map(|(n, _)| n.clone()).collect();
        declared.insert("self".into());
        let body = parse_block(p, &mut declared, true)?;
        let mut method = Function::new(mname.clone(), params, ret, body);
        if mname == "new" && !is_instance {
            method.name = name.clone();
            class.ctor = Some(method);
        } else {
            method.is_static = !is_instance;
            class.methods.push(method);
        }
    }
    Ok(finish_class(p, class, false, false))
}

fn parse_kotlin_class(p: &mut Parser) -> Result<Class, Error> {
    p.eat_ident("data");
    p.bump(); // class
    let name = p.ident()?;
    p.register_class(&name, Vec::new());
    let mut fields: Vec<Field> = Vec::new();
    let mut ctor_params: Vec<(String, Option<Type>)> = Vec::new();
    let mut ctor_body: Vec<Stmt> = Vec::new();
    let mut has_primary = false;
    if p.eat_sym("(") {
        has_primary = true;
        if !p.is_sym(")") {
            loop {
                let is_field = p.eat_ident("val") || p.eat_ident("var");
                let param = p.ident()?;
                let mut ty = None;
                if p.eat_sym(":") {
                    ty = Some(parse_type(p)?);
                }
                let default = if p.eat_sym("=") {
                    Some(p.expr()?)
                } else {
                    None
                };
                if is_field {
                    fields.push(Field {
                        name: param.clone(),
                        ty: ty.clone(),
                        default: default.clone(),
                    });
                    ctor_body.push(Stmt::SetField {
                        target: Expr::Var("self".into()),
                        field: param.clone(),
                        op: None,
                        value: Expr::Var(param.clone()),
                    });
                }
                ctor_params.push((param, ty));
                if !p.eat_sym(",") {
                    break;
                }
                if p.is_sym(")") {
                    break;
                }
            }
        }
        p.expect_sym(")")?;
    }
    if p.eat_sym(":") {
        return Err(p.err_construct(
            "inheritance",
            "unsupported construct: inheritance (class X : Y)",
        ));
    }
    let mut methods = Vec::new();
    let mut secondary: Option<Function> = None;
    if p.eat_sym("{") {
        loop {
            p.skip_seps();
            if p.eat_sym("}") {
                break;
            }
            if p.at_eof() {
                return Err(p.err("expected '}' for class"));
            }
            if let Tok::Comment(_) = &p.cur().tok {
                p.bump();
                continue;
            }
            p.eat_ident("private");
            p.eat_ident("public");
            p.eat_ident("protected");
            p.eat_ident("internal");
            p.eat_ident("open");
            p.eat_ident("override");
            if p.is_ident("val") || p.is_ident("var") {
                p.bump();
                let field = p.ident()?;
                let mut ty = None;
                if p.eat_sym(":") {
                    ty = Some(parse_type(p)?);
                }
                let default = if p.eat_sym("=") {
                    Some(p.expr()?)
                } else {
                    None
                };
                fields.push(Field {
                    name: field,
                    ty,
                    default,
                });
                p.eat_sym(";");
                continue;
            }
            if p.eat_ident("init") {
                let mut declared: HashSet<String> =
                    ctor_params.iter().map(|(n, _)| n.clone()).collect();
                let body = parse_block(p, &mut declared, false)?;
                ctor_body.extend(body);
                continue;
            }
            if p.eat_ident("constructor") {
                let params = parse_params(p)?;
                if p.eat_sym(":") {
                    // : this(...) delegacja — pomijamy argumenty
                    let _ = p.ident()?;
                    if p.is_sym("(") {
                        let _ = p.arg_list()?;
                    }
                }
                let mut declared: HashSet<String> = params.iter().map(|(n, _)| n.clone()).collect();
                let body = parse_block(p, &mut declared, false)?;
                if has_primary || secondary.is_some() {
                    return Err(p.err_construct(
                        "secondary constructor",
                        "unsupported construct: secondary constructor alongside primary",
                    ));
                }
                secondary = Some(Function::new(name.clone(), params, None, body));
                continue;
            }
            if p.eat_ident("companion") {
                p.eat_ident("object");
                p.expect_sym("{")?;
                loop {
                    p.skip_seps();
                    if p.eat_sym("}") {
                        break;
                    }
                    let mut method = parse_kotlin_method(p)?;
                    method.is_static = true;
                    methods.push(method);
                }
                continue;
            }
            if p.is_ident("fun") {
                methods.push(parse_kotlin_method(p)?);
                continue;
            }
            return Err(p.err("unsupported construct in class body"));
        }
    }
    let ctor = if has_primary {
        Some(Function::new(name.clone(), ctor_params, None, ctor_body))
    } else if let Some(mut sec) = secondary {
        sec.body.splice(0..0, ctor_body);
        Some(sec)
    } else if !ctor_body.is_empty() {
        Some(Function::new(name.clone(), Vec::new(), None, ctor_body))
    } else {
        None
    };
    Ok(finish_class(
        p,
        Class {
            name,
            fields,
            ctor,
            methods,
        },
        true,
        true,
    ))
}

fn parse_kotlin_method(p: &mut Parser) -> Result<Function, Error> {
    p.eat_ident("private");
    p.eat_ident("public");
    p.eat_ident("protected");
    p.eat_ident("override");
    if !p.eat_ident("fun") {
        return Err(p.err("expected 'fun' in class body"));
    }
    let name = p.ident()?;
    let params = parse_params(p)?;
    let mut ret = None;
    if p.eat_sym(":") {
        ret = Some(parse_type(p)?);
    }
    let body = if p.eat_sym("=") {
        vec![Stmt::Return(Some(p.expr()?))]
    } else {
        let mut declared: HashSet<String> = params.iter().map(|(n, _)| n.clone()).collect();
        parse_block(p, &mut declared, false)?
    };
    Ok(Function::new(name, params, ret, body))
}

fn parse_js_class(p: &mut Parser) -> Result<Class, Error> {
    p.bump(); // class
    let name = p.ident()?;
    if p.eat_ident("extends") {
        return Err(p.err_construct(
            "inheritance",
            "unsupported construct: inheritance (class X extends Y)",
        ));
    }
    p.register_class(&name, Vec::new());
    p.expect_sym("{")?;
    let mut class = Class {
        name: name.clone(),
        fields: Vec::new(),
        ctor: None,
        methods: Vec::new(),
    };
    loop {
        p.skip_seps();
        if p.eat_sym("}") {
            break;
        }
        if p.at_eof() {
            return Err(p.err("expected '}' for class"));
        }
        if let Tok::Comment(_) = &p.cur().tok {
            p.bump();
            continue;
        }
        let is_static = p.eat_ident("static");
        if p.is_ident("get") || p.is_ident("set") || p.is_ident("async") {
            let kw = match &p.cur().tok {
                Tok::Ident(n) => n.clone(),
                _ => unreachable!(),
            };
            return Err(p.err_construct(
                &kw.clone(),
                &format!("unsupported construct: '{kw}' in class"),
            ));
        }
        let mname = p.ident()?;
        if p.is_sym("(") {
            let params = parse_params(p)?;
            let mut declared: HashSet<String> = params.iter().map(|(n, _)| n.clone()).collect();
            let body = parse_block(p, &mut declared, false)?;
            let mut method = Function::new(mname.clone(), params, None, body);
            method.is_static = is_static;
            if mname == "constructor" {
                method.name = name.clone();
                class.ctor = Some(method);
            } else {
                class.methods.push(method);
            }
        } else {
            // pole klasy: nazwa [= wartość];
            let default = if p.eat_sym("=") {
                Some(p.expr()?)
            } else {
                None
            };
            p.eat_sym(";");
            class.fields.push(Field {
                name: mname,
                ty: None,
                default,
            });
        }
    }
    Ok(finish_class(p, class, false, false))
}

fn parse_cpp_class(p: &mut Parser) -> Result<Class, Error> {
    p.bump(); // class/struct
    let name = p.ident()?;
    if p.eat_sym(":") {
        return Err(p.err_construct(
            "inheritance",
            "unsupported construct: inheritance (class X : public Y)",
        ));
    }
    p.register_class(&name, Vec::new());
    p.expect_sym("{")?;
    let mut class = Class {
        name: name.clone(),
        fields: Vec::new(),
        ctor: None,
        methods: Vec::new(),
    };
    loop {
        p.skip_seps();
        if p.eat_sym("}") {
            break;
        }
        if p.at_eof() {
            return Err(p.err("expected '}' for class"));
        }
        if let Tok::Comment(_) = &p.cur().tok {
            p.bump();
            continue;
        }
        // sekcje widoczności (nie zachowywane)
        if (p.is_ident("public") || p.is_ident("private") || p.is_ident("protected"))
            && p.peek_is_sym(1, ":")
        {
            p.bump();
            p.bump();
            continue;
        }
        let is_static = p.eat_ident("static");
        p.eat_ident("virtual");
        p.eat_ident("inline");
        p.eat_ident("constexpr");
        if p.is_sym("~") {
            return Err(p.err_construct("destructor", "unsupported construct: destructor"));
        }
        // konstruktor: Name(params) [: pole(wartość), ...] { ... }
        if p.is_ident(&name) && p.peek_is_sym(1, "(") {
            p.bump();
            let params = parse_params(p)?;
            let mut body: Vec<Stmt> = Vec::new();
            if p.eat_sym(":") {
                loop {
                    let field = p.ident()?;
                    let value = if p.eat_sym("(") {
                        let v = p.expr()?;
                        p.expect_sym(")")?;
                        v
                    } else if p.eat_sym("{") {
                        let v = p.expr()?;
                        p.expect_sym("}")?;
                        v
                    } else {
                        return Err(p.err("expected field initializer in constructor"));
                    };
                    body.push(Stmt::SetField {
                        target: Expr::Var("self".into()),
                        field,
                        op: None,
                        value,
                    });
                    if !p.eat_sym(",") {
                        break;
                    }
                }
            }
            let mut declared: HashSet<String> = params.iter().map(|(n, _)| n.clone()).collect();
            body.extend(parse_block(p, &mut declared, false)?);
            class.ctor = Some(Function::new(name.clone(), params, None, body));
            continue;
        }
        // typ nazwa ... — pole albo metoda
        let ty = parse_type(p)?;
        p.eat_sym("*");
        p.eat_sym("&");
        let mname = p.ident()?;
        if p.is_sym("(") {
            let params = parse_params(p)?;
            p.eat_ident("const");
            if p.eat_sym(";") {
                return Err(p.err_construct(
                    "method declaration",
                    "unsupported construct: method declaration without body",
                ));
            }
            let mut declared: HashSet<String> = params.iter().map(|(n, _)| n.clone()).collect();
            let body = parse_block(p, &mut declared, false)?;
            let mut method = Function::new(mname, params, Some(ty), body);
            method.is_static = is_static;
            class.methods.push(method);
        } else {
            let default = if p.eat_sym("=") {
                Some(p.expr()?)
            } else if p.eat_sym("{") {
                let v = p.expr()?;
                p.expect_sym("}")?;
                Some(v)
            } else {
                None
            };
            class.fields.push(Field {
                name: mname,
                ty: Some(ty),
                default,
            });
            // kolejne deklaratory: long long a, b;
            while p.eat_sym(",") {
                let extra = p.ident()?;
                class.fields.push(Field {
                    name: extra,
                    ty: None,
                    default: None,
                });
            }
            p.expect_sym(";")?;
        }
    }
    p.eat_sym(";");
    Ok(finish_class(p, class, true, true))
}

fn parse_c_struct(p: &mut Parser) -> Result<Class, Error> {
    let typedef = p.eat_ident("typedef");
    if !p.eat_ident("struct") {
        return Err(p.err_construct(
            "typedef",
            "unsupported construct: typedef (only typedef struct)",
        ));
    }
    let mut name = if matches!(p.cur().tok, Tok::Ident(_)) {
        p.ident()?
    } else {
        String::new()
    };
    let mut fields = Vec::new();
    if p.eat_sym("{") {
        loop {
            p.skip_seps();
            if p.eat_sym("}") {
                break;
            }
            let ty = parse_type(p)?;
            loop {
                p.eat_sym("*");
                let field = p.ident()?;
                fields.push(Field {
                    name: field,
                    ty: Some(ty.clone()),
                    default: None,
                });
                if !p.eat_sym(",") {
                    break;
                }
            }
            p.expect_sym(";")?;
        }
    }
    if typedef {
        // typedef struct [Name] { ... } Alias;
        if matches!(p.cur().tok, Tok::Ident(_)) {
            name = p.ident()?;
        }
    }
    p.eat_sym(";");
    if name.is_empty() {
        return Err(p.err("anonymous struct without typedef name"));
    }
    Ok(finish_class(
        p,
        Class {
            name,
            fields,
            ctor: None,
            methods: Vec::new(),
        },
        false,
        false,
    ))
}

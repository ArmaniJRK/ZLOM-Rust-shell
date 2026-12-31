//! Formatter źródeł MOULD (`mouldc fmt`): tokenowy pretty-printer.
//! Zachowuje komentarze, shebang, manifest i adnotacje, normalizuje
//! wcięcia (4 spacje), odstępy i puste linie między definicjami.
//! Idempotentny: fmt(fmt(x)) == fmt(x). Formatuje tylko programy,
//! które parsują się poprawnie; błędne źródło zwraca błąd parsera.

use super::{lex, Tok, Token};

#[derive(Clone, Copy, PartialEq)]
enum Brace {
    Block,
    Dict,
    Manifest,
}

fn token_text(token: &Token) -> String {
    match &token.tok {
        Tok::Ident(s) | Tok::Int(s) | Tok::Float(s) | Tok::Sym(s) | Tok::Comment(s) => s.clone(),
        Tok::Str(s) => {
            let mut out = String::from("\"");
            for c in s.chars() {
                match c {
                    '"' => out.push_str("\\\""),
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\t' => out.push_str("\\t"),
                    '\r' => out.push_str("\\r"),
                    '\0' => out.push_str("\\0"),
                    other => out.push(other),
                }
            }
            out.push('"');
            out
        }
        Tok::Eof => String::new(),
    }
}

fn is_sym(token: &Token, sym: &str) -> bool {
    matches!(&token.tok, Tok::Sym(s) if s == sym)
}
fn is_ident(token: &Token, name: &str) -> bool {
    matches!(&token.tok, Tok::Ident(s) if s == name)
}
fn ident_text(token: &Token) -> Option<&str> {
    match &token.tok {
        Tok::Ident(s) => Some(s.as_str()),
        _ => None,
    }
}

/// Czy `{` otwiera słownik (wyrażenie), manifest, czy blok instrukcji.
fn classify_brace(tokens: &[Token], index: usize) -> Brace {
    // manifest { ... } — poprzedni token to `manifest`.
    if index > 0 && is_ident(&tokens[index - 1], "manifest") {
        return Brace::Manifest;
    }
    if index == 0 {
        return Brace::Block;
    }
    let prev = &tokens[index - 1];
    // Słownik stoi w pozycji wyrażenia: po =, (, ,, [, :, return,
    // operatorze. Blok stoi po ), nazwie klasy/kształtu, else/try/...
    let dict = match &prev.tok {
        Tok::Sym(s) => matches!(
            s.as_str(),
            "=" | "("
                | ","
                | "["
                | ":"
                | "+"
                | "-"
                | "*"
                | "/"
                | "%"
                | "=="
                | "!="
                | "<"
                | ">"
                | "<="
                | ">="
                | "&&"
                | "||"
                | "+="
                | "-="
                | "*="
                | "/="
                | "=>"
        ),
        Tok::Ident(s) => s == "return" || s == "throw" || s == "raise",
        _ => false,
    };
    if dict {
        Brace::Dict
    } else {
        Brace::Block
    }
}

fn space_between(
    prev: &Token,
    cur: &Token,
    prev_prev: Option<&Token>,
    prev_pipe_opening: bool,
    cur_pipe_opening: bool,
) -> bool {
    let prev_text = token_text(prev);
    let cur_text = token_text(cur);
    // Bez odstępu przed domknięciami i separatorami.
    if matches!(cur_text.as_str(), ";" | "," | ")" | "]" | ".") {
        return false;
    }
    if matches!(prev_text.as_str(), "(" | "[" | "." | "@") {
        return false;
    }
    // Wywołania i indeksowanie: nazwa(, xs[, list[int], Punkt(
    if cur_text == "(" {
        return matches!(
            ident_text(prev),
            Some("if" | "while" | "catch" | "return" | "not")
        );
    }
    if cur_text == "[" {
        // list[int] / xs[1] / print[x] bez odstępu; if [warunek],
        // while [warunek], catch [e] z odstępem po słowie kluczowym.
        if matches!(
            ident_text(prev),
            Some("if" | "while" | "catch" | "return" | "not")
        ) {
            return true;
        }
        return !matches!(&prev.tok, Tok::Ident(_) | Tok::Int(_) | Tok::Str(_))
            && !matches!(prev_text.as_str(), ")" | "]");
    }
    if cur_text == ":" {
        return false;
    }
    if prev_text == ":" {
        return true;
    }
    if cur_text == ".." || prev_text == ".." {
        return false;
    }
    // Domknięcia: |v: int| ciało, || to osobny token operatora.
    if prev_text == "|" {
        return !prev_pipe_opening;
    }
    if cur_text == "|" {
        return cur_pipe_opening
            && matches!(prev_text.as_str(), "=" | "(" | "," | "return" | ":" | "[");
    }
    if cur_text == "{" {
        return !matches!(prev_text.as_str(), "(" | "[");
    }
    // Unarny minus/not: brak odstępu po, odstęp przed jak operator.
    let unary_prev = matches!(prev_text.as_str(), "-" | "!")
        && prev_prev
            .map(|p| {
                matches!(
                    token_text(p).as_str(),
                    "=" | "("
                        | ","
                        | "["
                        | ":"
                        | "return"
                        | "+"
                        | "-"
                        | "*"
                        | "/"
                        | "%"
                        | "=="
                        | "!="
                        | "<"
                        | ">"
                        | "<="
                        | ">="
                        | "&&"
                        | "||"
                        | "+="
                        | "-="
                        | "*="
                        | "/="
                        | "!"
                        | "not"
                        | "if"
                        | "while"
                        | "else"
                        | "{"
                )
            })
            .unwrap_or(true);
    if unary_prev {
        return false;
    }
    // Operatory binarne i przypisania zawsze z odstępami.
    const OPERATORS: &[&str] = &[
        "+", "-", "*", "/", "%", "==", "!=", "<", ">", "<=", ">=", "&&", "||", "=", "+=", "-=",
        "*=", "/=", "->", "=>",
    ];
    if OPERATORS.contains(&cur_text.as_str()) || OPERATORS.contains(&prev_text.as_str()) {
        return true;
    }
    if prev_text == "," || prev_text == ";" {
        return true;
    }
    // Słowa kluczowe przed nazwą/wyrażeniem/blokiem.
    if matches!(
        ident_text(prev),
        Some(
            "fn" | "class"
                | "mould"
                | "manifest"
                | "let"
                | "var"
                | "mut"
                | "static"
                | "return"
                | "if"
                | "else"
                | "while"
                | "for"
                | "in"
                | "try"
                | "catch"
                | "finally"
                | "throw"
                | "raise"
                | "capabilities"
                | "import"
                | "use"
                | "as"
                | "and"
                | "or"
                | "not"
        )
    ) {
        return true;
    }
    if matches!(ident_text(cur), Some("and" | "or" | "in" | "else")) {
        return true;
    }
    // Dwie nazwy/literały obok siebie (np. typ i nazwa) z odstępem.
    let prev_word = matches!(
        prev.tok,
        Tok::Ident(_) | Tok::Int(_) | Tok::Float(_) | Tok::Str(_)
    );
    let cur_word = matches!(
        cur.tok,
        Tok::Ident(_) | Tok::Int(_) | Tok::Float(_) | Tok::Str(_)
    );
    if prev_word && cur_word {
        return true;
    }
    if prev_text == ")" && (cur_word || cur_text == "{") {
        return true;
    }
    if prev_text == "]" && cur_text == "{" {
        return true;
    }
    if prev_text == "}" && matches!(ident_text(cur), Some("else" | "catch" | "finally")) {
        return true;
    }
    false
}

/// Formatuje źródło MOULD. Błąd, gdy źródło się nie parsuje.
pub fn format_source(source: &str) -> Result<String, String> {
    // Walidacja parserem: nie formatujemy zepsutych programów.
    super::parse_unresolved(source)?;
    let (shebang, body) = match source.strip_prefix("#!") {
        Some(rest) => match rest.split_once('\n') {
            Some((line, tail)) => (Some(format!("#!{line}")), tail),
            None => (Some(source.trim_end().to_string()), ""),
        },
        None => (None, source),
    };
    // Nawiasy MOULD są kwadratowe: fn main[] { }, print[x].
    // Legacy () zamieniamy na [] (komentarze i stringi bez zmian).
    let raw_tokens: Vec<Token> = lex(body)?
        .into_iter()
        .filter(|token| !matches!(token.tok, Tok::Eof))
        .map(|mut token| {
            if let Tok::Sym(sym) = &mut token.tok {
                if sym == "(" {
                    *sym = "[".to_string();
                } else if sym == ")" {
                    *sym = "]".to_string();
                }
            }
            token
        })
        .collect();
    // Czysta forma manifestu: permissions = fs_read, exec zamiast
    // permissions = [fs_read, exec] — usuwamy nawiasy listy uprawnień.
    let mut tokens: Vec<Token> = Vec::new();
    let mut index = 0;
    while index < raw_tokens.len() {
        let is_permissions = matches!(
            ident_text(&raw_tokens[index]),
            Some("permissions" | "capabilities")
        ) && raw_tokens
            .get(index + 1)
            .map(|t| is_sym(t, "="))
            .unwrap_or(false)
            && raw_tokens
                .get(index + 2)
                .map(|t| is_sym(t, "["))
                .unwrap_or(false);
        if is_permissions {
            tokens.push(raw_tokens[index].clone());
            tokens.push(raw_tokens[index + 1].clone());
            index += 3;
            let mut depth = 1usize;
            while index < raw_tokens.len() && depth > 0 {
                if is_sym(&raw_tokens[index], "[") {
                    depth += 1;
                } else if is_sym(&raw_tokens[index], "]") {
                    depth -= 1;
                    if depth == 0 {
                        index += 1;
                        break;
                    }
                }
                tokens.push(raw_tokens[index].clone());
                index += 1;
            }
        } else {
            tokens.push(raw_tokens[index].clone());
            index += 1;
        }
    }

    let mut out = String::new();
    if let Some(shebang) = shebang {
        out.push_str(&shebang);
        out.push('\n');
    }
    let mut braces: Vec<Brace> = Vec::new();
    let mut indent = 0usize;
    let mut at_line_start = true;
    let mut pending_blank = false;
    let mut prev: Option<Token> = None;
    let mut prev_prev: Option<Token> = None;
    let mut prev_pipe_opening = false;

    let push_newline = |out: &mut String, blank: bool| {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        if blank && !out.ends_with("\n\n") && out.len() > 1 {
            out.push('\n');
        }
    };

    for (index, token) in tokens.iter().enumerate() {
        let text = token_text(token);
        let next = tokens.get(index + 1);

        if matches!(token.tok, Tok::Comment(_)) {
            let same_line = prev.as_ref().map(|p| p.line == token.line).unwrap_or(false);
            if same_line && !at_line_start {
                out.push(' ');
                out.push_str(&text);
            } else {
                push_newline(&mut out, pending_blank);
                out.push_str(&"    ".repeat(indent));
                out.push_str(&text);
            }
            out.push('\n');
            at_line_start = true;
            pending_blank = false;
            prev_prev = prev.take();
            prev = Some(token.clone());
            continue;
        }

        if is_sym(token, "}") {
            let kind = braces.pop().unwrap_or(Brace::Block);
            if kind == Brace::Dict {
                out.push('}');
                at_line_start = false;
            } else {
                indent = indent.saturating_sub(1);
                push_newline(&mut out, false);
                out.push_str(&"    ".repeat(indent));
                out.push('}');
                at_line_start = false;
                // Po bloku najwyższego poziomu pusta linia przed
                // kolejną definicją; else/catch/finally doklejamy.
                let glue = next
                    .map(|n| {
                        (matches!(n.tok, Tok::Comment(_)) && n.line == token.line)
                            || matches!(ident_text(n), Some("else" | "catch" | "finally"))
                            || is_sym(n, ";")
                            || is_sym(n, ")")
                            || is_sym(n, ",")
                    })
                    .unwrap_or(false);
                if !glue && next.is_some() {
                    push_newline(&mut out, indent == 0);
                    at_line_start = true;
                    pending_blank = false;
                }
            }
            prev_prev = prev.take();
            prev = Some(token.clone());
            continue;
        }

        if at_line_start {
            push_newline(&mut out, pending_blank);
            out.push_str(&"    ".repeat(indent));
            pending_blank = false;
        } else if let Some(previous) = &prev {
            let cur_pipe_opening = is_sym(token, "|")
                && matches!(
                    token_text(previous).as_str(),
                    "=" | "(" | "," | "[" | ":" | "return" | "{" | ";" | "=>"
                );
            if space_between(
                previous,
                token,
                prev_prev.as_ref(),
                prev_pipe_opening,
                cur_pipe_opening,
            ) {
                out.push(' ');
            }
        }
        out.push_str(&text);
        at_line_start = false;

        if is_sym(token, "{") {
            let kind = classify_brace(&tokens, index);
            braces.push(kind);
            if kind != Brace::Dict {
                // Pusty blok {} zostaje w jednej linii.
                if next.map(|n| is_sym(n, "}")).unwrap_or(false) {
                    // domknięcie obsłuży gałąź } bez wcięcia:
                    // cofnij indent, bo } go odejmie.
                    indent += 1;
                } else {
                    indent += 1;
                    out.push('\n');
                    at_line_start = true;
                }
            }
        } else if is_sym(token, ";") && !braces.contains(&Brace::Dict) {
            out.push('\n');
            at_line_start = true;
        } else if braces.last() == Some(&Brace::Manifest)
            && matches!(token.tok, Tok::Str(_) | Tok::Int(_) | Tok::Float(_))
            && next
                .map(|n| matches!(n.tok, Tok::Ident(_)) || is_sym(n, "}"))
                .unwrap_or(false)
        {
            // Wpis manifestu bez średnika: name = "app" <newline>
            out.push('\n');
            at_line_start = true;
        } else if is_sym(token, "]")
            && braces.last() == Some(&Brace::Manifest)
            && next
                .map(|n| matches!(n.tok, Tok::Ident(_)) || is_sym(n, "}"))
                .unwrap_or(false)
        {
            out.push('\n');
            at_line_start = true;
        } else if is_sym(token, "]")
            && prev_prev
                .as_ref()
                .map(|p| matches!(ident_text(p), Some("capability" | "permission")))
                .unwrap_or(false)
        {
            // @capability(fs_read) przed definicją: własna linia.
            out.push('\n');
            at_line_start = true;
        }

        // Pusta linia po manifest/capabilities na poziomie głównym.
        if indent == 0
            && braces.is_empty()
            && is_sym(token, ";")
            && next.is_some()
            && prev
                .as_ref()
                .map(|p| is_ident(p, "capabilities"))
                .unwrap_or(false)
        {
            pending_blank = true;
        }

        prev_pipe_opening = is_sym(token, "|")
            && prev
                .as_ref()
                .map(|p| {
                    matches!(
                        token_text(p).as_str(),
                        "=" | "(" | "," | "[" | ":" | "return" | "{" | ";" | "=>"
                    )
                })
                .unwrap_or(true);
        prev_prev = prev.take();
        prev = Some(token.clone());
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }
    // Bez pustych linii na końcu i bez trailing whitespace.
    let mut cleaned: Vec<&str> = out.lines().map(|line| line.trim_end()).collect();
    while cleaned.last().map(|line| line.is_empty()).unwrap_or(false) {
        cleaned.pop();
    }
    Ok(format!("{}\n", cleaned.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_messy_source_idempotently() {
        let messy = "fn suma(xs:list[int])->int{let s:int=0;for x in xs{s+=x;}return s;}\nfn main(){print(\"suma:\",suma([20,22]));let f=|v:int|v*2;print(f(21));}";
        let formatted = format_source(messy).unwrap();
        assert!(
            formatted.contains("fn suma[xs: list[int]] -> int {"),
            "{formatted}"
        );
        assert!(formatted.contains("    let s: int = 0;"), "{formatted}");
        assert!(formatted.contains("        s += x;"), "{formatted}");
        assert!(formatted.contains("let f = |v: int| v * 2;"), "{formatted}");
        assert_eq!(format_source(&formatted).unwrap(), formatted);
        // Semantyka bez zmian: ten sam wygenerowany Rust.
        assert_eq!(
            crate::compile_to_rust(messy).unwrap(),
            crate::compile_to_rust(&formatted).unwrap()
        );
    }

    #[test]
    fn formats_manifest_shape_dict_and_comments() {
        let src = "# komentarz\nmanifest{name=\"app\" version=\"0.1.0\" permissions=[fs_read]}\nmould Punkt{x:int;y:int;}\nfn main(){let d={\"a\":42};let p=Punkt(20,22);print(p.x+p.y+d[\"a\"]);} // koniec\n";
        let formatted = format_source(src).unwrap();
        assert!(
            formatted.starts_with("# komentarz\nmanifest {\n    name = \"app\"\n"),
            "{formatted}"
        );
        assert!(
            formatted.contains("    permissions = fs_read\n}"),
            "{formatted}"
        );
        assert!(
            formatted.contains("mould Punkt {\n    x: int;\n    y: int;\n}"),
            "{formatted}"
        );
        assert!(formatted.contains("let d = {\"a\": 42};"), "{formatted}");
        assert!(formatted.contains("// koniec"), "{formatted}");
        assert_eq!(format_source(&formatted).unwrap(), formatted);
    }

    #[test]
    fn preserves_shebang_and_rejects_invalid() {
        let src = "#!/usr/bin/env mouldc run\nlet i:int=0;while i<3{print(i);i+=1;}";
        let formatted = format_source(src).unwrap();
        assert!(
            formatted.starts_with("#!/usr/bin/env mouldc run\nlet i: int = 0;"),
            "{formatted}"
        );
        assert_eq!(format_source(&formatted).unwrap(), formatted);
        assert!(format_source("fn main( {").is_err());
        assert!(format_source("let x = ;").is_err());
    }

    #[test]
    fn examples_are_formatted() {
        for name in [
            "klasy",
            "ksztalt",
            "skrypt",
            "witaj",
            "generyki",
            "moduly/geo",
            "moduly/main",
        ] {
            let path = format!("{}/examples/{name}.mould", env!("CARGO_MANIFEST_DIR"));
            let source = std::fs::read_to_string(&path).unwrap();
            assert_eq!(
                format_source(&source).unwrap(),
                source,
                "{name} nie jest sformatowany"
            );
        }
    }
}

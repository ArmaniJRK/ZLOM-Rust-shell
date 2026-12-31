//! MOULD w Translations: frontend `.mould` -> IR (składnia nawiasów
//! kwadratowych, kształty `mould`, manifest i capability w źródle,
//! moduły plikowe `import`/`use`, generyki monomorfizowane przed IR)
//! oraz backend IR -> `.mould`. Parser i resolver współdzielone
//! z Programs/mould (ten sam kod; backend emituje formę
//! zmonomorfizowaną, np. `Pudelko__int`, bo IR nie niesie generyków).

use crate::ir::{Class, Expr, Field, Function, Item, Part, Program, Stmt, Type};
use crate::{Error, Language};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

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
                    // \u{XXXX}: znaki sterujące z emitterów innych
                    // języków (inaczej \u gubiło backslash).
                    if e == 'u' && i < b.len() && b[i] == '{' {
                        i += 1;
                        col += 1;
                        let start = i;
                        while i < b.len() && b[i].is_ascii_hexdigit() && i - start < 6 {
                            i += 1;
                            col += 1;
                        }
                        if i >= b.len() || b[i] != '}' || i == start {
                            return Err(format!("line {l}:{cc}: bad \\u escape"));
                        }
                        let hex: String = b[start..i].iter().collect();
                        i += 1;
                        col += 1;
                        let value = u32::from_str_radix(&hex, 16)
                            .map_err(|_| format!("line {l}:{cc}: bad \\u escape"))?;
                        s.push(
                            char::from_u32(value)
                                .ok_or_else(|| format!("line {l}:{cc}: bad \\u escape"))?,
                        );
                        continue;
                    }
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
    /// Załadowane moduły plikowe (ścieżki importu, np. `geo.punkt`),
    /// w kolejności ładowania, bez pliku głównego.
    pub modules: Vec<String>,
}

/// Deklaracja `import`/`use` na poziomie głównym pliku.
#[derive(Debug, Clone, PartialEq)]
pub struct Import {
    /// Ścieżka modułu, np. `["geo", "punkt"]` dla `import geo.punkt;`.
    pub path: Vec<String>,
    /// Nazwa przestrzeni nazw w tym pliku (`geo` albo alias z `as`).
    pub alias: String,
    /// Członkowie wniesieni bez kwalifikatora: (nazwa w module, alias).
    pub uses: Vec<(String, String)>,
    /// `use geo.*;` — wszyscy członkowie bez kwalifikatora.
    pub glob: bool,
    pub line: usize,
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
    imports: Vec<Import>,
    /// Nazwy generycznych funkcji/kształtów tego pliku (pre-scan)
    /// oraz wniesionych przez `use`/`use *` (drugi przebieg loadera).
    generic_fns: HashSet<String>,
    generic_classes: HashSet<String>,
    /// Aliasy przestrzeni nazw modułów z `import`/`use` (pre-scan).
    module_aliases: HashSet<String>,
    /// Szablony generyczne: nie trafiają do IR, monomorfizuje je resolver.
    template_fns: Vec<(Vec<String>, Function)>,
    template_classes: Vec<(Vec<String>, Class, bool)>,
    /// Zmienne lokalne z pre-scanu (let/var/for/parametry): `xs[0]`
    /// to indeksowanie, a nieznana nazwa z `[...]` to wywołanie
    /// (np. funkcja wniesiona przez `use geo.*;`).
    locals: HashSet<String>,
    /// Pola i metody klas/kształtów z pre-scanu: `p.wartosc[0]`
    /// to indeksowanie pola, `p.pokaz[]` wywołanie metody.
    known_fields: HashSet<String>,
    known_methods: HashSet<String>,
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
            "import",
            "use",
            "as",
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
        // Pre-scan zmiennych lokalnych, pól i metod.
        {
            let toks = &self.toks;
            let ident_at = |i: usize| match toks.get(i).map(|t| &t.tok) {
                Some(Tok::Ident(n)) => Some(n.clone()),
                _ => None,
            };
            let sym_at = |i: usize, sym: &str| matches!(toks.get(i).map(|t| &t.tok), Some(Tok::Sym(x)) if x == sym);
            let mut i = 0;
            while i < toks.len() {
                match ident_at(i).as_deref() {
                    Some("let" | "var") => {
                        let mut j = i + 1;
                        if ident_at(j).as_deref() == Some("mut") {
                            j += 1;
                        }
                        if let Some(name) = ident_at(j) {
                            self.locals.insert(name);
                        }
                    }
                    Some("for") => {
                        if let Some(name) = ident_at(i + 1) {
                            self.locals.insert(name);
                        }
                    }
                    Some("fn") => {
                        // Nazwa metody + parametry w nawiasach za nazwą.
                        if let Some(name) = ident_at(i + 1) {
                            self.known_methods.insert(name);
                        }
                        let mut j = i + 2;
                        // Pomiń [T, U] generyka, potem parametry [...].
                        for _ in 0..2 {
                            if sym_at(j, "[") || sym_at(j, "(") {
                                let mut depth = 0usize;
                                while j < toks.len() {
                                    if sym_at(j, "[") || sym_at(j, "(") {
                                        depth += 1;
                                    } else if sym_at(j, "]") || sym_at(j, ")") {
                                        depth -= 1;
                                        if depth == 0 {
                                            j += 1;
                                            break;
                                        }
                                    } else if depth == 1 {
                                        if let Some(name) = ident_at(j) {
                                            self.locals.insert(name);
                                        }
                                    }
                                    j += 1;
                                }
                            } else {
                                break;
                            }
                        }
                    }
                    Some("class" | "mould") => {
                        // Pola na głębokości 1 bloku klasy: nazwa : typ;
                        let mut j = i + 1;
                        while j < toks.len() && !sym_at(j, "{") {
                            j += 1;
                        }
                        let mut depth = 0usize;
                        while j < toks.len() {
                            if sym_at(j, "{") {
                                depth += 1;
                            } else if sym_at(j, "}") {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            } else if depth == 1 {
                                if let Some(name) = ident_at(j) {
                                    if sym_at(j + 1, ":")
                                        || sym_at(j + 1, ";")
                                        || sym_at(j + 1, "=")
                                    {
                                        self.known_fields.insert(name);
                                    }
                                }
                            }
                            j += 1;
                        }
                    }
                    _ => {}
                }
                // Przypisanie bez let na początku instrukcji: x = [...]
                if let Some(name) = ident_at(i) {
                    let prev_ok = i == 0
                        || matches!(
                            toks.get(i - 1).map(|t| &t.tok),
                            Some(Tok::Sym(x)) if x == ";" || x == "{" || x == "}"
                        );
                    if prev_ok && sym_at(i + 1, "=") {
                        self.locals.insert(name);
                    }
                }
                // Parametry domknięcia |a, b|
                if sym_at(i, "|") {
                    let mut j = i + 1;
                    while j < toks.len() && !sym_at(j, "|") {
                        if let Some(name) = ident_at(j) {
                            self.locals.insert(name);
                        }
                        j += 1;
                    }
                }
                i += 1;
            }
        }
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
        // Pre-scan generyków: fn f[T][...] / mould P[T] { ... } oraz
        // aliasów modułów z import/use (geo.Punkt[...] to wywołanie
        // kwalifikowane, nie dostęp do pola).
        for w in self.toks.windows(3) {
            let kw = match &w[0].tok {
                Tok::Ident(x) => x.as_str(),
                _ => continue,
            };
            if !matches!(kw, "fn" | "class" | "mould") {
                continue;
            }
            if let (Tok::Ident(name), Tok::Sym(open)) = (&w[1].tok, &w[2].tok) {
                if open == "[" {
                    // [T, U] a potem [ (fn) albo { (class/mould)
                    let start = self
                        .toks
                        .iter()
                        .position(|t| std::ptr::eq(t, &w[0]))
                        .unwrap_or(0);
                    let mut i = start + 3;
                    let mut ok = true;
                    loop {
                        match self.toks.get(i).map(|t| &t.tok) {
                            Some(Tok::Ident(_)) => i += 1,
                            _ => {
                                ok = false;
                                break;
                            }
                        }
                        match self.toks.get(i).map(|t| &t.tok) {
                            Some(Tok::Sym(x)) if x == "," => i += 1,
                            Some(Tok::Sym(x)) if x == "]" => {
                                i += 1;
                                break;
                            }
                            _ => {
                                ok = false;
                                break;
                            }
                        }
                    }
                    let after = self.toks.get(i).map(|t| &t.tok);
                    if ok
                        && ((kw == "fn"
                            && matches!(after, Some(Tok::Sym(x)) if x == "[" || x == "("))
                            || (kw != "fn" && matches!(after, Some(Tok::Sym(x)) if x == "{")))
                    {
                        if kw == "fn" {
                            self.generic_fns.insert(name.clone());
                        } else {
                            self.generic_classes.insert(name.clone());
                        }
                    }
                }
            }
        }
        for (idx, tok) in self.toks.iter().enumerate() {
            let kw = match &tok.tok {
                Tok::Ident(x) if x == "import" || x == "use" => x.clone(),
                _ => continue,
            };
            // Tylko deklaracje na początku linii logicznej: poprzedni
            // token to ; } albo początek pliku (import w środku
            // wyrażenia to błąd parsera, nie alias).
            let prev_ok =
                idx == 0 || matches!(&self.toks[idx - 1].tok, Tok::Sym(x) if x == ";" || x == "}");
            if !prev_ok {
                continue;
            }
            let mut i = idx + 1;
            let mut segments: Vec<String> = Vec::new();
            while let Some(Tok::Ident(seg)) = self.toks.get(i).map(|t| &t.tok) {
                segments.push(seg.clone());
                i += 1;
                if matches!(self.toks.get(i).map(|t| &t.tok), Some(Tok::Sym(x)) if x == ".")
                    && matches!(self.toks.get(i + 1).map(|t| &t.tok), Some(Tok::Ident(_)))
                {
                    i += 1;
                } else {
                    break;
                }
            }
            if segments.is_empty() {
                continue;
            }
            let mut alias = segments[0].clone();
            if kw == "import" {
                alias = segments.last().cloned().unwrap_or_default();
                if matches!(self.toks.get(i).map(|t| &t.tok), Some(Tok::Ident(x)) if x == "as") {
                    if let Some(Tok::Ident(a)) = self.toks.get(i + 1).map(|t| &t.tok) {
                        alias = a.clone();
                    }
                }
            } else if segments.len() > 1 {
                // use geo.Punkt; -> Punkt wywołalne bez kwalifikatora
                let member = segments.last().cloned().unwrap_or_default();
                let mut member_alias = member.clone();
                if matches!(self.toks.get(i).map(|t| &t.tok), Some(Tok::Ident(x)) if x == "as") {
                    if let Some(Tok::Ident(a)) = self.toks.get(i + 1).map(|t| &t.tok) {
                        member_alias = a.clone();
                    }
                }
                self.callables.insert(member_alias);
            }
            self.module_aliases.insert(alias);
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
            "list",
            "bool",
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
            } else if self.is_ident("import") || self.is_ident("use") {
                self.parse_import()?;
            } else if self.is_ident("fn") {
                let (f, type_params) = self.parse_fn(false)?;
                if type_params.is_empty() {
                    items.push(Item::Function(f));
                } else {
                    self.template_fns.push((type_params, f));
                }
            } else if self.is_ident("class") || self.is_ident("mould") {
                let (c, type_params, is_mould) = self.parse_class()?;
                if type_params.is_empty() {
                    items.push(Item::Class(c));
                } else {
                    self.template_classes.push((type_params, c, is_mould));
                }
            } else {
                items.push(Item::Stmt(self.parse_stmt()?));
            }
        }
        Ok(Program { items })
    }

    /// `import geo;` / `import geo.punkt as p;` /
    /// `use geo.Punkt;` / `use geo.{Punkt, suma as dodaj};` / `use geo.*;`
    /// Sam zapis deklaracji; ładowanie plików robi resolver modułów.
    fn parse_import(&mut self) -> Result<(), String> {
        let line = self.cur().line;
        let is_use = self.is_ident("use");
        self.bump(); // import | use
        let mut path = vec![self.ident()?];
        let mut uses: Vec<(String, String)> = Vec::new();
        let mut glob = false;
        loop {
            if !self.eat_sym(".") {
                break;
            }
            if self.eat_sym("*") {
                if !is_use {
                    return Err(self.err("import: '*' only in use, e.g. use geo.*;"));
                }
                glob = true;
                break;
            }
            if self.eat_sym("{") {
                if !is_use {
                    return Err(self.err("import: member list only in use, e.g. use geo.{Punkt};"));
                }
                loop {
                    let member = self.ident()?;
                    let alias = if self.eat_ident("as") {
                        self.ident()?
                    } else {
                        member.clone()
                    };
                    uses.push((member, alias));
                    if !self.eat_sym(",") {
                        break;
                    }
                }
                self.expect_sym("}")?;
                break;
            }
            let segment = self.ident()?;
            // use geo.Punkt: ostatni segment to członek, nie moduł,
            // chyba że dalej jest .{...} / .* (wtedy to ścieżka).
            let member_form = is_use && !matches!(&self.peek(0).tok, Tok::Sym(x) if x == ".");
            if member_form {
                let alias = if self.eat_ident("as") {
                    self.ident()?
                } else {
                    segment.clone()
                };
                uses.push((segment, alias));
                break;
            }
            path.push(segment);
        }
        let mut alias = if is_use {
            path[0].clone()
        } else {
            path.last().cloned().unwrap_or_default()
        };
        if !is_use && self.eat_ident("as") {
            alias = self.ident()?;
        }
        self.semi();
        self.imports.push(Import {
            path,
            alias,
            uses,
            glob,
            line,
        });
        Ok(())
    }

    /// Parametry typu po nazwie definicji: `[T, U]`, gdy dalej jest
    /// `[` parametrów funkcji albo `{` ciała klasy/kształtu.
    /// Zwraca pustą listę, gdy nawias to parametry/ciało, nie generyki.
    fn type_params(&mut self, class_like: bool) -> Result<Vec<String>, String> {
        if !self.is_sym("[") {
            return Ok(Vec::new());
        }
        // Skanuj [Ident (, Ident)*] i token po nim bez konsumowania.
        let mut i = self.pos + 1;
        let mut names: Vec<String> = Vec::new();
        loop {
            match self.toks.get(i).map(|t| &t.tok) {
                Some(Tok::Ident(n)) => {
                    names.push(n.clone());
                    i += 1;
                }
                _ => return Ok(Vec::new()),
            }
            match self.toks.get(i).map(|t| &t.tok) {
                Some(Tok::Sym(x)) if x == "," => i += 1,
                Some(Tok::Sym(x)) if x == "]" => {
                    i += 1;
                    break;
                }
                _ => return Ok(Vec::new()),
            }
        }
        let after = self.toks.get(i).map(|t| &t.tok);
        let generic = if class_like {
            matches!(after, Some(Tok::Sym(x)) if x == "{")
        } else {
            matches!(after, Some(Tok::Sym(x)) if x == "[" || x == "(")
        };
        if !generic {
            return Ok(Vec::new());
        }
        let mut seen: HashSet<&str> = HashSet::new();
        for name in &names {
            if !seen.insert(name.as_str()) {
                return Err(self.err(&format!("duplicate type parameter '{name}'")));
            }
            if matches!(
                name.as_str(),
                "int" | "float" | "bool" | "string" | "str" | "void" | "list" | "dict" | "map"
            ) {
                return Err(self.err(&format!("type parameter '{name}' shadows a builtin type")));
            }
        }
        self.pos = i;
        Ok(names)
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
        let mut name = self.ident()?;
        // Typ kwalifikowany modułem: geo.Punkt, geo.Pudelko[int].
        while self.is_sym(".") && matches!(&self.peek(1).tok, Tok::Ident(_)) {
            self.bump();
            name = format!("{name}.{}", self.ident()?);
        }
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
            _ => {
                // Generyczny typ użytkownika: Pudelko[int],
                // Para[int, string], zagnieżdżone list[Pudelko[int]].
                // Kodowane w Named jako "Pudelko[int]"; resolver
                // monomorfizuje do Pudelko__int przed IR.
                if self.eat_sym("[") {
                    let mut args = vec![self.parse_type()?];
                    while self.eat_sym(",") {
                        args.push(self.parse_type()?);
                    }
                    self.expect_sym("]")?;
                    let rendered: Vec<String> = args.iter().map(type_string).collect();
                    Type::Named(format!("{name}[{}]", rendered.join(",")))
                } else {
                    Type::Named(name)
                }
            }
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
    fn parse_fn(&mut self, is_static: bool) -> Result<(Function, Vec<String>), String> {
        self.bump(); // fn
        let name = self.ident()?;
        let type_params = self.type_params(false)?;
        let params = self.params()?;
        let ret = if self.eat_sym("->") {
            Some(self.parse_type()?)
        } else {
            None
        };
        let body = self.block()?;
        let mut f = Function::new(name, params, ret, body);
        f.is_static = is_static;
        Ok((f, type_params))
    }
    fn parse_class(&mut self) -> Result<(Class, Vec<String>, bool), String> {
        let is_mould = self.is_ident("mould");
        self.bump(); // class | mould
        let name = self.ident()?;
        let type_params = self.type_params(true)?;
        self.expect_sym("{")?;
        let (mut fields, mut ctor, mut methods) = (Vec::new(), None, Vec::new());
        while !self.eat_sym("}") {
            self.semi();
            if self.is_sym("}") {
                continue;
            }
            let is_static = self.eat_ident("static");
            if self.is_ident("fn") {
                let (f, method_type_params) = self.parse_fn(is_static)?;
                if !method_type_params.is_empty() {
                    return Err(self.err(
                        "generic methods are not supported yet: use a generic mould/class                          or a generic free function",
                    ));
                }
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
            if type_params.is_empty() {
                self.shape_fields.insert(
                    name.clone(),
                    fields
                        .iter()
                        .map(|f| (f.name.clone(), f.ty.clone()))
                        .collect(),
                );
            }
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
        Ok((
            Class {
                name,
                fields,
                ctor,
                methods,
            },
            type_params,
            is_mould,
        ))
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
        if self.is_ident("import") || self.is_ident("use") {
            return Err(self.err("import/use is only allowed at the top level of a file"));
        }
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
    /// Spekulacyjne `[typ, ...]` jawnych argumentów typu, gdy po `]`
    /// jest wywołanie `[`/`(` albo `.metoda` statyczna. Przy porażce
    /// cofa pozycję (to zwykłe wywołanie/indeksowanie).
    fn try_type_args(&mut self, require_type_like: bool) -> Option<Vec<Type>> {
        let saved = self.pos;
        let attempt = (|| -> Result<Vec<Type>, String> {
            self.expect_sym("[")?;
            let mut args = vec![self.parse_type()?];
            while self.eat_sym(",") {
                args.push(self.parse_type()?);
            }
            self.expect_sym("]")?;
            if !(self.is_sym("[") || self.is_sym("(") || self.is_sym(".")) {
                return Err("not type arguments".into());
            }
            Ok(args)
        })();
        match attempt {
            Ok(args) if !require_type_like || args.first().is_some_and(type_like) => Some(args),
            _ => {
                self.pos = saved;
                None
            }
        }
    }

    /// Wyrażenie kwalifikowane modułem: `geo.suma[1, 2]`,
    /// `geo.Punkt[1, 2]`, `geo.Pudelko[int][42]`, `geo.KONST`,
    /// `geo.Mat.podwoj[21]`. Kodowane w nazwie Call/Var z kropką;
    /// resolver zamienia na nazwę z prefiksem przestrzeni nazw.
    fn expr_qualified(&mut self, alias: String) -> Result<Expr, String> {
        self.expect_sym(".")?;
        let member = self.ident()?;
        if self.is_sym("[") {
            if let Some(targs) = self.try_type_args(true) {
                let rendered: Vec<String> = targs.iter().map(type_string).collect();
                let base = format!("{alias}.{member}[{}]", rendered.join(","));
                if self.eat_sym(".") {
                    let method = self.ident()?;
                    let args = self.args()?;
                    return Ok(Expr::Call(format!("{base}.{method}"), args));
                }
                let args = self.args()?;
                return Ok(Expr::Call(base, args));
            }
        }
        if self.eat_sym(".") {
            let method = self.ident()?;
            if self.is_open_bracket() {
                let args = self.args()?;
                return Ok(Expr::Call(format!("{alias}.{member}.{method}"), args));
            }
            return Ok(Expr::Var(format!("{alias}.{member}.{method}")));
        }
        if self.is_open_bracket() {
            let args = self.args()?;
            return Ok(Expr::Call(format!("{alias}.{member}"), args));
        }
        Ok(Expr::Var(format!("{alias}.{member}")))
    }

    fn expr_postfix(&mut self) -> Result<Expr, String> {
        let mut e = self.expr_primary()?;
        // Kwalifikator modułu: geo.czlonek...
        if let Expr::Var(name) = &e {
            if self.module_aliases.contains(name) && self.is_sym(".") {
                e = self.expr_qualified(name.clone())?;
            }
        }
        // Jawne argumenty typu znanego generyka: ident[int][42],
        // Pudelko[int][42], Pudelko[int].make[42].
        if let Expr::Var(name) = &e {
            let is_generic_fn = self.generic_fns.contains(name);
            let is_generic_class = self.generic_classes.contains(name);
            if (is_generic_fn || is_generic_class) && self.is_sym("[") {
                if let Some(targs) = self.try_type_args(false) {
                    let rendered: Vec<String> = targs.iter().map(type_string).collect();
                    let base = format!("{name}[{}]", rendered.join(","));
                    if self.eat_sym(".") {
                        let method = self.ident()?;
                        let args = self.args()?;
                        e = Expr::Call(format!("{base}.{method}"), args);
                    } else {
                        let args = self.args()?;
                        e = if is_generic_class {
                            Expr::New(base, args)
                        } else {
                            Expr::Call(base, args)
                        };
                    }
                }
            }
        }
        let mut chain = 0usize;
        loop {
            chain += 1;
            if chain > 128 {
                return Err(self.err("expression chain too long"));
            }
            if self.eat_sym(".") {
                let name = self.ident()?;
                // p.wartosc[0]: pole znane z klasy/kształtu i nie
                // metoda -> indeksowanie pola, nie wywołanie.
                let field_index = self.is_sym("[")
                    && self.known_fields.contains(&name)
                    && !self.known_methods.contains(&name);
                if self.is_open_bracket() && !field_index {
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
                && matches!(&e, Expr::Var(name)
                    if self.callables.contains(name) || !self.locals.contains(name))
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

/// Kanoniczny zapis typu w kodowaniu Named: `int`, `list[int]`,
/// `Pudelko[int]`, `geo.Punkt`, `dict[string,int]`.
fn type_string(ty: &Type) -> String {
    match ty {
        Type::Int => "int".into(),
        Type::Float => "float".into(),
        Type::Str => "string".into(),
        Type::Bool => "bool".into(),
        Type::Void => "void".into(),
        Type::List(e) => format!("list[{}]", type_string(e)),
        Type::Dict(k, v) => format!("dict[{},{}]", type_string(k), type_string(v)),
        Type::Named(n) => n.clone(),
        Type::Func(_, _) | Type::Unknown => "int".into(),
    }
}

/// Czy typ wygląda jak typ (a nie zmienna) przy spekulacyjnym
/// parsowaniu jawnych argumentów typu dla członka modułu.
fn type_like(ty: &Type) -> bool {
    match ty {
        Type::Named(n) => {
            n.contains('.')
                || n.contains('[')
                || n.chars().next().is_some_and(|c| c.is_ascii_uppercase())
        }
        _ => true,
    }
}

/// Parsuje źródło MOULD do IR Translations (generyki monomorfizowane;
/// `import` wymaga pliku/modułów — patrz `parse_file_with_info`).
#[allow(dead_code)]
pub fn parse(source: &str) -> Result<Program, String> {
    Ok(parse_with_info(source)?.0)
}

/// Parsowanie samej składni jednego pliku, bez ładowania modułów
/// i monomorfizacji (formatter i podpowiedzi działają też na plikach
/// z `import` i szablonami generycznymi). Zwraca program bez
/// szablonów, informacje źródła, pola kształtów, importy oraz nazwy
/// szablonów generycznych.
pub(crate) type UnresolvedUnit = (
    Program,
    SourceInfo,
    ShapeFields,
    Vec<Import>,
    Vec<String>,
    Vec<String>,
);

#[allow(dead_code)]
pub(crate) fn parse_unresolved(source: &str) -> Result<UnresolvedUnit, String> {
    let unit = parse_unit(source, &ExtraNames::default())?;
    Ok((
        unit.program,
        unit.info,
        unit.shape_fields,
        unit.imports,
        unit.template_fns
            .iter()
            .map(|(_, f)| f.name.clone())
            .collect(),
        unit.template_classes
            .iter()
            .map(|(_, c, _)| c.name.clone())
            .collect(),
    ))
}

/// Parsuje źródło i zwraca też manifest/capability/kształty mould.
/// Pola kształtu mould: nazwa i opcjonalny typ, w kolejności deklaracji.
pub type ShapeFields = HashMap<String, Vec<(String, Option<Type>)>>;

// ---------------------------------------------------------------------
// Moduły plikowe i generyki: resolver przed IR.
//
// Parser koduje nazwy kwalifikowane i jawne argumenty typu w nazwach
// Call/New/Named ("geo.suma", "ident[int]", "Pudelko[int]",
// "geo.Mat.podwoj"). Resolver ładuje moduły, nadaje prefiksy
// przestrzeni nazw (geo__suma), sprawdza typy wywołań/konstrukcji
// i monomorfizuje szablony generyczne (ident__int, Pudelko__int).
// Wynik to zwykły Program IR bez modułów i generyków.
// ---------------------------------------------------------------------

/// Jeden sparsowany plik (główny albo moduł), przed rozwiązaniem nazw.
struct Unit {
    program: Program,
    info: SourceInfo,
    shape_fields: ShapeFields,
    imports: Vec<Import>,
    template_fns: Vec<(Vec<String>, Function)>,
    template_classes: Vec<(Vec<String>, Class, bool)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ExportKind {
    Fn,
    Class,
    GenericFn,
    GenericClass,
    Const,
}

impl Unit {
    fn exports(&self) -> Vec<(String, ExportKind)> {
        let mut out = Vec::new();
        for item in &self.program.items {
            match item {
                Item::Function(f) => out.push((f.name.clone(), ExportKind::Fn)),
                Item::Class(c) => out.push((c.name.clone(), ExportKind::Class)),
                Item::Stmt(Stmt::Let { name, .. }) => out.push((name.clone(), ExportKind::Const)),
                Item::Stmt(_) => {}
            }
        }
        for (_, f) in &self.template_fns {
            out.push((f.name.clone(), ExportKind::GenericFn));
        }
        for (_, c, _) in &self.template_classes {
            out.push((c.name.clone(), ExportKind::GenericClass));
        }
        out
    }
}

/// Nazwy wniesione z zależności (`use`/`use *`), znane dopiero po
/// załadowaniu modułów; loader parsuje plik drugi raz z tymi nazwami,
/// żeby `suma[1]` po `use geo.*;` było wywołaniem, nie indeksowaniem.
#[derive(Default)]
struct ExtraNames {
    callables: HashSet<String>,
    classes: HashSet<String>,
    generic_fns: HashSet<String>,
    generic_classes: HashSet<String>,
}

fn parse_unit(source: &str, extra: &ExtraNames) -> Result<Unit, String> {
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
        classes: extra.classes.clone(),
        callables: extra.callables.clone(),
        depth: 0,
        expr_depth: 0,
        info: SourceInfo::default(),
        shape_fields: HashMap::new(),
        imports: Vec::new(),
        generic_fns: extra.generic_fns.clone(),
        generic_classes: extra.generic_classes.clone(),
        module_aliases: HashSet::new(),
        template_fns: Vec::new(),
        template_classes: Vec::new(),
        locals: HashSet::new(),
        known_fields: HashSet::new(),
        known_methods: HashSet::new(),
    };
    let program = parser.parse_program()?;
    Ok(Unit {
        program,
        info: parser.info,
        shape_fields: parser.shape_fields,
        imports: parser.imports,
        template_fns: parser.template_fns,
        template_classes: parser.template_classes,
    })
}

/// Źródło modułów: brak (sam string), katalog pliku głównego albo
/// mapa w pamięci (nazwa "geo.punkt" -> źródło), np. dla testów/API.
enum ModuleLoader<'a> {
    None,
    Dir(PathBuf),
    Memory(&'a [(String, String)]),
}

struct LoadedUnit {
    unit: Option<Unit>,
    prefix: String,
    display: String,
    /// alias przestrzeni nazw -> indeks jednostki zależności.
    deps: HashMap<String, usize>,
    is_entry: bool,
}

struct LoaderState<'a> {
    loader: ModuleLoader<'a>,
    units: Vec<LoadedUnit>,
    by_key: HashMap<String, usize>,
    stack: Vec<String>,
    prefixes: HashMap<String, String>,
    completion: Vec<usize>,
    total_source_bytes: usize,
}

/// Limity ładowania modułów: długi łańcuch importów przepełniał
/// stos rekurencji loadera, a setki modułów po 2 MiB zjadały pamięć.
const MAX_MODULES: usize = 256;
const MAX_MODULE_DEPTH: usize = 32;
const MAX_TOTAL_SOURCE_BYTES: usize = 16 * 1024 * 1024;

/// Odczyt pliku źródłowego z limitem 2 MiB i wymogiem zwykłego
/// pliku (FIFO nie zawiesi kompilatora, duży plik nie wejdzie
/// w całości do pamięci przed sprawdzeniem limitu parsera).
fn read_bounded_source(path: &Path) -> Result<String, String> {
    use std::io::Read as _;
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("{}: nie jest zwykłym plikiem", path.display()));
    }
    if meta.len() > 2 * 1024 * 1024 {
        return Err(format!("{}: źródło za duże (limit 2 MiB)", path.display()));
    }
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut text = String::new();
    file.take(2 * 1024 * 1024 + 1)
        .read_to_string(&mut text)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if text.len() > 2 * 1024 * 1024 {
        return Err(format!("{}: źródło za duże (limit 2 MiB)", path.display()));
    }
    Ok(text)
}

impl<'a> LoaderState<'a> {
    fn prefix_for(&mut self, key: &str, segments: &[String]) -> String {
        if segments.is_empty() {
            return String::new();
        }
        let base = format!("{}__", segments.join("__"));
        let mut candidate = base.clone();
        let mut n = 2;
        while let Some(owner) = self.prefixes.get(&candidate) {
            if owner == key {
                break;
            }
            candidate = format!("{base}{n}__");
            n += 1;
        }
        self.prefixes.insert(candidate.clone(), key.to_string());
        candidate
    }

    /// Ładuje jednostkę i jej zależności (rekurencyjnie, z wykrywaniem
    /// cykli i deduplikacją tego samego pliku modułu).
    #[allow(clippy::too_many_arguments)]
    fn load(
        &mut self,
        key: String,
        display: String,
        source: String,
        segments: &[String],
        base_dir: Option<PathBuf>,
        memory_path: Vec<String>,
        is_entry: bool,
    ) -> Result<usize, String> {
        if let Some(&idx) = self.by_key.get(&key) {
            if self.stack.contains(&key) {
                let mut cycle = self.stack.clone();
                cycle.push(display);
                return Err(format!("module cycle: {}", cycle.join(" -> ")));
            }
            return Ok(idx);
        }
        if self.units.len() >= MAX_MODULES {
            return Err(format!("too many modules (limit {MAX_MODULES})"));
        }
        if self.stack.len() >= MAX_MODULE_DEPTH {
            return Err(format!(
                "module import chain too deep (limit {MAX_MODULE_DEPTH})"
            ));
        }
        self.total_source_bytes = self.total_source_bytes.saturating_add(source.len());
        if self.total_source_bytes > MAX_TOTAL_SOURCE_BYTES {
            return Err("total module source too large (limit 16 MiB)".into());
        }
        let prefix = self.prefix_for(&key, segments);
        let idx = self.units.len();
        self.by_key.insert(key.clone(), idx);
        self.units.push(LoadedUnit {
            unit: None,
            prefix,
            display: display.clone(),
            deps: HashMap::new(),
            is_entry,
        });
        self.stack.push(key.clone());
        let result = (|| -> Result<Unit, String> {
            let first = parse_unit(&source, &ExtraNames::default())
                .map_err(|e| format!("{display}: {e}"))?;
            let mut deps: HashMap<String, usize> = HashMap::new();
            for import in &first.imports {
                let dep = self.load_import(import, &base_dir, &memory_path, &display)?;
                if let Some(&prev) = deps.get(&import.alias) {
                    if prev != dep {
                        return Err(format!(
                            "{display}: line {}: module alias '{}' is already used for another module",
                            import.line, import.alias
                        ));
                    }
                }
                deps.insert(import.alias.clone(), dep);
            }
            self.units[idx].deps = deps;
            // Drugi przebieg z nazwami z use/use *.
            let extra = self.extra_names(&first, idx)?;
            if extra.callables.is_empty()
                && extra.classes.is_empty()
                && extra.generic_fns.is_empty()
                && extra.generic_classes.is_empty()
            {
                Ok(first)
            } else {
                parse_unit(&source, &extra).map_err(|e| format!("{display}: {e}"))
            }
        })();
        self.stack.retain(|k| k != &key);
        let unit = result?;
        self.units[idx].unit = Some(unit);
        self.completion.push(idx);
        Ok(idx)
    }

    fn extra_names(&self, unit: &Unit, idx: usize) -> Result<ExtraNames, String> {
        let mut extra = ExtraNames::default();
        for import in &unit.imports {
            let Some(&dep) = self.units[idx].deps.get(&import.alias) else {
                continue;
            };
            let Some(dep_unit) = &self.units[dep].unit else {
                continue;
            };
            let exports: HashMap<String, ExportKind> = dep_unit.exports().into_iter().collect();
            let add = |name: &str, kind: ExportKind, extra: &mut ExtraNames| match kind {
                ExportKind::Fn => {
                    extra.callables.insert(name.to_string());
                }
                ExportKind::Class => {
                    extra.callables.insert(name.to_string());
                    extra.classes.insert(name.to_string());
                }
                ExportKind::GenericFn => {
                    extra.callables.insert(name.to_string());
                    extra.generic_fns.insert(name.to_string());
                }
                ExportKind::GenericClass => {
                    extra.callables.insert(name.to_string());
                    extra.classes.insert(name.to_string());
                    extra.generic_classes.insert(name.to_string());
                }
                ExportKind::Const => {}
            };
            if import.glob {
                for (name, kind) in &exports {
                    add(name, *kind, &mut extra);
                }
            }
            for (member, alias) in &import.uses {
                if let Some(kind) = exports.get(member) {
                    add(alias, *kind, &mut extra);
                }
            }
        }
        Ok(extra)
    }

    fn load_import(
        &mut self,
        import: &Import,
        from_base: &Option<PathBuf>,
        from_memory: &[String],
        from_display: &str,
    ) -> Result<usize, String> {
        let display = import.path.join(".");
        match &self.loader {
            ModuleLoader::None => Err(format!(
                "module '{display}' requires file-based compilation \
                 (mouldc with a file, parse_file_with_info, or in-memory modules); \
                 a bare source string has no directory to resolve it from"
            )),
            ModuleLoader::Dir(root) => {
                let root = root.clone();
                let base = from_base.clone().unwrap_or_else(|| root.clone());
                let mut candidate = base.clone();
                for segment in &import.path {
                    candidate.push(segment);
                }
                let file = candidate.with_extension("mould");
                let mod_file = candidate.join("mod.mould");
                let chosen = if file.is_file() {
                    file
                } else if mod_file.is_file() {
                    mod_file
                } else {
                    return Err(format!(
                        "{from_display}: line {}: module '{display}' not found \
                         (looked for {} and {})",
                        import.line,
                        file.display(),
                        mod_file.display()
                    ));
                };
                // Moduł musi leżeć w drzewie katalogu pliku głównego:
                // symlink na zewnątrz nie wyciąga kodu spoza projektu.
                let canonical = chosen
                    .canonicalize()
                    .map_err(|e| format!("{}: {e}", chosen.display()))?;
                let root_canonical = root.canonicalize().unwrap_or(root);
                if !canonical.starts_with(&root_canonical) {
                    return Err(format!(
                        "module '{display}' resolves outside the project directory: {}",
                        canonical.display()
                    ));
                }
                let source = read_bounded_source(&canonical)?;
                let key = format!("file:{}", canonical.display());
                let dir = canonical.parent().map(|p| p.to_path_buf());
                self.load(key, display, source, &import.path, dir, Vec::new(), false)
            }
            ModuleLoader::Memory(modules) => {
                // Klonujemy tylko znalezione źródło, nie cały zestaw
                // modułów przy każdym imporcie (było O(n^2) pamięci).
                let modules: &[(String, String)] = modules;
                let normalize = |name: &str| -> Vec<String> {
                    name.trim_end_matches(".mould")
                        .split(['.', '/'])
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string())
                        .collect()
                };
                // Najpierw względnie do modułu importującego
                // (geo.punkt + import util -> geo.util), potem z korzenia.
                let mut candidates: Vec<Vec<String>> = Vec::new();
                if from_memory.len() > 1 {
                    let mut rel = from_memory[..from_memory.len() - 1].to_vec();
                    rel.extend(import.path.iter().cloned());
                    candidates.push(rel);
                }
                candidates.push(import.path.clone());
                for candidate in &candidates {
                    if let Some((_, source)) = modules
                        .iter()
                        .find(|(name, _)| normalize(name) == *candidate)
                    {
                        let source = source.clone();
                        let key = format!("memory:{}", candidate.join("."));
                        return self.load(
                            key,
                            candidate.join("."),
                            source,
                            candidate,
                            None,
                            candidate.clone(),
                            false,
                        );
                    }
                }
                Err(format!(
                    "{from_display}: line {}: module '{display}' not found in in-memory modules",
                    import.line
                ))
            }
        }
    }
}

/// Kontekst nazw jednego pliku: prefiks, aliasy modułów, `use`, `use *`.
#[derive(Clone, Default)]
struct Ctx {
    prefix: String,
    /// alias -> (prefiks modułu, członkowie modułu)
    deps: HashMap<String, (String, HashSet<String>)>,
    /// alias z use -> pełna nazwa z prefiksem
    use_map: HashMap<String, String>,
    /// członek z use * -> pełna nazwa z prefiksem
    glob: HashMap<String, String>,
    glob_ambiguous: HashSet<String>,
    /// nazwy zdefiniowane w tym pliku
    locals: HashSet<String>,
    /// stałe modułowe tego pliku (let na poziomie głównym modułu)
    consts: HashSet<String>,
}

impl Ctx {
    fn resolve_unqualified(&self, name: &str) -> Result<Option<String>, String> {
        if self.locals.contains(name) {
            return Ok(Some(format!("{}{name}", self.prefix)));
        }
        if let Some(full) = self.use_map.get(name) {
            return Ok(Some(full.clone()));
        }
        if self.glob_ambiguous.contains(name) {
            return Err(format!(
                "ambiguous name '{name}': brought in by more than one use *; qualify it"
            ));
        }
        Ok(self.glob.get(name).cloned())
    }

    fn resolve_qualified(&self, alias: &str, member: &str) -> Result<String, String> {
        let Some((prefix, members)) = self.deps.get(alias) else {
            return Err(format!("unknown module alias '{alias}'"));
        };
        if !members.contains(member) {
            return Err(format!("module '{alias}' has no member '{member}'"));
        }
        Ok(format!("{prefix}{member}"))
    }
}

const BUILTIN_FNS: &[&str] = &[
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
    "list",
    "bool",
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

/// Dzieli po przecinkach najwyższego poziomu (poza `[...]`).
fn split_top_level(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut current = String::new();
    for c in text.chars() {
        match c {
            '[' => {
                depth += 1;
                current.push(c);
            }
            ']' => {
                depth = depth.saturating_sub(1);
                current.push(c);
            }
            ',' if depth == 0 => {
                out.push(current.trim().to_string());
                current = String::new();
            }
            _ => current.push(c),
        }
    }
    if !current.trim().is_empty() {
        out.push(current.trim().to_string());
    }
    out
}

/// Dekoduje zakodowany typ: `int`, `list[int]`, `Pudelko[int]`, `geo.Punkt`.
fn decode_type(text: &str) -> Result<Type, String> {
    let text = text.trim();
    Ok(match text {
        "int" | "i64" => Type::Int,
        "float" | "f64" => Type::Float,
        "bool" => Type::Bool,
        "string" | "str" => Type::Str,
        "void" | "unit" => Type::Void,
        _ => {
            if let Some(inner) = text.strip_prefix("list[").and_then(|t| t.strip_suffix(']')) {
                Type::list_of(decode_type(inner)?)
            } else if let Some(inner) = text.strip_prefix("dict[").and_then(|t| t.strip_suffix(']'))
            {
                let parts = split_top_level(inner);
                if parts.len() != 2 {
                    return Err(format!("invalid dict type '{text}'"));
                }
                Type::Dict(
                    Box::new(decode_type(&parts[0])?),
                    Box::new(decode_type(&parts[1])?),
                )
            } else {
                Type::Named(text.to_string())
            }
        }
    })
}

/// Rozkłada zakodowaną nazwę: baza, jawne argumenty typu, metoda statyczna.
/// `ident[int]`, `geo.Pudelko[int]`, `Pudelko[int].make`, `geo.Mat.podwoj`.
type DecodedName = (String, Option<Vec<Type>>, Option<String>);

fn decode_name(name: &str) -> Result<DecodedName, String> {
    if let Some(open) = name.find('[') {
        let base = &name[..open];
        let rest = &name[open + 1..];
        let mut depth = 1usize;
        let mut close = None;
        for (i, c) in rest.char_indices() {
            match c {
                '[' => depth += 1,
                ']' => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(i);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(close) = close else {
            return Err(format!("invalid generic name '{name}'"));
        };
        let targs = split_top_level(&rest[..close])
            .iter()
            .map(|t| decode_type(t))
            .collect::<Result<Vec<_>, _>>()?;
        let tail = &rest[close + 1..];
        let method = if tail.is_empty() {
            None
        } else if let Some(m) = tail.strip_prefix('.') {
            Some(m.to_string())
        } else {
            return Err(format!("invalid generic name '{name}'"));
        };
        return Ok((base.to_string(), Some(targs), method));
    }
    let parts: Vec<&str> = name.split('.').collect();
    if parts.len() == 3 {
        Ok((
            format!("{}.{}", parts[0], parts[1]),
            None,
            Some(parts[2].to_string()),
        ))
    } else {
        Ok((name.to_string(), None, None))
    }
}

/// Podstawienie parametrów typu w typie (w tym w zakodowanych
/// argumentach: `Pudelko[T]` -> `Pudelko[int]`).
fn subst_type(ty: &Type, subst: &HashMap<String, Type>) -> Type {
    match ty {
        Type::Named(name) => {
            if let Some(concrete) = subst.get(name) {
                return concrete.clone();
            }
            if let Ok((base, Some(targs), None)) = decode_name(name) {
                let rendered: Vec<String> = targs
                    .iter()
                    .map(|t| type_string(&subst_type(t, subst)))
                    .collect();
                return Type::Named(format!("{base}[{}]", rendered.join(",")));
            }
            ty.clone()
        }
        Type::List(e) => Type::list_of(subst_type(e, subst)),
        Type::Dict(k, v) => Type::Dict(
            Box::new(subst_type(k, subst)),
            Box::new(subst_type(v, subst)),
        ),
        Type::Func(params, ret) => Type::Func(
            params.iter().map(|t| subst_type(t, subst)).collect(),
            Box::new(subst_type(ret, subst)),
        ),
        _ => ty.clone(),
    }
}

fn type_display(ty: &Type) -> String {
    type_string(ty)
}

/// Zgodność typów przy sprawdzaniu: równe, int -> float,
/// list/dict elementowo, Unknown/Func nie blokują (sprawdzi rustc).
fn types_compatible(expected: &Type, actual: &Type) -> bool {
    match (expected, actual) {
        (Type::Unknown, _) | (_, Type::Unknown) => true,
        (Type::Func(..), _) | (_, Type::Func(..)) => true,
        (Type::Float, Type::Int) => true,
        (Type::List(a), Type::List(b)) => types_compatible(a, b),
        (Type::Dict(a1, a2), Type::Dict(b1, b2)) => {
            types_compatible(a1, b1) && types_compatible(a2, b2)
        }
        _ => expected == actual,
    }
}

fn mono_suffix(targs: &[Type]) -> String {
    fn mangle(ty: &Type) -> String {
        match ty {
            Type::List(e) => format!("list_{}", mangle(e)),
            Type::Dict(k, v) => format!("dict_{}_{}", mangle(k), mangle(v)),
            Type::Named(n) => n
                .chars()
                .map(|c| {
                    if c.is_alphanumeric() || c == '_' {
                        c
                    } else {
                        '_'
                    }
                })
                .collect(),
            other => type_string(other),
        }
    }
    targs.iter().map(mangle).collect::<Vec<_>>().join("_")
}

enum Instance {
    Fn(String, Vec<Type>, String),
    Class(String, Vec<Type>, String),
}

/// Kontekst przepisywania ciała: nazwy pliku, typ zwracany,
/// typ self i podstawienie parametrów typu szablonu.
#[derive(Clone)]
struct BodyCtx {
    ctx: Ctx,
    ret: Option<Type>,
    subst: HashMap<String, Type>,
}

struct Resolver {
    fns: HashMap<String, Function>,
    classes: HashMap<String, Class>,
    shapes: HashSet<String>,
    shape_fields: ShapeFields,
    shape_order: Vec<String>,
    gen_fns: HashMap<String, (Vec<String>, Function, Ctx)>,
    gen_classes: HashMap<String, (Vec<String>, Class, bool, Ctx)>,
    consts: HashSet<String>,
    mono_info: HashMap<String, (String, Vec<Type>)>,
    mono_order: Vec<String>,
    instances: HashSet<String>,
    /// Łączny rozmiar monomorfizowanych szablonów (przybliżenie):
    /// 512 instancji dużego szablonu to setki MB IR/wyjścia.
    mono_bytes: usize,
    queue: VecDeque<Instance>,
}

impl Resolver {
    fn new() -> Self {
        Resolver {
            fns: HashMap::new(),
            classes: HashMap::new(),
            shapes: HashSet::new(),
            shape_fields: HashMap::new(),
            shape_order: Vec::new(),
            gen_fns: HashMap::new(),
            gen_classes: HashMap::new(),
            consts: HashSet::new(),
            mono_info: HashMap::new(),
            mono_order: Vec::new(),
            instances: HashSet::new(),
            mono_bytes: 0,
            queue: VecDeque::new(),
        }
    }

    /// Rozwiązuje bazę nazwy (bez argumentów typu) na pełną nazwę
    /// z prefiksem; None = nazwa nieznana w tym pliku.
    fn resolve_base(&self, ctx: &Ctx, base: &str) -> Result<Option<String>, String> {
        if let Some((alias, member)) = base.split_once('.') {
            if ctx.deps.contains_key(alias) {
                return Ok(Some(ctx.resolve_qualified(alias, member)?));
            }
            return Err(format!("unknown module alias '{alias}'"));
        }
        ctx.resolve_unqualified(base)
    }

    fn validate_type(&self, ty: &Type, ctx: &Ctx, tparams: &[String]) -> Result<(), String> {
        match ty {
            Type::List(e) => self.validate_type(e, ctx, tparams),
            Type::Dict(k, v) => {
                self.validate_type(k, ctx, tparams)?;
                self.validate_type(v, ctx, tparams)
            }
            Type::Func(params, ret) => {
                for p in params {
                    self.validate_type(p, ctx, tparams)?;
                }
                self.validate_type(ret, ctx, tparams)
            }
            Type::Named(name) => {
                if tparams.iter().any(|t| t == name) {
                    return Ok(());
                }
                let (base, targs, _) = decode_name(name)?;
                let Some(full) = self.resolve_base(ctx, &base)? else {
                    return Err(format!("unknown type '{base}'"));
                };
                match targs {
                    Some(targs) => {
                        let Some((params, _, _, _)) = self.gen_classes.get(&full) else {
                            return Err(format!("type '{base}' is not generic"));
                        };
                        if params.len() != targs.len() {
                            return Err(format!(
                                "generic type '{base}' takes {} type arguments, got {}",
                                params.len(),
                                targs.len()
                            ));
                        }
                        for t in &targs {
                            self.validate_type(t, ctx, tparams)?;
                        }
                        Ok(())
                    }
                    None => {
                        if self.gen_classes.contains_key(&full) {
                            let params = &self.gen_classes[&full].0;
                            return Err(format!(
                                "generic type '{base}' needs type arguments, e.g. {base}[{}]",
                                params.join(", ")
                            ));
                        }
                        if self.classes.contains_key(&full) {
                            Ok(())
                        } else {
                            Err(format!("unknown type '{base}'"))
                        }
                    }
                }
            }
            _ => Ok(()),
        }
    }

    /// Typ po podstawieniu parametrów szablonu -> typ IR; generyczny
    /// typ użytkownika jest monomorfizowany do nazwy instancji.
    fn resolve_type(
        &mut self,
        ty: &Type,
        ctx: &Ctx,
        subst: &HashMap<String, Type>,
    ) -> Result<Type, String> {
        let ty = subst_type(ty, subst);
        Ok(match &ty {
            Type::List(e) => Type::list_of(self.resolve_type(e, ctx, &HashMap::new())?),
            Type::Dict(k, v) => Type::Dict(
                Box::new(self.resolve_type(k, ctx, &HashMap::new())?),
                Box::new(self.resolve_type(v, ctx, &HashMap::new())?),
            ),
            Type::Func(params, ret) => Type::Func(
                params
                    .iter()
                    .map(|t| self.resolve_type(t, ctx, &HashMap::new()))
                    .collect::<Result<Vec<_>, _>>()?,
                Box::new(self.resolve_type(ret, ctx, &HashMap::new())?),
            ),
            Type::Named(name) => {
                if self.classes.contains_key(name) {
                    return Ok(ty.clone());
                }
                let (base, targs, _) = decode_name(name)?;
                let Some(full) = self.resolve_base(ctx, &base)? else {
                    return Err(format!("unknown type '{base}'"));
                };
                match targs {
                    Some(targs) => {
                        let resolved = targs
                            .iter()
                            .map(|t| self.resolve_type(t, ctx, &HashMap::new()))
                            .collect::<Result<Vec<_>, _>>()?;
                        Type::Named(self.instantiate_class(&full, resolved, &base)?)
                    }
                    None => {
                        if let Some((params, _, _, _)) = self.gen_classes.get(&full) {
                            return Err(format!(
                                "generic type '{base}' needs type arguments, e.g. {base}[{}]",
                                params.join(", ")
                            ));
                        }
                        if self.classes.contains_key(&full) {
                            Type::Named(full)
                        } else {
                            return Err(format!("unknown type '{base}'"));
                        }
                    }
                }
            }
            _ => ty.clone(),
        })
    }

    fn check_targ_arity(
        &self,
        display: &str,
        params: &[String],
        targs: &[Type],
    ) -> Result<(), String> {
        if params.len() != targs.len() {
            return Err(format!(
                "generic '{display}' takes {} type arguments [{}], got {}",
                params.len(),
                params.join(", "),
                targs.len()
            ));
        }
        Ok(())
    }

    fn instantiate_fn(
        &mut self,
        full: &str,
        targs: Vec<Type>,
        display: &str,
    ) -> Result<String, String> {
        let Some((params, template, ctx)) = self.gen_fns.get(full).cloned() else {
            return Err(format!("'{display}' is not a generic function"));
        };
        self.check_targ_arity(display, &params, &targs)?;
        let mono = format!("{full}__{}", mono_suffix(&targs));
        if self.instances.contains(&mono) {
            return Ok(mono);
        }
        if self.instances.len() >= 512 {
            return Err(
                "too many generic instantiations (limit 512; possible polymorphic recursion)"
                    .into(),
            );
        }
        self.mono_bytes = self
            .mono_bytes
            .saturating_add(format!("{template:?}").len());
        if self.mono_bytes > 32 * 1024 * 1024 {
            return Err("generic instantiations too large (limit 32 MiB)".into());
        }
        if self.fns.contains_key(&mono) || self.classes.contains_key(&mono) {
            return Err(format!(
                "monomorphized name '{mono}' collides with an existing definition"
            ));
        }
        let subst: HashMap<String, Type> =
            params.iter().cloned().zip(targs.iter().cloned()).collect();
        let mut signature_params = Vec::new();
        for (name, ty) in &template.params {
            let resolved = match ty {
                Some(t) => Some(self.resolve_type(t, &ctx, &subst)?),
                None => None,
            };
            signature_params.push((name.clone(), resolved));
        }
        let ret = match &template.ret {
            Some(t) => Some(self.resolve_type(t, &ctx, &subst)?),
            None => None,
        };
        self.instances.insert(mono.clone());
        self.mono_info
            .insert(mono.clone(), (full.to_string(), targs.clone()));
        self.mono_order.push(mono.clone());
        self.fns.insert(
            mono.clone(),
            Function::new(mono.clone(), signature_params, ret, Vec::new()),
        );
        self.queue
            .push_back(Instance::Fn(full.to_string(), targs, mono.clone()));
        Ok(mono)
    }

    fn instantiate_class(
        &mut self,
        full: &str,
        targs: Vec<Type>,
        display: &str,
    ) -> Result<String, String> {
        let Some((params, template, is_shape, ctx)) = self.gen_classes.get(full).cloned() else {
            return Err(format!("'{display}' is not a generic mould/class"));
        };
        self.check_targ_arity(display, &params, &targs)?;
        let mono = format!("{full}__{}", mono_suffix(&targs));
        if self.instances.contains(&mono) {
            return Ok(mono);
        }
        if self.instances.len() >= 512 {
            return Err(
                "too many generic instantiations (limit 512; possible polymorphic recursion)"
                    .into(),
            );
        }
        self.mono_bytes = self
            .mono_bytes
            .saturating_add(format!("{template:?}").len());
        if self.mono_bytes > 32 * 1024 * 1024 {
            return Err("generic instantiations too large (limit 32 MiB)".into());
        }
        if self.fns.contains_key(&mono) || self.classes.contains_key(&mono) {
            return Err(format!(
                "monomorphized name '{mono}' collides with an existing definition"
            ));
        }
        let subst: HashMap<String, Type> =
            params.iter().cloned().zip(targs.iter().cloned()).collect();
        let mut fields = Vec::new();
        for field in &template.fields {
            let ty = match &field.ty {
                Some(t) => Some(self.resolve_type(t, &ctx, &subst)?),
                None => None,
            };
            fields.push(Field {
                name: field.name.clone(),
                ty,
                default: field.default.clone(),
            });
        }
        let resolve_fn_sig = |resolver: &mut Self, f: &Function| -> Result<Function, String> {
            let mut params = Vec::new();
            for (name, ty) in &f.params {
                let resolved = match ty {
                    Some(t) => Some(resolver.resolve_type(t, &ctx, &subst)?),
                    None => None,
                };
                params.push((name.clone(), resolved));
            }
            let ret = match &f.ret {
                Some(t) => Some(resolver.resolve_type(t, &ctx, &subst)?),
                None => None,
            };
            let mut out = Function::new(f.name.clone(), params, ret, Vec::new());
            out.is_static = f.is_static;
            Ok(out)
        };
        let ctor = match &template.ctor {
            Some(c) => {
                let mut ctor = resolve_fn_sig(self, c)?;
                ctor.name = mono.clone();
                Some(ctor)
            }
            None => None,
        };
        let mut methods = Vec::new();
        for method in &template.methods {
            methods.push(resolve_fn_sig(self, method)?);
        }
        self.instances.insert(mono.clone());
        self.mono_info
            .insert(mono.clone(), (full.to_string(), targs.clone()));
        self.mono_order.push(mono.clone());
        if is_shape {
            self.shapes.insert(mono.clone());
            self.shape_order.push(mono.clone());
            self.shape_fields.insert(
                mono.clone(),
                fields
                    .iter()
                    .map(|f| (f.name.clone(), f.ty.clone()))
                    .collect(),
            );
        }
        self.classes.insert(
            mono.clone(),
            Class {
                name: mono.clone(),
                fields,
                ctor,
                methods,
            },
        );
        self.queue
            .push_back(Instance::Class(full.to_string(), targs, mono.clone()));
        Ok(mono)
    }

    /// Unifikacja wzorca typu parametru z typem argumentu:
    /// wiąże parametry typu albo zgłasza konflikt.
    fn unify(
        &self,
        pattern: &Type,
        actual: &Type,
        tparams: &[String],
        bindings: &mut HashMap<String, Type>,
        ctx: &Ctx,
        display: &str,
    ) -> Result<(), String> {
        match pattern {
            Type::Named(name) if tparams.iter().any(|t| t == name) => {
                if *actual == Type::Unknown {
                    return Ok(());
                }
                match bindings.get(name) {
                    None => {
                        bindings.insert(name.clone(), actual.clone());
                        Ok(())
                    }
                    Some(existing) if existing == actual => Ok(()),
                    Some(existing)
                        if (existing == &Type::Int && actual == &Type::Float)
                            || (existing == &Type::Float && actual == &Type::Int) =>
                    {
                        bindings.insert(name.clone(), Type::Float);
                        Ok(())
                    }
                    Some(existing) => Err(format!(
                        "type error: '{display}' type parameter {name} is both {} and {}",
                        type_display(existing),
                        type_display(actual)
                    )),
                }
            }
            Type::Named(name) => {
                if let Ok((base, Some(pargs), None)) = decode_name(name) {
                    if let Type::Named(mono) = actual {
                        if let Some((template, margs)) = self.mono_info.get(mono) {
                            let full = self.resolve_base(ctx, &base)?;
                            if full.as_deref() == Some(template.as_str()) {
                                for (p, a) in pargs.iter().zip(margs) {
                                    self.unify(p, a, tparams, bindings, ctx, display)?;
                                }
                                return Ok(());
                            }
                        }
                    }
                    return Err(format!(
                        "type error: '{display}' expected {}, got {}",
                        type_display(pattern),
                        type_display(actual)
                    ));
                }
                if types_compatible(pattern, actual) {
                    Ok(())
                } else {
                    Err(format!(
                        "type error: '{display}' expected {}, got {}",
                        type_display(pattern),
                        type_display(actual)
                    ))
                }
            }
            Type::List(p) => match actual {
                Type::List(a) => self.unify(p, a, tparams, bindings, ctx, display),
                Type::Unknown => Ok(()),
                _ => Err(format!(
                    "type error: '{display}' expected {}, got {}",
                    type_display(pattern),
                    type_display(actual)
                )),
            },
            Type::Dict(pk, pv) => match actual {
                Type::Dict(ak, av) => {
                    self.unify(pk, ak, tparams, bindings, ctx, display)?;
                    self.unify(pv, av, tparams, bindings, ctx, display)
                }
                Type::Unknown => Ok(()),
                _ => Err(format!(
                    "type error: '{display}' expected {}, got {}",
                    type_display(pattern),
                    type_display(actual)
                )),
            },
            _ => {
                if types_compatible(pattern, actual) {
                    Ok(())
                } else {
                    Err(format!(
                        "type error: '{display}' expected {}, got {}",
                        type_display(pattern),
                        type_display(actual)
                    ))
                }
            }
        }
    }

    /// Wnioskowanie argumentów typu z argumentów wywołania/konstrukcji.
    fn infer_targs(
        &self,
        display: &str,
        tparams: &[String],
        patterns: &[Option<Type>],
        arg_types: &[Option<Type>],
        ctx: &Ctx,
    ) -> Result<Vec<Type>, String> {
        let mut bindings: HashMap<String, Type> = HashMap::new();
        for (pattern, actual) in patterns.iter().zip(arg_types) {
            if let (Some(pattern), Some(actual)) = (pattern, actual) {
                self.unify(pattern, actual, tparams, &mut bindings, ctx, display)?;
            }
        }
        let mut out = Vec::new();
        for param in tparams {
            match bindings.get(param) {
                Some(t) => out.push(t.clone()),
                None => {
                    return Err(format!(
                        "cannot infer type parameter {param} of '{display}'; \
                         give explicit type arguments, e.g. {display}[int][...]"
                    ))
                }
            }
        }
        Ok(out)
    }

    fn check_args(
        &self,
        display: &str,
        params: &[(String, Option<Type>)],
        args: &[Expr],
        env: &HashMap<String, Type>,
    ) -> Result<(), String> {
        if params.len() != args.len() {
            return Err(format!(
                "arity error: '{display}' takes {} arguments, got {}",
                params.len(),
                args.len()
            ));
        }
        for (i, ((_, expected), arg)) in params.iter().zip(args).enumerate() {
            if let (Some(expected), Some(actual)) = (expected, self.infer(arg, env)) {
                if !types_compatible(expected, &actual) {
                    return Err(format!(
                        "type error: argument {} of '{display}' is {}, expected {}",
                        i + 1,
                        type_display(&actual),
                        type_display(expected)
                    ));
                }
            }
        }
        Ok(())
    }

    /// Konstrukcja klasy/kształtu; dla kształtu mould błędy mają
    /// prefiks "shape error" jak wcześniej.
    fn check_ctor_args(
        &self,
        display: &str,
        full: &str,
        params: &[(String, Option<Type>)],
        args: &[Expr],
        env: &HashMap<String, Type>,
    ) -> Result<(), String> {
        if !self.shapes.contains(full) {
            return self.check_args(display, params, args, env);
        }
        if params.len() != args.len() {
            return Err(format!(
                "shape error: mould {display} has {} fields, construction got {} values",
                params.len(),
                args.len()
            ));
        }
        for ((field, expected), arg) in params.iter().zip(args) {
            if let (Some(expected), Some(actual)) = (expected, self.infer(arg, env)) {
                if !types_compatible(expected, &actual) {
                    return Err(format!(
                        "shape error: mould {display}.{field} is {}, value is {} (expected {})",
                        type_display(expected),
                        type_display(&actual),
                        type_display(expected)
                    ));
                }
            }
        }
        Ok(())
    }

    fn class_field_type(&self, class: &str, field: &str) -> Option<Type> {
        self.classes
            .get(class)?
            .fields
            .iter()
            .find(|f| f.name == field)
            .and_then(|f| f.ty.clone())
    }

    /// Wnioskowanie typu przepisanego wyrażenia (literały, zmienne
    /// o znanym typie, wywołania, pola, indeksowanie, operatory).
    fn infer(&self, e: &Expr, env: &HashMap<String, Type>) -> Option<Type> {
        Some(match e {
            Expr::Int(_) => Type::Int,
            Expr::Float(_) => Type::Float,
            Expr::Str(_) | Expr::Interp(_) => Type::Str,
            Expr::Bool(_) => Type::Bool,
            Expr::Var(name) => env.get(name)?.clone(),
            Expr::List(items) => {
                let mut elem = Type::Unknown;
                for item in items {
                    if let Some(t) = self.infer(item, env) {
                        elem = Type::promote(&elem, &t);
                    }
                }
                Type::list_of(elem)
            }
            Expr::Dict(pairs) => {
                let (mut k, mut v) = (Type::Unknown, Type::Unknown);
                for (key, value) in pairs {
                    if let Some(t) = self.infer(key, env) {
                        k = Type::promote(&k, &t);
                    }
                    if let Some(t) = self.infer(value, env) {
                        v = Type::promote(&v, &t);
                    }
                }
                Type::Dict(Box::new(k), Box::new(v))
            }
            Expr::Bin(a, op, b) => match op.as_str() {
                "==" | "!=" | "<" | ">" | "<=" | ">=" | "&&" | "||" => Type::Bool,
                "+" => {
                    let (ta, tb) = (self.infer(a, env), self.infer(b, env));
                    if ta == Some(Type::Str) || tb == Some(Type::Str) {
                        Type::Str
                    } else {
                        Type::promote(&ta?, &tb?)
                    }
                }
                _ => Type::promote(&self.infer(a, env)?, &self.infer(b, env)?),
            },
            Expr::Unary(op, a) => {
                if op == "!" {
                    Type::Bool
                } else {
                    self.infer(a, env)?
                }
            }
            Expr::Call(name, args) => match name.as_str() {
                "len" | "int" => Type::Int,
                "float" | "sqrt" | "floor" | "ceil" | "round" | "pow" | "sin" | "cos" | "tan"
                | "log" | "exp" => Type::Float,
                "str" | "read_file" | "exec_cmd" | "net_fetch" | "env_get" => Type::Str,
                "write_file" => Type::Bool,
                "abs" | "min" | "max" => args.first().and_then(|a| self.infer(a, env))?,
                "range" => Type::list_of(Type::Int),
                _ => self.fns.get(name).and_then(|f| f.ret.clone())?,
            },
            Expr::New(class, _) => Type::Named(class.clone()),
            Expr::Index(obj, _) => match self.infer(obj, env)? {
                Type::List(e) => *e,
                Type::Dict(_, v) => *v,
                Type::Str => Type::Str,
                _ => return None,
            },
            Expr::Field(obj, field) => match self.infer(obj, env)? {
                Type::Named(class) => self.class_field_type(&class, field)?,
                _ => return None,
            },
            Expr::Method(obj, method, _) => match method.as_str() {
                "upper" | "lower" | "trim" | "join" | "replace" | "capitalize" | "title"
                | "slice" | "repeat" => Type::Str,
                "len" | "index_of" => Type::Int,
                "contains" | "starts_with" | "ends_with" | "is_empty" | "has_key" | "any"
                | "all" => Type::Bool,
                "split" => Type::list_of(Type::Str),
                "pop" | "first" | "last" | "sum" | "min" | "max" | "get" => {
                    match self.infer(obj, env)? {
                        Type::List(e) => *e,
                        Type::Dict(_, v) => *v,
                        _ => return None,
                    }
                }
                "keys" => match self.infer(obj, env)? {
                    Type::Dict(k, _) => Type::list_of(*k),
                    _ => return None,
                },
                "values" => match self.infer(obj, env)? {
                    Type::Dict(_, v) => Type::list_of(*v),
                    _ => return None,
                },
                "sort" | "reverse" | "filter" => self.infer(obj, env)?,
                "abs" => self.infer(obj, env)?,
                _ => return None,
            },
            Expr::MethodCall(obj, method, _) => match self.infer(obj, env)? {
                Type::Named(class) => self
                    .classes
                    .get(&class)?
                    .methods
                    .iter()
                    .find(|m| m.name == *method)
                    .and_then(|m| m.ret.clone())?,
                _ => return None,
            },
            Expr::Lambda { params, .. } => Type::Func(
                params
                    .iter()
                    .map(|(_, t)| t.clone().unwrap_or(Type::Unknown))
                    .collect(),
                Box::new(Type::Unknown),
            ),
            Expr::Range { .. } => Type::list_of(Type::Int),
            Expr::IfExpr { then, els, .. } => {
                Type::promote(&self.infer(then, env)?, &self.infer(els, env)?)
            }
            Expr::CallExpr(_, _) => return None,
        })
    }
}

/// `return self.wartosc;` / `return xs[0];` dla string/list kopiuje wartość
/// przez builtin str/list (semantyka kopiowania MOULD); bez tego
/// Rust odrzuca przeniesienie z pożyczonego self.
fn copy_place_value(value: Expr, expected: Option<&Type>) -> Expr {
    if !matches!(value, Expr::Field(..) | Expr::Index(..)) {
        return value;
    }
    match expected {
        Some(Type::Str) => Expr::Call("str".into(), vec![value]),
        Some(Type::List(_)) => Expr::Call("list".into(), vec![value]),
        _ => value,
    }
}

impl Resolver {
    fn rewrite_args(
        &mut self,
        args: &[Expr],
        body: &BodyCtx,
        env: &HashMap<String, Type>,
    ) -> Result<Vec<Expr>, String> {
        args.iter()
            .map(|a| self.rewrite_expr(a, body, env))
            .collect()
    }

    /// Wywołanie/konstrukcja po dekodowaniu nazwy: builtin, funkcja,
    /// klasa/kształt, generyk (jawne albo wnioskowane argumenty typu),
    /// metoda statyczna.
    fn rewrite_call(
        &mut self,
        name: &str,
        args: &[Expr],
        body: &BodyCtx,
        env: &HashMap<String, Type>,
    ) -> Result<Expr, String> {
        let (mut base, targs, mut method) = decode_name(name)?;
        // Mat.podwoj[21]: dwie części to też metoda statyczna klasy
        // lokalnej, nie tylko członek modułu geo.suma[1].
        if method.is_none() && targs.is_none() {
            if let Some((alias, member)) = base.clone().split_once('.') {
                if !body.ctx.deps.contains_key(alias) {
                    if let Some(full) = body.ctx.resolve_unqualified(alias)? {
                        if self.classes.contains_key(&full) || self.gen_classes.contains_key(&full)
                        {
                            method = Some(member.to_string());
                            base = alias.to_string();
                        }
                    }
                }
            }
        }
        let args = self.rewrite_args(args, body, env)?;
        let arg_types: Vec<Option<Type>> = args.iter().map(|a| self.infer(a, env)).collect();
        // Metoda statyczna: geo.Mat.podwoj / Pudelko[int].make
        if let Some(method) = method {
            let Some(full) = self.resolve_base(&body.ctx, &base)? else {
                return Err(format!("unknown class '{base}'"));
            };
            let class_name = match targs {
                Some(targs) => {
                    let resolved = targs
                        .iter()
                        .map(|t| self.resolve_type(t, &body.ctx, &body.subst))
                        .collect::<Result<Vec<_>, _>>()?;
                    self.instantiate_class(&full, resolved, &base)?
                }
                None => {
                    if self.gen_classes.contains_key(&full) {
                        return Err(format!(
                            "generic type '{base}' needs type arguments, e.g. {base}[int].{method}[...]"
                        ));
                    }
                    full
                }
            };
            let Some(class) = self.classes.get(&class_name).cloned() else {
                return Err(format!("'{base}' is not a class/mould"));
            };
            let Some(m) = class.methods.iter().find(|m| m.name == method) else {
                return Err(format!("class '{base}' has no method '{method}'"));
            };
            self.check_args(&format!("{base}.{method}"), &m.params.clone(), &args, env)?;
            return Ok(Expr::MethodCall(
                Box::new(Expr::Var(class_name)),
                method,
                args,
            ));
        }
        if !base.contains('.') && targs.is_none() && BUILTIN_FNS.contains(&base.as_str()) {
            if body.ctx.locals.contains(&base)
                || body.ctx.use_map.contains_key(&base)
                || body.ctx.glob.contains_key(&base)
            {
                // (definicja użytkownika wygrywa z builtin)
            } else {
                return Ok(Expr::Call(base, args));
            }
        }
        let Some(full) = self.resolve_base(&body.ctx, &base)? else {
            if targs.is_some() {
                return Err(format!("unknown generic '{base}'"));
            }
            // Nieznana funkcja: zostaje, check() zgłosi ją po nazwie.
            return Ok(Expr::Call(base, args));
        };
        if self.gen_fns.contains_key(&full) {
            let (tparams, template, _) = self.gen_fns[&full].clone();
            let resolved_targs = match targs {
                Some(targs) => targs
                    .iter()
                    .map(|t| self.resolve_type(t, &body.ctx, &body.subst))
                    .collect::<Result<Vec<_>, _>>()?,
                None => {
                    let patterns: Vec<Option<Type>> =
                        template.params.iter().map(|(_, t)| t.clone()).collect();
                    self.infer_targs(&base, &tparams, &patterns, &arg_types, &body.ctx)?
                }
            };
            let mono = self.instantiate_fn(&full, resolved_targs, &base)?;
            let params = self.fns[&mono].params.clone();
            self.check_args(&base, &params, &args, env)?;
            return Ok(Expr::Call(mono, args));
        }
        if self.gen_classes.contains_key(&full) {
            let (tparams, template, _, _) = self.gen_classes[&full].clone();
            let patterns: Vec<Option<Type>> = match &template.ctor {
                Some(ctor) => ctor.params.iter().map(|(_, t)| t.clone()).collect(),
                None => template.fields.iter().map(|f| f.ty.clone()).collect(),
            };
            let resolved_targs = match targs {
                Some(targs) => targs
                    .iter()
                    .map(|t| self.resolve_type(t, &body.ctx, &body.subst))
                    .collect::<Result<Vec<_>, _>>()?,
                None => self.infer_targs(&base, &tparams, &patterns, &arg_types, &body.ctx)?,
            };
            let mono = self.instantiate_class(&full, resolved_targs, &base)?;
            if let Some(ctor) = self.classes[&mono].ctor.clone() {
                self.check_ctor_args(&base, &mono, &ctor.params, &args, env)?;
            }
            return Ok(Expr::New(mono, args));
        }
        if targs.is_some() {
            return Err(format!("'{base}' is not generic"));
        }
        if self.consts.contains(&full) {
            return Err(format!("'{base}' is a module constant, not a function"));
        }
        if let Some(class) = self.classes.get(&full).cloned() {
            if let Some(ctor) = &class.ctor {
                self.check_ctor_args(&base, &full, &ctor.params.clone(), &args, env)?;
            }
            return Ok(Expr::New(full, args));
        }
        if let Some(f) = self.fns.get(&full).cloned() {
            self.check_args(&base, &f.params, &args, env)?;
            return Ok(Expr::Call(full, args));
        }
        Ok(Expr::Call(base, args))
    }

    fn rewrite_expr(
        &mut self,
        e: &Expr,
        body: &BodyCtx,
        env: &HashMap<String, Type>,
    ) -> Result<Expr, String> {
        Ok(match e {
            Expr::Call(name, args) => self.rewrite_call(name, args, body, env)?,
            Expr::New(name, args) => self.rewrite_call(name, args, body, env)?,
            Expr::Var(name) => {
                if env.contains_key(name) || name == "self" {
                    Expr::Var(name.clone())
                } else if name.contains('.') {
                    let (base, targs, method) = decode_name(name)?;
                    if targs.is_some() || method.is_some() {
                        return Err(format!(
                            "'{name}' is a generic/static member; call it with [...]"
                        ));
                    }
                    let Some(full) = self.resolve_base(&body.ctx, &base)? else {
                        return Err(format!("unknown name '{base}'"));
                    };
                    if self.consts.contains(&full) {
                        Expr::Call(full, Vec::new())
                    } else if self.gen_fns.contains_key(&full)
                        || self.gen_classes.contains_key(&full)
                    {
                        return Err(format!(
                            "generic '{base}' needs a call with type arguments or inference"
                        ));
                    } else {
                        return Err(format!(
                            "'{base}' is a function/class of a module; call it with [...]"
                        ));
                    }
                } else {
                    match body.ctx.resolve_unqualified(name)? {
                        Some(full) if self.consts.contains(&full) => Expr::Call(full, Vec::new()),
                        Some(full) if self.gen_fns.contains_key(&full) => {
                            return Err(format!(
                                "generic function '{name}' needs a call so type arguments can be inferred, or explicit {name}[int][...]"
                            ));
                        }
                        Some(full) if self.fns.contains_key(&full) => Expr::Var(full),
                        Some(full) if self.classes.contains_key(&full) => Expr::Var(full),
                        _ => Expr::Var(name.clone()),
                    }
                }
            }
            Expr::Bin(a, op, b) => Expr::Bin(
                Box::new(self.rewrite_expr(a, body, env)?),
                op.clone(),
                Box::new(self.rewrite_expr(b, body, env)?),
            ),
            Expr::Unary(op, a) => {
                Expr::Unary(op.clone(), Box::new(self.rewrite_expr(a, body, env)?))
            }
            Expr::List(items) => Expr::List(self.rewrite_args(items, body, env)?),
            Expr::Dict(pairs) => Expr::Dict(
                pairs
                    .iter()
                    .map(|(k, v)| {
                        Ok((
                            self.rewrite_expr(k, body, env)?,
                            self.rewrite_expr(v, body, env)?,
                        ))
                    })
                    .collect::<Result<Vec<_>, String>>()?,
            ),
            Expr::Index(obj, idx) => Expr::Index(
                Box::new(self.rewrite_expr(obj, body, env)?),
                Box::new(self.rewrite_expr(idx, body, env)?),
            ),
            Expr::Field(obj, field) => {
                // geo.KONST jako Field(Var(geo), KONST) poza pozycją wywołania.
                if let Expr::Var(alias) = obj.as_ref() {
                    if body.ctx.deps.contains_key(alias) {
                        return self.rewrite_expr(
                            &Expr::Var(format!("{alias}.{field}")),
                            body,
                            env,
                        );
                    }
                    if let Some(full) = body.ctx.resolve_unqualified(alias)? {
                        if self.classes.contains_key(&full) || self.gen_classes.contains_key(&full)
                        {
                            return Err(format!("static field '{alias}.{field}' is not supported"));
                        }
                    }
                }
                Expr::Field(Box::new(self.rewrite_expr(obj, body, env)?), field.clone())
            }
            Expr::Method(obj, method, args) => {
                let obj = self.rewrite_expr(obj, body, env)?;
                let args = self.rewrite_args(args, body, env)?;
                if matches!(method.as_str(), "append" | "push") {
                    if let (Some(Type::List(elem)), Some(arg)) =
                        (self.infer(&obj, env), args.first())
                    {
                        if let Some(actual) = self.infer(arg, env) {
                            if !types_compatible(&elem, &actual) {
                                return Err(format!(
                                    "type error: {method} argument is {}, list element is {}",
                                    type_display(&actual),
                                    type_display(&elem)
                                ));
                            }
                        }
                    }
                }
                Expr::Method(Box::new(obj), method.clone(), args)
            }
            Expr::MethodCall(obj, method, args) => {
                // Metoda statyczna: Mat.podwoj[21] (klasa jako Var).
                if let Expr::Var(class) = obj.as_ref() {
                    if !env.contains_key(class) {
                        if let Some(full) = body.ctx.resolve_unqualified(class)? {
                            if self.classes.contains_key(&full)
                                || self.gen_classes.contains_key(&full)
                            {
                                return self.rewrite_call(
                                    &format!("{class}.{method}"),
                                    args,
                                    body,
                                    env,
                                );
                            }
                        }
                    }
                }
                let obj = self.rewrite_expr(obj, body, env)?;
                let args = self.rewrite_args(args, body, env)?;
                if let Some(Type::Named(class)) = self.infer(&obj, env) {
                    if let Some(class_def) = self.classes.get(&class).cloned() {
                        if let Some(m) = class_def.methods.iter().find(|m| m.name == *method) {
                            self.check_args(
                                &format!("{class}.{method}"),
                                &m.params.clone(),
                                &args,
                                env,
                            )?;
                        }
                    }
                }
                Expr::MethodCall(Box::new(obj), method.clone(), args)
            }
            Expr::Lambda {
                params,
                body: lambda_body,
            } => {
                let mut resolved_params = Vec::new();
                let mut lambda_env = env.clone();
                for (name, ty) in params {
                    let resolved = match ty {
                        Some(t) => Some(self.resolve_type(t, &body.ctx, &body.subst)?),
                        None => None,
                    };
                    if let Some(t) = &resolved {
                        lambda_env.insert(name.clone(), t.clone());
                    }
                    resolved_params.push((name.clone(), resolved));
                }
                let lambda_ctx = BodyCtx {
                    ret: None,
                    ..body.clone()
                };
                let rewritten = self.rewrite_stmts(lambda_body, &lambda_ctx, &mut lambda_env)?;
                Expr::Lambda {
                    params: resolved_params,
                    body: rewritten,
                }
            }
            Expr::CallExpr(callee, args) => Expr::CallExpr(
                Box::new(self.rewrite_expr(callee, body, env)?),
                self.rewrite_args(args, body, env)?,
            ),
            Expr::Range { start, end, step } => Expr::Range {
                start: Box::new(self.rewrite_expr(start, body, env)?),
                end: Box::new(self.rewrite_expr(end, body, env)?),
                step: match step {
                    Some(s) => Some(Box::new(self.rewrite_expr(s, body, env)?)),
                    None => None,
                },
            },
            Expr::IfExpr { cond, then, els } => Expr::IfExpr {
                cond: Box::new(self.rewrite_expr(cond, body, env)?),
                then: Box::new(self.rewrite_expr(then, body, env)?),
                els: Box::new(self.rewrite_expr(els, body, env)?),
            },
            other => other.clone(),
        })
    }

    fn rewrite_stmts(
        &mut self,
        stmts: &[Stmt],
        body: &BodyCtx,
        env: &mut HashMap<String, Type>,
    ) -> Result<Vec<Stmt>, String> {
        let mut out = Vec::new();
        for stmt in stmts {
            out.push(self.rewrite_stmt(stmt, body, env)?);
        }
        Ok(out)
    }

    fn rewrite_block(
        &mut self,
        stmts: &[Stmt],
        body: &BodyCtx,
        env: &HashMap<String, Type>,
    ) -> Result<Vec<Stmt>, String> {
        let mut inner = env.clone();
        self.rewrite_stmts(stmts, body, &mut inner)
    }

    fn rewrite_stmt(
        &mut self,
        stmt: &Stmt,
        body: &BodyCtx,
        env: &mut HashMap<String, Type>,
    ) -> Result<Stmt, String> {
        Ok(match stmt {
            Stmt::Let { name, ty, value } => {
                let resolved_ty = match ty {
                    Some(t) => Some(self.resolve_type(t, &body.ctx, &body.subst)?),
                    None => None,
                };
                let value = self.rewrite_expr(value, body, env)?;
                // let s: string = p.wartosc; kopiuje pole (str/list),
                // inaczej Rust przenosi wartość z pożyczonego pola.
                let value = copy_place_value(value, resolved_ty.as_ref());
                if let (Some(expected), Some(actual)) = (&resolved_ty, self.infer(&value, env)) {
                    if !types_compatible(expected, &actual) {
                        return Err(format!(
                            "type error: '{name}' declared {}, value is {}",
                            type_display(expected),
                            type_display(&actual)
                        ));
                    }
                }
                let known = resolved_ty.clone().or_else(|| self.infer(&value, env));
                if let Some(t) = known {
                    env.insert(name.clone(), t);
                }
                Stmt::Let {
                    name: name.clone(),
                    ty: resolved_ty,
                    value,
                }
            }
            Stmt::Assign { name, op, value } => {
                if name.contains('.') {
                    return Err(format!(
                        "cannot assign to module member '{name}'; module constants are immutable"
                    ));
                }
                if let Some(full) = body.ctx.resolve_unqualified(name)? {
                    if self.consts.contains(&full) && !env.contains_key(name) {
                        return Err(format!(
                            "cannot assign to module constant '{name}'; module constants are immutable"
                        ));
                    }
                }
                let value = self.rewrite_expr(value, body, env)?;
                if op.is_none() {
                    if let (Some(expected), Some(actual)) =
                        (env.get(name).cloned(), self.infer(&value, env))
                    {
                        if !types_compatible(&expected, &actual) {
                            return Err(format!(
                                "type error: '{name}' is {}, assigned {}",
                                type_display(&expected),
                                type_display(&actual)
                            ));
                        }
                    }
                }
                Stmt::Assign {
                    name: name.clone(),
                    op: op.clone(),
                    value,
                }
            }
            Stmt::Print { args, newline } => Stmt::Print {
                args: self.rewrite_args(args, body, env)?,
                newline: *newline,
            },
            Stmt::If { cond, then, els } => Stmt::If {
                cond: self.rewrite_expr(cond, body, env)?,
                then: self.rewrite_block(then, body, env)?,
                els: self.rewrite_block(els, body, env)?,
            },
            Stmt::While { cond, body: inner } => Stmt::While {
                cond: self.rewrite_expr(cond, body, env)?,
                body: self.rewrite_block(inner, body, env)?,
            },
            Stmt::ForRange {
                var,
                start,
                end,
                step,
                body: inner,
            } => {
                let mut inner_env = env.clone();
                inner_env.insert(var.clone(), Type::Int);
                Stmt::ForRange {
                    var: var.clone(),
                    start: self.rewrite_expr(start, body, env)?,
                    end: self.rewrite_expr(end, body, env)?,
                    step: match step {
                        Some(s) => Some(self.rewrite_expr(s, body, env)?),
                        None => None,
                    },
                    body: self.rewrite_stmts(inner, body, &mut inner_env)?,
                }
            }
            Stmt::ForEach {
                var,
                iter,
                body: inner,
            } => {
                let iter = self.rewrite_expr(iter, body, env)?;
                let mut inner_env = env.clone();
                match self.infer(&iter, env) {
                    Some(Type::List(elem)) => {
                        inner_env.insert(var.clone(), *elem);
                    }
                    Some(Type::Str) => {
                        inner_env.insert(var.clone(), Type::Str);
                    }
                    _ => {}
                }
                Stmt::ForEach {
                    var: var.clone(),
                    iter,
                    body: self.rewrite_stmts(inner, body, &mut inner_env)?,
                }
            }
            Stmt::Return(value) => {
                let value = match value {
                    Some(v) => Some(self.rewrite_expr(v, body, env)?),
                    None => None,
                };
                let value = value.map(|v| copy_place_value(v, body.ret.as_ref()));
                if let (Some(expected), Some(v)) = (&body.ret, &value) {
                    if let Some(actual) = self.infer(v, env) {
                        if !types_compatible(expected, &actual) {
                            return Err(format!(
                                "type error: return {}, declared {}",
                                type_display(&actual),
                                type_display(expected)
                            ));
                        }
                    }
                }
                Stmt::Return(value)
            }
            Stmt::ExprStmt(e) => Stmt::ExprStmt(self.rewrite_expr(e, body, env)?),
            Stmt::Try {
                body: inner,
                err_var,
                handler,
                finally,
            } => {
                let mut handler_env = env.clone();
                if let Some(var) = err_var {
                    handler_env.insert(var.clone(), Type::Str);
                }
                Stmt::Try {
                    body: self.rewrite_block(inner, body, env)?,
                    err_var: err_var.clone(),
                    handler: self.rewrite_stmts(handler, body, &mut handler_env)?,
                    finally: self.rewrite_block(finally, body, env)?,
                }
            }
            Stmt::Throw(e) => Stmt::Throw(self.rewrite_expr(e, body, env)?),
            Stmt::SetIndex {
                target,
                index,
                op,
                value,
            } => Stmt::SetIndex {
                target: self.rewrite_expr(target, body, env)?,
                index: self.rewrite_expr(index, body, env)?,
                op: op.clone(),
                value: self.rewrite_expr(value, body, env)?,
            },
            Stmt::SetField {
                target,
                field,
                op,
                value,
            } => {
                if let Expr::Var(alias) = target {
                    if body.ctx.deps.contains_key(alias) {
                        return Err(format!(
                            "cannot assign to module member '{alias}.{field}'; module constants are immutable"
                        ));
                    }
                }
                Stmt::SetField {
                    target: self.rewrite_expr(target, body, env)?,
                    field: field.clone(),
                    op: op.clone(),
                    value: self.rewrite_expr(value, body, env)?,
                }
            }
            other => other.clone(),
        })
    }

    fn rewrite_function_body(
        &mut self,
        f: &Function,
        ctx: &Ctx,
        self_ty: Option<Type>,
        subst: HashMap<String, Type>,
    ) -> Result<Vec<Stmt>, String> {
        let mut env: HashMap<String, Type> = HashMap::new();
        for (name, ty) in &f.params {
            if let Some(t) = ty {
                env.insert(name.clone(), t.clone());
            }
        }
        if let Some(t) = &self_ty {
            env.insert("self".into(), t.clone());
        }
        let body = BodyCtx {
            ctx: ctx.clone(),
            ret: f.ret.clone(),
            subst,
        };
        self.rewrite_stmts(&f.body, &body, &mut env)
    }

    /// Rozwija kolejkę instancji generycznych do ciał monomorficznych.
    fn drain_instances(&mut self) -> Result<(), String> {
        while let Some(instance) = self.queue.pop_front() {
            match instance {
                Instance::Fn(full, targs, mono) => {
                    let (tparams, template, ctx) = self.gen_fns[&full].clone();
                    let subst: HashMap<String, Type> = tparams.iter().cloned().zip(targs).collect();
                    let signature = self.fns[&mono].clone();
                    let mut f = template;
                    f.name = mono.clone();
                    f.params = signature.params;
                    f.ret = signature.ret;
                    f.body = self.rewrite_function_body(&f, &ctx, None, subst)?;
                    self.fns.insert(mono, f);
                }
                Instance::Class(full, targs, mono) => {
                    let (tparams, template, _is_shape, ctx) = self.gen_classes[&full].clone();
                    let subst: HashMap<String, Type> = tparams.iter().cloned().zip(targs).collect();
                    let mut class = self.classes[&mono].clone();
                    for (field, template_field) in class.fields.iter_mut().zip(&template.fields) {
                        if let Some(default) = &template_field.default {
                            let body = BodyCtx {
                                ctx: ctx.clone(),
                                ret: None,
                                subst: subst.clone(),
                            };
                            field.default =
                                Some(self.rewrite_expr(default, &body, &HashMap::new())?);
                        }
                    }
                    if let (Some(ctor), Some(template_ctor)) = (&mut class.ctor, &template.ctor) {
                        let mut f = template_ctor.clone();
                        f.params = ctor.params.clone();
                        f.ret = None;
                        ctor.body = self.rewrite_function_body(
                            &f,
                            &ctx,
                            Some(Type::Named(mono.clone())),
                            subst.clone(),
                        )?;
                    }
                    for (method, template_method) in class.methods.iter_mut().zip(&template.methods)
                    {
                        let mut f = template_method.clone();
                        f.params = method.params.clone();
                        f.ret = method.ret.clone();
                        method.body = self.rewrite_function_body(
                            &f,
                            &ctx,
                            Some(Type::Named(mono.clone())),
                            subst.clone(),
                        )?;
                    }
                    self.classes.insert(mono, class);
                }
            }
        }
        Ok(())
    }
}

/// Buduje kontekst nazw jednostki i sprawdza kolizje use/import.
fn build_ctx(state: &LoaderState, idx: usize) -> Result<Ctx, String> {
    let loaded = &state.units[idx];
    let unit = loaded.unit.as_ref().expect("loaded unit");
    let mut ctx = Ctx {
        prefix: loaded.prefix.clone(),
        ..Ctx::default()
    };
    for (name, kind) in unit.exports() {
        ctx.locals.insert(name.clone());
        if kind == ExportKind::Const && !loaded.is_entry {
            ctx.consts.insert(name);
        }
    }
    for import in &unit.imports {
        let dep_idx = loaded.deps[&import.alias];
        let dep = &state.units[dep_idx];
        let dep_unit = dep.unit.as_ref().expect("loaded dep");
        let exports: HashMap<String, ExportKind> = dep_unit.exports().into_iter().collect();
        if ctx.locals.contains(&import.alias) {
            return Err(format!(
                "{}: line {}: module alias '{}' collides with a local definition",
                loaded.display, import.line, import.alias
            ));
        }
        ctx.deps.insert(
            import.alias.clone(),
            (dep.prefix.clone(), exports.keys().cloned().collect()),
        );
        for (member, alias) in &import.uses {
            if !exports.contains_key(member) {
                return Err(format!(
                    "{}: line {}: module '{}' has no member '{member}'",
                    loaded.display,
                    import.line,
                    import.path.join(".")
                ));
            }
            if ctx.locals.contains(alias) {
                return Err(format!(
                    "{}: line {}: use alias '{alias}' collides with a local definition",
                    loaded.display, import.line
                ));
            }
            let full = format!("{}{member}", dep.prefix);
            if let Some(prev) = ctx.use_map.get(alias) {
                if *prev != full {
                    return Err(format!(
                        "{}: line {}: name '{alias}' is brought in by more than one use",
                        loaded.display, import.line
                    ));
                }
            }
            ctx.use_map.insert(alias.clone(), full);
        }
        if import.glob {
            for member in exports.keys() {
                if ctx.locals.contains(member) || ctx.use_map.contains_key(member) {
                    continue;
                }
                let full = format!("{}{member}", dep.prefix);
                match ctx.glob.get(member) {
                    Some(prev) if *prev != full => {
                        ctx.glob_ambiguous.insert(member.clone());
                    }
                    _ => {
                        ctx.glob.insert(member.clone(), full);
                    }
                }
            }
        }
    }
    Ok(ctx)
}

/// Pełne rozwiązanie: moduły + nazwy + generyki -> Program IR.
fn resolve_program(
    source: &str,
    loader: ModuleLoader,
    entry_base: Option<PathBuf>,
) -> Result<(Program, SourceInfo, ShapeFields), String> {
    let mut state = LoaderState {
        loader,
        units: Vec::new(),
        by_key: HashMap::new(),
        stack: Vec::new(),
        prefixes: HashMap::new(),
        completion: Vec::new(),
        total_source_bytes: 0,
    };
    let entry_idx = state.load(
        "entry".into(),
        "<main>".into(),
        source.to_string(),
        &[],
        entry_base,
        Vec::new(),
        true,
    )?;
    let mut resolver = Resolver::new();
    let mut ctxs: HashMap<usize, Ctx> = HashMap::new();
    for &idx in &state.completion {
        ctxs.insert(idx, build_ctx(&state, idx)?);
    }
    // Rejestracja definicji (sygnatury), żeby wywołania w przód działały.
    let mut pending_fns: Vec<(String, Function, Ctx)> = Vec::new();
    let mut pending_classes: Vec<(String, Class, Ctx)> = Vec::new();
    let mut entry_stmts: Vec<Stmt> = Vec::new();
    // Najpierw szablony i nazwy klas, potem sygnatury funkcji.
    for &idx in &state.completion {
        let loaded = &state.units[idx];
        let unit = loaded.unit.as_ref().expect("loaded unit");
        let ctx = &ctxs[&idx];
        for (tparams, f) in &unit.template_fns {
            let full = format!("{}{}", loaded.prefix, f.name);
            if resolver.gen_fns.contains_key(&full) || resolver.gen_classes.contains_key(&full) {
                return Err(format!("duplicate generic definition '{}'", f.name));
            }
            resolver
                .gen_fns
                .insert(full, (tparams.clone(), f.clone(), ctx.clone()));
        }
        for (tparams, c, is_shape) in &unit.template_classes {
            let full = format!("{}{}", loaded.prefix, c.name);
            if resolver.gen_fns.contains_key(&full) || resolver.gen_classes.contains_key(&full) {
                return Err(format!("duplicate generic definition '{}'", c.name));
            }
            resolver
                .gen_classes
                .insert(full, (tparams.clone(), c.clone(), *is_shape, ctx.clone()));
        }
        for item in &unit.program.items {
            if let Item::Class(c) = item {
                let full = format!("{}{}", loaded.prefix, c.name);
                if resolver.classes.contains_key(&full)
                    || resolver.gen_classes.contains_key(&full)
                    || resolver.gen_fns.contains_key(&full)
                {
                    return Err(format!("duplicate class/mould '{}'", c.name));
                }
                let mut class = c.clone();
                class.name = full.clone();
                if let Some(ctor) = &mut class.ctor {
                    ctor.name = full.clone();
                }
                resolver.classes.insert(full, class);
            }
        }
    }
    // Walidacja sygnatur szablonów (typy znane, arność argumentów typu),
    // także gdy szablon nie jest użyty.
    let gen_fns: Vec<(String, Vec<String>, Function, Ctx)> = resolver
        .gen_fns
        .iter()
        .map(|(n, (t, f, c))| (n.clone(), t.clone(), f.clone(), c.clone()))
        .collect();
    for (_, tparams, f, ctx) in &gen_fns {
        for (_, ty) in &f.params {
            if let Some(t) = ty {
                resolver.validate_type(t, ctx, tparams)?;
            }
        }
        if let Some(t) = &f.ret {
            resolver.validate_type(t, ctx, tparams)?;
        }
    }
    let gen_classes: Vec<(String, Vec<String>, Class, Ctx)> = resolver
        .gen_classes
        .iter()
        .map(|(n, (t, c, _, ctx))| (n.clone(), t.clone(), c.clone(), ctx.clone()))
        .collect();
    for (_, tparams, c, ctx) in &gen_classes {
        for field in &c.fields {
            if let Some(t) = &field.ty {
                resolver.validate_type(t, ctx, tparams)?;
            }
        }
        if let Some(ctor) = &c.ctor {
            for (_, ty) in &ctor.params {
                if let Some(t) = ty {
                    resolver.validate_type(t, ctx, tparams)?;
                }
            }
        }
        for method in &c.methods {
            for (_, ty) in &method.params {
                if let Some(t) = ty {
                    resolver.validate_type(t, ctx, tparams)?;
                }
            }
            if let Some(t) = &method.ret {
                resolver.validate_type(t, ctx, tparams)?;
            }
        }
    }
    // Sygnatury klas zwykłych i kształtów.
    for &idx in &state.completion {
        let loaded = &state.units[idx];
        let unit = loaded.unit.as_ref().expect("loaded unit");
        let ctx = ctxs[&idx].clone();
        for item in &unit.program.items {
            if let Item::Class(c) = item {
                let full = format!("{}{}", loaded.prefix, c.name);
                let mut class = resolver.classes[&full].clone();
                for field in &mut class.fields {
                    if let Some(t) = &field.ty {
                        field.ty = Some(resolver.resolve_type(t, &ctx, &HashMap::new())?);
                    }
                }
                let resolve_sig =
                    |resolver: &mut Resolver, f: &mut Function| -> Result<(), String> {
                        for (_, ty) in &mut f.params {
                            if let Some(t) = ty {
                                *ty = Some(resolver.resolve_type(t, &ctx, &HashMap::new())?);
                            }
                        }
                        if let Some(t) = &f.ret {
                            f.ret = Some(resolver.resolve_type(t, &ctx, &HashMap::new())?);
                        }
                        Ok(())
                    };
                if let Some(ctor) = &mut class.ctor {
                    resolve_sig(&mut resolver, ctor)?;
                }
                for method in &mut class.methods {
                    resolve_sig(&mut resolver, method)?;
                }
                resolver.classes.insert(full.clone(), class.clone());
                if unit.info.shapes.contains(&c.name) {
                    resolver.shapes.insert(full.clone());
                    resolver.shape_order.push(full.clone());
                    resolver.shape_fields.insert(
                        full.clone(),
                        class
                            .fields
                            .iter()
                            .map(|f| (f.name.clone(), f.ty.clone()))
                            .collect(),
                    );
                }
                pending_classes.push((full, class, ctx.clone()));
            }
        }
    }
    // Sygnatury funkcji i stałych modułowych.
    for &idx in &state.completion {
        let loaded = &state.units[idx];
        let unit = loaded.unit.as_ref().expect("loaded unit");
        let ctx = ctxs[&idx].clone();
        for item in &unit.program.items {
            match item {
                Item::Function(f) => {
                    let full = format!("{}{}", loaded.prefix, f.name);
                    if resolver.fns.contains_key(&full)
                        || resolver.gen_fns.contains_key(&full)
                        || resolver.classes.contains_key(&full)
                        || resolver.gen_classes.contains_key(&full)
                    {
                        return Err(format!("duplicate function '{}'", f.name));
                    }
                    let mut function = f.clone();
                    function.name = full.clone();
                    for (_, ty) in &mut function.params {
                        if let Some(t) = ty {
                            *ty = Some(resolver.resolve_type(t, &ctx, &HashMap::new())?);
                        }
                    }
                    if let Some(t) = &function.ret {
                        function.ret = Some(resolver.resolve_type(t, &ctx, &HashMap::new())?);
                    }
                    resolver.fns.insert(full.clone(), function.clone());
                    pending_fns.push((full, function, ctx.clone()));
                }
                Item::Stmt(Stmt::Let { name, ty, value }) if !loaded.is_entry => {
                    // Stała modułowa -> funkcja-getter geo__KONST[].
                    let full = format!("{}{name}", loaded.prefix);
                    if resolver.fns.contains_key(&full) || resolver.gen_fns.contains_key(&full) {
                        return Err(format!("duplicate module constant '{name}'"));
                    }
                    let ret = match ty {
                        Some(t) => Some(resolver.resolve_type(t, &ctx, &HashMap::new())?),
                        None => None,
                    };
                    resolver.consts.insert(full.clone());
                    let getter = Function::new(
                        full.clone(),
                        Vec::new(),
                        ret,
                        vec![Stmt::Return(Some(value.clone()))],
                    );
                    resolver.fns.insert(full.clone(), getter.clone());
                    pending_fns.push((full, getter, ctx.clone()));
                }
                Item::Stmt(stmt) => {
                    if loaded.is_entry {
                        entry_stmts.push(stmt.clone());
                    } else {
                        return Err(format!(
                            "module '{}': top-level statements are not allowed in a module; \
                             use let constants, fn, class, mould, import or use",
                            loaded.display
                        ));
                    }
                }
                Item::Class(_) => {}
            }
        }
    }
    // Ciała: stałe/funkcje/klasy w kolejności ładowania, potem instancje.
    let mut module_items: Vec<Item> = Vec::new();
    let mut entry_items: Vec<Item> = Vec::new();
    let entry_prefix = state.units[entry_idx].prefix.clone();
    for (full, function, ctx) in pending_fns {
        let body = resolver.rewrite_function_body(&function, &ctx, None, HashMap::new())?;
        let mut function = function;
        function.body = body;
        // Getter stałej bez adnotacji: typ zwracany z wartości.
        if resolver.consts.contains(&full) && function.ret.is_none() {
            if let Some(Stmt::Return(Some(value))) = function.body.first() {
                function.ret = resolver.infer(value, &HashMap::new());
            }
        }
        resolver.fns.insert(full.clone(), function.clone());
        if full.starts_with(&entry_prefix) && !full.contains("__") {
            entry_items.push(Item::Function(function));
        } else {
            module_items.push(Item::Function(function));
        }
    }
    for (full, mut class, ctx) in pending_classes {
        for field in &mut class.fields {
            if let Some(default) = &field.default {
                let body = BodyCtx {
                    ctx: ctx.clone(),
                    ret: None,
                    subst: HashMap::new(),
                };
                field.default = Some(resolver.rewrite_expr(default, &body, &HashMap::new())?);
            }
        }
        if let Some(ctor) = &mut class.ctor {
            let f = ctor.clone();
            ctor.body = resolver.rewrite_function_body(
                &f,
                &ctx,
                Some(Type::Named(full.clone())),
                HashMap::new(),
            )?;
        }
        for method in &mut class.methods {
            let f = method.clone();
            method.body = resolver.rewrite_function_body(
                &f,
                &ctx,
                Some(Type::Named(full.clone())),
                HashMap::new(),
            )?;
        }
        resolver.classes.insert(full.clone(), class.clone());
        if !full.contains("__") {
            entry_items.push(Item::Class(class));
        } else {
            module_items.push(Item::Class(class));
        }
    }
    // Instrukcje główne pliku wejściowego.
    let entry_ctx = ctxs[&entry_idx].clone();
    let entry_body = BodyCtx {
        ctx: entry_ctx,
        ret: None,
        subst: HashMap::new(),
    };
    let mut entry_env: HashMap<String, Type> = HashMap::new();
    let rewritten_entry = resolver.rewrite_stmts(&entry_stmts, &entry_body, &mut entry_env)?;
    resolver.drain_instances()?;
    // Składanie: moduły, instancje generyczne, plik główny.
    let mut items = module_items;
    for mono in &resolver.mono_order {
        if let Some(class) = resolver.classes.get(mono) {
            items.push(Item::Class(class.clone()));
        } else if let Some(f) = resolver.fns.get(mono) {
            items.push(Item::Function(f.clone()));
        }
    }
    items.extend(entry_items);
    items.extend(rewritten_entry.into_iter().map(Item::Stmt));
    // Informacje: manifest z pliku głównego, capability suma,
    // kształty po monomorfizacji, załadowane moduły.
    let entry_unit = state.units[entry_idx].unit.as_ref().expect("entry unit");
    let mut info = SourceInfo {
        manifest_name: entry_unit.info.manifest_name.clone(),
        manifest_version: entry_unit.info.manifest_version.clone(),
        capabilities: Vec::new(),
        shapes: resolver.shape_order.clone(),
        modules: Vec::new(),
    };
    for &idx in &state.completion {
        let loaded = &state.units[idx];
        let unit = loaded.unit.as_ref().expect("loaded unit");
        for cap in &unit.info.capabilities {
            if !info.capabilities.contains(cap) {
                info.capabilities.push(cap.clone());
            }
        }
        if !loaded.is_entry {
            info.modules.push(loaded.display.clone());
        }
    }
    Ok((Program { items }, info, resolver.shape_fields.clone()))
}

/// Parsuje źródło i zwraca też manifest/capability/kształty mould.
/// Generyki są monomorfizowane; `import`/`use` w samym stringu daje
/// jasny błąd (brak katalogu) — użyj `parse_file_with_info` albo
/// `parse_with_modules`.
pub fn parse_with_info(source: &str) -> Result<(Program, SourceInfo, ShapeFields), String> {
    resolve_program(source, ModuleLoader::None, None)
}

/// Jak `parse_with_info`, ale moduły pochodzą z mapy w pamięci:
/// nazwy `geo` / `geo.punkt` -> źródło modułu.
#[allow(dead_code)]
pub fn parse_with_modules(
    source: &str,
    modules: &[(String, String)],
) -> Result<(Program, SourceInfo, ShapeFields), String> {
    resolve_program(source, ModuleLoader::Memory(modules), None)
}

/// Jak `parse_with_info`, ale `import geo;` ładuje `geo.mould`
/// (albo `geo/mod.mould`) względem katalogu `base_dir`.
#[allow(dead_code)]
pub fn parse_with_info_at(
    source: &str,
    base_dir: &Path,
) -> Result<(Program, SourceInfo, ShapeFields), String> {
    resolve_program(
        source,
        ModuleLoader::Dir(base_dir.to_path_buf()),
        Some(base_dir.to_path_buf()),
    )
}

/// Parsuje plik główny; moduły ładowane względem jego katalogu
/// i tylko z jego drzewa katalogów.
#[allow(dead_code)]
pub fn parse_file_with_info(path: &Path) -> Result<(Program, SourceInfo, ShapeFields), String> {
    let source = read_bounded_source(path)?;
    let base = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    parse_with_info_at(&source, &base)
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
                "list",
                "bool",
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
                    "list",
                    "bool",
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
        // Sama referencja do funkcji capability (alias
        // `let f = read_file;`, przekazanie jako argument) też
        // jest użyciem: bez tego alias omijał deklarację.
        Expr::Var(name) => {
            if let Some((_, cap)) = CAPABILITY_CALLS.iter().find(|(n, _)| n == name) {
                if !caps.iter().any(|c| c == cap) {
                    return Err(format!(
                        "capability error: '{name}' requires declared capability '{cap}'"
                    ));
                }
            }
        }
        Expr::Interp(parts) => {
            for part in parts {
                if let Part::Expr(inner) = part {
                    check_capabilities_expr(inner, caps, shapes)?;
                }
            }
        }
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

/// Wywołania capability używane w programie (bez własnych funkcji
/// o tych nazwach): do helperów Rust i odmowy dla języków bez nich.
pub(crate) fn capability_calls_used(program: &Program) -> Vec<&'static str> {
    let called = called_names(program);
    let user_defined: HashSet<&str> = program
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Function(f) => Some(f.name.as_str()),
            _ => None,
        })
        .collect();
    CAPABILITY_CALLS
        .iter()
        .filter(|(name, _)| called.contains(*name) && !user_defined.contains(name))
        .map(|(name, _)| *name)
        .collect()
}

/// Dokleja implementacje helperów capability do wygenerowanego
/// Rusta (inaczej read_file/exec_cmd były niezdefiniowane).
pub(crate) fn append_capability_helpers(program: &Program, rust: String) -> String {
    let helpers: Vec<&str> = capability_calls_used(program)
        .iter()
        .filter_map(|name| capability_helper(name))
        .collect();
    if helpers.is_empty() {
        rust
    } else {
        format!(
            "// MOULD capability helpers (declared permissions only)\n{}\n{rust}",
            helpers.join("\n")
        )
    }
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
            // Referencja-alias i interpolacja też są użyciem nazwy
            // (helper capability musi trafić do wygenerowanego kodu).
            Expr::Var(name) => {
                out.insert(name.clone());
            }
            Expr::Interp(parts) => {
                for part in parts {
                    if let Part::Expr(inner) = part {
                        from_expr(inner, out);
                    }
                }
            }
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
                for field in &c.fields {
                    if let Some(default) = &field.default {
                        from_expr(default, &mut out);
                    }
                }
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
/// Generyki monomorfizowane; `import` wymaga pliku albo modułów
/// w pamięci (`compile_file_to_rust`, `compile_to_rust_with_modules`).
#[allow(dead_code)]
pub fn compile_to_rust(source: &str) -> Result<String, String> {
    compile_resolved(parse_with_info(source)?)
}

/// Jak `compile_to_rust`, z modułami w pamięci (`geo` -> źródło).
#[allow(dead_code)]
pub fn compile_to_rust_with_modules(
    source: &str,
    modules: &[(String, String)],
) -> Result<String, String> {
    compile_resolved(parse_with_modules(source, modules)?)
}

/// Kompiluje plik główny MOULD do Rusta; `import geo;` ładuje
/// `geo.mould`/`geo/mod.mould` z drzewa katalogu pliku.
#[allow(dead_code)]
pub fn compile_file_to_rust(path: &Path) -> Result<String, String> {
    compile_resolved(parse_file_with_info(path)?)
}

fn compile_resolved(resolved: (Program, SourceInfo, ShapeFields)) -> Result<String, String> {
    let (mut program, info, shapes) = resolved;
    check(&program)?;
    for item in &program.items {
        match item {
            Item::Function(f) => check_capabilities_stmts(&f.body, &info.capabilities, &shapes)?,
            Item::Class(c) => {
                // Domyślne wartości pól też wykonują kod przy
                // konstrukcji: bez tego read_file w polu klasy
                // omijał deklarację capability.
                for field in &c.fields {
                    if let Some(default) = &field.default {
                        check_capabilities_expr(default, &info.capabilities, &shapes)?;
                    }
                }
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
    Ok(rust)
}

/// Frontend Translations: źródło MOULD -> IR z walidacją kształtów,
/// typów i capability, monomorfizacją generyków. `fn main` dostaje
/// wywołanie najwyższego poziomu, jak w kompilatorze mouldc, żeby
/// każdy język docelowy uruchamiał program. Sam string nie ma
/// katalogu, więc `import` wymaga `parse_program_at`/`_file`/
/// `_with_modules`.
pub fn parse_program(source: &str) -> Result<Program, Error> {
    finish_program(parse_with_info(source).map_err(|e| Error::msg(&e))?)
}

/// Jak `parse_program`, z modułami w pamięci (`geo` -> źródło).
pub fn parse_program_with_modules(
    source: &str,
    modules: &[(String, String)],
) -> Result<Program, Error> {
    finish_program(parse_with_modules(source, modules).map_err(|e| Error::msg(&e))?)
}

/// Jak `parse_program`, ale `import geo;` ładuje `geo.mould`
/// względem katalogu `base_dir`.
pub fn parse_program_at(source: &str, base_dir: &Path) -> Result<Program, Error> {
    finish_program(parse_with_info_at(source, base_dir).map_err(|e| Error::msg(&e))?)
}

/// Parsuje plik główny MOULD; moduły z drzewa jego katalogu.
pub fn parse_program_file(path: &Path) -> Result<Program, Error> {
    finish_program(parse_file_with_info(path).map_err(|e| Error::msg(&e))?)
}

fn finish_program(resolved: (Program, SourceInfo, ShapeFields)) -> Result<Program, Error> {
    let (mut program, info, shapes) = resolved;
    check(&program).map_err(|e| Error::msg(&e))?;
    for item in &program.items {
        match item {
            Item::Function(f) => {
                check_capabilities_stmts(&f.body, &info.capabilities, &shapes)
                    .map_err(|e| Error::msg(&e))?;
            }
            Item::Class(c) => {
                for field in &c.fields {
                    if let Some(default) = &field.default {
                        check_capabilities_expr(default, &info.capabilities, &shapes)
                            .map_err(|e| Error::msg(&e))?;
                    }
                }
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
            // Znaki sterujące i separatory linii: \u{...} zamiast
            // surowych bajtów w wygenerowanym źródle MOULD.
            c if (c as u32) < 0x20
                || c as u32 == 0x7f
                || matches!(c, '\u{2028}' | '\u{2029}' | '\u{85}') =>
            {
                out.push_str(&format!("\\u{{{:x}}}", c as u32))
            }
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
            format!("[{} {} {}]", expr(a)?, op.as_str(), expr(b)?)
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
        Stmt::Comment(text) => {
            // Komentarz z IR nie może wstrzyknąć nowej linii kodu
            // do wygenerowanego MOULD (LF/CR/U+2028/bidi).
            let clean: String = text
                .trim_start_matches(['/', '#', ' '])
                .chars()
                .map(|c| {
                    if (c as u32) < 0x20
                        || c as u32 == 0x7f
                        || matches!(
                            c,
                            '\u{2028}'
                                | '\u{2029}'
                                | '\u{85}'
                                | '\u{202a}'..='\u{202e}'
                                | '\u{2066}'..='\u{2069}'
                        )
                    {
                        ' '
                    } else {
                        c
                    }
                })
                .collect();
            format!("{pad}// {clean}\n")
        }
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
    // Ta sama walidacja IR co dla pozostałych języków: ręcznie
    // zbudowane IR nie wstrzyknie kodu przez identyfikatory/
    // operatory ani nie przepełni stosu emittera.
    crate::emit::validate_program(program)?;
    let mut out = String::new();
    // Capability z wywołań w programie -> manifest w źródle.
    // Własna funkcja o nazwie read_file to nie builtin: bez tego
    // tłumaczenie dopisywało uprawnienie fs_read (pranie capability).
    let called = called_names(program);
    let user_defined: HashSet<&str> = program
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Function(f) => Some(f.name.as_str()),
            _ => None,
        })
        .collect();
    let mut caps: Vec<&str> = Vec::new();
    for (name, cap) in CAPABILITY_CALLS {
        if called.contains(*name) && !user_defined.contains(name) && !caps.contains(cap) {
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
    if out.len() > crate::MAX_OUTPUT_BYTES {
        return Err(Error::msg("output too large"));
    }
    Ok(out)
}

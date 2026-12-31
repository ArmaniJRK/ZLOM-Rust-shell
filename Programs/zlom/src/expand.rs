//! Ekspansja słów: nawiasy klamrowe, tylda, zmienne, parametry pozycyjne,
//! tablice, podstawienie komendy `$(...)`, arytmetyka `$((...))`,
//! dzielenie na pola (IFS) i glob.
//!
//! Kolejność jak w bashu: `{a,b}` (tylko niecytowane), `~` na początku
//! słowa, potem `$VAR`/`${...}`/`$@`/`${arr[@]}`/`$(...)`/`$((...))`,
//! dzielenie niecytowanych wyników na pola po IFS, na końcu glob
//! (`* ? [...]`, też w każdym komponencie ścieżki i `**` rekurencyjnie).
//! Brak dopasowania glob zostawia wzorzec literalnie, jak w sh.
//! `"$@"` i `"${arr[@]}"` dają osobne pola na element, pusta tablica
//! daje zero pól nawet w cudzysłowie.

use crate::lexer::{lex_fragment, Part, Word};
use crate::shell::Shell;

struct Field {
    text: String,
    glob: bool,
}

/// Wynik ekspansji części słowa: jedna wartość albo wiele (`$@`, `${arr[@]}`).
enum Expanded {
    Single(String),
    Multi(Vec<String>),
}

/// Rozwija słowo do listy pól (argumentów). Może dać zero pól,
/// np. samo `$NIE_ISTNIEJE` bez cudzysłowu.
pub fn expand_word(shell: &mut Shell, word: &Word) -> Vec<String> {
    const MAX_FIELDS: usize = 100_000;
    const MAX_FIELD_BYTES: usize = 64 * 1024 * 1024;
    let mut out = Vec::new();
    let mut total_bytes = 0usize;
    for variant in brace_expand(word) {
        let fields = expand_fields(shell, &variant);
        for field in fields {
            let values = if field.glob && has_glob_chars(&field.text) {
                let matches = glob(&field.text);
                if matches.is_empty() {
                    vec![field.text]
                } else {
                    matches
                }
            } else {
                vec![field.text]
            };
            for value in values {
                total_bytes = total_bytes.saturating_add(value.len());
                if out.len() >= MAX_FIELDS || total_bytes > MAX_FIELD_BYTES {
                    set_expand_error(
                        shell,
                        "ekspansja przekracza limit pól/rozmiaru argumentów".to_string(),
                    );
                    return out;
                }
                out.push(value);
            }
        }
    }
    out
}

/// Rozwija słowo do jednego stringa (wartość przypisania, cel
/// przekierowania, słowo w `case`): bez dzielenia na pola, bez glob
/// i bez nawiasów klamrowych, jak w bashu dla przypisań.
pub fn expand_word_single(shell: &mut Shell, word: &Word) -> String {
    let mut out = String::new();
    for (idx, part) in word.parts.iter().enumerate() {
        if idx == 0 {
            if let Part::Lit {
                text,
                quoted: false,
            } = part
            {
                out.push_str(&expand_tilde(shell, text, true));
                continue;
            }
        }
        match eval_part(shell, part) {
            Expanded::Single(value) => out.push_str(&value),
            Expanded::Multi(values) => out.push_str(&values.join(" ")),
        }
    }
    out
}

/// Rozwija wzorzec `case`/`[[ == ]]`: cytowane znaki glob są literalne
/// (escapowane `\` dla [`pattern_match`]), niecytowane działają jak wzorzec,
/// a wzorzec z rozwinięcia zmiennej też działa (jak w bashu).
pub fn expand_pattern(shell: &mut Shell, word: &Word) -> String {
    let mut out = String::new();
    for part in &word.parts {
        let quoted = part_quoted(part);
        match eval_part(shell, part) {
            Expanded::Single(value) => {
                if quoted {
                    out.push_str(&escape_pattern(&value));
                } else {
                    out.push_str(&value);
                }
            }
            Expanded::Multi(values) => {
                let joined = values.join(" ");
                if quoted {
                    out.push_str(&escape_pattern(&joined));
                } else {
                    out.push_str(&joined);
                }
            }
        }
    }
    out
}

fn part_quoted(part: &Part) -> bool {
    match part {
        Part::Lit { quoted, .. }
        | Part::Var { quoted, .. }
        | Part::Param { quoted, .. }
        | Part::Special { quoted, .. }
        | Part::CmdSub { quoted, .. }
        | Part::Arith { quoted, .. } => *quoted,
        Part::ArrayLit { .. } | Part::ProcSub { .. } => false,
    }
}

fn escape_pattern(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if matches!(
            c,
            '*' | '?' | '[' | ']' | '\\' | '(' | ')' | '|' | '@' | '!' | '+'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Budowniczy pól: bieżące pole plus domknięte.
struct FieldBuilder {
    fields: Vec<Field>,
    current: Option<Field>,
}

impl FieldBuilder {
    fn new() -> Self {
        FieldBuilder {
            fields: Vec::new(),
            current: None,
        }
    }

    fn ensure_current(&mut self) -> &mut Field {
        self.current.get_or_insert_with(|| Field {
            text: String::new(),
            glob: false,
        })
    }

    fn close_current(&mut self) {
        if let Some(field) = self.current.take() {
            self.fields.push(field);
        }
    }

    /// Tekst cytowany: dokleja do bieżącego pola, bez dzielenia i globu.
    /// Nawet pusty tekst tworzy pole (`""` to jeden pusty argument).
    fn push_quoted(&mut self, text: &str) {
        self.ensure_current().text.push_str(text);
    }

    /// Tekst niecytowany: dzielenie po IFS, znaki glob oznaczają pole.
    fn push_unquoted(&mut self, shell: &Shell, text: &str) {
        let ifs = ifs_chars(shell);
        if ifs.is_empty() {
            if !text.is_empty() {
                let field = self.ensure_current();
                field.text.push_str(text);
                if has_glob_chars(text) {
                    field.glob = true;
                }
            }
            return;
        }
        let text_chars: Vec<char> = text.chars().collect();
        for (idx, c) in text_chars.iter().copied().enumerate() {
            if ifs.contains(&c) {
                if c == ' ' || c == '\t' || c == '\n' {
                    // Biały IFS: ciągi zwijają się, brzegowe nie robią pól.
                    self.close_current();
                } else {
                    // Inny znak IFS to twardy separator: `a::b` (IFS=:) ma
                    // puste pole w środku.
                    let field = self.current.take().unwrap_or(Field {
                        text: String::new(),
                        glob: false,
                    });
                    self.fields.push(field);
                }
            } else {
                let field = self.ensure_current();
                field.text.push(c);
                if matches!(c, '*' | '?' | '[')
                    || (matches!(c, '@' | '!' | '+') && text_chars.get(idx + 1) == Some(&'('))
                {
                    field.glob = true;
                }
            }
        }
    }

    fn push_expanded(&mut self, shell: &Shell, expanded: Expanded, quoted: bool) {
        match expanded {
            Expanded::Single(value) => {
                if quoted {
                    self.push_quoted(&value);
                } else {
                    self.push_unquoted(shell, &value);
                }
            }
            Expanded::Multi(values) => {
                if quoted {
                    // "$@" / "${arr[@]}": element = pole; pierwszy dokleja
                    // się do prefiksu, ostatni zostaje otwarty na sufiks.
                    // Pusta lista nie tworzy pola.
                    for (idx, value) in values.iter().enumerate() {
                        if idx == 0 {
                            self.push_quoted(value);
                        } else {
                            self.close_current();
                            self.current = Some(Field {
                                text: value.clone(),
                                glob: false,
                            });
                        }
                    }
                } else {
                    // Bez cudzysłowu każdy element dzieli się po IFS,
                    // a granica elementu jest granicą pola.
                    for (idx, value) in values.iter().enumerate() {
                        if idx > 0 {
                            self.close_current();
                        }
                        self.push_unquoted(shell, value);
                    }
                }
            }
        }
    }

    fn finish(mut self) -> Vec<Field> {
        self.close_current();
        self.fields
    }
}

fn expand_fields(shell: &mut Shell, word: &Word) -> Vec<Field> {
    let mut builder = FieldBuilder::new();
    for (idx, part) in word.parts.iter().enumerate() {
        if idx == 0 {
            if let Part::Lit {
                text,
                quoted: false,
            } = part
            {
                if let Some((home, rest)) = split_tilde(shell, text) {
                    builder.push_quoted(&home);
                    if !rest.is_empty() {
                        builder.push_unquoted(shell, &rest);
                    }
                    continue;
                }
            }
        }
        let quoted = part_quoted(part);
        let expanded = eval_part(shell, part);
        builder.push_expanded(shell, expanded, quoted);
    }
    builder.finish()
}

pub fn ifs_chars(shell: &Shell) -> Vec<char> {
    match shell.vars.get("IFS") {
        Some(ifs) => ifs.chars().collect(),
        None => vec![' ', '\t', '\n'],
    }
}

/// Pierwszy znak IFS (do łączenia `$*` / `${arr[*]}`); brak IFS = spacja,
/// pusty IFS = łączenie bez separatora.
fn ifs_joiner(shell: &Shell) -> String {
    match shell.vars.get("IFS") {
        Some(ifs) => ifs
            .chars()
            .next()
            .map(|c| c.to_string())
            .unwrap_or_default(),
        None => " ".to_string(),
    }
}

/// Katalog domowy użytkownika z /etc/passwd (~user). Brak wpisu
/// (albo brak pliku, np. Android) = None i tylda zostaje literalna,
/// jak w bashu dla nieznanego użytkownika.
fn user_home(user: &str) -> Option<String> {
    let passwd =
        crate::secure_io::read_capped_string(std::path::Path::new("/etc/passwd"), 4 * 1024 * 1024)
            .ok()?;
    for line in passwd.lines() {
        let mut fields = line.split(':');
        if fields.next() == Some(user) {
            // name:passwd:uid:gid:gecos:home:shell
            return fields.nth(4).map(|home| home.to_string());
        }
    }
    None
}

/// Tylda na początku tekstu: `~`, `~/...`, `~user[/...]`,
/// `~+[/...]` (PWD), `~-[/...]` (OLDPWD). Zwraca (katalog, reszta
/// z wiodącym `/` albo pusta). Nieznany user / brak OLDPWD = None.
fn split_tilde(shell: &Shell, text: &str) -> Option<(String, String)> {
    let rest = text.strip_prefix('~')?;
    let (name, tail) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    let home = match name {
        "" => shell.get_var("HOME")?.to_string(),
        "+" => shell.get_var("PWD")?.to_string(),
        "-" => shell.get_var("OLDPWD")?.to_string(),
        user if user
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')) =>
        {
            user_home(user)?
        }
        _ => return None,
    };
    Some((home, tail.to_string()))
}

fn expand_tilde(shell: &Shell, text: &str, after_colon: bool) -> String {
    let expand_one = |part: &str| match split_tilde(shell, part) {
        Some((home, rest)) => format!("{home}{rest}"),
        None => part.to_string(),
    };
    if after_colon {
        // Przypisanie: tylda też po każdym `:` (PATH=~/bin:~root/bin).
        text.split(':')
            .map(expand_one)
            .collect::<Vec<_>>()
            .join(":")
    } else {
        expand_one(text)
    }
}

fn eval_part(shell: &mut Shell, part: &Part) -> Expanded {
    match part {
        Part::Lit { text, .. } => Expanded::Single(text.clone()),
        Part::Var { name, .. } => {
            if shell.nounset && !shell.is_set(name) {
                set_expand_error(shell, format!("{name}: zmienna nieustawiona"));
            }
            if let Some(value) = shell.dynamic_var(name) {
                return Expanded::Single(value);
            }
            Expanded::Single(shell.get_var(name).unwrap_or("").to_string())
        }
        Part::Special { kind, .. } => eval_special(shell, *kind),
        Part::Param { raw, .. } => eval_param(shell, raw),
        Part::CmdSub { script, .. } => Expanded::Single(crate::exec::run_cmdsub(shell, script)),
        Part::Arith { expr, .. } => match crate::arith::eval(shell, expr) {
            Ok(value) => Expanded::Single(value.to_string()),
            Err(msg) => {
                set_expand_error(shell, msg);
                Expanded::Single(String::new())
            }
        },
        Part::ProcSub { script, output } => {
            Expanded::Single(crate::exec::run_procsub(shell, script, *output))
        }
        Part::ArrayLit { elems } => {
            // Poza przypisaniem tablicy (np. jako argument) łączymy spacją.
            let values: Vec<String> = elems.iter().map(|e| expand_word_single(shell, e)).collect();
            Expanded::Single(values.join(" "))
        }
    }
}

fn set_expand_error(shell: &mut Shell, msg: String) {
    if shell.expand_error.is_none() {
        shell.expand_error = Some(msg);
    }
}

fn eval_special(shell: &mut Shell, kind: char) -> Expanded {
    match kind {
        '?' => Expanded::Single(shell.last_status.to_string()),
        '$' => Expanded::Single(shell.pid.to_string()),
        '#' => Expanded::Single(shell.positional().len().to_string()),
        '@' => Expanded::Multi(shell.positional().to_vec()),
        '*' => Expanded::Single(shell.positional().join(&ifs_joiner(shell))),
        '!' => Expanded::Single(
            shell
                .last_bg_pid
                .map(|pid| pid.to_string())
                .unwrap_or_default(),
        ),
        '-' => {
            let mut flags = String::new();
            if shell.interactive {
                flags.push('i');
            }
            if shell.errexit {
                flags.push('e');
            }
            if shell.nounset {
                flags.push('u');
            }
            if shell.xtrace {
                flags.push('x');
            }
            Expanded::Single(flags)
        }
        '_' => Expanded::Single(shell.get_var("_").unwrap_or("").to_string()),
        '0' => Expanded::Single(shell.arg0.clone()),
        '1'..='9' => {
            let index = kind.to_digit(10).unwrap() as usize;
            Expanded::Single(
                shell
                    .positional()
                    .get(index - 1)
                    .cloned()
                    .unwrap_or_default(),
            )
        }
        _ => Expanded::Single(String::new()),
    }
}

// ---------------------------------------------------------------------------
// ${...} — parametry, tablice, operatory
// ---------------------------------------------------------------------------

struct BaseVal {
    expanded: Expanded,
    is_set: bool,
    is_null: bool,
}

fn eval_param(shell: &mut Shell, raw: &str) -> Expanded {
    let raw = raw.trim();
    // Samodzielne parametry specjalne.
    match raw {
        "#" => return Expanded::Single(shell.positional().len().to_string()),
        "@" => return Expanded::Multi(shell.positional().to_vec()),
        "*" => return Expanded::Single(shell.positional().join(&ifs_joiner(shell))),
        "?" | "$" | "!" | "-" | "_" => return eval_special(shell, raw.chars().next().unwrap()),
        _ => {}
    }
    // ${#nazwa}, ${#arr[@]}, ${#@} — długość / liczba elementów.
    if let Some(rest) = raw.strip_prefix('#') {
        if is_length_target(rest) {
            return Expanded::Single(param_length(shell, rest).to_string());
        }
    }
    // ${!arr[@]} — indeksy; ${!nazwa} — pośrednio; ${!prefiks*} — nazwy.
    if let Some(rest) = raw.strip_prefix('!') {
        if let Some(value) = eval_indirect(shell, rest) {
            return value;
        }
    }

    let (name, subscript, rest) = match parse_param_head(raw) {
        Some(parts) => parts,
        None => {
            set_expand_error(shell, format!("złe podstawienie: ${{{raw}}}"));
            return Expanded::Single(String::new());
        }
    };
    let base = base_value(shell, &name, subscript.as_deref());

    if rest.is_empty() {
        if shell.nounset && !base.is_set {
            set_expand_error(shell, format!("{name}: zmienna nieustawiona"));
        }
        return base.expanded;
    }

    // Operatory z wartością domyślną/alternatywną/błędem.
    for (op, colon) in [
        (":-", true),
        (":=", true),
        (":?", true),
        (":+", true),
        ("-", false),
        ("=", false),
        ("?", false),
        ("+", false),
    ] {
        if let Some(word_text) = rest.strip_prefix(op) {
            let missing = if colon {
                !base.is_set || base.is_null
            } else {
                !base.is_set
            };
            let kind = op.chars().last().unwrap();
            return match kind {
                '-' => {
                    if missing {
                        Expanded::Single(expand_fragment(shell, word_text))
                    } else {
                        base.expanded
                    }
                }
                '=' => {
                    if missing {
                        let value = expand_fragment(shell, word_text);
                        assign_param(shell, &name, subscript.as_deref(), &value);
                        Expanded::Single(value)
                    } else {
                        base.expanded
                    }
                }
                '?' => {
                    if missing {
                        let msg = if word_text.is_empty() {
                            format!("{name}: parametr pusty albo nieustawiony")
                        } else {
                            format!("{name}: {}", expand_fragment(shell, word_text))
                        };
                        set_expand_error(shell, msg);
                        Expanded::Single(String::new())
                    } else {
                        base.expanded
                    }
                }
                '+' => {
                    if missing {
                        Expanded::Single(String::new())
                    } else {
                        Expanded::Single(expand_fragment(shell, word_text))
                    }
                }
                _ => unreachable!(),
            };
        }
    }

    // ${x:offset[:length]} — wycinek; ${arr[@]:offset:length} — fragment tablicy.
    if let Some(slice) = rest.strip_prefix(':') {
        return eval_slice(shell, base.expanded, slice);
    }

    // ${x#wzorzec} ${x##wzorzec} ${x%wzorzec} ${x%%wzorzec}
    for (op, longest, prefix) in [
        ("##", true, true),
        ("#", false, true),
        ("%%", true, false),
        ("%", false, false),
    ] {
        if let Some(pattern_text) = rest.strip_prefix(op) {
            let pattern = expand_fragment_pattern(shell, pattern_text);
            let value = single_of(base.expanded);
            return Expanded::Single(trim_pattern(&value, &pattern, longest, prefix));
        }
    }

    // ${x/wzorzec/zamiana} i ${x//.../...}, ${x/#.../...}, ${x/%.../...}
    if let Some(replace) = rest.strip_prefix('/') {
        let (global, replace) = match replace.strip_prefix('/') {
            Some(r) => (true, r),
            None => (false, replace),
        };
        let (anchor, replace) = if let Some(r) = replace.strip_prefix('#') {
            (Some(true), r)
        } else if let Some(r) = replace.strip_prefix('%') {
            (Some(false), r)
        } else {
            (None, replace)
        };
        let (pattern_text, replacement_text) = split_unescaped_slash(replace);
        let pattern = expand_fragment_pattern(shell, &pattern_text);
        let replacement = expand_fragment(shell, &replacement_text);
        return match base.expanded {
            Expanded::Single(value) => Expanded::Single(replace_pattern(
                &value,
                &pattern,
                &replacement,
                global,
                anchor,
            )),
            Expanded::Multi(values) => Expanded::Multi(
                values
                    .iter()
                    .map(|v| replace_pattern(v, &pattern, &replacement, global, anchor))
                    .collect(),
            ),
        };
    }

    // ${x^^} ${x,,} ${x^} ${x,} — wielkość liter, opcjonalnie tylko
    // znaki pasujące do wzorca: ${x^^l}, ${x,,[A-M]}.
    if rest.starts_with('^') || rest.starts_with(',') {
        let upper = rest.starts_with('^');
        let all = rest.len() >= 2 && rest.chars().nth(1) == rest.chars().next();
        let pattern_text = if all { &rest[2..] } else { &rest[1..] };
        let pattern = if pattern_text.is_empty() {
            None
        } else {
            Some(expand_fragment_pattern(shell, pattern_text))
        };
        let value = single_of(base.expanded);
        return Expanded::Single(change_case(&value, upper, all, pattern.as_deref()));
    }

    // ${x@Q} ${x@E} — cytowanie / sekwencje ucieczki.
    if let Some(op) = rest.strip_prefix('@') {
        let value = single_of(base.expanded);
        return Expanded::Single(match op {
            "Q" => quote_single(&value),
            "E" => interpret_escapes(&value),
            _ => value,
        });
    }

    set_expand_error(shell, format!("złe podstawienie: ${{{raw}}}"));
    Expanded::Single(String::new())
}

fn single_of(expanded: Expanded) -> String {
    match expanded {
        Expanded::Single(value) => value,
        Expanded::Multi(values) => values.join(" "),
    }
}

fn is_length_target(rest: &str) -> bool {
    if rest == "@" || rest == "*" {
        return true;
    }
    let (name, _subscript, tail) = match parse_param_head(rest) {
        Some(parts) => parts,
        None => return false,
    };
    tail.is_empty()
        && (crate::lexer::is_valid_name(&name)
            || (!name.is_empty() && name.chars().all(|c| c.is_ascii_digit())))
}

fn param_length(shell: &mut Shell, rest: &str) -> usize {
    if rest == "@" || rest == "*" {
        return shell.positional().len();
    }
    let (name, subscript, _) = parse_param_head(rest).unwrap();
    match subscript.as_deref() {
        Some("@") | Some("*") => {
            if name.chars().all(|c| c.is_ascii_digit()) {
                shell.positional().len()
            } else {
                let resolved = shell.resolve_name(&name);
                shell
                    .assoc
                    .get(&resolved)
                    .map(|m| m.len())
                    .or_else(|| shell.arrays.get(&resolved).map(|a| a.len()))
                    .unwrap_or(0)
            }
        }
        _ => {
            let base = base_value(shell, &name, subscript.as_deref());
            single_of(base.expanded).chars().count()
        }
    }
}

fn eval_indirect(shell: &mut Shell, rest: &str) -> Option<Expanded> {
    // ${!arr[@]} / ${!arr[*]} — indeksy tablicy.
    if let Some((name, subscript, tail)) = parse_param_head(rest) {
        if tail.is_empty() && matches!(subscript.as_deref(), Some("@") | Some("*")) {
            if name == "@" || name == "*" {
                let indices: Vec<String> = (1..=shell.positional().len())
                    .map(|i| i.to_string())
                    .collect();
                return Some(if subscript.as_deref() == Some("*") {
                    Expanded::Single(indices.join(&ifs_joiner(shell)))
                } else {
                    Expanded::Multi(indices)
                });
            }
            let resolved = shell.resolve_name(&name);
            let indices: Vec<String> = if let Some(map) = shell.assoc.get(&resolved) {
                // ${!map[@]} — klucze tablicy asocjacyjnej (posortowane).
                map.keys().cloned().collect()
            } else {
                shell
                    .arrays
                    .get(&resolved)
                    .map(|a| a.keys().map(|i| i.to_string()).collect())
                    .unwrap_or_default()
            };
            return Some(if subscript.as_deref() == Some("*") {
                Expanded::Single(indices.join(&ifs_joiner(shell)))
            } else {
                Expanded::Multi(indices)
            });
        }
        // ${!prefiks*} / ${!prefiks@} — nazwy zmiennych z prefiksem.
        if subscript.is_none() && (tail == "*" || tail == "@") {
            let mut names: Vec<String> = shell
                .vars
                .keys()
                .chain(shell.arrays.keys())
                .chain(shell.assoc.keys())
                .chain(shell.namerefs.keys())
                .filter(|n| n.starts_with(&name))
                .cloned()
                .collect();
            names.sort();
            names.dedup();
            return Some(if tail == "*" {
                Expanded::Single(names.join(&ifs_joiner(shell)))
            } else {
                Expanded::Multi(names)
            });
        }
        // ${!ref} dla namerefa: nazwa celu (jak w bashu).
        if subscript.is_none() && tail.is_empty() {
            if let Some(target) = shell.namerefs.get(&name) {
                return Some(Expanded::Single(target.clone()));
            }
        }
        // ${!nazwa} — wartość zmiennej, której nazwa jest wartością `nazwa`.
        if subscript.is_none() && tail.is_empty() && crate::lexer::is_valid_name(&name) {
            let target = shell.get_var(&name).unwrap_or("").to_string();
            if crate::lexer::is_valid_name(&target) {
                if let Some(value) = shell.dynamic_var(&target) {
                    return Some(Expanded::Single(value));
                }
                return Some(Expanded::Single(
                    shell.get_var(&target).unwrap_or("").to_string(),
                ));
            }
            return Some(Expanded::Single(String::new()));
        }
    }
    None
}

/// Dzieli głowę `${...}` na nazwę, opcjonalny indeks `[..]` i resztę
/// (operator). Nazwa to identyfikator, liczba (pozycyjny) albo `@`/`*`.
fn parse_param_head(raw: &str) -> Option<(String, Option<String>, String)> {
    let chars: Vec<char> = raw.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let mut i = 0;
    let name: String = if chars[0].is_ascii_digit() {
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
        }
        chars[..i].iter().collect()
    } else if chars[0] == '@' || chars[0] == '*' {
        i = 1;
        chars[0].to_string()
    } else if chars[0].is_ascii_alphabetic() || chars[0] == '_' {
        while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
            i += 1;
        }
        chars[..i].iter().collect()
    } else {
        return None;
    };
    let mut subscript = None;
    if i < chars.len() && chars[i] == '[' {
        // Indeks może zawierać zagnieżdżone nawiasy: arr[a[0]].
        let mut depth = 0i32;
        let start = i + 1;
        let mut j = i;
        while j < chars.len() {
            match chars[j] {
                '[' => depth += 1,
                ']' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            j += 1;
        }
        if j >= chars.len() {
            return None;
        }
        subscript = Some(chars[start..j].iter().collect());
        i = j + 1;
    }
    let rest: String = chars[i..].iter().collect();
    Some((name, subscript, rest))
}

fn base_value(shell: &mut Shell, name: &str, subscript: Option<&str>) -> BaseVal {
    // Parametry pozycyjne jako tablica: ${@[1]}, ${#@} itd.
    if name == "@" || name == "*" {
        let values = shell.positional().to_vec();
        return match subscript {
            Some("@") | None if name == "@" => BaseVal {
                is_set: !values.is_empty(),
                is_null: values.is_empty(),
                expanded: Expanded::Multi(values),
            },
            Some("*") | None => BaseVal {
                is_set: !values.is_empty(),
                is_null: values.is_empty(),
                expanded: Expanded::Single(values.join(&ifs_joiner(shell))),
            },
            Some(index_text) => {
                // ${@[1]} to $1 — indeksy pozycyjnych są od 1.
                let index = eval_index(shell, index_text);
                let value = index
                    .and_then(|idx| {
                        let resolved = if idx < 0 {
                            values.len() as i64 + idx + 1
                        } else {
                            idx
                        };
                        if resolved >= 1 {
                            values.get((resolved - 1) as usize).cloned()
                        } else {
                            None
                        }
                    })
                    .unwrap_or_default();
                BaseVal {
                    is_set: !value.is_empty(),
                    is_null: value.is_empty(),
                    expanded: Expanded::Single(value),
                }
            }
        };
    }
    if name.chars().all(|c| c.is_ascii_digit()) && !name.is_empty() {
        let index: usize = name.parse().unwrap_or(0);
        let value = if index == 0 {
            shell.arg0.clone()
        } else {
            shell
                .positional()
                .get(index - 1)
                .cloned()
                .unwrap_or_default()
        };
        let is_set = index == 0 || index <= shell.positional().len();
        return BaseVal {
            is_null: value.is_empty(),
            is_set,
            expanded: Expanded::Single(value),
        };
    }
    if subscript.is_none() {
        if let Some(value) = shell.dynamic_var(name) {
            return BaseVal {
                is_null: value.is_empty(),
                is_set: true,
                expanded: Expanded::Single(value),
            };
        }
    }
    // Nameref: ${ref[...]} czyta cel; tablica asocjacyjna ma własne
    // wartości/klucze zamiast indeksów liczbowych.
    if subscript.is_none() && shell.namerefs.contains_key(name) {
        let value = shell.get_var(name).unwrap_or("").to_string();
        return BaseVal {
            is_null: value.is_empty(),
            is_set: shell.is_set(name),
            expanded: Expanded::Single(value),
        };
    }
    let resolved_name = shell.resolve_name(name);
    let name = resolved_name.as_str();
    if let Some(map) = shell.assoc.get(name).cloned() {
        return match subscript {
            Some("@") => BaseVal {
                is_set: true,
                is_null: map.is_empty(),
                expanded: Expanded::Multi(map.values().cloned().collect()),
            },
            Some("*") => {
                let joined = map
                    .values()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(&ifs_joiner(shell));
                BaseVal {
                    is_set: true,
                    is_null: joined.is_empty(),
                    expanded: Expanded::Single(joined),
                }
            }
            Some(key_text) => {
                let key = expand_fragment(shell, key_text);
                let value = map.get(&key).cloned().unwrap_or_default();
                BaseVal {
                    is_set: map.contains_key(&key),
                    is_null: value.is_empty(),
                    expanded: Expanded::Single(value),
                }
            }
            None => {
                let value = map.get("0").cloned().unwrap_or_default();
                BaseVal {
                    is_set: true,
                    is_null: value.is_empty(),
                    expanded: Expanded::Single(value),
                }
            }
        };
    }
    match subscript {
        Some("@") => {
            let values: Vec<String> = shell
                .arrays
                .get(name)
                .map(|a| a.values().cloned().collect())
                .unwrap_or_default();
            // Skalar jako jednoelementowa lista: ${x[@]} dla x=abc daje abc.
            let values = if values.is_empty() && !shell.arrays.contains_key(name) {
                match shell.vars.get(name) {
                    Some(value) => vec![value.clone()],
                    None => Vec::new(),
                }
            } else {
                values
            };
            BaseVal {
                is_set: shell.is_set(name),
                is_null: values.is_empty(),
                expanded: Expanded::Multi(values),
            }
        }
        Some("*") => {
            let values: Vec<String> = shell
                .arrays
                .get(name)
                .map(|a| a.values().cloned().collect())
                .unwrap_or_default();
            let values = if values.is_empty() && !shell.arrays.contains_key(name) {
                match shell.vars.get(name) {
                    Some(value) => vec![value.clone()],
                    None => Vec::new(),
                }
            } else {
                values
            };
            let joined = values.join(&ifs_joiner(shell));
            BaseVal {
                is_set: shell.is_set(name),
                is_null: joined.is_empty(),
                expanded: Expanded::Single(joined),
            }
        }
        Some(index_text) => {
            let index = eval_index(shell, index_text)
                .and_then(|idx| crate::arith::resolve_index(shell, name, idx));
            let value = match index {
                Some(idx) => {
                    if let Some(array) = shell.arrays.get(name) {
                        array.get(&idx).cloned().unwrap_or_default()
                    } else if idx == 0 {
                        shell.vars.get(name).cloned().unwrap_or_default()
                    } else {
                        String::new()
                    }
                }
                None => String::new(),
            };
            let is_set = match index {
                Some(idx) => shell
                    .arrays
                    .get(name)
                    .map(|a| a.contains_key(&idx))
                    .unwrap_or(idx == 0 && shell.vars.contains_key(name)),
                None => false,
            };
            BaseVal {
                is_null: value.is_empty(),
                is_set,
                expanded: Expanded::Single(value),
            }
        }
        None => {
            // Oryginalna nazwa (nie rozwiązana) dla namerefa z celem
            // indeksowanym; dla zwykłej zmiennej to ta sama wartość.
            let value = shell.get_var(name).unwrap_or("").to_string();
            BaseVal {
                is_null: value.is_empty(),
                is_set: shell.is_set(name),
                expanded: Expanded::Single(value),
            }
        }
    }
}

fn eval_index(shell: &mut Shell, text: &str) -> Option<i64> {
    match crate::arith::eval(shell, text) {
        Ok(value) => Some(value),
        Err(msg) => {
            set_expand_error(shell, msg);
            None
        }
    }
}

fn assign_param(shell: &mut Shell, name: &str, subscript: Option<&str>, value: &str) {
    if shell.is_assoc(name) {
        if let Some(key_text) = subscript {
            if key_text != "@" && key_text != "*" {
                let key = expand_fragment(shell, key_text);
                shell.set_assoc_elem(name, &key, value);
                return;
            }
        }
    }
    match subscript {
        Some(index_text) if index_text != "@" && index_text != "*" => {
            if let Some(idx) = eval_index(shell, index_text)
                .and_then(|i| crate::arith::resolve_index(shell, name, i))
            {
                shell.set_array_elem(name, idx, value);
            }
        }
        _ => {
            let export = shell.exported.contains(name);
            shell.set_var(name, value, export);
        }
    }
}

fn expand_fragment(shell: &mut Shell, text: &str) -> String {
    match lex_fragment(text) {
        Ok(word) => expand_word_single(shell, &word),
        Err(e) => {
            set_expand_error(shell, e.message().to_string());
            String::new()
        }
    }
}

fn expand_fragment_pattern(shell: &mut Shell, text: &str) -> String {
    match lex_fragment(text) {
        Ok(word) => expand_pattern(shell, &word),
        Err(e) => {
            set_expand_error(shell, e.message().to_string());
            String::new()
        }
    }
}

fn eval_slice(shell: &mut Shell, expanded: Expanded, slice: &str) -> Expanded {
    // offset[:length], oba wyrażenia arytmetyczne; ujemny offset od końca
    // (w bashu wymaga spacji/nawiasu, tu przyjmujemy też wprost).
    let (offset_text, length_text) = split_slice(slice);
    let offset = match crate::arith::eval(shell, offset_text.trim()) {
        Ok(v) => v,
        Err(msg) => {
            set_expand_error(shell, msg);
            return Expanded::Single(String::new());
        }
    };
    let length = match length_text {
        Some(text) => match crate::arith::eval(shell, text.trim()) {
            Ok(v) => Some(v),
            Err(msg) => {
                set_expand_error(shell, msg);
                return Expanded::Single(String::new());
            }
        },
        None => None,
    };
    match expanded {
        Expanded::Single(value) => {
            let chars: Vec<char> = value.chars().collect();
            let (start, end) = slice_range(chars.len(), offset, length);
            Expanded::Single(chars[start..end].iter().collect())
        }
        Expanded::Multi(values) => {
            let (start, end) = slice_range(values.len(), offset, length);
            Expanded::Multi(values[start..end].to_vec())
        }
    }
}

fn split_slice(slice: &str) -> (&str, Option<&str>) {
    let mut depth = 0i32;
    for (idx, c) in slice.char_indices() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            ':' if depth == 0 => return (&slice[..idx], Some(&slice[idx + 1..])),
            _ => {}
        }
    }
    (slice, None)
}

fn slice_range(len: usize, offset: i64, length: Option<i64>) -> (usize, usize) {
    let start = if offset < 0 {
        (len as i64 + offset).max(0) as usize
    } else {
        (offset as usize).min(len)
    };
    let end = match length {
        None => len,
        Some(length) if length >= 0 => (start + length as usize).min(len),
        Some(length) => (len as i64 + length).max(start as i64) as usize,
    };
    (start, end.min(len))
}

fn trim_pattern(value: &str, pattern: &str, longest: bool, prefix: bool) -> String {
    let chars: Vec<char> = value.chars().collect();
    if prefix {
        let mut best: Option<usize> = None;
        for end in 0..=chars.len() {
            let candidate: String = chars[..end].iter().collect();
            if pattern_match(pattern, &candidate) {
                best = Some(end);
                if !longest {
                    break;
                }
            }
        }
        match best {
            Some(end) => chars[end..].iter().collect(),
            None => value.to_string(),
        }
    } else {
        let mut best: Option<usize> = None;
        for start in (0..=chars.len()).rev() {
            let candidate: String = chars[start..].iter().collect();
            if pattern_match(pattern, &candidate) {
                best = Some(start);
                if !longest {
                    break;
                }
            }
        }
        match best {
            Some(start) => chars[..start].iter().collect(),
            None => value.to_string(),
        }
    }
}

fn split_unescaped_slash(text: &str) -> (String, String) {
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\\' && i + 1 < chars.len() {
            i += 2;
            continue;
        }
        if chars[i] == '/' {
            return (chars[..i].iter().collect(), chars[i + 1..].iter().collect());
        }
        i += 1;
    }
    (text.to_string(), String::new())
}

fn replace_pattern(
    value: &str,
    pattern: &str,
    replacement: &str,
    global: bool,
    anchor: Option<bool>,
) -> String {
    if pattern.is_empty() {
        return value.to_string();
    }
    let chars: Vec<char> = value.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut replaced = false;
    while i < chars.len() {
        let can_match = match anchor {
            Some(true) => i == 0,
            Some(false) => true, // dopasowanie musi sięgać końca, sprawdzamy niżej
            None => true,
        };
        let mut matched_end: Option<usize> = None;
        if can_match && (global || !replaced) {
            // Najdłuższe dopasowanie od pozycji i (jak bash).
            for end in (i..=chars.len()).rev() {
                if anchor == Some(false) && end != chars.len() {
                    continue;
                }
                let candidate: String = chars[i..end].iter().collect();
                if !candidate.is_empty() && pattern_match(pattern, &candidate) {
                    matched_end = Some(end);
                    break;
                }
            }
        }
        match matched_end {
            Some(end) => {
                out.push_str(replacement);
                i = end;
                replaced = true;
                if anchor.is_some() {
                    break;
                }
            }
            None => {
                out.push(chars[i]);
                i += 1;
            }
        }
    }
    if anchor == Some(true) && replaced {
        out.extend(chars[i..].iter());
    }
    out
}

fn change_case(value: &str, upper: bool, all: bool, pattern: Option<&str>) -> String {
    let mut out = String::new();
    for (idx, c) in value.chars().enumerate() {
        let matches = pattern
            .map(|pattern| pattern_match(pattern, &c.to_string()))
            .unwrap_or(true);
        if (all || idx == 0) && matches {
            if upper {
                out.extend(c.to_uppercase());
            } else {
                out.extend(c.to_lowercase());
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub fn quote_single(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn interpret_escapes(value: &str) -> String {
    let mut out = String::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Nawiasy klamrowe {a,b} {1..9}
// ---------------------------------------------------------------------------

/// Rozwija `{a,b,c}`, `{1..10}`, `{a..z}` w niecytowanych literałach słowa.
/// Zwraca warianty słowa (co najmniej jeden — samo słowo, gdy brak nawiasów).
fn brace_expand(word: &Word) -> Vec<Word> {
    brace_expand_depth(word, 0)
}

fn brace_expand_depth(word: &Word, depth: usize) -> Vec<Word> {
    if depth >= 32 {
        return vec![word.clone()];
    }
    // Znajdź pierwszy niecytowany literał z poprawną grupą {...}.
    for (part_idx, part) in word.parts.iter().enumerate() {
        if let Part::Lit {
            text,
            quoted: false,
        } = part
        {
            if let Some((start, end, alternatives)) = find_brace_group(text) {
                let mut variants = Vec::new();
                for alternative in alternatives {
                    let mut new_text = String::new();
                    new_text.push_str(&text[..start]);
                    new_text.push_str(&alternative);
                    new_text.push_str(&text[end..]);
                    let mut new_word = word.clone();
                    new_word.parts[part_idx] = Part::Lit {
                        text: new_text,
                        quoted: false,
                    };
                    variants.extend(brace_expand_depth(&new_word, depth + 1));
                    if variants.len() > 1000 {
                        return variants;
                    }
                }
                return variants;
            }
        }
    }
    vec![word.clone()]
}

/// Szuka `{...}` z przecinkami na głębokości 0 albo zakresem `x..y`.
/// Zwraca (początek, koniec za `}`, alternatywy) w bajtach.
fn find_brace_group(text: &str) -> Option<(usize, usize, Vec<String>)> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    for (ci, &(byte_idx, c)) in chars.iter().enumerate() {
        if c != '{' {
            continue;
        }
        // Znajdź pasujące } z zagnieżdżeniem.
        let mut depth = 0i32;
        let mut end_ci = None;
        for (cj, &(_, d)) in chars.iter().enumerate().skip(ci) {
            match d {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        end_ci = Some(cj);
                        break;
                    }
                }
                _ => {}
            }
        }
        let end_ci = end_ci?;
        let inner_start = byte_idx + 1;
        let inner_end = chars[end_ci].0;
        let inner = &text[inner_start..inner_end];
        if let Some(alternatives) = brace_alternatives(inner) {
            return Some((byte_idx, inner_end + 1, alternatives));
        }
        // Ta grupa nie jest ekspansją (np. {a}) — szukaj dalej w środku/za nią.
    }
    None
}

fn brace_alternatives(inner: &str) -> Option<Vec<String>> {
    // Zakres: {1..10}, {1..10..2}, {a..z}, {01..10} z zerami.
    if let Some(range) = parse_brace_range(inner) {
        return Some(range);
    }
    // Lista: przecinki na głębokości 0.
    let mut alternatives = Vec::new();
    let mut depth = 0i32;
    let mut current = String::new();
    let mut has_comma = false;
    for c in inner.chars() {
        match c {
            '{' => {
                depth += 1;
                current.push(c);
            }
            '}' => {
                depth -= 1;
                current.push(c);
            }
            ',' if depth == 0 => {
                has_comma = true;
                alternatives.push(std::mem::take(&mut current));
            }
            _ => current.push(c),
        }
    }
    if !has_comma {
        return None;
    }
    alternatives.push(current);
    Some(alternatives)
}

fn parse_brace_range(inner: &str) -> Option<Vec<String>> {
    let parts: Vec<&str> = inner.split("..").collect();
    if parts.len() != 2 && parts.len() != 3 {
        return None;
    }
    let step: i64 = if parts.len() == 3 {
        // unsigned_abs: abs() na i64::MIN panikuje w debug.
        (parts[2]
            .parse::<i64>()
            .ok()?
            .unsigned_abs()
            .min(i64::MAX as u64) as i64)
            .max(1)
    } else {
        1
    };
    // Zakres liczbowy.
    if let (Ok(from), Ok(to)) = (parts[0].parse::<i64>(), parts[1].parse::<i64>()) {
        let pad = (parts[0].starts_with('0') && parts[0].len() > 1)
            || (parts[1].starts_with('0') && parts[1].len() > 1);
        let width = parts[0].len().max(parts[1].len());
        let mut out = Vec::new();
        let mut value = from;
        loop {
            out.push(if pad {
                format!("{value:0width$}")
            } else {
                value.to_string()
            });
            if out.len() > 10000 {
                break;
            }
            if from <= to {
                match value.checked_add(step) {
                    Some(next) if next <= to => value = next,
                    _ => break,
                }
            } else {
                match value.checked_sub(step) {
                    Some(next) if next >= to => value = next,
                    _ => break,
                }
            }
        }
        return Some(out);
    }
    // Zakres znakowy: {a..z}.
    let from: Vec<char> = parts[0].chars().collect();
    let to: Vec<char> = parts[1].chars().collect();
    if from.len() == 1
        && to.len() == 1
        && from[0].is_ascii_alphabetic()
        && to[0].is_ascii_alphabetic()
    {
        let mut out = Vec::new();
        let mut value = from[0] as i64;
        let target = to[0] as i64;
        loop {
            out.push((value as u8 as char).to_string());
            if value == target {
                break;
            }
            value += if target > value { step } else { -step };
            if (target > from[0] as i64 && value > target)
                || (target < from[0] as i64 && value < target)
            {
                break;
            }
        }
        return Some(out);
    }
    None
}

// ---------------------------------------------------------------------------
// Glob i dopasowanie wzorca
// ---------------------------------------------------------------------------

pub fn has_glob_chars(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 2,
            '*' | '?' => return true,
            '@' | '!' | '+' if chars.get(i + 1) == Some(&'(') => return true,
            '[' => {
                if chars[i + 1..].contains(&']') {
                    return true;
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    false
}

/// Glob po komponentach ścieżki: `*/main.rs`, `src/*/mod.rs`, `**/*.rs`
/// (`**` = zero i więcej katalogów). Ukryte pliki (.) tylko gdy komponent
/// wzorca zaczyna się od kropki. Wyniki posortowane, bez duplikatów.
/// Pusty wynik = brak dopasowania (wywołujący zostawia wzorzec literalnie).
pub fn glob(pattern: &str) -> Vec<String> {
    if pattern.is_empty() {
        return Vec::new();
    }
    let dirs_only = pattern.len() > 1 && pattern.ends_with('/');
    let trimmed = pattern.trim_end_matches('/');
    let (start_display, start_path, rest): (Option<String>, std::path::PathBuf, &str) =
        if let Some(rest) = trimmed.strip_prefix('/') {
            (Some("/".to_string()), std::path::PathBuf::from("/"), rest)
        } else if let Some(rest) = trimmed.strip_prefix("./") {
            (Some("./".to_string()), std::path::PathBuf::from("."), rest)
        } else {
            (None, std::path::PathBuf::from("."), trimmed)
        };
    let components: Vec<&str> = rest.split('/').filter(|c| !c.is_empty()).collect();
    if components.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    glob_walk(start_display, &start_path, &components, dirs_only, &mut out);
    out.sort();
    out.dedup();
    out
}

fn join_display(display: &Option<String>, name: &str) -> String {
    match display {
        None => name.to_string(),
        Some(prefix) if prefix.ends_with('/') => format!("{prefix}{name}"),
        Some(prefix) => format!("{prefix}/{name}"),
    }
}

fn glob_walk(
    display: Option<String>,
    path: &std::path::Path,
    components: &[&str],
    dirs_only: bool,
    out: &mut Vec<String>,
) {
    if out.len() >= MAX_GLOB_RESULTS {
        return;
    }
    if components.is_empty() {
        if std::fs::symlink_metadata(path).is_ok() && (!dirs_only || path.is_dir()) {
            if let Some(display) = display {
                out.push(display);
            }
        }
        return;
    }
    let component = components[0];
    let rest = &components[1..];
    if component == "**" {
        // Zero katalogów.
        glob_walk(display.clone(), path, rest, dirs_only, out);
        if rest.is_empty() {
            // Końcowe **: wszystko rekurencyjnie pod bieżącym katalogiem.
            collect_recursive(&display, path, dirs_only, out, 0);
        } else {
            // Jeden i więcej katalogów w głąb.
            let mut subdirs = Vec::new();
            collect_subdirs(&display, path, &mut subdirs, 0);
            for (sub_display, sub_path) in subdirs {
                glob_walk(Some(sub_display), &sub_path, rest, dirs_only, out);
            }
        }
        return;
    }
    if has_glob_chars(component) {
        let mut entries: Vec<(String, std::path::PathBuf)> = Vec::new();
        if let Ok(read) = std::fs::read_dir(path) {
            for entry in read.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with('.') && !component.starts_with('.') {
                    continue;
                }
                if pattern_match(component, &name) {
                    entries.push((name, entry.path()));
                }
            }
        }
        entries.sort();
        for (name, child_path) in entries {
            let child_display = join_display(&display, &name);
            glob_walk(Some(child_display), &child_path, rest, dirs_only, out);
        }
    } else {
        let child_path = path.join(component);
        if rest.is_empty() {
            // Ostatni komponent literalny musi istnieć, żeby był dopasowaniem.
            if std::fs::symlink_metadata(&child_path).is_ok() && (!dirs_only || child_path.is_dir())
            {
                out.push(join_display(&display, component));
            }
        } else if child_path.is_dir() {
            let child_display = join_display(&display, component);
            glob_walk(Some(child_display), &child_path, rest, dirs_only, out);
        }
    }
}

/// Wszystkie wpisy (pliki i katalogi) rekurencyjnie, bez ukrytych,
/// bez podążania za symlinkami do katalogów.
const MAX_GLOB_RESULTS: usize = 10_000;

fn collect_recursive(
    display: &Option<String>,
    path: &std::path::Path,
    dirs_only: bool,
    out: &mut Vec<String>,
    depth: usize,
) {
    if depth >= 64 || out.len() >= MAX_GLOB_RESULTS {
        return;
    }
    let mut entries: Vec<(String, std::path::PathBuf, bool, bool)> = Vec::new();
    if let Ok(read) = std::fs::read_dir(path) {
        for entry in read.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
            let is_symlink = entry.file_type().map(|t| t.is_symlink()).unwrap_or(false);
            entries.push((name, entry.path(), is_dir, is_symlink));
        }
    }
    entries.sort();
    for (name, child_path, is_dir, is_symlink) in entries {
        let child_display = join_display(display, &name);
        if !dirs_only || is_dir || child_path.is_dir() {
            out.push(child_display.clone());
        }
        if is_dir && !is_symlink {
            collect_recursive(&Some(child_display), &child_path, dirs_only, out, depth + 1);
        }
    }
}

fn collect_subdirs(
    display: &Option<String>,
    path: &std::path::Path,
    out: &mut Vec<(String, std::path::PathBuf)>,
    depth: usize,
) {
    if depth >= 64 || out.len() >= MAX_GLOB_RESULTS {
        return;
    }
    let mut entries: Vec<(String, std::path::PathBuf)> = Vec::new();
    if let Ok(read) = std::fs::read_dir(path) {
        for entry in read.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
            let is_symlink = entry.file_type().map(|t| t.is_symlink()).unwrap_or(false);
            if is_dir && !is_symlink {
                entries.push((name, entry.path()));
            }
        }
    }
    entries.sort();
    for (name, child_path) in entries {
        let child_display = join_display(display, &name);
        out.push((child_display.clone(), child_path.clone()));
        collect_subdirs(&Some(child_display), &child_path, out, depth + 1);
    }
}

/// Dopasowanie wzorca z `* ? [...]`, extglob `?(...) *(...) +(...)`
/// `@(...) !(...)` (i `\` jako ucieczką) do tekstu.
/// `*` pasuje też do `/` i kropki na początku — reguła ukrytych plików
/// należy do globu po katalogach, nie do wzorca (case, [[ == ]]).
pub fn pattern_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let mut failed = std::collections::HashSet::new();
    match_here(&p, 0, &t, 0, 0, &mut failed)
}

type PatternMemo = std::collections::HashSet<(usize, usize, usize, usize, usize, usize, usize)>;

fn match_here(
    p: &[char],
    mut pi: usize,
    t: &[char],
    mut ti: usize,
    depth: usize,
    failed: &mut PatternMemo,
) -> bool {
    if depth >= 64 {
        return false;
    }
    // Memoizacja porażek (wzorzec, pi, ti, depth): bez niej wzorzec
    // typu *a*a*a*...b na długim tekście jest wykładniczy.
    let memo_key = (
        p.as_ptr() as usize,
        p.len(),
        pi,
        t.as_ptr() as usize,
        t.len(),
        ti,
        depth,
    );
    if failed.contains(&memo_key) {
        return false;
    }
    let result = match_here_inner(p, &mut pi, t, &mut ti, depth, failed);
    if !result {
        failed.insert(memo_key);
    }
    result
}

fn match_here_inner(
    p: &[char],
    pi: &mut usize,
    t: &[char],
    ti: &mut usize,
    depth: usize,
    failed: &mut PatternMemo,
) -> bool {
    let mut pi = *pi;
    let mut ti = *ti;
    while pi < p.len() {
        // extglob: ?(...) *(...) +(...) @(...) !(...) z alternatywami |.
        // Działa w globie, case i [[ == ]] (wszystkie idą przez ten
        // matcher). Zagnieżdżenie i klasy [...] w środku są obsługiwane.
        if matches!(p[pi], '?' | '*' | '+' | '@' | '!') && p.get(pi + 1) == Some(&'(') {
            if let Some((alternatives, next_pi)) = parse_extglob(p, pi) {
                return match_extglob(p[pi], &alternatives, p, next_pi, t, ti, depth, failed);
            }
            // Brak zamykającego ): znak jest literalny (jak w bashu
            // dla niekompletnego extgloba wzorzec po prostu nie pasuje
            // do niczego sensownego; tu idziemy ścieżką zwykłą).
        }
        match p[pi] {
            '*' => {
                while pi < p.len() && p[pi] == '*' {
                    pi += 1;
                }
                if pi == p.len() {
                    return true;
                }
                for skip in ti..=t.len() {
                    if match_here(p, pi, t, skip, depth + 1, failed) {
                        return true;
                    }
                }
                return false;
            }
            '?' => {
                if ti >= t.len() {
                    return false;
                }
                pi += 1;
                ti += 1;
            }
            '\\' => {
                if ti >= t.len() || pi + 1 >= p.len() || t[ti] != p[pi + 1] {
                    return false;
                }
                pi += 2;
                ti += 1;
            }
            '[' => {
                if ti >= t.len() {
                    return false;
                }
                let (matched, next_pi) = match_class(p, pi, t[ti]);
                match next_pi {
                    Some(next) => {
                        if !matched {
                            return false;
                        }
                        pi = next;
                        ti += 1;
                    }
                    None => {
                        if t[ti] != '[' {
                            return false;
                        }
                        pi += 1;
                        ti += 1;
                    }
                }
            }
            c => {
                if ti >= t.len() || t[ti] != c {
                    return false;
                }
                pi += 1;
                ti += 1;
            }
        }
    }
    ti == t.len()
}

/// Parsuje grupę extglob od pozycji operatora (`@` w `@(a|b)`).
/// Zwraca alternatywy (jako wzorce) i pozycję za zamykającym `)`.
fn parse_extglob(p: &[char], pi: usize) -> Option<(Vec<Vec<char>>, usize)> {
    // p[pi] = operator, p[pi+1] = '('
    let mut depth = 0i32;
    let mut i = pi + 1;
    let mut alternatives: Vec<Vec<char>> = Vec::new();
    let mut current: Vec<char> = Vec::new();
    while i < p.len() {
        let c = p[i];
        match c {
            '\\' if i + 1 < p.len() => {
                current.push(c);
                current.push(p[i + 1]);
                i += 2;
            }
            '[' => {
                // Klasa znaków w całości (nawiasy/| w środku literalne).
                let start = i;
                i += 1;
                if i < p.len() && matches!(p[i], '!' | '^') {
                    i += 1;
                }
                if i < p.len() && p[i] == ']' {
                    i += 1;
                }
                while i < p.len() && p[i] != ']' {
                    i += 1;
                }
                if i < p.len() {
                    i += 1;
                }
                current.extend_from_slice(&p[start..i]);
            }
            '(' => {
                depth += 1;
                if depth > 1 {
                    current.push(c);
                }
                i += 1;
            }
            ')' => {
                depth -= 1;
                if depth == 0 {
                    alternatives.push(current);
                    return Some((alternatives, i + 1));
                }
                current.push(c);
                i += 1;
            }
            '|' if depth == 1 => {
                alternatives.push(std::mem::take(&mut current));
                i += 1;
            }
            _ => {
                current.push(c);
                i += 1;
            }
        }
    }
    None
}

/// Czy któraś alternatywa extgloba pasuje w całości do t[ti..end].
fn extglob_alt_matches(
    alternatives: &[Vec<char>],
    t: &[char],
    ti: usize,
    end: usize,
    depth: usize,
    failed: &mut PatternMemo,
) -> bool {
    alternatives
        .iter()
        .any(|alt| match_here(alt, 0, &t[ti..end], 0, depth + 1, failed))
}

#[allow(clippy::too_many_arguments)]
fn match_extglob(
    op: char,
    alternatives: &[Vec<char>],
    p: &[char],
    rest_pi: usize,
    t: &[char],
    ti: usize,
    depth: usize,
    failed: &mut PatternMemo,
) -> bool {
    if depth >= 64 {
        return false;
    }
    match op {
        '@' => match_extglob_repeat(
            alternatives,
            1,
            Some(1),
            p,
            rest_pi,
            t,
            ti,
            0,
            depth,
            failed,
        ),
        '?' => match_extglob_repeat(
            alternatives,
            0,
            Some(1),
            p,
            rest_pi,
            t,
            ti,
            0,
            depth,
            failed,
        ),
        '*' => match_extglob_repeat(alternatives, 0, None, p, rest_pi, t, ti, 0, depth, failed),
        '+' => match_extglob_repeat(alternatives, 1, None, p, rest_pi, t, ti, 0, depth, failed),
        '!' => {
            // !(wzorce): dowolny fragment, który NIE pasuje w całości
            // do żadnej alternatywy; reszta wzorca musi pasować dalej.
            for end in ti..=t.len() {
                if !extglob_alt_matches(alternatives, t, ti, end, depth, failed)
                    && match_here(p, rest_pi, t, end, depth + 1, failed)
                {
                    return true;
                }
            }
            false
        }
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
fn match_extglob_repeat(
    alternatives: &[Vec<char>],
    min: usize,
    max: Option<usize>,
    p: &[char],
    rest_pi: usize,
    t: &[char],
    ti: usize,
    count: usize,
    depth: usize,
    failed: &mut PatternMemo,
) -> bool {
    if depth >= 64 {
        return false;
    }
    // Najpierw próbuj kolejnego powtórzenia (dłuższe dopasowania),
    // potem resztę wzorca — kolejność nie wpływa na wynik bool,
    // bo sprawdzamy wszystkie podziały (backtracking).
    if max.map(|m| count < m).unwrap_or(true) {
        for end in (ti..=t.len()).rev() {
            if end == ti && count >= min && min > 0 {
                // Puste powtórzenie po spełnieniu minimum nic nie wnosi
                // i zapętliłoby rekurencję dla *(...) / +(...) z pustą
                // alternatywą.
                continue;
            }
            if extglob_alt_matches(alternatives, t, ti, end, depth, failed) {
                if end == ti {
                    // Pusta alternatywa: liczy się jako jedno
                    // powtórzenie, dalej tylko reszta wzorca.
                    if count + 1 >= min && match_here(p, rest_pi, t, ti, depth + 1, failed) {
                        return true;
                    }
                    continue;
                }
                if match_extglob_repeat(
                    alternatives,
                    min,
                    max,
                    p,
                    rest_pi,
                    t,
                    end,
                    count + 1,
                    depth + 1,
                    failed,
                ) {
                    return true;
                }
            }
        }
    }
    count >= min && match_here(p, rest_pi, t, ti, depth + 1, failed)
}

/// Klasa znaków `[...]` od pozycji `pi` (znak `[`), z klasami POSIX
/// `[:alpha:]` itd. Zwraca (czy pasuje, pozycja za `]`).
fn match_class(p: &[char], pi: usize, c: char) -> (bool, Option<usize>) {
    let mut i = pi + 1;
    let negate = if i < p.len() && (p[i] == '!' || p[i] == '^') {
        i += 1;
        true
    } else {
        false
    };
    let mut matched = false;
    let mut first = true;
    while i < p.len() && (first || p[i] != ']') {
        first = false;
        // Klasa POSIX [:nazwa:]
        if p[i] == '[' && i + 1 < p.len() && p[i + 1] == ':' {
            let mut j = i + 2;
            let mut name = String::new();
            while j + 1 < p.len() && !(p[j] == ':' && p[j + 1] == ']') {
                name.push(p[j]);
                j += 1;
            }
            if j + 1 < p.len() {
                if posix_class_match(&name, c) {
                    matched = true;
                }
                i = j + 2;
                continue;
            }
        }
        if i + 2 < p.len() && p[i + 1] == '-' && p[i + 2] != ']' {
            if p[i] <= c && c <= p[i + 2] {
                matched = true;
            }
            i += 3;
        } else {
            if p[i] == c {
                matched = true;
            }
            i += 1;
        }
    }
    if i >= p.len() {
        return (false, None);
    }
    (matched != negate, Some(i + 1))
}

fn posix_class_match(name: &str, c: char) -> bool {
    match name {
        "alpha" => c.is_ascii_alphabetic(),
        "digit" => c.is_ascii_digit(),
        "alnum" => c.is_ascii_alphanumeric(),
        "upper" => c.is_ascii_uppercase(),
        "lower" => c.is_ascii_lowercase(),
        "space" => c.is_whitespace(),
        "blank" => c == ' ' || c == '\t',
        "punct" => c.is_ascii_punctuation(),
        "xdigit" => c.is_ascii_hexdigit(),
        "cntrl" => c.is_control(),
        "print" => !c.is_control(),
        "graph" => !c.is_control() && c != ' ',
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::tokenize;

    fn shell_with(vars: &[(&str, &str)]) -> Shell {
        let mut shell = Shell::new(false);
        for (k, v) in vars {
            shell.set_var(k, v, false);
        }
        shell
    }

    fn expand(shell: &mut Shell, line: &str) -> Vec<String> {
        let toks = tokenize(line).unwrap();
        match &toks[0] {
            crate::lexer::Token::Word(w) => expand_word(shell, w),
            _ => panic!("nie słowo"),
        }
    }

    #[test]
    fn var_expansion_and_splitting() {
        let mut shell = shell_with(&[("X", "a b"), ("HOME", "/home/test")]);
        assert_eq!(expand(&mut shell, "$X"), vec!["a", "b"]);
        assert_eq!(expand(&mut shell, "\"$X\""), vec!["a b"]);
        assert_eq!(expand(&mut shell, "'$X'"), vec!["$X"]);
        assert_eq!(expand(&mut shell, "${X}c"), vec!["a", "bc"]);
        assert!(expand(&mut shell, "$NIE_MA_TAKIEJ").is_empty());
        assert_eq!(expand(&mut shell, "\"$NIE_MA_TAKIEJ\""), vec![""]);
    }

    #[test]
    fn tilde_and_status() {
        let mut shell = shell_with(&[("HOME", "/home/test")]);
        shell.last_status = 7;
        assert_eq!(expand(&mut shell, "~"), vec!["/home/test"]);
        assert_eq!(expand(&mut shell, "~/bin"), vec!["/home/test/bin"]);
        assert_eq!(expand(&mut shell, "\"~\""), vec!["~"]);
        assert_eq!(expand(&mut shell, "$?"), vec!["7"]);
    }

    #[test]
    fn arrays_and_positional() {
        let mut shell = Shell::new(false);
        shell.set_array(
            "arr",
            vec!["a b".to_string(), "c".to_string(), "".to_string()],
        );
        shell.positional = vec!["x y".to_string(), "z".to_string()];
        assert_eq!(expand(&mut shell, "${arr[0]}"), vec!["a", "b"]);
        assert_eq!(expand(&mut shell, "\"${arr[0]}\""), vec!["a b"]);
        assert_eq!(expand(&mut shell, "\"${arr[@]}\""), vec!["a b", "c", ""]);
        assert_eq!(expand(&mut shell, "${arr[@]}"), vec!["a", "b", "c"]);
        assert_eq!(expand(&mut shell, "\"${arr[*]}\""), vec!["a b c "]);
        assert_eq!(expand(&mut shell, "${#arr[@]}"), vec!["3"]);
        assert_eq!(expand(&mut shell, "${#arr[0]}"), vec!["3"]);
        assert_eq!(
            expand(&mut shell, "\"pre${arr[@]}post\""),
            vec!["prea b", "c", "post"]
        );
        assert_eq!(expand(&mut shell, "\"$@\""), vec!["x y", "z"]);
        assert_eq!(expand(&mut shell, "$#"), vec!["2"]);
        assert_eq!(expand(&mut shell, "\"$1\""), vec!["x y"]);
        // Pusta tablica w cudzysłowie = zero pól.
        shell.set_array("pusta", Vec::new());
        assert!(expand(&mut shell, "\"${pusta[@]}\"").is_empty());
        assert_eq!(expand(&mut shell, "\"x${pusta[@]}y\""), vec!["xy"]);
    }

    #[test]
    fn param_operators() {
        let mut shell = shell_with(&[("X", "hello.txt"), ("PUSTA", "")]);
        assert_eq!(expand(&mut shell, "${BRAK:-domyslna}"), vec!["domyslna"]);
        assert_eq!(expand(&mut shell, "${PUSTA:-domyslna}"), vec!["domyslna"]);
        assert_eq!(expand(&mut shell, "\"${PUSTA-domyslna}\""), vec![""]);
        assert_eq!(expand(&mut shell, "${X:+jest}"), vec!["jest"]);
        assert_eq!(expand(&mut shell, "${X#*.}"), vec!["txt"]);
        assert_eq!(expand(&mut shell, "${X%.*}"), vec!["hello"]);
        assert_eq!(expand(&mut shell, "${X:1:3}"), vec!["ell"]);
        assert_eq!(expand(&mut shell, "${X/l/L}"), vec!["heLlo.txt"]);
        assert_eq!(expand(&mut shell, "${X//l/L}"), vec!["heLLo.txt"]);
        assert_eq!(expand(&mut shell, "${#X}"), vec!["9"]);
        assert_eq!(expand(&mut shell, "${NOWA:=ustawiona}"), vec!["ustawiona"]);
        assert_eq!(shell.get_var("NOWA"), Some("ustawiona"));
    }

    #[test]
    fn brace_expansion() {
        let mut shell = Shell::new(false);
        assert_eq!(
            expand(&mut shell, "{a,b}{1,2}"),
            vec!["a1", "a2", "b1", "b2"]
        );
        assert_eq!(expand(&mut shell, "{1..5}"), vec!["1", "2", "3", "4", "5"]);
        assert_eq!(expand(&mut shell, "{5..1..2}"), vec!["5", "3", "1"]);
        assert_eq!(expand(&mut shell, "{a..e..2}"), vec!["a", "c", "e"]);
        assert_eq!(expand(&mut shell, "'{a,b}'"), vec!["{a,b}"]);
        assert_eq!(expand(&mut shell, "{a}"), vec!["{a}"]);
    }

    #[test]
    fn glob_pattern_matching() {
        assert!(pattern_match("*.rs", "main.rs"));
        assert!(!pattern_match("*.rs", "main.txt"));
        assert!(pattern_match("a?c", "abc"));
        assert!(pattern_match("[a-c]x", "bx"));
        assert!(!pattern_match("[!a-c]x", "bx"));
        assert!(pattern_match("*", ""));
        assert!(!pattern_match("a*b", "ac"));
        assert!(pattern_match("[[:digit:]]+", "5+"));
        assert!(pattern_match(r"\*", "*"));
        assert!(!pattern_match(r"\*", "x"));
    }

    #[test]
    fn pathological_glob_is_memoized() {
        let text = "a".repeat(80);
        assert!(!pattern_match("*a*a*a*a*a*a*a*a*b", &text));
        assert!(pattern_match("*a*a*a*a*a*a*a*a*", &text));
    }

    #[test]
    fn extglob_pattern_matching() {
        assert!(pattern_match("@(abc|abd)", "abd"));
        assert!(!pattern_match("@(abc|abd)", "ab"));
        assert!(pattern_match("?(a)", ""));
        assert!(pattern_match("?(a)", "a"));
        assert!(!pattern_match("?(a)", "aa"));
        assert!(pattern_match("*(ab)", "ababab"));
        assert!(pattern_match("*(ab)", ""));
        assert!(pattern_match("+(ab)", "abab"));
        assert!(!pattern_match("+(ab)", ""));
        assert!(pattern_match("!(*.txt)", "plik.md"));
        assert!(!pattern_match("!(*.txt)", "plik.txt"));
        assert!(pattern_match("!(a|b).txt", "c.txt"));
        assert!(!pattern_match("!(a|b).txt", "a.txt"));
        assert!(pattern_match("@(@(a|b)|c)", "b"));
        assert!(pattern_match("a+(b|c)d", "abcbcd"));
        assert!(has_glob_chars("@(a|b)"));
        assert!(has_glob_chars("plik!(*.txt)"));
        assert!(!has_glob_chars("zwykly.txt"));
    }

    #[test]
    fn assoc_and_nameref_expansion() {
        let mut shell = Shell::new(false);
        shell.assoc.insert(
            "map".to_string(),
            [
                ("b".to_string(), "2".to_string()),
                ("a".to_string(), "1".to_string()),
            ]
            .into_iter()
            .collect(),
        );
        assert_eq!(expand(&mut shell, "${map[a]}"), vec!["1"]);
        assert_eq!(expand(&mut shell, "${map[@]}"), vec!["1", "2"]);
        assert_eq!(expand(&mut shell, "${!map[@]}"), vec!["a", "b"]);
        assert_eq!(expand(&mut shell, "${#map[@]}"), vec!["2"]);
        shell.set_var("x", "wartosc", false);
        shell.namerefs.insert("ref".to_string(), "x".to_string());
        assert_eq!(expand(&mut shell, "$ref"), vec!["wartosc"]);
        assert_eq!(expand(&mut shell, "${!ref}"), vec!["x"]);
        shell.set_var("ref", "nowa", false);
        assert_eq!(shell.get_var("x"), Some("nowa"));
    }

    #[test]
    fn glob_components_and_recursive() {
        let dir = std::env::temp_dir().join(format!("zlom-glob-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src/a")).unwrap();
        std::fs::create_dir_all(dir.join("src/b/deep")).unwrap();
        for name in [
            "a.txt",
            ".hidden.txt",
            "src/a/mod.rs",
            "src/b/mod.rs",
            "src/b/deep/x.rs",
            "src/top.rs",
        ] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        let base = dir.display().to_string();
        assert_eq!(glob(&format!("{base}/*.txt")).len(), 1);
        assert_eq!(glob(&format!("{base}/.*.txt")).len(), 1);
        // Glob w komponencie katalogowym.
        let matches = glob(&format!("{base}/src/*/mod.rs"));
        assert_eq!(matches.len(), 2);
        // ** rekurencyjnie, też zero katalogów.
        let matches = glob(&format!("{base}/src/**/*.rs"));
        assert_eq!(matches.len(), 4, "wynik: {matches:?}");
        assert!(glob(&format!("{base}/*.brak")).is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }
}

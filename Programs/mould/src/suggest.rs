//! Inteligentne podpowiedzi MOULD, jak w terminalu ZLOM: dopełnianie
//! Tab (słowa kluczowe, kształty, capability, stdlib, typy, metody),
//! duch z tabel, literówki did-you-mean (Damerau–Levenshtein) oraz
//! wskazówki reguł (brakująca capability, pola kształtu, manifest).
//! Używa tego `mouldc suggest` i tabele suggest w ZLOM-ie.

/// Jedna podpowiedź: tekst do wstawienia, rodzaj i opis.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub text: String,
    pub kind: &'static str,
    pub detail: String,
}

fn suggestion(text: &str, kind: &'static str, detail: &str) -> Suggestion {
    Suggestion {
        text: text.to_string(),
        kind,
        detail: detail.to_string(),
    }
}

pub const KEYWORDS: &[(&str, &str)] = &[
    ("fn", "definicja funkcji"),
    ("let", "zmienna"),
    ("var", "zmienna"),
    ("mut", "zmienna mutowalna"),
    ("if", "warunek"),
    ("else", "gałąź else"),
    ("while", "pętla while"),
    ("for", "pętla for x in ..."),
    ("in", "for x in kolekcja"),
    ("return", "zwrot z funkcji"),
    ("break", "przerwij pętlę"),
    ("continue", "następna iteracja"),
    ("try", "obsługa błędów"),
    ("catch", "handler try"),
    ("finally", "zawsze po try"),
    ("throw", "rzuć błąd"),
    ("class", "klasa z polami i metodami"),
    ("mould", "kształt danych formowany w struct"),
    ("manifest", "manifest .rdza w źródle"),
    ("capabilities", "deklaracja uprawnień w kodzie"),
    ("static", "metoda statyczna"),
    ("import", "import geo; moduł plikowy geo.mould"),
    ("use", "use geo.Punkt; członek modułu bez kwalifikatora"),
    ("as", "alias: import geo as g; use geo.suma as dodaj;"),
    ("true", "prawda"),
    ("false", "fałsz"),
    ("and", "koniunkcja"),
    ("or", "alternatywa"),
    ("not", "negacja"),
    ("self", "bieżąca instancja"),
];

pub const TYPES: &[(&str, &str)] = &[
    ("int", "liczba całkowita i64"),
    ("float", "liczba zmiennoprzecinkowa f64"),
    ("bool", "wartość logiczna"),
    ("string", "tekst"),
    ("void", "brak wartości"),
    ("list", "list[T]"),
    ("dict", "dict[K, V]"),
];

pub const STDLIB: &[(&str, &str)] = &[
    ("print", "print[...] wypisuje linię"),
    ("len", "len[xs] długość"),
    ("abs", "abs[x] wartość bezwzględna"),
    ("sqrt", "sqrt[x] pierwiastek"),
    ("floor", "floor[x]"),
    ("ceil", "ceil[x]"),
    ("round", "round[x]"),
    ("pow", "pow[x, y] potęga"),
    ("min", "min[a, b]"),
    ("max", "max[a, b]"),
    ("int", "int[x] konwersja"),
    ("float", "float[x] konwersja"),
    ("str", "str[x] konwersja na tekst"),
    ("range", "range[a, b] zakres"),
    ("read_file", "read_file[path] wymaga capability fs_read"),
    ("write_file", "write_file[path, content] wymaga fs_write"),
    ("exec_cmd", "exec_cmd[cmd] wymaga capability exec"),
    ("net_fetch", "net_fetch[url] wymaga capability network"),
    ("env_get", "env_get[name] wymaga capability env"),
];

pub const METHODS: &[(&str, &str)] = &[
    ("upper", "tekst wielkimi literami"),
    ("lower", "tekst małymi literami"),
    ("trim", "przytnij białe znaki"),
    ("split", "podziel tekst"),
    ("join", "połącz listę tekstem"),
    ("replace", "zamień fragment"),
    ("contains", "czy zawiera"),
    ("starts_with", "czy zaczyna się od"),
    ("ends_with", "czy kończy się na"),
    ("append", "dodaj do listy"),
    ("push", "alias append"),
    ("pop", "zdejmij z listy"),
    ("len", "długość"),
    ("keys", "klucze słownika"),
    ("values", "wartości słownika"),
    ("sort", "sortuj listę"),
    ("reverse", "odwróć listę"),
    ("map", "przekształć elementy"),
    ("filter", "filtruj elementy"),
    ("sum", "suma elementów"),
    ("first", "pierwszy element"),
    ("last", "ostatni element"),
    ("is_empty", "czy pusta"),
    ("get", "wartość słownika"),
    ("has_key", "czy słownik ma klucz"),
];

pub const CAPABILITIES: &[(&str, &str)] = &[
    ("fs_read", "odczyt plików: read_file"),
    ("fs_write", "zapis plików: write_file"),
    ("exec", "uruchamianie komend: exec_cmd"),
    ("network", "sieć: net_fetch"),
    ("env", "zmienne środowiska: env_get"),
];

pub const MANIFEST_KEYS: &[(&str, &str)] = &[
    ("name", "nazwa pakietu"),
    ("version", "wersja pakietu"),
    ("permissions", "uprawnienia: permissions = fs_read, exec"),
    ("capabilities", "alias permissions"),
    ("language", "język pakietu"),
    ("description", "opis pakietu"),
];

/// Odległość Damerau–Levenshteina, jak w suggest ZLOM-a.
pub fn edit_distance(a: &str, b: &str) -> usize {
    // Macierz n x m: ogromny prefiks z API/CLI alokował gigabajty.
    if a.chars().count() > 128 || b.chars().count() > 128 {
        return usize::MAX / 2;
    }
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let (n, m) = (a.len(), b.len());
    if n == 0 {
        return m;
    }
    if m == 0 {
        return n;
    }
    let mut d = vec![vec![0usize; m + 1]; n + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=n {
        for j in 1..=m {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            let mut best = (d[i - 1][j] + 1)
                .min(d[i][j - 1] + 1)
                .min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = best;
        }
    }
    d[n][m]
}

/// Najbliższy kandydat dla literówki albo None.
pub fn did_you_mean<'a>(name: &str, candidates: &[&'a str]) -> Option<&'a str> {
    if name.is_empty() {
        return None;
    }
    let threshold = if name.chars().count() <= 4 { 1 } else { 2 };
    let mut best: Option<(usize, &str)> = None;
    for candidate in candidates {
        if *candidate == name {
            return None;
        }
        let distance = edit_distance(name, candidate);
        if distance <= threshold && best.map(|(d, _)| distance < d).unwrap_or(true) {
            best = Some((distance, candidate));
        }
    }
    best.map(|(_, candidate)| candidate)
}

fn all_names() -> Vec<&'static str> {
    KEYWORDS
        .iter()
        .chain(TYPES)
        .chain(STDLIB)
        .chain(CAPABILITIES)
        .map(|(name, _)| *name)
        .collect()
}

/// Symbole zdefiniowane w źródle: kształty/klasy z polami, funkcje,
/// zmienne. Parsowanie tolerancyjne: działa też na niedokończonym kodzie.
fn source_symbols(source: &str) -> Vec<Suggestion> {
    let mut out = Vec::new();
    if let Ok((program, info, shapes, imports, generic_fns, generic_classes)) =
        super::parse_unresolved(source)
    {
        for shape in &info.shapes {
            let fields = shapes
                .get(shape)
                .map(|fields| {
                    fields
                        .iter()
                        .map(|(name, ty)| match ty {
                            Some(ty) => format!("{name}: {ty:?}"),
                            None => name.clone(),
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            out.push(suggestion(
                shape,
                "shape",
                &format!("mould {shape} {{ {fields} }}"),
            ));
        }
        for item in &program.items {
            match item {
                translations::Item::Function(f) => {
                    let params = f
                        .params
                        .iter()
                        .map(|(name, _)| name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    out.push(suggestion(
                        &f.name,
                        "function",
                        &format!("fn {}[{params}]", f.name),
                    ));
                }
                translations::Item::Class(c) if !info.shapes.contains(&c.name) => {
                    out.push(suggestion(&c.name, "class", &format!("class {}", c.name)));
                }
                _ => {}
            }
        }
        for name in &generic_fns {
            out.push(suggestion(
                name,
                "function",
                &format!("fn {name}[T][...] funkcja generyczna"),
            ));
        }
        for name in &generic_classes {
            if !info.shapes.contains(name) {
                out.push(suggestion(
                    name,
                    "class",
                    &format!("mould/class {name}[T] generyczny"),
                ));
            }
        }
        for import in &imports {
            out.push(suggestion(
                &import.alias,
                "module",
                &format!("moduł {}", import.path.join(".")),
            ));
            for (_, alias) in &import.uses {
                out.push(suggestion(alias, "module", "członek modułu z use"));
            }
        }
    }
    // Zmienne i funkcje także z niedokończonego źródła (regex-lite).
    for word in source.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
        let _ = word;
    }
    for line in source.lines() {
        let line = line.trim();
        for keyword in ["let ", "var ", "fn "] {
            if let Some(rest) = line.strip_prefix(keyword) {
                if let Some(name) = rest
                    .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .next()
                    .filter(|name| !name.is_empty())
                {
                    let kind = if keyword == "fn " {
                        "function"
                    } else {
                        "variable"
                    };
                    if !out.iter().any(|s: &Suggestion| s.text == name) {
                        out.push(suggestion(name, kind, "zdefiniowane w pliku"));
                    }
                }
            }
        }
    }
    out
}

/// Wskazówki reguł na podstawie źródła: brakujące capability,
/// konstrukcja kształtu, manifest bez permissions.
fn rule_hints(source: &str) -> Vec<Suggestion> {
    let mut hints = Vec::new();
    let Ok((_, info, shapes, _, _, _)) = super::parse_unresolved(source) else {
        return hints;
    };
    for (call, capability) in super::CAPABILITY_CALLS {
        if source.contains(&format!("{call}("))
            && !info.capabilities.iter().any(|c| c == capability)
        {
            hints.push(suggestion(
                &format!("capabilities {capability};"),
                "hint",
                &format!("{call} wymaga deklaracji capability {capability}"),
            ));
        }
    }
    for (shape, fields) in &shapes {
        let names = fields
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        hints.push(suggestion(
            &format!("{shape}[{names}]"),
            "hint",
            &format!("konstrukcja kształtu mould {shape} w kolejności pól"),
        ));
    }
    if source.contains("manifest") && info.capabilities.is_empty() {
        hints.push(suggestion(
            "permissions = fs_read",
            "hint",
            "manifest może deklarować uprawnienia w źródle",
        ));
    }
    hints
}

/// Podpowiedzi dla prefiksu, opcjonalnie w kontekście źródła pliku.
/// Prefiks z kropką (p.x / tekst.up) dopełnia metody i pola kształtów.
pub fn suggest(prefix: &str, source: Option<&str>) -> Vec<Suggestion> {
    let mut out: Vec<Suggestion> = Vec::new();
    let source = source.filter(|s| s.len() <= 2 * 1024 * 1024).unwrap_or("");
    if let Some((_, member)) = prefix.rsplit_once('.') {
        for (name, detail) in METHODS {
            if name.starts_with(member) {
                out.push(suggestion(name, "method", detail));
            }
        }
        if let Ok((_, _, shapes, _, _, _)) = super::parse_unresolved(source) {
            for fields in shapes.values() {
                for (name, ty) in fields {
                    if name.starts_with(member) {
                        out.push(suggestion(name, "field", &format!("pole kształtu: {ty:?}")));
                    }
                }
            }
        }
    } else {
        for (table, kind) in [
            (KEYWORDS, "keyword"),
            (TYPES, "type"),
            (STDLIB, "stdlib"),
            (CAPABILITIES, "capability"),
        ] {
            for (name, detail) in table {
                if name.starts_with(prefix) && *name != prefix {
                    out.push(suggestion(name, kind, detail));
                }
            }
        }
        for symbol in source_symbols(source) {
            if symbol.text.starts_with(prefix) && symbol.text != prefix {
                out.push(symbol);
            }
        }
        if out.is_empty() && !prefix.is_empty() {
            // Literówka: did-you-mean jak w ZLOM-ie.
            let names = all_names();
            if let Some(fix) = did_you_mean(prefix, &names) {
                out.push(suggestion(
                    fix,
                    "did-you-mean",
                    &format!("czy chodziło o {fix}?"),
                ));
            }
        }
    }
    out.sort_by(|a, b| a.text.cmp(&b.text).then(a.kind.cmp(b.kind)));
    out.dedup_by(|a, b| a.text == b.text && a.kind == b.kind);
    out.truncate(50);
    out
}

/// Podpowiedzi w kontekście linii edytora (tekst przed kursorem):
/// manifest -> klucze, permissions/capabilities/@capability ->
/// capability, po `:` typy, po `.` metody/pola, inaczej jak suggest.
/// Dokleja wskazówki reguł dla źródła.
pub fn suggest_in_line(line: &str, source: Option<&str>) -> Vec<Suggestion> {
    let source = source.unwrap_or("");
    let word_start = line
        .rfind(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
        .map(|index| index + 1)
        .unwrap_or(0);
    let prefix = &line[word_start..];
    let before = &line[..word_start];

    let mut out = if before.contains("permissions")
        || before.contains("capabilities")
        || before.contains("@capability")
        || before.contains("@permission")
    {
        CAPABILITIES
            .iter()
            .filter(|(name, _)| name.starts_with(prefix) && *name != prefix)
            .map(|(name, detail)| suggestion(name, "capability", detail))
            .collect()
    } else if before.trim_end().ends_with(':') {
        TYPES
            .iter()
            .filter(|(name, _)| name.starts_with(prefix) && *name != prefix)
            .map(|(name, detail)| suggestion(name, "type", detail))
            .collect()
    } else if before.contains("manifest") && !before.contains('}') {
        MANIFEST_KEYS
            .iter()
            .filter(|(name, _)| name.starts_with(prefix) && *name != prefix)
            .map(|(name, detail)| suggestion(name, "manifest", detail))
            .collect()
    } else {
        suggest(prefix, Some(source))
    };
    for hint in rule_hints(source) {
        if !out.iter().any(|s| s.text == hint.text) {
            out.push(hint);
        }
    }
    out.truncate(50);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completes_keywords_stdlib_and_capabilities() {
        let out = suggest("pr", None);
        assert!(out.iter().any(|s| s.text == "print" && s.kind == "stdlib"));
        let out = suggest("cap", None);
        assert!(out.iter().any(|s| s.text == "capabilities"));
        let out = suggest("fs_", None);
        assert!(out
            .iter()
            .any(|s| s.text == "fs_read" && s.kind == "capability"));
        let out = suggest("mou", None);
        assert!(out.iter().any(|s| s.text == "mould" && s.kind == "keyword"));
    }

    #[test]
    fn typo_did_you_mean() {
        assert_eq!(did_you_mean("prnt", &["print", "len"]), Some("print"));
        let out = suggest("prnt", None);
        assert!(out
            .iter()
            .any(|s| s.text == "print" && s.kind == "did-you-mean"));
        let out = suggest("capabilites", None);
        assert!(out.iter().any(|s| s.text == "capabilities"));
    }

    #[test]
    fn shapes_fields_methods_and_hints() {
        let source = "mould Punkt { x: int; y: int; }\nfn main() { let p = Punkt(1, 2); print(read_file(\"a\")); }";
        let out = suggest("Pun", Some(source));
        assert!(out.iter().any(|s| s.text == "Punkt" && s.kind == "shape"));
        let out = suggest("p.", Some(source));
        assert!(out.iter().any(|s| s.text == "x" && s.kind == "field"));
        let out = suggest("tekst.up", Some(source));
        assert!(out.iter().any(|s| s.text == "upper" && s.kind == "method"));
        let out = suggest_in_line("fn main() { print(re", Some(source));
        assert!(out
            .iter()
            .any(|s| s.text == "capabilities fs_read;" && s.kind == "hint"));
        assert!(out.iter().any(|s| s.text == "Punkt[x, y]"));
    }

    #[test]
    fn huge_prefix_does_not_allocate_matrix() {
        let huge = "a".repeat(100_000);
        assert!(edit_distance(&huge, "print") > 1000);
        assert_eq!(did_you_mean(&huge, &["print"]), None);
    }

    #[test]
    fn line_contexts() {
        let out = suggest_in_line("manifest { per", None);
        assert!(out.iter().any(|s| s.text == "permissions"));
        let out = suggest_in_line("capabilities fs_", None);
        assert!(out.iter().any(|s| s.text == "fs_read"));
        assert!(out
            .iter()
            .all(|s| s.kind == "capability" || s.kind == "hint"));
        let out = suggest_in_line("let x: in", None);
        assert!(out.iter().any(|s| s.text == "int" && s.kind == "type"));
        let out = suggest_in_line("@capability[ex", None);
        assert!(out.iter().any(|s| s.text == "exec"));
    }
}

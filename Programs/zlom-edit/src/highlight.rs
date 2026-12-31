//! Podświetlanie składni ANSI, zero zależności.
//!
//! Tokenizer jest celowo prosty (słowa kluczowe, komentarze, napisy,
//! liczby, typy, wywołania), ale uczciwy: usunięcie kodów ANSI z
//! wyniku daje dokładnie oryginalny tekst (testowane). Język
//! wykrywany po rozszerzeniu; MOULD dostaje osobne podkreślenie
//! nawiasów `[]`, którymi wywołuje się funkcje (`print[...]`).

use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Rust,
    Mould,
    Python,
    JavaScript,
    TypeScript,
    C,
    Cpp,
    Kotlin,
    Ruby,
    Shell,
    Go,
    Java,
    Markdown,
    Toml,
    Json,
    Html,
    Css,
    Text,
}

impl Language {
    pub fn name(self) -> &'static str {
        match self {
            Language::Rust => "Rust",
            Language::Mould => "MOULD",
            Language::Python => "Python",
            Language::JavaScript => "JavaScript",
            Language::TypeScript => "TypeScript",
            Language::C => "C",
            Language::Cpp => "C++",
            Language::Kotlin => "Kotlin",
            Language::Ruby => "Ruby",
            Language::Shell => "Shell",
            Language::Go => "Go",
            Language::Java => "Java",
            Language::Markdown => "Markdown",
            Language::Toml => "TOML/RDZA",
            Language::Json => "JSON",
            Language::Html => "HTML",
            Language::Css => "CSS",
            Language::Text => "Tekst",
        }
    }

    pub fn from_path(path: &Path) -> Language {
        let file = path
            .file_name()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        match file.as_str() {
            "cargo.toml" | "cargo.rdza" | "cola.rdza" => return Language::Toml,
            "makefile" | "dockerfile" => return Language::Shell,
            ".gitignore" | ".bashrc" | ".zshrc" | ".profile" => return Language::Shell,
            _ => {}
        }
        let ext = path
            .extension()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        Language::from_extension(&ext)
    }

    pub fn from_extension(ext: &str) -> Language {
        match ext.trim_start_matches('.').to_lowercase().as_str() {
            "rs" => Language::Rust,
            "mould" => Language::Mould,
            "py" | "pyw" => Language::Python,
            "js" | "mjs" | "cjs" | "jsx" => Language::JavaScript,
            "ts" | "tsx" | "mts" => Language::TypeScript,
            "c" | "h" => Language::C,
            "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" => Language::Cpp,
            "kt" | "kts" => Language::Kotlin,
            "rb" => Language::Ruby,
            "sh" | "bash" | "zsh" => Language::Shell,
            "go" => Language::Go,
            "java" => Language::Java,
            "md" | "markdown" => Language::Markdown,
            "toml" | "rdza" | "ini" | "cfg" | "conf" => Language::Toml,
            "json" => Language::Json,
            "html" | "htm" | "xml" => Language::Html,
            "css" => Language::Css,
            _ => Language::Text,
        }
    }

    pub fn from_name(name: &str) -> Option<Language> {
        Some(match name.to_lowercase().as_str() {
            "rust" | "rs" => Language::Rust,
            "mould" => Language::Mould,
            "python" | "py" => Language::Python,
            "javascript" | "js" | "node" => Language::JavaScript,
            "typescript" | "ts" => Language::TypeScript,
            "c" => Language::C,
            "cpp" | "c++" => Language::Cpp,
            "kotlin" | "kt" => Language::Kotlin,
            "ruby" | "rb" => Language::Ruby,
            "shell" | "sh" | "bash" | "zsh" => Language::Shell,
            "go" => Language::Go,
            "java" => Language::Java,
            "markdown" | "md" => Language::Markdown,
            "toml" | "rdza" => Language::Toml,
            "json" => Language::Json,
            "html" | "xml" => Language::Html,
            "css" => Language::Css,
            "text" | "txt" | "plain" => Language::Text,
            _ => return None,
        })
    }

    pub fn all() -> &'static [Language] {
        &[
            Language::Rust,
            Language::Mould,
            Language::Python,
            Language::JavaScript,
            Language::TypeScript,
            Language::C,
            Language::Cpp,
            Language::Kotlin,
            Language::Ruby,
            Language::Shell,
            Language::Go,
            Language::Java,
            Language::Markdown,
            Language::Toml,
            Language::Json,
            Language::Html,
            Language::Css,
            Language::Text,
        ]
    }

    fn keywords(self) -> &'static [&'static str] {
        match self {
            Language::Rust => &[
                "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else",
                "enum", "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop",
                "match", "mod", "move", "mut", "pub", "ref", "return", "self", "Self", "static",
                "struct", "super", "trait", "true", "type", "unsafe", "use", "where", "while",
            ],
            Language::Mould => &[
                "manifest", "mould", "fn", "let", "mut", "if", "else", "for", "while", "return",
                "break", "continue", "import", "use", "class", "extends", "true", "false",
                "int", "float", "bool", "string", "void", "list", "map", "print", "permissions",
                "name",
            ],
            Language::Python => &[
                "and", "as", "assert", "async", "await", "break", "class", "continue", "def",
                "del", "elif", "else", "except", "False", "finally", "for", "from", "global",
                "if", "import", "in", "is", "lambda", "None", "nonlocal", "not", "or", "pass",
                "raise", "return", "True", "try", "while", "with", "yield", "print",
            ],
            Language::JavaScript | Language::TypeScript => &[
                "async", "await", "break", "case", "catch", "class", "const", "continue",
                "default", "delete", "do", "else", "export", "extends", "false", "finally",
                "for", "function", "if", "import", "in", "instanceof", "let", "new", "null",
                "of", "return", "static", "super", "switch", "this", "throw", "true", "try",
                "typeof", "undefined", "var", "void", "while", "yield", "interface", "type",
                "enum", "implements", "readonly", "public", "private",
            ],
            Language::C | Language::Cpp => &[
                "auto", "break", "case", "char", "class", "const", "continue", "default", "do",
                "double", "else", "enum", "extern", "false", "float", "for", "goto", "if",
                "inline", "int", "long", "namespace", "new", "nullptr", "private", "protected",
                "public", "return", "short", "signed", "sizeof", "static", "struct", "switch",
                "template", "this", "true", "typedef", "typename", "union", "unsigned", "using",
                "virtual", "void", "volatile", "while", "bool", "override", "constexpr",
            ],
            Language::Kotlin => &[
                "as", "break", "class", "continue", "data", "do", "else", "false", "for", "fun",
                "if", "import", "in", "interface", "is", "null", "object", "package", "return",
                "sealed", "super", "this", "throw", "true", "try", "typealias", "typeof", "val",
                "var", "when", "while", "override", "private", "protected", "public", "internal",
                "open", "abstract", "suspend", "inline", "companion", "init", "out", "reified",
            ],
            Language::Ruby => &[
                "alias", "and", "begin", "break", "case", "class", "def", "defined", "do",
                "else", "elsif", "end", "ensure", "false", "for", "if", "in", "module", "next",
                "nil", "not", "or", "redo", "rescue", "retry", "return", "self", "super", "then",
                "true", "undef", "unless", "until", "when", "while", "yield", "require", "puts",
                "attr_accessor",
            ],
            Language::Shell => &[
                "if", "then", "else", "elif", "fi", "case", "esac", "for", "while", "until",
                "do", "done", "function", "return", "break", "continue", "local", "export",
                "readonly", "declare", "echo", "printf", "cd", "pwd", "test", "source", "exit",
                "set", "shift", "trap", "eval", "exec",
            ],
            Language::Go => &[
                "break", "case", "chan", "const", "continue", "default", "defer", "else",
                "fallthrough", "for", "func", "go", "goto", "if", "import", "interface", "map",
                "package", "range", "return", "select", "struct", "switch", "type", "var",
                "true", "false", "nil",
            ],
            Language::Java => &[
                "abstract", "break", "case", "catch", "class", "const", "continue", "default",
                "do", "else", "enum", "extends", "false", "final", "finally", "for", "if",
                "implements", "import", "instanceof", "interface", "new", "null", "package",
                "private", "protected", "public", "return", "static", "super", "switch", "this",
                "throw", "throws", "true", "try", "void", "while", "var", "record", "sealed",
            ],
            Language::Css => &[
                "important", "media", "import", "font-face", "keyframes", "root", "hover",
                "focus", "active",
            ],
            _ => &[],
        }
    }

    fn hash_comment(self) -> bool {
        matches!(
            self,
            Language::Python
                | Language::Ruby
                | Language::Shell
                | Language::Toml
                | Language::Mould
        )
    }

    fn slash_comment(self) -> bool {
        matches!(
            self,
            Language::Rust
                | Language::Mould
                | Language::JavaScript
                | Language::TypeScript
                | Language::C
                | Language::Cpp
                | Language::Kotlin
                | Language::Go
                | Language::Java
                | Language::Css
        )
    }

    fn block_comment(self) -> bool {
        matches!(
            self,
            Language::Rust
                | Language::JavaScript
                | Language::TypeScript
                | Language::C
                | Language::Cpp
                | Language::Kotlin
                | Language::Go
                | Language::Java
                | Language::Css
                | Language::Mould
        )
    }
}

// Paleta ANSI (256-kolorowa niepotrzebna; podstawowe kody działają
// też w Termux). Reset po każdym tokenie.
const RESET: &str = "\x1b[0m";
const KEYWORD: &str = "\x1b[1;35m"; // pogrubiony magenta
const STRING: &str = "\x1b[32m"; // zielony
const NUMBER: &str = "\x1b[33m"; // żółty
const COMMENT: &str = "\x1b[2;37m"; // przygaszony szary
const TYPE: &str = "\x1b[36m"; // cyjan
const FUNC: &str = "\x1b[1;34m"; // pogrubiony niebieski
const BRACKET: &str = "\x1b[1;33m"; // MOULD [] / makra
const HEADING: &str = "\x1b[1;36m";
const KEY: &str = "\x1b[34m";

fn paint(out: &mut String, color: &str, text: &str) {
    if text.is_empty() {
        return;
    }
    out.push_str(color);
    out.push_str(text);
    out.push_str(RESET);
}

/// Stan między liniami: otwarty komentarz blokowy / napis potrójny.
#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    Normal,
    BlockComment,
    TripleString(char),
}

/// Podświetla jedną linię (bez znaku nowej linii).
pub fn highlight_line(line: &str, lang: Language) -> String {
    let mut state = State::Normal;
    highlight_line_state(line, lang, &mut state)
}

/// Podświetla cały tekst, zachowując znaki nowej linii 1:1
/// (komentarze blokowe i napisy potrójne Pythona przechodzą
/// przez linie).
pub fn highlight_text(text: &str, lang: Language) -> String {
    let mut state = State::Normal;
    let mut out = String::with_capacity(text.len() * 2);
    for part in text.split_inclusive('\n') {
        let (line, nl) = match part.strip_suffix('\n') {
            Some(l) => (l.strip_suffix('\r').unwrap_or(l), if part.ends_with("\r\n") { "\r\n" } else { "\n" }),
            None => (part, ""),
        };
        out.push_str(&highlight_line_state(line, lang, &mut state));
        out.push_str(nl);
    }
    out
}

fn highlight_line_state(line: &str, lang: Language, state: &mut State) -> String {
    if lang == Language::Text {
        return line.to_string();
    }
    if lang == Language::Markdown {
        return highlight_markdown(line);
    }
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len() * 2);
    let mut i = 0usize;
    let seg = |from: usize, to: usize| -> String { chars[from..to].iter().collect() };

    // Kontynuacja z poprzedniej linii.
    match *state {
        State::BlockComment => {
            if let Some(end) = find_seq(&chars, 0, &['*', '/']) {
                paint(&mut out, COMMENT, &seg(0, end + 2));
                i = end + 2;
                *state = State::Normal;
            } else {
                paint(&mut out, COMMENT, line);
                return out;
            }
        }
        State::TripleString(q) => {
            if let Some(end) = find_seq(&chars, 0, &[q, q, q]) {
                paint(&mut out, STRING, &seg(0, end + 3));
                i = end + 3;
                *state = State::Normal;
            } else {
                paint(&mut out, STRING, line);
                return out;
            }
        }
        State::Normal => {}
    }

    while i < chars.len() {
        let c = chars[i];
        let rest = &chars[i..];

        // Komentarze.
        if lang.slash_comment() && rest.starts_with(&['/', '/']) {
            paint(&mut out, COMMENT, &seg(i, chars.len()));
            break;
        }
        if lang.block_comment() && rest.starts_with(&['/', '*']) {
            match find_seq(&chars, i + 2, &['*', '/']) {
                Some(end) => {
                    paint(&mut out, COMMENT, &seg(i, end + 2));
                    i = end + 2;
                }
                None => {
                    paint(&mut out, COMMENT, &seg(i, chars.len()));
                    *state = State::BlockComment;
                    break;
                }
            }
            continue;
        }
        if lang == Language::Html && rest.starts_with(&['<', '!', '-', '-']) {
            paint(&mut out, COMMENT, &seg(i, chars.len()));
            break;
        }
        if c == '#' {
            // Rust: atrybut #[...] / #![...] — nie komentarz.
            if lang == Language::Rust
                && (rest.get(1) == Some(&'[')
                    || (rest.get(1) == Some(&'!') && rest.get(2) == Some(&'[')))
            {
                let mut j = i + 1;
                let mut depth = 0i32;
                while j < chars.len() {
                    match chars[j] {
                        '[' => depth += 1,
                        ']' => {
                            depth -= 1;
                            if depth == 0 {
                                j += 1;
                                break;
                            }
                        }
                        _ => {}
                    }
                    j += 1;
                }
                paint(&mut out, BRACKET, &seg(i, j));
                i = j;
                continue;
            }
            // C/C++: dyrektywa preprocesora.
            if matches!(lang, Language::C | Language::Cpp) && line[..byte_idx(line, i)].trim().is_empty() {
                paint(&mut out, KEYWORD, &seg(i, chars.len()));
                break;
            }
            if lang.hash_comment() {
                paint(&mut out, COMMENT, &seg(i, chars.len()));
                break;
            }
        }

        // Napisy.
        if c == '"' || c == '\'' || c == '`' {
            // Rust: lifetime 'a / 'static to nie napis.
            if lang == Language::Rust && c == '\'' {
                let nxt = chars.get(i + 1).copied();
                let after = chars.get(i + 2).copied();
                if nxt.is_some_and(|x| x.is_alphabetic() || x == '_')
                    && after != Some('\'')
                {
                    let mut j = i + 1;
                    while j < chars.len() && (chars[j].is_alphanumeric() || chars[j] == '_') {
                        j += 1;
                    }
                    paint(&mut out, BRACKET, &seg(i, j));
                    i = j;
                    continue;
                }
            }
            // Python: napis potrójny.
            if lang == Language::Python
                && (c == '"' || c == '\'')
                && rest.starts_with(&[c, c, c])
            {
                match find_seq(&chars, i + 3, &[c, c, c]) {
                    Some(end) => {
                        paint(&mut out, STRING, &seg(i, end + 3));
                        i = end + 3;
                    }
                    None => {
                        paint(&mut out, STRING, &seg(i, chars.len()));
                        *state = State::TripleString(c);
                        i = chars.len();
                    }
                }
                continue;
            }
            // Zwykły napis do końca linii (z escape'ami; w Shellu
            // pojedynczy cudzysłów nie ma escape'ów, ale przyjęcie
            // ich tu co najwyżej przedłuży kolor o znak).
            let mut j = i + 1;
            while j < chars.len() {
                if chars[j] == '\\' && c != '\'' {
                    j += 2;
                    continue;
                }
                if chars[j] == c {
                    j += 1;
                    break;
                }
                j += 1;
            }
            let j = j.min(chars.len());
            paint(&mut out, STRING, &seg(i, j));
            i = j;
            continue;
        }

        // Liczby (też 0x.., 1_000, 3.14, sufiksy typu 42u32).
        if c.is_ascii_digit()
            && (i == 0 || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '_'))
        {
            let mut j = i;
            while j < chars.len()
                && (chars[j].is_alphanumeric() || chars[j] == '_' || chars[j] == '.')
            {
                // kropka tylko gdy po niej cyfra (nie zakres 1..2)
                if chars[j] == '.'
                    && !chars.get(j + 1).is_some_and(|x| x.is_ascii_digit())
                {
                    break;
                }
                j += 1;
            }
            paint(&mut out, NUMBER, &seg(i, j));
            i = j;
            continue;
        }

        // Identyfikatory / słowa kluczowe.
        if c.is_alphabetic() || c == '_' || (lang == Language::Shell && c == '$') {
            let mut j = i;
            if chars[j] == '$' {
                j += 1;
                if j < chars.len() && chars[j] == '{' {
                    while j < chars.len() && chars[j] != '}' {
                        j += 1;
                    }
                    j = (j + 1).min(chars.len());
                    paint(&mut out, TYPE, &seg(i, j));
                    i = j;
                    continue;
                }
            }
            while j < chars.len() && (chars[j].is_alphanumeric() || chars[j] == '_') {
                j += 1;
            }
            if j == i {
                out.push(c);
                i += 1;
                continue;
            }
            let word = seg(i, j);
            let bare = word.trim_start_matches('$');
            // Makro Rust: nazwa!
            if lang == Language::Rust && chars.get(j) == Some(&'!') && chars.get(j + 1) != Some(&'=') {
                paint(&mut out, BRACKET, &seg(i, j + 1));
                i = j + 1;
                continue;
            }
            if lang.keywords().contains(&bare) {
                paint(&mut out, KEYWORD, &word);
            } else if bare.chars().next().is_some_and(|x| x.is_uppercase()) {
                paint(&mut out, TYPE, &word);
            } else if matches!(chars.get(j), Some('('))
                || (lang == Language::Mould && chars.get(j) == Some(&'['))
            {
                paint(&mut out, FUNC, &word);
            } else if matches!(lang, Language::Toml | Language::Json)
                && chars[j..].iter().take_while(|x| x.is_whitespace()).count() < chars.len() - j
                && chars[j..]
                    .iter()
                    .find(|x| !x.is_whitespace())
                    .is_some_and(|x| *x == '=' || *x == ':')
            {
                paint(&mut out, KEY, &word);
            } else {
                out.push_str(&word);
            }
            i = j;
            continue;
        }

        // Nawiasy wywołania MOULD: [] wyróżnione.
        if lang == Language::Mould && (c == '[' || c == ']') {
            paint(&mut out, BRACKET, &seg(i, i + 1));
            i += 1;
            continue;
        }
        // Znaczniki HTML.
        if lang == Language::Html && c == '<' {
            let mut j = i + 1;
            while j < chars.len() && chars[j] != '>' {
                j += 1;
            }
            let j = (j + 1).min(chars.len());
            paint(&mut out, KEYWORD, &seg(i, j));
            i = j;
            continue;
        }

        out.push(c);
        i += 1;
    }
    out
}

fn highlight_markdown(line: &str) -> String {
    let trimmed = line.trim_start();
    if trimmed.starts_with('#') {
        let mut out = String::new();
        paint(&mut out, HEADING, line);
        return out;
    }
    if trimmed.starts_with("```") {
        let mut out = String::new();
        paint(&mut out, COMMENT, line);
        return out;
    }
    // `kod` w linii i **pogrubienie** — prosto, bez zagnieżdżeń.
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '`' {
            if let Some(end) = (i + 1..chars.len()).find(|&k| chars[k] == '`') {
                let text: String = chars[i..=end].iter().collect();
                paint(&mut out, STRING, &text);
                i = end + 1;
                continue;
            }
        }
        if chars[i..].starts_with(&['*', '*']) {
            if let Some(end) = find_seq(&chars, i + 2, &['*', '*']) {
                let text: String = chars[i..end + 2].iter().collect();
                paint(&mut out, HEADING, &text);
                i = end + 2;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn find_seq(chars: &[char], from: usize, seq: &[char]) -> Option<usize> {
    if seq.is_empty() || chars.len() < seq.len() {
        return None;
    }
    (from..=chars.len() - seq.len()).find(|&k| &chars[k..k + seq.len()] == seq)
}

fn byte_idx(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(b, _)| b)
        .unwrap_or(s.len())
}

/// Usuwa kody ANSI (do testów i wyjścia plain).
pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            // CSI ... litera końcowa
            let it = chars.by_ref();
            if it.next() == Some('[') {
                for d in it {
                    if ('\x40'..='\x7e').contains(&d) {
                        break;
                    }
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_by_extension() {
        assert_eq!(Language::from_path(Path::new("a.rs")), Language::Rust);
        assert_eq!(Language::from_path(Path::new("a.mould")), Language::Mould);
        assert_eq!(Language::from_path(Path::new("a.py")), Language::Python);
        assert_eq!(Language::from_path(Path::new("Cargo.rdza")), Language::Toml);
        assert_eq!(Language::from_path(Path::new("x.unknownext")), Language::Text);
        assert_eq!(Language::from_name("c++"), Some(Language::Cpp));
        assert_eq!(Language::from_name("brainfuck"), None);
    }

    #[test]
    fn highlight_roundtrip_strips_to_original() {
        let samples = [
            (Language::Rust, "fn main() { let x: i32 = 42; println!(\"{x}\"); } // c\n"),
            (Language::Mould, "fn main[] {\n    print[\"suma:\", suma[liczby]];\n}\n"),
            (Language::Python, "def f(x):\n    return f\"{x}\"  # komentarz\n"),
            (Language::Shell, "echo \"cześć $HOME\" # hi\n"),
            (Language::Markdown, "# Tytuł\ntekst `kod` i **mocny**\n"),
            (Language::Toml, "[package]\nname = \"zlom-edit\"\n"),
        ];
        for (lang, src) in samples {
            let hl = highlight_text(src, lang);
            assert_eq!(strip_ansi(&hl), src, "{lang:?}");
            assert!(hl.contains("\x1b["), "{lang:?} bez ANSI");
        }
    }

    #[test]
    fn mould_brackets_and_keywords_colored() {
        let hl = highlight_line("print[42];", Language::Mould);
        assert!(hl.contains(&format!("{BRACKET}[{RESET}")), "{hl:?}");
        assert!(hl.contains(&format!("{BRACKET}]{RESET}")), "{hl:?}");
        assert!(hl.contains(KEYWORD) || hl.contains(FUNC));
        let rust = highlight_line("let s: &'static str = \"x\";", Language::Rust);
        assert!(strip_ansi(&rust).contains("'static"));
        assert!(rust.contains(KEYWORD));
    }

    #[test]
    fn block_comment_and_triple_string_span_lines() {
        let src = "let a = 1; /* start\nśrodek */ let b = 2;\n";
        let hl = highlight_text(src, Language::Rust);
        assert_eq!(strip_ansi(&hl), src);
        assert!(hl.lines().nth(1).unwrap().contains(COMMENT));
        let py = "x = \"\"\"a\nb\"\"\"\ny = 1\n";
        let hl = highlight_text(py, Language::Python);
        assert_eq!(strip_ansi(&hl), py);
        assert!(hl.lines().nth(1).unwrap().contains(STRING));
    }
}

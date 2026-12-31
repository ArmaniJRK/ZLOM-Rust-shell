//! Translations — dwukierunkowe tłumacze kodu między Rustem, Pythonem,
//! Kotlinem, JavaScriptem (Node.js), C, C++, Ruby i MOULD.
//!
//! Architektura: wspólna reprezentacja pośrednia (IR) obsługiwanego
//! podzbioru języków. Każdy język ma frontend (źródło -> IR) i backend
//! (IR -> źródło), więc dowolna para języków działa przez IR — programy
//! mogą automatycznie tłumaczyć skrypty na Rust (i odwrotnie) przez API:
//!
//! ```rust
//! use translations::{translate, Language};
//!
//! let rust = translate("x = 40 + 2\nprint(x)\n", Language::Python, Language::Rust).unwrap();
//! assert!(rust.contains("println!"));
//! ```

pub mod cli;
pub mod platform;

mod brace;
mod emit;
mod ir;
mod lexer;
pub(crate) mod mould;
mod parser;
mod python;
mod ruby;

pub use ir::{Class, Expr, Field, Function, Item, Part, Program, Stmt, Type};

use std::fmt;

/// Maksymalny rozmiar kodu źródłowego (bajty). Chroni przed DoS
/// pamięcią przy tłumaczeniu niezaufanego/huge wejścia.
pub const MAX_SOURCE_BYTES: usize = 2 * 1024 * 1024;
/// Maksymalna liczba tokenów z jednego źródła.
pub const MAX_TOKENS: usize = 200_000;
/// Maksymalna głębokość zagnieżdżenia wyrażeń/instrukcji.
/// Chroni rekurencyjny parser, emitter i Drop IR przed stack overflow
/// (32, nie więcej: ramki debug parsera są duże, a wątek testowy/
/// osadzony może mieć tylko 2 MiB stosu).
pub const MAX_DEPTH: usize = 32;
/// Maksymalny rozmiar wygenerowanego kodu (bajty).
pub const MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Rust,
    Python,
    Kotlin,
    JavaScript,
    C,
    Cpp,
    Ruby,
    Mould,
}

impl Language {
    pub fn all() -> [Language; 8] {
        [
            Language::Rust,
            Language::Python,
            Language::Kotlin,
            Language::JavaScript,
            Language::C,
            Language::Cpp,
            Language::Ruby,
            Language::Mould,
        ]
    }

    pub fn name(&self) -> &'static str {
        match self {
            Language::Rust => "rust",
            Language::Python => "python",
            Language::Kotlin => "kotlin",
            Language::JavaScript => "javascript",
            Language::C => "c",
            Language::Cpp => "cpp",
            Language::Ruby => "ruby",
            Language::Mould => "mould",
        }
    }

    pub fn extension(&self) -> &'static str {
        match self {
            Language::Rust => "rs",
            Language::Python => "py",
            Language::Kotlin => "kt",
            Language::JavaScript => "js",
            Language::C => "c",
            Language::Cpp => "cpp",
            Language::Ruby => "rb",
            Language::Mould => "mould",
        }
    }

    pub fn from_name(name: &str) -> Option<Language> {
        Some(match name.to_ascii_lowercase().as_str() {
            "rust" | "rs" => Language::Rust,
            "python" | "py" => Language::Python,
            "kotlin" | "kt" => Language::Kotlin,
            "javascript" | "js" | "node" | "nodejs" | "node.js" => Language::JavaScript,
            "c" => Language::C,
            "cpp" | "c++" | "cxx" | "cc" => Language::Cpp,
            "ruby" | "rb" => Language::Ruby,
            "mould" => Language::Mould,
            _ => return None,
        })
    }

    pub fn from_extension(ext: &str) -> Option<Language> {
        Self::from_name(ext)
    }
}

impl fmt::Display for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Error {
    pub line: Option<usize>,
    pub col: Option<usize>,
    /// Nazwa konstrukcji, której dotyczy błąd (np. "class", "method '.foo()'").
    pub construct: Option<String>,
    pub message: String,
}

impl Error {
    pub fn at(line: usize, message: &str) -> Self {
        Error {
            line: Some(line),
            col: None,
            construct: None,
            message: message.to_string(),
        }
    }
    pub fn at_col(line: usize, col: usize, message: &str) -> Self {
        Error {
            line: Some(line),
            col: Some(col),
            construct: None,
            message: message.to_string(),
        }
    }
    pub fn construct(line: usize, col: usize, construct: &str, message: &str) -> Self {
        Error {
            line: Some(line),
            col: Some(col),
            construct: Some(construct.to_string()),
            message: message.to_string(),
        }
    }
    pub fn msg(message: &str) -> Self {
        Error {
            line: None,
            col: None,
            construct: None,
            message: message.to_string(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.line, self.col) {
            (Some(line), Some(col)) => write!(f, "line {line}:{col}: {}", self.message),
            (Some(line), None) => write!(f, "line {line}: {}", self.message),
            _ => f.write_str(&self.message),
        }
    }
}

impl std::error::Error for Error {}

/// Parsuje kod źródłowy do wspólnej reprezentacji pośredniej.
pub fn parse(source: &str, from: Language) -> Result<Program, Error> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err(Error::msg(&format!(
            "source too large: {} bytes (limit {MAX_SOURCE_BYTES})",
            source.len()
        )));
    }
    match from {
        Language::Python => python::parse(source),
        Language::Ruby => ruby::parse(source),
        Language::Mould => mould::parse_program(source),
        lang => brace::parse(source, lang),
    }
}

/// Generuje kod w języku docelowym z reprezentacji pośredniej.
pub fn generate(program: &Program, to: Language) -> Result<String, Error> {
    if to == Language::Mould {
        return mould::emit_mould(program);
    }
    emit::emit(program, to)
}

/// Tłumaczy kod z jednego języka na drugi przez IR.
/// Działa dla każdej pary, w tym X -> Rust i Rust -> X.
pub fn translate(source: &str, from: Language, to: Language) -> Result<String, Error> {
    let program = parse(source, from)?;
    generate(&program, to)
}

/// Parsuje plik MOULD z modułami plikowymi (`import geo;` ładuje
/// `geo.mould`/`geo/mod.mould` z drzewa katalogu pliku) i generykami
/// monomorfizowanymi do IR.
pub fn parse_mould_file(path: &std::path::Path) -> Result<Program, Error> {
    mould::parse_program_file(path)
}

/// Tłumaczy plik MOULD (z modułami i generykami) na język docelowy.
pub fn translate_mould_file(path: &std::path::Path, to: Language) -> Result<String, Error> {
    generate(&parse_mould_file(path)?, to)
}

/// Tłumaczy źródło MOULD z modułami w pamięci (`geo` -> źródło modułu).
pub fn translate_mould_with_modules(
    source: &str,
    modules: &[(String, String)],
    to: Language,
) -> Result<String, Error> {
    generate(&mould::parse_program_with_modules(source, modules)?, to)
}

/// Tłumaczy źródło MOULD, rozwiązując `import` względem katalogu
/// (np. katalogu pliku wejściowego w CLI).
pub fn translate_mould_at(
    source: &str,
    base_dir: &std::path::Path,
    to: Language,
) -> Result<String, Error> {
    generate(&mould::parse_program_at(source, base_dir)?, to)
}

/// Skrót: dowolny język -> Rust.
pub fn to_rust(source: &str, from: Language) -> Result<String, Error> {
    translate(source, from, Language::Rust)
}

/// Skrót: Rust -> dowolny język.
pub fn from_rust(source: &str, to: Language) -> Result<String, Error> {
    translate(source, Language::Rust, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PY: &str = "x = 40 + 2\nname = \"ZLOM\"\nprint(f\"{name}: {x}\")\n";

    #[test]
    fn python_to_rust() {
        let out = translate(PY, Language::Python, Language::Rust).unwrap();
        assert!(out.contains("fn main()"), "{out}");
        assert!(out.contains("let x: i64 = (40 + 2);"), "{out}");
        assert!(out.contains("println!(\"{}: {}\", name, x);"), "{out}");
    }

    #[test]
    fn rust_to_python() {
        let src = "fn main() {\n    let x = 40 + 2;\n    println!(\"{}\", x);\n}\n";
        let out = translate(src, Language::Rust, Language::Python).unwrap();
        assert!(out.contains("x = (40 + 2)"), "{out}");
        assert!(out.contains("print(x)"), "{out}");
    }

    #[test]
    fn every_language_to_rust_and_back() {
        let samples: [(Language, &str); 6] = [
            (Language::Python, "total = 0\nfor i in range(5):\n    total += i\nprint(total)\n"),
            (Language::Ruby, "total = 0\n(0...5).each do |i|\n  total += i\nend\nputs total\n"),
            (Language::JavaScript, "let total = 0;\nfor (let i = 0; i < 5; i++) {\n  total += i;\n}\nconsole.log(total);\n"),
            (Language::Kotlin, "fun main() {\n    var total = 0\n    for (i in 0 until 5) {\n        total += i\n    }\n    println(total)\n}\n"),
            (Language::C, "#include <stdio.h>\nint main() {\n    long long total = 0;\n    for (long long i = 0; i < 5; i++) {\n        total += i;\n    }\n    printf(\"%lld\\n\", total);\n    return 0;\n}\n"),
            (Language::Cpp, "#include <iostream>\nint main() {\n    long long total = 0;\n    for (long long i = 0; i < 5; i++) {\n        total += i;\n    }\n    std::cout << total << std::endl;\n    return 0;\n}\n"),
        ];
        for (lang, src) in samples {
            let rust = translate(src, lang, Language::Rust)
                .unwrap_or_else(|e| panic!("{lang} -> rust: {e}"));
            assert!(rust.contains("for i in 0..5"), "{lang} -> rust:\n{rust}");
            assert!(rust.contains("println!"), "{lang} -> rust:\n{rust}");
            let back = translate(&rust, Language::Rust, lang)
                .unwrap_or_else(|e| panic!("rust -> {lang}: {e}"));
            assert!(!back.trim().is_empty(), "rust -> {lang} empty");
        }
    }

    #[test]
    fn function_roundtrip_python_rust_python() {
        let py = "def add(a, b):\n    return a + b\n\nprint(add(2, 3))\n";
        let rust = translate(py, Language::Python, Language::Rust).unwrap();
        assert!(rust.contains("fn add(a: i64, b: i64) -> i64"), "{rust}");
        let back = translate(&rust, Language::Rust, Language::Python).unwrap();
        assert!(back.contains("def add(a, b):"), "{back}");
        assert!(back.contains("return (a + b)"), "{back}");
        assert!(back.contains("print(add(2, 3))"), "{back}");
    }

    #[test]
    fn cross_language_via_ir() {
        // Python -> Ruby bez udziału Rusta, przez IR
        let out = translate(PY, Language::Python, Language::Ruby).unwrap();
        assert!(out.contains("puts"), "{out}");
        assert!(out.contains("#{name}"), "{out}");
    }

    #[test]
    fn unsupported_construct_is_clear_error() {
        let err = translate("import os\nprint(1)\n", Language::Python, Language::Rust).unwrap_err();
        assert!(err.to_string().contains("import"), "{err}");
        assert!(err.line.is_some());
        // klasa podstawowa jest obsługiwana od 0.4.0
        let out = translate("class Foo:\n    pass\n", Language::Python, Language::Rust).unwrap();
        assert!(out.contains("struct Foo"), "{out}");
    }

    #[test]
    fn if_while_and_types() {
        let py = "n = 10\nwhile n > 0:\n    n -= 3\nif n == 1:\n    print(\"one\")\nelse:\n    print(\"other\")\n";
        let rust = translate(py, Language::Python, Language::Rust).unwrap();
        assert!(rust.contains("let mut n = 10;"), "{rust}");
        assert!(rust.contains("while (n > 0)"), "{rust}");
        assert!(rust.contains("if (n == 1)"), "{rust}");
        assert!(rust.contains("} else {"), "{rust}");
    }
}

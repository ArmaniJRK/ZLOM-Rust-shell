//! 11 rdzeni języków silnika CX80.
//!
//! CX80 jest silnikiem: każdy z 11 języków (rust, mould, python,
//! kotlin, node, c, cpp, ruby oraz od 0.3.0 go, java, php) ma własny
//! rdzeń w osobnym module
//! (`cores::rust`, `cores::mould`, ...). Rdzeń niesie reguły swojej
//! składni (formy print, przypisań i funkcji, komentarze, literały,
//! styl bloków), wykrywa swoją składnię scoringiem markerów, parsuje
//! fragment do wspólnego AST/IR CX80, emituje AST w swojej składni,
//! sprawdza źródło (`check`) i ma snippet dowodowy wypisujący 42.
//!
//! Uczciwie: rdzenie to frontendy/backendy nad wspólnym IR podzbioru
//! Translations, nie pełne natywne runtime'y/VM każdego języka —
//! nie ma tu wbudowanego interpretera Pythona/Node ani JVM. Wykonanie
//! idzie przez kompilację wspólnego AST do Rusta (silnik, `engine`).
//! Skrypty język2język Translations i `translate` zostają bez zmian
//! (dalej 8 języków i 56 skryptów); rdzenie go/java/php żyją tylko
//! w CX80 i emitują własnymi generatorami, pozostałe korzystają
//! z biblioteki Translations, nie zastępują jej. Nazwa CX80 zostaje
//! (marka C+x8+0), w środku od 0.3.0 jest już x11.

pub mod c;
pub mod cpp;
pub mod go;
pub mod java;
pub mod kotlin;
pub mod mould;
pub mod node;
pub mod php;
pub mod python;
pub mod ruby;
pub mod rust;

use translations::Language;

use crate::syntax::{self, Program, SyntaxEntry};

/// Język rdzenia CX80: 8 języków Translations plus go/java/php,
/// które żyją tylko w CX80 (Translations i 56 skryptów język2język
/// zostają bez zmian).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CoreLanguage {
    Rust,
    Mould,
    Python,
    Kotlin,
    Node,
    C,
    Cpp,
    Ruby,
    Go,
    Java,
    Php,
}

impl CoreLanguage {
    pub fn all() -> [CoreLanguage; 11] {
        [
            CoreLanguage::Rust,
            CoreLanguage::Mould,
            CoreLanguage::Python,
            CoreLanguage::Kotlin,
            CoreLanguage::Node,
            CoreLanguage::C,
            CoreLanguage::Cpp,
            CoreLanguage::Ruby,
            CoreLanguage::Go,
            CoreLanguage::Java,
            CoreLanguage::Php,
        ]
    }

    /// Nazwa języka (node ma nazwę javascript jak w Translations).
    pub fn name(&self) -> &'static str {
        match self {
            CoreLanguage::Rust => "rust",
            CoreLanguage::Mould => "mould",
            CoreLanguage::Python => "python",
            CoreLanguage::Kotlin => "kotlin",
            CoreLanguage::Node => "javascript",
            CoreLanguage::C => "c",
            CoreLanguage::Cpp => "cpp",
            CoreLanguage::Ruby => "ruby",
            CoreLanguage::Go => "go",
            CoreLanguage::Java => "java",
            CoreLanguage::Php => "php",
        }
    }

    /// Etykieta CX80 (node zamiast javascript).
    pub fn label(&self) -> &'static str {
        match self {
            CoreLanguage::Node => "node",
            other => other.name(),
        }
    }

    pub fn extension(&self) -> &'static str {
        match self {
            CoreLanguage::Rust => "rs",
            CoreLanguage::Mould => "mould",
            CoreLanguage::Python => "py",
            CoreLanguage::Kotlin => "kt",
            CoreLanguage::Node => "js",
            CoreLanguage::C => "c",
            CoreLanguage::Cpp => "cpp",
            CoreLanguage::Ruby => "rb",
            CoreLanguage::Go => "go",
            CoreLanguage::Java => "java",
            CoreLanguage::Php => "php",
        }
    }

    /// Odpowiednik w Translations; go/java/php nie mają go celowo.
    pub fn translations(&self) -> Option<Language> {
        match self {
            CoreLanguage::Rust => Some(Language::Rust),
            CoreLanguage::Mould => Some(Language::Mould),
            CoreLanguage::Python => Some(Language::Python),
            CoreLanguage::Kotlin => Some(Language::Kotlin),
            CoreLanguage::Node => Some(Language::JavaScript),
            CoreLanguage::C => Some(Language::C),
            CoreLanguage::Cpp => Some(Language::Cpp),
            CoreLanguage::Ruby => Some(Language::Ruby),
            CoreLanguage::Go | CoreLanguage::Java | CoreLanguage::Php => None,
        }
    }

    pub fn from_name(name: &str) -> Option<CoreLanguage> {
        let lower = name.to_ascii_lowercase();
        CoreLanguage::all().into_iter().find(|lang| {
            lang.label() == lower
                || lang.name() == lower
                || matches!(
                    (lang, lower.as_str()),
                    (CoreLanguage::Rust, "rs")
                        | (CoreLanguage::Python, "py")
                        | (CoreLanguage::Kotlin, "kt")
                        | (CoreLanguage::Node, "js" | "nodejs" | "node.js")
                        | (CoreLanguage::Cpp, "c++" | "cxx")
                        | (CoreLanguage::Ruby, "rb")
                        | (CoreLanguage::Go, "golang")
                )
        })
    }
}

/// Reguły składni jednego rdzenia języka.
#[derive(Debug, Clone, Copy)]
pub struct CoreRules {
    pub language: CoreLanguage,
    /// Etykieta CX80 (node zamiast javascript).
    pub label: &'static str,
    pub aliases: &'static [&'static str],
    pub extensions: &'static [&'static str],
    pub version: &'static str,
    pub print_forms: &'static [&'static str],
    pub assign_forms: &'static [&'static str],
    pub function_forms: &'static [&'static str],
    pub comment_forms: &'static [&'static str],
    pub literals: &'static [&'static str],
    pub block_style: &'static str,
    /// Markery wykrywania składni: (igła, waga).
    pub markers: &'static [(&'static str, i32)],
    /// Snippet dowodowy rdzenia: program wypisujący 42.
    pub snippet: &'static str,
}

/// Wynik `check` jednego rdzenia na fragmencie źródła.
#[derive(Debug, Clone)]
pub struct CoreCheck {
    pub language: CoreLanguage,
    pub label: &'static str,
    /// Scoring wykrycia tej składni w źródle.
    pub score: i32,
    pub ok: bool,
    pub error: Option<String>,
    pub syntax_map: Vec<SyntaxEntry>,
}

/// Rdzeń jednego języka w silniku CX80.
///
/// Domyślne `parse`/`emit`/`check` idą wspólną drogą silnika
/// (frontend pomieszanej składni z podpowiedzią tego rdzenia ->
/// wspólne AST -> kanoniczny Python -> Translations -> składnia
/// rdzenia), ale reguły, markery, scoring i snippet są każdego
/// rdzenia z osobna — rdzenie są realnie używane przez parser
/// (sekcje `@jezyk`, mapa składni) i przez `Engine`.
pub trait LanguageCore: Send + Sync {
    fn rules(&self) -> &'static CoreRules;

    fn language(&self) -> CoreLanguage {
        self.rules().language
    }

    fn label(&self) -> &'static str {
        self.rules().label
    }

    fn version(&self) -> &'static str {
        self.rules().version
    }

    fn snippet(&self) -> &'static str {
        self.rules().snippet
    }

    /// Jak bardzo źródło wygląda na składnię tego rdzenia.
    fn score(&self, source: &str) -> i32 {
        score_markers(self.rules(), source)
    }

    /// Parsuje fragment składni tego rdzenia do wspólnego AST/IR
    /// CX80 i waliduje jedną przestrzeń nazw.
    fn parse(&self, source: &str, src_name: &str) -> Result<Program, String> {
        let mut program = self.parse_fragment(source, src_name)?;
        syntax::resolve_and_validate(&mut program)?;
        Ok(program)
    }

    /// Parsuje fragment bez walidacji przestrzeni nazw: moduły
    /// pakietu CX80 są fragmentami jednego programu, więc zmienna
    /// z poprzedniego modułu jest tu jeszcze nieznana — walidacja
    /// idzie dopiero po merge w silniku.
    fn parse_fragment(&self, source: &str, src_name: &str) -> Result<Program, String> {
        syntax::parse_program(source, src_name, Some(self.label()))
    }

    /// Emituje wspólne AST w czystej składni tego rdzenia.
    /// Go/Java/PHP emitują własnymi generatorami kompletne programy
    /// (package main / klasa Main / plik <?php), reszta idzie przez
    /// kanoniczny Python i Translations.
    fn emit(&self, program: &Program) -> Result<String, String> {
        match self.language() {
            CoreLanguage::Go => return Ok(syntax::to_go(program)),
            CoreLanguage::Java => return Ok(syntax::to_java(program)),
            CoreLanguage::Php => return Ok(syntax::to_php(program)),
            _ => {}
        }
        let canonical = syntax::to_canonical_python(program);
        let target = self
            .language()
            .translations()
            .expect("rdzenie spoza Translations obsłużone wyżej");
        let body = if target == Language::Python {
            canonical
        } else {
            translations::translate(&canonical, Language::Python, target)
                .map_err(|e| format!("emit {}: {e}", self.label()))?
        };
        let comment = match target {
            Language::Python | Language::Ruby | Language::Mould => "#",
            _ => "//",
        };
        Ok(format!(
            "{comment} CX80 silnik: rdzeń {} emituje program ze wspólnego IR x11\n{body}",
            self.label()
        ))
    }

    /// Sprawdza fragment: parse + walidacja + kontrolne tłumaczenie
    /// na Rust (podzbiór IR), bez wykonywania kodu.
    fn check(&self, source: &str, src_name: &str) -> CoreCheck {
        let score = self.score(source);
        match self.parse(source, src_name) {
            Ok(program) => {
                let canonical = syntax::to_canonical_python(&program);
                let error = translations::translate(&canonical, Language::Python, Language::Rust)
                    .err()
                    .map(|e| format!("program nie tłumaczy się na Rust przez Translations: {e}"));
                CoreCheck {
                    language: self.language(),
                    label: self.label(),
                    score,
                    ok: error.is_none(),
                    error,
                    syntax_map: program.map,
                }
            }
            Err(e) => CoreCheck {
                language: self.language(),
                label: self.label(),
                score,
                ok: false,
                error: Some(e),
                syntax_map: Vec::new(),
            },
        }
    }
}

/// Scoring markerów rdzenia w źródle (każdy marker liczony raz,
/// żeby długi plik nie wygrywał samą długością).
pub fn score_markers(rules: &CoreRules, source: &str) -> i32 {
    rules
        .markers
        .iter()
        .filter(|(needle, _)| source.contains(needle))
        .map(|(_, weight)| *weight)
        .sum()
}

static RUST: rust::RustCore = rust::RustCore;
static MOULD: mould::MouldCore = mould::MouldCore;
static PYTHON: python::PythonCore = python::PythonCore;
static KOTLIN: kotlin::KotlinCore = kotlin::KotlinCore;
static NODE: node::NodeCore = node::NodeCore;
static C: c::CCore = c::CCore;
static CPP: cpp::CppCore = cpp::CppCore;
static RUBY: ruby::RubyCore = ruby::RubyCore;
static GO: go::GoCore = go::GoCore;
static JAVA: java::JavaCore = java::JavaCore;
static PHP: php::PhpCore = php::PhpCore;

/// Rejestr silnika: wszystkie 11 rdzeni, w kolejności CX80
/// (8 z Translations, potem go/java/php tylko w CX80).
pub fn all_cores() -> Vec<&'static dyn LanguageCore> {
    vec![
        &RUST, &MOULD, &PYTHON, &KOTLIN, &NODE, &C, &CPP, &RUBY, &GO, &JAVA, &PHP,
    ]
}

pub fn core_for_language(language: CoreLanguage) -> &'static dyn LanguageCore {
    match language {
        CoreLanguage::Rust => &RUST,
        CoreLanguage::Mould => &MOULD,
        CoreLanguage::Python => &PYTHON,
        CoreLanguage::Kotlin => &KOTLIN,
        CoreLanguage::Node => &NODE,
        CoreLanguage::C => &C,
        CoreLanguage::Cpp => &CPP,
        CoreLanguage::Ruby => &RUBY,
        CoreLanguage::Go => &GO,
        CoreLanguage::Java => &JAVA,
        CoreLanguage::Php => &PHP,
    }
}

/// Rdzeń po nazwie/etykiecie/aliasie (np. "node", "js", "c++", "py").
pub fn core_for_name(name: &str) -> Option<&'static dyn LanguageCore> {
    let lower = name.to_ascii_lowercase();
    all_cores().into_iter().find(|core| {
        core.label() == lower
            || core.language().name() == lower
            || core.rules().aliases.contains(&lower.as_str())
    })
}

pub fn core_for_extension(ext: &str) -> Option<&'static dyn LanguageCore> {
    let lower = ext.trim_start_matches('.').to_ascii_lowercase();
    all_cores()
        .into_iter()
        .find(|core| core.rules().extensions.contains(&lower.as_str()))
}

/// Etykiety wszystkich rdzeni (mapa składni, sekcje `@jezyk`).
pub fn core_labels() -> Vec<&'static str> {
    all_cores().iter().map(|core| core.label()).collect()
}

/// Wykrywanie składni: scoring każdego rdzenia, malejąco.
pub fn detect_cores(source: &str) -> Vec<(&'static dyn LanguageCore, i32)> {
    let mut scored: Vec<(&'static dyn LanguageCore, i32)> = all_cores()
        .into_iter()
        .map(|core| (core, core.score(source)))
        .collect();
    scored.sort_by_key(|(_, score)| std::cmp::Reverse(*score));
    scored
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_has_11_cores() {
        let cores = all_cores();
        assert_eq!(cores.len(), 11);
        let labels: Vec<&str> = cores.iter().map(|c| c.label()).collect();
        assert_eq!(
            labels,
            [
                "rust", "mould", "python", "kotlin", "node", "c", "cpp", "ruby", "go", "java",
                "php",
            ]
        );
        for core in cores {
            assert_eq!(core_for_language(core.language()).label(), core.label());
            assert_eq!(core_for_name(core.label()).unwrap().label(), core.label());
            for alias in core.rules().aliases {
                assert_eq!(core_for_name(alias).unwrap().label(), core.label());
            }
            for ext in core.rules().extensions {
                assert!(core_for_extension(ext).is_some(), "ext {ext}");
            }
        }
    }

    #[test]
    fn each_core_parses_and_emits_own_snippet() {
        for core in all_cores() {
            let program = core
                .parse(core.snippet(), "snippet")
                .unwrap_or_else(|e| panic!("rdzeń {} nie parsuje snippetu: {e}", core.label()));
            let emitted = core.emit(&program).unwrap();
            assert!(
                emitted.contains("42") || emitted.contains("20"),
                "{emitted}"
            );
            // roundtrip: emit własnej składni parsuje się z powrotem
            core.parse(&emitted, "roundtrip")
                .unwrap_or_else(|e| panic!("rdzeń {} roundtrip: {e}\n{emitted}", core.label()));
            let check = core.check(core.snippet(), "snippet");
            assert!(check.ok, "rdzeń {} check: {:?}", core.label(), check.error);
            assert!(check.score > 0, "rdzeń {} score 0", core.label());
        }
    }

    #[test]
    fn detect_picks_own_syntax() {
        for core in all_cores() {
            let detected = detect_cores(core.snippet());
            assert_eq!(
                detected[0].0.label(),
                core.label(),
                "snippet {} wykryty jako {} (scoring {:?})",
                core.label(),
                detected[0].0.label(),
                detected
                    .iter()
                    .map(|(c, s)| (c.label(), *s))
                    .collect::<Vec<_>>()
            );
        }
    }
}

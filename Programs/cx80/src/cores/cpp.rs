//! Rdzeń cpp silnika CX80: reguły składni cpp,
//! wykrywanie, snippet dowodowy. Parse/emit/check idą wspólnym
//! traittem `LanguageCore` (frontend pomieszanej składni -> wspólne
//! AST/IR CX80 -> Translations), ale reguły i scoring są tego rdzenia.

use translations::Language;

use super::{CoreRules, LanguageCore};

/// Rdzeń języka cpp w silniku CX80 (jeden z 8).
pub struct CppCore;

pub const RULES: CoreRules = CoreRules {
    language: Language::Cpp,
    label: "cpp",
    aliases: &["c++", "cxx", "cc"],
    extensions: &["cpp", "cc", "cxx", "hpp"],
    version: "0.2.0",
    print_forms: &["std::cout << x << std::endl;"],
    assign_forms: &["long long x = 1;", "auto x = 1;"],
    function_forms: &["long long f(long long a) { }"],
    comment_forms: &["//", "/* */"],
    literals: &["true", "false", "nullptr"],
    block_style: "klamry {}",
    markers: &[
        ("std::cout", 35),
        ("std::endl", 25),
        ("nullptr", 20),
        ("auto ", 10),
        ("::", 8),
    ],
    snippet: "long long total = 20 + 22;\nstd::cout << total << std::endl;\n",
};

impl LanguageCore for CppCore {
    fn rules(&self) -> &'static CoreRules {
        &RULES
    }

    /// Scoring składni cpp: markery rdzenia + jego własne
    /// wzmocnienia/kary za formy innych rdzeni.
    fn score(&self, source: &str) -> i32 {
        let mut score = super::score_markers(&RULES, source);
        if source.contains("std::cout") {
            score += 15;
        }
        score
    }
}

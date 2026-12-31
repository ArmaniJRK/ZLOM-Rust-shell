//! Rdzeń c silnika CX80: reguły składni c,
//! wykrywanie, snippet dowodowy. Parse/emit/check idą wspólnym
//! traittem `LanguageCore` (frontend pomieszanej składni -> wspólne
//! AST/IR CX80 -> Translations), ale reguły i scoring są tego rdzenia.

use translations::Language;

use super::{CoreRules, LanguageCore};

/// Rdzeń języka c w silniku CX80 (jeden z 8).
pub struct CCore;

pub const RULES: CoreRules = CoreRules {
    language: Language::C,
    label: "c",
    aliases: &[],
    extensions: &["c", "h"],
    version: "0.2.0",
    print_forms: &["printf(\"%d\\n\", x)"],
    assign_forms: &["long long x = 1;", "int x = 1;"],
    function_forms: &["long long f(long long a) { }", "int main(void) { }"],
    comment_forms: &["//", "/* */"],
    literals: &["true", "false", "NULL (poza podzbiorem)"],
    block_style: "klamry {}",
    markers: &[
        ("printf(", 30),
        ("long long", 20),
        ("int ", 10),
        ("#include", 25),
        (";", 2),
    ],
    snippet: "long long total = 20 + 22;\nprintf(\"%lld\\n\", total);\n",
};

impl LanguageCore for CCore {
    fn rules(&self) -> &'static CoreRules {
        &RULES
    }

    /// Scoring składni c: markery rdzenia + jego własne
    /// wzmocnienia/kary za formy innych rdzeni.
    fn score(&self, source: &str) -> i32 {
        let mut score = super::score_markers(&RULES, source);
        if source.contains("printf(") {
            score += 10;
        }
        if source.contains("std::") {
            score -= 20;
        }
        score
    }
}

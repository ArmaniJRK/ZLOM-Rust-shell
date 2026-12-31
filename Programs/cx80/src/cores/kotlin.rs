//! Rdzeń kotlin silnika CX80: reguły składni kotlin,
//! wykrywanie, snippet dowodowy. Parse/emit/check idą wspólnym
//! traittem `LanguageCore` (frontend pomieszanej składni -> wspólne
//! AST/IR CX80 -> Translations), ale reguły i scoring są tego rdzenia.

use translations::Language;

use super::{CoreRules, LanguageCore};

/// Rdzeń języka kotlin w silniku CX80 (jeden z 8).
pub struct KotlinCore;

pub const RULES: CoreRules = CoreRules {
    language: Language::Kotlin,
    label: "kotlin",
    aliases: &["kt"],
    extensions: &["kt", "kts"],
    version: "0.2.0",
    print_forms: &["println(x)", "println(\"... $x\")", "System.out.println(x)"],
    assign_forms: &["val x = 1", "var x: Int = 1"],
    function_forms: &["fun f(a: Int): Int { }", "fun f(a: Int) = a"],
    comment_forms: &["//", "/* */"],
    literals: &["true", "false", "null"],
    block_style: "klamry {}",
    markers: &[
        ("fun ", 25),
        ("val ", 20),
        ("var ", 8),
        ("System.out.println", 20),
        ("$", 4),
        ("println(", 8),
    ],
    snippet: "val total = 20 + 22\nprintln(total)\n",
};

impl LanguageCore for KotlinCore {
    fn rules(&self) -> &'static CoreRules {
        &RULES
    }

    /// Scoring składni kotlin: markery rdzenia + jego własne
    /// wzmocnienia/kary za formy innych rdzeni.
    fn score(&self, source: &str) -> i32 {
        let mut score = super::score_markers(&RULES, source);
        if source.contains("fun ") {
            score += 10;
        }
        if source.contains("val ") {
            score += 5;
        }
        score
    }
}

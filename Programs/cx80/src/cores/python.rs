//! Rdzeń python silnika CX80: reguły składni python,
//! wykrywanie, snippet dowodowy. Parse/emit/check idą wspólnym
//! traittem `LanguageCore` (frontend pomieszanej składni -> wspólne
//! AST/IR CX80 -> Translations), ale reguły i scoring są tego rdzenia.

use translations::Language;

use super::{CoreRules, LanguageCore};

/// Rdzeń języka python w silniku CX80 (jeden z 8).
pub struct PythonCore;

pub const RULES: CoreRules = CoreRules {
    language: Language::Python,
    label: "python",
    aliases: &["py"],
    extensions: &["py"],
    version: "0.2.0",
    print_forms: &["print(x)", "print(f\"...{x}\")"],
    assign_forms: &["x = 1"],
    function_forms: &["def f(a):"],
    comment_forms: &["#"],
    literals: &["True", "False", "None"],
    block_style: "wcięcia po dwukropku",
    markers: &[
        ("def ", 25),
        ("print(", 10),
        ("f\"", 15),
        ("True", 12),
        ("None", 12),
        ("elif", 15),
        ("range(", 10),
    ],
    snippet: "total = 20 + 22\nprint(total)\n",
};

impl LanguageCore for PythonCore {
    fn rules(&self) -> &'static CoreRules {
        &RULES
    }

    /// Scoring składni python: markery rdzenia + jego własne
    /// wzmocnienia/kary za formy innych rdzeni.
    fn score(&self, source: &str) -> i32 {
        let mut score = super::score_markers(&RULES, source);
        if source
            .lines()
            .any(|l| l.trim_start().starts_with("def ") && l.trim_end().ends_with(":"))
        {
            score += 10;
        }
        score
    }
}

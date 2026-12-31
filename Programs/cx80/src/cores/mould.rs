//! Rdzeń mould silnika CX80: reguły składni mould,
//! wykrywanie, snippet dowodowy. Parse/emit/check idą wspólnym
//! traittem `LanguageCore` (frontend pomieszanej składni -> wspólne
//! AST/IR CX80 -> Translations), ale reguły i scoring są tego rdzenia.

use translations::Language;

use super::{CoreRules, LanguageCore};

/// Rdzeń języka mould w silniku CX80 (jeden z 8).
pub struct MouldCore;

pub const RULES: CoreRules = CoreRules {
    language: Language::Mould,
    label: "mould",
    aliases: &[],
    extensions: &["mould"],
    version: "0.2.0",
    print_forms: &["print[x]", "print[\"...\" + x]"],
    assign_forms: &["let x = 1;"],
    function_forms: &["fn f[a] { }", "fn main[] { }"],
    comment_forms: &["#"],
    literals: &["true", "false", "null (wartownik CX80)"],
    block_style: "klamry {}, nawiasy kwadratowe [] zamiast ()",
    markers: &[("print[", 30), ("fn main[]", 25), ("[]", 10), ("[", 3)],
    snippet: "let total = 20 + 22;\nprint[total];\n",
};

impl LanguageCore for MouldCore {
    fn rules(&self) -> &'static CoreRules {
        &RULES
    }

    /// Scoring składni mould: markery rdzenia + jego własne
    /// wzmocnienia/kary za formy innych rdzeni.
    fn score(&self, source: &str) -> i32 {
        let mut score = super::score_markers(&RULES, source);
        if source.contains("print[") {
            score += 10;
        }
        if source.contains("fn ") && source.contains("[") {
            score += 5;
        }
        score
    }
}

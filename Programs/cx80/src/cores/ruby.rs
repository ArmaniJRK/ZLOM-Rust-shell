//! Rdzeń ruby silnika CX80: reguły składni ruby,
//! wykrywanie, snippet dowodowy. Parse/emit/check idą wspólnym
//! traittem `LanguageCore` (frontend pomieszanej składni -> wspólne
//! AST/IR CX80 -> Translations), ale reguły i scoring są tego rdzenia.

use translations::Language;

use super::{CoreRules, LanguageCore};

/// Rdzeń języka ruby w silniku CX80 (jeden z 8).
pub struct RubyCore;

pub const RULES: CoreRules = CoreRules {
    language: Language::Ruby,
    label: "ruby",
    aliases: &["rb"],
    extensions: &["rb"],
    version: "0.2.0",
    print_forms: &["puts x", "puts \"... #{x}\""],
    assign_forms: &["x = 1"],
    function_forms: &["def f(a) ... end"],
    comment_forms: &["#"],
    literals: &["true", "false", "nil"],
    block_style: "end",
    markers: &[
        ("puts ", 30),
        ("nil", 20),
        ("elsif", 20),
        ("end", 8),
        ("#{", 15),
        ("def ", 10),
    ],
    snippet: "total = 20 + 22\nputs total\n",
};

impl LanguageCore for RubyCore {
    fn rules(&self) -> &'static CoreRules {
        &RULES
    }

    /// Scoring składni ruby: markery rdzenia + jego własne
    /// wzmocnienia/kary za formy innych rdzeni.
    fn score(&self, source: &str) -> i32 {
        let mut score = super::score_markers(&RULES, source);
        if source.lines().any(|l| l.trim() == "end") {
            score += 8;
        }
        if source.contains("puts ") {
            score += 8;
        }
        score
    }
}

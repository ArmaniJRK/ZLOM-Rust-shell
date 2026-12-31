//! Rdzeń node silnika CX80: reguły składni node,
//! wykrywanie, snippet dowodowy. Parse/emit/check idą wspólnym
//! traittem `LanguageCore` (frontend pomieszanej składni -> wspólne
//! AST/IR CX80 -> Translations), ale reguły i scoring są tego rdzenia.

use translations::Language;

use super::{CoreRules, LanguageCore};

/// Rdzeń języka node w silniku CX80 (jeden z 8).
pub struct NodeCore;

pub const RULES: CoreRules = CoreRules {
    language: Language::JavaScript,
    label: "node",
    aliases: &["javascript", "js", "nodejs", "node.js"],
    extensions: &["js", "mjs"],
    version: "0.2.0",
    print_forms: &["console.log(x)", "console.log(`... ${x}`)"],
    assign_forms: &["let x = 1;", "const x = 1;", "var x = 1;"],
    function_forms: &["function f(a) { }"],
    comment_forms: &["//", "/* */"],
    literals: &["true", "false", "null", "undefined (poza podzbiorem)"],
    block_style: "klamry {}",
    markers: &[
        ("console.log", 30),
        ("function ", 20),
        ("const ", 15),
        ("=>", 10),
        ("${", 12),
    ],
    snippet: "let total = 20 + 22;\nconsole.log(total);\n",
};

impl LanguageCore for NodeCore {
    fn rules(&self) -> &'static CoreRules {
        &RULES
    }

    /// Scoring składni node: markery rdzenia + jego własne
    /// wzmocnienia/kary za formy innych rdzeni.
    fn score(&self, source: &str) -> i32 {
        let mut score = super::score_markers(&RULES, source);
        if source.contains("console.log") {
            score += 10;
        }
        if source.contains("const ") {
            score += 5;
        }
        score
    }
}

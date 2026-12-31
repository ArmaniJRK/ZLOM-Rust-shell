//! Rdzeń rust silnika CX80: reguły składni rust,
//! wykrywanie, snippet dowodowy. Parse/emit/check idą wspólnym
//! traittem `LanguageCore` (frontend pomieszanej składni -> wspólne
//! AST/IR CX80 -> Translations), ale reguły i scoring są tego rdzenia.

use translations::Language;

use super::{CoreRules, LanguageCore};

/// Rdzeń języka rust w silniku CX80 (jeden z 8).
pub struct RustCore;

pub const RULES: CoreRules = CoreRules {
    language: Language::Rust,
    label: "rust",
    aliases: &["rs"],
    extensions: &["rs"],
    version: "0.2.0",
    print_forms: &["println!(\"...\", x)", "println!(x)", "print!(\"...\", x)"],
    assign_forms: &["let x = 1;", "let mut x: i64 = 1;"],
    function_forms: &["fn f(a) { }", "fn f(a) -> i64 { }"],
    comment_forms: &["//", "/* */"],
    literals: &["true", "false", "null (wartownik CX80)"],
    block_style: "klamry {}",
    markers: &[
        ("println!", 30),
        ("let mut", 20),
        ("fn ", 12),
        ("->", 6),
        ("::", 8),
        (";", 2),
    ],
    snippet: "let total = 20 + 22;\nprintln!(\"{}\", total);\n",
};

impl LanguageCore for RustCore {
    fn rules(&self) -> &'static CoreRules {
        &RULES
    }

    /// Scoring składni rust: markery rdzenia + jego własne
    /// wzmocnienia/kary za formy innych rdzeni.
    fn score(&self, source: &str) -> i32 {
        let mut score = super::score_markers(&RULES, source);
        if source.contains("println!") {
            score += 10;
        }
        if source.contains("let mut") {
            score += 5;
        }
        score
    }
}

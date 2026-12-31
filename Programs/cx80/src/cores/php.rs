//! Rdzeń php silnika CX80 (11. rdzeń, od 0.3.0): reguły składni PHP,
//! wykrywanie, snippet dowodowy. Parse idzie frontendem pomieszanej
//! składni do wspólnego AST/IR (zmienne `$x`, echo, konkatenacja
//! kropką), emit własnym generatorem PHP (`syntax::to_php`, kompletny
//! plik `<?php`), bo PHP nie ma w Translations — rdzeń żyje tylko
//! w CX80.

use super::{CoreLanguage, CoreRules, LanguageCore};

/// Rdzeń języka php w silniku CX80 (jeden z 11).
pub struct PhpCore;

pub const RULES: CoreRules = CoreRules {
    language: CoreLanguage::Php,
    label: "php",
    aliases: &[],
    extensions: &["php"],
    version: "0.3.0",
    print_forms: &["echo $x;", "echo $x . \"\\n\";", "echo \"... {$x}\";"],
    assign_forms: &["$x = 42;", "$t = [1, 2];"],
    function_forms: &["function f($a, $b) { }"],
    comment_forms: &["//", "/* */", "#"],
    literals: &["true", "false", "null"],
    block_style: "klamry {}",
    markers: &[
        ("<?php", 35),
        ("echo ", 25),
        ("echo $", 30),
        ("function ", 8),
        ("count($", 20),
        ("$", 6),
    ],
    snippet: "$total = 20 + 22;\necho $total . \"\\n\";\n",
};

impl LanguageCore for PhpCore {
    fn rules(&self) -> &'static CoreRules {
        &RULES
    }

    fn score(&self, source: &str) -> i32 {
        let mut score = super::score_markers(&RULES, source);
        if source.contains("echo") {
            score += 10;
        }
        // $ występuje też w kotlin/node interpolacjach; echo rozstrzyga
        if source.contains("console.log") || source.contains("val ") {
            score -= 15;
        }
        score
    }
}

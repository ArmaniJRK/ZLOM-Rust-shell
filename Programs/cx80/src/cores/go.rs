//! Rdzeń go silnika CX80 (9. rdzeń, od 0.3.0): reguły składni Go,
//! wykrywanie, snippet dowodowy. Parse idzie frontendem pomieszanej
//! składni do wspólnego AST/IR, emit własnym generatorem Go
//! (`syntax::to_go`), bo Go nie ma w Translations — rdzeń żyje tylko
//! w CX80, skrypty język2język zostają bez zmian.

use super::{CoreLanguage, CoreRules, LanguageCore};

/// Rdzeń języka go w silniku CX80 (jeden z 11).
pub struct GoCore;

pub const RULES: CoreRules = CoreRules {
    language: CoreLanguage::Go,
    label: "go",
    aliases: &["golang"],
    extensions: &["go"],
    version: "0.3.0",
    print_forms: &[
        "fmt.Println(x)",
        "fmt.Printf(\"%d\\n\", x)",
        "fmt.Sprintf(\"%v\", x)",
    ],
    assign_forms: &["x := 42", "var x int = 42", "var x = 42"],
    function_forms: &["func f(a int, b int) int { }", "func main() { }"],
    comment_forms: &["//", "/* */"],
    literals: &["true", "false", "nil"],
    block_style: "klamry {}",
    markers: &[
        ("fmt.Println", 35),
        ("fmt.Printf", 30),
        (":=", 25),
        ("func ", 15),
        ("package main", 25),
        ("[]int", 15),
        ("var ", 5),
    ],
    snippet: "total := 20 + 22\nfmt.Println(total)\n",
};

impl LanguageCore for GoCore {
    fn rules(&self) -> &'static CoreRules {
        &RULES
    }

    fn score(&self, source: &str) -> i32 {
        let mut score = super::score_markers(&RULES, source);
        if source.contains("fmt.") {
            score += 10;
        }
        if source.contains(":=") {
            score += 5;
        }
        score
    }
}

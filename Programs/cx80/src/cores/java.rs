//! Rdzeń java silnika CX80 (10. rdzeń, od 0.3.0): reguły składni
//! Javy, wykrywanie, snippet dowodowy. Parse idzie frontendem
//! pomieszanej składni do wspólnego AST/IR, emit własnym generatorem
//! Javy (`syntax::to_java`, kompletna klasa Main), bo Javy nie ma
//! w Translations — rdzeń żyje tylko w CX80.

use super::{CoreLanguage, CoreRules, LanguageCore};

/// Rdzeń języka java w silniku CX80 (jeden z 11).
pub struct JavaCore;

pub const RULES: CoreRules = CoreRules {
    language: CoreLanguage::Java,
    label: "java",
    aliases: &[],
    extensions: &["java"],
    version: "0.3.0",
    print_forms: &[
        "System.out.println(x)",
        "System.out.printf(\"%d%n\", x)",
        "String.format(\"%d\", x)",
    ],
    assign_forms: &[
        "int x = 42;",
        "var x = 42;",
        "String s = \"...\";",
        "boolean b = true;",
    ],
    function_forms: &[
        "public static int f(int a, int b) { }",
        "public static void main(String[] args) { }",
    ],
    comment_forms: &["//", "/* */"],
    literals: &["true", "false", "null"],
    block_style: "klamry {}",
    markers: &[
        ("System.out.println", 35),
        ("System.out.printf", 30),
        ("public static", 30),
        ("public class", 25),
        ("String[] args", 25),
        ("int ", 8),
        ("boolean ", 15),
    ],
    snippet: "int total = 20 + 22;\nSystem.out.println(total);\n",
};

impl LanguageCore for JavaCore {
    fn rules(&self) -> &'static CoreRules {
        &RULES
    }

    fn score(&self, source: &str) -> i32 {
        let mut score = super::score_markers(&RULES, source);
        if source.contains("System.out") {
            score += 10;
        }
        // kotlin też zna System.out.println, ale bez typów/public static
        if source.contains("val ") || source.contains("fun ") {
            score -= 20;
        }
        score
    }
}

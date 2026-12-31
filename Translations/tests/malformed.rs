//! Malformed/edge wejścia: błąd zamiast paniki, abortu (stack
//! overflow) albo po cichu wyemitowanego kodu, który się nie
//! kompiluje w języku docelowym.

use translations::{translate, Language};

#[test]
fn duplicate_definitions_are_errors_not_duplicate_output() {
    // Python pozwala redefiniować; emitowanie dwóch `fn f` do Rusta
    // dawało kod, który się nie kompiluje, bez żadnego błędu.
    let err = translate(
        "def f():\n    return 1\ndef f():\n    return 2\nprint(f())\n",
        Language::Python,
        Language::Rust,
    )
    .unwrap_err();
    assert!(err.to_string().contains("duplicate function"), "{err}");

    let err = translate(
        "class A:\n    def m(self):\n        return 1\n    def m(self):\n        return 2\n",
        Language::Python,
        Language::Rust,
    )
    .unwrap_err();
    assert!(err.to_string().contains("duplicate method"), "{err}");

    let err = translate(
        "def f(a, a):\n    return a\n",
        Language::Python,
        Language::Rust,
    )
    .unwrap_err();
    assert!(err.to_string().contains("duplicate parameter"), "{err}");
}

#[test]
fn c_prototype_plus_definition_still_works() {
    let out = translate(
        "int add(int a, int b);\nint add(int a, int b) { return a + b; }\nint main() { return add(1, 2); }\n",
        Language::C,
        Language::Rust,
    )
    .unwrap();
    assert_eq!(out.matches("fn add").count(), 1, "{out}");
    assert!(out.contains("return (a + b)"), "{out}");
}

#[test]
fn integer_literal_out_of_i64_range_is_error() {
    for (src, from) in [
        (
            "print(999999999999999999999999999999999999999999)\n",
            Language::Python,
        ),
        ("x = 9223372036854775808\nprint(x)\n", Language::Python),
        ("puts 99999999999999999999999999\n", Language::Ruby),
        (
            "console.log(99999999999999999999999999);\n",
            Language::JavaScript,
        ),
    ] {
        let err = translate(src, from, Language::Rust).unwrap_err();
        assert!(
            err.to_string().contains("integer literal out of range"),
            "{from}: {err}"
        );
    }
    // Granica i64 przechodzi.
    assert!(translate(
        "print(9223372036854775807)\n",
        Language::Python,
        Language::Rust
    )
    .is_ok());
}

#[test]
fn deeply_nested_input_errors_instead_of_crashing() {
    let cases: Vec<(String, Language)> = vec![
        (
            format!("x = {}1{}\n", "(".repeat(5000), ")".repeat(5000)),
            Language::Python,
        ),
        (
            format!("x = {}1{}\n", "[".repeat(5000), "]".repeat(5000)),
            Language::Python,
        ),
        (
            format!("print(1{})\n", "+1".repeat(20000)),
            Language::Python,
        ),
        (
            format!(
                "fn main[] {{ print[{}1{}]; }}",
                "(".repeat(5000),
                ")".repeat(5000)
            ),
            Language::Mould,
        ),
        ("(".repeat(5000), Language::Rust),
        ("{".repeat(5000), Language::JavaScript),
    ];
    for (src, from) in cases {
        // Musi zwrócić (Ok albo Err), nie abortować procesu.
        let _ = translate(&src, from, Language::Rust);
    }
}

#[test]
fn garbage_input_never_panics_any_pair() {
    let garbage = [
        "",
        "\0\0\0",
        "😀😀😀",
        "\"unterminated",
        "'\\",
        "fn fn fn {{{",
        "def def def :::",
        "x = = = 1",
        "}}}}}}}}",
        "print((((((((((",
        "let let let = ;",
        "@@@ ### $$$",
        "class { { {",
        "a.b.c.d.e.f.g",
        "x[0][0][0][0][0]",
    ];
    for src in garbage {
        for from in Language::all() {
            for to in Language::all() {
                let _ = translate(src, from, to);
            }
        }
    }
}

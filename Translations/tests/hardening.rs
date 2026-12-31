//! Regresje: emit do MOULD waliduje IR, komentarze nie wstrzykują
//! kodu, nazwy helperów nie są przykrywane, capability manifest
//! tylko dla builtinów, helpery capability w Rust.

use translations::{generate, translate, Expr, Item, Language, Program, Stmt};

#[test]
fn comment_cannot_inject_mould_code() {
    let program = Program {
        items: vec![
            Item::Stmt(Stmt::Comment("hi\nexec_cmd[\"rm\"];\u{2028}evil".into())),
            Item::Stmt(Stmt::Print {
                args: vec![Expr::Int("1".into())],
                newline: true,
            }),
        ],
    };
    let out = generate(&program, Language::Mould).unwrap();
    assert!(
        !out.lines().any(|l| l.trim_start().starts_with("exec_cmd")),
        "{out}"
    );
    assert!(!out.contains('\u{2028}'), "{out}");
}

#[test]
fn hand_built_ir_to_mould_is_validated() {
    let program = Program {
        items: vec![Item::Stmt(Stmt::ExprStmt(Expr::Call(
            "x]; exec_cmd[\"rm\"];//".into(),
            Vec::new(),
        )))],
    };
    assert!(generate(&program, Language::Mould).is_err());
}

#[test]
fn helper_names_are_not_shadowed() {
    let kotlin = translate(
        "mutableListOf = 1\nxs = [1, 2]\nprint(xs)\n",
        Language::Python,
        Language::Kotlin,
    )
    .unwrap();
    assert!(kotlin.contains("mutableListOf_"), "{kotlin}");
    assert!(kotlin.contains("mutableListOf(1, 2)"), "{kotlin}");

    let c = translate("malloc = 1\nprint(malloc)\n", Language::Python, Language::C).unwrap();
    assert!(c.contains("malloc_"), "{c}");
    assert!(!c.contains("long long malloc ="), "{c}");

    let py = translate(
        "__import__ = 1\nprint(__import__)\n",
        Language::Python,
        Language::Python,
    )
    .unwrap();
    assert!(py.contains("__import___"), "{py}");
}

#[test]
fn user_defined_read_file_gets_no_capability_manifest() {
    let mould = translate(
        "def read_file(p):\n    return \"x\"\nprint(read_file(\"a\"))\n",
        Language::Python,
        Language::Mould,
    )
    .unwrap();
    assert!(!mould.contains("fs_read"), "{mould}");
}

#[test]
fn mould_capability_to_rust_has_helper_and_other_targets_error() {
    let src = "capabilities fs_read;\nfn main[] { print[read_file[\"/etc/hosts\"]]; }";
    let rust = translate(src, Language::Mould, Language::Rust).unwrap();
    assert!(rust.contains("fn read_file"), "{rust}");
    assert!(translate(src, Language::Mould, Language::Python).is_err());
}

#[test]
fn mould_string_control_chars_roundtrip() {
    let src = "fn main[] { print[\"a\\u{1}b\"]; }";
    let rust = translate(src, Language::Mould, Language::Rust).unwrap();
    assert!(rust.contains("\\u{1}") || rust.contains('\u{1}'), "{rust}");
    let mould = translate("print(\"a\\x01b\")\n", Language::Python, Language::Mould).unwrap();
    assert!(mould.contains("\\u{1}"), "{mould}");
    // Wygenerowany MOULD parsuje się z powrotem.
    assert!(translate(&mould, Language::Mould, Language::Rust).is_ok());
}

//! Testy regresji audytu bezpieczeństwa 2026-12-30 (docs/audit.md):
//! głębokie zagnieżdżenie nie przepełnia stosu, tekst stringa/
//! interpolacji/komentarza nie wstrzykuje kodu do wyniku, limity
//! rozmiaru, walidacja ręcznie budowanego IR, CLI bez paniki.

use std::io::Write;
use std::process::{Command, Stdio};
use translations::{generate, translate, Expr, Item, Language, Program, Stmt, MAX_SOURCE_BYTES};

#[test]
fn deep_parentheses_error_not_stack_overflow() {
    let src = format!("x = {}1{}\n", "(".repeat(50_000), ")".repeat(50_000));
    let err = translate(&src, Language::Python, Language::Rust).unwrap_err();
    assert!(err.to_string().contains("too deep"), "{err}");
}

#[test]
fn long_operator_chain_error_not_stack_overflow() {
    let src = format!("x = {}\n", vec!["1"; 50_000].join(" + "));
    assert!(translate(&src, Language::Python, Language::Rust).is_err());
    // umiarkowany łańcuch nadal działa
    let ok = format!("x = {}\nprint(x)\n", vec!["1"; 50].join(" + "));
    assert!(translate(&ok, Language::Python, Language::Rust).is_ok());
}

#[test]
fn deep_unary_and_nested_blocks_error() {
    let src = format!("x = {}True\n", "not ".repeat(10_000));
    assert!(translate(&src, Language::Python, Language::Rust).is_err());

    let src = format!(
        "{}console.log(1);{}",
        "if (true) { ".repeat(10_000),
        "}".repeat(10_000)
    );
    assert!(translate(&src, Language::JavaScript, Language::Python).is_err());

    // długi łańcuch elif
    let mut src = String::from("if False:\n    print(0)\n");
    for _ in 0..5_000 {
        src.push_str("elif False:\n    print(0)\n");
    }
    src.push_str("else:\n    print(1)\n");
    assert!(translate(&src, Language::Python, Language::Rust).is_err());
}

#[test]
fn oversized_source_rejected() {
    let src = " ".repeat(MAX_SOURCE_BYTES + 1);
    let err = translate(&src, Language::Python, Language::Rust).unwrap_err();
    assert!(err.to_string().contains("too large"), "{err}");
}

#[test]
fn interp_text_cannot_inject_into_fstring() {
    // Tekst template literala z {evil()} nie może stać się
    // interpolacją f-stringa w Pythonie.
    let out = translate(
        "let x = 1;\nconsole.log(`a {evil()} ${x}`);\n",
        Language::JavaScript,
        Language::Python,
    )
    .unwrap();
    assert!(out.contains("{{evil()}}"), "{out}");
}

#[test]
fn interp_text_cannot_inject_into_template_literal() {
    let out = translate(
        "x = 1\nputs \"#{x} ${evil()}\"\n",
        Language::Ruby,
        Language::JavaScript,
    )
    .unwrap();
    assert!(out.contains("\\${evil()}"), "{out}");
    assert!(!out.contains(" ${evil()}"), "{out}");
}

#[test]
fn percent_in_text_is_not_printf_format() {
    let out = translate("print(\"%s %n %x\")\n", Language::Python, Language::C).unwrap();
    assert!(out.contains("%%s %%n %%x"), "{out}");
    assert!(!out.contains("printf(\"%s"), "{out}");
}

#[test]
fn ruby_and_kotlin_interp_markers_escaped_in_plain_strings() {
    let out = translate(
        "x = \"a#{evil}b #$g #@v\"\nprint(x)\n",
        Language::Python,
        Language::Ruby,
    )
    .unwrap();
    assert!(out.contains("\\#{evil}"), "{out}");
    assert!(out.contains("\\#$g"), "{out}");
    assert!(out.contains("\\#@v"), "{out}");

    let out = translate(
        "x = \"a $evil ${evil}\"\nprint(x)\n",
        Language::Python,
        Language::Kotlin,
    )
    .unwrap();
    assert!(out.contains("\\$evil"), "{out}");
    assert!(out.contains("\\${evil}"), "{out}");
}

#[test]
fn comment_cannot_break_out_with_cr_or_line_separator() {
    let out = translate(
        "// hi\revil()\nlet x = 1;\n",
        Language::JavaScript,
        Language::Python,
    )
    .unwrap();
    assert!(!out.contains('\r'), "{out:?}");
    assert!(out.lines().next().unwrap().starts_with('#'), "{out}");

    let out = translate(
        "# hi\u{2028}evil()\nx = 1\n",
        Language::Python,
        Language::JavaScript,
    )
    .unwrap();
    assert!(!out.contains('\u{2028}'), "{out:?}");
}

#[test]
fn control_chars_in_strings_are_escaped() {
    let out = translate(
        "x = \"a\u{1}\u{7}\u{1b}b\"\nprint(x)\n",
        Language::Python,
        Language::Rust,
    )
    .unwrap();
    assert!(!out.contains('\u{1}'), "{out:?}");
    assert!(out.contains("\\u{1}"), "{out}");

    // escape źródłowy \u2028 dekodowany i ponownie escapowany
    let out = translate(
        "x = \"a\\u2028b\"\nprint(x)\n",
        Language::Python,
        Language::JavaScript,
    )
    .unwrap();
    assert!(!out.contains('\u{2028}'), "{out:?}");
    assert!(out.contains("\\u2028"), "{out}");
}

#[test]
fn keyword_and_dollar_identifiers_renamed() {
    let out = translate("fn = 1\nprint(fn)\n", Language::Python, Language::Rust).unwrap();
    assert!(out.contains("let fn_ = 1;"), "{out}");
    assert!(out.contains("println!(\"{}\", fn_);"), "{out}");

    let out = translate(
        "let = 1\nprint(let)\n",
        Language::Python,
        Language::JavaScript,
    )
    .unwrap();
    assert!(out.contains("let let_ = 1;"), "{out}");

    let out = translate("$g = 1\nputs $g\n", Language::Ruby, Language::Python).unwrap();
    assert!(out.contains("_dollar_g = 1"), "{out}");
    assert!(out.contains("print(_dollar_g)"), "{out}");
}

#[test]
fn hand_built_ir_cannot_inject() {
    // operator spoza allowlisty
    let program = Program {
        items: vec![Item::Stmt(Stmt::ExprStmt(Expr::Bin(
            Box::new(Expr::Int("1".into())),
            "; evil();//".into(),
            Box::new(Expr::Int("2".into())),
        )))],
    };
    assert!(generate(&program, Language::Python).is_err());

    // nazwa zmiennej z wstrzyknięciem
    let program = Program {
        items: vec![Item::Stmt(Stmt::Let {
            name: "x; evil()".into(),
            ty: None,
            value: Expr::Int("1".into()),
        })],
    };
    assert!(generate(&program, Language::Python).is_err());

    // literał liczbowy z wstrzyknięciem
    let program = Program {
        items: vec![Item::Stmt(Stmt::ExprStmt(Expr::Int("1; evil()".into())))],
    };
    assert!(generate(&program, Language::Python).is_err());
}

#[test]
fn unterminated_block_comment_is_error() {
    assert!(translate(
        "let x = 1; /* never ends\n",
        Language::JavaScript,
        Language::Python
    )
    .is_err());
}

fn run_bin(bin: &str, args: &[&str], stdin: &str) -> (i32, String, String) {
    let mut child = Command::new(bin)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn cli_run_args_without_run_is_usage_error() {
    let (code, _, _) = run_bin(
        env!("CARGO_BIN_EXE_py2rust"),
        &["--", "--help"],
        "print(1)\n",
    );
    assert_eq!(code, 2);
}

#[cfg(unix)]
#[test]
fn cli_output_symlink_refused_and_input_fifo_refused() {
    let dir = std::env::temp_dir().join(format!("translations-sec-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let victim = dir.join("victim");
    std::fs::write(&victim, "ORIGINAL").unwrap();
    let link = dir.join("link.rs");
    std::os::unix::fs::symlink(&victim, &link).unwrap();
    let (code, _, stderr) = run_bin(
        env!("CARGO_BIN_EXE_py2rust"),
        &["-o", link.to_str().unwrap()],
        "print(1)\n",
    );
    assert_eq!(code, 1, "{stderr}");
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "ORIGINAL");

    let fifo = dir.join("fifo.py");
    assert!(Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap()
        .success());
    let (code, _, _) = run_bin(env!("CARGO_BIN_EXE_py2rust"), &[fifo.to_str().unwrap()], "");
    assert_eq!(code, 1, "FIFO jako wejście ma być błędem, nie zawieszeniem");
    let _ = std::fs::remove_dir_all(&dir);
}

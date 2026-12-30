//! Testy programów język2język: wszystkie 56 kierunków przez bibliotekę
//! oraz CLI wybranych binarek (help, stdin, --version, kody wyjścia).

use std::io::Write;
use std::process::{Command, Stdio};
use translations::{translate, Language};

fn sample(lang: Language) -> &'static str {
    match lang {
        Language::Rust => "fn main() {\n    let total = 40 + 2;\n    println!(\"{}\", total);\n}\n",
        Language::Python => "total = 40 + 2\nprint(total)\n",
        Language::Kotlin => "fun main() {\n    val total = 40 + 2\n    println(total)\n}\n",
        Language::JavaScript => "let total = 40 + 2;\nconsole.log(total);\n",
        Language::C => "#include <stdio.h>\nint main() {\n    long long total = 40 + 2;\n    printf(\"%lld\\n\", total);\n    return 0;\n}\n",
        Language::Cpp => "#include <iostream>\nint main() {\n    long long total = 40 + 2;\n    std::cout << total << std::endl;\n    return 0;\n}\n",
        Language::Ruby => "total = 40 + 2\nputs total\n",
        Language::Mould => "let total = [40 + 2];\nprint[total];\n",
    }
}

fn print_marker(lang: Language) -> &'static str {
    match lang {
        Language::Rust => "println!",
        Language::Python => "print(",
        Language::Kotlin => "println(",
        Language::JavaScript => "console.log(",
        Language::C => "printf(",
        Language::Cpp => "std::cout",
        Language::Ruby => "puts",
        Language::Mould => "print[",
    }
}

#[test]
fn all_56_pairs_translate() {
    let mut count = 0;
    for from in Language::all() {
        for to in Language::all() {
            if from == to {
                continue;
            }
            count += 1;
            let out =
                translate(sample(from), from, to).unwrap_or_else(|e| panic!("{from} -> {to}: {e}"));
            assert!(!out.trim().is_empty(), "{from} -> {to}: pusty wynik");
            assert!(
                out.contains(print_marker(to)),
                "{from} -> {to}: brak {} w:\n{out}",
                print_marker(to)
            );
            assert!(
                out.contains("total"),
                "{from} -> {to}: brak zmiennej:\n{out}"
            );
        }
    }
    assert_eq!(count, 56);
}

fn run_bin(bin: &str, args: &[&str], stdin: &str) -> (i32, String, String) {
    let mut child = Command::new(bin)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("nie mogę uruchomić {bin}: {e}"));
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
fn cli_help_version_and_stdin() {
    // (binarka, wejście stdin, oczekiwany fragment wyjścia)
    let cases: [(&str, &str, &str); 7] = [
        (
            env!("CARGO_BIN_EXE_py2rust"),
            "x = 1\nprint(x)\n",
            "println!",
        ),
        (
            env!("CARGO_BIN_EXE_rust2py"),
            "fn main() {\n    println!(\"{}\", 1);\n}\n",
            "print(",
        ),
        (
            env!("CARGO_BIN_EXE_node2rust"),
            "console.log(1);\n",
            "println!",
        ),
        (
            env!("CARGO_BIN_EXE_rust2node"),
            "fn main() {\n    println!(\"{}\", 1);\n}\n",
            "console.log(",
        ),
        (
            env!("CARGO_BIN_EXE_c2rust"),
            "#include <stdio.h>\nint main() {\n    printf(\"%lld\\n\", 1);\n    return 0;\n}\n",
            "println!",
        ),
        (env!("CARGO_BIN_EXE_ruby2rust"), "puts 1\n", "println!"),
        (
            env!("CARGO_BIN_EXE_kotlin2rust"),
            "fun main() {\n    println(1)\n}\n",
            "println!",
        ),
    ];
    for (bin, input, marker) in cases {
        let (code, stdout, _) = run_bin(bin, &["--help"], "");
        assert_eq!(code, 0, "{bin} --help");
        assert!(stdout.contains("Użycie:"), "{bin} --help:\n{stdout}");
        let (code, stdout, _) = run_bin(bin, &["--version"], "");
        assert_eq!(code, 0, "{bin} --version");
        assert!(stdout.contains("0.4.0"), "{bin} --version: {stdout}");
        let (code, stdout, stderr) = run_bin(bin, &[], input);
        assert_eq!(code, 0, "{bin} stdin: {stderr}");
        assert!(
            stdout.contains(marker),
            "{bin} stdin: brak {marker} w:\n{stdout}"
        );
    }
}

#[test]
fn cli_usage_and_translation_errors() {
    let bin = env!("CARGO_BIN_EXE_py2rust");
    let (code, _, _) = run_bin(bin, &["--nieznana"], "");
    assert_eq!(code, 2);
    let (code, _, stderr) = run_bin(bin, &[], "import os\nprint(1)\n");
    assert_eq!(code, 1);
    assert!(stderr.contains("import"), "{stderr}");
    let (code, _, _) = run_bin(bin, &["/nie/ma/takiego/pliku.py"], "");
    assert_eq!(code, 1);
}

#[test]
fn cli_kotlin_run_is_clear_error() {
    let bin = env!("CARGO_BIN_EXE_py2kotlin");
    let (code, _, stderr) = run_bin(bin, &["--run"], "print(1)\n");
    assert_eq!(code, 1);
    assert!(stderr.contains("Kotlin"), "{stderr}");
}

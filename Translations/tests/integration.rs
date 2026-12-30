use std::io::Write;
use std::process::{Command, Stdio};
use translations::{translate, Language};

fn run_cli(args: &[&str], stdin: &str) -> (bool, String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_translate"))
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
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

#[test]
fn cli_stdin_python_to_rust() {
    let (ok, stdout, _) = run_cli(&["--from", "python", "--to", "rust"], "x = 1\nprint(x)\n");
    assert!(ok);
    assert!(stdout.contains("println!"), "{stdout}");
}

#[test]
fn cli_list_and_version() {
    let (ok, stdout, _) = run_cli(&["--list"], "");
    assert!(ok);
    for name in ["rust", "python", "kotlin", "javascript", "c", "cpp", "ruby"] {
        assert!(stdout.contains(name), "{stdout}");
    }
    let (ok, stdout, _) = run_cli(&["--version"], "");
    assert!(ok);
    assert!(
        stdout.contains(concat!("translate ", env!("CARGO_PKG_VERSION"))),
        "{stdout}"
    );
}

#[test]
fn cli_unsupported_reports_line() {
    let (ok, _, stderr) = run_cli(
        &["--from", "python", "--to", "rust"],
        "import os\nprint(1)\n",
    );
    assert!(!ok);
    assert!(stderr.contains("import"), "{stderr}");
}

#[test]
fn samples_each_language() {
    // ten sam program w każdym języku -> Rust z tymi samymi konstrukcjami
    let samples: [(Language, &str); 7] = [
        (Language::Python, "def square(n):\n    return n * n\n\nfor i in range(1, 4):\n    print(f\"{i} -> {square(i)}\")\n"),
        (Language::Ruby, "def square(n)\n  return n * n\nend\n\n(1...4).each do |i|\n  puts \"#{i} -> #{square(i)}\"\nend\n"),
        (Language::JavaScript, "function square(n) {\n  return n * n;\n}\nfor (let i = 1; i < 4; i++) {\n  console.log(`${i} -> ${square(i)}`);\n}\n"),
        (Language::Kotlin, "fun square(n: Int): Int {\n    return n * n\n}\nfun main() {\n    for (i in 1 until 4) {\n        println(\"$i -> ${square(i)}\")\n    }\n}\n"),
        (Language::C, "#include <stdio.h>\nlong long square(long long n) {\n    return n * n;\n}\nint main() {\n    for (long long i = 1; i < 4; i++) {\n        printf(\"%lld -> %lld\\n\", i, square(i));\n    }\n    return 0;\n}\n"),
        (Language::Cpp, "#include <iostream>\nlong long square(long long n) {\n    return n * n;\n}\nint main() {\n    for (long long i = 1; i < 4; i++) {\n        std::cout << i << \" -> \" << square(i) << std::endl;\n    }\n    return 0;\n}\n"),
        (Language::Rust, "fn square(n: i64) -> i64 {\n    n * n\n}\nfn main() {\n    for i in 1..4 {\n        println!(\"{} -> {}\", i, square(i));\n    }\n}\n"),
    ];
    for (lang, src) in samples {
        let rust =
            translate(src, lang, Language::Rust).unwrap_or_else(|e| panic!("{lang} -> rust: {e}"));
        assert!(rust.contains("fn square(n: i64) -> i64"), "{lang}:\n{rust}");
        assert!(rust.contains("for i in 1..4"), "{lang}:\n{rust}");
        // i z powrotem do każdego języka
        for target in Language::all() {
            let out = translate(&rust, Language::Rust, target)
                .unwrap_or_else(|e| panic!("rust -> {target}: {e}"));
            assert!(out.contains("square"), "rust -> {target}:\n{out}");
        }
    }
}

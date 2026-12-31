//! Testy integracyjne CX80: init/check/run/emit/syntax/pack,
//! strażnik zlom-ai, mieszanie składni w jednym programie.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn cx80() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_cx80"))
}

fn tempdir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "cx80-it-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct Out {
    code: i32,
    stdout: String,
    stderr: String,
}

fn run(dir: &Path, args: &[&str]) -> Out {
    run_env(dir, args, &[], None)
}

fn run_env(dir: &Path, args: &[&str], env: &[(&str, &str)], stdin: Option<&str>) -> Out {
    let mut cmd = Command::new(cx80());
    cmd.args(args)
        .current_dir(dir)
        .env("CX80_ZLOM_AI_BIN", "/nonexistent/zlom-ai")
        .env("HOME", dir);
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    if stdin.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    let mut child = cmd.spawn().unwrap();
    if let Some(input) = stdin {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
    }
    let output = child.wait_with_output().unwrap();
    Out {
        code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

#[test]
fn init_11_modules_check_ok_and_run_42() {
    let dir = tempdir("init");
    let out = run(&dir, &["init", "demo"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    for file in [
        "src/rust.rs",
        "src/mould.mould",
        "src/python.py",
        "src/kotlin.kt",
        "src/node.js",
        "src/c.c",
        "src/cpp.cpp",
        "src/ruby.rb",
        "src/go.go",
        "src/java.java",
        "src/php.php",
        "Cx80.rdza",
        "przyklad.cx80",
    ] {
        assert!(dir.join("demo").join(file).is_file(), "brak {file}");
    }
    let check = run(&dir, &["check", "demo"]);
    assert_eq!(check.code, 0, "{}{}", check.stdout, check.stderr);
    assert!(check.stdout.contains("werdykt OK"), "{}", check.stdout);
    assert!(check.stdout.contains("mapa składni"), "{}", check.stdout);
    let run_out = run(&dir, &["run", "demo"]);
    assert_eq!(run_out.code, 0, "{}", run_out.stderr);
    for lang in [
        "rust", "mould", "python", "kotlin", "node", "c", "cpp", "ruby", "go", "java", "php",
    ] {
        assert!(
            run_out.stdout.contains(&format!("{lang}: 42")),
            "brak {lang}: 42 w {}",
            run_out.stdout
        );
    }
    // jeden binarny program w build/
    assert!(dir.join("demo/build/demo").is_file());
    assert!(dir.join("demo/build/demo.rdza").is_file());
}

#[test]
fn przyklad_mixed_syntax_runs_and_syntax_map() {
    let dir = tempdir("przyklad");
    assert_eq!(run(&dir, &["init", "demo"]).code, 0);
    let out = run(&dir, &["run", "demo/przyklad.cx80"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    for needle in ["C: 42", "kotlin: 42", "python: 42", "ruby: y wieksze od 40"] {
        assert!(
            out.stdout.contains(needle),
            "brak {needle} w {}",
            out.stdout
        );
    }
    assert!(out.stdout.matches("42").count() >= 11, "{}", out.stdout);
    let syntax = run(&dir, &["syntax", "demo/przyklad.cx80"]);
    assert_eq!(syntax.code, 0, "{}", syntax.stderr);
    for origin in [
        "mould", "node", "ruby", "c", "cpp", "rust", "kotlin", "python", "go", "java", "php",
    ] {
        assert!(
            syntax.stdout.contains(origin),
            "mapa bez {origin}: {}",
            syntax.stdout
        );
    }
}

#[test]
fn shared_variable_and_cross_syntax_call() {
    let dir = tempdir("shared");
    std::fs::write(
        dir.join("mieszany.cx80"),
        "def dodaj(a, b):\n    return a + b\nx = 20\nlet y = dodaj[x, 22];\nprintln!(\"{}\", y)\nprint(f\"python: {y}\")\nputs \"ruby: #{y}\"\nconsole.log(`node: ${y}`)\nprintf(\"c: %d\\n\", y)\nSystem.out.println(y)\nstd::cout << y << std::endl;\nprint[y]\n",
    )
    .unwrap();
    let out = run(&dir, &["run", "mieszany.cx80"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    for needle in ["python: 42", "ruby: 42", "node: 42", "c: 42"] {
        assert!(
            out.stdout.contains(needle),
            "brak {needle} w {}",
            out.stdout
        );
    }
    assert!(
        out.stdout.lines().filter(|l| *l == "42").count() >= 4,
        "{}",
        out.stdout
    );
}

#[test]
fn syntax_families_one_program() {
    let dir = tempdir("families");
    let src = r#"# komentarz python
// komentarz rust
/* komentarz c */
fn kwadrat[n] {
    return n * n;
}
fun podwoj(n: Int): Int {
    return n * 2
}
function potroj(n) {
    return n * 3;
}
def czwor(n)
    return n * 4
end
let mut a: i32 = kwadrat[3];
val b = podwoj(a)
const c = potroj(b);
var d = czwor[c]
println!("{}", d)
xs = [1, 2, 3]
xs.push(4)
print(len(xs))
print(xs[3])
print(xs.length)
ok = True
nic = None
if ok and not False:
    print("logika ok")
if nic == null {
    print("null ok")
}
suma = 0
for i in range(4):
    suma += i
print(suma)
for j in 0..3 {
    suma += j
}
print(suma)
for (let k = 0; k < 3; k++) {
    suma += k
}
print(suma)
for v in [10, 20] {
    suma += v
}
print(suma)
i = 0
while i < 3
    i += 1
end
print(i)
"#;
    std::fs::write(dir.join("rodziny.cx80"), src).unwrap();
    let out = run(&dir, &["run", "rodziny.cx80"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    // d = ((3^2)*2*3)*4 = 216; len 4; xs[3]=4; length 4; logika; null;
    // suma: 6, 9, 12, 42; i=3
    assert_eq!(
        lines,
        vec![
            "216",
            "4",
            "4",
            "4",
            "logika ok",
            "null ok",
            "6",
            "9",
            "12",
            "42",
            "3"
        ],
        "{}",
        out.stdout
    );
}

#[test]
fn duplicate_function_block() {
    let dir = tempdir("dup");
    std::fs::write(
        dir.join("dup.cx80"),
        "def f():\n    return 1\nfn f() {\n    return 2;\n}\nprint(f())\n",
    )
    .unwrap();
    let check = run(&dir, &["check", "dup.cx80"]);
    assert_eq!(check.code, 2, "{}", check.stdout);
    assert!(check.stdout.contains("BLOCK"), "{}", check.stdout);
    assert!(check.stdout.contains("duplikat"), "{}", check.stdout);
    let run_out = run(&dir, &["run", "dup.cx80"]);
    assert_eq!(run_out.code, 2, "{}{}", run_out.stdout, run_out.stderr);
}

#[test]
fn guard_block_undeclared_warn_declared() {
    let dir = tempdir("guard");
    let make = |caps: &str| {
        std::fs::create_dir_all(dir.join("proj/src")).unwrap();
        std::fs::write(
            dir.join("proj/Cx80.rdza"),
            format!(
                "package {{\n    name = \"proj\"\n    version = \"0.1.0\"\n    capabilities = [{caps}]\n}}\nguard {{\n    ai = \"optional\"\n    strict = false\n}}\nmodules = [\n    {{ name = \"python\", language = \"python\", file = \"src/python.py\" }},\n]\n"
            ),
        )
        .unwrap();
        std::fs::write(
            dir.join("proj/src/python.py"),
            "print(\"rm -rf /tmp/cx80-test\")\n",
        )
        .unwrap();
    };
    make("");
    let check = run(&dir, &["check", "proj"]);
    assert_eq!(check.code, 2, "{}", check.stdout);
    assert!(check.stdout.contains("BLOCK"), "{}", check.stdout);
    assert!(check.stdout.contains("exec"), "{}", check.stdout);
    make("\"exec\"");
    let check = run(&dir, &["check", "proj"]);
    assert_eq!(check.code, 1, "{}", check.stdout);
    assert!(check.stdout.contains("WARN"), "{}", check.stdout);
}

#[cfg(unix)]
#[test]
fn require_ai_fake_consulted_and_missing_blocks() {
    let dir = tempdir("ai");
    std::fs::write(dir.join("groza.cx80"), "print(\"rm -rf /tmp/x\")\n").unwrap();
    // bez zlom-ai + --require-ai = BLOCK
    let check = run(&dir, &["check", "groza.cx80", "--require-ai"]);
    assert_eq!(check.code, 2, "{}", check.stdout);
    assert!(check.stdout.contains("strażnik"), "{}", check.stdout);
    // fałszywy zlom-ai konsultowany przez explain command
    let fake = dir.join("fake-zlom-ai");
    std::fs::write(&fake, "#!/bin/sh\necho \"FAKE-AI wyjasnia: $*\"\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let check = run_env(
        &dir,
        &["check", "groza.cx80", "--require-ai"],
        &[("CX80_ZLOM_AI_BIN", fake.to_str().unwrap())],
        None,
    );
    // nadal BLOCK za niezadeklarowane exec, ale z wyjaśnieniem zlom-ai
    assert_eq!(check.code, 2, "{}", check.stdout);
    assert!(check.stdout.contains("FAKE-AI"), "{}", check.stdout);
    assert!(check.stdout.contains("explain"), "{}", check.stdout);
}

#[test]
fn check_json_parseable_with_syntax_map() {
    let dir = tempdir("json");
    assert_eq!(run(&dir, &["init", "demo"]).code, 0);
    let out = run(&dir, &["check", "demo/przyklad.cx80", "--json"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stdout.contains("\"verdict\": \"OK\""), "{}", out.stdout);
    assert!(out.stdout.contains("\"syntax_map\""), "{}", out.stdout);
    if Command::new("python3").arg("--version").output().is_ok() {
        let mut child = Command::new("python3")
            .args(["-m", "json.tool"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(out.stdout.as_bytes())
            .unwrap();
        let parsed = child.wait_with_output().unwrap();
        assert!(parsed.status.success(), "JSON nie parsuje się");
    }
}

#[test]
fn pack_unpack_verify_and_tamper() {
    let dir = tempdir("pack");
    assert_eq!(run(&dir, &["init", "demo"]).code, 0);
    let pack = run(&dir, &["pack", "demo", "-o", "demo.cx80.rdza"]);
    assert_eq!(pack.code, 0, "{}", pack.stderr);
    let verify = run(&dir, &["verify", "demo.cx80.rdza"]);
    assert_eq!(verify.code, 0, "{}{}", verify.stdout, verify.stderr);
    let unpack = run(&dir, &["unpack", "demo.cx80.rdza", "rozpakowane"]);
    assert_eq!(unpack.code, 0, "{}", unpack.stderr);
    let run_out = run(&dir, &["run", "rozpakowane"]);
    assert_eq!(run_out.code, 0, "{}", run_out.stderr);
    assert!(run_out.stdout.contains("ruby: 42"), "{}", run_out.stdout);
    // podmiana bajtu w treści modułu wykrywana przez SHA-256
    let pack_path = dir.join("demo.cx80.rdza");
    let mut bytes = std::fs::read(&pack_path).unwrap();
    let pos = bytes
        .windows(6)
        .position(|w| w == b"rust: ")
        .expect("treść modułu w paczce");
    bytes[pos] = b'X';
    std::fs::write(&pack_path, bytes).unwrap();
    let verify = run(&dir, &["verify", "demo.cx80.rdza"]);
    assert_eq!(verify.code, 1, "{}{}", verify.stdout, verify.stderr);
    assert!(verify.stderr.contains("SHA-256"), "{}", verify.stderr);
}

#[test]
fn unpack_rejects_path_traversal() {
    let dir = tempdir("traversal");
    let content = b"print(1)\n";
    let pack = format!(
        "CX80-PACKAGE 1\nname: zly\nversion: 0.1.0\nfile: ../evil.cx80 {} {}\n",
        content.len(),
        cx80::sha256_hex(content)
    );
    let mut data = pack.into_bytes();
    data.extend_from_slice(content);
    data.extend_from_slice(b"\nend\n");
    std::fs::write(dir.join("zly.cx80.rdza"), data).unwrap();
    let out = run(&dir, &["unpack", "zly.cx80.rdza", "cel"]);
    assert_eq!(out.code, 1, "{}{}", out.stdout, out.stderr);
    assert!(!dir.join("evil.cx80").exists());
}

#[test]
fn emit_rust_python_mould_reparse() {
    let dir = tempdir("emit");
    assert_eq!(run(&dir, &["init", "demo"]).code, 0);
    for (lang, ext) in [("rust", "rs"), ("python", "py"), ("mould", "mould")] {
        let out = run(&dir, &["emit", lang, "demo/przyklad.cx80"]);
        assert_eq!(out.code, 0, "emit {lang}: {}", out.stderr);
        assert!(out.stdout.contains("dodaj"), "emit {lang}: {}", out.stdout);
        let file = dir.join(format!("emit.{ext}"));
        std::fs::write(&file, &out.stdout).unwrap();
        if lang == "rust" {
            // emit rust ma zagnieżdżony format! (poza podzbiorem parsera
            // Rusta w Translations): dowodem jest kompilacja rustc i run
            let bin = dir.join("emit-rust-bin");
            let compiled = Command::new("rustc")
                .args(["--edition=2021", "-Awarnings", "-o"])
                .arg(&bin)
                .arg(&file)
                .output()
                .unwrap();
            assert!(
                compiled.status.success(),
                "emit rust nie kompiluje się: {}",
                String::from_utf8_lossy(&compiled.stderr)
            );
            let ran = Command::new(&bin).output().unwrap();
            assert!(String::from_utf8_lossy(&ran.stdout).contains("42"));
        } else {
            let language = translations::Language::from_name(lang).unwrap();
            translations::translate(&out.stdout, language, translations::Language::Rust)
                .unwrap_or_else(|e| panic!("emit {lang} nie parsuje się przez Translations: {e}"));
        }
    }
    // emit każdego z pozostałych języków działa, w tym go/java/php
    for lang in ["kotlin", "node", "c", "cpp", "ruby", "go", "java", "php"] {
        let out = run(&dir, &["emit", lang, "demo/przyklad.cx80"]);
        assert_eq!(out.code, 0, "emit {lang}: {}", out.stderr);
        assert!(!out.stdout.is_empty());
    }
}

#[test]
fn stdin_input_through_pipe() {
    let dir = tempdir("stdin");
    std::fs::write(dir.join("echo.cx80"), "x = input()\nprint(\"got: \" + x)\n").unwrap();
    let out = run_env(&dir, &["run", "echo.cx80"], &[], Some("hej-cx80\n"));
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stdout.contains("got: hej-cx80"), "{}", out.stdout);
}

#[test]
fn guard_watch_once_writes_log() {
    let dir = tempdir("watch");
    assert_eq!(run(&dir, &["init", "demo"]).code, 0);
    let out = run(&dir, &["guard", "demo", "--watch", "--once"]);
    assert_eq!(out.code, 0, "{}{}", out.stdout, out.stderr);
    let log = std::fs::read_to_string(dir.join(".cx80/guard.log")).unwrap();
    assert!(log.contains("werdykt=OK"), "{log}");
}

#[test]
fn mould_core_and_languages_and_help() {
    let dir = tempdir("misc");
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/straznik.mould");
    let out = run(&dir, &["mould", "run", examples.to_str().unwrap()]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(out.stdout.trim(), "8");
    let langs = run(&dir, &["languages"]);
    assert_eq!(langs.code, 0);
    for lang in [
        "rust", "mould", "python", "kotlin", "node", "c", "cpp", "ruby", "go", "java", "php",
    ] {
        assert!(langs.stdout.contains(lang), "{}", langs.stdout);
    }
    assert!(langs.stdout.contains("język2język"), "{}", langs.stdout);
    let help = run(&dir, &["-h"]);
    assert!(help.stdout.contains("język x11"), "{}", help.stdout);
    assert!(help.stdout.contains("język2język"), "{}", help.stdout);
}

#[test]
fn unknown_syntax_and_undefined_var_clear_errors() {
    let dir = tempdir("errors");
    std::fs::write(dir.join("klasa.cx80"), "class Foo {\n}\n").unwrap();
    let check = run(&dir, &["check", "klasa.cx80"]);
    assert_eq!(check.code, 2, "{}", check.stdout);
    assert!(check.stdout.contains("poza podzbiorem"), "{}", check.stdout);
    std::fs::write(dir.join("zmienna.cx80"), "print(nie_ma_takiej)\n").unwrap();
    let check = run(&dir, &["check", "zmienna.cx80"]);
    assert_eq!(check.code, 2, "{}", check.stdout);
    assert!(
        check.stdout.contains("przed przypisaniem"),
        "{}",
        check.stdout
    );
}

#[test]
fn engine_cores_cli_and_self_test() {
    let dir = tempdir("silnik");
    let cores = run(&dir, &["cores"]);
    assert_eq!(cores.code, 0, "{}", cores.stderr);
    assert!(cores.stdout.contains("11 rdzeni"), "{}", cores.stdout);
    for lang in [
        "rust", "mould", "python", "kotlin", "node", "c", "cpp", "ruby", "go", "java", "php",
    ] {
        assert!(cores.stdout.contains(lang), "{}", cores.stdout);
    }
    let alias = run(&dir, &["rdzenie", "--json"]);
    assert_eq!(alias.code, 0);
    assert!(
        alias.stdout.contains("\"core\": \"mould\""),
        "{}",
        alias.stdout
    );

    let info = run(&dir, &["core", "mould", "info"]);
    assert_eq!(info.code, 0, "{}", info.stderr);
    assert!(info.stdout.contains("print[x]"), "{}", info.stdout);
    assert!(info.stdout.contains("snippet dowodowy"), "{}", info.stdout);

    std::fs::write(dir.join("frag.py"), "x = 20\nprint(x + 22)\n").unwrap();
    let check = run(&dir, &["core", "python", "check", "frag.py"]);
    assert_eq!(check.code, 0, "{}{}", check.stdout, check.stderr);
    assert!(check.stdout.contains("OK"), "{}", check.stdout);

    std::fs::write(dir.join("mix.cx80"), "x = 20\nprint[x + 22]\n").unwrap();
    let emit = run(&dir, &["core", "ruby", "emit", "mix.cx80"]);
    assert_eq!(emit.code, 0, "{}", emit.stderr);
    assert!(emit.stdout.contains("puts"), "{}", emit.stdout);

    let engine = run(&dir, &["silnik"]);
    assert_eq!(engine.code, 0, "{}", engine.stderr);
    assert!(engine.stdout.contains("11 rdzeni"), "{}", engine.stdout);
    assert!(engine.stdout.contains("język2język"), "{}", engine.stdout);

    let test = run(&dir, &["engine", "test", "--json"]);
    assert_eq!(test.code, 0, "{}{}", test.stdout, test.stderr);
    assert!(test.stdout.contains("\"ok\": true"), "{}", test.stdout);
    assert_eq!(test.stdout.matches("\"proof_ok\": true").count(), 11);
}

#[test]
fn engine_library_embedding_api() {
    let engine = cx80::Engine::new();
    assert_eq!(engine.cores().len(), 11);
    let program = engine
        .parse_mixed("x = 20\nlet y = x + 22;\nprint[y]\n", "mix.cx80")
        .unwrap();
    let python = engine.emit(cx80::CoreLanguage::Python, &program).unwrap();
    assert!(python.contains("print(y)"), "{python}");
    let rust = engine
        .translate(
            cx80::CoreLanguage::Python,
            cx80::CoreLanguage::Rust,
            "x = 20 + 22\nprint(x)\n",
        )
        .unwrap();
    assert!(rust.contains("println!"), "{rust}");
    let report = engine.pipeline("x = 42\nputs x\n", Some(cx80::CoreLanguage::Mould));
    assert!(report.ok(), "{:?}", report.stages);
    assert!(report.output.unwrap().contains("print[x]"));
}

#[test]
fn guard_blocks_go_java_php_danger_without_capability() {
    let dir = tempdir("guard-nowe");
    for (file, src) in [
        ("groza-go.cx80", "import \"os/exec\"\nx := 1\nprint[x]\n"),
        (
            "groza-java.cx80",
            "int x = 1;\nSystem.out.println(x);\nprint[\"ProcessBuilder\"]\n",
        ),
        ("groza-php.cx80", "$x = 1;\necho shell_exec(\"id\");\n"),
    ] {
        std::fs::write(dir.join(file), src).unwrap();
        let check = run(&dir, &["check", file]);
        assert_eq!(check.code, 2, "{file}: {}{}", check.stdout, check.stderr);
        assert!(check.stdout.contains("BLOCK"), "{file}: {}", check.stdout);
        assert!(check.stdout.contains("exec"), "{file}: {}", check.stdout);
    }
}

#[test]
fn core_go_java_php_cli_info_check_emit() {
    let dir = tempdir("rdzenie-nowe");
    for (lang, snippet) in [
        ("go", "total := 20 + 22\nfmt.Println(total)\n"),
        ("java", "int total = 20 + 22;\nSystem.out.println(total);\n"),
        ("php", "$total = 20 + 22;\necho $total . \"\\n\";\n"),
    ] {
        let info = run(&dir, &["core", lang, "info"]);
        assert_eq!(info.code, 0, "{lang}: {}", info.stderr);
        assert!(info.stdout.contains("0.3.0"), "{lang}: {}", info.stdout);
        let file = dir.join(format!("frag.{lang}"));
        std::fs::write(&file, snippet).unwrap();
        let check = run(&dir, &["core", lang, "check", file.to_str().unwrap()]);
        assert_eq!(check.code, 0, "{lang}: {}{}", check.stdout, check.stderr);
        assert!(check.stdout.contains("OK"), "{lang}: {}", check.stdout);
    }
    std::fs::write(dir.join("mix.cx80"), "x = 20\nprint[x + 22]\n").unwrap();
    let go = run(&dir, &["emit", "go", "mix.cx80"]);
    assert!(go.stdout.contains("package main"), "{}", go.stdout);
    let java = run(&dir, &["emit", "java", "mix.cx80"]);
    assert!(java.stdout.contains("public class Main"), "{}", java.stdout);
    let php = run(&dir, &["emit", "php", "mix.cx80"]);
    assert!(php.stdout.starts_with("<?php"), "{}", php.stdout);
}

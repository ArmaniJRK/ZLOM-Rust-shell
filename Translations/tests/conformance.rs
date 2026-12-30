//! Testy zgodności wyników wykonywania: ten sam program tłumaczony
//! między językami ma dawać ten sam stdout (po normalizacji formatu
//! liczb zmiennoprzecinkowych, np. "4" vs "4.0").
//! Narzędzia niedostępne w PATH (ruby, kotlinc) są pomijane.

use std::path::PathBuf;
use std::process::Command;
use translations::{translate, Language};

fn have(tool: &str) -> bool {
    Command::new(tool)
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn tmpdir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "translations-conformance-{}-{tag}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(cmd: &str, args: &[&str]) -> String {
    let out = Command::new(cmd)
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("{cmd}: {e}"));
    assert!(
        out.status.success(),
        "{cmd} {args:?} failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    normalize(&String::from_utf8_lossy(&out.stdout))
}

fn normalize(s: &str) -> String {
    s.lines()
        .map(|line| {
            let t = line.trim();
            match t {
                "True" => return "true".to_string(),
                "False" => return "false".to_string(),
                _ => {}
            }
            if let Ok(f) = t.parse::<f64>() {
                if f == f.trunc() && f.abs() < 1e15 {
                    return format!("{}", f as i64);
                }
                return format!("{f}");
            }
            t.to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Tłumaczy `src` z `from` na `to`, zapisuje i wykonuje właściwym
/// narzędziem; zwraca stdout albo None, gdy narzędzia brak.
fn execute_translated(src: &str, from: Language, to: Language, tag: &str) -> Option<String> {
    let code = translate(src, from, to).unwrap_or_else(|e| panic!("{from}->{to}: {e}\n{src}"));
    let dir = tmpdir(tag);
    let file = dir.join(format!("prog.{}", to.extension()));
    std::fs::write(&file, &code).unwrap();
    let f = file.to_str().unwrap();
    let bin = dir.join("prog-bin");
    let b = bin.to_str().unwrap();
    Some(match to {
        Language::Python => {
            if !have("python3") {
                return None;
            }
            run("python3", &[f])
        }
        Language::JavaScript => {
            if !have("node") {
                return None;
            }
            run("node", &[f])
        }
        Language::Ruby => {
            if !have("ruby") {
                return None;
            }
            run("ruby", &[f])
        }
        Language::Rust => {
            if !have("rustc") {
                return None;
            }
            run("rustc", &["-o", b, f]);
            run(b, &[])
        }
        Language::C => {
            if !have("cc") {
                return None;
            }
            run("cc", &["-o", b, f, "-lm"]);
            run(b, &[])
        }
        Language::Cpp => {
            if !have("c++") {
                return None;
            }
            run("c++", &["-o", b, f]);
            run(b, &[])
        }
        Language::Mould => {
            if !have("mouldc") {
                return None;
            }
            run("mouldc", &["run", f])
        }
        Language::Kotlin => return None, // brak zakładanego kotlinc
    })
}

const PY_CORPUS: &str = "\
xs = [1, 2, 3]
xs.append(4)
total = 0
for x in xs:
    total += x
print(total)
print(len(xs))
print(xs[0])
d = {\"a\": 5, \"b\": 7}
print(d[\"a\"] + d[\"b\"])
s = \"  Hello \"
print(s.strip().lower())
print(abs(0 - 3))
print(sqrt(16.0))
f = 1.5 + 2
print(f)
";

#[test]
fn python_corpus_same_output_in_rust_js_cpp() {
    let expected = execute_translated(PY_CORPUS, Language::Python, Language::Python, "py-py")
        .expect("python3 required for conformance baseline");
    for to in [
        Language::Rust,
        Language::JavaScript,
        Language::Cpp,
        Language::Ruby,
    ] {
        if let Some(out) = execute_translated(PY_CORPUS, Language::Python, to, &format!("py-{to}"))
        {
            assert_eq!(out, expected, "python->{to} output differs");
        }
    }
}

#[test]
fn python_try_same_output_in_js() {
    let src = "try:\n    raise Exception(\"boom\")\nexcept Exception as e:\n    print(\"caught\")\nfinally:\n    print(\"done\")\n";
    let expected = execute_translated(src, Language::Python, Language::Python, "try-py").unwrap();
    let out = execute_translated(src, Language::Python, Language::JavaScript, "try-js").unwrap();
    assert_eq!(out, expected);
}

#[test]
fn javascript_source_same_output_in_rust() {
    let src = "let xs = [3, 1, 2];\nxs.push(4);\nlet total = 0;\nfor (const x of xs) { total += x; }\nconsole.log(total);\nconsole.log(xs.length);\nlet s = \"ABC\";\nconsole.log(s.toLowerCase());\n";
    let expected =
        execute_translated(src, Language::JavaScript, Language::JavaScript, "js-js").unwrap();
    let out = execute_translated(src, Language::JavaScript, Language::Rust, "js-rust").unwrap();
    assert_eq!(out, expected);
}

#[test]
fn rust_source_same_output_in_python() {
    let src = "fn main() {\n    let mut xs = vec![1, 2, 3];\n    xs.push(4);\n    let mut total = 0;\n    for x in xs.clone() { total += x; }\n    println!(\"{}\", total);\n    println!(\"{}\", xs[1]);\n}\n";
    let expected = execute_translated(src, Language::Rust, Language::Rust, "rs-rs").unwrap();
    let out = execute_translated(src, Language::Rust, Language::Python, "rs-py").unwrap();
    assert_eq!(out, expected);
}

#[test]
fn c_target_arithmetic_corpus() {
    let src = "x = 40 + 2\nprint(x)\nprint(abs(0 - 5))\n";
    let expected = execute_translated(src, Language::Python, Language::Python, "c-py").unwrap();
    let out = execute_translated(src, Language::Python, Language::C, "py-c").unwrap();
    assert_eq!(out, expected);
}

const PY_CLASS_CORPUS: &str = "\
class Counter:
    def __init__(self, start):
        self.count = start
    def inc(self):
        self.count += 1
        return self.count

c = Counter(5)
print(c.inc())
print(c.count)
double = lambda x: x * 2
xs = [1, 2, 3, 4]
print(sum(list(map(double, xs))))
print(sum(list(filter(lambda x: x % 2 == 0, xs))))
print(xs.index(3))
print(\"hello world\".title())
d = {\"a\": 5}
print(d.get(\"b\", 7))
";

#[test]
fn python_class_closure_corpus_same_output() {
    let expected = execute_translated(
        PY_CLASS_CORPUS,
        Language::Python,
        Language::Python,
        "cls-py",
    )
    .expect("python3 required for conformance baseline");
    for to in [
        Language::Rust,
        Language::JavaScript,
        Language::Cpp,
        Language::Ruby,
    ] {
        if let Some(out) =
            execute_translated(PY_CLASS_CORPUS, Language::Python, to, &format!("cls-{to}"))
        {
            assert_eq!(out, expected, "python->{to} output differs");
        }
    }
}

#[test]
fn capturing_closure_same_output() {
    let src = "def make_counter():\n    count = 0\n    def inc():\n        nonlocal count\n        count += 1\n        return count\n    return inc\n\nf = make_counter()\nprint(f())\nprint(f())\n";
    let expected = execute_translated(src, Language::Python, Language::Python, "cap-py").unwrap();
    for to in [
        Language::Rust,
        Language::JavaScript,
        Language::Cpp,
        Language::Ruby,
    ] {
        if let Some(out) = execute_translated(src, Language::Python, to, &format!("cap-{to}")) {
            assert_eq!(out, expected, "python->{to} output differs");
        }
    }
}

#[test]
fn mould_to_rust_and_py_mould_rust_conformance() {
    // MOULD (kształt + fn main) -> Rust, wykonanie daje 42.
    let mould = "mould Punkt {\n    x: int;\n    y: int;\n}\nfn main[] {\n    let p = Punkt[20, 22];\n    print[p.x + p.y];\n}\n";
    if let Some(out) = execute_translated(mould, Language::Mould, Language::Rust, "mould-rust") {
        assert_eq!(out, "42");
    }
    // Python -> MOULD -> Rust: ten sam wynik.
    let py = "total = 0\nfor i in range(5):\n    total += i\nprint(total + 32)\n";
    let mould_code = translate(py, Language::Python, Language::Mould).unwrap();
    assert!(mould_code.contains("print["), "{mould_code}");
    if let Some(out) = execute_translated(
        &mould_code,
        Language::Mould,
        Language::Rust,
        "py-mould-rust",
    ) {
        assert_eq!(out, "42");
    }
    // MOULD -> Python wykonanie.
    if let Some(out) = execute_translated(mould, Language::Mould, Language::Python, "mould-py") {
        assert_eq!(out, "42");
    }
}

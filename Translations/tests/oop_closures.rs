//! Klasy podstawowe, domknięcia i szerszy stdlib (0.4.0):
//! testy jednostkowe tłumaczenia we wszystkie strony oraz
//! zgodność wyników wykonywania dla dostępnych narzędzi
//! (ruby/kotlinc pomijane, gdy ich brak w PATH).

use std::path::PathBuf;
use std::process::Command;
use translations::{generate, translate, Class, Expr, Item, Language, Program, Stmt};

const PY_COUNTER: &str = "\
class Counter:
    def __init__(self, start):
        self.count = start
    def inc(self):
        self.count += 1
        return self.count
    @staticmethod
    def make(start):
        return Counter(start)

c = Counter.make(5)
print(c.inc())
print(c.inc())
print(c.count)
double = lambda x: x * 2
xs = [1, 2, 3, 4]
print(sum(list(map(double, xs))))
print(sum(list(filter(lambda x: x % 2 == 0, xs))))
print(double(21))
";

fn have(tool: &str) -> bool {
    Command::new(tool)
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn tmpdir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("translations-oop-{}-{tag}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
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

fn execute_translated(src: &str, from: Language, to: Language, tag: &str) -> Option<String> {
    let code = translate(src, from, to).unwrap_or_else(|e| panic!("{from}->{to}: {e}\n{src}"));
    let dir = tmpdir(tag);
    let file = dir.join(format!("prog.{}", to.extension()));
    std::fs::write(&file, &code).unwrap();
    let f = file.to_str().unwrap();
    let bin = dir.join("prog-bin");
    let b = bin.to_str().unwrap();
    let run = |cmd: &str, args: &[&str]| -> String {
        let out = Command::new(cmd).args(args).output().unwrap();
        assert!(
            out.status.success(),
            "{cmd} {args:?} failed:\n{}\n--- code ---\n{code}",
            String::from_utf8_lossy(&out.stderr)
        );
        normalize(&String::from_utf8_lossy(&out.stdout))
    };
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
            run("rustc", &["-Awarnings", "-o", b, f]);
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
        Language::Kotlin => return None,
    })
}

#[test]
fn python_class_and_closures_same_output() {
    let expected =
        execute_translated(PY_COUNTER, Language::Python, Language::Python, "py-py").unwrap();
    assert_eq!(expected, "6\n7\n7\n20\n6\n42");
    for to in [
        Language::Rust,
        Language::JavaScript,
        Language::Cpp,
        Language::Ruby,
    ] {
        if let Some(out) = execute_translated(PY_COUNTER, Language::Python, to, &format!("py-{to}"))
        {
            assert_eq!(out, expected, "python->{to} output differs");
        }
    }
    // C: klasy tak (struct + funkcje), listy/metody list nie
    let err = translate(PY_COUNTER, Language::Python, Language::C).unwrap_err();
    assert!(err.to_string().contains("C"), "{err}");
}

#[test]
fn class_only_corpus_runs_in_c() {
    let src = "\
class Counter:
    def __init__(self, start):
        self.count = start
    def inc(self):
        self.count += 1
        return self.count

c = Counter(5)
print(c.inc())
print(c.count)
add = lambda a, b: a + b
print(add(20, 22))
";
    let expected = execute_translated(src, Language::Python, Language::Python, "c-py").unwrap();
    for to in Language::all() {
        if let Some(out) = execute_translated(src, Language::Python, to, &format!("cls-{to}")) {
            assert_eq!(out, expected, "python->{to} output differs");
        }
    }
    let c_code = translate(src, Language::Python, Language::C).unwrap();
    assert!(c_code.contains("struct Counter"), "{c_code}");
    assert!(c_code.contains("Counter_inc"), "{c_code}");
    assert!(c_code.contains("__lambda_add"), "{c_code}");
}

#[test]
fn capturing_closure_factory_same_output() {
    let src = "\
def make_counter():
    count = 0
    def inc():
        nonlocal count
        count += 1
        return count
    return inc

f = make_counter()
print(f())
print(f())
";
    let expected = execute_translated(src, Language::Python, Language::Python, "cap-py").unwrap();
    assert_eq!(expected, "1\n2");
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
    // C nie ma domknięć przechwytujących: jasny błąd, nie cichy kod
    let err = translate(src, Language::Python, Language::C).unwrap_err();
    assert!(err.to_string().contains("capturing closure"), "{err}");
}

#[test]
fn stdlib_corpus_same_output() {
    let src = "\
xs = [3, 1, 2]
xs.insert(1, 9)
print(xs[1])
print(xs.pop())
print(sum(xs))
print(min(xs))
print(max(xs))
print(len(xs.slice(0, 2)))
print(xs.index(9))
print(xs.count(1))
print(\"hello world\".title())
print(\"ab\".repeat(3))
d = {\"a\": 5}
print(d.get(\"b\", 7))
print(d.get(\"a\", 7))
if \"a\" in d:
    print(\"yes\")
print(9 in xs)
print(sum(list(filter(lambda x: x % 2 == 0, [1, 2, 3, 4]))))
print(sum(list(range(4))))
label = \"big\" if sum(xs) > 10 else \"small\"
print(label)
";
    let expected = execute_translated(src, Language::Python, Language::Python, "std-py").unwrap();
    for to in [
        Language::Rust,
        Language::JavaScript,
        Language::Cpp,
        Language::Ruby,
    ] {
        if let Some(out) = execute_translated(src, Language::Python, to, &format!("std-{to}")) {
            assert_eq!(out, expected, "python->{to} output differs");
        }
    }
}

#[test]
fn every_source_language_class_to_python_and_rust() {
    let samples: [(Language, &str); 7] = [
        (Language::Python, PY_COUNTER),
        (
            Language::JavaScript,
            "class Counter {\n  count = 0;\n  constructor(start) { this.count = start; }\n  inc() { this.count += 1; return this.count; }\n  static make(start) { return new Counter(start); }\n}\nlet c = Counter.make(5);\nconsole.log(c.inc());\nconsole.log(c.count);\nlet xs = [1, 2, 3, 4];\nconsole.log(xs.filter((x) => x % 2 === 0).length);\nconsole.log(xs.map((x) => x * 10).reduce((a, b) => a + b, 0));\n",
        ),
        (
            Language::Kotlin,
            "class Counter(var count: Int) {\n    fun inc(): Int {\n        count += 1\n        return count\n    }\n    companion object {\n        fun make(start: Int): Counter {\n            return Counter(start)\n        }\n    }\n}\nfun main() {\n    val c = Counter.make(5)\n    println(c.inc())\n    println(c.count)\n    val xs = mutableListOf(1, 2, 3, 4)\n    println(xs.filter { it % 2 == 0 }.size)\n    println(xs.map { it * 10 }.sum())\n}\n",
        ),
        (
            Language::Rust,
            "struct Counter {\n    count: i64,\n}\nimpl Counter {\n    fn new(start: i64) -> Self {\n        Counter { count: start }\n    }\n    fn inc(&mut self) -> i64 {\n        self.count += 1;\n        self.count\n    }\n}\nfn main() {\n    let mut c = Counter::new(5);\n    println!(\"{}\", c.inc());\n    println!(\"{}\", c.count);\n    let add = |a: i64, b: i64| a + b;\n    println!(\"{}\", add(20, 22));\n}\n",
        ),
        (
            Language::Cpp,
            "#include <iostream>\nclass Counter {\npublic:\n    long long count;\n    Counter(long long start) : count(start) {}\n    long long inc() { count += 1; return count; }\n    static Counter make(long long start) { return Counter(start); }\n};\nint main() {\n    Counter c = Counter::make(5);\n    std::cout << c.inc() << std::endl;\n    std::cout << c.count << std::endl;\n    auto add = [](long long a, long long b) { return a + b; };\n    std::cout << add(20, 22) << std::endl;\n    return 0;\n}\n",
        ),
        (
            Language::Ruby,
            "class Counter\n  attr_accessor :count\n  def initialize(start)\n    @count = start\n  end\n  def inc\n    @count += 1\n    @count\n  end\n  def self.make(start)\n    Counter.new(start)\n  end\nend\nc = Counter.make(5)\nputs c.inc\nputs c.count\nxs = [1, 2, 3, 4]\nputs xs.select { |x| x % 2 == 0 }.length\nputs xs.map { |x| x * 10 }.sum\n",
        ),
        (
            Language::C,
            "#include <stdio.h>\nstruct Counter {\n    long long count;\n};\nstruct Counter Counter_new(long long start) {\n    struct Counter c;\n    c.count = start;\n    return c;\n}\nlong long Counter_inc(struct Counter* self) {\n    self->count += 1;\n    return self->count;\n}\nint main() {\n    struct Counter c = Counter_new(5);\n    printf(\"%lld\\n\", Counter_inc(&c));\n    printf(\"%lld\\n\", c.count);\n    return 0;\n}\n",
        ),
    ];
    for (lang, src) in samples {
        for to in [
            Language::Python,
            Language::Rust,
            Language::JavaScript,
            Language::Cpp,
        ] {
            let out = execute_translated(src, lang, to, &format!("{lang}-{to}"))
                .unwrap_or_else(|| panic!("{lang}->{to}: brak narzędzia"));
            assert!(
                out.starts_with("6\n6") || out.starts_with("6\n7"),
                "{lang}->{to}: nieoczekiwany stdout:\n{out}"
            );
        }
        // cel Kotlin/Ruby: przynajmniej tłumaczenie bez błędu
        for to in [Language::Kotlin, Language::Ruby] {
            let code = translate(src, lang, to).unwrap_or_else(|e| panic!("{lang}->{to}: {e}"));
            assert!(code.contains("Counter"), "{lang}->{to}:\n{code}");
        }
    }
}

#[test]
fn class_markers_in_every_target() {
    let markers: [(Language, &str); 7] = [
        (Language::Rust, "struct Counter"),
        (Language::Python, "class Counter:"),
        (Language::JavaScript, "class Counter {"),
        (Language::Kotlin, "class Counter {"),
        (Language::C, "struct Counter {"),
        (Language::Cpp, "class Counter {"),
        (Language::Ruby, "class Counter"),
    ];
    for (to, marker) in markers {
        let src = if to == Language::C {
            // bez list, których C nie obsługuje
            "class Counter:\n    def __init__(self, start):\n        self.count = start\n    def inc(self):\n        self.count += 1\n        return self.count\n\nc = Counter(5)\nprint(c.inc())\n"
        } else {
            PY_COUNTER
        };
        let out = translate(src, Language::Python, to).unwrap();
        assert!(
            out.contains(marker),
            "python->{to}: brak {marker} w:\n{out}"
        );
    }
}

#[test]
fn string_field_class_same_output() {
    let src = "\
class Person:
    def __init__(self, name, age):
        self.name = name
        self.age = age
    def greet(self):
        return \"hi \" + self.name

p = Person(\"Ala\", 30)
print(p.greet())
print(p.age + 1)
";
    let expected =
        execute_translated(src, Language::Python, Language::Python, "person-py").unwrap();
    assert_eq!(expected, "hi Ala\n31");
    for to in Language::all() {
        if to == Language::C {
            // C: brak konkatenacji stringów (jasny błąd, jak wcześniej)
            assert!(translate(src, Language::Python, to).is_err());
            continue;
        }
        if let Some(out) = execute_translated(src, Language::Python, to, &format!("person-{to}")) {
            assert_eq!(out, expected, "python->{to} output differs");
        }
    }
}

#[test]
fn inheritance_is_clear_error() {
    let cases: [(Language, &str); 5] = [
        (Language::Python, "class Dog(Animal):\n    pass\n"),
        (Language::JavaScript, "class Dog extends Animal {}\n"),
        (Language::Kotlin, "class Dog : Animal() {}\n"),
        (Language::Cpp, "class Dog : public Animal {};\n"),
        (Language::Ruby, "class Dog < Animal\nend\n"),
    ];
    for (lang, src) in cases {
        let err = translate(src, lang, Language::Python).unwrap_err();
        assert!(err.to_string().contains("inheritance"), "{lang}: {err}");
    }
}

#[test]
fn closure_limits_are_clear_errors() {
    // wieloinstrukcyjne domknięcie jako argument -> cel Python
    let js = "let xs = [1, 2];\nlet ys = xs.map((x) => { let y = x * 2; return y; });\nconsole.log(ys.length);\n";
    let err = translate(js, Language::JavaScript, Language::Python).unwrap_err();
    assert!(err.to_string().contains("multi-statement closure"), "{err}");
    // przechwytujące domknięcie -> C
    let js2 =
        "let count = 0;\nlet inc = () => { count += 1; return count; };\nconsole.log(inc());\n";
    let err = translate(js2, Language::JavaScript, Language::C).unwrap_err();
    assert!(err.to_string().contains("capturing closure"), "{err}");
    // bez przechwycenia -> C działa przez hoistowaną funkcję
    let py = "add = lambda a, b: a + b\nprint(add(1, 2))\n";
    let out = translate(py, Language::Python, Language::C).unwrap();
    assert!(out.contains("__lambda_add"), "{out}");
}

#[test]
fn hand_built_ir_class_names_validated() {
    let program = Program {
        items: vec![Item::Class(Class {
            name: "Foo; evil()".into(),
            fields: Vec::new(),
            ctor: None,
            methods: Vec::new(),
        })],
    };
    assert!(generate(&program, Language::Python).is_err());

    let program = Program {
        items: vec![Item::Stmt(Stmt::ExprStmt(Expr::Field(
            Box::new(Expr::Var("x".into())),
            "y; evil()".into(),
        )))],
    };
    assert!(generate(&program, Language::Python).is_err());

    let program = Program {
        items: vec![Item::Stmt(Stmt::ExprStmt(Expr::MethodCall(
            Box::new(Expr::Var("x".into())),
            "m; evil()".into(),
            Vec::new(),
        )))],
    };
    assert!(generate(&program, Language::Rust).is_err());
}

#[test]
fn deep_lambda_nesting_is_error_not_overflow() {
    let mut src = String::from("f = ");
    for _ in 0..200 {
        src.push_str("lambda x: ");
    }
    src.push_str("x\n");
    assert!(translate(&src, Language::Python, Language::Rust).is_err());
}

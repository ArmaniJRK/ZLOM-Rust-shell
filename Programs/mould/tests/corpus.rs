use std::process::Command;

fn run_mould(name: &str, src: &str) -> String {
    let dir = std::env::temp_dir().join(format!("mould-corpus-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("{name}.mould"));
    std::fs::write(&file, src).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mouldc"))
        .arg("run")
        .arg(&file)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{name}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn corpus_arithmetic_and_control() {
    let out = run_mould("aryt", "fn main() { let s: int = 0; for i in 0..5 { s += i; } if s == 10 { print(s); } else { print(0); } }");
    assert_eq!(out.trim(), "10");
}
#[test]
fn corpus_list_dict_string() {
    let out = run_mould("kolekcje", "fn main() { let xs = [1, 2, 3]; print(len(xs)); print(xs[1]); let d = {\"a\": 42}; print(d[\"a\"]); print(\"mould\".upper()); }");
    assert_eq!(out, "3\n2\n42\nMOULD\n");
}
#[test]
fn corpus_class_closure() {
    let out = run_mould("klasa", "class P { x: int; fn new(x: int) { self.x = x; } fn wartosc() -> int { return self.x; } } fn main() { let f = |v: int| v + 1; print(f(P(41).wartosc())); }");
    assert_eq!(out.trim(), "42");
}
#[test]
fn corpus_top_level_script() {
    let out = run_mould(
        "skrypt",
        "let i: int = 0; while i < 3 { print(i); i += 1; }",
    );
    assert_eq!(out, "0\n1\n2\n");
}
#[test]
fn corpus_check_rejects_type_error() {
    assert!(mould::compile_to_rust("fn main() { let x: int = true; }").is_err());
}

#[test]
fn corpus_shape_manifest_capabilities() {
    let out = run_mould(
        "ksztalt",
        "manifest { name = \"app\" permissions = fs_read }\n\
         mould Punkt { x: int; y: int; }\n\
         fn main() { let p = Punkt(20, 22); print(p.x + p.y); }",
    );
    assert_eq!(out.trim(), "42");
    // Stara forma z nawiasami dalej działa.
    assert!(mould::compile_to_rust(
        "manifest { permissions = [fs_read, exec] } fn main() { print(1); }"
    )
    .is_ok());
}

#[test]
fn corpus_recursion_static_lambda_capture() {
    let out = run_mould(
        "rekurencja",
        "fn silnia(n: int) -> int { if n <= 1 { return 1; } return n * silnia(n - 1); }\n\
         class Mat { static fn podwoj(x: int) -> int { return x * 2; } }\n\
         fn main() { let baza = 40; let dodaj = |v: int| v + baza; \
         print(silnia(5)); print(Mat.podwoj(21)); print(dodaj(2)); }",
    );
    assert_eq!(out, "120\n42\n42\n");
}

#[test]
fn corpus_string_list_dict_methods() {
    let out = run_mould(
        "metody",
        "fn main() { let xs = [3, 1, 2]; print(xs.sort()[0]); \
         print(\"  mould  \".trim().upper()); print(len(\"abc\")); \
         let d = {\"a\": 1}; print(d.has_key(\"a\")); }",
    );
    assert_eq!(out, "1\nMOULD\n3\ntrue\n");
}

#[test]
fn corpus_if_expr_range_unicode() {
    let out = run_mould(
        "wyrazenia",
        "fn main() { let łódź = 42; let x = if łódź > 10 { 1 } else { 0 }; \
         print(x); let s: int = 0; for i in 1..4 { s += i; } print(s); }",
    );
    assert_eq!(out, "1\n6\n");
}

#[test]
fn invalid_programs_clear_errors_no_panic() {
    let cases: &[(&str, &str)] = &[
        (
            "fn main() { let x = \"unterminated; }",
            "unterminated string",
        ),
        ("fn main() { print(1); ", "unterminated block"),
        ("fn main() { let x = @; }", "expected expression"),
        ("fn main() { nie_ma(1); }", "unknown function"),
        (
            "fn f(a: int) -> int { return a; } fn main() { print(f(1, 2)); }",
            "arity",
        ),
        ("fn main() { let x: int = \"tekst\"; }", "type error"),
        (
            "fn main() { let x: int = 99999999999999999999; }",
            "out of range",
        ),
        (
            "mould P { x: int; y: int; } fn main() { let p = P(1); }",
            "shape error",
        ),
        (
            "mould P { x: int; } fn main() { let p = P(\"a\"); }",
            "shape error",
        ),
        ("fn main() { print(read_file(\"a\")); }", "capability"),
        ("fn main() { print((read_file)(\"a\")); }", "capability"),
        (
            "capabilities fs_reed; fn main() { print(1); }",
            "unknown capability",
        ),
        ("@capabilty(exec) fn main() { print(1); }", "@capability"),
        ("fn f() {} fn f() {}", "duplicate function"),
        ("mould P { x: int; } mould P { y: int; }", "duplicate"),
        ("mould P { x: int; x: int; }", "duplicate field"),
        (
            "fn f(a: int, a: int) -> int { return a; }",
            "duplicate parameter",
        ),
        ("fn main(x: int) { print(x); }", "fn main"),
        ("fn main() -> int { return 1; }", "fn main"),
        ("let fn = 1;", "reserved"),
        ("fn main() { 1 = 2; }", "invalid assignment"),
        ("manifest { permissions = [fs_reed] }", "unknown capability"),
        ("class P { fn m() {} fn m() {} }", "duplicate method"),
    ];
    for (source, expected) in cases {
        match mould::compile_to_rust(source) {
            Ok(rust) => panic!("{source:?} miało dać błąd, dało: {rust}"),
            Err(error) => assert!(
                error.contains(expected),
                "{source:?}: błąd {error:?} nie zawiera {expected:?}"
            ),
        }
    }
}

#[test]
fn deep_nesting_and_long_chain_error_not_stack_overflow() {
    let deep = format!(
        "fn main() {{ print({}1{}); }}",
        "(".repeat(500),
        ")".repeat(500)
    );
    assert!(mould::compile_to_rust(&deep).is_err());
    let unary = format!("fn main() {{ print({}true); }}", "!".repeat(500));
    assert!(mould::compile_to_rust(&unary).is_err());
    let chain = format!("fn main() {{ print({}); }}", vec!["1"; 2000].join(" + "));
    assert!(mould::compile_to_rust(&chain).is_err());
    let blocks = format!(
        "fn main() {{ {} print(1); {} }}",
        "if true { ".repeat(200),
        "}".repeat(200)
    );
    assert!(mould::compile_to_rust(&blocks).is_err());
}

#[test]
fn fuzz_parser_random_input_no_panic() {
    // Deterministyczny LCG: losowe znaki i losowa zupa tokenów.
    let mut state: u64 = 0x5eed_1234_5678_9abc;
    let mut next = move || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 33) as usize
    };
    let alphabet: Vec<char> = "fnletvarifels whilforinreturnclassmouldmanifestcapabilities{}()[],:;.=<>+-*/%!|?@\"#0123456789abxyz_ \n\t"
        .chars()
        .collect();
    for _ in 0..2000 {
        let len = next() % 200;
        let source: String = (0..len)
            .map(|_| alphabet[next() % alphabet.len()])
            .collect();
        let _ = mould::compile_to_rust(&source);
        let _ = mould::format_source(&source);
        let _ = mould::suggest(&source.chars().take(8).collect::<String>(), Some(&source));
    }
    let fragments = [
        "fn",
        "main",
        "(",
        ")",
        "{",
        "}",
        "let",
        "x",
        "=",
        "1",
        ";",
        "print",
        "mould",
        "Punkt",
        "capabilities",
        "fs_read",
        "if",
        "else",
        "return",
        "|",
        "->",
        "int",
        ":",
        ",",
        "[",
        "]",
        "\"tekst\"",
        "class",
        "manifest",
        "permissions",
    ];
    for _ in 0..2000 {
        let len = next() % 40;
        let source = (0..len)
            .map(|_| fragments[next() % fragments.len()])
            .collect::<Vec<_>>()
            .join(" ");
        let _ = mould::compile_to_rust(&source);
        if let Ok(formatted) = mould::format_source(&source) {
            assert_eq!(mould::format_source(&formatted).unwrap(), formatted);
        }
    }
}

#[test]
fn cli_fmt_check_and_suggest() {
    let dir = std::env::temp_dir().join(format!("mould-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("app.mould");
    std::fs::write(&file, "fn main(){print(42);}").unwrap();
    let bin = env!("CARGO_BIN_EXE_mouldc");
    let check = Command::new(bin)
        .arg("fmt")
        .arg("--check")
        .arg(&file)
        .output()
        .unwrap();
    assert!(
        !check.status.success(),
        "niesformatowany plik ma dać błąd --check"
    );
    let fmt = Command::new(bin).arg("fmt").arg(&file).output().unwrap();
    assert!(
        fmt.status.success(),
        "{}",
        String::from_utf8_lossy(&fmt.stderr)
    );
    let check = Command::new(bin)
        .arg("fmt")
        .arg("--check")
        .arg(&file)
        .output()
        .unwrap();
    assert!(check.status.success());
    let suggest = Command::new(bin)
        .arg("suggest")
        .arg("prnt")
        .output()
        .unwrap();
    assert!(suggest.status.success());
    assert!(String::from_utf8_lossy(&suggest.stdout).contains("print"));
    let suggest = Command::new(bin)
        .arg("suggest")
        .arg("--json")
        .arg("--file")
        .arg(&file)
        .arg("pr")
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&suggest.stdout).contains("\"text\":\"print\""));
}

#[test]
fn corpus_square_bracket_syntax() {
    // Nawiasy MOULD są kwadratowe: fn main[] { }, print[x], Punkt[20, 22].
    let out = run_mould(
        "kwadratowe",
        "mould Punkt { x: int; y: int; }\n\
         fn suma[xs: list[int]] -> int { let s: int = 0; for x in xs { s += x; } return s; }\n\
         fn main[] { let p = Punkt[20, 22]; print[p.x + p.y]; \
         print[suma[[20, 22]]]; let f = |v: int| v * 2; print[f[21]]; \
         print[[1 + 2] * 3]; let jedna = [42,]; print[jedna[0]]; }",
    );
    assert_eq!(out, "42\n42\n42\n9\n42\n");
    // Legacy () przyjmowane, formatter zamienia na [].
    let legacy = "fn main() { print(42); }";
    assert!(mould::compile_to_rust(legacy).is_ok());
    assert_eq!(
        mould::format_source(legacy).unwrap(),
        "fn main[] {\n    print[42];\n}\n"
    );
}

#[test]
fn help_flags_exit_zero_on_stdout() {
    for args in [
        &["-h"][..],
        &["--help"][..],
        &["help"][..],
        &["build", "-h"][..],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mouldc"))
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{args:?}");
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("mouldc build"),
            "{args:?}"
        );
    }
}

#[test]
fn corpus_generics_monomorphized() {
    let out = run_mould(
        "generyki",
        "fn ident[T][x: T] -> T { return x; }\n\
         fn pierwszy[T][xs: list[T]] -> T { return xs[0]; }\n\
         fn para[A, B][a: A, b: B] -> A { return a; }\n\
         mould Pudelko[T] { wartosc: T; fn pokaz[] -> T { return self.wartosc; } }\n\
         mould Para[A, B] { lewa: A; prawa: B; }\n\
         fn main[] { print[ident[42]]; print[ident[int][42]]; \
         print[pierwszy[[40, 2]]]; print[para[42, \"x\"]]; \
         let p: Pudelko[int] = Pudelko[42]; print[p.pokaz[]]; \
         let q = Para[40, \"dwa\"]; print[q.lewa + 2]; print[q.prawa]; \
         let zagniezdzone: Pudelko[list[int]] = Pudelko[[42,]]; \
         print[zagniezdzone.wartosc[0]]; }",
    );
    assert_eq!(out, "42\n42\n40\n42\n42\n42\ndwa\n42\n");
    // Monomorfizacja widoczna w wyemitowanym Ruście.
    let rust = mould::compile_to_rust(
        "fn ident[T][x: T] -> T { return x; } fn main[] { print[ident[1]]; print[ident[true]]; }",
    )
    .unwrap();
    assert!(rust.contains("fn ident__int"), "{rust}");
    assert!(rust.contains("fn ident__bool"), "{rust}");
    // Nieużyty szablon nie trafia do kodu.
    let rust =
        mould::compile_to_rust("fn ident[T][x: T] -> T { return x; } fn main[] { print[1]; }")
            .unwrap();
    assert!(!rust.contains("ident"), "{rust}");
    // Rekurencja generyczna tej samej instancji i generyk w generyku.
    let out = run_mould(
        "generyki_rekurencja",
        "fn odlicz[T][x: T, n: int] -> T { if n <= 0 { return x; } return odlicz[x, n - 1]; }\n\
         fn podwoj[T][x: T] -> T { return ident[x]; }\n\
         fn ident[T][x: T] -> T { return x; }\n\
         fn main[] { print[odlicz[42, 3]]; print[podwoj[42]]; }",
    );
    assert_eq!(out, "42\n42\n");
}

#[test]
fn corpus_modules_namespacing() {
    let dir = std::env::temp_dir().join(format!("mould-modules-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("geo")).unwrap();
    std::fs::write(
        dir.join("geo.mould"),
        "mould Punkt { x: int; y: int; }\n\
         mould Pudelko[T] { wartosc: T; fn pokaz[] -> T { return self.wartosc; } }\n\
         fn suma[a: int, b: int] -> int { return a + b; }\n\
         fn ident[T][x: T] -> T { return x; }\n\
         let BAZA: int = 40;\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("geo").join("mod.mould"),
        "fn podwoj[x: int] -> int { return x * 2; }\n",
    )
    .unwrap();
    // geo.mould i geo/mod.mould to różne moduły; import geo.punkt
    // szuka geo/punkt.mould albo geo/punkt/mod.mould.
    std::fs::create_dir_all(dir.join("geo").join("punkt")).unwrap();
    std::fs::write(
        dir.join("geo").join("punkt").join("mod.mould"),
        "fn jeden[] -> int { return 1; }\n",
    )
    .unwrap();
    let main = dir.join("main.mould");
    std::fs::write(
        &main,
        "import geo;\n\
         import geo.punkt as p;\n\
         use geo.suma;\n\
         use geo.{Pudelko, ident as tozsamosc};\n\
         fn main[] { let punkt = geo.Punkt[20, 22]; \
         print[suma[punkt.x, punkt.y]]; \
         let b: Pudelko[int] = Pudelko[42]; print[b.pokaz[]]; \
         print[tozsamosc[42]]; print[geo.ident[int][42]]; \
         print[geo.BAZA + 2]; print[p.jeden[] + 41]; }",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mouldc"))
        .arg("run")
        .arg(&main)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "42\n42\n42\n42\n42\n42\n"
    );
    // use * wnosi członków bez kwalifikatora, też generyki.
    std::fs::write(
        &main,
        "use geo.*;\nfn main[] { print[suma[20, 22]]; print[ident[42]]; print[BAZA + 2]; }",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mouldc"))
        .arg("run")
        .arg(&main)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8(out.stdout).unwrap(), "42\n42\n42\n");
    // Moduły w pamięci przez API, bez plików.
    let rust = mould::compile_to_rust_with_modules(
        "import geo; fn main[] { print[geo.suma[20, 22]]; }",
        &[(
            "geo".to_string(),
            "fn suma[a: int, b: int] -> int { return a + b; }".to_string(),
        )],
    )
    .unwrap();
    assert!(rust.contains("fn geo__suma"), "{rust}");
    // Informacje o załadowanych modułach i kształtach po monomorfizacji.
    let (_, info, shapes) = mould::parse_file_with_info(&main).unwrap();
    assert_eq!(info.modules, vec!["geo".to_string()]);
    assert!(shapes.contains_key("geo__Punkt"), "{shapes:?}");
}

#[test]
fn invalid_generics_and_modules_clear_errors() {
    let cases: &[(&str, &str)] = &[
        // konflikt wnioskowania: T raz int, raz string
        (
            "fn para[T][a: T, b: T] -> T { return a; } fn main[] { print[para[1, \"x\"]]; }",
            "type parameter T is both",
        ),
        // jawny argument typu niezgodny z argumentem
        (
            "fn ident[T][x: T] -> T { return x; } fn main[] { print[ident[int][\"x\"]]; }",
            "expected int",
        ),
        // zła liczba argumentów typu
        (
            "fn ident[T][x: T] -> T { return x; } fn main[] { print[ident[int, bool][1]]; }",
            "type arguments",
        ),
        // nie można wywnioskować T
        (
            "fn make[T][] -> T { return make[]; } fn main[] { print[make[]]; }",
            "cannot infer type parameter T",
        ),
        // nieznany typ w sygnaturze generyka i zwykłej funkcji
        ("fn f[T][x: Nie ma] -> T { return x; }", "expected ']'"),
        (
            "fn f[T][x: Brak] -> T { return x; } fn main[] { print[1]; }",
            "unknown type 'Brak'",
        ),
        (
            "fn f[x: Brak] -> int { return 1; } fn main[] { print[1]; }",
            "unknown type 'Brak'",
        ),
        // generyczny kształt bez argumentów typu w adnotacji
        (
            "mould P[T] { x: T; } fn main[] { let p: P = P[1]; }",
            "needs type arguments",
        ),
        // konstrukcja generycznego kształtu ze złym typem pola
        (
            "mould P[T] { x: T; } fn main[] { let p: P[int] = P[\"x\"]; }",
            "type error",
        ),
        (
            "mould P[T] { x: T; } fn main[] { let p = P[int][\"x\"]; }",
            "expected int",
        ),
        // duplikat parametru typu / parametr przykrywa builtin
        (
            "fn f[T, T][x: T] -> T { return x; }",
            "duplicate type parameter",
        ),
        (
            "fn f[int][x: int] -> int { return x; }",
            "shadows a builtin",
        ),
        // metoda generyczna: jasny limit
        (
            "class P { x: int; fn m[T][v: T] -> T { return v; } }",
            "generic methods are not supported",
        ),
        // generyk jako wartość bez wywołania
        (
            "fn ident[T][x: T] -> T { return x; } fn main[] { let f = ident; }",
            "generic function 'ident'",
        ),
        // import w samym stringu: brak katalogu
        ("import geo; fn main[] { print[1]; }", "requires file-based"),
        // import wewnątrz funkcji
        ("fn main[] { import geo; }", "only allowed at the top level"),
        // nieznany członek modułu / alias
        (
            "import geo; fn main[] { print[geo.brak[1]]; }",
            "requires file-based",
        ),
    ];
    for (source, expected) in cases {
        match mould::compile_to_rust(source) {
            Ok(rust) => panic!("{source:?} miało dać błąd, dało: {rust}"),
            Err(error) => assert!(
                error.contains(expected),
                "{source:?}: błąd {error:?} nie zawiera {expected:?}"
            ),
        }
    }
    // Błędy modułów w pamięci: brak członka, cykl, kolizja use,
    // instrukcja najwyższego poziomu w module, przypisanie do stałej.
    type ModuleCase = (
        &'static str,
        &'static [(&'static str, &'static str)],
        &'static str,
    );
    let module_cases: &[ModuleCase] = &[
        (
            "import geo; fn main[] { print[geo.brak[1]]; }",
            &[("geo", "fn suma[a: int] -> int { return a; }")],
            "has no member 'brak'",
        ),
        (
            "use geo.brak; fn main[] { print[1]; }",
            &[("geo", "fn suma[a: int] -> int { return a; }")],
            "has no member 'brak'",
        ),
        (
            "import a; fn main[] { print[1]; }",
            &[
                ("a", "import b; fn fa[] -> int { return 1; }"),
                ("b", "import a; fn fb[] -> int { return 2; }"),
            ],
            "module cycle",
        ),
        (
            "use geo.suma; fn suma[a: int] -> int { return a; } fn main[] { print[1]; }",
            &[("geo", "fn suma[a: int] -> int { return a; }")],
            "collides with a local definition",
        ),
        (
            "import geo; fn main[] { print[1]; }",
            &[("geo", "print[1];")],
            "top-level statements are not allowed",
        ),
        (
            "import geo; fn main[] { geo.BAZA = 1; }",
            &[("geo", "let BAZA: int = 40;")],
            "module constants are immutable",
        ),
        (
            "import geo; fn main[] { print[geo.suma[\"x\"]]; }",
            &[("geo", "fn suma[a: int] -> int { return a; }")],
            "expected int",
        ),
        (
            "import brak; fn main[] { print[1]; }",
            &[],
            "not found in in-memory modules",
        ),
    ];
    for (source, modules, expected) in module_cases {
        let modules: Vec<(String, String)> = modules
            .iter()
            .map(|(n, s)| (n.to_string(), s.to_string()))
            .collect();
        match mould::compile_to_rust_with_modules(source, &modules) {
            Ok(rust) => panic!("{source:?} miało dać błąd, dało: {rust}"),
            Err(error) => assert!(
                error.contains(expected),
                "{source:?}: błąd {error:?} nie zawiera {expected:?}"
            ),
        }
    }
}

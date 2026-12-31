//! MOULD w Translations: moduły plikowe i generyki monomorfizowane
//! przed IR, więc działają dla każdego języka docelowego.
use translations::{translate, translate_mould_file, translate_mould_with_modules, Language};

const GENERIC: &str = "fn ident[T][x: T] -> T { return x; }\n\
    mould Pudelko[T] { wartosc: T; fn pokaz[] -> T { return self.wartosc; } }\n\
    fn main[] { let p: Pudelko[int] = Pudelko[42]; print[ident[p.pokaz[]]]; }\n";

#[test]
fn mould_generics_to_rust_python_and_mould() {
    let rust = translate(GENERIC, Language::Mould, Language::Rust).unwrap();
    assert!(rust.contains("fn ident__int"), "{rust}");
    assert!(rust.contains("struct Pudelko__int"), "{rust}");
    let python = translate(GENERIC, Language::Mould, Language::Python).unwrap();
    assert!(python.contains("def ident__int"), "{python}");
    assert!(python.contains("class Pudelko__int"), "{python}");
    // Backend MOULD emituje formę zmonomorfizowaną (IR bez generyków),
    // która sama jest poprawnym MOULD.
    let mould = translate(GENERIC, Language::Mould, Language::Mould).unwrap();
    assert!(mould.contains("ident__int"), "{mould}");
    let roundtrip = translate(&mould, Language::Mould, Language::Rust).unwrap();
    assert!(roundtrip.contains("fn ident__int"), "{roundtrip}");
}

#[test]
fn mould_modules_in_memory_and_file() {
    let modules = vec![(
        "geo".to_string(),
        "mould Punkt { x: int; y: int; }\n\
         fn suma[a: int, b: int] -> int { return a + b; }\n\
         fn ident[T][x: T] -> T { return x; }\n\
         let BAZA: int = 40;\n"
            .to_string(),
    )];
    let source = "import geo;\nuse geo.suma;\n\
        fn main[] { let p = geo.Punkt[20, 22]; print[suma[p.x, p.y]]; \
        print[geo.ident[42]]; print[geo.BAZA + 2]; }\n";
    let rust = translate_mould_with_modules(source, &modules, Language::Rust).unwrap();
    assert!(rust.contains("struct geo__Punkt"), "{rust}");
    assert!(rust.contains("fn geo__suma"), "{rust}");
    assert!(rust.contains("fn geo__ident__int"), "{rust}");
    let python = translate_mould_with_modules(source, &modules, Language::Python).unwrap();
    assert!(python.contains("class geo__Punkt"), "{python}");

    let dir = std::env::temp_dir().join(format!("translations-mould-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("geo.mould"), &modules[0].1).unwrap();
    std::fs::write(dir.join("main.mould"), source).unwrap();
    let rust = translate_mould_file(&dir.join("main.mould"), Language::Rust).unwrap();
    assert!(rust.contains("fn geo__suma"), "{rust}");
}

#[test]
fn mould_generics_modules_invalid_clear_errors() {
    let err = translate(
        "fn para[T][a: T, b: T] -> T { return a; } fn main[] { print[para[1, \"x\"]]; }",
        Language::Mould,
        Language::Rust,
    )
    .unwrap_err();
    assert!(err.to_string().contains("type parameter T"), "{err}");
    // import w samym stringu: brak katalogu, jasny błąd.
    let err = translate(
        "import geo; fn main[] { print[1]; }",
        Language::Mould,
        Language::Rust,
    )
    .unwrap_err();
    assert!(err.to_string().contains("file-based"), "{err}");
    let err = translate_mould_with_modules(
        "import geo; fn main[] { print[geo.brak[1]]; }",
        &[(
            "geo".to_string(),
            "fn suma[a: int] -> int { return a; }".to_string(),
        )],
        Language::Rust,
    )
    .unwrap_err();
    assert!(err.to_string().contains("has no member 'brak'"), "{err}");
}
